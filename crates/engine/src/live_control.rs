//! Per-game live 3D control record shared by the faces and the running stereo route
//! (`SPEC.md` M41, ruling 79).
//!
//! # Architectural Role
//! While a 3D-ready game runs on its stereo route (`flat3d-run %command%`, `SPEC.md` M9), the
//! Decky panel and the Desktop Mode app show a depth slider (3DS style; `0` is flat), a 3D switch,
//! and an SBS switch for that game. Rather than keeping a background service (ruling 61), the
//! faces write **one small text file per game** and the running route reads it directly:
//! - The file lives at a fixed, persistent XDG data path (`<data>/live/steam-<appid>.txt` or
//!   `<data>/live/epic-<name>.txt`) that a Proton game reads through Wine's `Z:` drive.
//! - At launch, [`crate::wrapper`] passes the record's Wine path and saved depth to the route
//!   through [`LIVE_CONTROL_ENV`] / [`LIVE_DEPTH_ENV`], so the game's last depth survives a
//!   relaunch (M41).
//! - Each face change bumps the record's monotonic `seq` counter so the running route can tell a
//!   newer control record from the one it started with.
//!
//! # On-Disk `flat3d-live 1` Wire Format
//! Plain UTF-8, one tab-separated `key\tvalue` row per setting after a version header:
//! ```text
//! flat3d-live 1
//! depth<TAB>40
//! stereo-3d<TAB>1
//! sbs<TAB>1
//! seq<TAB>3
//! ```
//! Reading is deliberately forgiving: a missing file, an unknown header, or a malformed value is
//! treated as the record's default (all controls on, depth from the recipe) so a damaged control
//! file can never block a game launch.

use crate::api::{self, ApiError};
use crate::paths::EnginePaths;
use crate::recipes::{self, DepthRange, StoreKey};
use std::io;
use std::path::{Path, PathBuf};

/// Version magic line required at the top of every live control record file.
pub const HEADER: &str = "flat3d-live 1";

/// Subdirectory of `<data>` holding one live control record per game.
pub const DIR: &str = "live";

/// Environment variable name carrying the record's Wine `Z:` path to the running route.
pub const LIVE_CONTROL_ENV: &str = "FLAT3D_LIVE_CONTROL";

/// Environment variable name carrying the saved depth value to the running route.
pub const LIVE_DEPTH_ENV: &str = "FLAT3D_LIVE_DEPTH";

/// In-memory per-game live control state (`depth`, `stereo_3d`, `sbs`, and a monotonic `seq`).
///
/// `depth` is an integer from `0` to the recipe's `depth-max`; `0` renders the centre view in both
/// halves (flat). [`Self::seq`] starts at `0` and is bumped by every [`Self::set_depth`],
/// [`Self::set_stereo_3d`], or [`Self::set_sbs`] call so it never decreases across relaunches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveControl {
    /// Current depth slider value (`0` is flat).
    pub depth: u32,
    /// `true` while the game draws side-by-side 3D (`stereo_3d` control record field).
    pub stereo_3d: bool,
    /// `true` while the route draws its side-by-side picture; `false` asks for the flat picture.
    pub sbs: bool,
    /// Monotonic change counter, bumped by every control change.
    pub seq: u64,
}

impl LiveControl {
    /// Build a record with `depth` and both switches on, at change counter `0`.
    pub fn new(depth: u32) -> Self {
        Self {
            depth,
            stereo_3d: true,
            sbs: true,
            seq: 0,
        }
    }

    /// Set the depth slider to `depth`, clamped to `range`, and bump [`Self::seq`].
    pub fn set_depth(&mut self, depth: u32, range: &DepthRange) {
        self.depth = clamp(depth, range);
        self.seq = self.seq.saturating_add(1);
    }

    /// Turn the in-game 3D switch on or off and bump [`Self::seq`].
    pub fn set_stereo_3d(&mut self, on: bool) {
        self.stereo_3d = on;
        self.seq = self.seq.saturating_add(1);
    }

    /// Turn the in-game SBS switch on or off and bump [`Self::seq`].
    pub fn set_sbs(&mut self, on: bool) {
        self.sbs = on;
        self.seq = self.seq.saturating_add(1);
    }
}

/// Clamp `value` into `range` (`depth-min`..=`depth-max`).
pub fn clamp(value: u32, range: &DepthRange) -> u32 {
    value.max(range.min).min(range.max)
}

/// Formats one game's record file name (`steam-<appid>.txt` or `epic-<name>.txt`).
///
/// The Epic name is sanitized to ASCII letters, digits, `'.'`, `'_'`, and `'-'` so the file stays
/// openable from a Windows process through Wine's `Z:` drive.
pub fn record_name(key: &StoreKey) -> String {
    match key {
        StoreKey::Steam(appid) => format!("steam-{appid}.txt"),
        StoreKey::Epic(name) => format!("epic-{}.txt", sanitize(name)),
        StoreKey::Native(id) => format!("native-{}.txt", sanitize(id)),
    }
}

