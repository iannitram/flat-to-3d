//! Pinned, size- and SHA-256-verified downloads into the per-user XDG cache.
//!
//! # Architectural Purpose
//! Stereoscopic injectors (`uevr`, `geo11`, community UEVR profiles, and 3DMigoto/Geo-11 shader
//! fixes) rely on third-party Windows binaries and shader archives fetched onto the user's Linux /
//! SteamOS machine at setup or launch time. To guarantee supply-chain integrity, reproducibility,
//! and safe concurrent access without embedding large third-party binaries in git, every downloadable
//! artifact is declared in `packaging/pins` (compiled into the binary as [`PINS`]) and materialized
//! under `<cache_dir>/<key>/<version>/` only after passing strict byte-length and SHA-256 checks.
//!
//! # Step-by-Step Fetch Lifecycle ([`fetch_with`])
//! 1. **Pin Validation ([`pin_in`])**: Rejects unknown keys (`not-found`), `fetch: manual` pins
//!    (`refused` with download page instructions), unrecorded `TBD-at-pin` digests (`refused`),
//!    missing URLs or zero byte sizes, path-unsafe `key`/`version` segments, and malformed SHA-256
//!    hex strings.
//! 2. **URL Scheme Gate**: Permits only `https://` URLs in production (`file://` is restricted to
//!    offline integration tests via `FetchOpts { allow_file: true }`).
//! 3. **Fast-Path Marker Check ([`is_fetched`])**: Reads `<cache_dir>/<key>/<version>/.flat3d-fetch`
//!    and compares its single line against `<lowercase-sha256>\n`. If matched, returns immediately
//!    without acquiring locks or spawning subprocesses.
//! 4. **Per-Key Advisory File Lock**: Opens `<cache_dir>/<key>/.fetch.lock` without truncating or
//!    unlinking it and acquires an exclusive OS lock (`File::lock`), then re-checks [`is_fetched`]
//!    (double-checked locking) so concurrent `flat3d-inject` / `flat3d-run` processes never race on
//!    the same pin directory.
//! 5. **Isolated Staging & Verification**:
//!    - Cleans any stale `<version>` or `.<version>.tmp` folder and creates `.<version>.tmp/out`.
//!    - Downloads via `curl --proto =https --proto-redir =https --tlsv1.2 -fL --retry 3` with
//!      `--max-filesize <size + 1>` so oversized upstream responses abort early.
//!    - Checks exact on-disk byte count against `pin.size`.
//!    - Runs `sha256sum` via [`CommandRunner`] (handling GNU `\`-escaped output lines via
//!      [`sha256sum_digest`]) and verifies case-insensitive equality against `pin.sha256`.
//!    - Extracts recognized archive formats (`.zip`, `.7z`, `.tar.*`, `.tgz`, `.txz`) into
//!      `.<version>.tmp/out` using `bsdtar -xf`, or moves plain single-file payloads directly into
//!      `out/<filename>`.
//! 6. **Atomic Commit**: Writes `.flat3d-fetch` inside `.<version>.tmp/out`, atomically renames
//!    `.<version>.tmp/out` to `<cache_dir>/<key>/<version>`, and removes `.<version>.tmp`.
//!
//! [`setup_fetch`] wraps [`pin`], [`is_fetched`], and [`fetch`] into the high-level
//! [`crate::api::SetupReport`] summary consumed directly by Desktop Mode's **Setup** screen and by
//! `flat3d-inject setup fetch <key> [--json]`.
//!
//! # `packaging/pins` Line Format
//! ```text
//! uevr.version: nightly-01143-4ee5c6b6162dee2291fc75f9dfc57667f6d45a2d
//! uevr.url: https://github.com/.../uevr.zip
//! uevr.size: 12345678
//! uevr.sha256: 0123456789abcdef...
//! uevr.license: MIT
//! uevr.fetch: auto
//! ```

use crate::api::{ApiError, SetupReport};
use crate::exec::CommandRunner;
use crate::paths::EnginePaths;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

