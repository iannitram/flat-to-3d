//! Canonical data transfer types, error taxonomy, and single-line JSON `Response<T>` contract
//! shared across both UI faces and the CLI (`docs/code-map.md`, *API shape*).
//!
//! # Architectural Responsibility & Dual-Face Consumption
//! Every structured payload crossing out of `flat3d_inject` is defined in this module so the
//! engine maintains a single strongly typed schema:
//! - **Desktop Mode (`crates/app`, `iced` GUI)** imports these Rust structs directly (for example
//!   [`GlassesState`], [`Game`], [`GameRow`], [`DoctorReport`], [`UndoResult`], and [`ApiError`])
//!   and renders them in native views without JSON serialization overhead.
//! - **Game Mode (`decky/` QAM plugin)** invokes `flat3d-inject <command> --json` via
//!   `decky/main.py`. [`crate::cli::render`] wraps the command's return value or [`ApiError`] in
//!   [`Response<T>`] and serializes it with `serde_json::to_string` as **one single-line JSON
//!   object** on stdout, matching `decky/src/types.ts`:
//!
//! ```json
//! {"ok":true,"command":"switch get","data":{"appid":2651280,"on":true}}
//! {"ok":false,"command":"inject","error":{"code":"not-found","message":"app 999 is not installed"}}
//! ```
//!
//! # Locked Error Code Contract
//! [`ERROR_CODES`] and [`error_help`] define the exact eight machine-readable error codes, their
//! retryability flags, and verbatim remediation hints. Contract tests (`api_response.rs` and
//! `code_map_errors.rs`) verify that `docs/code-map.md` mirrors [`ERROR_CODES`] and [`error_help`]
//! word for word, and [`crate::cli::exit_code`] maps `"usage"` and `"not-built"` to exit code `2`
//! and all operational error codes to exit code `1`.

use serde::{Deserialize, Serialize};

/// Installed store game joined with its stereo recipe readiness status (`flat3d-inject list`).
///
/// Produced by [`crate::catalog::join`], sorted and filtered by [`crate::status`], and enriched
/// into UI presentation rows ([`GameRow`]) by [`crate::face::rows::game_rows`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Game {
    /// Numeric Steam application ID (`0` for non-Steam stores).
    pub appid: u32,
    /// Canonical store-qualified identifier (`"steam:<appid>"` or non-Steam `<store>:<id>`,
    /// `#437`).
    pub store_key: String,
    /// Human-readable game title from the store manifest.
    pub name: String,
    /// Absolute filesystem path to the game's installation directory.
    pub install_dir: String,
    /// Stereo readiness tier from [`crate::status::STATUSES`] (defaults to `"untested"` when no
    /// `.recipe` file exists for this title).
    pub status: String,
    /// `true` when a matching `.recipe` file was found and validated in `EnginePaths::recipe_dirs`.
    pub has_recipe: bool,
}

impl Game {
    /// Returns the canonical [`crate::recipes::StoreKey`] parsed from `self.store_key` (falling
    /// back to `StoreKey::Steam(self.appid)` if `store_key` is unparseable), used to look up this
    /// game in keyed recipe maps and deterministic tie-breaking sorts.
    pub fn key(&self) -> crate::recipes::StoreKey {
        self.store_key
            .parse()
            .unwrap_or(crate::recipes::StoreKey::Steam(self.appid))
    }
}

