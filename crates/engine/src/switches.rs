//! Per-game 3D switches stored in `~/.config/flat3d/settings`.

use std::collections::BTreeSet;
use std::io;
use std::path::Path;

const HEADER: &str = "flat3d-settings 1";

/// Per-game switches. Every game is on by default; only games switched off are stored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    pub off: BTreeSet<u32>,
}

impl Settings {
    /// A game is on unless its appid is in the off set.
    pub fn game_on(&self, appid: u32) -> bool {
        !self.off.contains(&appid)
    }

    /// Switch a game on (removes it from the off set) or off (adds it).
    pub fn set_game(&mut self, appid: u32, on: bool) {
        if on {
            self.off.remove(&appid);
        } else {
            self.off.insert(appid);
        }
    }
}

/// The text written to `~/.config/flat3d/settings`.
pub fn settings_text(s: &Settings) -> String {
    let mut out = String::new();
    out.push_str(HEADER);
    out.push('\n');
    for appid in &s.off {
        out.push_str(&format!("game-off\t{appid}\n"));
    }
    out
}

/// Read the settings text. Missing/wrong headers give defaults; unknown legacy lines are skipped.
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

/// Read settings, using defaults when the file has not been created yet.
pub fn read_settings(path: &Path) -> Result<Settings, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(parse_settings(&text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

/// Atomically persist settings.
pub fn write_settings(path: &Path, settings: &Settings) -> io::Result<()> {
    crate::fsx::write_atomic(path, settings_text(settings).as_bytes())
}
