//! DEATH STRANDING 2: ON THE BEACH (`steam:3280350`, Decima Engine) `version.dll` stereo proxy
//! and `flat3d-decima.ini` staging (`#445`, `#448`, `SPEC.md` M37 & M38, rulings 44, 52, 64, 71,
//! 74, 75 & 77).
//!
//! # Architectural Purpose
//! Guerrilla / Kojima Productions' Decima Engine in *DEATH STRANDING 2: ON THE BEACH* runs
//! exclusively on Direct3D 12 (`vkd3d-proton`) with DirectStorage (`dstorage.dll`). Neither UEVR
//! (Unreal-only) nor Geo-11 (Direct3D 11-only) applies, and closed/paywalled mods are excluded by
//! rulings 8, 16, and 71. Instead, Flat to 3D's `decima` route cross-compiles a self-contained
//! Windows x64 `version.dll` proxy (`games/death-stranding-2/`, built via
//! `tools/build-win.sh --ds2 --install` into `<data_dir>/bin/decima/version.dll`) and stages it
//! alongside `DS2.exe` together with a deterministic `flat3d-decima.ini` stereo configuration file.
//!
//! At launch under Proton (`WINEDLLOVERRIDES="version=n,b"`):
//! 1. Wine maps `<game_dir>/version.dll` into `DS2.exe`, lazily forwarding all 17 `version.dll`
//!    exports to `<SystemDirectory>\version.dll` outside `DllMain`'s loader lock while ignoring
//!    non-`DS2.exe` child processes such as crash reporters.
//! 2. Following Ruling 52, the proxy scans `DS2.exe`'s `.text` section for unique masked byte
//!    patterns (`count == 1`) before installing any camera or swapchain hook, falling back cleanly
//!    to unmodified flat rendering if a game update alters any signature.
//! 3. In stereo (`3840x1080` Full-SBS on the Xreal One Pro glasses, `1920x1080` per eye), the
//!    proxy offsets Decima's `CameraState` (`ViewFrustumInfo` + `CameraToProjected` /
//!    `WorldToProjected`) by `±0.5 * ipd_mm` with asymmetric convergence frustum shear, isolates
//!    per-eye temporal upscaler history (`prev_world_to_projected[2]`), and outputs two real views
//!    per frame (`stereo_mode=dual`) per rulings 44, 66, and 71. Alternate-eye rendering is never
//!    used (ruling 78).
//!
//! # Transactional Staging, Idempotency & Byte-Exact Undo ([`DecimaRoute::apply`])
//! - **Local Build Artifact Check**: Verifies `<paths.data>/bin/decima/version.dll` exists as a
//!   regular file before touching `<game_dir>`, returning a coded `"not-found: ..."` diagnostic
//!   naming `tools/build-win.sh --ds2 --install` when absent.
//! - **Orphaned-Backup Refusal**: Refuses (`"refused: ..."`) if `version.dll.flat3d-backup` or
//!   `flat3d-decima.ini.flat3d-backup` already exists in `<game_dir>` without `.flat3d-decima`,
//!   protecting unrecorded user backups from ever being overwritten.
//! - **Unified Change Journal (`flat3d-journal 1`)**: Stages `version.dll` via
//!   [`Journal::copy_file`], writes `flat3d-decima.ini` via [`Journal::write_file`], and places
//!   the `.flat3d-decima` marker last via [`Journal::record_created_file`]. Any mid-flight I/O
//!   failure invokes [`undo::rollback`] so `<game_dir>` returns to its exact pre-apply bytes.

use crate::injectors::{ApplyContext, RouteEnv, RouteHandler};
use crate::recipes::RouteSettings;
use crate::undo::{self, Journal};
use std::path::{Path, PathBuf};

/// Exhaustive list of optional `.recipe` tuning keys accepted by `route: decima` (`#448`).
pub const DECIMA_KEYS: [&str; 3] = [
    "decima-ipd-mm",
    "decima-convergence-m",
    "decima-stereo-mode",
];

/// Default interpupillary eye separation in millimetres (`64.0` mm, valid range `40.0..=85.0`).
pub const DEFAULT_IPD_MM: f32 = 64.0;

/// Minimum allowed `decima-ipd-mm` setting in millimetres.
pub const MIN_IPD_MM: f32 = 40.0;

/// Maximum allowed `decima-ipd-mm` setting in millimetres.
pub const MAX_IPD_MM: f32 = 85.0;

/// Default zero-parallax frustum convergence plane distance in metres (`3.0` m, valid range
/// `0.5..=25.0`).
pub const DEFAULT_CONVERGENCE_M: f32 = 3.0;

/// Minimum allowed `decima-convergence-m` setting in metres.
pub const MIN_CONVERGENCE_M: f32 = 0.5;

/// Maximum allowed `decima-convergence-m` setting in metres.
pub const MAX_CONVERGENCE_M: f32 = 25.0;

/// Relative path under `<paths.data>` where `tools/build-win.sh --ds2 --install` installs the
/// cross-compiled Windows x64 Decima `version.dll` proxy.
pub const PROXY_REL_PATH: &str = "bin/decima/version.dll";

