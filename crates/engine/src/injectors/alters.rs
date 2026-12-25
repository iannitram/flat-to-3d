//! The Alters (`steam:1601570`, Unreal Engine 5.5, Direct3D 12) `dxgi.dll` stereo proxy and
//! `flat3d-alters.ini` staging (`route: alters`, `#490`, `#498`, `#520`, rulings 66, 67, 74, 75,
//! 77, 78, 79).
//!
//! # Architectural Purpose
//! *The Alters* (`TheAlters/Binaries/Win64/TheAlters-Win64-Shipping.exe`) runs on UE 5.5 DX12
//! under Proton (`vkd3d-proton`) with `FFakeStereoRenderingDevice` intact. Flat to 3D's `alters`
//! route cross-compiles `games/the-alters/` via `tools/build-win.sh --alters --install` into
//! `<paths.data>/bin/alters/dxgi.dll`, stages `dxgi.dll` and `flat3d-alters.ini` beside the game
//! executable, sets `WINEDLLOVERRIDES="dxgi=n,b"`, and appends `-emulatestereo -windowed
//! -ResX=3840 -ResY=1080` to the 3D launch command so UE5 renders two `1920x1080` views side by
//! side while the proxy supplies live game camera FOV, symmetric IPD, off-axis convergence, and
//! D3D12 backbuffer dual-viewport per-eye HUD replay.

use crate::injectors::{ApplyContext, RouteEnv, RouteHandler};
use crate::recipes::{RouteSettings, StoreKey};
use crate::undo::{self, Journal};
use std::path::{Component, Path, PathBuf};

/// Exhaustive list of optional `.recipe` tuning keys accepted by `route: alters` (`#490`).
pub const ALTERS_KEYS: [&str; 5] = [
    "alters-exe-dir",
    "alters-ipd-mm",
    "alters-convergence-m",
    "alters-fov-from-game",
    "alters-hud-sbs",
];

/// Default relative executable subdirectory for *The Alters*.
pub const DEFAULT_EXE_DIR: &str = "TheAlters/Binaries/Win64";

/// Default interpupillary eye separation in millimetres (`64.0` mm, valid range `40.0..=85.0`).
pub const DEFAULT_IPD_MM: f32 = 64.0;
/// Minimum allowed `alters-ipd-mm` setting in millimetres.
pub const MIN_IPD_MM: f32 = 40.0;
/// Maximum allowed `alters-ipd-mm` setting in millimetres.
pub const MAX_IPD_MM: f32 = 85.0;

/// Default convergence distance in metres (`3.0` m; `0.0` = parallel eyes).
pub const DEFAULT_CONVERGENCE_M: f32 = 3.0;
/// Minimum non-zero `alters-convergence-m` setting in metres.
pub const MIN_CONVERGENCE_M: f32 = 0.3;
/// Maximum `alters-convergence-m` setting in metres.
pub const MAX_CONVERGENCE_M: f32 = 100.0;

/// Relative path under `<paths.data>` where `tools/build-win.sh --alters --install` installs the
/// cross-compiled Windows x64 `dxgi.dll` proxy.
pub const PLUGIN_REL_PATH: &str = "bin/alters/dxgi.dll";

pub const PLUGIN_FILENAME: &str = "dxgi.dll";
pub const CONFIG_FILENAME: &str = "flat3d-alters.ini";
pub const MARKER_FILENAME: &str = ".flat3d-alters";
pub const BACKUP_SUFFIX: &str = ".flat3d-backup";

/// Validated stereo tuning parameters resolved from a *The Alters* recipe's [`RouteSettings`].
#[derive(Debug, Clone, PartialEq)]
pub struct AltersSettings {
    /// Relative executable folder inside `<game_dir>` (`"TheAlters/Binaries/Win64"`).
    pub exe_dir: String,
    /// Interpupillary distance in millimetres (`40.0..=85.0`, default `64.0`).
    pub ipd_mm: f32,
    /// Zero-parallax convergence distance in metres (`0.0` for parallel, or `0.3..=100.0`).
    pub convergence_m: f32,
    /// Whether to feed the live game camera FOV into stereo projection (`true`).
    pub fov_from_game: bool,
    /// Whether to replay full-width backbuffer UI/HUD draws into both eye halves (`true`).
    pub hud_sbs: bool,
}

impl Default for AltersSettings {
    fn default() -> Self {
        Self {
            exe_dir: DEFAULT_EXE_DIR.to_string(),
            ipd_mm: DEFAULT_IPD_MM,
            convergence_m: DEFAULT_CONVERGENCE_M,
            fov_from_game: true,
            hud_sbs: true,
        }
    }
}

