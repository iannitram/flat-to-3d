//! Launch wrapper orchestration: the 3D-or-flat decision, environment assembly, and run records.
//!
//! # Architectural Purpose
//! Whenever Steam launches a wrapped title (`flat3d-run %command%`), this module decides whether
//! to engage a Full-SBS (`3840x1080`) stereoscopic 3D route for the Xreal One Pro glasses or hand
//! off an untouched 2D ("flat") launch, prepares any required Proton prefix / game directory files,
//! computes the environment delta, writes an observable run record before `exec`, and invokes the
//! caller-supplied launcher closure.
//!
//! # The "Never Break Flat Launch" Guarantee
//! A core safety invariant of `flat3d-run` is that **no engine error, missing pin, malformed
//! recipe, unreadable switch file, or disconnected Xreal One Pro headset may block a game from
//! starting**. Every failure path inside [`prepare_with_route`] and [`run_with_glasses`] is caught
//! and converted into [`Plan::Flat`] with [`FlatReason::NotInjectable`] and an empty [`ExecSpec`]
//! environment delta (`env: []`, `unset: []`), ensuring Steam launches the game in normal flat
//! mode while recording the exact fallback reason for the Decky UI and CLI diagnostics.
//!
//! # Step-by-Step Lifecycle ([`run_with_glasses`])
//! 1. **Read User Switches**: Loads `<config_dir>/settings.conf` (global master 3D toggle and
//!    per-`appid` overrides). Errors are tagged with `"settings: ..."`.
//! 2. **Resolve & Validate Recipe**: Extracts `SteamAppId` (falling back to `SteamGameId`), locates
//!    `<appid>-*.recipe` across `paths.recipe_dirs`, parses core metadata, and validates allowed
//!    field values. Errors are tagged with `"recipe: ..."`.
//! 3. **Pure 3D/Flat Planning ([`plan`])**: Evaluates four gates in strict order:
//!    - Recipe exists (`no-recipe` if missing),
//!    - Master & per-game 3D switch is enabled (`switch-off` if disabled),
//!    - Xreal One Pro glasses are active in Full-SBS 3D mode (`glasses-not-3d` if 2D/unplugged),
//!    - Recipe passes [`check_injectable`] (`stereo-safe: yes`, `stereo-status: works-now`, and a
//!      recognized stereo route).
//! 4. **Route Application & `WINEDLLOVERRIDES` Merging**: When [`Plan::ThreeD`] is selected,
//!    verifies `HOME` is non-empty, locates the installed Steam game folder, validates
//!    route-specific keys, and calls [`ensure_applied`] to fetch pins and stage DLLs/profiles. If
//!    both the inherited environment and the route define `WINEDLLOVERRIDES`,
//!    [`merge_dll_overrides`] strips case-insensitive duplicate DLL names from the inherited value
//!    and appends the route's override at the end so stereo proxy DLLs win without clobbering
//!    unrelated user overrides (such as MangoHud, DXVK, or mod loaders).
//! 5. **ExecSpec Assembly ([`exec_spec_with`])**: Prepends
//!    `STEAM_COMPAT_LAUNCHER_SERVICE=proton` for 3D launches (required so Proton honors
//!    `PROTON_REMOTE_DEBUG_CMD` for UEVR helper injection), applies route `env` overrides, and
//!    schedules `unset` variables (such as `XR_RUNTIME_JSON`) that are not explicitly set.
//! 6. **Run Record & Log Persistence**: Atomically writes `<state_dir>/runs/<pid>` via
//!    [`fsx::write_atomic`] and appends a timestamped summary line to `<state_dir>/run.log` before
//!    invoking `launcher(&launch)`.
//!
//! # On-Disk Run Record Format (`<state_dir>/runs/<pid>`)
//! Built on [`RunRecord::to_text`], with `reason` and `note` tab-separated lines appended whenever
//! `mode` is `flat`:
//! ```text
//! flat3d-run 1
//! appid\t2651280
//! pid\t41820
//! mode\tflat
//! reason\tglasses-not-3d
//! note\tglasses are not in 3D mode
//! ```

