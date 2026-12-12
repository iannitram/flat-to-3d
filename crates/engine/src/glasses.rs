//! Stateless stereoscopic display profiles (`displays/*.display`) and Linux DRM sysfs glasses
//! detector (`#431`, `SPEC.md` M34, M35, rulings 68, 72).
//!
//! # Architectural Role
//! Stereoscopic USB-C DisplayPort Alt Mode glasses such as the Xreal One Pro enumerate as standard
//! kernel DRM monitors under `/sys/class/drm/card*-*` with **no background daemon** and **no root
//! privileges**. Every caller that needs the live display state (`flat3d-inject status`,
//! `flat3d-inject doctor`, `flat3d-run`, Desktop Mode, and Decky) probes sysfs on demand via
//! [`detect`] or [`detect_in_paths`] and classifies the glasses into one of three
//! [`crate::api::GlassesState`] variants:
//! - [`GlassesState::NotConnected`] (`"not-connected"`): no `connected` DRM connector matches any
//!   loaded [`DisplayProfile`]. (During a 2D-to-3D mode switch in the glasses' OSD menu, the USB-C
//!   DP connector drops to `disconnected` for ~1.87 s before re-enumerating.)
//! - [`GlassesState::Normal`] (`"normal"`): a matching connector is `connected` in standard 2D
//!   single-eye mode (`1920x1080` at 60/90/120 Hz). Note that Half-SBS mode exposes a 128-byte base
//!   EDID byte-identical to 2D normal mode, so Flat-to-3D requires **Full SBS**.
//! - [`GlassesState::ThreeD`] (`"3d"`): a matching connector is `connected` and advertises its Full
//!   Side-by-Side timing (`sbs-width` x `sbs-height`, e.g. `3840x1080` at 60 Hz, 297 MHz pixel
//!   clock), either in an EDID Detailed Timing Descriptor or in `/sys/class/drm/<connector>/modes`.
//!
//! # Provenance & Attribution
//! The 128-byte VESA E-EDID base-block parser ([`parse_edid`], [`ParsedEdid`], [`DetailedTiming`])
//! and detailed-timing + sysfs-`modes` Full-SBS classifier are adapted from
//! `Sparky-OS/glasses-keeper` (`src/edid.zig`, `src/glasses.zig`, `src/decision.zig`, GPL-3.0) by
//! Daniel Campos Ramos, ported via `third_party/xreal/edid_detect.rs` and generalized across
//! declarative `displays/*.display` profiles.

use crate::api::{GlassesState, StatusReport};
use crate::paths::EnginePaths;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// File extension (`"display"`) identifying stereoscopic display profile files inside `displays/`.
pub const EXTENSION: &str = "display";

/// Default Linux kernel DRM sysfs root (`"/sys/class/drm"`) read when `$FLAT3D_DRM_DIR` is not set
/// in the environment.
pub const DRM_DIR: &str = "/sys/class/drm";

/// Exact byte length (`128`) of a VESA E-EDID base block.
pub const EDID_BLOCK_LEN: usize = 128;

/// Exhaustive allowlist of `problem-status` values inside a `.display` `known-problem` block.
pub const PROBLEM_STATUSES: [&str; 2] = ["open", "worked-around"];

/// Required single-occurrence keys in every `.display` profile needed for EDID matching and
/// normal-vs-3D Full-SBS mode classification.
pub const REQUIRED_KEYS: [&str; 9] = [
    "name",
    "edid-vendor",
    "edid-product",
    "edid-name",
    "panel-width",
    "panel-height",
    "sbs-width",
    "sbs-height",
    "sbs-refresh-rate",
];

/// Advisory display, compositor, or mode-switch caveat documented inside a [`DisplayProfile`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayProblem {
    /// Kebab-case identifier (`[a-z0-9-]+`) used to form `doctor` check names
    /// (`"glasses-<id>"`).
    pub id: String,
    /// Concise plain-language description of the symptom (`problem-summary:`).
    pub summary: String,
    /// Actionable mitigation or `"none yet"` when awaiting verification (`problem-workaround:`).
    pub workaround: String,
    /// Lifecycle state from [`PROBLEM_STATUSES`] (`"open"` or `"worked-around"`).
    pub status: String,
}

impl DisplayProblem {
    /// Returns `true` when `self.status == "open"` (not yet mitigated by an established workaround).
    pub fn is_open(&self) -> bool {
        self.status == "open"
    }
}

