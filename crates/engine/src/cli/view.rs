use super::{Ctx, ViewCommand};
use crate::{
    api::{self, ApiError},
    face,
};

const VIEW_USAGE: &str = "usage: flat3d-inject rows [--filter <status>|all] | launch add|remove [--appid <appid>] --options <string> | collection [--current <appids>] | logs [--limit <n>]";

fn usage() -> String {
    VIEW_USAGE.to_string()
}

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

fn rows(p: &crate::paths::EnginePaths, filter: &str) -> Result<Vec<face::rows::GameRow>, ApiError> {
    let games = crate::catalog::catalog(p)?.games;
    let settings =
        crate::switches::read_settings(&p.settings()).map_err(|e| ApiError::new("io", &e))?;
    Ok(face::rows::game_rows(&games, filter, &settings, false))
}

fn collection(
    p: &crate::paths::EnginePaths,
    current: &Option<Vec<u32>>,
) -> Result<api::CollectionPlan, ApiError> {
    let wanted = face::collection::three_d_ready_appids(&crate::catalog::catalog(p)?.games);
    let diff = face::collection::collection_diff(current.as_deref().unwrap_or_default(), &wanted);
    Ok(api::CollectionPlan {
        name: face::collection::COLLECTION_NAME.into(),
        wanted,
        add: diff.add,
        remove: diff.remove,
    })
}

fn logs(p: &crate::paths::EnginePaths, limit: usize) -> api::LogLines {
    let lines = face::logs::read_logs(p, limit);
    api::LogLines {
        text: face::logs::log_copy_text(&lines),
        lines,
    }
}
