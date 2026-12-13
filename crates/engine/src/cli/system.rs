//! `System`-group CLI parsers and handlers: `install`, `uninstall`, and `run`.
//!
//! # Architectural Role & Dual-Face Consumption
//! - **`install` / `uninstall`**: copy or remove user-space binaries
//!   (`~/.local/bin/{flat3d-inject,flat3d-run}`) and shipped data folders
//!   (`~/.local/share/flat3d/{recipes,displays,systems}`) via [`crate::install`], resolving the
//!   source bundle directory from `std::env::current_exe()`'s parent directory (so running
//!   `install` from an extracted release archive or AppImage payload always copies its sibling
//!   `flat3d-run`, `recipes/`, `displays/`, and `systems/`).
//! - **`run <appid> -- <command...>`**: invokes the exact same [`crate::wrapper::run_with`] launch
//!   pipeline as `flat3d-run %command%`, synthesizing `SteamAppId=<appid>` when `SteamAppId` is not already present in the environment and replacing the
//!   current process image via Unix `exec` (`exec_launch`). Note that `cli/system.rs` is
//!   explicitly allowlisted (`WP-08`) in `crates/engine/tests/architecture.rs` for that final
//!   process-replacing `exec` syscall.
//!
//! Per-game 3D opt-out switches (`switch get` and `switch set`) moved out of this module into
//! table-driven [`crate::cli::SwitchCommand`] rows in A5 (`#440`).

use super::{AnyCommand, Ctx};
use crate::api::ApiError;

/// Parsed `System`-group subcommand handled by this module (`install`, `uninstall`, `run`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemCommand {
    /// Copies binaries and data trees from the current executable's folder into `~/.local/`.
    Install,
    /// Removes installed files, prunes empty directories, and restores recorded Steam launch
    /// options.
    Uninstall,
    /// Runs `<argv>` for `<appid>` through [`crate::wrapper::run_with`] and Unix `exec`.
    Run {
        /// Steam application ID to inject/wrap.
        appid: u32,
        /// Target game launcher command and arguments following `--`.
        argv: Vec<String>,
    },
}

/// Row parser for `flat3d-inject install` in [`super::COMMANDS`].
pub fn parse_install(args: &[String]) -> Option<Result<AnyCommand, String>> {
    match args.first().map(String::as_str) {
        Some("install") if args.len() == 1 => Some(Ok(AnyCommand::System(SystemCommand::Install))),
        Some("install") => Some(Err(usage("install"))),
        _ => None,
    }
}

/// Row parser for `flat3d-inject uninstall` in [`super::COMMANDS`].
pub fn parse_uninstall(args: &[String]) -> Option<Result<AnyCommand, String>> {
    match args.first().map(String::as_str) {
        Some("uninstall") if args.len() == 1 => {
            Some(Ok(AnyCommand::System(SystemCommand::Uninstall)))
        }
        Some("uninstall") => Some(Err(usage("uninstall"))),
        _ => None,
    }
}

/// Row parser for `flat3d-inject run <appid> -- <command...>` in [`super::COMMANDS`].
pub fn parse_run(args: &[String]) -> Option<Result<AnyCommand, String>> {
    match args.first().map(String::as_str) {
        Some("run") => Some(parse_run_tail(&args[1..]).map(AnyCommand::System)),
        _ => None,
    }
}

/// Attempts to parse `args` (with `--json` before `--` already stripped) into a [`SystemCommand`].
///
/// Returns `None` when `args[0]` is not `"install"`, `"uninstall"`, or `"run"`.
pub fn parse_system(args: &[String]) -> Option<Result<SystemCommand, String>> {
    for parser in [parse_install, parse_uninstall, parse_run] {
        if let Some(result) = parser(args) {
            return Some(result.map(|cmd| match cmd {
                AnyCommand::System(sys) => sys,
                other => unreachable!("system parser returned {other:?}"),
            }));
        }
    }
    None
}

/// Row execution handler for `flat3d-inject install` in [`super::COMMANDS`].
pub fn run_install(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let AnyCommand::System(sys @ SystemCommand::Install) = cmd else {
        return Err(ApiError::new("usage", &usage("install")));
    };
    run(sys, ctx)
}

/// Row execution handler for `flat3d-inject uninstall` in [`super::COMMANDS`].
pub fn run_uninstall(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let AnyCommand::System(sys @ SystemCommand::Uninstall) = cmd else {
        return Err(ApiError::new("usage", &usage("uninstall")));
    };
    run(sys, ctx)
}