/// Validated stereoscopic glasses or 3D display profile loaded from `displays/<id>.display`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayProfile {
    /// Kebab-case profile identifier derived from the `<id>.display` file stem by [`load_displays`]
    /// (empty prior to directory loading in standalone [`parse_display`] calls).
    pub id: String,
    /// Human-readable display model name shown to the user (`name:`, e.g. `"Xreal One Pro"`).
    pub name: String,
    /// Three-letter uppercase VESA PnP manufacturer code (`edid-vendor:`, e.g. `*b"MRG"`).
    pub edid_vendor: [u8; 3],
    /// 16-bit little-endian product code parsed from hex (`edid-product:`, e.g. `0x4100`).
    pub edid_product: u16,
    /// Monitor Name (`0xFC`) descriptor text from the base EDID (`edid-name:`, e.g.
    /// `"XREAL One Pro"`).
    pub edid_name: String,
    /// Per-eye native 2D panel width in pixels (`panel-width:`, e.g. `1920`).
    pub panel_width: u16,
    /// Per-eye native 2D panel height in pixels (`panel-height:`, e.g. `1080`).
    pub panel_height: u16,
    /// Combined left+right active frame width in Full-SBS 3D mode (`sbs-width:`, e.g. `3840`).
    pub sbs_width: u16,
    /// Active frame height in Full-SBS 3D mode (`sbs-height:`, e.g. `1080`).
    pub sbs_height: u16,
    /// Target refresh rate in Hz in Full-SBS 3D mode (`sbs-refresh-rate:`, e.g. `60`).
    pub sbs_refresh_rate: u32,
    /// Optional supplementary metadata keys present in the `.display` file (such as `usb-id`,
    /// `mode-switch-menu`, `field-of-view`, or future descriptive keys).
    pub extra: BTreeMap<String, String>,
    /// Ordered list of advisory `known-problem` blocks declared in the profile.
    pub problems: Vec<DisplayProblem>,
}

impl DisplayProfile {
    /// Returns the three-letter ASCII `edid-vendor` code as a `&str` (for example `"MRG"`).
    pub fn edid_vendor_str(&self) -> &str {
        std::str::from_utf8(&self.edid_vendor).unwrap_or("???")
    }

    /// Returns `true` when `edid` matches this display profile either by `(edid-vendor,
    /// edid-product)` pair or by exact `edid-name` Monitor Name (`0xFC`) descriptor.
    pub fn matches_edid(&self, edid: &ParsedEdid) -> bool {
        (edid.vendor == self.edid_vendor && edid.product_code == self.edid_product)
            || edid.monitor_name.as_deref() == Some(self.edid_name.as_str())
    }
}

/// Structured syntax, schema, filename, or I/O error raised when parsing or loading `.display`
/// files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisplayError {
    /// Non-empty, non-comment line missing a `:` separator (`line` is 1-based).
    BadLine {
        /// 1-based line number in the `.display` text.
        line: usize,
        /// Trimmed offending line text.
        text: String,
    },
    /// Single-valued key repeated within the profile or within the same `known-problem` block.
    DuplicateKey {
        /// Repeated key name.
        key: String,
        /// 1-based line number of the duplicate occurrence.
        line: usize,
    },
    /// Required core key from [`REQUIRED_KEYS`] omitted from the profile.
    MissingKey(String),
    /// A `known-problem` block ended without specifying a non-empty `problem-summary`,
    /// `problem-workaround`, or `problem-status`.
    MissingProblemField {
        /// `known-problem` identifier whose block was incomplete.
        id: String,
        /// Missing sub-key name (`problem-summary`, `problem-workaround`, or `problem-status`).
        key: String,
    },
    /// Two `known-problem` blocks in the same profile shared the same `id`.
    DuplicateProblem(String),
    /// Key carried an empty or syntactically invalid value (such as non-hex `edid-product`,
    /// non-3-letter `edid-vendor`, zero dimensions, or orphaned `problem-*` lines).
    BadValue {
        /// Offending key name.
        key: String,
        /// Raw unquoted value string that failed validation.
        value: String,
    },
    /// Filename did not match `<kebab-id>.display`.
    BadFileName(String),
    /// Directory or file read error naming the offending path.
    Io {
        /// Filesystem path that failed I/O.
        path: String,
        /// Underlying OS error description.
        message: String,
    },
    /// Per-file [`DisplayError`] annotated with the `.display` filename (`file`).
    InFile {
        /// Basename of the `.display` file that failed parsing or validation.
        file: String,
        /// Underlying syntax or domain error.
        error: Box<DisplayError>,
    },
}

