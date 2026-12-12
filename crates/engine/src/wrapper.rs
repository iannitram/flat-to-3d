//! Launch wrapper orchestration: 3D-or-flat execution via [`crate::launch_decision`], environment
//! assembly, automatic flat-launch restoration (`SPEC.md` M40), and active session run records
//! (`#432`, `#433`, `#434`, `#435`, `SPEC.md` M9, M30, M40).
//!
//! # Architectural Purpose
//! Whenever Steam launches a wrapped title (`flat3d-run %command%`), this module queries
//! [`crate::launch_decision::decide`] with the live [`GlassesState`], per-game 3D switch, and
//! validated [`Recipe`] to decide whether to engage a Full-SBS (`3840x1080`) stereoscopic 3D route
//! or hand off an untouched 2D ("flat") launch, prepares any required Proton prefix / game
//! directory files (or reverses persistent 3D route mutations via
//! [`crate::undo::undo_route_changes`] when launching flat), computes the environment delta, writes
//! an observable run record before `exec`, and invokes the caller-supplied launcher closure. No
//! snapshot file (`link.json`) is ever read.
//!
//! # The "Never Break Flat Launch" Guarantee
//! A core safety invariant of `flat3d-run` is that **no engine error, missing pin, malformed
//! recipe, unreadable switch file, or disconnected Xreal One Pro display may block a game from
//! starting**. Every failure path inside [`prepare_with_route`] and [`run_with_glasses`] is caught
//! and converted into a flat [`Launch`] with [`RunMode::Flat`] and an empty [`ExecSpec`]
//! environment delta (`env: []`, `unset: []`), ensuring Steam launches the game in normal flat
//! mode while recording the exact fallback reason code in `<state_dir>/runs/` and `run.log`.
//!
//! # Step-by-Step Lifecycle ([`run_with_glasses`])
//! 1. **Read User Switches**: Loads `~/.config/flat3d/settings` (per-`appid` overrides). Errors
//!    are prefixed with `"settings: ..."` (`reason` code `"settings-error"`).
//! 2. **Resolve & Validate Recipe**: Extracts `SteamAppId` (falling back to `SteamGameId`), locates
//!    `<appid>-*.recipe` across `paths.recipe_dirs`, parses core metadata, and validates allowed
//!    field values. Errors are prefixed with `"recipe: ..."` (`reason` code `"recipe-error"`).
//! 3. **Unified 3D/Flat Decision ([`plan`] -> [`crate::launch_decision::decide`])**: Evaluates
//!    static recipe gates (`no-recipe`, `not-safe`, `not-works-now`, `no-route`), the per-game 3D
//!    switch (`game-switch-off`), and [`GlassesState`] (`glasses-not-connected`,
//!    `glasses-normal-mode`, or `ThreeD { route }`).
//! 4. **Route Application or Flat Restoration (`SPEC.md` M40)**:
//!    - When [`Plan::ThreeD`] is selected, verifies `HOME` is non-empty, locates the installed
//!      Steam game folder, validates route-specific keys, calls [`ensure_applied`] to fetch pins
//!      and stage DLLs/profiles/INIs, and merges `WINEDLLOVERRIDES` via [`merge_dll_overrides`].
//!    - When [`RunMode::Flat`] is selected (including after a route fallback), invokes
//!      [`crate::undo::undo_route_changes`] best-effort so any persistent 3D proxy DLLs, backed-up
//!      configs, or patched INI keys from an earlier 3D session are restored to the game's own flat
//!      settings before the game executable starts, while keeping recorded `LaunchOptions` in the
//!      journal for `uninstall`.
//! 5. **ExecSpec Assembly ([`exec_spec_with`])**: Prepends
//!    `STEAM_COMPAT_LAUNCHER_SERVICE=proton` for 3D launches (required so Proton honors
//!    `PROTON_REMOTE_DEBUG_CMD` for UEVR helper injection), applies route `env` overrides, and
//!    schedules `unset` variables (such as `XR_RUNTIME_JSON`) that are not explicitly set.
//! 6. **Run Record & Log Persistence**: Atomically writes `<state_dir>/runs/run-<pid>.txt` via
//!    [`fsx::write_atomic`] and appends a timestamped summary line to `<log_dir>/run.log` before
//!    invoking `launcher(&launch)`.
//!
//! # On-Disk Run Record Format (`<state_dir>/runs/run-<pid>.txt`)
//! Built on [`RunRecord::to_text`], with `reason` and `note` tab-separated lines appended whenever
//! `mode` is `flat`:
//! ```text
//! flat3d-run 1
//! appid\t2651280
//! pid\t41820
//! mode\tflat
//! reason\tglasses-normal-mode
//! note\tGlasses are in normal mode (switch to 3D mode)
//! ```

