//! Mafia: The Old Country (`steam:1941540`, Unreal Engine 5, Direct3D 12) `dxgi.dll` stereo proxy
//! and `flat3d-mafia.ini` staging (`route: mafia`, `#500`, `#522`, rulings 66, 67, 74, 75, 77, 78,
//! 79).
//!
//! # Architectural Purpose
//! *Mafia: The Old Country* (`MafiaTheOldCountry/Binaries/Win64/MafiaTheOldCountry.exe`) runs on
//! Direct3D 12 under Proton (`vkd3d-proton`). Flat to 3D's `mafia` route cross-compiles a
//! self-contained Windows x64 `dxgi.dll` proxy (`games/mafia-the-old-country/`, built via
//! `tools/build-win.sh --mafia --install` into `<paths.data>/bin/mafia/dxgi.dll`) and stages it
//! into `<game_dir>/<mafia-exe-dir>/` alongside `flat3d-mafia.ini`.
//!
//! At launch under Proton (`WINEDLLOVERRIDES="dxgi=n,b"`), the proxy enables UE5's two-view stereo
//! emulation on the game thread after `init_delay_ms`, applies live game camera FOV, symmetric IPD
//! offset, and off-axis convergence, and replays full-width backbuffer UI/HUD draws into both
//! `1920x1080` halves of the `3840x1080` Full-SBS frame.
//!
//! # Transactional Staging & Byte-Exact Undo ([`MafiaRoute::apply`])
//! - Verifies `<paths.data>/bin/mafia/dxgi.dll` exists before touching `<game_dir>`, returning a
//!   coded `"not-found: ..."` diagnostic naming `tools/build-win.sh --mafia --install` when missing.
//! - Refuses (`"refused: ..."`) if `dxgi.dll.flat3d-backup` or `flat3d-mafia.ini.flat3d-backup`
//!   exists in `<target_dir>` without `.flat3d-mafia`.
//! - Stages `dxgi.dll`, `flat3d-mafia.ini`, and `.flat3d-mafia` through the unified [`Journal`],
//!   rolling back via [`undo::rollback`] on any I/O error.

use crate::injectors::{ApplyContext, RouteEnv, RouteHandler};
use crate::recipes::{RouteSettings, StoreKey};
use crate::undo::{self, Journal};
use std::path::{Component, Path, PathBuf};

/// Exhaustive list of optional `.recipe` tuning keys accepted by `route: mafia` (`#500`).
pub const MAFIA_KEYS: [&str; 6] = [
    "mafia-exe-dir",
    "mafia-ipd-mm",
    "mafia-fov-deg",
    "mafia-convergence-m",
    "mafia-init-delay-ms",
    "mafia-hud-sbs",
];

/// Default relative executable subdirectory for *Mafia: The Old Country*.
pub const DEFAULT_EXE_DIR: &str = "MafiaTheOldCountry/Binaries/Win64";

/// Default interpupillary eye separation in millimetres (`64.0` mm, valid range `20.0..=200.0`).
pub const DEFAULT_IPD_MM: f32 = 64.0;
/// Minimum allowed `mafia-ipd-mm` setting in millimetres.
pub const MIN_IPD_MM: f32 = 20.0;
/// Maximum allowed `mafia-ipd-mm` setting in millimetres.
pub const MAX_IPD_MM: f32 = 200.0;

/// Default horizontal FOV override in degrees (`0.0` keeps live game camera FOV).
pub const DEFAULT_FOV_DEG: f32 = 0.0;
/// Minimum non-zero `mafia-fov-deg` setting in degrees.
pub const MIN_FOV_DEG: f32 = 30.0;
/// Maximum `mafia-fov-deg` setting in degrees.
pub const MAX_FOV_DEG: f32 = 150.0;

/// Default convergence distance in metres (`2.0` m; `0.0` = parallel eyes).
pub const DEFAULT_CONVERGENCE_M: f32 = 2.0;
/// Minimum non-zero `mafia-convergence-m` setting in metres.
pub const MIN_CONVERGENCE_M: f32 = 0.3;
/// Maximum `mafia-convergence-m` setting in metres.
pub const MAX_CONVERGENCE_M: f32 = 100.0;

