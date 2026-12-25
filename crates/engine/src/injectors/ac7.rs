//! ACE COMBAT 7: SKIES UNKNOWN (`steam:502500`, Unreal Engine 4.18, Direct3D 11) clean-room
//! `UEngine::StereoRenderingDevice` (`GEngine + 0xAC8`) `version.dll` proxy and `flat3d-ac7.ini`
//! staging (`route: ac7-sbs`, `#286`, `#41`, `#47`, `SPEC.md` M20 & M40, rulings 52, 64, 67, 70,
//! 74, 75 & 77).
//!
//! # Architectural Purpose
//! Static disassembly of `Ace7Game.exe` v`2.2.1.16` (Steam build `9855922`, `AR` `#286` in
//! `docs/hooks/502500-ace-combat-7.md`) proved that Unreal 4's `FFakeStereoRendering`
//! (`-emulatestereo`) is omitted from the retail executable, while `UEngine::StereoRenderingDevice`
//! (`TSharedPtr<IStereoRendering>` at `GEngine + 0xAC8`) is wired directly into the engine's
//! scene-view setup (`0x183c010`). Because SteamVR is excluded (`ruling 70`) and `praydog/UEVR` +
//! `oneup03/UU3D` are `"All rights reserved"` (`learn only` in `PEERS.md`), Flat to 3D's `ac7-sbs`
//! route cross-compiles a clean-room GPL-3.0 Windows x64 `version.dll` plugin
//! (`games/ace-combat-7/`, built via `tools/build-win.sh --ac7 --install` into
//! `<data_dir>/bin/ac7-sbs/version.dll`) and stages it alongside `Ace7Game.exe` with
//! `flat3d-ac7.ini`.
//!
//! At launch under Proton (`WINEDLLOVERRIDES="version=n,b"`, `XR_RUNTIME_JSON` unset):
//! 1. `version.dll` forwards all 17 Windows version-resource exports outside `DllMain` while
//!    ignoring non-`Ace7Game.exe` subprocesses.
//! 2. A post-loader-lock watcher thread polls `.text` until SteamStub 3.1 completes decryption,
//!    verifies unique Ruling 52 `.text` signature matches (`GEngine + 0xAC8` at `0x118f45c` and
//!    vtable call sites `0x183c2a1`, `0x183c495`, `0x183ca58`), waits for `*GEngine != nullptr` and
//!    `*(GEngine + 0xAC8) == nullptr`, and atomically installs a 24-slot `IStereoRendering` device.
//! 3. UE 4.18 natively splits a `3840x1080` borderless window into Left `[0..1920)` and Right
//!    `[1920..3840)` (`AdjustViewRect`), shifts `ViewLocation` laterally by
//!    `±0.5 * ipd_m * WorldToMeters * world_scale` with identity head rotation (`ruling 67`), and
//!    applies UE 4.18's reversed-Z converged `16:9` projection matrix (`GetStereoProjectionMatrix`).
//!
//! # Transactional Staging & Byte-Exact Undo ([`Ac7SbsRoute::apply`])
//! - Verifies `<paths.data>/bin/ac7-sbs/version.dll` exists (`"not-found: ..."` naming
//!   `tools/build-win.sh --ac7 --install` when absent).
//! - Refuses (`"refused: ..."`) if orphaned `version.dll.flat3d-backup` or
//!   `flat3d-ac7.ini.flat3d-backup` files exist in `<game_dir>` without `.flat3d-ac7`.
//! - Stages `<game_dir>/version.dll` via [`Journal::copy_file`], `<game_dir>/flat3d-ac7.ini` via
//!   [`Journal::write_file`], and `<game_dir>/.flat3d-ac7` (`CreatedFile`), rolling back via
//!   [`undo::rollback`] on any I/O failure.

use crate::injectors::{ApplyContext, RouteEnv, RouteHandler};
use crate::recipes::RouteSettings;
use crate::undo::{self, Journal};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

/// Optional `.recipe` tuning keys accepted by `route: ac7-sbs` (`#41`, `#47`).
pub const AC7_KEYS: [&str; 4] = [
    "ac7-ipd-mm",
    "ac7-convergence-m",
    "ac7-world-scale",
    "ac7-fov-deg",
];

/// Default physical interpupillary distance in millimetres (`64.0` mm).
pub const DEFAULT_IPD_MM: f32 = 64.0;

/// Allowed range for `ac7-ipd-mm` (`40.0..=85.0` mm).
pub const IPD_MM_RANGE: RangeInclusive<f32> = 40.0..=85.0;

/// Default zero-parallax convergence plane distance in game-world metres (`10.0` m).
pub const DEFAULT_CONVERGENCE_M: f32 = 10.0;