use crate::api::GlassesState;
use crate::exec::CommandRunner;
use crate::injectors::{ensure_applied, RouteEnv};
use crate::paths::EnginePaths;
use crate::recipes::{self, Recipe};
use crate::runs::{RunMode, RunRecord};
use crate::{fsx, launch_decision, state, steam};
use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

/// Re-exported unified flat-launch reason enum from [`crate::launch_decision::FlatReason`].
pub type FlatReason = launch_decision::FlatReason;

/// Re-exported unified 3D-or-flat launch decision from [`crate::launch_decision::LaunchDecision`].
pub type Plan = launch_decision::LaunchDecision;

/// Fully resolved launch decision, environment specification, and audit record produced before
/// handing process control to Steam/Proton.
#[derive(Debug)]
pub struct Launch {
    /// Arguments, environment additions/overrides, and variable removals to apply at `exec` time.
    pub command: ExecSpec,
    /// Structured run metadata (`appid`, wrapper `pid`, and `3d` vs `flat` mode) persisted to
    /// `<state_dir>/runs/run-<pid>.txt`.
    pub record: RunRecord,
    /// Human-readable one-line status summary (`"3d: <Route>"` or `"flat: <reason>"`) written to
    /// `run.log` and encoded into flat run records.
    pub message: String,
}

/// Extract a non-zero Steam application ID from the inherited launch environment.
///
/// Checks `SteamAppId` first (standard Steam client variable) and falls back to `SteamGameId`
/// (set by Steam Game Mode / reaper in some launch paths). Rejects `0` and non-numeric strings
/// with `"missing or invalid Steam appid"` so non-Steam or malformed environments safely fall back
/// to a flat launch with reason code `"missing-appid"`.
fn appid(env: &BTreeMap<String, String>) -> Result<u32, String> {
    env.get("SteamAppId")
        .or_else(|| env.get("SteamGameId"))
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|id| *id != 0)
        .ok_or_else(|| "missing or invalid Steam appid".into())
}

/// Process execution specification applied on top of the wrapper's inherited environment.
///
/// For [`Plan::Flat`] (and any pre-exec I/O fallback), `env` and `unset` are always empty so the
/// game sees the exact unmodified environment Steam prepared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecSpec {
    /// Command vector (`argv[0]` executable followed by arguments) to invoke.
    pub argv: Vec<String>,
    /// Ordered `(KEY, VALUE)` environment overrides to set on the target process.
    pub env: Vec<(String, String)>,
    /// Environment variable names to remove from the target process environment (for example,
    /// unsetting host `XR_RUNTIME_JSON` so UEVR inside Proton uses our staged `openxr_loader.dll`).
    pub unset: Vec<String>,
}

/// Canonical list of machine-readable `reason` codes that can appear in a flat launch's run
/// record: the seven [`FlatReason::code`] tokens from [`crate::launch_decision`] followed by the
/// four pre-exec I/O fallback codes.
pub const FLAT_REASONS: [&str; 11] = [
    "no-recipe",
    "not-safe",
    "not-works-now",
    "no-route",
    "game-switch-off",
    "glasses-not-connected",
    "glasses-normal-mode",
    "missing-appid",
    "settings-error",
    "recipe-error",
    "route-error",
];