/// Default game-thread stereo initialization delay in milliseconds (`20000` ms).
pub const DEFAULT_INIT_DELAY_MS: u32 = 20_000;
/// Minimum allowed `mafia-init-delay-ms` setting in milliseconds.
pub const MIN_INIT_DELAY_MS: u32 = 1_000;
/// Maximum allowed `mafia-init-delay-ms` setting in milliseconds.
pub const MAX_INIT_DELAY_MS: u32 = 120_000;

/// Relative path under `<paths.data>` where `tools/build-win.sh --mafia --install` installs the
/// cross-compiled Windows x64 `dxgi.dll` proxy.
pub const PLUGIN_REL_PATH: &str = "bin/mafia/dxgi.dll";

/// Target proxy DLL filename staged beside `MafiaTheOldCountry.exe`.
pub const PLUGIN_FILENAME: &str = "dxgi.dll";

/// Runtime stereo configuration INI filename staged beside `MafiaTheOldCountry.exe`.
pub const CONFIG_FILENAME: &str = "flat3d-mafia.ini";

/// Idempotency sentinel file written last into `<target_dir>/.flat3d-mafia` and tracked in
/// [`Journal::entries`] so `undo` removes it automatically.
pub const MARKER_FILENAME: &str = ".flat3d-mafia";

/// Sibling backup suffix appended when preserving pre-existing files inside `<target_dir>`.
pub const BACKUP_SUFFIX: &str = ".flat3d-backup";

/// Validated stereo tuning parameters resolved from a Mafia recipe's [`RouteSettings`].
#[derive(Debug, Clone, PartialEq)]
pub struct MafiaSettings {
    /// Relative executable folder inside `<game_dir>` (`"MafiaTheOldCountry/Binaries/Win64"`).
    pub exe_dir: String,
    /// Interpupillary distance in millimetres (`20.0..=200.0`, default `64.0`).
    pub ipd_mm: f32,
    /// Horizontal FOV override in degrees (`0.0` for live game FOV, or `30.0..=150.0`).
    pub fov_deg: f32,
    /// Zero-parallax convergence distance in metres (`0.0` for parallel, or `0.3..=100.0`).
    pub convergence_m: f32,
    /// Delay after engine startup before initializing stereo on the game thread (`1000..=120000`).
    pub init_delay_ms: u32,
    /// Whether to replay full-width backbuffer UI/HUD draws into both eye halves (`true`).
    pub hud_sbs: bool,
}

impl Default for MafiaSettings {
    fn default() -> Self {
        Self {
            exe_dir: DEFAULT_EXE_DIR.to_string(),
            ipd_mm: DEFAULT_IPD_MM,
            fov_deg: DEFAULT_FOV_DEG,
            convergence_m: DEFAULT_CONVERGENCE_M,
            init_delay_ms: DEFAULT_INIT_DELAY_MS,
            hud_sbs: true,
        }
    }
}

