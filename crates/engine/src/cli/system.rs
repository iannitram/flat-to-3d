//! Host installation, per-game switches, and wrapper run commands.

use crate::api::{ApiError, SwitchState};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemCommand {
    Install,
    Uninstall,
    SwitchGet { appid: u32 },
    SwitchSet { appid: u32, on: bool },
    Run { appid: u32, argv: Vec<String> },
}

pub fn run(cmd: &SystemCommand, ctx: &mut super::Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let now = crate::sys::unix_now();
    let pid = std::process::id();
    let env: std::collections::BTreeMap<String, String> = std::env::vars().collect();
    let src_dir = std::env::current_exe()
        .map_err(|error| ApiError::new("io", &error.to_string()))?
        .parent()
        .map(std::path::Path::to_path_buf)
        .ok_or_else(|| ApiError::new("io", "executable has no parent directory"))?;
    let appid_added = match cmd {
        SystemCommand::Run { appid, .. }
            if !env.contains_key("SteamAppId") && !env.contains_key("SteamGameId") =>
        {
            Some(*appid)
        }
        _ => None,
    };
    run_with(cmd, ctx, now, pid, &env, &src_dir, &mut |launch| {
        exec_launch(launch, appid_added)
    })
}

fn run_with(
    cmd: &SystemCommand,
    ctx: &mut super::Ctx<'_>,
    now: u64,
    pid: u32,
    env: &std::collections::BTreeMap<String, String>,
    src_dir: &std::path::Path,
    exec: &mut dyn FnMut(&crate::wrapper::Launch) -> std::io::Result<()>,
) -> Result<serde_json::Value, ApiError> {
    let value = match cmd {
        SystemCommand::SwitchGet { appid } => {
            let settings = crate::switches::read_settings(&ctx.paths.settings())
                .map_err(|error| ApiError::new("io", &error))?;
            serde_json::to_value(SwitchState {
                appid: *appid,
                on: settings.game_on(*appid),
            })
            .map_err(|error| ApiError::new("command-failed", &error.to_string()))?
        }
        SystemCommand::SwitchSet { appid, on } => {
            let path = ctx.paths.settings();
            let mut settings = crate::switches::read_settings(&path)
                .map_err(|error| ApiError::new("io", &error))?;
            settings.set_game(*appid, *on);
            crate::switches::write_settings(&path, &settings)
                .map_err(|error| ApiError::new("io", &error.to_string()))?;
            serde_json::to_value(SwitchState {
                appid: *appid,
                on: *on,
            })
            .map_err(|error| ApiError::new("command-failed", &error.to_string()))?
        }
        SystemCommand::Install => {
            let home = ctx.paths.home.to_string_lossy();
            let src = src_dir.to_string_lossy();
            let report =
                crate::install::execute(&crate::install::install_plan(&home, &src), ctx.runner)?;
            serde_json::to_value(report)
                .map_err(|error| ApiError::new("command-failed", &error.to_string()))?
        }
        SystemCommand::Uninstall => {
            let home = ctx.paths.home.to_string_lossy();
            let mut plan = crate::install::uninstall_plan(&home);
            plan.launch_records = ctx
                .paths
                .data
                .join("launch-options")
                .to_string_lossy()
                .into_owned();
            let report = crate::install::execute_uninstall(&plan, ctx.runner)?;
            serde_json::to_value(report)
                .map_err(|error| ApiError::new("command-failed", &error.to_string()))?
        }
        SystemCommand::Run { appid, argv } => {
            let mut env = env.clone();
            if !env.contains_key("SteamAppId") && !env.contains_key("SteamGameId") {
                env.insert("SteamAppId".into(), appid.to_string());
            }
            let (launch, result) =
                crate::wrapper::run_with(argv, &env, ctx.paths, pid, now, ctx.runner, |launch| {
                    exec(launch)
                });
            result.map_err(|error| ApiError::new("command-failed", &error.to_string()))?;
            serde_json::json!({"message": launch.message})
        }
    };
    Ok(value)
}

fn exec_launch(launch: &crate::wrapper::Launch, appid_added: Option<u32>) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;

    let argv = &launch.command.argv;
    let program = argv
        .first()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no game command"))?;
    let mut command = std::process::Command::new(program);
    command
        .args(&argv[1..])
        .envs(launch.command.env.iter().cloned());
    for key in &launch.command.unset {
        command.env_remove(key);
    }
    if let Some(appid) = appid_added {
        command.env("SteamAppId", appid.to_string());
    }
    Err(command.exec())
}

pub fn parse_system(args: &[String]) -> Option<Result<SystemCommand, String>> {
    match args.first().map(String::as_str) {
        Some("install") if args.len() == 1 => Some(Ok(SystemCommand::Install)),
        Some("install") => Some(Err(usage("install"))),
        Some("uninstall") if args.len() == 1 => Some(Ok(SystemCommand::Uninstall)),
        Some("uninstall") => Some(Err(usage("uninstall"))),
        Some("switch") => Some(parse_switch(&args[1..])),
        Some("run") => Some(parse_run(&args[1..])),
        _ => None,
    }
}

fn usage(form: &str) -> String {
    format!("usage: flat3d-inject {form}")
}

fn parse_appid(word: &str) -> Option<u32> {
    word.parse().ok()
}

fn parse_on_off(word: &str) -> Option<bool> {
    match word {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

fn parse_switch(rest: &[String]) -> Result<SystemCommand, String> {
    match rest {
        [verb, appid] if verb == "get" => parse_appid(appid)
            .map(|appid| SystemCommand::SwitchGet { appid })
            .ok_or_else(|| usage("switch get <appid>")),
        [verb, appid, state] if verb == "set" => match (parse_appid(appid), parse_on_off(state)) {
            (Some(appid), Some(on)) => Ok(SystemCommand::SwitchSet { appid, on }),
            _ => Err(usage("switch set <appid> on|off")),
        },
        _ => Err(usage("switch get <appid> | switch set <appid> on|off")),
    }
}

fn parse_run(rest: &[String]) -> Result<SystemCommand, String> {
    const FORM: &str = "run <appid> -- <command words...>";
    match rest {
        [appid, dashes, words @ ..] if dashes == "--" && !words.is_empty() => {
            match parse_appid(appid) {
                Some(appid) => Ok(SystemCommand::Run {
                    appid,
                    argv: words.to_vec(),
                }),
                None => Err(usage(FORM)),
            }
        }
        _ => Err(usage(FORM)),
    }
}
