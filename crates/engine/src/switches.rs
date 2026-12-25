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
    /// Sorted set of Steam `appid`s whose 3D switch has been explicitly turned on (for example,
    /// opting an `In-progress` `build` recipe into 3D testing, ruling 80).
    pub on: BTreeSet<u32>,
}

impl Settings {
    /// Returns `true` if 3D injection is enabled for `appid` under the default-on rule (`appid` is
    /// *not* in [`Self::off`]).
    pub fn game_on(&self, appid: u32) -> bool {
        !self.off.contains(&appid)
    }

    /// Status-aware 3D switch evaluation (ruling 80):
    /// - `"works-now"` (or unknown/`None` status) defaults to `true` unless in [`Self::off`].
    /// - `"build"` (`In-progress`) and other non-`works-now` tiers default to `false` unless
    ///   explicitly opted in via [`Self::on`].
    pub fn game_on_for_status(&self, appid: u32, status: Option<&str>) -> bool {
        if self.on.contains(&appid) {
            return true;
        }
        if self.off.contains(&appid) {
            return false;
        }
        matches!(status, None | Some("works-now"))
    }

    /// Returns `true` iff `appid` carries an explicit `game-on` opt-in record in [`Self::on`].
    pub fn explicit_opt_in(&self, appid: u32) -> bool {
        self.on.contains(&appid)
    }

    /// Updates the per-game 3D switch for a default-on game in memory: `on == true` removes `appid`
    /// from [`Self::off`], whereas `on == false` removes `appid` from [`Self::on`] and inserts it
    /// into [`Self::off`].
    pub fn set_game(&mut self, appid: u32, on: bool) {
        if on {
            self.off.remove(&appid);
        } else {
            self.on.remove(&appid);
            self.off.insert(appid);
        }
    }

    /// Status-aware switch setter (ruling 80):
    /// - For `"works-now"` (or `None`): `on == true` clears overrides (default on); `on == false`
    ///   records `game-off`.
    /// - For `"build"` (`In-progress`): `on == true` records `game-on`; `on == false` clears
    ///   `game-on` (without writing `game-off`, so future promotion to `"works-now"` defaults on).
    pub fn set_game_for_status(&mut self, appid: u32, on: bool, status: Option<&str>) {
        if matches!(status, None | Some("works-now")) {
            self.on.remove(&appid);
            if on {
                self.off.remove(&appid);
            } else {
                self.off.insert(appid);
            }
        } else {
            self.off.remove(&appid);
            if on {
                self.on.insert(appid);
            } else {
                self.on.remove(&appid);
            }
        }
    }
}

/// Formats `s` into the canonical `flat3d-settings 1` file contents written to
/// `~/.config/flat3d/settings`.
///
/// Emits `HEADER` followed by `game-off\t<appid>\n` and `game-on\t<appid>\n` lines in ascending
/// numeric `appid` order.
pub fn settings_text(s: &Settings) -> String {
    let mut out = String::new();
    out.push_str(HEADER);
    out.push('\n');
    for appid in &s.off {
        out.push_str(&format!("game-off\t{appid}\n"));
    }
    for appid in &s.on {
        if !s.off.contains(appid) {
            out.push_str(&format!("game-on\t{appid}\n"));
        }
    }
    out
}

/// Parses `~/.config/flat3d/settings` content into [`Settings`] without failing on legacy keys.
///
/// # Migration & Resilience Rules
/// - If the file is empty or does not begin with `HEADER` (`"flat3d-settings 1"`), returns
///   [`Settings::default()`] (all `works-now` games enabled) rather than blocking game launches.
/// - Unknown keys left over from pre-X1 releases (such as retired headset or global link keys) and
///   malformed non-`u32` values are silently ignored so upgrading binaries over an existing
///   `~/.config/flat3d/settings` file never breaks startup.
pub fn parse_settings(text: &str) -> Settings {
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return Settings::default();
    }
    let mut s = Settings::default();
    for line in lines {
        let mut parts = line.split('\t');
        match (parts.next(), parts.next()) {
            (Some("game-off"), Some(v)) => {
                if let Ok(appid) = v.parse::<u32>() {
                    s.on.remove(&appid);
                    s.off.insert(appid);
                }
            }
            (Some("game-on"), Some(v)) => {
                if let Ok(appid) = v.parse::<u32>() {
                    s.off.remove(&appid);
                    s.on.insert(appid);
                }
            }
            _ => {}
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
