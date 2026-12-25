//! 007 First Light (`steam:3768760`, IO Interactive Glacier Engine, Direct3D 12) `Retail/dinput8.dll`
//! stereo plugin and `flat3d-glacier.ini` staging (`#291`, `#294`, `#295`, `#296`, `#298`,
//! `SPEC.md` M31 & M40, rulings 7, 44, 52, 56, 57, 64, 66, 67, 70, 74, 75 & 77).
//!
//! # Architectural Purpose
//! IO Interactive's Glacier Engine in *007 First Light* (`007FirstLight.exe` inside
//! `<game_dir>/Retail/`) runs exclusively on Direct3D 12 (`vkd3d-proton`) and constructs a dormant
//! `ZRenderVRDeviceDummy` instance (`[ZRenderDevice + 0x17cc0]`) on every launch (`FR` `#288`,
//! `docs/hooks/3768760-007-first-light.md`). Neither UEVR nor Geo-11 applies, and SteamVR/OpenVR
//! is unused by the executable and excluded by ruling 70.
//!
//! Instead, Flat to 3D's `glacier` route cross-compiles a self-contained Windows x64 `dinput8.dll`
//! proxy (`games/007-first-light/`, built via `tools/build-win.sh --007 --install` into
//! `<paths.data>/bin/glacier/dinput8.dll`) and stages it into `<game_dir>/<glacier-exe-dir>/`
//! (default `Retail/`) alongside a deterministic `flat3d-glacier.ini` configuration file.
//!
//! At launch under Proton (`WINEDLLOVERRIDES="dinput8=n,b"`):
//! 1. Wine loads `<target_dir>/dinput8.dll` into `007FirstLight.exe`, lazily forwarding all five
//!    DirectInput 8 exports to `<SystemDirectory>\dinput8.dll` via `InitOnceExecuteOnce` outside
//!    `DllMain`'s loader lock while ignoring helper executables.
//! 2. When `glacier-offline: yes` (`offline=1`), WinSock `connect` / `WSAConnect` IAT hooks refuse
//!    non-loopback outbound connections with `WSAECONNREFUSED`, reproducing `#290`'s verified
//!    `"Continue in offline mode"` flow so a modified client never talks to IOI online servers.
//! 3. Following Ruling 52, the plugin verifies all 11 required Glacier signatures at their verified
//!    RVAs first and falls back to unique `.text` masked byte-pattern scans (`count == 1`),
//!    leaving the game running flat if any signature fails verification.
//! 4. On `ZRenderDevice::Present`, it enables `ZRenderVRDeviceDummy` in `stereo3d` mode
//!    (`+0x780 = 1`, `SetMode(1)`, `Activate()`), locks virtual HMD pose to identity (ruling 67),
//!    and composites `1920x1080` eye views into `3840x1080` Full-SBS at `IDXGISwapChain::Present`.
//!
//! # Transactional Staging & Byte-Exact Undo ([`GlacierRoute::apply`])
//! - **Local Build Artifact Check**: Verifies `<paths.data>/bin/glacier/dinput8.dll` exists before
//!   touching `<game_dir>`, returning a coded `"not-found: ..."` diagnostic naming
//!   `tools/build-win.sh --007 --install` when missing.
//! - **Orphaned-Backup Refusal**: Refuses (`"refused: ..."`) if `dinput8.dll.flat3d-backup` or
//!   `flat3d-glacier.ini.flat3d-backup` exists in `<target_dir>` without `.flat3d-glacier`.
//! - **Unified Change Journal (`flat3d-journal 1`)**: Records any newly created `<target_dir>`
//!   ancestors via [`Journal::create_dir_all`], stages `dinput8.dll` via [`Journal::copy_file`],
//!   writes `flat3d-glacier.ini` via [`Journal::write_file`], and records `.flat3d-glacier` last,
//!   rolling back via [`undo::rollback`] on any mid-flight I/O error.

use crate::injectors::{ApplyContext, RouteEnv, RouteHandler};
use crate::recipes::{RouteSettings, StoreKey};
use crate::undo::{self, Journal};
use std::path::{Component, Path, PathBuf};

/// Exhaustive list of optional `.recipe` tuning keys accepted by `route: glacier` (`#298`).
pub const GLACIER_KEYS: [&str; 4] = [
    "glacier-exe-dir",
    "glacier-ipd-mm",
    "glacier-checked-build",
    "glacier-offline",
];

/// Default relative executable subdirectory for *007 First Light* (`<game_dir>/Retail/`).
pub const DEFAULT_EXE_DIR: &str = "Retail";

/// Default interpupillary eye separation in millimetres (`64.0` mm, valid range `40.0..=85.0`).
pub const DEFAULT_IPD_MM: f32 = 64.0;