/// Row execution handler for `flat3d-inject run <appid> -- <command...>` in [`super::COMMANDS`].
pub fn run_exec(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let AnyCommand::System(sys @ SystemCommand::Run { .. }) = cmd else {
        return Err(ApiError::new(
            "usage",
            &usage("run <appid> -- <command words...>"),
        ));
    };
    run(sys, ctx)
}

/// Production entry point for [`SystemCommand`]: snapshots wall-clock time, PID, process
/// environment, and `current_exe()`'s parent directory, then delegates to `run_with` with
/// `exec_launch` as the process-replacement callback.
pub fn run(cmd: &SystemCommand, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let now = crate::sys::unix_now();
    let pid = std::process::id();
    let env: std::collections::BTreeMap<String, String> = std::env::vars().collect();
    let src_dir = std::env::current_exe()
        .map_err(|error| ApiError::new("io", &error.to_string()))?
        .parent()
        .map(std::path::Path::to_path_buf)
        .ok_or_else(|| ApiError::new("io", "executable has no parent directory"))?;
    let appid_added = match cmd {
        SystemCommand::Run { appid, .. } if !env.contains_key("SteamAppId") => Some(*appid),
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
/// `ctx.paths.data.join("undo")` so custom `$XDG_DATA_HOME` overrides are honored when cleaning up
/// recorded Steam `localconfig.vdf` launch options from per-game change journals.
fn run_with(
    cmd: &SystemCommand,
    ctx: &mut Ctx<'_>,
    now: u64,
    pid: u32,
    env: &std::collections::BTreeMap<String, String>,
    src_dir: &std::path::Path,
    exec: &mut dyn FnMut(&crate::wrapper::Launch) -> std::io::Result<()>,
) -> Result<serde_json::Value, ApiError> {
    let value = match cmd {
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
            plan.launch_records = ctx.paths.data.join("undo").to_string_lossy().into_owned();
            let report = crate::install::execute_uninstall(&plan, ctx.runner)?;
            serde_json::to_value(report)
                .map_err(|error| ApiError::new("command-failed", &error.to_string()))?
        }
        SystemCommand::Run { appid, argv } => {
            let mut env = env.clone();
            if !env.contains_key("SteamAppId") {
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

/// Formats a canonical CLI usage diagnostic for `form` (audited against `docs/code-map.md` by
/// `tools/docs/check.py`).
fn usage(form: &str) -> String {
    format!("usage: flat3d-inject {form}")
}

/// Parses trailing arguments after `"run"`, requiring `<appid> -- <non-empty command words...>`.
fn parse_run_tail(rest: &[String]) -> Result<SystemCommand, String> {
    /// Argument usage template passed to [`usage`] when `run` syntax is malformed.
    const FORM: &str = "run <appid> -- <command words...>";
    match rest {
        [appid, dashes, words @ ..] if dashes == "--" && !words.is_empty() => {
            match appid.parse::<u32>() {
                Ok(appid) => Ok(SystemCommand::Run {
                    appid,
                    argv: words.to_vec(),
                }),
                Err(_) => Err(usage(FORM)),
            }
        }
        _ => Err(usage(FORM)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::EnginePaths;
    use crate::testing::FakeRunner;
    use std::collections::BTreeMap;

    #[test]
    fn run_with_synthesizes_steam_appid_and_preserves_trailing_json_arg() {
        let root = std::env::temp_dir().join(format!("flat3d-sys-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let env = BTreeMap::from([
            ("HOME".to_string(), root.to_string_lossy().into_owned()),
            (
                "XDG_RUNTIME_DIR".to_string(),
                root.join("rt").to_string_lossy().into_owned(),
            ),
            (
                "FLAT3D_DRM_DIR".to_string(),
                root.join("drm").to_string_lossy().into_owned(),
            ),
        ]);
        let paths = EnginePaths::from_env(&env, 1000).unwrap();
        let mut runner = FakeRunner::new();
        let mut ctx = Ctx {
            paths: &paths,
            runner: &mut runner,
            json: false,
        };
        let mut captured = Vec::new();
        let mut recorded_appid = 0;
        let cmd = SystemCommand::Run {
            appid: 42,
            argv: vec!["game".into(), "--json".into()],
        };
        let out = run_with(
            &cmd,
            &mut ctx,
            1_700_000_000,
            999,
            &BTreeMap::new(),
            &root,
            &mut |launch| {
                captured = launch.command.argv.clone();
                recorded_appid = launch.record.appid;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(captured, vec!["game", "--json"]);
        assert_eq!(recorded_appid, 42);
        assert!(out["message"].is_string());
        let _ = std::fs::remove_dir_all(&root);
    }
}
