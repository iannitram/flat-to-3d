//! Command-line grammar, [`COMMANDS`] metadata registry, dispatch pipeline, single-line JSON
//! [`Response`] renderer, and POSIX exit-code mapper for `flat3d-inject`.
//!
//! # Architectural Role & Wire Contract
//! `cli.rs` is the sole entry point used by terminal operators, CI verification harnesses, and the
//! Game Mode Decky Loader plugin (`decky/main.py`):
//! - **Argument parsing ([`parse_any`] / [`parse`])**: extracts `--json` **only before** any `--`
//!   end-of-options separator (`json_before_separator`) so `flat3d-inject run <appid> -- game --json`
//!   forwards `--json` untouched to the target game rather than treating it as a `flat3d-inject`
//!   flag.
//! - **Command registry ([`COMMANDS`])**: enumerates all 15 subcommands across five groups
//!   (`Engine`, `System`, `View`, `Setup`, `Doctor`) with their argument shapes, [`crate::api`]
//!   return types, and declared [`SideEffect`] profiles, audited against `docs/code-map.md` by
//!   `tools/docs/check.py`.
//! - **Output contract ([`render`])**:
//!   - With `--json`: prints **one single-line JSON [`Response`]** object (`\n`-terminated) on
//!     `stdout` and leaves `stderr` empty—even on parse or runtime errors—so `decky/main.py` can
//!     always `json.loads` `stdout` reliably.
//!   - Without `--json`: pretty-prints successful payloads as multi-line JSON on `stdout`, or
//!     prints `error: <message>\n` on `stderr`.
//! - **Exit codes ([`exit_code`] & [`ok_exit`])**:
//!   - `0`: command succeeded (and, for `doctor`, every [`crate::api::DoctorCheck`] passed).
//!   - `1`: operational runtime error (`not-found`, `bad-recipe`, `refused`, `command-failed`,
//!     `io`, `link-not-ready`), **or** `doctor` completed with `DoctorReport.ok == false`.
//!   - `2`: caller usage error (`usage`) or unimplemented roadmap work package (`not-built`).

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

/// Core `Engine`-group CLI subcommand parsed by [`parse`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Lists all installed Steam games joined with their `.recipe` readiness status.
    List,
    /// Stages or updates stereo route files/overrides for `appid` without launching the game.
    Inject {
        /// Target Steam application ID.
        appid: u32,
    },
    /// Reports live Xreal One Pro glasses connection and 2D/3D display mode.
    Status,
    /// Reverts all recorded stereo route file, directory, INI, and launch-option changes for
    /// `appid`.
    Undo {
        /// Target Steam application ID.
        appid: u32,
    },
}

impl Command {
    /// Returns the canonical command token echoed in [`Response::command`] (`"list"`, `"inject"`,
    /// `"status"`, or `"undo"`).
    pub fn name(&self) -> &'static str {
        match self {
            Command::List => "list",
            Command::Inject { .. } => "inject",
            Command::Status => "status",
            Command::Undo { .. } => "undo",
        }
    }
}

/// Parsed `Engine`-group command paired with its `--json` output mode flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cli {
    /// Selected core engine subcommand.
    pub command: Command,
    /// `true` when `--json` was supplied (enabling single-line [`Response`] output on stdout).
    pub json: bool,
}

/// Fallback usage synopsis returned when top-level `Engine`-group parsing fails to match a known
/// command.
pub const USAGE: &str =
    "usage: flat3d-inject list | inject <appid> | status | undo <appid> [--json]";

/// Usage synopsis returned when `inject` is given missing, extra, or non-`u32` arguments.
pub const INJECT_USAGE: &str = "usage: flat3d-inject inject <appid> [--json]";

/// Usage synopsis returned when `undo` is given missing, extra, or non-`u32` arguments.
pub const UNDO_USAGE: &str = "usage: flat3d-inject undo <appid> [--json]";

/// Parses `Engine`-group arguments (`list`, `status`, `inject <appid>`, `undo <appid>`, and
/// optional `--json` anywhere in `args`).
///
/// Returns `Err` containing [`INJECT_USAGE`], [`UNDO_USAGE`], or [`USAGE`] on invalid syntax so
/// [`parse_any`] wraps the message in `ApiError("usage", ...)` (exit code `2`).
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

/// Captured exit status and standard stream buffers produced by an in-process CLI execution
/// ([`execute`], [`execute_with`], or [`render`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// POSIX process exit code (`0`, `1`, or `2`).
    pub code: i32,
    /// Complete text to write to standard output (always ends with `'\n'` when non-empty).
    pub stdout: String,
    /// Complete text to write to standard error (always empty when `json == true`).
    pub stderr: String,
}