/// Public API projection of a validated stereo `.recipe` file (`recipes/<id>-<slug>.recipe`).
///
/// Mirrors the core metadata fields of [`crate::recipes::Recipe`] without internal route-specific
/// key/value bags (`extra`), giving UI panels and JSON consumers a flat, stable schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recipe {
    /// Steam application ID (`0` for non-Steam [`crate::recipes::StoreKey`] variants).
    pub appid: u32,
    /// Canonical game title declared in the recipe's `name:` field.
    pub name: String,
    /// Readiness status tier (`works-now`, `likely`, `build`, `not-safe`, `wont-work`, `untested`).
    pub status: String,
    /// Stereo injection route identifier (for example `uevr`, `geo11`, `aw2`, or `port`).
    pub route: String,
    /// Underlying game engine name (for example `Unreal Engine 4`, `Decima`, `Northlight`).
    pub engine: String,
    /// Graphics API targeted by the stereo route (`dx12`, `dx11`, or `vulkan`).
    pub api: String,
    /// Upstream mod or reference URL, or `"none"` for built-in/first-party hooks.
    pub mod_url: String,
    /// Whether the stereo solution is free/open (`"yes"` or `"no"`).
    pub free: String,
    /// Anti-cheat / online safety classification (`"yes"`, `"offline"`, or `"no"`).
    pub safe: String,
    /// ISO-8601 date (`YYYY-MM-DD`) when this recipe was last verified, or `"untested"`.
    pub checked: String,
}

impl From<&crate::recipes::Recipe> for Recipe {
    /// Clones the public metadata fields of an internal [`crate::recipes::Recipe`] into the
    /// wire-level [`Recipe`] DTO, omitting internal route-specific `extra` parameters.
    fn from(r: &crate::recipes::Recipe) -> Self {
        Recipe {
            appid: r.appid,
            name: r.name.clone(),
            status: r.status.clone(),
            route: r.route.clone(),
            engine: r.engine.clone(),
            api: r.api.clone(),
            mod_url: r.mod_url.clone(),
            free: r.free.clone(),
            safe: r.safe.clone(),
            checked: r.checked.clone(),
        }
    }
}

/// Three-state display connection and mode classification for stereoscopic glasses (`#431`, M35).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GlassesState {
    /// No supported stereoscopic glasses detected on any connected DRM connector.
    #[serde(rename = "not-connected")]
    NotConnected,
    /// Glasses connected in standard 2D single-eye mode (for example `1920x1080` at 60/90/120 Hz).
    #[serde(rename = "normal")]
    Normal,
    /// Glasses connected and switched to Full-SBS 3D mode (`3840x1080` at 60 Hz).
    #[serde(rename = "3d")]
    ThreeD,
}

impl GlassesState {
    /// Canonical JSON/CLI wire token (`"not-connected"`, `"normal"`, or `"3d"`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotConnected => "not-connected",
            Self::Normal => "normal",
            Self::ThreeD => "3d",
        }
    }

    /// Returns `true` iff the glasses are connected in Full-SBS 3D mode (`Self::ThreeD`).
    pub fn is_3d(self) -> bool {
        matches!(self, Self::ThreeD)
    }
}

/// Live Xreal One Pro display-mode report returned by `flat3d-inject status`.
///
/// Summarizes whether the glasses are disconnected (`"not-connected"`), connected in standard
/// `1920x1080` 2D mode (`"normal"`), or switched into `3840x1080` @ 60 Hz Full-SBS stereo mode
/// (`"3d"`), alongside a human-readable status line for Desktop Mode and Decky headers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusReport {
    /// Machine-readable display state token (`"not-connected"`, `"normal"`, or `"3d"`), matching
    /// [`GlassesState::as_str`].
    pub glasses: String,
    /// Human-readable description of the current glasses state shown in CLI text output and UI
    /// banners.
    pub message: String,
}

/// Outcome of applying a game's stereo route (`flat3d-inject inject <appid>`).
///
/// Returned by [`crate::injectors::inject`] after placing or updating hook DLLs, proxy shims,
/// Proton prefix files, and reversible INI edits for `appid`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InjectResult {
    /// Steam application ID whose files or Proton prefix were prepared for Full-SBS 3D.
    pub appid: u32,
    /// Identifier of the stereo route handler that ran (such as `"uevr"`, `"geo11"`, or `"aw2"`).
    pub route: String,
    /// Whether `inject` also launched the game process (`false` when only staging files).
    pub launched: bool,
    /// Concise single-line human summary suitable for CLI stdout or toast notifications.
    pub summary: String,
}