/// Minimum allowed `glacier-ipd-mm` setting in millimetres.
pub const MIN_IPD_MM: f32 = 40.0;

/// Maximum allowed `glacier-ipd-mm` setting in millimetres.
pub const MAX_IPD_MM: f32 = 85.0;

/// Relative path under `<paths.data>` where `tools/build-win.sh --007 --install` installs the
/// cross-compiled Windows x64 Glacier `dinput8.dll` plugin.
pub const PLUGIN_REL_PATH: &str = "bin/glacier/dinput8.dll";

/// Target proxy DLL filename staged beside `007FirstLight.exe`.
pub const PLUGIN_FILENAME: &str = "dinput8.dll";

/// Runtime stereo configuration INI filename staged beside `007FirstLight.exe`.
pub const CONFIG_FILENAME: &str = "flat3d-glacier.ini";

/// Idempotency sentinel file written last into `<target_dir>/.flat3d-glacier` and tracked in
/// [`Journal::entries`] so `undo` removes it automatically.
pub const MARKER_FILENAME: &str = ".flat3d-glacier";

/// Sibling backup suffix appended when preserving a pre-existing `dinput8.dll` or
/// `flat3d-glacier.ini` inside `<target_dir>`.
pub const BACKUP_SUFFIX: &str = ".flat3d-backup";

/// Validated stereo tuning parameters resolved from a Glacier recipe's [`RouteSettings`].
#[derive(Debug, Clone, PartialEq)]
pub struct GlacierSettings {
    /// Relative executable folder inside `<game_dir>` (`"Retail"` by default).
    pub exe_dir: String,
    /// Interpupillary distance in millimetres (`40.0..=85.0`, default [`DEFAULT_IPD_MM`]).
    pub ipd_mm: f32,
    /// Optional expected Steam build ID string (ASCII digits, e.g. `"26430236"`).
    pub checked_build: Option<String>,
    /// Whether to arm the WinSock non-loopback offline guard (`true` by default, `#290`).
    pub offline: bool,
}

impl Default for GlacierSettings {
    fn default() -> Self {
        Self {
            exe_dir: DEFAULT_EXE_DIR.to_string(),
            ipd_mm: DEFAULT_IPD_MM,
            checked_build: None,
            offline: true,
        }
    }
}