use crate::exec::CommandRunner;
use crate::injectors::{check_injectable, ensure_applied, route_of, Route, RouteEnv};
use crate::paths::EnginePaths;
use crate::recipes::{self, Recipe};
use crate::runs::{RunMode, RunRecord};
use crate::{fsx, state, steam};
use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

/// Fully resolved launch decision, environment specification, and audit record produced before
/// handing process control to Steam/Proton.
#[derive(Debug)]
pub struct Launch {
    /// Arguments, environment additions/overrides, and variable removals to apply at `exec` time.
    pub command: ExecSpec,
    /// Structured run metadata (`appid`, wrapper `pid`, and `3d` vs `flat` mode) persisted to
    /// `<state_dir>/runs/<pid>`.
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
/// to a flat launch with reason code `"appid"`.
fn appid(env: &BTreeMap<String, String>) -> Result<u32, String> {
    env.get("SteamAppId")
        .or_else(|| env.get("SteamGameId"))
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|id| *id != 0)
        .ok_or_else(|| "missing or invalid Steam appid".into())
}

/// Reason why the launch planner or route preparation fell back to a 2D flat launch instead of
/// engaging stereoscopic 3D injection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlatReason {
    /// No `<appid>-*.recipe` exists in the configured recipe directories for this game.
    NoRecipe,
    /// Either the global 3D switch or this game's per-app 3D toggle is turned off in `settings.conf`.
    SwitchOff,
    /// The Xreal One Pro display is unplugged or currently running in 2D (`1920x1080`) rather than
    /// Full-SBS 3D (`3840x1080`) mode.
    GlassesNot3d,
    /// Injection was refused or failed during preparation (e.g., `stereo-safe` is not `"yes"`,
    /// `stereo-status` is not `"works-now"`, `HOME` is missing, or route staging returned an error).
    NotInjectable(String),
}

impl FlatReason {
    /// Render the human-readable diagnostic phrase stored in `Launch::message` and mapped by
    /// [`reason_code`] into one of the stable [`FLAT_REASONS`] tokens.
    pub fn text(&self) -> String {
        match self {
            FlatReason::NoRecipe => "no recipe".to_string(),
            FlatReason::SwitchOff => "3D switch is off".to_string(),
            FlatReason::GlassesNot3d => "glasses are not in 3D mode".to_string(),
            FlatReason::NotInjectable(message) => message.clone(),
        }
    }
}

/// High-level launch mode decision for a single game invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Engage stereoscopic 3D using the specified engine [`Route`].
    ThreeD {
        /// Stereo backend selected from the recipe's `stereo-route` field.
        route: Route,
    },
    /// Launch the game unaltered in 2D flat mode, recording why 3D was skipped.
    Flat {
        /// Structured cause of the flat launch fallback.
        reason: FlatReason,
    },
}

/// Process execution specification applied on top of the wrapper's inherited environment.
///
/// For [`Plan::Flat`], `env` and `unset` are always empty so the game sees the exact unmodified
/// environment Steam prepared.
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
/// record, exported in a fixed order for Decky UI contract verification.
pub const FLAT_REASONS: [&str; 9] = [
    "appid",
    "settings",
    "recipe",
    "no-recipe",
    "switch-off",
    "glasses-not-3d",
    "not-injectable",
    "home",
    "route",
];

/// Map a [`Launch::message`] string to one of the nine canonical [`FLAT_REASONS`] codes.
///
/// Strips any leading `"flat: "` prefix and any trailing `"; run record: <io error>"` suffix so
/// secondary disk errors while saving the run record do not obscure the primary flat-launch cause.
fn reason_code(message: &str) -> &'static str {
    let text = message.strip_prefix("flat: ").unwrap_or(message);
    let text = text.split("; run record: ").next().unwrap_or(text);
    match text {
        "missing or invalid Steam appid" => "appid",
        "no recipe" => "no-recipe",
        "3D switch is off" => "switch-off",
        "glasses are not in 3D mode" => "glasses-not-3d",
        "HOME is missing" => "home",
        _ if text.starts_with("settings: ") => "settings",
        _ if text.starts_with("recipe: ") => "recipe",
        _ if text.starts_with("route: ") => "route",
        _ => "not-injectable",
    }
}

