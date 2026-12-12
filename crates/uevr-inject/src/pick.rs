//! Pure target-process selection and loaded-module matching for Unreal Engine games.
//!
//! # Why Unreal Games Need Two-Tier Process Selection
//!
//! Packaged Unreal Engine 4 and 5 games commonly ship *two* executables sharing the exact same
//! filename stem:
//! 1. A small root bootstrapper/launcher stub at `<GameRoot>\<Project>.exe`, which sets up
//!    command-line flags or redistributables and immediately spawns the real engine binary.
//! 2. The actual 64-bit Unreal shipping executable at
//!    `<GameRoot>\<Project>\Binaries\Win64\<Project>.exe` (or `*-Win64-Shipping.exe`).
//!
//! Injecting `UEVRBackend.dll` into the short-lived root bootstrapper fails or vanishes when
//! the bootstrapper exits, whereas some Unreal titles (such as ACE COMBAT 7) ship a single
//! monolithic `.exe` directly at the install root with *no* `\Binaries\Win64\` child!
//!
//! [`choose`] and [`Waiter`] resolve both layouts cleanly without per-game flags:
//! - If a matching process under `\Binaries\Win64\` (`preferred == true`) is visible, [`Waiter`]
//!   selects it **immediately** (`0 ms` wait).
//! - If only a non-`\Binaries\Win64\` process with the matching stem is visible, [`Waiter`]
//!   holds off for [`FALLBACK_AFTER_S`] (`10` seconds) in case the `\Binaries\Win64\` child is
//!   about to spawn; if the same non-preferred PID persists continuously for 10 seconds,
//!   [`Waiter`] selects it as a single-exe Unreal game.

/// Candidate process matched by executable stem during a single ToolHelp snapshot scan.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Pick {
    /// Win32 process identifier (`th32ProcessID`).
    pub pid: u32,
    /// `true` when the process image path contains `\binaries\win64\` (ASCII case-insensitive),
    /// identifying Unreal Engine's real shipping executable rather than a root bootstrapper stub.
    pub preferred: bool,
}

/// Grace period (`10` seconds) that [`Waiter`] observes a non-`\Binaries\Win64\` matching PID
/// before accepting it as the real game executable (covering root-level Unreal builds like AC7).
pub const FALLBACK_AFTER_S: u64 = 10;

/// Extracts the filename stem from a Windows or POSIX process path, stripping directory
/// components (`\` and `/`) and an optional ASCII case-insensitive `.exe` extension.
///
/// Used both on full paths returned by `QueryFullProcessImageNameW` and on bare `szExeFile`
/// fallback names from `PROCESSENTRY32W`.
pub fn stem_of(path: &str) -> String {
    let basename = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let suffix_start = basename.len().saturating_sub(4);
    if basename
        .get(suffix_start..)
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".exe"))
    {
        basename.get(..suffix_start).unwrap_or(basename).to_owned()
    } else {
        basename.to_owned()
    }
}

/// Returns `true` if `path` resides inside an Unreal `\Binaries\Win64\` directory (normalizing
/// forward slashes to backslashes and matching ASCII case-insensitively).
fn is_preferred(path: &str) -> bool {
    path.replace('/', "\\")
        .to_ascii_lowercase()
        .contains("\\binaries\\win64\\")
}

/// Selects the best process matching `stem` (ASCII case-insensitive) from a `(pid, image_path)`
/// snapshot list.
///
/// # Selection Tie-Breaking Rules
///
/// - Exact stem match is required (`SWZeroCompanyLauncher.exe` does *not* match `SWZeroCompany`).
/// - Any preferred (`\Binaries\Win64\`) match beats all non-preferred matches, regardless of
///   ordering in `procs`.
/// - When multiple preferred matches (or multiple fallback matches with no preferred match) exist,
///   the **last** entry in `procs` wins — ToolHelp appends newer child processes later in the
///   snapshot list.
pub fn choose(procs: &[(u32, String)], stem: &str) -> Option<Pick> {
    let mut last = None;
    let mut last_preferred = None;
    for (pid, path) in procs {
        if !stem_of(path).eq_ignore_ascii_case(stem) {
            continue;
        }
        let pick = Pick {
            pid: *pid,
            preferred: is_preferred(path),
        };
        last = Some(pick);
        if pick.preferred {
            last_preferred = Some(pick);
        }
    }
    last_preferred.or(last)
}

/// Stateful state machine driven across periodic process snapshots to pick the target game PID.
///
/// Tracks `(pid, first_seen_ms)` for a non-preferred bootstrap candidate so transient launcher
/// processes that exit or spawn a `\Binaries\Win64\` child within [`FALLBACK_AFTER_S`] seconds
/// are never injected prematurely.
pub struct Waiter {
    /// Target executable stem without `.exe`.
    stem: String,
    /// `(pid, first_seen_ms)` of the currently observed non-preferred candidate, if any.
    nonpreferred: Option<(u32, u64)>,
}

impl Waiter {
    /// Creates a fresh [`Waiter`] watching for `stem` (without `.exe`).
    pub fn new(stem: &str) -> Waiter {
        Waiter {
            stem: stem.to_owned(),
            nonpreferred: None,
        }
    }

    /// Advances the selection state machine with a new process snapshot at monotonic `now_ms`
    /// (milliseconds elapsed since waiting began).
    ///
    /// # State Transitions & Edge Cases
    ///
    /// - **No match in `procs`**: Clears any remembered `nonpreferred` timer and returns `None`
    ///   (if a bootstrapper exited before spawning the child, the 10s timer resets cleanly).
    /// - **Preferred (`\Binaries\Win64\`) match**: Clears `nonpreferred` and returns
    ///   `Some(pick.pid)` immediately, even if a bootstrapper was previously being timed.
    /// - **Same non-preferred PID still alive**: Returns `Some(pid)` once
    ///   `now_ms.saturating_sub(first_seen_ms) >= FALLBACK_AFTER_S * 1000` (`10_000 ms`);
    ///   otherwise keeps waiting (`None`).
    /// - **Different non-preferred PID**: Replaces `nonpreferred` with `(pick.pid, now_ms)`,
    ///   restarting the 10-second window for the newly spawned process.
    pub fn step(&mut self, procs: &[(u32, String)], now_ms: u64) -> Option<u32> {
        let Some(pick) = choose(procs, &self.stem) else {
            self.nonpreferred = None;
            return None;
        };
        if pick.preferred {
            self.nonpreferred = None;
            return Some(pick.pid);
        }
        match self.nonpreferred {
            Some((pid, first_seen_ms)) if pid == pick.pid => {
                if now_ms.saturating_sub(first_seen_ms) >= FALLBACK_AFTER_S * 1000 {
                    Some(pid)
                } else {
                    None
                }
            }
            _ => {
                self.nonpreferred = Some((pick.pid, now_ms));
                None
            }
        }
    }
}

/// Checks whether the DLL at `dll_path` is already present in `modules` (the target process's
/// `MODULEENTRY32W::szModule` list) by comparing basenames ASCII case-insensitively.
///
/// Used twice in `win::run`:
/// 1. *Before* injection, making repeated runs idempotent (skipping any DLL already loaded).
/// 2. *After* `CreateRemoteThread(LoadLibraryW)` returns, confirming the loader actually mapped
///    the module into the target process.
pub fn has_module(modules: &[String], dll_path: &str) -> bool {
    let wanted = dll_path.rsplit(['\\', '/']).next().unwrap_or(dll_path);
    modules.iter().any(|module| {
        module
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(module)
            .eq_ignore_ascii_case(wanted)
    })
}