/// Computes the per-game record path under the live control directory `dir`.
pub fn record_path(dir: &Path, key: &StoreKey) -> PathBuf {
    dir.join(record_name(key))
}

/// Serializes a record into the canonical `flat3d-live 1` file text.
pub fn text(record: &LiveControl) -> String {
    format!(
        "{HEADER}\ndepth\t{}\nstereo-3d\t{}\nsbs\t{}\nseq\t{}\n",
        record.depth,
        flag(record.stereo_3d),
        flag(record.sbs),
        record.seq,
    )
}

/// Parses a `flat3d-live 1` payload, falling back to the default record on any header/value issue.
pub fn parse(text: &str) -> LiveControl {
    let mut record = LiveControl::new(0);
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return record;
    }
    for line in lines {
        let Some((key, value)) = line.split_once('\t') else {
            continue;
        };
        let value = value.trim();
        match key {
            "depth" => {
                if let Ok(depth) = value.parse::<u32>() {
                    record.depth = depth;
                }
            }
            "stereo-3d" => {
                if let Some(on) = parse_flag(value) {
                    record.stereo_3d = on;
                }
            }
            "sbs" => {
                if let Some(on) = parse_flag(value) {
                    record.sbs = on;
                }
            }
            "seq" => {
                if let Ok(seq) = value.parse::<u64>() {
                    record.seq = seq;
                }
            }
            _ => {}
        }
    }
    record
}

/// Reads one record file, returning `Ok(None)` when it does not exist yet.
pub fn read(path: &Path) -> io::Result<Option<LiveControl>> {
    match crate::fsx::read_opt(path)? {
        Some(text) => Ok(Some(parse(&text))),
        None => Ok(None),
    }
}

/// Atomically writes `record` to `path` via [`crate::fsx::write_atomic`].
pub fn write(path: &Path, record: &LiveControl) -> io::Result<()> {
    crate::fsx::write_atomic(path, text(record).as_bytes())
}

/// Reads the record for `path`, or builds a fresh default from `range` when it is missing.
///
/// The returned depth is always clamped into `range` so a recipe's tightened `depth-max` is honored
/// even when an older record still holds a larger value.
pub fn read_or(path: &Path, range: &DepthRange) -> LiveControl {
    let mut record = read(path)
        .ok()
        .flatten()
        .unwrap_or_else(|| LiveControl::new(range.default));
    record.depth = clamp(record.depth, range);
    record
}

/// Maps an absolute Linux path to its Wine `Z:`-drive spelling (`/a/b` -> `Z:\a\b`).
pub fn wine_path(path: &Path) -> String {
    format!("Z:{}", path.to_string_lossy().replace('/', "\\"))
}

/// Resolves the recipe's depth range for `key`, falling back to [`DepthRange::default`] when the
/// game has no readable recipe.
pub fn recipe_range(paths: &EnginePaths, key: &StoreKey) -> DepthRange {
    recipes::find_recipe(&paths.recipe_dirs, key)
        .ok()
        .flatten()
        .and_then(|(_, text)| recipes::parse_recipe_keyed(key.clone(), &text).ok())
        .map(|recipe| recipe.depth)
        .unwrap_or_default()
}

/// Builds the per-game live state returned by the `control get` / `control set` commands.
pub fn state(paths: &EnginePaths, key: &StoreKey) -> Result<api::LiveControlState, ApiError> {
    let range = recipe_range(paths, key);
    let record = read_or(&record_path(&paths.live_dir(), key), &range);
    Ok(state_of(key, &record))
}

/// Applies a `control set` change to `key`'s record and persists it, returning the new state.
///
/// At least one of `depth`, `stereo_3d`, or `sbs` is expected; each applied change bumps the
/// monotonic change counter.
pub fn set(
    paths: &EnginePaths,
    key: &StoreKey,
    depth: Option<u32>,
    stereo_3d: Option<bool>,
    sbs: Option<bool>,
) -> Result<api::LiveControlState, ApiError> {
    let range = recipe_range(paths, key);
    let path = record_path(&paths.live_dir(), key);
    let mut record = read_or(&path, &range);
    if let Some(depth) = depth {
        record.set_depth(depth, &range);
    }
    if let Some(on) = stereo_3d {
        record.set_stereo_3d(on);
    }
    if let Some(on) = sbs {
        record.set_sbs(on);
    }
    write(&path, &record).map_err(|e| ApiError::new("io", &format!("{}: {e}", path.display())))?;
    Ok(state_of(key, &record))
}

