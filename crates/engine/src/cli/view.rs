//! `View`-group CLI parsers and handlers (`rows`, `launch`, `collection`, `logs`, `xray`) serving
//! pre-computed presentation models primarily to the Game Mode Decky QAM plugin.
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
//!   the string and `--appid` is provided, atomically records
//!   [`crate::undo::JournalEntry::LaunchOptions`] inside `~/.local/share/flat3d/undo/<appid>.txt`
//!   so `flat3d-inject uninstall` can restore `localconfig.vdf` later even if Decky is uninstalled
//!   first.
//! - **`collection [--current <csv>]`**: computes the `"3D Ready"` Steam collection diff
//!   ([`crate::api::CollectionPlan`]) against a comma-separated list of current Steam app IDs,
//!   honoring both `.recipe` injectability and per-game 3D switches in `~/.config/flat3d/settings`.
//! - **`logs [--limit <n>]`**: returns the newest `n` (`> 0`, default `500`) merged diagnostic
//!   lines from `~/.local/state/flat3d/run.log` and `$XDG_RUNTIME_DIR/flat3d/runs/`
//!   ([`crate::api::LogLines`]).

use super::{AnyCommand, Ctx, ViewCommand};
use crate::{
    api::{self, ApiError},
    face,
};

/// Combined usage line for all four `View`-group subcommands (checked against `docs/code-map.md`
/// by `tools/docs/check.py`).
const VIEW_USAGE: &str = "usage: flat3d-inject rows [--filter <status>|all] | launch add|remove [--appid <appid>] --options <string> | collection [--current <appids>] | logs [--limit <n>] | xray [path] [--appid <appid>] [--ceiling-deg <deg>]";

/// Returns `VIEW_USAGE` as an owned `String` for `Err` branches in view parsers.
fn usage() -> String {
    VIEW_USAGE.to_string()
}

/// Row parser for `flat3d-inject rows [--filter <status>|all]` in [`super::COMMANDS`].
pub fn parse_rows(args: &[String]) -> Option<Result<AnyCommand, String>> {
    if args.first().map(String::as_str) != Some("rows") {
        return None;
    }
    let parsed = match args {
        [_] => Ok(ViewCommand::Rows {
            filter: "all".into(),
        }),
        [_, flag, filter] if flag == "--filter" => Ok(ViewCommand::Rows {
            filter: filter.clone(),
        }),
        _ => Err(usage()),
    };
    Some(parsed.map(AnyCommand::View))
}

