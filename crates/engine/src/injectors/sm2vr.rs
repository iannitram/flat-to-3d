//! Marvel's Spider-Man 2 (`steam:2651280`, Insomniac Engine DX12) Full-SBS `version.dll` proxy and
//! `sm2vr-sbs.ini` staging (`route: sm2vr-sbs`, `#441`, `#442`, rulings 52, 64, 69, 70, 74, 75, 77).
//!
//! # Architectural Purpose
//! *Marvel's Spider-Man 2* (`Spider-Man2.exe` v`2.810.0.0`, Steam build `24651585`) uses Insomniac's
//! custom Direct3D 12 renderer and Coherent Gameface UI (`cohtml.WindowsDesktop.dll`), so neither
//! Unreal Engine VR (`uevr`) nor Direct3D 11 (`geo11`) applies. Instead, our OpenXR-free C++20
//! `howesjamie5-code/SM2VR` fork (`games/spiderman2/`, cross-compiled on Linux via
//! `tools/build-spidy.sh --install` into `<data_dir>/bin/sm2vr-sbs/version.dll`) runs in-process
//! beside `Spider-Man2.exe`:
//! 1. **Early Process Attach (`< 3 s`)**: Loaded via `WINEDLLOVERRIDES="version=n,b"` at startup to
//!    enlarge the engine's `512 MB` `RenderAlloc` ring (`0x2c6c110`) to `1024 MB` before scene init.
//! 2. **Dual Off-Screen Stereo Views**: Allocates two `1920x1080` off-screen `ViewContext` slots
//!    (`kind = 2`) with converged fixed-screen frustums (`sm2-ipd-mm`, `sm2-convergence-m`),
//!    identity head rotation (no head tracking), zero-RVA Halton(2,3) temporal AA, and mono
//!    bloom/flare suppression.
//! 3. **DirectX 12 `3840x1080` Full-SBS Composition**: Composites left (`x = [0..1920)`) and right
//!    (`x = [1920..3840)`) eye textures directly into the swapchain backbuffer prior to `Present`
//!    while unsetting `XR_RUNTIME_JSON` so no host VR runtime interferes with Proton.
//!
//! # Transactional Staging & Unified Rollback ([`apply_in`])
//! - Verifies `<data_dir>/bin/sm2vr-sbs/version.dll` exists (`not-found:` if missing).
//! - Refuses (`refused:`) if orphaned `version.dll.flat3d-backup` or `sm2vr-sbs.ini.flat3d-backup`
//!   files exist without `.flat3d-sm2vr-sbs`.
//! - Stages `<game_dir>/version.dll` via [`Journal::copy_file`], `<game_dir>/sm2vr-sbs.ini` via
//!   [`Journal::write_file`], and `<game_dir>/.flat3d-sm2vr-sbs` (`CreatedFile`), rolling back via
//!   [`crate::undo::rollback`] on any mid-flight I/O failure.

use crate::injectors::{ApplyContext, RouteEnv, RouteHandler};
use crate::recipes::RouteSettings;
use crate::undo::{self, Journal};
use std::fs;
use std::path::{Path, PathBuf};

/// Optional `.recipe` tuning keys accepted by `route: sm2vr-sbs`.
pub const SM2_KEYS: [&str; 2] = ["sm2-ipd-mm", "sm2-convergence-m"];

/// Default interpupillary camera separation in millimetres (`64.0 mm`).
pub const DEFAULT_IPD_MM: f32 = 64.0;

/// Minimum and maximum allowed values for `sm2-ipd-mm`.
pub const IPD_MM_RANGE: std::ops::RangeInclusive<f32> = 40.0..=85.0;

/// Default zero-parallax convergence distance in metres (`2.5 m`).
pub const DEFAULT_CONVERGENCE_M: f32 = 2.5;

/// Minimum and maximum allowed values for `sm2-convergence-m`.
pub const CONVERGENCE_M_RANGE: std::ops::RangeInclusive<f32> = 0.5..=20.0;

/// Relative path under `<paths.data>/` where `tools/build-spidy.sh --install` places `version.dll`.
pub const DLL_REL_PATH: &str = "bin/sm2vr-sbs/version.dll";