/// Map a [`Launch::message`] string to one of the eleven canonical [`FLAT_REASONS`] codes.
///
/// Strips any leading `"flat: "` prefix and any trailing `"; run record: <io error>"` suffix so
/// secondary disk errors while saving the run record do not obscure the primary flat-launch cause,
/// delegates policy reasons to [`FlatReason::code_from_ui_reason`], and maps pre-exec runtime
/// errors to `"missing-appid"`, `"settings-error"`, `"recipe-error"`, or `"route-error"`.
fn reason_code(message: &str) -> &'static str {
    let text = message.strip_prefix("flat: ").unwrap_or(message);
    let text = text.split("; run record: ").next().unwrap_or(text);
    if let Some(code) = FlatReason::code_from_ui_reason(text) {
        return code;
    }
    match text {
        "missing or invalid Steam appid" => "missing-appid",
        _ if text.starts_with("settings: ") => "settings-error",
        _ if text.starts_with("recipe: ") => "recipe-error",
        _ => "route-error",
    }
}

/// Sanitize a diagnostic string into a single line by replacing `\n` and `\r` with spaces so
/// tab-separated run records and line-oriented `run.log` entries cannot be injected with extra rows.
fn one_line(text: &str) -> String {
    text.replace(['\n', '\r'], " ")
}

/// Serialize a [`Launch`] into the exact on-disk text for `<state_dir>/runs/run-<pid>.txt`.
///
/// Starts with [`RunRecord::to_text`] (`flat3d-run 1`, `appid`, `pid`, `mode`) and, for flat
/// launches, appends `reason\t<code>` and `note\t<single-line detail>` so status commands and the
/// UI faces can display why 3D injection did not activate.
pub fn record_text(launch: &Launch) -> String {
    let mut text = launch.record.to_text();
    if launch.record.mode == RunMode::Flat {
        let note = launch
            .message
            .strip_prefix("flat: ")
            .unwrap_or(&launch.message);
        text.push_str(&format!(
            "reason\t{}\nnote\t{}\n",
            reason_code(&launch.message),
            one_line(note)
        ));
    }
    text
}

/// Compute the filesystem path `<state_dir>/runs/run-<pid>.txt` for a given wrapper process ID.
fn record_path(paths: &EnginePaths, pid: u32) -> PathBuf {
    PathBuf::from(state::run_record_path(
        &paths.state_dir.to_string_lossy(),
        pid,
    ))
}

/// Create `<state_dir>/runs/` if needed and atomically write a run record file for `pid`.
///
/// Uses [`fsx::write_atomic`] so concurrent readers never observe a half-written record.
fn save_record(paths: &EnginePaths, pid: u32, text: &str) -> io::Result<()> {
    std::fs::create_dir_all(state::runs_dir(&paths.state_dir.to_string_lossy()))?;
    fsx::write_atomic(&record_path(paths, pid), text.as_bytes())
}

/// Best-effort append of a timestamped `<now> appid=<id> pid=<pid> <message>` audit entry to
/// `<log_dir>/run.log`. Write errors are intentionally ignored so logging never aborts a launch.
fn log_run(paths: &EnginePaths, launch: &Launch, now: u64, message: &str) {
    let _ = fsx::append_line(
        &paths.run_log(),
        &format!(
            "{now} appid={} pid={} {}",
            launch.record.appid,
            launch.record.pid,
            one_line(message)
        ),
    );
}

/// Append an extra `key\tvalue` metadata line to an existing run record and log `key: value` to
/// `run.log`.
///
/// Used by post-plan instrumentation hooks to attach runtime observations to a launch's record
/// atomically without disturbing earlier lines. Best-effort: silently skips the record update if
/// the record file does not exist on disk.
pub fn note_run(paths: &EnginePaths, launch: &Launch, now: u64, key: &str, value: &str) {
    let path = record_path(paths, launch.record.pid);
    if let Ok(mut text) = std::fs::read_to_string(&path) {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&format!("{}\t{}\n", one_line(key), one_line(value)));
        let _ = fsx::write_atomic(&path, text.as_bytes());
    }
    log_run(paths, launch, now, &format!("{key}: {value}"));
}