/// Sanitize a diagnostic string into a single line by replacing `\n` and `\r` with spaces so
/// tab-separated run records and line-oriented `run.log` entries cannot be injected with extra rows.
fn one_line(text: &str) -> String {
    text.replace(['\n', '\r'], " ")
}

/// Serialize a [`Launch`] into the exact on-disk text for `<state_dir>/runs/<pid>`.
///
/// Starts with [`RunRecord::to_text`] (`flat3d-run 1`, `appid`, `pid`, `mode`) and, for flat
/// launches, appends `reason\t<code>` and `note\t<single-line detail>` so status commands and the
/// Decky plugin can display why 3D injection did not activate.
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

/// Compute the filesystem path `<state_dir>/runs/<pid>` for a given wrapper process ID.
fn record_path(paths: &EnginePaths, pid: u32) -> PathBuf {
    PathBuf::from(state::run_record_path(
        &paths.state_dir.to_string_lossy(),
        pid,
    ))
}

/// Create `<state_dir>/runs/` if needed and atomically write a run record file for `pid`.
///
/// Uses [`fsx::write_atomic`] so concurrent readers (such as the Decky plugin polling active
/// runs) never observe a half-written record.
fn save_record(paths: &EnginePaths, pid: u32, text: &str) -> io::Result<()> {
    std::fs::create_dir_all(state::runs_dir(&paths.state_dir.to_string_lossy()))?;
    fsx::write_atomic(&record_path(paths, pid), text.as_bytes())
}

/// Best-effort append of a timestamped `<now> appid=<id> pid=<pid> <message>` audit entry to
/// `<state_dir>/run.log`. Write errors are intentionally ignored so logging never aborts a launch.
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