/// Raw text of the repository's `packaging/pins` manifest baked into the engine at compile time.
pub const PINS: &str = include_str!("../../../../packaging/pins");

/// Sentinel `sha256` placeholder in `packaging/pins` marking an entry whose digest has not yet been
/// recorded via `packaging/pin.sh`; [`pin_in`] refuses to fetch any pin carrying this value.
pub const TBD: &str = "TBD-at-pin";

/// Persistent advisory lock filename created inside `<cache_dir>/<key>/` to serialize concurrent
/// fetches of the same pin key across processes.
const CACHE_LOCK: &str = ".fetch.lock";

/// Completion receipt filename written last inside `<cache_dir>/<key>/<version>/` containing
/// `<lowercase-sha256>\n`. Its presence and matching digest certify that the unpacked directory is
/// complete and verified.
pub const MARKER: &str = ".flat3d-fetch";

/// Acquisition policy declared by a pin's `.fetch` field in `packaging/pins`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchMode {
    /// Engine may download the artifact directly over HTTPS via `curl`.
    Auto,
    /// Upstream terms or hosting require the user to download and place the archive manually;
    /// automated fetch refuses with `page` and `note` instructions.
    Manual,
}

/// Complete metadata record for one pinned third-party artifact parsed from `packaging/pins`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pin {
    /// Logical identifier referenced by recipes and CLI commands (e.g., `"uevr"`, `"geo11"`).
    pub key: String,
    /// Upstream version or commit slug; forms the leaf cache directory `<cache_dir>/<key>/<version>`.
    pub version: String,
    /// Direct download URL (`https://...` in production).
    pub url: String,
    /// Expected exact compressed/raw download size in bytes.
    pub size: u64,
    /// Expected 64-hex-character SHA-256 digest (or [`TBD`] before pinning).
    pub sha256: String,
    /// Optional informational MD5 digest recorded for upstream cross-reference.
    pub md5: Option<String>,
    /// SPDX or upstream license identifier recorded in `packaging/pins`.
    pub license: String,
    /// Optional [`FetchMode`] (`auto` vs `manual`); `None` defaults to automated fetching.
    pub fetch: Option<FetchMode>,
    /// Human-facing web page URL displayed when [`FetchMode::Manual`] refuses auto-download.
    pub page: String,
    /// Additional user instructions displayed alongside `page` for manual pins.
    pub note: String,
}

/// Structured failure causes emitted during pin lookup, validation, download, verification, or
/// archive extraction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// No `<key>.*` entries exist in the pin table (`ApiError` code: `"not-found"`).
    UnknownKey(String),
    /// Pin's `sha256` is still [`TBD`] (`ApiError` code: `"refused"`).
    TbdAtPin(String),
    /// Pin is marked `fetch: manual` and cannot be auto-downloaded (`ApiError` code: `"refused"`).
    Manual {
        /// Pin key requested.
        key: String,
        /// Upstream web page where the user can obtain the file.
        page: String,
        /// Manual placement instructions from `packaging/pins`.
        note: String,
    },
    /// Required pin metadata (`url`, `size`, `version`, `key`, or `sha256`) is missing, malformed,
    /// or unsafe for filesystem path construction (`ApiError` code: `"refused"`).
    BadPin {
        /// Pin key with invalid metadata.
        key: String,
        /// Specific pin field name that failed validation.
        field: &'static str,
    },
    /// Download URL uses a disallowed scheme such as `http://` (`ApiError` code: `"refused"`).
    Scheme(String),
    /// External helper (`curl`, `sha256sum`, or `bsdtar`) exited non-zero (`ApiError` code:
    /// `"command-failed"`).
    Command {
        /// Space-joined command vector that failed.
        command: String,
        /// Trimmed `stderr` captured from the helper process.
        message: String,
    },
    /// Downloaded file byte length did not match `pin.size` (`ApiError` code: `"command-failed"`).
    SizeMismatch {
        /// Pin key being verified.
        key: String,
        /// Expected byte length from `packaging/pins`.
        expected: u64,
        /// Actual downloaded byte length on disk.
        got: u64,
    },
    /// Computed SHA-256 digest did not match `pin.sha256` (`ApiError` code: `"command-failed"`).
    ShaMismatch {
        /// Pin key being verified.
        key: String,
        /// Lowercase expected 64-hex SHA-256 digest.
        expected: String,
        /// Lowercase actual digest returned by `sha256sum`.
        got: String,
    },
    /// Local filesystem read/write/lock/rename operation failed (`ApiError` code: `"io"`).
    Io(String),
}