/// Per-game stereo configuration file staged beside `Spider-Man2.exe`.
pub const CONFIG_FILENAME: &str = "sm2vr-sbs.ini";

/// Idempotency marker written into `<game_dir>/.flat3d-sm2vr-sbs` and tracked in [`Journal`].
pub const MARKER_FILENAME: &str = ".flat3d-sm2vr-sbs";

/// Sibling backup suffix appended when preserving pre-existing game files.
const BACKUP_SUFFIX: &str = ".flat3d-backup";

/// Validated stereo tuning parameters written to `sm2vr-sbs.ini`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sm2Settings {
    /// Interpupillary camera separation in millimetres (`40.0..=85.0`, default `64.0`).
    pub ipd_mm: f32,
    /// Zero-parallax convergence plane distance in metres (`0.5..=20.0`, default `2.5`).
    pub convergence_m: f32,
}

impl Default for Sm2Settings {
    fn default() -> Self {
        Self {
            ipd_mm: DEFAULT_IPD_MM,
            convergence_m: DEFAULT_CONVERGENCE_M,
        }
    }
}

/// [`RouteHandler`] implementation for Marvel's Spider-Man 2 Full-SBS (`route: sm2vr-sbs`, `#441`).
pub struct Sm2vrSbsRoute;

/// Single static [`RouteHandler`] value exported by the Spider-Man 2 route module (`#441`).
pub static ROUTE: Sm2vrSbsRoute = Sm2vrSbsRoute;

impl RouteHandler for Sm2vrSbsRoute {
    /// Returns `"sm2vr-sbs"`, matched against `route: sm2vr-sbs` in `.recipe` files.
    fn id(&self) -> &'static str {
        "sm2vr-sbs"
    }

    /// Returns [`SM2_KEYS`] (`sm2-ipd-mm` and `sm2-convergence-m`, both optional).
    fn allowed_keys(&self) -> &'static [&'static str] {
        &SM2_KEYS
    }

    /// Validates optional `sm2-ipd-mm` (`40.0..=85.0`) and `sm2-convergence-m` (`0.5..=20.0`) values.
    fn check_settings(&self, settings: &RouteSettings) -> Result<(), String> {
        parse_settings(settings).map(|_| ())
    }

    /// Spider-Man 2 cross-compiles its GPL-3.0 `version.dll` locally via `tools/build-spidy.sh`
    /// without external `packaging/pins` downloads.
    fn pins_to_fetch(&self, _settings: &RouteSettings) -> Vec<String> {
        Vec::new()
    }

    /// Stages `<data>/bin/sm2vr-sbs/version.dll`, `sm2vr-sbs.ini`, and `.flat3d-sm2vr-sbs` into
    /// `<game.install_dir>` and returns the Proton DLL-override [`RouteEnv`].
    fn apply(&self, ctx: &ApplyContext<'_>) -> Result<(Journal, RouteEnv), String> {
        let Some(appid) = ctx.game.steam_appid() else {
            return Err(
                "not-built: the sm2vr-sbs route needs a Steam game folder: #356 (WP-31)".into(),
            );
        };
        let dll_source = ctx.paths.data.join(DLL_REL_PATH);
        apply_in(appid, &ctx.game.install_dir, &dll_source, ctx.settings)
    }
}

/// Parse and validate `sm2-*` [`RouteSettings`] into [`Sm2Settings`].
pub fn parse_settings(settings: &RouteSettings) -> Result<Sm2Settings, String> {
    let mut parsed = Sm2Settings::default();
    for (key, value) in settings {
        match key.as_str() {
            "sm2-ipd-mm" => {
                let v = value
                    .parse::<f32>()
                    .ok()
                    .filter(|n| n.is_finite() && IPD_MM_RANGE.contains(n))
                    .ok_or_else(|| format!("bad value for `{key}`: `{value}`"))?;
                parsed.ipd_mm = v;
            }
            "sm2-convergence-m" => {
                let v = value
                    .parse::<f32>()
                    .ok()
                    .filter(|n| n.is_finite() && CONVERGENCE_M_RANGE.contains(n))
                    .ok_or_else(|| format!("bad value for `{key}`: `{value}`"))?;
                parsed.convergence_m = v;
            }
            _ => return Err(format!("key `{key}` is not allowed for this route")),
        }
    }
    Ok(parsed)
}