/// Allowed range for `ac7-convergence-m` (`1.0..=500.0` m).
pub const CONVERGENCE_M_RANGE: RangeInclusive<f32> = 1.0..=500.0;

/// Default stereo baseline multiplier for high-altitude flight (`4.0`).
pub const DEFAULT_WORLD_SCALE: f32 = 4.0;

/// Allowed range for `ac7-world-scale` (`0.5..=20.0`).
pub const WORLD_SCALE_RANGE: RangeInclusive<f32> = 0.5..=20.0;

/// Default horizontal per-eye field of view in degrees (`90.0` deg).
pub const DEFAULT_FOV_DEG: f32 = 90.0;

/// Allowed range for `ac7-fov-deg` (`60.0..=120.0` deg).
pub const FOV_DEG_RANGE: RangeInclusive<f32> = 60.0..=120.0;

/// Relative path under `<paths.data>/` where `tools/build-win.sh --ac7 --install` places
/// `version.dll`.
pub const DLL_REL_PATH: &str = "bin/ac7-sbs/version.dll";

/// Target proxy DLL filename staged alongside `Ace7Game.exe`.
pub const PROXY_FILENAME: &str = "version.dll";

/// Runtime stereo configuration INI filename staged alongside `Ace7Game.exe`.
pub const CONFIG_FILENAME: &str = "flat3d-ac7.ini";

/// Idempotency marker written last into `<game_dir>/.flat3d-ac7` and tracked in [`Journal`].
pub const MARKER_FILENAME: &str = ".flat3d-ac7";

/// Sibling backup suffix appended when preserving pre-existing game files.
pub const BACKUP_SUFFIX: &str = ".flat3d-backup";

/// Validated stereo tuning parameters resolved from an ACE COMBAT 7 recipe's [`RouteSettings`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ac7Settings {
    /// Physical interpupillary distance in millimetres (`40.0..=85.0`, default `64.0`).
    pub ipd_mm: f32,
    /// Zero-parallax convergence plane distance in metres (`1.0..=500.0`, default `10.0`).
    pub convergence_m: f32,
    /// Flight stereo baseline multiplier (`0.5..=20.0`, default `4.0`).
    pub world_scale: f32,
    /// Per-eye horizontal field of view in degrees (`60.0..=120.0`, default `90.0`).
    pub fov_deg: f32,
}

impl Default for Ac7Settings {
    fn default() -> Self {
        Self {
            ipd_mm: DEFAULT_IPD_MM,
            convergence_m: DEFAULT_CONVERGENCE_M,
            world_scale: DEFAULT_WORLD_SCALE,
            fov_deg: DEFAULT_FOV_DEG,
        }
    }
}

impl Ac7Settings {
    /// Parses and validates [`RouteSettings`] into [`Ac7Settings`].
    pub fn from_route(settings: &RouteSettings) -> Result<Self, String> {
        let mut parsed = Self::default();
        for (key, value) in settings {
            match key.as_str() {
                "ac7-ipd-mm" => {
                    parsed.ipd_mm = parse_bounded_f32(key, value, &IPD_MM_RANGE)?;
                }
                "ac7-convergence-m" => {
                    parsed.convergence_m = parse_bounded_f32(key, value, &CONVERGENCE_M_RANGE)?;
                }
                "ac7-world-scale" => {
                    parsed.world_scale = parse_bounded_f32(key, value, &WORLD_SCALE_RANGE)?;
                }
                "ac7-fov-deg" => {
                    parsed.fov_deg = parse_bounded_f32(key, value, &FOV_DEG_RANGE)?;
                }
                other => {
                    return Err(format!("key `{other}` is not allowed for this route"));
                }
            }
        }
        Ok(parsed)
    }

    /// Renders deterministic `flat3d-ac7.ini` text consumed at startup by
    /// `games/ace-combat-7` (`version.dll`).
    pub fn to_ini_text(self) -> String {
        format!(
            "# Generated by flat3d-inject (route: ac7-sbs)\n\
             [ac7]\n\
             ipd_mm={}\n\
             convergence_m={}\n\
             world_scale={}\n\
             fov_deg={}\n\
             sbs_width=3840\n\
             sbs_height=1080\n\
             eye_width=1920\n\
             eye_height=1080\n",
            format_decimal(self.ipd_mm),
            format_decimal(self.convergence_m),
            format_decimal(self.world_scale),
            format_decimal(self.fov_deg),
        )
    }
}

/// [`RouteHandler`] implementation for *ACE COMBAT 7: SKIES UNKNOWN* (`route: ac7-sbs`, `#41`).
pub struct Ac7SbsRoute;