impl std::fmt::Display for FetchError {
    /// Format a human-readable diagnostic message (including actionable fix commands where applicable).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownKey(key) => write!(f, "unknown pin key {key}"),
            Self::TbdAtPin(key) => write!(
                f,
                "{key} has no recorded sha256; run packaging/pin.sh {key}"
            ),
            Self::Manual { key, page, note } => {
                write!(f, "{key} must be fetched manually; see {page}: {note}")
            }
            Self::BadPin { key, field } => write!(f, "{key} has an invalid or missing {field} pin"),
            Self::Scheme(url) => write!(f, "unsupported URL scheme for {url}"),
            Self::Command { command, message } => write!(f, "{command} failed: {message}"),
            Self::SizeMismatch { key, expected, got } => write!(
                f,
                "{key} size mismatch: expected {expected}, got {got}; run packaging/pin.sh {key} --check"
            ),
            Self::ShaMismatch { key, expected, got } => write!(
                f,
                "{key} sha256 mismatch: expected {expected}, got {got}; run packaging/pin.sh {key} --check"
            ),
            Self::Io(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for FetchError {}

impl From<FetchError> for ApiError {
    /// Map each [`FetchError`] variant onto the stable engine [`ApiError`] error-code taxonomy
    /// (`not-found`, `refused`, `command-failed`, or `io`).
    fn from(error: FetchError) -> Self {
        let code = match &error {
            FetchError::UnknownKey(_) => "not-found",
            FetchError::TbdAtPin(_)
            | FetchError::Manual { .. }
            | FetchError::BadPin { .. }
            | FetchError::Scheme(_) => "refused",
            FetchError::Command { .. }
            | FetchError::SizeMismatch { .. }
            | FetchError::ShaMismatch { .. } => "command-failed",
            FetchError::Io(_) => "io",
        };
        ApiError::new(code, &error.to_string())
    }
}

/// Parse the line-oriented `packaging/pins` manifest into a `key -> Pin` map.
///
/// Blank lines, `#` comments, inline ` # ...` trailing comments, Rust/JS build dependency prefixes
/// (`crate.*`, `npm.*`), and unrecognized `<key>.<field>` attributes are intentionally ignored so
/// new metadata fields can be added to `packaging/pins` without breaking older parsers.
pub fn parse_pins(text: &str) -> BTreeMap<String, Pin> {
    let mut pins = BTreeMap::<String, Pin>::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((left, raw_value)) = line.split_once(": ") else {
            continue;
        };
        let Some((key, field)) = left.split_once('.') else {
            continue;
        };
        if key == "crate" || key == "npm" {
            continue;
        }
        let value = raw_value
            .split_once(" #")
            .map_or(raw_value, |(value, _)| value)
            .trim();
        let pin = pins.entry(key.to_string()).or_insert_with(|| Pin {
            key: key.to_string(),
            ..Pin::default()
        });
        match field {
            "version" => pin.version = value.into(),
            "url" => pin.url = value.into(),
            "size" => pin.size = value.parse().unwrap_or(0),
            "sha256" => pin.sha256 = value.into(),
            "md5" => pin.md5 = Some(value.into()),
            "license" => pin.license = value.into(),
            "fetch" => {
                pin.fetch = match value {
                    "auto" => Some(FetchMode::Auto),
                    "manual" => Some(FetchMode::Manual),
                    _ => None,
                }
            }
            "page" => pin.page = value.into(),
            "note" => pin.note = value.into(),
            _ => {}
        }
    }
    pins
}

/// Look up and validate `key` in the compiled-in [`PINS`] manifest.
pub fn pin(key: &str) -> Result<Pin, FetchError> {
    pin_in(&parse_pins(PINS), key)
}

/// Look up `key` in `pins` and validate that it is eligible for automated download and safe cache
/// directory construction.
///
/// Enforces in order:
/// - Key exists ([`FetchError::UnknownKey`]),
/// - Not `fetch: manual` ([`FetchError::Manual`]),
/// - `sha256` is not [`TBD`] ([`FetchError::TbdAtPin`]),
/// - Non-empty `url` and non-zero `size` ([`FetchError::BadPin`]),
/// - Path-safe `version` (not starting with `"TBD"` and not colliding with `.fetch.lock`) and
///   path-safe `key`,
/// - Exactly 64 ASCII hex digits in `sha256`.
pub fn pin_in(pins: &BTreeMap<String, Pin>, key: &str) -> Result<Pin, FetchError> {
    let pin = pins
        .get(key)
        .ok_or_else(|| FetchError::UnknownKey(key.into()))?;
    if pin.fetch == Some(FetchMode::Manual) {
        return Err(FetchError::Manual {
            key: key.into(),
            page: pin.page.clone(),
            note: pin.note.clone(),
        });
    }
    if pin.sha256 == TBD {
        return Err(FetchError::TbdAtPin(key.into()));
    }
    for (field, missing) in [("url", pin.url.is_empty()), ("size", pin.size == 0)] {
        if missing {
            return Err(FetchError::BadPin {
                key: key.into(),
                field,
            });
        }
    }
    if !path_safe(&pin.version) || pin.version.starts_with("TBD") || pin.version == CACHE_LOCK {
        return Err(FetchError::BadPin {
            key: key.into(),
            field: "version",
        });
    }
    if !path_safe(&pin.key) {
        return Err(FetchError::BadPin {
            key: key.into(),
            field: "key",
        });
    }
    if pin.sha256.len() != 64 || !pin.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(FetchError::BadPin {
            key: key.into(),
            field: "sha256",
        });
    }
    Ok(pin.clone())
}

