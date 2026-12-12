//! Alan Wake 2 (Remedy Northlight engine) reversible renderer patching and `version.dll` staging.
//!
//! # Architectural Purpose
//! Remedy's Northlight engine in *Alan Wake 2* (`Route::Aw2`, M32 / W6) uses a custom Direct3D 12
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
//!   the game's [`Journal`]. If `.flat3d-aw2` already exists when [`apply`] is called, [`apply`]
//!   returns an empty [`Journal`] as a safe no-op so the original first-apply change journal
//!   remains the authoritative flat recovery point.
//! - **Stale-Backup Refusal**: Before writing anything, verifies neither `renderer.ini.flat3d-backup`
//!   nor `version.dll.flat3d-backup` already exists (`refused:`), preventing an orphaned backup
//!   from an unrecorded state from being clobbered.
//! - **Atomic Replacement & Unified Rollback**: Backs up `renderer.ini` and writes the
//!   pretty-printed JSON update via [`Journal::write_file`], stages `proxy_source` into
//!   `version.dll` via [`Journal::copy_file`], and writes `.flat3d-aw2`. Any mid-flight error
//!   invokes [`crate::undo::rollback`] to reverse recorded entries in reverse order.

use crate::injectors::{ApplyContext, RouteEnv, RouteHandler};
use crate::recipes::RouteSettings;
use crate::undo::{self, Journal};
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
    fn apply(&self, _ctx: &ApplyContext<'_>) -> Result<(Journal, RouteEnv), String> {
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
/// both staged; recorded in [`Journal::entries`] so `undo` removes it automatically.
const MARKER: &str = ".flat3d-aw2";

/// Filename suffix appended to `renderer.ini` and any pre-existing `version.dll` when saving flat
/// recovery backups alongside the originals.
const BACKUP_SUFFIX: &str = ".flat3d-backup";

/// Stage Alan Wake 2's stereo `renderer.ini` settings in `prefix` and install `proxy_source` as
/// `<game_dir>/version.dll`, returning a [`Journal`] capturing every created or replaced file.
///
/// If `<game_dir>/.flat3d-aw2` is already present, returns an empty [`Journal`] immediately
/// without modifying files so the initial apply's journal stays intact.
///
/// # Errors
/// Returns coded error strings:
/// - `"not-found: ..."` when `proxy_source` does not exist as a regular file,
/// - `"refused: ..."` when `.flat3d-backup` files exist without the `.flat3d-aw2` marker,
/// - `"bad-recipe: ..."` when `renderer.ini` is not valid JSON or its root value is not a JSON object,
/// - `"io: ..."` when reading, backing up, or writing files fails (after running [`undo::rollback`]).
pub fn apply(
    appid: u32,
    game_dir: &Path,
    prefix: &Path,
    proxy_source: &Path,
) -> Result<Journal, String> {
    let marker = game_dir.join(MARKER);
    if marker.exists() {
        return Ok(Journal::steam(appid));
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

    let mut journal = Journal::steam(appid);
    let result = (|| {
        journal
            .write_file(&renderer, &updated, &backup_path(&renderer))
            .map_err(|e| io_error("write", &renderer, e))?;
        journal
            .copy_file(proxy_source, &proxy, &backup_path(&proxy))
            .map_err(|e| io_error("install", &proxy, e))?;
        fs::write(&marker, b"flat3d-aw2\n").map_err(|e| io_error("write", &marker, e))?;
        journal.record_created_file(marker.clone());
        Ok::<(), String>(())
    })();
    if let Err(error) = result {
        undo::rollback(&journal);
        return Err(error);
    }
    Ok(journal)
}

/// Compute the sibling backup path `<path>.flat3d-backup` for a target file.
fn backup_path(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}{}", path.to_string_lossy(), BACKUP_SUFFIX))
}

/// Format an I/O error with the `"io: cannot <action> <path>: <error>"` coded prefix expected by
/// [`crate::injectors::string_api_error`].
fn io_error(action: &str, path: &Path, error: std::io::Error) -> String {
    format!("io: cannot {action} {}: {error}", path.display())
}
