//! Command-line argument grammar, path invariants, and frozen exit/error contracts for
//! `flat3d-uevr-inject`.
//!
//! # Why This Module Exists
//!
//! `crates/engine/src/injectors/uevr.rs` (`debug_cmd`) constructs the exact command line
//! that Proton runs inside the Wine prefix via `PROTON_REMOTE_DEBUG_CMD` (typically passing
//! `--exe <stem>` and two `--dll` flags: `openxr_loader.dll` followed by `UEVRBackend.dll`,
//! mapped onto Wine's `Z:\` drive). Keeping parsing and error formatting in a pure, OS-agnostic
//! module lets integration tests verify byte-for-byte compatibility between the Linux engine's
//! generated command line and the Windows injector's parser on Linux CI without invoking Wine.
//!
//! # Frozen Contract
//!
//! Exit codes (`2`..=`5`) and the `flat3d-uevr-inject: error[<token>] <msg>; fix: <fix>` error
//! line layout are locked by `crates/uevr-inject/tests/args.rs` so log parsers and diagnostic
//! tools can classify failures unambiguously.

/// Identifies which Windows process inside the Proton prefix should receive the injected DLLs.
pub enum Target {
    /// Match a running process by executable stem (without `.exe` or directory components),
    /// preferring Unreal shipping binaries under `\Binaries\Win64\` via [`crate::pick::Waiter`].
    Exe(String),
    /// Inject directly into a known, non-zero Win32 process ID without process-name polling.
    Pid(u32),
}

/// Validated configuration for one `flat3d-uevr-inject` invocation.
///
/// # Invariants
///
/// - `target` specifies either a validated process stem (no slashes, non-empty, not `.` or `..`,
///   trailing `.exe` stripped) or a strictly positive Win32 PID (`> 0`).
/// - `dlls` is non-empty, preserves exact CLI order (critical because `openxr_loader.dll` must
///   load into the game before `UEVRBackend.dll` resolves imports against it), and every entry
///   starts with an ASCII drive letter and `:\` (e.g. `Z:\...`).
pub struct Args {
    /// Process target (`--exe` stem or `--pid` numeric identifier).
    pub target: Target,
    /// Seconds to sleep *after* the target PID is found and *before* injecting DLLs, giving
    /// Unreal Engine's renderer (D3D11/D3D12 RHI) time to initialize its swapchain.
    pub delay_s: u64,
    /// Maximum seconds to poll ToolHelp process snapshots when waiting for `Target::Exe` to
    /// appear before failing with [`EXIT_NO_GAME`]. Unused when `target` is `Target::Pid`.
    pub wait_s: u64,
    /// Ordered list of absolute Windows DLL paths (`<Drive>:\...`) to load via `LoadLibraryW`.
    pub dlls: Vec<String>,
}

/// Default post-discovery settle delay (`15` seconds) when `--delay` is omitted.
pub const DEFAULT_DELAY_S: u64 = 15;

/// Default process-discovery timeout (`120` seconds) when `--wait` is omitted.
pub const DEFAULT_WAIT_S: u64 = 120;

/// Exit code (`2`) returned on invalid CLI flags, missing values, or malformed paths.
pub const EXIT_USAGE: u8 = 2;

/// Exit code (`3`) returned if the Linux host binary is executed directly instead of `.exe` under Proton.
pub const EXIT_NOT_WINDOWS: u8 = 3;

/// Exit code (`4`) returned when `--exe <stem>` does not appear within `wait_s` seconds.
pub const EXIT_NO_GAME: u8 = 4;

/// Exit code (`5`) returned when Win32 snapshot, memory allocation, remote thread creation, or
/// post-injection module verification fails.
pub const EXIT_INJECT: u8 = 5;

/// Frozen usage synopsis emitted as the `fix` hint on [`EXIT_USAGE`] errors.
pub const USAGE: &str = "usage: flat3d-uevr-inject (--exe <stem> | --pid <n>) [--delay <secs>] [--wait <secs>] --dll <path> [--dll <path>]...";

/// Checks whether `value` begins with a classic Win32 drive-root prefix (`<A-Za-z>:\`).
///
/// # Edge Cases
///
/// - Rejects relative paths (`foo.dll`), POSIX paths (`/c/foo.dll`), forward-slash drive paths
///   (`Z:/foo.dll`), and UNC paths (`\\server\share\foo.dll`). Under Proton, host Linux cache
///   files are always exposed via Wine's `Z:\` drive with backslash separators, and requiring
///   an absolute `<Drive>:\` path guarantees `LoadLibraryW` inside the target process never
///   resolves relative to the game's working directory.
fn is_absolute_windows_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\'
}