impl std::fmt::Display for DisplayError {
    /// Formats human-readable diagnostics for `status`, `doctor`, and repository lint tests.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DisplayError::BadLine { line, text } => {
                write!(f, "line {line}: not `key: value`: {text}")
            }
            DisplayError::DuplicateKey { key, line } => {
                write!(f, "line {line}: duplicate key `{key}`")
            }
            DisplayError::MissingKey(key) => write!(f, "missing key `{key}`"),
            DisplayError::MissingProblemField { id, key } => {
                write!(f, "known problem `{id}`: missing `{key}`")
            }
            DisplayError::DuplicateProblem(id) => write!(f, "known problem `{id}` given twice"),
            DisplayError::BadValue { key, value } => write!(f, "bad value for `{key}`: `{value}`"),
            DisplayError::BadFileName(name) => write!(f, "bad file name: {name}"),
            DisplayError::Io { path, message } => write!(f, "{path}: {message}"),
            DisplayError::InFile { file, error } => write!(f, "{file}: {error}"),
        }
    }
}

impl std::error::Error for DisplayError {}

/// Trims surrounding whitespace and strips at most one outer pair of ASCII double quotes `"..."`.
fn unquote(value: &str) -> &str {
    let value = value.trim();
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        &value[1..value.len() - 1]
    } else {
        value
    }
}

/// Checks whether `text` is a valid kebab-case identifier (non-empty `[a-z0-9-]+`), used for
/// `<id>.display` file stems and `known-problem: <id>` slugs.
fn is_id(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Removes and returns a mandatory key from `values`, mapping absence to
/// [`DisplayError::MissingKey`].
fn take(values: &mut BTreeMap<String, String>, key: &str) -> Result<String, DisplayError> {
    values
        .remove(key)
        .ok_or_else(|| DisplayError::MissingKey(key.to_string()))
}

/// Parses a three-letter uppercase ASCII VESA PnP vendor code (such as `"MRG"`).
fn parse_vendor_code(raw: &str) -> Result<[u8; 3], DisplayError> {
    let bytes = raw.as_bytes();
    if bytes.len() == 3 && bytes.iter().all(u8::is_ascii_uppercase) {
        Ok([bytes[0], bytes[1], bytes[2]])
    } else {
        Err(DisplayError::BadValue {
            key: "edid-vendor".to_string(),
            value: raw.to_string(),
        })
    }
}

/// Parses a 16-bit hexadecimal EDID product code (such as `"4100"` or `"0x4100"` -> `0x4100`).
fn parse_product_hex(raw: &str) -> Result<u16, DisplayError> {
    let digits = raw
        .strip_prefix("0x")
        .or_else(|| raw.strip_prefix("0X"))
        .unwrap_or(raw);
    if digits.is_empty() || digits.len() > 4 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(DisplayError::BadValue {
            key: "edid-product".to_string(),
            value: raw.to_string(),
        });
    }
    u16::from_str_radix(digits, 16).map_err(|_| DisplayError::BadValue {
        key: "edid-product".to_string(),
        value: raw.to_string(),
    })
}

/// Parses a positive non-zero `u16` pixel dimension for `key`.
fn parse_positive_u16(key: &str, raw: &str) -> Result<u16, DisplayError> {
    match raw.parse::<u16>() {
        Ok(n) if n > 0 => Ok(n),
        _ => Err(DisplayError::BadValue {
            key: key.to_string(),
            value: raw.to_string(),
        }),
    }
}

/// Parses a positive non-zero `u32` numeric field (such as `sbs-refresh-rate`) for `key`.
fn parse_positive_u32(key: &str, raw: &str) -> Result<u32, DisplayError> {
    match raw.parse::<u32>() {
        Ok(n) if n > 0 => Ok(n),
        _ => Err(DisplayError::BadValue {
            key: key.to_string(),
            value: raw.to_string(),
        }),
    }
}