/// Return `true` when `part` is a single safe directory/file name segment containing no path
/// separators (`/`, `\`), Windows drive colons (`:`), NUL bytes, or `.` / `..` traversal tokens.
fn path_safe(part: &str) -> bool {
    !part.is_empty() && part != "." && part != ".." && !part.contains(['/', '\\', ':', '\0'])
}

/// Return the versioned cache folder `<cache_dir>/<pin.key>/<pin.version>` where a fetched pin's
/// unpacked files and `.flat3d-fetch` marker reside.
pub fn cache_dir(pin: &Pin, p: &EnginePaths) -> PathBuf {
    p.cache().join(&pin.key).join(&pin.version)
}

/// Check whether `pin` is already unpacked and verified in `p.cache()` by confirming that
/// `<cache_dir>/<key>/<version>/.flat3d-fetch` equals `<lowercase-pin.sha256>\n`.
pub fn is_fetched(pin: &Pin, p: &EnginePaths) -> bool {
    fs::read_to_string(cache_dir(pin, p).join(MARKER))
        .is_ok_and(|marker| marker == format!("{}\n", pin.sha256.to_ascii_lowercase()))
}

/// Internal test-seam options controlling allowed URL schemes during [`fetch_with`].
#[doc(hidden)]
pub struct FetchOpts {
    /// When `true`, allows `file://` URLs alongside `https://` for hermetic offline test fixtures.
    pub allow_file: bool,
}