/// Pure, dependency-injected core of launch preparation.
///
/// Evaluates `appid(env)`, `settings`, `recipe`, and [`plan`]; if 3D injection is selected, checks
/// that `HOME` is present, invokes the `route(appid, recipe)` callback to stage files and obtain a
/// [`RouteEnv`], merges any inherited `WINEDLLOVERRIDES` into the route's `WINEDLLOVERRIDES`, and
/// packages the resulting [`Launch`].
///
/// Any `Err(msg)` from `appid`, `settings`, `recipe`, missing `HOME`, or `route` is caught and
/// converted into a safe 2D flat [`Launch`] with [`FlatReason::NotInjectable`] (`appid` defaults to
/// `0` in [`RunRecord`] if `SteamAppId`/`SteamGameId` was missing or invalid).
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn prepare_with_route(
    argv: &[String],
    env: &BTreeMap<String, String>,
    glasses_3d: bool,
    settings: Result<&crate::switches::Settings, String>,
    recipe: Result<Option<&Recipe>, String>,
    route: &mut dyn FnMut(u32, &Recipe) -> Result<RouteEnv, String>,
    pid: u32,
) -> Launch {
    let appid = appid(env);
    let home = env.get("HOME").map(String::as_str).unwrap_or_default();
    let decision = (|| -> Result<(Plan, RouteEnv), String> {
        let id = *appid.as_ref().map_err(Clone::clone)?;
        let settings = settings?;
        let recipe = recipe?;
        let plan = plan(glasses_3d, settings.game_on(id), recipe);
        let (Plan::ThreeD { .. }, Some(recipe)) = (&plan, recipe) else {
            return Ok((plan, RouteEnv::default()));
        };
        if home.is_empty() {
            return Err("HOME is missing".into());
        }
        let mut route_env = route(id, recipe)?;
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
    let (plan, route_env, message) = match decision {
        Ok((plan, route_env)) => {
            let message = match &plan {
                Plan::Flat { reason } => format!("flat: {}", reason.text()),
                Plan::ThreeD { route } => format!("3d: {route:?}"),
            };
            (plan, route_env, message)
        }
        Err(message) => (
            Plan::Flat {
                reason: FlatReason::NotInjectable(message.clone()),
            },
            RouteEnv::default(),
            format!("flat: {message}"),
        ),
    };
    Launch {
        command: exec_spec_with(&plan, argv, &route_env),
        record: RunRecord {
            appid: appid.unwrap_or(0),
            pid,
            mode: if matches!(plan, Plan::ThreeD { .. }) {
                RunMode::ThreeD
            } else {
                RunMode::Flat
            },
        },
        message,
    }
}

/// Read launch inputs through `paths`, apply the recipe's route when in 3D mode, persist the
/// decision, and call the launcher once. Temporarily passes `glasses_3d = false` ("always flat")
/// until X2 (#431) and A1 (#432) wire live DRM display detection.
pub fn run_with<T>(
    argv: &[String],
    env: &BTreeMap<String, String>,
    paths: &EnginePaths,
    pid: u32,
    now: u64,
    runner: &mut dyn CommandRunner,
    launcher: impl FnOnce(&Launch) -> io::Result<T>,
) -> (Launch, io::Result<T>) {
    run_with_glasses(argv, env, paths, false, pid, now, runner, launcher)
}

/// End-to-end launch orchestration with an explicit `glasses_3d` hardware state flag.
///
/// Reads `<config_dir>/settings.conf`, discovers and validates the game's recipe from
/// `paths.recipe_dirs`, resolves the Steam install directory under `DEFAULT_STEAM_ROOT` and calls
/// [`ensure_applied`] when 3D is planned, saves `<state_dir>/runs/<pid>` and logs to
/// `<state_dir>/run.log`, and finally invokes `launcher(&launch)` once (logging `"exec: <err>"` if
/// `launcher` fails).
///
/// Separated from [`run_with`] so integration tests and upcoming DRM connector detection can drive
/// both `glasses_3d = true` (Full-SBS `3840x1080` active) and `glasses_3d = false` deterministically.
#[allow(clippy::too_many_arguments)]
pub fn run_with_glasses<T>(
    argv: &[String],
    env: &BTreeMap<String, String>,
    paths: &EnginePaths,
    glasses_3d: bool,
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
        recipes::check_route_settings(&recipe.route, &settings)
            .map_err(|e| format!("route: {e}"))?;
        ensure_applied(&game, recipe, &settings, paths, &mut *runner)
            .map_err(|e| format!("route: {e}"))
    };
    let mut launch = prepare_with_route(
        argv,
        env,
        glasses_3d,
        settings.as_ref().map_err(Clone::clone),
        recipe.as_ref().map(Option::as_ref).map_err(Clone::clone),
        &mut route,
        pid,
    );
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
/// Checks conditions in priority order so the reported [`FlatReason`] matches user mental models:
/// 1. `recipe` is `None` -> [`FlatReason::NoRecipe`],
/// 2. `switch_on` is `false` -> [`FlatReason::SwitchOff`],
/// 3. `glasses_3d` is `false` -> [`FlatReason::GlassesNot3d`],
/// 4. [`check_injectable`] rejects the recipe -> [`FlatReason::NotInjectable`],
/// 5. Otherwise returns [`Plan::ThreeD`] with [`route_of`]`(&recipe.route)`.
pub fn plan(glasses_3d: bool, switch_on: bool, recipe: Option<&Recipe>) -> Plan {
    let Some(recipe) = recipe else {
        return Plan::Flat {
            reason: FlatReason::NoRecipe,
        };
    };
    if !switch_on {
        return Plan::Flat {
            reason: FlatReason::SwitchOff,
        };
    };
    if !glasses_3d {
        return Plan::Flat {
            reason: FlatReason::GlassesNot3d,
        };
    }
    if let Err(message) = check_injectable(recipe) {
        return Plan::Flat {
            reason: FlatReason::NotInjectable(message),
        };
    }
    Plan::ThreeD {
        route: route_of(&recipe.route),
    }
}