/// Summary of every file, backup, INI key, directory, and launch option restored by
/// `flat3d-inject undo <appid>`.
///
/// Populated from the per-game undo record (`~/.local/share/flat3d/undo/<appid>.txt`) by
/// [`crate::undo::undo_game`]; an absent undo record succeeds idempotently with an empty
/// `restored` list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoResult {
    /// Steam application ID that was reverted to its clean pre-injection state.
    pub appid: u32,
    /// Ordered human-readable descriptions of each reversed action (removed files, restored
    /// backups, reverted INI keys, pruned empty directories, or restored launch options).
    pub restored: Vec<String>,
    /// Single-line human summary printed in non-JSON CLI mode and shown in UI feedback.
    pub summary: String,
}

/// Rewritten Steam launch-options string returned by `flat3d-inject launch add|remove`.
///
/// Decky's TypeScript layer passes `options` directly to
/// `SteamClient.Apps.SetAppLaunchOptions(appid, options)` so Steam runs (or stops running)
/// `flat3d-run %command%` while preserving user wrappers like `mangohud` and trailing game args.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LaunchText {
    /// Complete updated Steam launch-option string (empty when `flat3d-run %command%` was the
    /// sole wrapper and was removed).
    pub options: String,
}

/// Diff plan for synchronizing Steam's `"3D Ready"` dynamic library collection
/// (`flat3d-inject collection`).
///
/// Computed purely in Rust by [`crate::face::collection::collection_diff`] so Decky only has to
/// apply `add` and `remove` against Steam's `collectionStore` without duplicating eligibility
/// rules in TypeScript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CollectionPlan {
    /// Canonical Steam collection display name ([`crate::face::collection::COLLECTION_NAME`],
    /// `"3D Ready"`).
    pub name: String,
    /// Sorted, deduplicated list of Steam app IDs that currently qualify for `"3D Ready"`
    /// (`status == "works-now"`).
    pub wanted: Vec<u32>,
    /// Sorted list of qualifying app IDs missing from the caller's current collection snapshot.
    pub add: Vec<u32>,
    /// Sorted list of stale app IDs present in the caller's collection snapshot that no longer
    /// qualify.
    pub remove: Vec<u32>,
}

/// Tail slice of `~/.local/state/flat3d/run.log` returned by `flat3d-inject logs`.
///
/// Supplies both pre-split `lines` (for per-line error highlighting in Desktop Mode and Decky via
/// [`crate::face::logs::is_error_line`]) and newline-joined `text` (for copy-to-clipboard and raw
/// CLI printing).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogLines {
    /// Up to `limit` most recent non-empty log lines in chronological order.
    pub lines: Vec<String>,
    /// `lines` joined with `'\n'` (empty string when `run.log` is missing or empty).
    pub text: String,
}

/// Result of a single readiness probe inside [`DoctorReport`] (`flat3d-inject doctor`).
///
/// When `ok` is `false`, `fix` carries an actionable shell command or concrete operator step;
/// advisory checks (such as matched `.system` or `.display` hardware notes) keep `ok: true` with
/// an empty `fix` so known quirks are surfaced without turning the overall report red.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DoctorCheck {
    /// Stable probe identifier (for example `"wrapper"`, `"steam"`, `"pins"`, `"injector"`,
    /// `"glasses"`, or `"system"`).
    pub name: String,
    /// `true` if this check passed (or is purely informational); `false` if operator action is
    /// required.
    pub ok: bool,
    /// Human-readable observation (resolved path, recipe count, glasses mode, matched `.system`
    /// note, or failure symptom).
    pub detail: String,
    /// Runnable command or step to resolve a failing check, or `""` when `ok` is `true`.
    pub fix: String,
}