impl MafiaSettings {
    /// Parses and validates [`RouteSettings`] into [`MafiaSettings`].
    pub fn from_route(settings: &RouteSettings) -> Result<Self, String> {
        let mut parsed = Self::default();
        for (key, value) in settings {
            match key.as_str() {
                "mafia-exe-dir" => {
                    if !is_safe_relative_subdir(value) {
                        return Err(format!(
                            "bad value for `mafia-exe-dir`: `{value}` (expected relative subfolder without `..` or leading `/`)"
                        ));
                    }
                    parsed.exe_dir = value.clone();
                }
                "mafia-ipd-mm" => {
                    let v = value
                        .parse::<f32>()
                        .ok()
                        .filter(|n| n.is_finite() && (MIN_IPD_MM..=MAX_IPD_MM).contains(n))
                        .ok_or_else(|| {
                            format!(
                                "bad value for `mafia-ipd-mm`: `{value}` (expected {MIN_IPD_MM:.1}..={MAX_IPD_MM:.1})"
                            )
                        })?;
                    parsed.ipd_mm = v;
                }
                "mafia-fov-deg" => {
                    let v = value
                        .parse::<f32>()
                        .ok()
                        .filter(|n| {
                            n.is_finite() && (*n == 0.0 || (MIN_FOV_DEG..=MAX_FOV_DEG).contains(n))
                        })
                        .ok_or_else(|| {
                            format!(
                                "bad value for `mafia-fov-deg`: `{value}` (expected 0 or {MIN_FOV_DEG:.1}..={MAX_FOV_DEG:.1})"
                            )
                        })?;
                    parsed.fov_deg = v;
                }
                "mafia-convergence-m" => {
                    let v = value
                        .parse::<f32>()
                        .ok()
                        .filter(|n| {
                            n.is_finite()
                                && (*n == 0.0
                                    || (MIN_CONVERGENCE_M..=MAX_CONVERGENCE_M).contains(n))
                        })
                        .ok_or_else(|| {
                            format!(
                                "bad value for `mafia-convergence-m`: `{value}` (expected 0 or {MIN_CONVERGENCE_M:.1}..={MAX_CONVERGENCE_M:.1})"
                            )
                        })?;
                    parsed.convergence_m = v;
                }
                "mafia-init-delay-ms" => {
                    let v = value
                        .parse::<u32>()
                        .ok()
                        .filter(|n| (MIN_INIT_DELAY_MS..=MAX_INIT_DELAY_MS).contains(n))
                        .ok_or_else(|| {
                            format!(
                                "bad value for `mafia-init-delay-ms`: `{value}` (expected {MIN_INIT_DELAY_MS}..={MAX_INIT_DELAY_MS})"
                            )
                        })?;
                    parsed.init_delay_ms = v;
                }
                "mafia-hud-sbs" => {
                    parsed.hud_sbs = match value.as_str() {
                        "yes" => true,
                        "no" => false,
                        _ => {
                            return Err(format!(
                                "bad value for `mafia-hud-sbs`: `{value}` (expected `yes` or `no`)"
                            ));
                        }
                    };
                }
                other => {
                    return Err(format!("key `{other}` is not allowed for this route"));
                }
            }
        }
        Ok(parsed)
    }

    /// Renders deterministic `flat3d-mafia.ini` contents consumed at startup by
    /// `games/mafia-the-old-country` (`dxgi.dll`).
    pub fn to_ini_text(&self) -> String {
        format!(
            "; Generated by flat3d-inject (route: mafia)\n\
             enabled=1\n\
             init_delay_ms={}\n\
             ipd_mm={}\n\
             fov_deg={}\n\
             convergence_m={}\n\
             swap_eyes=0\n\
             hud_sbs={}\n",
            self.init_delay_ms,
            format_decimal(self.ipd_mm),
            format_decimal(self.fov_deg),
            format_decimal(self.convergence_m),
            if self.hud_sbs { 1 } else { 0 },
        )
    }
}

/// [`RouteHandler`] implementation for *Mafia: The Old Country* (`route: mafia`, `#500`).
pub struct MafiaRoute;

/// Single static [`RouteHandler`] value exported by the Mafia route module (`#500`).
pub static ROUTE: MafiaRoute = MafiaRoute;

impl RouteHandler for MafiaRoute {
    /// Returns `"mafia"`, matched against `route: mafia` in `.recipe` files.
    fn id(&self) -> &'static str {
        "mafia"
    }

    /// Returns [`MAFIA_KEYS`].
    fn allowed_keys(&self) -> &'static [&'static str] {
        &MAFIA_KEYS
    }

    /// Validates optional `mafia-*` settings via [`MafiaSettings::from_route`].
    fn check_settings(&self, settings: &RouteSettings) -> Result<(), String> {
        MafiaSettings::from_route(settings).map(|_| ())
    }

    /// Returns an empty pin list because `dxgi.dll` is cross-compiled locally via
    /// `tools/build-win.sh --mafia --install`.
    fn pins_to_fetch(&self, _settings: &RouteSettings) -> Vec<String> {
        Vec::new()
    }

    /// Stages `<paths.data>/bin/mafia/dxgi.dll`, `flat3d-mafia.ini`, and `.flat3d-mafia` into
    /// `<ctx.game.install_dir>/<mafia-exe-dir>` through the unified [`Journal`] and returns
    /// `WINEDLLOVERRIDES="dxgi=n,b"`.
    fn apply(&self, ctx: &ApplyContext<'_>) -> Result<(Journal, RouteEnv), String> {
        let parsed =
            MafiaSettings::from_route(ctx.settings).map_err(|e| format!("bad-recipe: {e}"))?;
        let plugin_source = ctx.paths.data.join(PLUGIN_REL_PATH);
        let journal = apply_files(
            ctx.game.key.clone(),
            &ctx.game.install_dir,
            &plugin_source,
            &parsed,
        )?;
        Ok((journal, mafia_route_env()))
    }
}

