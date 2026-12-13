//! Alan Wake 2 (Remedy Northlight engine) reversible renderer patching and `version.dll` staging
//! (`route: aw2`).
//!
//! # Architectural Purpose
//! Remedy's Northlight engine in *Alan Wake 2* (`route: aw2`, M32 / W6) uses a custom Direct3D 12
//! pipeline rather than Unreal Engine or Direct3D 11, so it cannot use UEVR or Geo-11. Instead,
//! stereoscopic Full-SBS rendering on Linux/Proton + Xreal One Pro requires two coordinated on-disk
//! changes before launch:
//! 1. **Northlight `renderer.ini` JSON Patching**: Inside the Proton prefix at
//!    `drive_c/users/steamuser/AppData/Local/Remedy/AlanWake2/renderer.ini` (which, despite the
//!    `.ini` extension, is a UTF-8 JSON object), screen-space post-processing and frame-generation
//!    passes that break stereo eye parity or introduce monocular temporal artifacts must be
//!    disabled:
//!    - `"m_eVSync": 0` (prevents half-rate VSync lock across dual-eye submission),
//!    - `"m_eMotionBlur": 0`, `"m_bFilmGrain": false`, `"m_bLensDistortion": false` (eliminates
//!      2D screen-space shaders that diverge between left and right views),
//!    - `"m_eFSRFGMode": 0`, `"m_eDLSSFGMode": 0` (disables optical-flow frame interpolation that
//!      is incompatible with stereo frame alternation / SBS composition).
//! 2. **Proxy `version.dll` Staging**: Copies the built stereo proxy `version.dll` into the game's
//!    install folder (`<game_dir>/version.dll`) so Windows DLL search order loads it automatically
//!    into the game process under Proton.
//!
//! # Idempotency, Backup Safety & Rollback Lifecycle ([`apply`])
//! - **Idempotency Marker (`.flat3d-aw2`)**: Placed last in `<game_dir>/.flat3d-aw2` and tracked in
//!   [`UndoRecord::created`]. If `.flat3d-aw2` already exists when [`apply`] is called, [`apply`]
//!   returns an empty [`UndoRecord`] as a safe no-op so the original first-apply undo journal
//!   remains the authoritative flat recovery point.
//! - **Stale-Backup Refusal**: Before writing anything, verifies neither `renderer.ini.flat3d-backup`
//!   nor `version.dll.flat3d-backup` already exists (`refused:`), preventing an orphaned backup
//!   from an unrecorded state from being clobbered.
//! - **Atomic Replacement & Reverse Rollback**: Backs up `renderer.ini`, atomically writes the
//!   pretty-printed JSON update via [`crate::fsx::write_atomic`], backs up any pre-existing
//!   `version.dll` (or records `version.dll` in `created`), copies `proxy_source` to `version.dll`,
//!   and writes `.flat3d-aw2`. Any mid-flight error invokes [`crate::undo::rollback`] to delete
//!   newly created files and restore backups in reverse order.

use crate::injectors::{ApplyContext, RouteEnv, RouteHandler};
use crate::recipes::RouteSettings;
use crate::undo::{Replaced, UndoRecord};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

/// [`RouteHandler`] implementation for Alan Wake 2's Northlight engine (`route: aw2`, `#434`).
pub struct Aw2Route;

/// Single static [`RouteHandler`] value exported by the Alan Wake 2 route module (`#434`).
pub static ROUTE: Aw2Route = Aw2Route;

impl RouteHandler for Aw2Route {
    /// Returns `"aw2"`, matched against `route: aw2` in `.recipe` files.
    fn id(&self) -> &'static str {
        "aw2"
    }

    /// Alan Wake 2 takes zero route-specific tuning keys in `.recipe` files.
    fn allowed_keys(&self) -> &'static [&'static str] {
        &[]
    }

    /// Rejects any non-empty route settings for `aw2`.
    fn check_settings(&self, settings: &RouteSettings) -> Result<(), String> {
        if settings.is_empty() {
            Ok(())
        } else {
            Err("route does not accept route settings".into())
        }
    }

    /// Alan Wake 2 ships its cross-compiled `version.dll` proxy locally without `packaging/pins`
    /// downloads.
    fn pins_to_fetch(&self, _settings: &RouteSettings) -> Vec<String> {
        Vec::new()
    }

    /// Reports the roadmap-tagged diagnostic when invoked through the Steam-folder `ensure_applied`
    /// path before Epic store game-folder discovery (`#450`) is wired.
    fn apply(&self, _ctx: &ApplyContext<'_>) -> Result<(UndoRecord, RouteEnv), String> {
        Err(
            "not-built: AW2 route needs the Epic store seam through ensure_applied: #450 (WP-31)"
                .into(),
        )
    }

    /// Returns an empty [`RouteEnv`] for Epic `user_settings.py` blocks (wrapped with baseline 3D
    /// Proton flags by [`crate::epic_user_settings::three_d_env`]).
    fn supports_epic_env(&self) -> Result<RouteEnv, String> {
        Ok(RouteEnv::default())
    }
}

/// Relative path inside a Proton prefix (`pfx/` root) to Alan Wake 2's JSON-formatted Northlight
/// renderer configuration file.
const RENDERER_REL: &str = "drive_c/users/steamuser/AppData/Local/Remedy/AlanWake2/renderer.ini";