/// Aggregated health report returned by `flat3d-inject doctor`.
///
/// `ok` is the logical conjunction (`all`) of every [`DoctorCheck::ok`] in `checks`. Note that in
/// `--json` mode, `flat3d-inject doctor --json` still wraps `DoctorReport` in
/// `Response::success("doctor", report)` (outer `Response.ok == true` because the doctor command
/// itself executed), while [`crate::cli::run`] inspects `report.ok` to exit with status `1` when
/// any check failed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DoctorReport {
    /// `true` iff every check in `checks` reported `ok: true`.
    pub ok: bool,
    /// Ordered list of readiness checks evaluated against the host environment.
    pub checks: Vec<DoctorCheck>,
}

/// Step-by-step execution report returned by `flat3d-inject setup fetch <key>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetupReport {
    /// Ordered human-readable descriptions of each completed download/verification/unpack step.
    pub steps: Vec<String>,
    /// Concise single-line outcome summary (for example `"fetched uevr"`).
    pub summary: String,
}

/// Exhaustive registry of the eight machine-readable [`ApiError::code`] strings emitted by the
/// engine.
///
/// Locked against `docs/code-map.md` and [`error_help`]: every entry here must return a non-empty
/// remediation hint from [`error_help`].
pub const ERROR_CODES: [&str; 8] = [
    "usage",
    "not-built",
    "not-found",
    "bad-recipe",
    "refused",
    "link-not-ready",
    "command-failed",
    "io",
];

/// Looks up `(retryable, help_text)` for one of the canonical [`ERROR_CODES`].
///
/// # Inputs & Outputs
/// - `code`: machine-readable [`ApiError::code`] string.
/// - Returns `(retryable, fix_hint)`:
///   - `retryable == false` for deterministic caller/input/config errors (`usage`, `not-built`,
///     `not-found`, `bad-recipe`, `refused`) where retrying unchanged arguments cannot succeed.
///   - `retryable == true` for transient environment, external tool, or filesystem failures
///     (`link-not-ready`, `command-failed`, `io`) where fixing host state and retrying makes
///     sense.
///   - Unknown codes return `(false, "")`.
pub fn error_help(code: &str) -> (bool, &'static str) {
    match code {
        "usage" => (
            false,
            "check the command against the usage line in the message",
        ),
        "not-built" => (
            false,
            "this part is not built yet; the message names the work package that builds it",
        ),
        "not-found" => (
            false,
            "check the name or path in the message; flat3d-inject list shows the installed games",
        ),
        "bad-recipe" => (false, "fix the recipe file named in the message"),
        "refused" => (
            false,
            "do what the message names first, then run the command again",
        ),
        "link-not-ready" => (true, "systemctl --user restart flat3d-link.service"),
        "command-failed" => (
            true,
            "check the command named in the message, then run it again",
        ),
        "io" => (
            true,
            "check the path in the message, then run the command again",
        ),
        _ => (false, ""),
    }
}

/// Structured engine error carrying one of [`ERROR_CODES`] and a context-rich human message.
///
/// Serialized inside [`Response::error`] in `--json` mode, formatted as `<code_or_msg>` on stderr
/// in human CLI mode, and mapped to POSIX exit status `1` or `2` by [`crate::cli::exit_code`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiError {
    /// Machine-readable error category from [`ERROR_CODES`] (such as `"usage"`, `"not-found"`,
    /// `"bad-recipe"`, or `"io"`).
    pub code: String,
    /// Specific diagnostic naming the offending flag, appid, path, or subprocess failure.
    pub message: String,
}

impl ApiError {
    /// Constructs an [`ApiError`] from a canonical [`ERROR_CODES`] token and diagnostic message.
    pub fn new(code: &str, message: &str) -> Self {
        ApiError {
            code: code.to_string(),
            message: message.to_string(),
        }
    }
}