/// Resolves `key` in `packaging/pins`, downloads and SHA-256-verifies the artifact into
/// `p.cache()` if not already cached, and returns a [`SetupReport`] distinguishing `"cached"`
/// hits from freshly `"fetched"` downloads.
///
/// # Errors
/// - `"not-found"` if `key` is absent from `packaging/pins`.
/// - `"refused"` if `key` is `fetch: manual` or its SHA-256 digest in `packaging/pins` is still
///   [`TBD`].
/// - `"command-failed"` or `"io"` if `curl`, checksum verification, archive extraction, or cache
///   directory writes fail.
pub fn setup_fetch(
    key: &str,
    p: &EnginePaths,
    r: &mut dyn CommandRunner,
) -> Result<SetupReport, ApiError> {
    let pin = pin(key).map_err(ApiError::from)?;
    let cached = is_fetched(&pin, p);
    let dir = fetch(&pin, p, r).map_err(ApiError::from)?;
    let dir = dir.display().to_string();
    Ok(SetupReport {
        steps: vec![format!(
            "{} {}",
            if cached { "cached" } else { "fetched" },
            dir
        )],
        summary: format!("{} {} is ready in {}", key, pin.version, dir),
    })
}

/// Ensure `pin` is downloaded, byte-size and SHA-256 verified, unpacked, and atomically committed
/// into `<cache_dir>/<key>/<version>/` over `https://`, returning that directory path.
pub fn fetch(pin: &Pin, p: &EnginePaths, r: &mut dyn CommandRunner) -> Result<PathBuf, FetchError> {
    fetch_with(pin, p, r, &FetchOpts { allow_file: false })
}

/// Core implementation of [`fetch`] parameterized by [`FetchOpts`].
///
/// Acquires `<cache_dir>/<key>/.fetch.lock`, downloads into a temporary sibling directory
/// `.<version>.tmp/`, verifies exact byte size and `sha256sum`, unpacks archives via `bsdtar` (or
/// moves single files) into `.<version>.tmp/out/`, writes `.flat3d-fetch`, and atomically renames
/// `out/` to `<cache_dir>/<key>/<version>/`. Always cleans up `.<version>.tmp/` before returning.
#[doc(hidden)]
pub fn fetch_with(
    pin: &Pin,
    p: &EnginePaths,
    r: &mut dyn CommandRunner,
    o: &FetchOpts,
) -> Result<PathBuf, FetchError> {
    let pin = pin_in(
        &[(pin.key.clone(), pin.clone())].into_iter().collect(),
        &pin.key,
    )?;
    let allow_file = o.allow_file;
    if !(pin.url.starts_with("https://") || allow_file && pin.url.starts_with("file://")) {
        return Err(FetchError::Scheme(pin.url));
    }
    let dir = cache_dir(&pin, p);
    if is_fetched(&pin, p) {
        return Ok(dir);
    }
    let parent = p.cache().join(&pin.key);
    fs::create_dir_all(&parent).map_err(io_error)?;
    // Keep the lock file in place so concurrent callers always lock the same file.
    let lock = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(parent.join(CACHE_LOCK))
        .map_err(io_error)?;
    lock.lock().map_err(io_error)?;
    if is_fetched(&pin, p) {
        return Ok(dir);
    }
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(io_error)?;
    }
    let tmp = parent.join(format!(".{}.tmp", pin.version));
    if tmp.exists() {
        fs::remove_dir_all(&tmp).map_err(io_error)?;
    }

    let result = (|| {
        fs::create_dir_all(tmp.join("out")).map_err(io_error)?;
        let name = pin
            .url
            .split('?')
            .next()
            .unwrap_or(&pin.url)
            .rsplit('/')
            .next()
            .unwrap_or("");
        if !path_safe(name) {
            return Err(FetchError::BadPin {
                key: pin.key.clone(),
                field: "url",
            });
        }
        let archive = tmp.join(name);
        let curl = vec![
            "curl".into(),
            "--proto".into(),
            if allow_file { "=https,file" } else { "=https" }.into(),
            "--proto-redir".into(),
            if allow_file { "=https,file" } else { "=https" }.into(),
            "--tlsv1.2".into(),
            "-fL".into(),
            "--retry".into(),
            "3".into(),
            "--max-filesize".into(),
            pin.size.saturating_add(1).to_string(),
            "-o".into(),
            archive.to_string_lossy().into_owned(),
            pin.url.clone(),
        ];
        run(r, &curl)?;
        let got = fs::metadata(&archive).map_err(io_error)?.len();
        if got != pin.size {
            return Err(FetchError::SizeMismatch {
                key: pin.key.clone(),
                expected: pin.size,
                got,
            });
        }
        let hash_output = run(
            r,
            &["sha256sum".into(), archive.to_string_lossy().into_owned()],
        )?;
        let got_sha = sha256sum_digest(&hash_output).to_ascii_lowercase();
        let expected = pin.sha256.to_ascii_lowercase();
        if got_sha != expected {
            return Err(FetchError::ShaMismatch {
                key: pin.key.clone(),
                expected,
                got: got_sha,
            });
        }
        if is_archive(name) {
            run(
                r,
                &[
                    "bsdtar".into(),
                    "-xf".into(),
                    archive.to_string_lossy().into_owned(),
                    "-C".into(),
                    tmp.join("out").to_string_lossy().into_owned(),
                ],
            )?;
        } else {
            fs::rename(&archive, tmp.join("out").join(name)).map_err(io_error)?;
        }
        fs::write(tmp.join("out").join(MARKER), format!("{}\n", expected)).map_err(io_error)?;
        fs::rename(tmp.join("out"), &dir).map_err(io_error)?;
        Ok(dir.clone())
    })();
    let _ = fs::remove_dir_all(&tmp);
    result
}