/// Parses and validates a `.display` profile's `key: value` text and `known-problem` blocks into a
/// [`DisplayProfile`].
///
/// # Schema Rules
/// - Blank lines and `#` comment lines are skipped; any non-comment line lacking `:` fails with
///   [`DisplayError::BadLine`].
/// - All nine [`REQUIRED_KEYS`] must appear once with valid non-empty / positive / hex values.
/// - Repeatable `known-problem: <id>` blocks require non-empty `problem-summary`,
///   `problem-workaround`, and `problem-status` (`open` or `worked-around`), mirroring
///   [`crate::systems::parse_system`].
/// - Optional and future descriptive metadata keys (such as `usb-id`, `mode-switch-menu`, or
///   `field-of-view`) are preserved in [`DisplayProfile::extra`] without error, while duplicate
///   single-valued keys are still rejected with [`DisplayError::DuplicateKey`].
pub fn parse_display(text: &str) -> Result<DisplayProfile, DisplayError> {
    let mut values: BTreeMap<String, String> = BTreeMap::new();
    let mut problems: Vec<DisplayProblem> = Vec::new();
    let mut current: Option<DisplayProblem> = None;

    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((raw_key, raw_value)) = trimmed.split_once(':') else {
            return Err(DisplayError::BadLine {
                line,
                text: trimmed.to_string(),
            });
        };
        let key = raw_key.trim();
        if key.is_empty() {
            return Err(DisplayError::BadLine {
                line,
                text: trimmed.to_string(),
            });
        }
        let value = unquote(raw_value).to_string();
        match key {
            "known-problem" => {
                if let Some(problem) = current.take() {
                    problems.push(problem);
                }
                if !is_id(&value) {
                    return Err(DisplayError::BadValue {
                        key: "known-problem".to_string(),
                        value,
                    });
                }
                if problems.iter().any(|problem| problem.id == value) {
                    return Err(DisplayError::DuplicateProblem(value));
                }
                current = Some(DisplayProblem {
                    id: value,
                    summary: String::new(),
                    workaround: String::new(),
                    status: String::new(),
                });
            }
            "problem-summary" | "problem-workaround" | "problem-status" => {
                let Some(problem) = current.as_mut() else {
                    return Err(DisplayError::BadValue {
                        key: key.to_string(),
                        value: "(not inside a known-problem block)".to_string(),
                    });
                };
                let slot = match key {
                    "problem-summary" => &mut problem.summary,
                    "problem-workaround" => &mut problem.workaround,
                    _ => &mut problem.status,
                };
                if !slot.is_empty() {
                    return Err(DisplayError::DuplicateKey {
                        key: key.to_string(),
                        line,
                    });
                }
                *slot = value;
            }
            _ => {
                if let Some(problem) = current.take() {
                    problems.push(problem);
                }
                if values.insert(key.to_string(), value).is_some() {
                    return Err(DisplayError::DuplicateKey {
                        key: key.to_string(),
                        line,
                    });
                }
            }
        }
    }
    if let Some(problem) = current.take() {
        problems.push(problem);
    }

    let name = take(&mut values, "name")?;
    if name.trim().is_empty() {
        return Err(DisplayError::BadValue {
            key: "name".to_string(),
            value: name,
        });
    }
    let edid_vendor = parse_vendor_code(&take(&mut values, "edid-vendor")?)?;
    let edid_product = parse_product_hex(&take(&mut values, "edid-product")?)?;
    let edid_name = take(&mut values, "edid-name")?;
    if edid_name.trim().is_empty() {
        return Err(DisplayError::BadValue {
            key: "edid-name".to_string(),
            value: edid_name,
        });
    }
    let panel_width = parse_positive_u16("panel-width", &take(&mut values, "panel-width")?)?;
    let panel_height = parse_positive_u16("panel-height", &take(&mut values, "panel-height")?)?;
    let sbs_width = parse_positive_u16("sbs-width", &take(&mut values, "sbs-width")?)?;
    let sbs_height = parse_positive_u16("sbs-height", &take(&mut values, "sbs-height")?)?;
    let sbs_refresh_rate =
        parse_positive_u32("sbs-refresh-rate", &take(&mut values, "sbs-refresh-rate")?)?;

    for problem in &problems {
        for (key, val) in [
            ("problem-summary", &problem.summary),
            ("problem-workaround", &problem.workaround),
            ("problem-status", &problem.status),
        ] {
            if val.trim().is_empty() {
                return Err(DisplayError::MissingProblemField {
                    id: problem.id.clone(),
                    key: key.to_string(),
                });
            }
        }
        if !PROBLEM_STATUSES.contains(&problem.status.as_str()) {
            return Err(DisplayError::BadValue {
                key: "problem-status".to_string(),
                value: problem.status.clone(),
            });
        }
    }

    Ok(DisplayProfile {
        id: String::new(),
        name,
        edid_vendor,
        edid_product,
        edid_name,
        panel_width,
        panel_height,
        sbs_width,
        sbs_height,
        sbs_refresh_rate,
        extra: values,
        problems,
    })
}