/// Target proxy DLL filename staged next to `DS2.exe`.
pub const PROXY_FILENAME: &str = "version.dll";

/// Runtime stereo configuration INI filename written next to `DS2.exe` and read by `version.dll`.
pub const CONFIG_FILENAME: &str = "flat3d-decima.ini";

/// Idempotency sentinel file written last into `<game_dir>/.flat3d-decima` and tracked in
/// [`Journal::entries`] so `undo` removes it automatically.
pub const MARKER_FILENAME: &str = ".flat3d-decima";

/// Sibling backup suffix appended when preserving a pre-existing `version.dll` or
/// `flat3d-decima.ini` inside `<game_dir>`.
pub const BACKUP_SUFFIX: &str = ".flat3d-backup";

/// Stereoscopic eye-submission strategy written to `stereo_mode` in `flat3d-decima.ini`
/// (rulings 44, 66, 71 & 78). Alternate-eye rendering is never used (ruling 78), so `Dual` is the
/// only mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StereoMode {
    /// Render both left (`0..1920`) and right (`1920..3840`) camera views every engine frame when
    /// the GPU sustains `>= 30` real frames per second.
    Dual,
}

impl StereoMode {
    /// Canonical lowercase token serialized to `flat3d-decima.ini` (`"dual"`).
    pub fn as_str(self) -> &'static str {
        match self {
            StereoMode::Dual => "dual",
        }
    }
}

/// Validated stereo tuning parameters resolved from a Decima recipe's [`RouteSettings`].
#[derive(Debug, Clone, PartialEq)]
pub struct DecimaSettings {
    /// Interpupillary distance in millimetres (`40.0..=85.0`, default [`DEFAULT_IPD_MM`]).
    pub ipd_mm: f32,
    /// Zero-parallax convergence plane distance in metres (`0.5..=25.0`, default
    /// [`DEFAULT_CONVERGENCE_M`]).
    pub convergence_m: f32,
    /// Stereo submission mode (always [`StereoMode::Dual`], ruling 78).
    pub stereo_mode: StereoMode,
}

impl Default for DecimaSettings {
    fn default() -> Self {
        Self {
            ipd_mm: DEFAULT_IPD_MM,
            convergence_m: DEFAULT_CONVERGENCE_M,
            stereo_mode: StereoMode::Dual,
        }
    }
}