impl GlacierSettings {
    /// Parses and validates [`RouteSettings`] into [`GlacierSettings`].
    ///
    /// Rejects unknown keys, empty/absolute/traversing `glacier-exe-dir` paths, out-of-range or
    /// non-finite `glacier-ipd-mm` (`40.0..=85.0`), non-digit `glacier-checked-build` strings, and
    /// values other than `"yes"` or `"no"` for `glacier-offline`.
    pub fn from_route(settings: &RouteSettings) -> Result<Self, String> {
        let mut parsed = Self::default();
        for (key, value) in settings {
            match key.as_str() {
                "glacier-exe-dir" => {
                    if !is_safe_relative_subdir(value) {
                        return Err(format!(
                            "bad value for `glacier-exe-dir`: `{value}` (expected relative subfolder without `..` or leading `/`)"
                        ));
                    }
                    parsed.exe_dir = value.clone();
                }
                "glacier-ipd-mm" => {
                    let v = value
                        .parse::<f32>()
                        .ok()
                        .filter(|n| n.is_finite() && (MIN_IPD_MM..=MAX_IPD_MM).contains(n))
                        .ok_or_else(|| {
                            format!(
                                "bad value for `glacier-ipd-mm`: `{value}` (expected {MIN_IPD_MM:.1}..={MAX_IPD_MM:.1})"
                            )
                        })?;
                    parsed.ipd_mm = v;
                }
                "glacier-checked-build" => {
                    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                        return Err(format!(
                            "bad value for `glacier-checked-build`: `{value}` (expected non-empty digits)"
                        ));
                    }
                    parsed.checked_build = Some(value.clone());
                }
                "glacier-offline" => {
                    parsed.offline = match value.as_str() {
                        "yes" => true,
                        "no" => false,
                        _ => {
                            return Err(format!(
                                "bad value for `glacier-offline`: `{value}` (expected `yes` or `no`)"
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

    /// Renders deterministic `flat3d-glacier.ini` contents consumed at startup by
    /// `games/007-first-light` (`Retail/dinput8.dll`).
    pub fn to_ini_text(&self) -> String {
        let mut out = String::from("# Generated by flat3d-inject (route: glacier)\n[glacier]\n");
        out.push_str(&format!("ipd_mm={}\n", format_decimal(self.ipd_mm)));
        if let Some(build) = &self.checked_build {
            out.push_str(&format!("checked_build={build}\n"));
        }
        out.push_str(&format!(
            "offline={}\n\
             sbs_width=3840\n\
             sbs_height=1080\n\
             eye_width=1920\n\
             eye_height=1080\n",
            if self.offline { 1 } else { 0 }
        ));
        out
    }
}

/// [`RouteHandler`] implementation for *007 First Light* (`route: glacier`, `#298`).
pub struct GlacierRoute;

/// Single static [`RouteHandler`] value exported by the Glacier route module (`#298`).
pub static ROUTE: GlacierRoute = GlacierRoute;

impl RouteHandler for GlacierRoute {
    /// Returns `"glacier"`, matched against `route: glacier` in `.recipe` files.
    fn id(&self) -> &'static str {
        "glacier"
    }

    /// Returns [`GLACIER_KEYS`]: `glacier-exe-dir`, `glacier-ipd-mm`, `glacier-checked-build`,
    /// and `glacier-offline`.
    fn allowed_keys(&self) -> &'static [&'static str] {
        &GLACIER_KEYS
    }

    /// Validates optional `glacier-*` settings via [`GlacierSettings::from_route`].
    fn check_settings(&self, settings: &RouteSettings) -> Result<(), String> {
        GlacierSettings::from_route(settings).map(|_| ())
    }

    /// Returns an empty pin list because `dinput8.dll` is cross-compiled locally from
    /// `games/007-first-light/` via `tools/build-win.sh --007 --install` with zero external binary
    /// downloads.
    fn pins_to_fetch(&self, _settings: &RouteSettings) -> Vec<String> {
        Vec::new()
    }

    /// Stages `<paths.data>/bin/glacier/dinput8.dll`, `flat3d-glacier.ini`, and `.flat3d-glacier`
    /// into `<ctx.game.install_dir>/<glacier-exe-dir>` through the unified [`Journal`] and returns
    /// `WINEDLLOVERRIDES="dinput8=n,b"`.
    fn apply(&self, ctx: &ApplyContext<'_>) -> Result<(Journal, RouteEnv), String> {
        let parsed =
            GlacierSettings::from_route(ctx.settings).map_err(|e| format!("bad-recipe: {e}"))?;
        let plugin_source = ctx.paths.data.join(PLUGIN_REL_PATH);
        let journal = apply_files(
            ctx.game.key.clone(),
            &ctx.game.install_dir,
            &plugin_source,
            &parsed,
        )?;
        Ok((journal, glacier_route_env()))
    }
}

/// Constructs the launch-time [`RouteEnv`] instructing Wine/Proton to load the staged local
/// `dinput8.dll` plugin (`native,builtin`).
pub fn glacier_route_env() -> RouteEnv {
    RouteEnv {
        env: vec![("WINEDLLOVERRIDES".into(), "dinput8=n,b".into())],
        unset: Vec::new(),
        args: Vec::new(),
    }
}

/// Stages `plugin_source` (`dinput8.dll`), `flat3d-glacier.ini`, and `.flat3d-glacier` into
/// `<game_dir>/<settings.exe_dir>`, recording every created directory, created file, or replaced
/// file in a [`Journal`] and rolling back via [`undo::rollback`] on any error.
///
/// # Errors
/// Returns coded error strings:
/// - `"not-found: ..."` when `plugin_source` is missing or not a regular file,
/// - `"refused: ..."` when `.flat3d-backup` files exist without `.flat3d-glacier`,
/// - `"io: ..."` if directory creation or file staging fails (after restoring prior state).
pub fn apply_files(
    key: StoreKey,
    game_dir: &Path,
    plugin_source: &Path,
    settings: &GlacierSettings,
) -> Result<Journal, String> {
    if !plugin_source.is_file() {
        return Err(
            "not-found: 007 First Light Glacier plugin DLL is not installed; run tools/build-win.sh --007 --install"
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
                "refused: Glacier backup already exists without {MARKER_FILENAME}: {}",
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
        crate::fsx::write_atomic(&marker, b"flat3d-glacier\n")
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

/// Checks that `value` is a safe relative subdirectory path containing only non-empty normal path
/// segments (no leading `/`, no `\`, no `.` or `..`, and no Windows drive prefix).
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

/// Formats an `f32` with at least one fractional digit (`64.0`, `62.5`) for deterministic INI
/// output.
fn format_decimal(value: f32) -> String {
    if value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        value.to_string()
    }
}

/// Computes the sibling `<path>.flat3d-backup` path for a staged file inside `<target_dir>`.
fn backup_path(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}{BACKUP_SUFFIX}", path.to_string_lossy()))
}

/// Formats an `io::Error` with the `"io: cannot <action> <path>: <error>"` prefix parsed by
/// [`crate::injectors::string_api_error`].
fn io_error(action: &str, path: &Path, error: std::io::Error) -> String {
    format!("io: cannot {action} {}: {error}", path.display())
}