/// Maps an [`ApiError::code`] to its locked POSIX exit code: `2` for `"usage"` and `"not-built"`,
/// and `1` for all operational/runtime error codes.
pub fn exit_code(error: &ApiError) -> i32 {
    match error.code.as_str() {
        "usage" | "not-built" => 2,
        _ => 1,
    }
}

/// Formats a command's `Result<Value, ApiError>` into an [`Output`] according to the `--json` flag.
///
/// - When `json == true`: wraps `Ok(v)` in [`Response::success`] or `Err(e)` in
///   [`Response::failure`] and emits a single compact JSON line on `stdout` (`stderr` is `""`),
///   guaranteeing Decky's subprocess reader always receives valid JSON regardless of exit code.
/// - When `json == false`: pretty-prints `Ok(v)` to `stdout`, or writes `error: <message>\n` to
///   `stderr`.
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

/// Borrowed execution dependencies threaded through CLI command handlers (`paths`, subprocess
/// `runner` seam, and `json` mode flag).
///
/// Allows integration tests to invoke [`execute_with`] against isolated temp directories and a
/// [`crate::testing::FakeRunner`] without touching real `$HOME` or spawning OS processes.
pub struct Ctx<'a> {
    /// Resolved XDG, Steam, recipe, system, cache, and log directories.
    pub paths: &'a EnginePaths,
    /// Subprocess execution seam ([`SystemRunner`] in production, `FakeRunner` in tests).
    pub runner: &'a mut dyn CommandRunner,
    /// Whether `--json` output was requested before `--`.
    pub json: bool,
}

/// Top-level parsed CLI invocation covering all five command groups plus `--json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnyCli {
    /// Concrete subcommand across `Engine`, `System`, `View`, `Setup`, or `Doctor`.
    pub command: AnyCommand,
    /// `true` when `--json` appeared ahead of any `--` separator.
    pub json: bool,
}

/// Discriminated union of every subcommand family accepted by `flat3d-inject`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnyCommand {
    /// Core catalog/route commands (`list`, `inject`, `status`, `undo`).
    Engine(Command),
    /// Host install, per-game switch, and direct launch-wrapper commands (`install`, `uninstall`,
    /// `switch get|set`, `run`).
    System(system::SystemCommand),
    /// Shared face presentation queries and launch-option transformers (`rows`, `launch`,
    /// `collection`, `logs`).
    View(ViewCommand),
    /// Pinned external artifact download commands (`setup fetch`).
    Setup(SetupCommand),
    /// Read-only host readiness diagnostics (`doctor`).
    Doctor(DoctorCommand),
}

/// Subcommands belonging to the `View` group (`cli/view.rs`), primarily backing Decky's QAM panel
/// and CLI inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewCommand {
    /// `rows [--filter <status>|all]`: sorted, filtered [`crate::api::GameRow`] list.
    Rows {
        /// Readiness tier filter (`"all"` by default, or one of [`crate::status::STATUSES`]).
        filter: String,
    },
    /// `launch add|remove [--appid <appid>] --options <string>`: composes or strips `flat3d-run`
    /// in a Steam launch-option string (persisting a [`crate::launch_options::LaunchRecord`] on
    /// `add` when `appid` is supplied).
    Launch {
        /// `true` for `launch add`, `false` for `launch remove`.
        add: bool,
        /// Existing Steam launch-options string to transform.
        options: String,
        /// Optional Steam `appid` under which to record original options for clean `uninstall`.
        appid: Option<u32>,
    },
    /// `collection [--current <csv>]`: computes `"3D Ready"` Steam collection additions/removals.
    Collection {
        /// Optional comma-parsed list of app IDs currently inside Steam's `"3D Ready"` collection.
        current: Option<Vec<u32>>,
    },
    /// `logs [--limit <n>]`: reads up to `limit` newest merged lines from `run.log` and `runs/`.
    Logs {
        /// Maximum number of log lines (`> 0`, defaults to [`crate::face::logs::DEFAULT_LOG_LINES`]).
        limit: usize,
    },
}

/// Subcommands belonging to the `Setup` group (`cli/setup_fetch.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupCommand {
    /// `setup fetch <key>`: downloads, SHA-256-verifies, and unpacks `<key>` from `packaging/pins`
    /// into `~/.cache/flat3d/`.
    Fetch {
        /// Artifact key in `packaging/pins` (for example `"uevr"` or `"geo11"`).
        key: String,
    },
}

/// Subcommand marker for `flat3d-inject doctor` (`cli/doctor.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DoctorCommand {
    /// Runs all read-only host readiness checks and returns a [`crate::api::DoctorReport`].
    Run,
}