/// Constructs the launch-time [`RouteEnv`] instructing Wine/Proton to prefer the staged local
/// `dxgi.dll` proxy (`native,builtin`).
pub fn mafia_route_env() -> RouteEnv {
    RouteEnv {
        env: vec![("WINEDLLOVERRIDES".into(), "dxgi=n,b".into())],
        unset: Vec::new(),
        args: Vec::new(),
    }
}

/// Stages `plugin_source` (`dxgi.dll`), `flat3d-mafia.ini`, and `.flat3d-mafia` into
/// `<game_dir>/<settings.exe_dir>`, recording every created directory, created file, or replaced
/// file in a [`Journal`] and rolling back via [`undo::rollback`] on any error.
pub fn apply_files(
    key: StoreKey,
    game_dir: &Path,
    plugin_source: &Path,
    settings: &MafiaSettings,
) -> Result<Journal, String> {
    if !plugin_source.is_file() {
        return Err(
            "not-found: Mafia: The Old Country stereo proxy DLL is not installed; run tools/build-win.sh --mafia --install"
                .into(),
        );
    }

    let target_dir = game_dir.join(&settings.exe_dir);
    let marker = target_dir.join(MARKER_FILENAME);
    let dll_dest = target_dir.join(PLUGIN_FILENAME);
    let ini_dest = target_dir.join(CONFIG_FILENAME);
    let _ = super::clean_prior_flat3d_stage(&marker, &dll_dest, &ini_dest, BACKUP_SUFFIX)?;
    for target in [&dll_dest, &ini_dest] {
        let backup = backup_path(target);
        if backup.exists() {
            return Err(format!(
                "refused: Mafia backup already exists without {MARKER_FILENAME}: {}",
                backup.display()
            ));
        }
    }

    let ini_bytes = settings.to_ini_text().into_bytes();
    let mut journal = Journal::new(key);
    let result = (|| {
        journal
            .create_dir_all(&target_dir)
            .map_err(|e| io_error("create directory", &target_dir, e))?;
        journal
            .copy_file(plugin_source, &dll_dest, &backup_path(&dll_dest))
            .map_err(|e| io_error("install", &dll_dest, e))?;
        journal
            .write_file(&ini_dest, &ini_bytes, &backup_path(&ini_dest))
            .map_err(|e| io_error("write", &ini_dest, e))?;
        crate::fsx::write_atomic(&marker, b"flat3d-mafia\n")
            .map_err(|e| io_error("write", &marker, e))?;
        journal.record_created_file(marker.clone());
        Ok::<(), String>(())
    })();

    if let Err(error) = result {
        undo::rollback(&journal);
        return Err(error);
    }
    Ok(journal)
}

fn is_safe_relative_subdir(value: &str) -> bool {
    if value.is_empty()
        || value.starts_with('/')
        || value.ends_with('/')
        || value.contains('\\')
        || value.contains(':')
    {
        return false;
    }
    let path = Path::new(value);
    !path.is_absolute()
        && value
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn format_decimal(value: f32) -> String {
    if value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        value.to_string()
    }
}

fn backup_path(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}{BACKUP_SUFFIX}", path.to_string_lossy()))
}

fn io_error(action: &str, path: &Path, error: std::io::Error) -> String {
    format!("io: cannot {action} {}: {error}", path.display())
}