/// Construct the final [`ExecSpec`] for a [`Plan`] by combining baseline Proton launcher flags
/// with the stereo route's [`RouteEnv`].
///
/// - When `plan` is [`Plan::Flat`], returns `argv` with empty `env` and `unset` lists so the flat
///   launch environment is completely untouched.
/// - When `plan` is [`Plan::ThreeD`], seeds `STEAM_COMPAT_LAUNCHER_SERVICE=proton` (which unlocks
///   Proton's `PROTON_REMOTE_DEBUG_CMD` hook inside the Steam Linux Runtime container), folds in
///   `route.env` (overwriting earlier keys in place if duplicated), and retains unique `route.unset`
///   keys that were not explicitly set in `env`.
pub fn exec_spec_with(plan: &Plan, argv: &[String], route: &RouteEnv) -> ExecSpec {
    if !matches!(plan, Plan::ThreeD { .. }) {
        return ExecSpec {
            argv: argv.to_vec(),
            env: Vec::new(),
            unset: Vec::new(),
        };
    }
    let mut env = vec![(
        "STEAM_COMPAT_LAUNCHER_SERVICE".to_string(),
        "proton".to_string(),
    )];
    for (key, value) in &route.env {
        match env.iter_mut().find(|(existing, _)| existing == key) {
            Some(entry) => entry.1 = value.clone(),
            None => env.push((key.clone(), value.clone())),
        }
    }
    let mut unset: Vec<String> = Vec::new();
    for key in &route.unset {
        if !env.iter().any(|(existing, _)| existing == key) && !unset.contains(key) {
            unset.push(key.clone());
        }
    }
    ExecSpec {
        argv: argv.to_vec(),
        env,
        unset,
    }
}

