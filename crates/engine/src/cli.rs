//! Command line: `flat3d-inject list | inject <appid> | status | undo <appid>` plus system, view,
//! setup, and doctor subcommands, each with an optional `--json` printing one `Response` line.

pub mod doctor;
pub mod engine;
pub mod inject;
pub mod setup_fetch;
pub mod system;
pub mod undo;
pub mod view;

use crate::api::{ApiError, Response};
use crate::exec::{CommandRunner, SystemRunner};
use crate::paths::EnginePaths;
use serde_json::Value;
use std::collections::BTreeMap;

/// A parsed engine command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    List,
    Inject { appid: u32 },
    Status,
    Undo { appid: u32 },
}

impl Command {
    pub fn name(&self) -> &'static str {
        match self {
            Command::List => "list",
            Command::Inject { .. } => "inject",
            Command::Status => "status",
            Command::Undo { .. } => "undo",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cli {
    pub command: Command,
    pub json: bool,
}

pub const USAGE: &str =
    "usage: flat3d-inject list | inject <appid> | status | undo <appid> [--json]";
pub const INJECT_USAGE: &str = "usage: flat3d-inject inject <appid> [--json]";
pub const UNDO_USAGE: &str = "usage: flat3d-inject undo <appid> [--json]";

pub fn parse(args: &[String]) -> Result<Cli, String> {
    let json = args.iter().any(|a| a == "--json");
    let words: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--json")
        .collect();
    let command = match words.as_slice() {
        ["list"] => Command::List,
        ["status"] => Command::Status,
        ["inject", appid] => match appid.parse::<u32>() {
            Ok(appid) => Command::Inject { appid },
            Err(_) => return Err(INJECT_USAGE.to_string()),
        },
        ["inject", ..] => return Err(INJECT_USAGE.to_string()),
        ["undo", appid] => match appid.parse::<u32>() {
            Ok(appid) => Command::Undo { appid },
            Err(_) => return Err(UNDO_USAGE.to_string()),
        },
        ["undo", ..] => return Err(UNDO_USAGE.to_string()),
        _ => return Err(USAGE.to_string()),
    };
    Ok(Cli { command, json })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub fn exit_code(error: &ApiError) -> i32 {
    match error.code.as_str() {
        "usage" | "not-built" => 2,
        _ => 1,
    }
}

pub fn render(command: &str, result: Result<Value, ApiError>, json: bool) -> Output {
    let code = match &result {
        Ok(_) => 0,
        Err(e) => exit_code(e),
    };
    if json {
        let line = match result {
            Ok(v) => serde_json::to_string(&Response::success(command, v)),
            Err(e) => serde_json::to_string(&Response::<Value>::failure(command, e)),
        }
        .unwrap_or_default();
        return Output {
            code,
            stdout: format!("{line}\n"),
            stderr: String::new(),
        };
    }
    match result {
        Ok(v) => Output {
            code,
            stdout: format!("{}\n", serde_json::to_string_pretty(&v).unwrap_or_default()),
            stderr: String::new(),
        },
        Err(e) => Output {
            code,
            stdout: String::new(),
            stderr: format!("error: {}\n", e.message),
        },
    }
}

pub struct Ctx<'a> {
    pub paths: &'a EnginePaths,
    pub runner: &'a mut dyn CommandRunner,
    pub json: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnyCli {
    pub command: AnyCommand,
    pub json: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnyCommand {
    Engine(Command),
    System(system::SystemCommand),
    View(ViewCommand),
    Setup(SetupCommand),
    Doctor(DoctorCommand),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewCommand {
    Rows {
        filter: String,
    },
    Launch {
        add: bool,
        options: String,
        appid: Option<u32>,
    },
    Collection {
        current: Option<Vec<u32>>,
    },
    Logs {
        limit: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupCommand {
    Fetch { key: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DoctorCommand {
    Run,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideEffect {
    ReadOnly,
    Probes,
    WritesFiles,
    RunsCommands,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub id: &'static str,
    pub group: &'static str,
    pub args: &'static str,
    pub output: &'static str,
    pub effects: &'static [SideEffect],
}

const RO: &[SideEffect] = &[SideEffect::ReadOnly];
const PROBE: &[SideEffect] = &[SideEffect::Probes];
const WRITE: &[SideEffect] = &[SideEffect::WritesFiles];
const WRUN: &[SideEffect] = &[SideEffect::WritesFiles, SideEffect::RunsCommands];

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "list",
        group: "Engine",
        args: "",
        output: "Game (array)",
        effects: RO,
    },
    CommandSpec {
        id: "inject",
        group: "Engine",
        args: "<appid>",
        output: "InjectResult",
        effects: WRUN,
    },
    CommandSpec {
        id: "status",
        group: "Engine",
        args: "",
        output: "StatusReport",
        effects: RO,
    },
    CommandSpec {
        id: "undo",
        group: "Engine",
        args: "<appid>",
        output: "UndoResult",
        effects: WRITE,
    },
    CommandSpec {
        id: "install",
        group: "System",
        args: "",
        output: "InstallReport",
        effects: WRUN,
    },
    CommandSpec {
        id: "uninstall",
        group: "System",
        args: "",
        output: "InstallReport",
        effects: WRUN,
    },
    CommandSpec {
        id: "switch get",
        group: "System",
        args: "<appid>",
        output: "SwitchState",
        effects: RO,
    },
    CommandSpec {
        id: "switch set",
        group: "System",
        args: "<appid> on|off",
        output: "SwitchState",
        effects: WRITE,
    },
    CommandSpec {
        id: "run",
        group: "System",
        args: "<appid> -- <command...>",
        output: "",
        effects: WRUN,
    },
    CommandSpec {
        id: "rows",
        group: "View",
        args: "[--filter <status>|all]",
        output: "GameRow (array)",
        effects: RO,
    },
    CommandSpec {
        id: "launch",
        group: "View",
        args: "add|remove [--appid <appid>] --options <options>",
        output: "LaunchText",
        effects: WRITE,
    },
    CommandSpec {
        id: "collection",
        group: "View",
        args: "[--current <appids>]",
        output: "CollectionPlan",
        effects: RO,
    },
    CommandSpec {
        id: "logs",
        group: "View",
        args: "[--limit <n>]",
        output: "LogLines",
        effects: RO,
    },
    CommandSpec {
        id: "setup fetch",
        group: "Setup",
        args: "<key>",
        output: "SetupReport",
        effects: WRUN,
    },
    CommandSpec {
        id: "doctor",
        group: "Doctor",
        args: "",
        output: "DoctorReport",
        effects: PROBE,
    },
];

impl AnyCommand {
    pub fn id(&self) -> &'static str {
        match self {
            Self::Engine(c) => c.name(),
            Self::System(c) => match c {
                system::SystemCommand::Install => "install",
                system::SystemCommand::Uninstall => "uninstall",
                system::SystemCommand::SwitchGet { .. } => "switch get",
                system::SystemCommand::SwitchSet { .. } => "switch set",
                system::SystemCommand::Run { .. } => "run",
            },
            Self::View(c) => match c {
                ViewCommand::Rows { .. } => "rows",
                ViewCommand::Launch { .. } => "launch",
                ViewCommand::Collection { .. } => "collection",
                ViewCommand::Logs { .. } => "logs",
            },
            Self::Setup(c) => match c {
                SetupCommand::Fetch { .. } => "setup fetch",
            },
            Self::Doctor(_) => "doctor",
        }
    }
}

fn json_before_separator(args: &[String]) -> bool {
    let sep = args.iter().position(|x| x == "--").unwrap_or(args.len());
    args[..sep].iter().any(|x| x == "--json")
}

pub fn parse_any(args: &[String]) -> Result<AnyCli, ApiError> {
    let sep = args.iter().position(|x| x == "--").unwrap_or(args.len());
    let mut head: Vec<String> = args[..sep]
        .iter()
        .filter(|x| x.as_str() != "--json")
        .cloned()
        .collect();
    let json = json_before_separator(args);
    let mut full = head.clone();
    if sep < args.len() {
        full.push("--".into());
        full.extend(args[sep + 1..].iter().cloned());
    }
    if let Some(result) = system::parse_system(&full) {
        return result
            .map(|c| AnyCli {
                command: AnyCommand::System(c),
                json,
            })
            .map_err(|e| ApiError::new("usage", &e));
    }
    if let Some(result) = view::parse(&full) {
        return result
            .map(|c| AnyCli {
                command: AnyCommand::View(c),
                json,
            })
            .map_err(|e| ApiError::new("usage", &e));
    }
    let setup = match head.as_slice() {
        [a, b, key] if a == "setup" && b == "fetch" => {
            Some(Ok(SetupCommand::Fetch { key: key.clone() }))
        }
        [a, ..] if a == "setup" => Some(Err("usage: flat3d-inject setup fetch <key>".to_string())),
        _ => None,
    };
    if let Some(result) = setup {
        return result
            .map(|c| AnyCli {
                command: AnyCommand::Setup(c),
                json,
            })
            .map_err(|e| ApiError::new("usage", &e));
    }
    if head.as_slice() == ["doctor"] {
        return Ok(AnyCli {
            command: AnyCommand::Doctor(DoctorCommand::Run),
            json,
        });
    }
    if head.first().is_some_and(|x| x == "doctor") {
        return Err(ApiError::new("usage", "usage: flat3d-inject doctor"));
    }
    head.extend(if sep < args.len() {
        let mut x = vec!["--".to_string()];
        x.extend(args[sep + 1..].iter().cloned());
        x
    } else {
        vec![]
    });
    parse(&head)
        .map(|c| AnyCli {
            command: AnyCommand::Engine(c.command),
            json: json || c.json,
        })
        .map_err(|e| ApiError::new("usage", &e))
}

pub fn ok_exit(cmd: &AnyCommand, data: &serde_json::Value) -> i32 {
    if matches!(cmd, AnyCommand::Doctor(DoctorCommand::Run))
        && data.get("ok") == Some(&serde_json::Value::Bool(false))
    {
        1
    } else {
        0
    }
}

fn dispatch(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    match cmd {
        AnyCommand::Engine(c @ (Command::List | Command::Status)) => engine::run(c, ctx),
        AnyCommand::Engine(c @ Command::Inject { .. }) => inject::run(c, ctx),
        AnyCommand::Engine(c @ Command::Undo { .. }) => undo::run(c, ctx),
        AnyCommand::System(c) => system::run(c, ctx),
        AnyCommand::View(c) => view::run(c, ctx),
        AnyCommand::Setup(SetupCommand::Fetch { key }) => {
            let report = setup_fetch::setup_fetch(key, ctx.paths, ctx.runner)?;
            serde_json::to_value(report)
                .map_err(|e| ApiError::new("command-failed", &e.to_string()))
        }
        AnyCommand::Doctor(c) => doctor::run(c, ctx),
    }
}

pub fn execute_with(args: &[String], ctx: &mut Ctx<'_>) -> Output {
    match parse_any(args) {
        Ok(parsed) => {
            let name = match &parsed.command {
                AnyCommand::Engine(c) => c.name(),
                _ => parsed.command.id().split_whitespace().next().unwrap_or(""),
            };
            let result = dispatch(&parsed.command, ctx);
            let hook = result
                .as_ref()
                .ok()
                .map(|data| ok_exit(&parsed.command, data));
            let mut out = render(name, result, parsed.json);
            if let Some(code) = hook {
                out.code = code;
            }
            out
        }
        Err(e) => render("", Err(e), json_before_separator(args)),
    }
}

pub fn execute(args: &[String]) -> Output {
    let parsed = match parse_any(args) {
        Ok(p) => p,
        Err(e) => return render("", Err(e), json_before_separator(args)),
    };
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let paths = match EnginePaths::from_env(&env, crate::sys::current_uid()) {
        Ok(p) => p,
        Err(e) => return render("", Err(e), parsed.json),
    };
    let mut runner = SystemRunner;
    let mut ctx = Ctx {
        paths: &paths,
        runner: &mut runner,
        json: parsed.json,
    };
    execute_with(args, &mut ctx)
}

pub fn run(args: &[String]) -> i32 {
    let out = execute(args);
    print!("{}", out.stdout);
    eprint!("{}", out.stderr);
    out.code
}