/// Normalizes a `--exe` argument by stripping an optional ASCII case-insensitive `.exe` suffix
/// and rejecting directory traversal or path separators.
///
/// # Inputs / Outputs
///
/// - `value`: Raw string following `--exe` (e.g. `"SWZeroCompany"` or `"Ace7Game.EXE"`).
/// - Returns `Ok(stem)` preserving original casing of the stem, or `Err(reason)` if the stem
///   is empty, `.` or `..`, or contains `/` or `\`.
fn exe_stem(value: &str) -> Result<String, String> {
    let suffix_start = value.len().saturating_sub(4);
    let stem = if value
        .get(suffix_start..)
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".exe"))
    {
        value.get(..suffix_start).unwrap_or(value)
    } else {
        value
    };
    if stem.is_empty() || stem.contains(['/', '\\']) || stem == "." || stem == ".." {
        return Err("--exe must be a process stem, optionally ending in .exe".into());
    }
    Ok(stem.to_owned())
}

/// Parses command-line arguments (excluding `argv[0]`) into a validated [`Args`] struct.
///
/// # Grammar & Invariants
///
/// - Every option uses space-separated `--flag <value>` syntax; `--flag=value` is rejected so
///   tokenization matches `uevr::debug_cmd` one-to-one.
/// - Exactly one of `--exe <stem>` or `--pid <n>` (`n > 0`) must be given; neither may repeat.
/// - `--delay <secs>` and `--wait <secs>` are optional (`0` is valid for immediate injection),
///   may appear at most once each, and default to [`DEFAULT_DELAY_S`] and [`DEFAULT_WAIT_S`].
/// - `--dll <path>` must appear one or more times; paths are preserved byte-for-byte in the
///   exact order supplied.
/// - Any token starting with `"--"` in a value slot is treated as a missing value for the
///   preceding flag (which also rejects negative numbers such as `--wait -1` via `u64::from_str`).
pub fn parse(argv: &[String]) -> Result<Args, String> {
    let mut exe = None;
    let mut pid = None;
    let mut delay_s = None;
    let mut wait_s = None;
    let mut dlls = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let flag = argv[i].as_str();
        if flag.contains('=') {
            return Err(format!(
                "flags take their value in the next argument: {flag}"
            ));
        }
        i += 1;
        let value = match flag {
            "--exe" | "--pid" | "--delay" | "--wait" | "--dll" => {
                let Some(value) = argv.get(i) else {
                    return Err(format!("missing value for {flag}"));
                };
                if value.starts_with("--") {
                    return Err(format!("missing value for {flag}"));
                }
                i += 1;
                value
            }
            _ => return Err(format!("unknown flag: {flag}")),
        };
        match flag {
            "--exe" => {
                if exe.is_some() {
                    return Err("--exe may appear only once".into());
                }
                exe = Some(exe_stem(value)?);
            }
            "--pid" => {
                if pid.is_some() {
                    return Err("--pid may appear only once".into());
                }
                let parsed = value
                    .parse::<u32>()
                    .map_err(|_| "--pid must be a positive u32")?;
                if parsed == 0 {
                    return Err("--pid must be greater than zero".into());
                }
                pid = Some(parsed);
            }
            "--delay" => {
                if delay_s.is_some() {
                    return Err("--delay may appear only once".into());
                }
                delay_s = Some(value.parse::<u64>().map_err(|_| "--delay must be a u64")?);
            }
            "--wait" => {
                if wait_s.is_some() {
                    return Err("--wait may appear only once".into());
                }
                wait_s = Some(value.parse::<u64>().map_err(|_| "--wait must be a u64")?);
            }
            "--dll" => {
                if !is_absolute_windows_path(value) {
                    return Err(format!("--dll requires an absolute Windows path: {value}"));
                }
                dlls.push(value.clone());
            }
            _ => unreachable!(),
        }
    }
    let target = match (exe, pid) {
        (Some(stem), None) => Target::Exe(stem),
        (None, Some(pid)) => Target::Pid(pid),
        (Some(_), Some(_)) => return Err("choose exactly one of --exe or --pid".into()),
        (None, None) => return Err("one of --exe or --pid is required".into()),
    };
    if dlls.is_empty() {
        return Err("at least one --dll is required".into());
    }
    Ok(Args {
        target,
        delay_s: delay_s.unwrap_or(DEFAULT_DELAY_S),
        wait_s: wait_s.unwrap_or(DEFAULT_WAIT_S),
        dlls,
    })
}

/// Formats a single-line diagnostic in the frozen format expected by Proton logs and tests:
/// `flat3d-uevr-inject: error[<token>] <msg>; fix: <fix>`.
pub fn error_line(token: &str, msg: &str, fix: &str) -> String {
    format!("flat3d-uevr-inject: error[{token}] {msg}; fix: {fix}")
}