/// Yield the trimmed, non-empty DLL names on the left-hand side of a single `;`-delimited
/// `WINEDLLOVERRIDES` clause (such as `"d3d11,nvapi64=n,b"` -> `["d3d11", "nvapi64"]`).
fn dll_names(piece: &str) -> impl Iterator<Item = &str> {
    piece
        .split_once('=')
        .map_or(piece, |(names, _)| names)
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

/// Merge an inherited `WINEDLLOVERRIDES` string with a stereo route's required DLL overrides.
///
/// Wine/Proton parses `WINEDLLOVERRIDES` as `;`-separated clauses of `dll1,dll2=mode`. Rather than
/// blindly overwriting the user's or Steam's inherited `WINEDLLOVERRIDES` (which could break
/// unrelated overrides like `winmm=n,b` or DXVK settings) or leaving conflicting earlier entries
/// for `d3d11` / `nvapi64` / `dxgi`, this function:
/// 1. Collects every DLL name claimed by `route`,
/// 2. Filters those names (case-insensitively) out of each inherited clause, dropping clauses
///    whose DLL list becomes empty while preserving the `=mode` of partially retained clauses, and
/// 3. Appends `route` at the end.
fn merge_dll_overrides(inherited: &str, route: &str) -> String {
    let taken: Vec<&str> = route.split(';').flat_map(dll_names).collect();
    let mut pieces: Vec<String> = Vec::new();
    for piece in inherited.split(';') {
        let kept: Vec<&str> = dll_names(piece)
            .filter(|name| !taken.iter().any(|t| t.eq_ignore_ascii_case(name)))
            .collect();
        if kept.is_empty() {
            continue;
        }
        pieces.push(match piece.split_once('=') {
            Some((_, value)) => format!("{}={value}", kept.join(",")),
            None => kept.join(","),
        });
    }
    pieces.push(route.to_string());
    pieces.join(";")
}

/// Prefix `error` with `tag` (for example `"settings: "`) unless it already starts with `tag`,
/// keeping error category prefixes normalized for [`reason_code`].
fn tag_error(tag: &str, error: String) -> String {
    if error.starts_with(tag) {
        error
    } else {
        format!("{tag}{error}")
    }
}

/// Pure, dependency-injected core of launch preparation.
///
/// Evaluates `appid(env)`, `settings`, `recipe`, and [`plan`] (delegating to
/// [`crate::launch_decision::decide`]); if 3D injection is selected, checks that `HOME` is
/// present, invokes the `route(appid, recipe)` callback to stage files and obtain a [`RouteEnv`],
/// merges any inherited `WINEDLLOVERRIDES` into the route's `WINEDLLOVERRIDES`, and packages the
/// resulting [`Launch`].
///
/// Any `Err(msg)` from `appid`, `settings`, `recipe`, missing `HOME`, or `route` is caught and
/// converted into a safe 2D flat [`Launch`] with empty environment modifications (`appid` defaults
/// to `0` in [`RunRecord`] if `SteamAppId`/`SteamGameId` was missing or invalid).
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn prepare_with_route(
    argv: &[String],
    env: &BTreeMap<String, String>,
    glasses: GlassesState,
    settings: Result<&crate::switches::Settings, String>,
    recipe: Result<Option<&Recipe>, String>,
    route: &mut dyn FnMut(u32, &Recipe) -> Result<RouteEnv, String>,
    pid: u32,
) -> Launch {
    let appid = appid(env);
    let home = env.get("HOME").map(String::as_str).unwrap_or_default();
    let decision = (|| -> Result<(Plan, RouteEnv), String> {
        let id = *appid.as_ref().map_err(Clone::clone)?;
        let settings = settings.map_err(|e| tag_error("settings: ", e))?;
        let recipe = recipe.map_err(|e| tag_error("recipe: ", e))?;
        let plan = plan(glasses, settings.game_on(id), recipe);
        let (Plan::ThreeD { .. }, Some(recipe)) = (&plan, recipe) else {
            return Ok((plan, RouteEnv::default()));
        };
        if home.is_empty() {
            return Err("HOME is missing".into());
        }
        let mut route_env = route(id, recipe).map_err(|e| tag_error("route: ", e))?;
        if let Some(inherited) = env
            .get("WINEDLLOVERRIDES")
            .filter(|value| !value.is_empty())
        {
            for (key, value) in &mut route_env.env {
                if key == "WINEDLLOVERRIDES" {
                    *value = merge_dll_overrides(inherited, value);
                }
            }
        }
        Ok((plan, route_env))
    })();
    let (mode, command, message) = match decision {
        Ok((plan, route_env)) => {
            let message = match &plan {
                Plan::Flat { reason } => format!("flat: {}", reason.ui_reason()),
                Plan::ThreeD { route } => format!("3d: {route}"),
            };
            let mode = if matches!(plan, Plan::ThreeD { .. }) {
                RunMode::ThreeD
            } else {
                RunMode::Flat
            };
            let command = exec_spec_with(&plan, argv, &route_env);
            (mode, command, message)
        }
        Err(message) => (
            RunMode::Flat,
            ExecSpec {
                argv: argv.to_vec(),
                env: Vec::new(),
                unset: Vec::new(),
            },
            format!("flat: {message}"),
        ),
    };
    Launch {
        command,
        record: RunRecord {
            appid: appid.unwrap_or(0),
            pid,
            mode,
        },
        message,
    }
}

/// Probes live DRM [`GlassesState`] via [`crate::glasses::detect_in_paths`] (degrading to
/// [`GlassesState::NotConnected`] if `.display` parsing ever fails so `flat3d-run` never blocks a
/// flat launch), applies the recipe's route when in 3D mode, persists the run record, and calls
/// `launcher` once.
pub fn run_with<T>(
    argv: &[String],
    env: &BTreeMap<String, String>,
    paths: &EnginePaths,
    pid: u32,
    now: u64,
    runner: &mut dyn CommandRunner,
    launcher: impl FnOnce(&Launch) -> io::Result<T>,
) -> (Launch, io::Result<T>) {
    let glasses = crate::glasses::detect_in_paths(paths)
        .map(|report| report.state)
        .unwrap_or(GlassesState::NotConnected);
    run_with_glasses(argv, env, paths, glasses, pid, now, runner, launcher)
}

/// End-to-end launch orchestration with an explicit [`GlassesState`] hardware classification.
///
/// Reads `~/.config/flat3d/settings`, discovers and validates the game's recipe from
/// `paths.recipe_dirs`, resolves the Steam install directory under `DEFAULT_STEAM_ROOT` and calls
/// [`ensure_applied`] when 3D is planned (or calls [`crate::undo::undo_route_changes`] best-effort
/// when launching flat so persistent 3D overrides are restored before the game reads its own
/// settings, per `SPEC.md` M40), saves `<state_dir>/runs/run-<pid>.txt` and logs to
/// `<log_dir>/run.log`, and finally invokes `launcher(&launch)` once (logging `"exec: <err>"` if
/// `launcher` fails).
#[allow(clippy::too_many_arguments)]
pub fn run_with_glasses<T>(
    argv: &[String],
    env: &BTreeMap<String, String>,
    paths: &EnginePaths,
    glasses: GlassesState,
    pid: u32,
    now: u64,
    runner: &mut dyn CommandRunner,
    launcher: impl FnOnce(&Launch) -> io::Result<T>,
) -> (Launch, io::Result<T>) {
    let settings =
        crate::switches::read_settings(&paths.settings()).map_err(|e| format!("settings: {e}"));
    let found = match appid(env) {
        Ok(id) => crate::catalog::find_recipe(&paths.recipe_dirs, id)
            .map(|found| found.map(|(_, text)| (id, text))),
        Err(_) => Ok(None),
    };
    let recipe_text = match &found {
        Ok(Some((_, text))) => text.clone(),
        _ => String::new(),
    };
    let recipe = found
        .and_then(|found| {
            found
                .map(|(id, text)| {
                    let recipe = recipes::parse_recipe(id, &text).map_err(|e| e.to_string())?;
                    recipes::check_recipe(&recipe).map_err(|e| e.to_string())?;
                    Ok(recipe)
                })
                .transpose()
        })
        .map_err(|e| format!("recipe: {e}"));
    let mut route = |id: u32, recipe: &Recipe| -> Result<RouteEnv, String> {
        let not_installed = || format!("route: game {id} is not installed");
        let game = steam::installed_games(&paths.home.join(steam::DEFAULT_STEAM_ROOT))
            .map_err(|_| not_installed())?
            .into_iter()
            .find(|game| game.appid == id)
            .ok_or_else(not_installed)?;
        let settings = recipes::route_settings(&recipe_text);
        recipes::check_route_settings(recipe.route_id.as_deref(), &settings)
            .map_err(|e| format!("route: {e}"))?;
        ensure_applied(&game, recipe, &settings, paths, &mut *runner)
            .map_err(|e| format!("route: {e}"))
    };
    let mut launch = prepare_with_route(
        argv,
        env,
        glasses,
        settings.as_ref().map_err(Clone::clone),
        recipe.as_ref().map(Option::as_ref).map_err(Clone::clone),
        &mut route,
        pid,
    );
    if launch.record.mode == RunMode::Flat {
        if let Ok(id) = appid(env) {
            let _ =
                crate::undo::undo_route_changes(&paths.data, &crate::recipes::StoreKey::Steam(id));
        }
    }
    if let Err(error) = save_record(paths, pid, &record_text(&launch)) {
        launch.message.push_str(&format!("; run record: {error}"));
    }
    log_run(paths, &launch, now, &launch.message);
    let result = launcher(&launch);
    if let Err(error) = &result {
        log_run(paths, &launch, now, &format!("exec: {error}"));
    }
    (launch, result)
}

/// Pure policy gate deciding whether a launch engages its recipe's 3D route or runs flat.
///
/// Thin wrapper delegating directly to [`crate::launch_decision::decide`] so `flat3d-run` shares
/// the exact same decision order and [`FlatReason`] taxonomy as `inject`, `rows`, and `collection`.
pub fn plan(glasses: GlassesState, switch_on: bool, recipe: Option<&Recipe>) -> Plan {
    launch_decision::decide(glasses, switch_on, recipe)
}
