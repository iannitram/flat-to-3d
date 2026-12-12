//! `View`-group CLI parser and handlers (`rows`, `launch`, `collection`, `logs`) serving pre-computed
//! presentation models primarily to the Game Mode Decky QAM plugin.
//!
//! # Architectural Role & Dual-Face Parity
//! While Desktop Mode (`crates/app`) calls [`crate::face::rows`], [`crate::launch_options`],
//! [`crate::face::collection`], and [`crate::face::logs`] directly as linked Rust functions, Game
//! Mode's Decky plugin runs inside Steam's CEF browser + Python plugin host (`decky/main.py`) and
//! queries those exact same presentation functions through these four `--json` subcommands:
//! - **`rows [--filter <status>|all]`**: returns sorted, filtered [`crate::api::GameRow`] items
//!   combining Steam discovery, `.recipe` readiness, `#RRGGBB` status badge colours, per-game
//!   switches from `~/.config/flat3d/settings`, and `plays_3d` / `flat_reason` from
//!   [`crate::launch_decision::decide`].
//! - **`launch add|remove [--appid <appid>] --options <string>`**: inserts `~/.local/bin/flat3d-run`
//!   into (or strips `flat3d-run` from) a Steam launch-option string; when `add` actually modifies
//!   the string and `--appid` is provided, atomically records a [`crate::launch_options::LaunchRecord`]
//!   under `~/.local/share/flat3d/launch-options/<appid>.json` so `flat3d-inject uninstall` can
//!   restore `localconfig.vdf` later even if Decky is uninstalled first.
//! - **`collection [--current <csv>]`**: computes the `"3D Ready"` Steam collection diff
//!   ([`crate::api::CollectionPlan`]) against a comma-separated list of current Steam app IDs,
//!   honoring both `.recipe` injectability and per-game 3D switches in `~/.config/flat3d/settings`.
//! - **`logs [--limit <n>]`**: returns the newest `n` (`> 0`, default `500`) merged diagnostic
//!   lines from `~/.local/state/flat3d/run.log` and `$XDG_RUNTIME_DIR/flat3d/runs/`
//!   ([`crate::api::LogLines`]).

use super::{Ctx, ViewCommand};
use crate::{
    api::{self, ApiError},
    face,
};

/// Combined usage line for all four `View`-group subcommands (checked against `docs/code-map.md`
/// by `tools/docs/check.py`).
const VIEW_USAGE: &str = "usage: flat3d-inject rows [--filter <status>|all] | launch add|remove [--appid <appid>] --options <string> | collection [--current <appids>] | logs [--limit <n>]";

/// Returns `VIEW_USAGE` as an owned `String` for `Err` branches in [`parse`].
fn usage() -> String {
    VIEW_USAGE.to_string()
}

/// Attempts to parse `args` (with `--json` already stripped before `--`) into a [`ViewCommand`].
///
/// Returns `None` when `args[0]` is not one of `"rows"`, `"launch"`, `"collection"`, or `"logs"`.
///
/// # Edge-Case Parsing Rules
/// - `collection --current ""` (an empty string passed by Decky when the `"3D Ready"` collection
///   currently has zero apps) parses cleanly to `Some(Vec::new())` rather than failing integer
///   parsing on an empty CSV token.
/// - `logs --limit 0` is rejected (`.filter(|limit| *limit > 0)`) with `VIEW_USAGE` so callers
///   never request an ambiguous zero-line log slice.
pub fn parse(args: &[String]) -> Option<Result<ViewCommand, String>> {
    let command = args.first().map(String::as_str)?;
    let parsed = match command {
        "rows" => match args {
            [_] => Ok(ViewCommand::Rows {
                filter: "all".into(),
            }),
            [_, flag, filter] if flag == "--filter" => Ok(ViewCommand::Rows {
                filter: filter.clone(),
            }),
            _ => Err(usage()),
        },
        "launch" => {
            let parse = |verb: &str, options: &String, appid: Option<&String>| {
                let appid = appid.map(|value| value.parse::<u32>()).transpose();
                match appid {
                    Ok(appid) if verb == "add" || verb == "remove" => Ok(ViewCommand::Launch {
                        add: verb == "add",
                        options: options.clone(),
                        appid,
                    }),
                    _ => Err(usage()),
                }
            };
            match args {
                [_, verb, flag, options] if flag == "--options" => parse(verb, options, None),
                [_, verb, app_flag, appid, flag, options]
                    if app_flag == "--appid" && flag == "--options" =>
                {
                    parse(verb, options, Some(appid))
                }
                _ => Err(usage()),
            }
        }
        "collection" => match args {
            [_] => Ok(ViewCommand::Collection { current: None }),
            [_, flag, csv] if flag == "--current" => {
                if csv.is_empty() {
                    Ok(ViewCommand::Collection {
                        current: Some(Vec::new()),
                    })
                } else {
                    csv.split(',')
                        .map(str::parse::<u32>)
                        .collect::<Result<Vec<_>, _>>()
                        .map(|current| ViewCommand::Collection {
                            current: Some(current),
                        })
                        .map_err(|_| usage())
                }
            }
            _ => Err(usage()),
        },
        "logs" => match args {
            [_] => Ok(ViewCommand::Logs {
                limit: face::logs::DEFAULT_LOG_LINES,
            }),
            [_, flag, n] if flag == "--limit" => n
                .parse::<usize>()
                .ok()
                .filter(|limit| *limit > 0)
                .map(|limit| ViewCommand::Logs { limit })
                .ok_or_else(usage),
            _ => Err(usage()),
        },
        _ => return None,
    };
    Some(parsed)
}