impl From<crate::NotBuilt> for ApiError {
    /// Converts a [`crate::NotBuilt`] roadmap sentinel into an [`ApiError`] with code
    /// `"not-built"` (mapped to CLI exit code `2`).
    fn from(e: crate::NotBuilt) -> Self {
        ApiError::new("not-built", &e.to_string())
    }
}

#[cfg(test)]
mod error_help_tests {
    use super::{error_help, ERROR_CODES};

    #[test]
    fn every_error_code_has_help() {
        for code in ERROR_CODES {
            assert!(!error_help(code).1.is_empty(), "{code}");
        }
    }
}

/// Single-line JSON envelope emitted by every `flat3d-inject <command> --json` invocation.
///
/// # Wire Invariants
/// - `ok == true`: `data` is serialized (`Some(T)`) and `error` is omitted from the JSON object
///   via `skip_serializing_if = "Option::is_none"`.
/// - `ok == false`: `error` is serialized (`Some(ApiError)`) and `data` is omitted.
/// - `command` always echoes the canonical command name (for example `"list"`, `"switch set"`, or
///   `"setup fetch"`, or `""` when top-level argument parsing fails before identifying a command)
///   so async Decky callers and log correlation can match responses to requests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Response<T> {
    /// `true` when the command succeeded and `data` is populated; `false` when `error` is set.
    pub ok: bool,
    /// Canonical CLI command name that produced this envelope.
    pub command: String,
    /// Command-specific success payload; omitted from serialized JSON when `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>,
    /// Structured error payload on failure; omitted from serialized JSON when `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ApiError>,
}

impl<T> Response<T> {
    /// Wraps `data` in a successful (`ok: true`) [`Response`] envelope tagged with `command`.
    pub fn success(command: &str, data: T) -> Self {
        Response {
            ok: true,
            command: command.to_string(),
            data: Some(data),
            error: None,
        }
    }

    /// Wraps `error` in a failed (`ok: false`) [`Response`] envelope tagged with `command`.
    pub fn failure(command: &str, error: ApiError) -> Self {
        Response {
            ok: false,
            command: command.to_string(),
            data: None,
            error: Some(error),
        }
    }
}

/// Per-game 3D toggle state returned by `flat3d-inject switch get` and `switch set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitchState {
    /// Target Steam application ID.
    pub appid: u32,
    /// `true` when 3D mode is enabled for `appid` (the default for all games); `false` when
    /// explicitly recorded as `game-off` in `~/.config/flat3d/settings`.
    pub on: bool,
}

/// Per-game live 3D control state (`SPEC.md` M41, ruling 79) returned by `flat3d-inject control
/// get` / `control set` and embedded in every [`GameRow`].
///
/// Mirrors [`crate::live_control::LiveControl`] plus the game's [`crate::recipes::StoreKey`] so the
/// faces and the CLI share one depth / `stereo_3d` / `sbs` / change-counter schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveControlState {
    /// Canonical store-qualified game key (`"steam:<appid>"` or `"epic:<name>"`).
    pub store_key: String,
    /// Current depth slider value (`0` is flat), clamped to the recipe's depth range.
    pub depth: u32,
    /// `true` while the in-game 3D switch is on.
    pub stereo_3d: bool,
    /// `true` while the in-game SBS switch is on.
    pub sbs: bool,
    /// Monotonic change counter, bumped by every control change.
    pub seq: u64,
}

/// Summary of files written/removed and commands executed by `flat3d-inject install` or
/// `flat3d-inject uninstall`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallReport {
    /// Filesystem paths written (during `install`) or deleted/cleaned up (during `uninstall`).
    pub written: Vec<String>,
    /// External commands executed during the operation (empty in rootless user-space installs).
    pub ran: Vec<String>,
    /// Human-readable one-line summary of the installation or uninstallation result.
    pub summary: String,
}

pub use crate::face::rows::GameRow;
pub use crate::stereo_xray::ComfortVerdict;
pub use crate::stereo_xray::TileZone;
pub use crate::stereo_xray::XrayReport;