/// Loads, parses, and validates every `<id>.display` file in `folder`, returning profiles keyed in
/// sorted `BTreeMap` order by `<id>`.
///
/// Non-`.display` files (such as `displays/README.md`) are ignored; per-file syntax or validation
/// errors are wrapped in [`DisplayError::InFile`] naming the offending `.display` file.
pub fn load_displays(folder: &Path) -> Result<BTreeMap<String, DisplayProfile>, DisplayError> {
    let entries = fs::read_dir(folder).map_err(|e| DisplayError::Io {
        path: folder.display().to_string(),
        message: e.to_string(),
    })?;
    let mut names: Vec<String> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| DisplayError::Io {
            path: folder.display().to_string(),
            message: e.to_string(),
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".display") {
            names.push(name);
        }
    }
    names.sort();
    let mut profiles = BTreeMap::new();
    for name in names {
        let stem = name
            .strip_suffix(".display")
            .ok_or_else(|| DisplayError::BadFileName(name.clone()))?;
        if !is_id(stem) {
            return Err(DisplayError::BadFileName(name));
        }
        let path = folder.join(&name);
        let text = fs::read_to_string(&path).map_err(|e| DisplayError::Io {
            path: path.display().to_string(),
            message: e.to_string(),
        })?;
        let mut profile = parse_display(&text).map_err(|error| DisplayError::InFile {
            file: name.clone(),
            error: Box::new(error),
        })?;
        profile.id = stem.to_string();
        profiles.insert(stem.to_string(), profile);
    }
    Ok(profiles)
}

/// Loads `.display` profiles across `dirs` in priority order (`$FLAT3D_SRC_DIR/displays` ahead of
/// `~/.local/share/flat3d/displays`), deduplicating by profile `id` so earlier directories shadow
/// later ones.
///
/// Non-existent directories are skipped cleanly so un-installed or headless environments work
/// without error, whereas malformed `.display` files in any existing directory fail immediately.
pub fn load_all_displays(dirs: &[PathBuf]) -> Result<Vec<DisplayProfile>, DisplayError> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for dir in dirs {
        let profiles = match load_displays(dir) {
            Ok(profiles) => profiles,
            Err(DisplayError::Io { .. }) if !dir.exists() => continue,
            Err(error) => return Err(error),
        };
        for (id, profile) in profiles {
            if seen.insert(id) {
                out.push(profile);
            }
        }
    }
    Ok(out)
}

/// Read-only seam over Linux DRM connector sysfs attributes (`/sys/class/drm/card*-*`).
///
/// Separating connector enumeration and attribute reads behind this trait lets unit and
/// integration tests simulate `not-connected`, `normal`, `3d`, multi-monitor setups, and
/// `io::Error` permission or truncation faults without root or kernel devices.
pub trait DrmReader {
    /// Returns candidate DRM connector names (for example `["card0-DP-1", "card0-eDP-1"]`) in
    /// deterministic order.
    fn connectors(&self) -> io::Result<Vec<String>>;

    /// Reads the trimmed connection status string (`"connected"`, `"disconnected"`, or `"unknown"`)
    /// for `connector`.
    fn status(&self, connector: &str) -> io::Result<String>;

    /// Reads the raw binary EDID payload exposed by `connector`.
    fn edid(&self, connector: &str) -> io::Result<Vec<u8>>;

    /// Reads the non-empty trimmed mode lines (`"<width>x<height>"`, e.g. `"3840x1080"`) exposed
    /// by `connector`.
    fn modes(&self, connector: &str) -> io::Result<Vec<String>>;
}

/// Production [`DrmReader`] reading `<root>/<connector>/{status,edid,modes}` directly from Linux
/// sysfs (by default `/sys/class/drm`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysfsDrmReader {
    /// Root DRM sysfs directory (normally `/sys/class/drm` or `$FLAT3D_DRM_DIR` in hermetic tests).
    root: PathBuf,
}

impl SysfsDrmReader {
    /// Creates a [`SysfsDrmReader`] rooted at `root`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Returns the configured DRM sysfs root path.
    pub fn root(&self) -> &Path {
        &self.root
    }
}

/// Returns `true` iff `name` matches the Linux DRM connector naming pattern `card<digits>-<port>`
/// (such as `card0-DP-1` or `card1-eDP-1`), excluding device nodes like `card0`, `renderD128`, and
/// `version`.
fn is_connector_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("card") else {
        return false;
    };
    let Some((card_index, port)) = rest.split_once('-') else {
        return false;
    };
    !card_index.is_empty() && card_index.bytes().all(|b| b.is_ascii_digit()) && !port.is_empty()
}

