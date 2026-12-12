//! The launch wrapper: the 3D-or-flat decision and the exec.

use crate::exec::CommandRunner;
use crate::injectors::{check_injectable, ensure_applied, route_of, Route, RouteEnv};
use crate::paths::EnginePaths;
use crate::recipes::{self, Recipe};
use crate::runs::{RunMode, RunRecord};
use crate::{fsx, state, steam};
use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

/// A launch, including the record written before handing control to the game.
#[derive(Debug)]
pub struct Launch {
    pub command: ExecSpec,
    pub record: RunRecord,
    pub message: String,
}

fn appid(env: &BTreeMap<String, String>) -> Result<u32, String> {
    env.get("SteamAppId")
        .or_else(|| env.get("SteamGameId"))
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|id| *id != 0)
        .ok_or_else(|| "missing or invalid Steam appid".into())
}

/// Why the wrapper chose to launch flat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlatReason {
    NoRecipe,
    SwitchOff,
    GlassesNot3d,
    NotInjectable(String),
}

impl FlatReason {
    pub fn text(&self) -> String {
        match self {
            FlatReason::NoRecipe => "no recipe".to_string(),
            FlatReason::SwitchOff => "3D switch is off".to_string(),
            FlatReason::GlassesNot3d => "glasses are not in 3D mode".to_string(),
            FlatReason::NotInjectable(message) => message.clone(),
        }
    }
}

/// The wrapper's decision for one game launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    ThreeD { route: Route },
    Flat { reason: FlatReason },
}

/// The command and environment the wrapper execs for one game launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecSpec {
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    pub unset: Vec<String>,
}

/// Every reason code a flat launch's run record can carry, in a fixed order.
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

fn one_line(text: &str) -> String {
    text.replace(['\n', '\r'], " ")
}

/// The run record file's text: the record, plus `reason` and `note` lines for a flat launch.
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

fn record_path(paths: &EnginePaths, pid: u32) -> PathBuf {
    PathBuf::from(state::run_record_path(
        &paths.state_dir.to_string_lossy(),
        pid,
    ))
}

fn save_record(paths: &EnginePaths, pid: u32, text: &str) -> io::Result<()> {
    std::fs::create_dir_all(state::runs_dir(&paths.state_dir.to_string_lossy()))?;
    fsx::write_atomic(&record_path(paths, pid), text.as_bytes())
}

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

/// Add a `key\tvalue` line to the launch's run record and a `key: value` line to run.log.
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

/// Build the command and environment for a planned launch with its route's env.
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

fn dll_names(piece: &str) -> impl Iterator<Item = &str> {
    piece
        .split_once('=')
        .map_or(piece, |(names, _)| names)
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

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

/// Decide whether this launch uses its recipe's 3D route or runs flat.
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