/// Returns the launch-time environment entries that hand `key`'s saved depth and record path to
/// the running route, materializing a default record on first launch and re-arming `stereo_3d` /
/// `sbs` so a transient mid-game `F8 -> 2D` toggle from an earlier session never forces the next
/// 3D launch into 2D (`#553`, ruling 80).
///
/// Best-effort: if the record cannot be written, the path and clamped depth are still returned so a
/// launch is never blocked by a control-record I/O error.
pub fn launch_env(
    paths: &EnginePaths,
    key: &StoreKey,
    range: &DepthRange,
) -> Vec<(String, String)> {
    let path = record_path(&paths.live_dir(), key);
    let mut record = read_or(&path, range);
    let needs_write = !path.exists() || !record.stereo_3d || !record.sbs;
    if !record.stereo_3d {
        record.set_stereo_3d(true);
    }
    if !record.sbs {
        record.set_sbs(true);
    }
    if needs_write {
        let _ = write(&path, &record);
    }
    vec![
        (LIVE_CONTROL_ENV.to_string(), wine_path(&path)),
        (LIVE_DEPTH_ENV.to_string(), record.depth.to_string()),
    ]
}

/// Projects an internal [`LiveControl`] into the wire-level [`api::LiveControlState`] DTO.
fn state_of(key: &StoreKey, record: &LiveControl) -> api::LiveControlState {
    api::LiveControlState {
        store_key: key.to_string(),
        depth: record.depth,
        stereo_3d: record.stereo_3d,
        sbs: record.sbs,
        seq: record.seq,
    }
}

/// Sanitizes a store key fragment into a Windows-safe file name component.
fn sanitize(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// Encodes a boolean as the record's `"1"` / `"0"` wire token.
fn flag(value: bool) -> &'static str {
    if value {
        "1"
    } else {
        "0"
    }
}

/// Decodes a `"1"` / `"0"` (or `"on"` / `"off"`, `"true"` / `"false"`) record flag.
fn parse_flag(value: &str) -> Option<bool> {
    match value {
        "1" | "on" | "true" => Some(true),
        "0" | "off" | "false" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("flat3d-live-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_record_round_trips_and_its_counter_never_decreases() {
        let dir = scratch("roundtrip");
        let key = StoreKey::Steam(2651280);
        let path = record_path(&dir, &key);

        let fresh = read_or(&path, &DepthRange::default());
        assert_eq!(fresh, LiveControl::new(0));

        let mut record = fresh;
        record.set_depth(40, &DepthRange::default());
        record.set_sbs(false);
        write(&path, &record).unwrap();
        let first = read(&path).unwrap().unwrap();
        assert_eq!(first.depth, 40);
        assert!(!first.sbs);
        assert_eq!(first.seq, 2, "two changes bumped the counter twice");

        first.clone().set_stereo_3d(false);
        let mut again = read(&path).unwrap().unwrap();
        again.set_depth(10, &DepthRange::default());
        assert_eq!(again.seq, 3);
        assert!(again.seq > first.seq, "counter is monotonic");
    }

    #[test]
    fn saved_depth_survives_a_relaunch() {
        let dir = scratch("relaunch");
        let key = StoreKey::Steam(502500);
        let path = record_path(&dir, &key);
        let mut record = read_or(&path, &DepthRange::default());
        record.set_depth(70, &DepthRange::default());
        write(&path, &record).unwrap();

        // A relaunch reads the record again rather than resetting to the recipe default.
        let relaunched = read_or(&path, &DepthRange::default());
        assert_eq!(relaunched.depth, 70);
        assert_eq!(relaunched.seq, record.seq);
    }

    #[test]
    fn depth_is_clamped_to_the_recipe_range() {
        let range = DepthRange {
            min: 10,
            max: 60,
            default: 30,
        };
        let mut record = LiveControl::new(range.default);
        record.set_depth(999, &range);
        assert_eq!(record.depth, 60);
        record.set_depth(0, &range);
        assert_eq!(record.depth, 10);
    }

    #[test]
    fn wine_path_uses_the_z_drive() {
        assert_eq!(
            wine_path(Path::new("/tmp/flat3d/live/s.txt")),
            "Z:\\tmp\\flat3d\\live\\s.txt"
        );
    }

    #[test]
    fn epic_record_names_are_windows_safe() {
        assert_eq!(record_name(&StoreKey::Steam(870780)), "steam-870780.txt");
        assert_eq!(
            record_name(&StoreKey::Epic("Alan Wake 2 / X".into())),
            "epic-Alan-Wake-2---X.txt"
        );
    }

    #[test]
    fn a_damaged_record_reads_as_the_default() {
        assert_eq!(parse("not our header\ndepth\t5\n"), LiveControl::new(0));
        let record = parse("flat3d-live 1\ndepth\tbad\nseq\tnot-a-number\n");
        assert_eq!(record, LiveControl::new(0));
    }
}