/// Row parser for `flat3d-inject launch add|remove [--appid <appid>] --options <options>` in
/// [`super::COMMANDS`].
pub fn parse_launch(args: &[String]) -> Option<Result<AnyCommand, String>> {
    if args.first().map(String::as_str) != Some("launch") {
        return None;
    }
    let build = |verb: &str, options: &String, appid: Option<&String>| {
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
    let parsed = match args {
        [_, verb, flag, options] if flag == "--options" => build(verb, options, None),
        [_, verb, app_flag, appid, flag, options]
            if app_flag == "--appid" && flag == "--options" =>
        {
            build(verb, options, Some(appid))
        }
        _ => Err(usage()),
    };
    Some(parsed.map(AnyCommand::View))
}

/// Row parser for `flat3d-inject collection [--current <appids>]` in [`super::COMMANDS`].
///
/// Treats `--current ""` (an empty CSV string passed by Decky when Steam's `"3D Ready"` collection
/// currently holds zero apps) as `Some(Vec::new())`.
pub fn parse_collection(args: &[String]) -> Option<Result<AnyCommand, String>> {
    if args.first().map(String::as_str) != Some("collection") {
        return None;
    }
    let parsed = match args {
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
    };
    Some(parsed.map(AnyCommand::View))
}

/// Row parser for `flat3d-inject logs [--limit <n>]` in [`super::COMMANDS`].
///
/// Rejects `--limit 0` with `VIEW_USAGE` so callers never request an ambiguous zero-line slice.
pub fn parse_logs(args: &[String]) -> Option<Result<AnyCommand, String>> {
    if args.first().map(String::as_str) != Some("logs") {
        return None;
    }
    let parsed = match args {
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
    };
    Some(parsed.map(AnyCommand::View))
}

/// Row parser for `flat3d-inject xray [path] [--appid <appid>] [--ceiling-deg <deg>]` in
/// [`super::COMMANDS`].
///
/// Accepts `[path]`, `--appid <u32>`, and `--ceiling-deg <f32>` in any order after `"xray"`.
/// Rejects duplicate flags or positional paths, unknown flags, missing values, and ceilings
/// outside `(0.0, 10.0]` (or rounding to `0` millidegrees) with [`VIEW_USAGE`].
pub fn parse_xray(args: &[String]) -> Option<Result<AnyCommand, String>> {
    if args.first().map(String::as_str) != Some("xray") {
        return None;
    }
    let mut path: Option<String> = None;
    let mut appid: Option<u32> = None;
    let mut ceiling_millideg: Option<u32> = None;
    let mut idx = 1;
    while idx < args.len() {
        match args[idx].as_str() {
            "--appid" => {
                if appid.is_some() {
                    return Some(Err(usage()));
                }
                let Some(val) = args.get(idx + 1) else {
                    return Some(Err(usage()));
                };
                let Ok(parsed) = val.parse::<u32>() else {
                    return Some(Err(usage()));
                };
                appid = Some(parsed);
                idx += 2;
            }
            "--ceiling-deg" => {
                if ceiling_millideg.is_some() {
                    return Some(Err(usage()));
                }
                let Some(val) = args.get(idx + 1) else {
                    return Some(Err(usage()));
                };
                let Ok(deg) = val.parse::<f32>() else {
                    return Some(Err(usage()));
                };
                if !deg.is_finite() || deg <= 0.0 || deg > 10.0 {
                    return Some(Err(usage()));
                }
                let millideg = (deg * 1000.0).round() as u32;
                if millideg == 0 {
                    return Some(Err(usage()));
                }
                ceiling_millideg = Some(millideg);
                idx += 2;
            }
            flag if flag.starts_with('-') => {
                return Some(Err(usage()));
            }
            positional => {
                if path.is_some() || positional.is_empty() {
                    return Some(Err(usage()));
                }
                path = Some(positional.to_string());
                idx += 1;
            }
        }
    }
    Some(Ok(AnyCommand::View(ViewCommand::Xray {
        path,
        appid,
        ceiling_millideg,
    })))
}

/// Attempts to parse `args` (with `--json` already stripped before `--`) into a [`ViewCommand`].
///
/// Returns `None` when `args[0]` is not one of `"rows"`, `"launch"`, `"collection"`, `"logs"`,
/// or `"xray"`.
pub fn parse(args: &[String]) -> Option<Result<ViewCommand, String>> {
    for parser in [
        parse_rows,
        parse_launch,
        parse_collection,
        parse_logs,
        parse_xray,
    ] {
        if let Some(result) = parser(args) {
            return Some(result.map(|cmd| match cmd {
                AnyCommand::View(view) => view,
                other => unreachable!("view parser returned {other:?}"),
            }));
        }
    }
    None
}

/// Row execution handler for `flat3d-inject rows` in [`super::COMMANDS`].
pub fn run_rows(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let AnyCommand::View(view @ ViewCommand::Rows { .. }) = cmd else {
        return Err(ApiError::new("usage", VIEW_USAGE));
    };
    run(view, ctx)
}

/// Row execution handler for `flat3d-inject launch` in [`super::COMMANDS`].
pub fn run_launch(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let AnyCommand::View(view @ ViewCommand::Launch { .. }) = cmd else {
        return Err(ApiError::new("usage", VIEW_USAGE));
    };
    run(view, ctx)
}

/// Row execution handler for `flat3d-inject collection` in [`super::COMMANDS`].
pub fn run_collection(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let AnyCommand::View(view @ ViewCommand::Collection { .. }) = cmd else {
        return Err(ApiError::new("usage", VIEW_USAGE));
    };
    run(view, ctx)
}

/// Row execution handler for `flat3d-inject logs` in [`super::COMMANDS`].
pub fn run_logs(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let AnyCommand::View(view @ ViewCommand::Logs { .. }) = cmd else {
        return Err(ApiError::new("usage", VIEW_USAGE));
    };
    run(view, ctx)
}

/// Row execution handler for `flat3d-inject xray` in [`super::COMMANDS`].
pub fn run_xray(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let AnyCommand::View(view @ ViewCommand::Xray { .. }) = cmd else {
        return Err(ApiError::new("usage", VIEW_USAGE));
    };
    run(view, ctx)
}

/// Executes a parsed [`ViewCommand`] against `ctx.paths` and serializes its [`crate::api`] DTO into
/// a `serde_json::Value` for [`super::render`].
///
/// Note on `ViewCommand::Launch`: launch options are recorded into the game's journal **only** when
/// `*add` is `true`, `appid` is `Some`, and `options != original`—preventing redundant idempotent
/// `launch add` calls from overwriting `before` with an already-wrapped launch line.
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
        ViewCommand::Xray {
            path,
            appid,
            ceiling_millideg,
        } => serde_json::to_value(xray(p, path.as_deref(), *appid, *ceiling_millideg)?)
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
    let live = |key: &crate::recipes::StoreKey| {
        crate::live_control::read(&crate::live_control::record_path(&p.live_dir(), key))
            .ok()
            .flatten()
    };
    Ok(face::rows::game_rows_with_live(
        &cat.games,
        &cat.recipes,
        filter,
        &settings,
        glasses,
        &live,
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

/// Extracts a numeric Steam `appid` from a discovered screenshot path of the form
/// `.../760/remote/<appid>/screenshots/<file>`.
fn appid_from_screenshot_path(path: &std::path::Path) -> Option<u32> {
    path.parent()?
        .parent()?
        .file_name()?
        .to_str()?
        .parse::<u32>()
        .ok()
}

/// Analyzes either an explicit screenshot `path` or the newest Steam screenshot under `p.home`,
/// enriching `recommended_depth` from the game's live control record and recipe depth range when
/// a Steam `appid` (`> 0`) is known.
fn xray(
    p: &crate::paths::EnginePaths,
    path: Option<&str>,
    appid: Option<u32>,
    ceiling_millideg: Option<u32>,
) -> Result<api::XrayReport, ApiError> {
    let fov_deg = crate::stereo_xray::fov_from_display_dirs(&p.display_dirs);
    let ceiling_deg = ceiling_millideg
        .map(|m| m as f32 / 1000.0)
        .unwrap_or(crate::stereo_xray::DEFAULT_CEILING_DEG);
    let (target_path, resolved_appid) = if let Some(explicit) = path {
        (std::path::PathBuf::from(explicit), appid)
    } else {
        let steam_root = crate::steam::screenshots::default_steam_root(&p.home);
        let found = crate::steam::screenshots::find_latest_screenshot(&steam_root, appid)
            .ok_or_else(|| ApiError::new("not-found", face::xray::NO_SCREENSHOT_FOUND))?;
        let inferred = appid.or_else(|| appid_from_screenshot_path(&found));
        (found, inferred)
    };
    let mut report = crate::stereo_xray::analyze_file(&target_path, fov_deg, ceiling_deg)?;
    if !report.eyes_swapped && report.verdict != api::ComfortVerdict::Desynced {
        if let Some(id) = resolved_appid.filter(|&id| id > 0) {
            let key = crate::recipes::StoreKey::Steam(id);
            let range = crate::live_control::recipe_range(p, &key);
            let record = crate::live_control::read_or(
                &crate::live_control::record_path(&p.live_dir(), &key),
                &range,
            );
            report.recommended_depth = crate::stereo_xray::recommend_depth(
                record.depth,
                range.min,
                range.max,
                report.max_far_px,
                report.ceiling_px,
            );
        }
    }
    Ok(report)
}