impl DecimaSettings {
    /// Parses and validates [`RouteSettings`] into [`DecimaSettings`].
    ///
    /// Rejects unknown keys, non-finite numbers, out-of-bounds `decima-ipd-mm` (`40.0..=85.0`) or
    /// `decima-convergence-m` (`0.5..=25.0`), and unrecognised `decima-stereo-mode` tokens
    /// (anything other than `"dual"`; `"aer"` is refused with a ruling 78 message).
    pub fn from_route(settings: &RouteSettings) -> Result<Self, String> {
        let mut parsed = Self::default();
        for (key, value) in settings {
            match key.as_str() {
                "decima-ipd-mm" => {
                    let v = value
                        .parse::<f32>()
                        .ok()
                        .filter(|n| n.is_finite() && (MIN_IPD_MM..=MAX_IPD_MM).contains(n))
                        .ok_or_else(|| {
                            format!(
                                "bad value for `decima-ipd-mm`: `{value}` (expected {MIN_IPD_MM:.1}..={MAX_IPD_MM:.1})"
                            )
                        })?;
                    parsed.ipd_mm = v;
                }
                "decima-convergence-m" => {
                    let v = value
                        .parse::<f32>()
                        .ok()
                        .filter(|n| {
                            n.is_finite() && (MIN_CONVERGENCE_M..=MAX_CONVERGENCE_M).contains(n)
                        })
                        .ok_or_else(|| {
                            format!(
                                "bad value for `decima-convergence-m`: `{value}` (expected {MIN_CONVERGENCE_M:.1}..={MAX_CONVERGENCE_M:.1})"
                            )
                        })?;
                    parsed.convergence_m = v;
                }
                "decima-stereo-mode" => {
                    parsed.stereo_mode = match value.as_str() {
                        "dual" => StereoMode::Dual,
                        "aer" => {
                            return Err(
                                "bad value for `decima-stereo-mode`: `aer` is retired (ruling 78: never alternate-eye); use `dual`"
                                    .to_string(),
                            );
                        }
                        _ => {
                            return Err(format!(
                                "bad value for `decima-stereo-mode`: `{value}` (expected `dual`)"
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

    /// Renders the deterministic `flat3d-decima.ini` file consumed at startup by
    /// `games/death-stranding-2` (`version.dll`).
    ///
    /// Pins Xreal One Pro Full-SBS output geometry (`3840x1080` total, `1920x1080` per eye) and
    /// stereo-breaking post-process overrides (`motion_blur=0`, `chromatic_aberration=0`,
    /// `vsync=0`).
    pub fn to_ini_text(&self) -> String {
        format!(
            "[decima]\n\
             ipd_mm={}\n\
             convergence_m={}\n\
             stereo_mode={}\n\
             sbs_width=3840\n\
             sbs_height=1080\n\
             eye_width=1920\n\
             eye_height=1080\n\
             motion_blur=0\n\
             chromatic_aberration=0\n\
             vsync=0\n",
            format_decimal(self.ipd_mm),
            format_decimal(self.convergence_m),
            self.stereo_mode.as_str(),
        )
    }
}

/// [`RouteHandler`] implementation for *DEATH STRANDING 2: ON THE BEACH* (`route: decima`, `#448`).
pub struct DecimaRoute;

/// Single static [`RouteHandler`] value exported by the Decima route module (`#448`).
pub static ROUTE: DecimaRoute = DecimaRoute;

impl RouteHandler for DecimaRoute {
    /// Returns `"decima"`, matched against `route: decima` in `.recipe` files.
    fn id(&self) -> &'static str {
        "decima"
    }

    /// Returns [`DECIMA_KEYS`]: `decima-ipd-mm`, `decima-convergence-m`, and `decima-stereo-mode`.
    fn allowed_keys(&self) -> &'static [&'static str] {
        &DECIMA_KEYS
    }

    /// Validates optional `decima-*` settings via [`DecimaSettings::from_route`].
    fn check_settings(&self, settings: &RouteSettings) -> Result<(), String> {
        DecimaSettings::from_route(settings).map(|_| ())
    }

    /// Returns an empty pin list because `version.dll` is cross-compiled locally from
    /// `games/death-stranding-2/` via `tools/build-win.sh --ds2 --install` with zero external
    /// binary downloads.
    fn pins_to_fetch(&self, _settings: &RouteSettings) -> Vec<String> {
        Vec::new()
    }

    /// Stages `<paths.data>/bin/decima/version.dll`, `flat3d-decima.ini`, and `.flat3d-decima`
    /// into `<ctx.game.install_dir>` through the unified [`Journal`] and returns
    /// `WINEDLLOVERRIDES="version=n,b"`.
    fn apply(&self, ctx: &ApplyContext<'_>) -> Result<(Journal, RouteEnv), String> {
        let parsed =
            DecimaSettings::from_route(ctx.settings).map_err(|e| format!("bad-recipe: {e}"))?;
        let proxy_source = ctx.paths.data.join(PROXY_REL_PATH);
        let journal = apply_files(
            ctx.game.key.clone(),
            &ctx.game.install_dir,
            &proxy_source,
            &parsed,
        )?;
        Ok((journal, decima_route_env()))
    }
}

/// Constructs the launch-time [`RouteEnv`] instructing Wine/Proton to prefer the staged local
/// `version.dll` proxy (`native,builtin`).
fn decima_route_env() -> RouteEnv {
    RouteEnv {
        env: vec![("WINEDLLOVERRIDES".into(), "version=n,b".into())],
        unset: Vec::new(),
        args: Vec::new(),
    }
}

/// Stages `proxy_source` (`version.dll`), `flat3d-decima.ini`, and `.flat3d-decima` into
/// `game_dir`, recording every created or replaced file in a [`Journal`] and rolling back via
/// [`undo::rollback`] on any error.
///
/// # Errors
/// Returns coded error strings:
/// - `"not-found: ..."` when `proxy_source` is missing or not a regular file,
/// - `"refused: ..."` when `.flat3d-backup` files exist without `.flat3d-decima`,
/// - `"io: ..."` if copying or writing any staged file fails (after restoring prior state).
pub fn apply_files(
    key: crate::recipes::StoreKey,
    game_dir: &Path,
    proxy_source: &Path,
    settings: &DecimaSettings,
) -> Result<Journal, String> {
    if !proxy_source.is_file() {
        return Err(
            "not-found: Death Stranding 2 Decima proxy DLL is not installed; run tools/build-win.sh --ds2 --install"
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
                "refused: Decima backup already exists without {MARKER_FILENAME}: {}",
                backup.display()
            ));
        }
    }

    let ini_bytes = settings.to_ini_text().into_bytes();
    let mut journal = Journal::new(key);
    let result = (|| {
        journal
            .copy_file(proxy_source, &proxy_dest, &backup_path(&proxy_dest))
            .map_err(|e| io_error("install", &proxy_dest, e))?;
        journal
            .write_file(&config_dest, &ini_bytes, &backup_path(&config_dest))
            .map_err(|e| io_error("write", &config_dest, e))?;
        crate::fsx::write_atomic(&marker, b"flat3d-decima\n")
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

/// Formats an `f32` with at least one fractional digit (`64.0`, `3.0`, `62.5`) for deterministic
/// INI output.
fn format_decimal(value: f32) -> String {
    if value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        value.to_string()
    }
}

/// Computes the sibling `<path>.flat3d-backup` path for a staged file inside `<game_dir>`.
fn backup_path(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}{BACKUP_SUFFIX}", path.to_string_lossy()))
}

/// Formats an `io::Error` with the `"io: cannot <action> <path>: <error>"` prefix parsed by
/// [`crate::injectors::string_api_error`].
fn io_error(action: &str, path: &Path, error: std::io::Error) -> String {
    format!("io: cannot {action} {}: {error}", path.display())
}