/// Sentinel file written into `<game_dir>/.flat3d-aw2` once `renderer.ini` and `version.dll` are
/// both staged; recorded in `UndoRecord::created` so `undo` removes it automatically.
const MARKER: &str = ".flat3d-aw2";

/// Filename suffix appended to `renderer.ini` and any pre-existing `version.dll` when saving flat
/// recovery backups alongside the originals.
const BACKUP_SUFFIX: &str = ".flat3d-backup";

/// Stage Alan Wake 2's stereo `renderer.ini` settings in `prefix` and install `proxy_source` as
/// `<game_dir>/version.dll`, returning an [`UndoRecord`] capturing every created or replaced file.
///
/// If `<game_dir>/.flat3d-aw2` is already present, returns an empty [`UndoRecord`] immediately
/// without modifying files so the initial apply's undo record stays intact.
///
/// # Errors
/// Returns coded error strings:
/// - `"not-found: ..."` when `proxy_source` does not exist as a regular file,
/// - `"refused: ..."` when `.flat3d-backup` files exist without the `.flat3d-aw2` marker,
/// - `"bad-recipe: ..."` when `renderer.ini` is not valid JSON or its root value is not a JSON object,
/// - `"io: ..."` when reading, backing up, or writing files fails (after running
///   [`crate::undo::rollback`]).
pub fn apply(
    appid: u32,
    game_dir: &Path,
    prefix: &Path,
    proxy_source: &Path,
) -> Result<UndoRecord, String> {
    let marker = game_dir.join(MARKER);
    if marker.exists() {
        return Ok(empty_record(appid));
    }
    if !proxy_source.is_file() {
        return Err(format!(
            "not-found: AW2 proxy DLL is missing: {}",
            proxy_source.display()
        ));
    }

    let renderer = prefix.join(RENDERER_REL);
    let proxy = game_dir.join("version.dll");
    for path in [&renderer, &proxy] {
        if backup_path(path).exists() {
            return Err(format!(
                "refused: AW2 backup already exists: {}",
                backup_path(path).display()
            ));
        }
    }
    let original = fs::read(&renderer).map_err(|e| io_error("read", &renderer, e))?;
    let mut settings: Value = serde_json::from_slice(&original).map_err(|e| {
        format!(
            "bad-recipe: {}: invalid renderer JSON: {e}",
            renderer.display()
        )
    })?;
    let Some(object) = settings.as_object_mut() else {
        return Err(format!(
            "bad-recipe: {}: renderer settings are not an object",
            renderer.display()
        ));
    };
    object.insert("m_eVSync".into(), Value::from(0));
    object.insert("m_eMotionBlur".into(), Value::from(0));
    object.insert("m_bFilmGrain".into(), Value::from(false));
    object.insert("m_bLensDistortion".into(), Value::from(false));
    object.insert("m_eFSRFGMode".into(), Value::from(0));
    object.insert("m_eDLSSFGMode".into(), Value::from(0));
    let updated = serde_json::to_vec_pretty(&settings)
        .map_err(|e| format!("bad-recipe: cannot encode renderer settings: {e}"))?;

    let mut record = empty_record(appid);
    let result = (|| {
        backup_and_replace(&renderer, &original, &updated, &mut record)?;
        if proxy.exists() {
            let backup = backup_path(&proxy);
            fs::copy(&proxy, &backup).map_err(|e| io_error("back up", &proxy, e))?;
            record.replaced.push(Replaced {
                path: proxy.clone(),
                backup,
            });
        } else {
            record.created.push(proxy.clone());
        }
        fs::copy(proxy_source, &proxy).map_err(|e| io_error("install", &proxy, e))?;
        fs::write(&marker, b"flat3d-aw2\n").map_err(|e| io_error("write", &marker, e))?;
        record.created.push(marker.clone());
        Ok::<(), String>(())
    })();
    if let Err(error) = result {
        crate::undo::rollback(&record);
        return Err(error);
    }
    Ok(record)
}

/// Construct an empty [`UndoRecord`] initialized for `appid` with no recorded file mutations.
fn empty_record(appid: u32) -> UndoRecord {
    UndoRecord {
        appid,
        launch_options_before: String::new(),
        created: Vec::new(),
        replaced: Vec::new(),
        created_dirs: Vec::new(),
    }
}

/// Compute the sibling backup path `<path>.flat3d-backup` for a target file.
fn backup_path(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}{}", path.to_string_lossy(), BACKUP_SUFFIX))
}

/// Save `original` bytes to `<path>.flat3d-backup`, append a [`Replaced`] entry to `record` before
/// mutating `path` (so [`crate::undo::rollback`] restores `path` even if the atomic write fails),
/// and atomically replace `path` with `updated`.
fn backup_and_replace(
    path: &Path,
    original: &[u8],
    updated: &[u8],
    record: &mut UndoRecord,
) -> Result<(), String> {
    let backup = backup_path(path);
    fs::write(&backup, original).map_err(|e| io_error("back up", path, e))?;
    record.replaced.push(Replaced {
        path: path.to_path_buf(),
        backup,
    });
    crate::fsx::write_atomic(path, updated).map_err(|e| io_error("write", path, e))
}

/// Format an I/O error with the `"io: cannot <action> <path>: <error>"` coded prefix expected by
/// [`crate::injectors::string_api_error`].
fn io_error(action: &str, path: &Path, error: std::io::Error) -> String {
    format!("io: cannot {action} {}: {error}", path.display())
}
