//! `System`-group CLI parser and handlers: `install`, `uninstall`, `switch get|set`, and `run`.
//!
//! # Architectural Role & Dual-Face Consumption
//! - **`install` / `uninstall`**: copy or remove user-space binaries (`~/.local/bin/{flat3d-inject,flat3d-run}`)
//!   and shipped data folders (`~/.local/share/flat3d/{recipes,systems}`) via [`crate::install`],
//!   resolving the source bundle directory from `std::env::current_exe()`'s parent directory (so
//!   running `install` from an extracted release archive or AppImage payload always copies its
//!   sibling `flat3d-run`, `recipes/`, and `systems/`).
//! - **`switch get <appid>` / `switch set <appid> on|off`**: read and atomically update per-game
//!   3D opt-out switches in `~/.config/flat3d/settings` ([`crate::switches`]), used by Decky's QAM
//!   toggle switches over `--json` (Desktop Mode calls [`crate::switches`] directly).
//! - **`run <appid> -- <command...>`**: invokes the exact same [`crate::wrapper::run_with`] launch
//!   pipeline as `flat3d-run %command%`, synthesizing `SteamAppId=<appid>` when neither
//!   `SteamAppId` nor `SteamGameId` is already present in the environment and replacing the
//!   current process image via Unix `exec` (`exec_launch`). Note that `cli/system.rs` is
//!   explicitly allowlisted (`WP-08`) in `crates/engine/tests/architecture.rs` for that final
//!   process-replacing `exec` syscall.

use crate::api::{ApiError, SwitchState};

/// Parsed `System`-group subcommand handled by this module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemCommand {
    /// Copies binaries and data trees from the current executable's folder into `~/.local/`.
    Install,
    /// Removes installed files, prunes empty directories, and restores recorded Steam launch
    /// options.
    Uninstall,
    /// Reads whether 3D mode is enabled for `appid` (defaults to `true`).
    SwitchGet {
        /// Target Steam application ID.
        appid: u32,
    },
    /// Persists the per-game 3D switch (`true` = `on`, `false` = `off`) in
    /// `~/.config/flat3d/settings`.
    SwitchSet {
        /// Target Steam application ID.
        appid: u32,
        /// Desired switch state (`true` removes from `off` set, `false` inserts `game-off`).
        on: bool,
    },
    /// Runs `<argv>` for `<appid>` through [`crate::wrapper::run_with`] and Unix `exec`.
    Run {
        /// Steam application ID to inject/wrap.
        appid: u32,
        /// Target game launcher command and arguments following `--`.
        argv: Vec<String>,
    },
}

/// Production entry point for [`SystemCommand`]: snapshots wall-clock time, PID, process
/// environment, and `current_exe()`'s parent directory, then delegates to `run_with` with
/// `exec_launch` as the process-replacement callback.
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

/// Testable core dispatcher for [`SystemCommand`] accepting injected clock (`now`), `pid`,
/// environment snapshot (`env`), `src_dir`, and `exec` closure.
///
/// Notice that for [`SystemCommand::Uninstall`], `plan.launch_records` is pointed at
/// `ctx.paths.data.join("launch-options")` so custom `$XDG_DATA_HOME` overrides are honored when
/// cleaning up recorded Steam `localconfig.vdf` launch options.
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

/// Replaces the current process image via Unix `execvp` (`CommandExt::exec`) with the prepared
/// game command, merged `WINEDLLOVERRIDES` environment variables, removed keys (`unset`), and
/// optional synthesized `SteamAppId`.
///
/// On Unix, `command.exec()` never returns on success—it only returns an `io::Error` if the target
/// binary could not be executed (e.g. `ENOENT` or `EACCES`), which `run_with` maps into
/// `ApiError("command-failed", ...)`.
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

/// Attempts to parse `args` (with `--json` before `--` already stripped by [`super::parse_any`])
/// as a `System`-group command.
///
/// Returns `None` when `args[0]` is not `"install"`, `"uninstall"`, `"switch"`, or `"run"` so
/// [`super::parse_any`] can fall through to other command groups; returns `Some(Err(usage_line))`
/// when `args[0]` matches a `System` verb with invalid trailing arguments.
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

/// Formats a canonical CLI usage diagnostic for `form` (audited against `docs/code-map.md` by
/// `tools/docs/check.py`).
fn usage(form: &str) -> String {
    format!("usage: flat3d-inject {form}")
}

/// Parses a decimal Steam `appid` argument into a `u32`.
fn parse_appid(word: &str) -> Option<u32> {
    word.parse().ok()
}

/// Parses `"on"` -> `Some(true)` and `"off"` -> `Some(false)`, rejecting all other spellings.
fn parse_on_off(word: &str) -> Option<bool> {
    match word {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// Parses trailing arguments after `"switch"` (`get <appid>` or `set <appid> on|off`), returning
/// sub-verb-specific usage strings when `"get"` or `"set"` was recognized with bad arguments.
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

/// Parses trailing arguments after `"run"`, requiring `<appid> -- <non-empty command words...>`.
fn parse_run(rest: &[String]) -> Result<SystemCommand, String> {
    /// Argument usage template passed to [`usage`] when `run` syntax is malformed.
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
