//! Ephemeral per-launch session records (`RunRecord`) written by `flat3d-run` under
//! `$XDG_RUNTIME_DIR/flat3d/runs/run-<pid>.txt`.
//!
//! # Architectural Role & On-Disk Format
//! Because the post-X1 engine uses no background daemon, `flat3d-run` records active game launches
//! as small, self-identifying tab-separated files inside the tmpfs runtime directory resolved by
//! [`crate::state::run_record_path`]:
//!
//! ```text
//! flat3d-run 1
//! appid    2651280
//! pid      41820
//! mode     3d
//! ```
//!
//! Because `flat3d-run` replaces its own process image (`execvp`) with the Steam/Proton launcher
//! command, `pid` remains the PID of the top-level game wrapper process for the lifetime of the
//! session. Callers (such as UI status probes or test harnesses) check liveness via an injectable
//! `alive(pid)` predicate in [`running_modes`] so stale `run-<pid>.txt` files left behind by hard
//! crashes or power loss are ignored without requiring cleanup hooks.

/// Rendering presentation mode chosen by [`crate::wrapper`] for a launched game process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunMode {
    /// Game was launched with stereo route overrides active (`3840x1080` Full-SBS 3D output for
    /// Xreal One Pro glasses).
    ThreeD,
    /// Game was launched unmodified in standard 2D mode (for example when its per-game switch is
    /// off, no recipe is ready, or route setup fell back to flat).
    Flat,
}

/// Metadata snapshot for a single game launch written to `runs/run-<pid>.txt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunRecord {
    /// Steam application ID of the launched game (`SteamAppId` / `SteamGameId`).
    pub appid: u32,
    /// OS process ID of the `flat3d-run` wrapper (preserved across POSIX `exec` into the game).
    pub pid: u32,
    /// Whether the session is running in Full-SBS [`RunMode::ThreeD`] or unmodified [`RunMode::Flat`].
    pub mode: RunMode,
}

impl RunRecord {
    /// Serializes this record into the versioned `flat3d-run 1` tab-separated wire format.
    ///
    /// Always ends with a trailing `'\n'` and writes keys in canonical `appid`, `pid`, `mode`
    /// order so atomic writes ([`crate::fsx::write_atomic`]) produce byte-identical output.
    pub fn to_text(&self) -> String {
        let mode = match self.mode {
            RunMode::ThreeD => "3d",
            RunMode::Flat => "flat",
        };
        format!(
            "flat3d-run 1\nappid\t{}\npid\t{}\nmode\t{}\n",
            self.appid, self.pid, mode
        )
    }
}

/// Parses a `flat3d-run 1` text blob back into a [`RunRecord`], returning `None` for corrupted,
/// truncated, or unrecognised files.
///
/// # Forward-Compatibility & Validation Rules
/// - The first line must match `"flat3d-run 1"` exactly; foreign or empty files in `runs/` yield
///   `None`.
/// - Blank lines and unknown `<key>\t<value>` extension lines are skipped gracefully so future
///   schema additions do not break existing readers.
/// - All three required keys (`appid`, `pid`, and `mode` in `{"3d", "flat"}`) must be present and
///   valid `u32` integers, or `None` is returned.
pub fn parse_run_record(text: &str) -> Option<RunRecord> {
    let mut lines = text.split('\n');
    if lines.next()? != "flat3d-run 1" {
        return None;
    }

    let mut appid = None;
    let mut pid = None;
    let mut mode = None;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once('\t') else {
            continue;
        };
        match key {
            "appid" => appid = Some(value.parse().ok()?),
            "pid" => pid = Some(value.parse().ok()?),
            "mode" => {
                mode = Some(match value {
                    "3d" => RunMode::ThreeD,
                    "flat" => RunMode::Flat,
                    _ => return None,
                })
            }
            _ => {}
        }
    }

    Some(RunRecord {
        appid: appid?,
        pid: pid?,
        mode: mode?,
    })
}

/// Summarizes `(any_live_3d, any_live_flat)` across a slice of parsed [`RunRecord`]s using a
/// caller-supplied process-liveness predicate `alive(pid)`.
///
/// Injecting `alive` keeps `runs.rs` pure and testable without `kill(pid, 0)` or `/proc/<pid>`
/// syscalls, while allowing simultaneous launches (for example a background launcher helper and an
/// active game) to report both booleans independently.
pub fn running_modes(records: &[RunRecord], alive: &dyn Fn(u32) -> bool) -> (bool, bool) {
    let three_d = records
        .iter()
        .any(|r| r.mode == RunMode::ThreeD && alive(r.pid));
    let flat = records
        .iter()
        .any(|r| r.mode == RunMode::Flat && alive(r.pid));
    (three_d, flat)
}