/// Single static [`RouteHandler`] value exported by the ACE COMBAT 7 route module (`#41`).
pub static ROUTE: Ac7SbsRoute = Ac7SbsRoute;

impl RouteHandler for Ac7SbsRoute {
    /// Returns `"ac7-sbs"`, matched against `route: ac7-sbs` in `.recipe` files.
    fn id(&self) -> &'static str {
        "ac7-sbs"
    }

    /// Returns [`AC7_KEYS`]: `ac7-ipd-mm`, `ac7-convergence-m`, `ac7-world-scale`, and
    /// `ac7-fov-deg`.
    fn allowed_keys(&self) -> &'static [&'static str] {
        &AC7_KEYS
    }

    /// Validates optional `ac7-*` settings via [`Ac7Settings::from_route`].
    fn check_settings(&self, settings: &RouteSettings) -> Result<(), String> {
        Ac7Settings::from_route(settings).map(|_| ())
    }

    /// Returns an empty pin list because `version.dll` is cross-compiled locally from
    /// clean-room GPL-3.0 C++20 sources via `tools/build-win.sh --ac7 --install`.
    fn pins_to_fetch(&self, _settings: &RouteSettings) -> Vec<String> {
        Vec::new()
    }

    /// Stages `<paths.data>/bin/ac7-sbs/version.dll`, `flat3d-ac7.ini`, and `.flat3d-ac7` into
    /// `<ctx.game.install_dir>` via [`Journal`] and returns `WINEDLLOVERRIDES="version=n,b"` with
    /// `XR_RUNTIME_JSON` unset.
    fn apply(&self, ctx: &ApplyContext<'_>) -> Result<(Journal, RouteEnv), String> {
        let parsed =
            Ac7Settings::from_route(ctx.settings).map_err(|e| format!("bad-recipe: {e}"))?;
        let dll_source = ctx.paths.data.join(DLL_REL_PATH);
        let journal = apply_files(
            ctx.game.key.clone(),
            &ctx.game.install_dir,
            &dll_source,
            parsed,
        )?;
        Ok((journal, route_env()))
    }
}

/// Canonical launch-time [`RouteEnv`] for ACE COMBAT 7 Full-SBS under Proton.
pub fn route_env() -> RouteEnv {
    RouteEnv {
        env: vec![("WINEDLLOVERRIDES".into(), "version=n,b".into())],
        unset: vec!["XR_RUNTIME_JSON".into()],
        args: Vec::new(),
    }
}

/// Stages `dll_source` (`version.dll`), `flat3d-ac7.ini`, and `.flat3d-ac7` into `game_dir`,
/// recording every mutation in a [`Journal`] and rolling back via [`undo::rollback`] on failure.
pub fn apply_files(
    key: crate::recipes::StoreKey,
    game_dir: &Path,
    dll_source: &Path,
    settings: Ac7Settings,
) -> Result<Journal, String> {
    if !dll_source.is_file() {
        return Err(
            "not-found: ACE COMBAT 7 stereo DLL is not installed; run tools/build-win.sh --ac7 --install"
                .into(),
        );
    }

    let marker = game_dir.join(MARKER_FILENAME);
    let proxy_dest = game_dir.join(PROXY_FILENAME);
    let config_dest = game_dir.join(CONFIG_FILENAME);
    let _ = super::clean_prior_flat3d_stage(&marker, &proxy_dest, &config_dest, BACKUP_SUFFIX)?;
    for target in [&proxy_dest, &config_dest] {
        let backup = backup_path(target);
        if backup.exists() {
            return Err(format!(
                "refused: ACE COMBAT 7 backup already exists without {MARKER_FILENAME}: {}",
                backup.display()
            ));
        }
    }

    let ini_bytes = settings.to_ini_text().into_bytes();
    let mut journal = Journal::new(key);
    let result = (|| {
        journal
            .copy_file(dll_source, &proxy_dest, &backup_path(&proxy_dest))
            .map_err(|e| io_error("install", &proxy_dest, e))?;
        journal
            .write_file(&config_dest, &ini_bytes, &backup_path(&config_dest))
            .map_err(|e| io_error("write", &config_dest, e))?;
        crate::fsx::write_atomic(&marker, b"flat3d-ac7\n")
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

fn parse_bounded_f32(key: &str, value: &str, range: &RangeInclusive<f32>) -> Result<f32, String> {
    value
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite() && range.contains(n))
        .ok_or_else(|| {
            format!(
                "bad value for `{key}`: `{value}` (expected {:.1}..={:.1})",
                range.start(),
                range.end()
            )
        })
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