impl DrmReader for SysfsDrmReader {
    /// Lists `card*-*` connector directories under `self.root` sorted lexicographically, returning
    /// `Ok(Vec::new())` if `self.root` does not exist (`ErrorKind::NotFound`) so headless CI
    /// containers without `/sys/class/drm` report [`GlassesState::NotConnected`] cleanly.
    fn connectors(&self) -> io::Result<Vec<String>> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut names = Vec::new();
        for entry in entries {
            let Ok(entry) = entry else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_connector_name(&name) {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    /// Reads `<root>/<connector>/status` and trims trailing newlines/whitespace.
    fn status(&self, connector: &str) -> io::Result<String> {
        fs::read_to_string(self.root.join(connector).join("status")).map(|s| s.trim().to_string())
    }

    /// Reads raw bytes from `<root>/<connector>/edid`.
    fn edid(&self, connector: &str) -> io::Result<Vec<u8>> {
        fs::read(self.root.join(connector).join("edid"))
    }

    /// Reads `<root>/<connector>/modes` into non-empty trimmed mode lines.
    fn modes(&self, connector: &str) -> io::Result<Vec<String>> {
        fs::read_to_string(self.root.join(connector).join("modes")).map(|raw| {
            raw.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect()
        })
    }
}

/// Structural validation failure returned by [`parse_edid`] when a connector's 128-byte VESA base
/// EDID block is truncated or corrupt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdidError {
    /// Buffer is shorter than [`EDID_BLOCK_LEN`] (`128` bytes).
    TooShort,
    /// Bytes `0..8` do not match the fixed VESA EDID magic header `00 FF FF FF FF FF FF 00`.
    BadHeader,
    /// Modulo-256 sum of bytes `0..128` is non-zero.
    BadChecksum,
}

impl std::fmt::Display for EdidError {
    /// Formats a short human-readable reason for EDID parse failures.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooShort => write!(f, "EDID shorter than 128 bytes"),
            Self::BadHeader => write!(f, "invalid VESA EDID 8-byte header"),
            Self::BadChecksum => write!(f, "invalid VESA EDID 128-byte checksum"),
        }
    }
}

impl std::error::Error for EdidError {}

/// Single 18-byte VESA Detailed Timing Descriptor decoded from bytes `54..126` of a base EDID
/// block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetailedTiming {
    /// Pixel clock in kHz (base EDID stores 10 kHz units).
    pub pixel_clock_khz: u32,
    /// Horizontal addressable active pixels.
    pub width: u16,
    /// Vertical addressable active lines.
    pub height: u16,
    /// Horizontal blanking pixels.
    pub h_blank: u16,
    /// Vertical blanking lines.
    pub v_blank: u16,
}

impl DetailedTiming {
    /// Computes the vertical refresh rate rounded to the nearest whole Hz (for example `60`, `90`,
    /// or `120`).
    pub fn refresh_hz(&self) -> u32 {
        let h_total = u32::from(self.width) + u32::from(self.h_blank);
        let v_total = u32::from(self.height) + u32::from(self.v_blank);
        let denom = h_total.saturating_mul(v_total);
        if denom == 0 {
            return 0;
        }
        let pixels_per_sec = u64::from(self.pixel_clock_khz) * 1_000;
        ((pixels_per_sec + u64::from(denom) / 2) / u64::from(denom)) as u32
    }
}

/// Identity and timing fields extracted from a 128-byte VESA E-EDID base block by [`parse_edid`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedEdid {
    /// Three-letter big-endian packed PnP vendor ID from bytes `8..10` (for example `*b"MRG"`).
    pub vendor: [u8; 3],
    /// Little-endian 16-bit manufacturer product code from bytes `10..12` (for example `0x4100`).
    pub product_code: u16,
    /// Little-endian 32-bit serial number from bytes `12..16`.
    pub serial: u32,
    /// Manufacture week byte (`16`).
    pub manufacture_week: u8,
    /// Manufacture year (`1990 + byte[17]`).
    pub manufacture_year: u16,
    /// `(version, revision)` from bytes `18..20` (for example `(1, 3)`).
    pub edid_version: (u8, u8),
    /// Optional Monitor Name (`0xFC`) ASCII descriptor string from bytes `54..126`.
    pub monitor_name: Option<String>,
    /// Detailed Timing Descriptors decoded from the four 18-byte descriptor slots (`54..126`).
    pub timings: Vec<DetailedTiming>,
}

impl ParsedEdid {
    /// Returns the three-letter PnP vendor ID as a UTF-8 `&str` (or `"???"` if non-UTF-8).
    pub fn vendor_str(&self) -> &str {
        std::str::from_utf8(&self.vendor).unwrap_or("???")
    }
}