/// Run an external tool (`curl`, `sha256sum`, `bsdtar`) through [`CommandRunner`], returning its
/// captured `stdout` on exit 0 or [`FetchError::Command`] with trimmed `stderr` on failure.
fn run(r: &mut dyn CommandRunner, argv: &[String]) -> Result<String, FetchError> {
    let output = r.run(argv);
    if output.success {
        Ok(output.stdout)
    } else {
        Err(FetchError::Command {
            command: argv.join(" "),
            message: output.stderr.trim().into(),
        })
    }
}

/// Extract the hexadecimal SHA-256 digest token from the first whitespace-delimited field of
/// `sha256sum` stdout.
///
/// Handles GNU coreutils `sha256sum` escaped output lines (which prefix the line with a literal `\`
/// whenever the file path contains backslashes or newlines), stripping that leading `\` only if the
/// remaining 64 bytes are valid ASCII hex digits.
fn sha256sum_digest(output: &str) -> &str {
    let token = output.split_whitespace().next().unwrap_or("");
    // GNU sha256sum prefixes escaped output lines with `\\` when the filename
    // contains a character it escapes (notably `\\` in a Windows path).
    // Strip exactly that optional marker only when the remaining token is a
    // complete SHA-256 digest; malformed output remains a mismatch.
    if let Some(digest) = token.strip_prefix('\\') {
        if digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return digest;
        }
    }
    token
}

/// Wrap a [`std::io::Error`] into [`FetchError::Io`].
fn io_error(error: std::io::Error) -> FetchError {
    FetchError::Io(error.to_string())
}

/// Return `true` when `name` carries an archive extension that `bsdtar -xf` should unpack rather
/// than moving into the cache folder as a single raw file.
fn is_archive(name: &str) -> bool {
    [
        ".tar.zst", ".tar.gz", ".tar.xz", ".txz", ".tgz", ".7z", ".zip", ".tar",
    ]
    .iter()
    .any(|suffix| name.ends_with(suffix))
}

#[cfg(test)]
mod sha256sum_tests {
    use super::sha256sum_digest;

    #[test]
    fn optional_escape_marker_is_removed_only_from_a_full_digest() {
        let digest = "a".repeat(64);
        assert_eq!(sha256sum_digest(&format!("{digest}  plain.bin\n")), digest);
        assert_eq!(
            sha256sum_digest(&format!("\\{digest} *C:\\path\\file.bin\n")),
            digest
        );
        assert_eq!(sha256sum_digest("\\short *path\n"), "\\short");
        assert_eq!(
            sha256sum_digest(&format!("\\{}z *path\n", "a".repeat(63))),
            format!("\\{}z", "a".repeat(63))
        );
    }
}