/// Canonical launch-time [`RouteEnv`] for Spider-Man 2 Full-SBS under Proton.
pub fn route_env() -> RouteEnv {
    RouteEnv {
        env: vec![("WINEDLLOVERRIDES".into(), "version=n,b".into())],
        unset: vec!["XR_RUNTIME_JSON".into()],
        args: Vec::new(),
    }
}

/// Render deterministic `sm2vr-sbs.ini` contents for `Spider-Man2.exe` (`3840x1080` Full-SBS,
/// `1920x1080` per eye, ray tracing disabled on eye passes).
pub fn render_ini(cfg: Sm2Settings) -> String {
    format!(
        "# Generated by flat3d-inject (route: sm2vr-sbs)\n\
         [stereo]\n\
         ipd_mm = {:.1}\n\
         convergence_m = {:.2}\n\
         sbs_width = 3840\n\
         sbs_height = 1080\n\
         eye_width = 1920\n\
         eye_height = 1080\n\
         ray_tracing_eyes = false\n\
         rest_main_view = true\n\
         compositor_fxaa = false\n\
         cap_sbs_swapchain = false\n",
        cfg.ipd_mm, cfg.convergence_m
    )
}

/// Stage `dll_source` as `<game_dir>/version.dll`, write `<game_dir>/sm2vr-sbs.ini`, and create
/// `<game_dir>/.flat3d-sm2vr-sbs`, recording every mutation in a [`Journal`].
///
/// # Errors
/// - `"bad-recipe: ..."` if `settings` carries invalid `sm2-*` values,
/// - `"not-found: ..."` if `dll_source` is absent (`tools/build-spidy.sh --install` not run),
/// - `"refused: ..."` if orphaned `.flat3d-backup` files exist without `.flat3d-sm2vr-sbs`,
/// - `"io: ..."` if file staging fails (after rolling back partial writes via [`undo::rollback`]).
pub fn apply_in(
    appid: u32,
    game_dir: &Path,
    dll_source: &Path,
    settings: &RouteSettings,
) -> Result<(Journal, RouteEnv), String> {
    let cfg = parse_settings(settings).map_err(|e| format!("bad-recipe: {e}"))?;
    let env = route_env();

    let marker = game_dir.join(MARKER_FILENAME);
    if marker.exists() {
        return Ok((Journal::steam(appid), env));
    }
    if !dll_source.is_file() {
        return Err(
            "not-found: Spider-Man 2 stereo DLL is not installed; run tools/build-spidy.sh --install"
                .into(),
        );
    }

    let proxy = game_dir.join("version.dll");
    let ini_path = game_dir.join(CONFIG_FILENAME);
    for path in [&proxy, &ini_path] {
        let backup = backup_path(path);
        if backup.exists() {
            return Err(format!(
                "refused: Spider-Man 2 backup already exists: {}",
                backup.display()
            ));
        }
    }

    let ini_text = render_ini(cfg);
    let mut journal = Journal::steam(appid);
    let result = (|| {
        journal
            .copy_file(dll_source, &proxy, &backup_path(&proxy))
            .map_err(|e| io_error("install", &proxy, e))?;
        journal
            .write_file(&ini_path, ini_text.as_bytes(), &backup_path(&ini_path))
            .map_err(|e| io_error("write", &ini_path, e))?;
        fs::write(&marker, b"flat3d-sm2vr-sbs\n").map_err(|e| io_error("write", &marker, e))?;
        journal.record_created_file(marker.clone());
        Ok::<(), String>(())
    })();

    if let Err(error) = result {
        undo::rollback(&journal);
        return Err(error);
    }
    Ok((journal, env))
}

fn backup_path(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}{}", path.to_string_lossy(), BACKUP_SUFFIX))
}

fn io_error(action: &str, path: &Path, error: std::io::Error) -> String {
    format!("io: cannot {action} {}: {error}", path.display())
}