/// Parses a 128-byte VESA E-EDID base block (ported from `Sparky-OS/glasses-keeper` `src/edid.zig`
/// by Daniel Campos Ramos, GPL-3.0).
///
/// Trailing extension blocks beyond byte 128 are ignored once the 128-byte base block's header and
/// checksum pass validation.
pub fn parse_edid(raw: &[u8]) -> Result<ParsedEdid, EdidError> {
    if raw.len() < EDID_BLOCK_LEN {
        return Err(EdidError::TooShort);
    }
    let block = &raw[..EDID_BLOCK_LEN];
    if block[0..8] != [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00] {
        return Err(EdidError::BadHeader);
    }
    let checksum: u8 = block.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    if checksum != 0 {
        return Err(EdidError::BadChecksum);
    }

    let mfg = u16::from_be_bytes([block[8], block[9]]);
    let vendor = [
        (((mfg >> 10) & 0x1f) as u8).wrapping_add(b'A' - 1),
        (((mfg >> 5) & 0x1f) as u8).wrapping_add(b'A' - 1),
        ((mfg & 0x1f) as u8).wrapping_add(b'A' - 1),
    ];
    let product_code = u16::from_le_bytes([block[10], block[11]]);
    let serial = u32::from_le_bytes([block[12], block[13], block[14], block[15]]);
    let manufacture_week = block[16];
    let manufacture_year = 1990 + u16::from(block[17]);
    let edid_version = (block[18], block[19]);

    let mut monitor_name = None;
    let mut timings = Vec::with_capacity(4);

    for offset in (54..126).step_by(18) {
        let d = &block[offset..offset + 18];
        let raw_clock = u16::from_le_bytes([d[0], d[1]]);
        if raw_clock != 0 {
            let width = u16::from(d[2]) | (u16::from(d[4] & 0xf0) << 4);
            let h_blank = u16::from(d[3]) | (u16::from(d[4] & 0x0f) << 8);
            let height = u16::from(d[5]) | (u16::from(d[7] & 0xf0) << 4);
            let v_blank = u16::from(d[6]) | (u16::from(d[7] & 0x0f) << 8);
            timings.push(DetailedTiming {
                pixel_clock_khz: u32::from(raw_clock) * 10,
                width,
                height,
                h_blank,
                v_blank,
            });
        } else if d[2] == 0 && d[3] == 0xfc {
            let text_bytes = &d[5..18];
            let end = text_bytes
                .iter()
                .position(|&c| c == 0x0a || c == 0x00)
                .unwrap_or(text_bytes.len());
            let name = String::from_utf8_lossy(&text_bytes[..end])
                .trim()
                .to_string();
            if !name.is_empty() {
                monitor_name = Some(name);
            }
        }
    }

    Ok(ParsedEdid {
        vendor,
        product_code,
        serial,
        manufacture_week,
        manufacture_year,
        edid_version,
        monitor_name,
        timings,
    })
}

/// Complete detection outcome produced by [`detect`] and [`detect_in_paths`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlassesReport {
    /// Three-state classification (`NotConnected`, `Normal`, or `ThreeD`).
    pub state: GlassesState,
    /// Kernel DRM connector name (such as `"card0-DP-1"`) when `state` is `Normal` or `ThreeD`.
    pub connector: Option<String>,
    /// Matched [`DisplayProfile`] when `state` is `Normal` or `ThreeD`.
    pub profile: Option<DisplayProfile>,
    /// Human-readable status summary surfaced in `flat3d-inject status`, `flat3d-inject doctor`,
    /// and UI banners.
    pub detail: String,
}

impl GlassesReport {
    /// Converts this detection outcome into the wire-level [`StatusReport`] returned by
    /// `flat3d-inject status`.
    pub fn to_status_report(&self) -> StatusReport {
        StatusReport {
            glasses: self.state.as_str().to_string(),
            message: self.detail.clone(),
        }
    }
}