impl AltersSettings {
    /// Parses and validates [`RouteSettings`] into [`AltersSettings`].
    pub fn from_route(settings: &RouteSettings) -> Result<Self, String> {
        let mut parsed = Self::default();
        for (key, value) in settings {
            match key.as_str() {
                "alters-exe-dir" => {
                    if !is_safe_relative_subdir(value) {
                        return Err(format!(
                            "bad value for `alters-exe-dir`: `{value}` (expected relative subfolder without `..` or leading `/`)"
                        ));
                    }
                    parsed.exe_dir = value.clone();
                }
                "alters-ipd-mm" => {
                    let v = value
                        .parse::<f32>()
                        .ok()
                        .filter(|n| n.is_finite() && (MIN_IPD_MM..=MAX_IPD_MM).contains(n))
                        .ok_or_else(|| {
                            format!(
                                "bad value for `alters-ipd-mm`: `{value}` (expected {MIN_IPD_MM:.1}..={MAX_IPD_MM:.1})"
                            )
                        })?;
                    parsed.ipd_mm = v;
                }
                "alters-convergence-m" => {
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
                                "bad value for `alters-convergence-m`: `{value}` (expected 0 or {MIN_CONVERGENCE_M:.1}..={MAX_CONVERGENCE_M:.1})"
                            )
                        })?;
                    parsed.convergence_m = v;
                }
                "alters-fov-from-game" => {
                    parsed.fov_from_game = parse_yes_no("alters-fov-from-game", value)?;
                }
                "alters-hud-sbs" => {
                    parsed.hud_sbs = parse_yes_no("alters-hud-sbs", value)?;
                }
                other => {
                    return Err(format!("key `{other}` is not allowed for this route"));
                }
            }
        }
        Ok(parsed)
    }

    /// Renders deterministic `flat3d-alters.ini` contents consumed at startup by
    /// `games/the-alters` (`dxgi.dll`).
    pub fn to_ini_text(&self) -> String {
        format!(
            "; Generated by flat3d-inject (route: alters)\n\
             [alters]\n\
             ipd_mm={}\n\
             convergence_m={}\n\
             enabled=1\n\
             fov_from_game={}\n\
             swap_eyes=0\n\
             hud_sbs={}\n",
            format_decimal(self.ipd_mm),
            format_decimal(self.convergence_m),
            if self.fov_from_game { 1 } else { 0 },
            if self.hud_sbs { 1 } else { 0 },
        )
    }
}

/// [`RouteHandler`] implementation for *The Alters* (`route: alters`, `#490`).
pub struct AltersRoute;

/// Single static [`RouteHandler`] value exported by The Alters route module (`#490`).
pub static ROUTE: AltersRoute = AltersRoute;

impl RouteHandler for AltersRoute {
    /// Returns `"alters"`, matched against `route: alters` in `.recipe` files.
    fn id(&self) -> &'static str {
        "alters"
    }

    /// Returns [`ALTERS_KEYS`].
    fn allowed_keys(&self) -> &'static [&'static str] {
        &ALTERS_KEYS
    }

    /// Validates optional `alters-*` settings via [`AltersSettings::from_route`].
    fn check_settings(&self, settings: &RouteSettings) -> Result<(), String> {
        AltersSettings::from_route(settings).map(|_| ())
    }

    /// Returns an empty pin list because `dxgi.dll` is cross-compiled locally via
    /// `tools/build-win.sh --alters --install`.
    fn pins_to_fetch(&self, _settings: &RouteSettings) -> Vec<String> {
        Vec::new()
    }

    /// Stages `<paths.data>/bin/alters/dxgi.dll`, `flat3d-alters.ini`, and `.flat3d-alters` into
    /// `<ctx.game.install_dir>/<alters-exe-dir>` through the unified [`Journal`] and returns
    /// `WINEDLLOVERRIDES="dxgi=n,b"` plus `-emulatestereo -windowed -ResX=3840 -ResY=1080`.
    fn apply(&self, ctx: &ApplyContext<'_>) -> Result<(Journal, RouteEnv), String> {
        let parsed =
            AltersSettings::from_route(ctx.settings).map_err(|e| format!("bad-recipe: {e}"))?;
        let plugin_source = ctx.paths.data.join(PLUGIN_REL_PATH);
        let journal = apply_files(
            ctx.game.key.clone(),
            &ctx.game.install_dir,
            &plugin_source,
            &parsed,
        )?;
        Ok((journal, alters_route_env()))
    }
}

/// Constructs the launch-time [`RouteEnv`] for *The Alters* under Proton: prefers the local
/// `dxgi.dll` proxy and enables UE5's built-in `3840x1080` stereo emulation on 3D launches.
pub fn alters_route_env() -> RouteEnv {
    RouteEnv {
        env: vec![("WINEDLLOVERRIDES".into(), "dxgi=n,b".into())],
        unset: Vec::new(),
        args: vec![
            "-emulatestereo".into(),
            "-windowed".into(),
            "-ResX=3840".into(),
            "-ResY=1080".into(),
        ],
    }
}

/// Stages `plugin_source` (`dxgi.dll`), `flat3d-alters.ini`, and `.flat3d-alters` into
/// `<game_dir>/<settings.exe_dir>`, recording every created directory, created file, or replaced
/// file in a [`Journal`] and rolling back via [`undo::rollback`] on any error.
pub fn apply_files(
    key: StoreKey,
    game_dir: &Path,
    plugin_source: &Path,
    settings: &AltersSettings,
) -> Result<Journal, String> {
    if !plugin_source.is_file() {
        return Err(
            "not-found: The Alters stereo proxy DLL is not installed; run tools/build-win.sh --alters --install"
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
                "refused: The Alters backup already exists without {MARKER_FILENAME}: {}",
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
        crate::fsx::write_atomic(&marker, b"flat3d-alters\n")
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

fn parse_yes_no(key: &str, value: &str) -> Result<bool, String> {
    match value {
        "yes" => Ok(true),
        "no" => Ok(false),
        _ => Err(format!(
            "bad value for `{key}`: `{value}` (expected `yes` or `no`)"
        )),
    }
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