/// Executes a parsed [`ViewCommand`] against `ctx.paths` and serializes its [`crate::api`] DTO into
/// a `serde_json::Value` for [`super::render`].
///
/// Note on `ViewCommand::Launch`: a [`crate::launch_options::LaunchRecord`] is saved **only** when
/// `*add` is `true`, `appid` is `Some`, and `options != original`—preventing redundant idempotent
/// `launch add` calls from overwriting `LaunchRecord.before` with an already-wrapped launch line!
pub fn run(cmd: &ViewCommand, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let p = ctx.paths;
    match cmd {
        ViewCommand::Rows { filter } => serde_json::to_value(rows(p, filter)?)
            .map_err(|e| ApiError::new("command-failed", &e.to_string())),
        ViewCommand::Launch {
            add,
            options: original,
            appid,
        } => {
            let options = if *add {
                crate::launch_options::add_wrapper_at(original, &p.wrapper_bin().to_string_lossy())
            } else {
                crate::launch_options::remove_wrapper(original)
            };
            if *add && options.as_str() != original {
                if let Some(appid) = appid {
                    crate::launch_options::save_record(&p.data, *appid, original, &options)?;
                }
            }
            serde_json::to_value(api::LaunchText { options })
                .map_err(|e| ApiError::new("command-failed", &e.to_string()))
        }
        ViewCommand::Collection { current } => serde_json::to_value(collection(p, current)?)
            .map_err(|e| ApiError::new("command-failed", &e.to_string())),
        ViewCommand::Logs { limit } => serde_json::to_value(logs(p, *limit))
            .map_err(|e| ApiError::new("command-failed", &e.to_string())),
    }
}

/// Loads the installed catalog, `~/.config/flat3d/settings`, and live DRM [`api::GlassesState`]
/// via [`crate::glasses::detect_in_paths`], returning filtered and sorted [`face::rows::GameRow`]
/// entries for Desktop Mode and Decky.
fn rows(p: &crate::paths::EnginePaths, filter: &str) -> Result<Vec<face::rows::GameRow>, ApiError> {
    let cat = crate::catalog::catalog(p)?;
    let settings =
        crate::switches::read_settings(&p.settings()).map_err(|e| ApiError::new("io", &e))?;
    let glasses = crate::glasses::detect_in_paths(p)
        .map_err(|e| ApiError::new("io", &e.to_string()))?
        .state;
    Ok(face::rows::game_rows(
        &cat.games,
        &cat.recipes,
        filter,
        &settings,
        glasses,
    ))
}

/// Computes the [`api::CollectionPlan`] (`"3D Ready"`) comparing `current` (defaulting to `&[]`
/// when `--current` was omitted) against [`face::collection::three_d_ready_appids`] using both
/// `cat.recipes` and `~/.config/flat3d/settings`.
fn collection(
    p: &crate::paths::EnginePaths,
    current: &Option<Vec<u32>>,
) -> Result<api::CollectionPlan, ApiError> {
    let cat = crate::catalog::catalog(p)?;
    let settings =
        crate::switches::read_settings(&p.settings()).map_err(|e| ApiError::new("io", &e))?;
    let wanted = face::collection::three_d_ready_appids(&cat.games, &cat.recipes, &settings);
    let diff = face::collection::collection_diff(current.as_deref().unwrap_or_default(), &wanted);
    Ok(api::CollectionPlan {
        name: face::collection::COLLECTION_NAME.into(),
        wanted,
        add: diff.add,
        remove: diff.remove,
    })
}

/// Reads up to `limit` newest log lines via [`face::logs::read_logs`] and packages both the split
/// vector and newline-joined clipboard string into [`api::LogLines`].
fn logs(p: &crate::paths::EnginePaths, limit: usize) -> api::LogLines {
    let lines = face::logs::read_logs(p, limit);
    api::LogLines {
        text: face::logs::log_copy_text(&lines),
        lines,
    }
}