/// Classifies an already-matched `(connector, profile, edid, modes)` tuple into [`GlassesReport`]
/// (`GlassesState::ThreeD` vs `GlassesState::Normal`).
fn classify_matched_connector(
    connector: &str,
    profile: &DisplayProfile,
    edid: &ParsedEdid,
    modes: &[String],
) -> GlassesReport {
    if let Some(timing) = edid
        .timings
        .iter()
        .find(|t| t.width == profile.sbs_width && t.height == profile.sbs_height)
    {
        let hz = timing.refresh_hz();
        let refresh = if hz > 0 { hz } else { profile.sbs_refresh_rate };
        return GlassesReport {
            state: GlassesState::ThreeD,
            connector: Some(connector.to_string()),
            profile: Some(profile.clone()),
            detail: format!(
                "{} connected on {} in 3D mode ({}x{} @ {} Hz)",
                profile.name, connector, profile.sbs_width, profile.sbs_height, refresh
            ),
        };
    }

    let sbs_token = format!("{}x{}", profile.sbs_width, profile.sbs_height);
    if modes.iter().any(|mode| mode.trim() == sbs_token) {
        return GlassesReport {
            state: GlassesState::ThreeD,
            connector: Some(connector.to_string()),
            profile: Some(profile.clone()),
            detail: format!(
                "{} connected on {} in 3D mode ({}x{} @ {} Hz)",
                profile.name,
                connector,
                profile.sbs_width,
                profile.sbs_height,
                profile.sbs_refresh_rate
            ),
        };
    }

    GlassesReport {
        state: GlassesState::Normal,
        connector: Some(connector.to_string()),
        profile: Some(profile.clone()),
        detail: format!(
            "{} connected on {} in normal mode ({}x{})",
            profile.name, connector, profile.panel_width, profile.panel_height
        ),
    }
}

/// Scans DRM connectors via `reader` against `profiles` and returns the live [`GlassesReport`].
///
/// # Fault Tolerance & Precedence
/// - If `reader.connectors()` returns `Err` (for example `PermissionDenied` on a locked container
///   sysfs mount), degrades gracefully to [`GlassesState::NotConnected`] rather than crashing
///   `status`, `doctor`, or game launches.
/// - Per-connector `io::Error`s on `status` or `edid`, `"disconnected"` ports, truncated/corrupt
///   EDIDs, and non-matching displays (such as internal `eDP-1` panels or 4K desktop monitors) are
///   skipped cleanly while continuing to scan remaining connectors.
/// - If multiple matching glasses connectors exist, a connector in [`GlassesState::ThreeD`] takes
///   precedence over [`GlassesState::Normal`].
pub fn detect(reader: &dyn DrmReader, profiles: &[DisplayProfile]) -> GlassesReport {
    let connectors = match reader.connectors() {
        Ok(list) => list,
        Err(error) => {
            return GlassesReport {
                state: GlassesState::NotConnected,
                connector: None,
                profile: None,
                detail: format!("no supported glasses connected (DRM unreadable: {error})"),
            };
        }
    };

    let mut normal_match: Option<GlassesReport> = None;

    for connector in connectors {
        let Ok(status) = reader.status(&connector) else {
            continue;
        };
        if status.trim() != "connected" {
            continue;
        }
        let Ok(edid_bytes) = reader.edid(&connector) else {
            continue;
        };
        let Ok(parsed_edid) = parse_edid(&edid_bytes) else {
            continue;
        };
        let Some(profile) = profiles.iter().find(|p| p.matches_edid(&parsed_edid)) else {
            continue;
        };
        let modes = reader.modes(&connector).unwrap_or_default();
        let report = classify_matched_connector(&connector, profile, &parsed_edid, &modes);
        if report.state == GlassesState::ThreeD {
            return report;
        }
        if normal_match.is_none() {
            normal_match = Some(report);
        }
    }

    normal_match.unwrap_or_else(|| GlassesReport {
        state: GlassesState::NotConnected,
        connector: None,
        profile: None,
        detail: "no supported glasses connected".to_string(),
    })
}

/// Loads all `.display` profiles from [`EnginePaths::display_dirs`] and probes
/// [`EnginePaths::drm_dir`] via [`SysfsDrmReader`].
pub fn detect_in_paths(paths: &EnginePaths) -> Result<GlassesReport, DisplayError> {
    let profiles = load_all_displays(&paths.display_dirs)?;
    let reader = SysfsDrmReader::new(&paths.drm_dir);
    Ok(detect(&reader, &profiles))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connector_filter_accepts_only_card_ports() {
        assert!(is_connector_name("card0-DP-1"));
        assert!(is_connector_name("card12-eDP-1"));
        assert!(!is_connector_name("card0"));
        assert!(!is_connector_name("renderD128"));
        assert!(!is_connector_name("version"));
        assert!(!is_connector_name("cardX-DP-1"));
    }

    #[test]
    fn product_hex_accepts_bare_and_prefixed_hex() {
        assert_eq!(parse_product_hex("4100"), Ok(0x4100));
        assert_eq!(parse_product_hex("0x4100"), Ok(0x4100));
        assert!(parse_product_hex("").is_err());
        assert!(parse_product_hex("12345").is_err());
        assert!(parse_product_hex("zzzz").is_err());
    }
}