/// Declarative side-effect classification attached to each entry in [`COMMANDS`] for documentation
/// audits and safety introspection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideEffect {
    /// Reads local configuration/Steam/recipe files only; never mutates disk or spawns tools.
    ReadOnly,
    /// Read-only filesystem checks plus read-only diagnostic probes (e.g. `lspci` in `doctor`).
    Probes,
    /// Creates, updates, or deletes files in `~/.config/flat3d`, `~/.local/`, or game folders.
    WritesFiles,
    /// Invokes external commands via [`CommandRunner`] (or `exec`s the game process in `run`).
    RunsCommands,
}

/// Static specification of one CLI subcommand in [`COMMANDS`], mirroring the `## Commands` table in
/// `docs/code-map.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    /// Canonical command identifier (such as `"list"`, `"switch set"`, or `"setup fetch"`).
    pub id: &'static str,
    /// Functional command group (`"Engine"`, `"System"`, `"View"`, `"Setup"`, or `"Doctor"`).
    pub group: &'static str,
    /// Positional and flag synopsis following `id`.
    pub args: &'static str,
    /// Name of the [`crate::api`] payload type serialized in `Response.data` (empty for `run`).
    pub output: &'static str,
    /// Declared [`SideEffect`] slice for this command.
    pub effects: &'static [SideEffect],
}

/// Reusable [`SideEffect`] slice for pure [`SideEffect::ReadOnly`] commands.
const RO: &[SideEffect] = &[SideEffect::ReadOnly];

/// Reusable [`SideEffect`] slice for read-only hardware/OS [`SideEffect::Probes`] (`doctor`).
const PROBE: &[SideEffect] = &[SideEffect::Probes];

/// Reusable [`SideEffect`] slice for commands that only mutate local files ([`SideEffect::WritesFiles`]).
const WRITE: &[SideEffect] = &[SideEffect::WritesFiles];

/// Reusable [`SideEffect`] slice for commands that both write files and run external commands.
const WRUN: &[SideEffect] = &[SideEffect::WritesFiles, SideEffect::RunsCommands];

/// Authoritative metadata table of all 15 `flat3d-inject` commands, kept in lockstep with
/// `docs/code-map.md` and [`AnyCommand::id`].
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
    /// Returns the exact [`CommandSpec::id`] string from [`COMMANDS`] corresponding to this parsed
    /// command variant.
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

/// Checks whether `"--json"` appears in `args` strictly *before* the first `"--"` argument
/// separator so child-command flags after `"--"` (in `flat3d-inject run <appid> -- <cmd> --json`)
/// never accidentally enable JSON envelope mode on `flat3d-inject` itself.
fn json_before_separator(args: &[String]) -> bool {
    let sep = args.iter().position(|x| x == "--").unwrap_or(args.len());
    args[..sep].iter().any(|x| x == "--json")
}

/// Parses any full `flat3d-inject` argument slice (excluding `argv[0]`) into an [`AnyCli`].
///
/// Strips `--json` only from arguments preceding `"--"`, preserves everything after `"--"` verbatim
/// for `run <appid> -- <argv...>`, and routes through `System`, `View`, `Setup`, `Doctor`, and
/// finally `Engine` parsers, converting any syntax mismatch into `ApiError("usage", ...)`.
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

/// Post-success exit-code hook allowing `flat3d-inject doctor` to return POSIX exit status `1`
/// when `DoctorReport.ok == false` even though the command executed and rendered a `Response::success`
/// payload. All other successful commands exit `0`.
pub fn ok_exit(cmd: &AnyCommand, data: &serde_json::Value) -> i32 {
    if matches!(cmd, AnyCommand::Doctor(DoctorCommand::Run))
        && data.get("ok") == Some(&serde_json::Value::Bool(false))
    {
        1
    } else {
        0
    }
}

/// Routes a parsed [`AnyCommand`] to its submodule handler and returns the JSON-converted data
/// payload (prior to [`Response`] envelope wrapping in [`render`]).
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

/// Parses, dispatches, and renders `args` against a caller-provided [`Ctx`] (used directly by
/// hermetic integration tests and called by [`execute`]).
///
/// Note that [`Response::command`] uses the top-level command word (`"switch"` for `"switch get"`,
/// `"setup"` for `"setup fetch"`, `""` on parse errors) so envelope command tags stay concise and
/// backwards-compatible across sub-verbs.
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

/// Production in-memory entry point: parses `args` first (so `--help` / bad syntax returns exit `2`
/// even if `$HOME` is unset), snapshots host environment variables and UID into [`EnginePaths`],
/// wires [`SystemRunner`], and delegates to [`execute_with`].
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

/// Top-level CLI runner invoked by `main.rs`: executes `args`, flushes `stdout` and `stderr` to
/// the process streams, and returns the POSIX exit code.
pub fn run(args: &[String]) -> i32 {
    let out = execute(args);
    print!("{}", out.stdout);
    eprint!("{}", out.stderr);
    out.code
}
