//! Per-game 3D opt-out switches persisted in `~/.config/flat3d/settings`.
//!
//! # Architectural Role & Default-On Model
//! When `flat3d-run %command%` wraps a game's Steam launch options, the user expects verified 3D
//! games (`status == "works-now"`) to launch in 3D automatically whenever the Xreal One Pro
//! glasses are in `3840x1080` 3D mode—without having to manually opt every newly installed title
//! in. Consequently, **every game defaults to `on` (`true`)**, and `~/.config/flat3d/settings`
//! stores only the set of Steam `appid`s explicitly toggled `off` by the user in Desktop Mode
//! (`crates/app`), Game Mode (`decky/` via `flat3d-inject switch set <appid> off --json`), or the
//! CLI.
//!
//! # On-Disk Wire Format (`~/.config/flat3d/settings`)
//! A versioned, human-readable UTF-8 text file using a header line followed by tab-separated
//! `game-off\t<appid>` records in ascending `BTreeSet` order:
//!
//! ```text
//! flat3d-settings 1
//! game-off    502500
//! game-off    2651280
//! ```
//!
//! Updates are written via [`crate::fsx::write_atomic`] so power loss or concurrent UI reads never
//! observe a partially written file.

use std::collections::BTreeSet;
use std::io;
use std::path::Path;

/// Version magic line required at the top of `~/.config/flat3d/settings`.
const HEADER: &str = "flat3d-settings 1";

/// In-memory representation of `~/.config/flat3d/settings`.
///
/// Because switches default to enabled, `Settings::default()` has an empty `off` set (meaning all
/// games are enabled for 3D). Using a [`BTreeSet`] guarantees deterministic, sorted output in
/// [`settings_text`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    /// Sorted set of Steam `appid`s whose 3D switch has been explicitly turned off by the user.
    pub off: BTreeSet<u32>,
}

impl Settings {
    /// Returns `true` if 3D injection is enabled for `appid` (i.e. `appid` is *not* in
    /// [`Self::off`]).
    pub fn game_on(&self, appid: u32) -> bool {
        !self.off.contains(&appid)
    }

    /// Updates the per-game 3D switch for `appid` in memory: `on == true` removes `appid` from
    /// [`Self::off`] (restoring the default-on state), whereas `on == false` inserts `appid` into
    /// [`Self::off`].
    pub fn set_game(&mut self, appid: u32, on: bool) {
        if on {
            self.off.remove(&appid);
        } else {
            self.off.insert(appid);
        }
    }
}

/// Formats `s` into the canonical `flat3d-settings 1` file contents written to
/// `~/.config/flat3d/settings`.
///
/// Emits `HEADER` followed by one `game-off\t<appid>\n` line per disabled game in ascending
/// numeric `appid` order.
pub fn settings_text(s: &Settings) -> String {
    let mut out = String::new();
    out.push_str(HEADER);
    out.push('\n');
    for appid in &s.off {
        out.push_str(&format!("game-off\t{appid}\n"));
    }
    out
}

/// Parses `~/.config/flat3d/settings` content into [`Settings`] without failing on legacy keys.
///
/// # Migration & Resilience Rules
/// - If the file is empty or does not begin with `HEADER` (`"flat3d-settings 1"`), returns
///   [`Settings::default()`] (all games enabled) rather than blocking game launches.
/// - Unknown keys left over from pre-X1 releases (such as retired headset or global link keys) and
///   malformed non-`u32` `game-off` values are silently ignored so upgrading binaries over an
///   existing `~/.config/flat3d/settings` file never breaks startup.
pub fn parse_settings(text: &str) -> Settings {
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return Settings::default();
    }
    let mut s = Settings::default();
    for line in lines {
        let mut parts = line.split('\t');
        if let (Some("game-off"), Some(v)) = (parts.next(), parts.next()) {
            if let Ok(appid) = v.parse::<u32>() {
                s.off.insert(appid);
            }
        }
    }
    s
}

/// Reads and parses [`Settings`] from `path`, returning [`Settings::default()`] when `path` does
/// not exist yet (first boot before the user has toggled any switch).
///
/// Surfaces real filesystem errors (such as `PermissionDenied` or `path` being a directory) as a
/// `"<path>: <error>"` diagnostic string so callers can map them to `ApiError("io", ...)`.
pub fn read_settings(path: &Path) -> Result<Settings, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(parse_settings(&text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

/// Atomically persists `settings` to `path` (creating `~/.config/flat3d` if missing) via
/// [`crate::fsx::write_atomic`].
pub fn write_settings(path: &Path, settings: &Settings) -> io::Result<()> {
    crate::fsx::write_atomic(path, settings_text(settings).as_bytes())
}
