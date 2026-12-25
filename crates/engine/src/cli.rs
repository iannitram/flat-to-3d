//! Table-driven command-line grammar, [`COMMANDS`] registry, dispatch pipeline, single-line JSON
//! [`Response`] renderer, and POSIX exit-code mapper for `flat3d-inject`.
//!
//! # Architectural Role & Wire Contract
//! `cli.rs` is the sole entry point used by terminal operators, CI verification harnesses, and the
//! Game Mode Decky Loader plugin (`decky/main.py`):
//! - **Single-table command registry ([`COMMANDS`])**: declares all 18 subcommands across seven
//!   groups (`Engine`, `System`, `Switch`, `Control`, `View`, `Setup`, `Doctor`) in one place. Every
//!   [`CommandSpec`] row pairs its documented metadata (`id`, `group`, `args`, `output`, `effects`,
//!   audited against `docs/code-map.md`) directly with its row parser ([`CommandSpec::parse`]) and
//!   row execution handler ([`CommandSpec::run`]), eliminating separate hand-written dispatch
//!   tables and pass-through wrapper files (A5 `#440`).
//! - **Argument parsing ([`parse_any`] / [`parse`])**: extracts `--json` **only before** any `--`
//!   end-of-options separator (`json_before_separator`) so `flat3d-inject run <appid> -- game --json`
//!   forwards `--json` untouched to the target game rather than treating it as a `flat3d-inject`
//!   flag, then scans [`COMMANDS`] in order until a row claims the invocation.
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
pub mod system;
pub mod view;

use crate::api::{ApiError, Response, StatusReport, SwitchState};
use crate::exec::{CommandRunner, SystemRunner};
use crate::paths::EnginePaths;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;

/// Core `Engine`-group CLI subcommand parsed by [`parse`] and [`COMMANDS`].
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

/// Fallback usage synopsis returned when top-level parsing fails to match a known command.
pub const USAGE: &str =
    "usage: flat3d-inject list | inject <appid> | status | undo <appid> [--json]";

/// Usage synopsis returned when `inject` is given missing, extra, or non-`u32` arguments.
pub const INJECT_USAGE: &str = "usage: flat3d-inject inject <appid> [--json]";

/// Usage synopsis returned when `undo` is given missing, extra, or non-`u32` arguments.
pub const UNDO_USAGE: &str = "usage: flat3d-inject undo <appid> [--json]";

/// Usage synopsis returned when `switch get` is given missing, extra, or non-`u32` arguments.
const SWITCH_GET_USAGE: &str = "usage: flat3d-inject switch get <appid>";

/// Usage synopsis returned when `switch set` is given missing, extra, non-`u32`, or non-`on|off`
/// arguments.
const SWITCH_SET_USAGE: &str = "usage: flat3d-inject switch set <appid> on|off";

/// Usage synopsis returned when `switch` is given an unknown or missing sub-verb.
const SWITCH_USAGE: &str = "usage: flat3d-inject switch get <appid> | switch set <appid> on|off";

/// Usage synopsis returned when `setup` is given an unknown sub-verb or missing `<key>`.
const SETUP_FETCH_USAGE: &str = "usage: flat3d-inject setup fetch <key>";

/// Usage synopsis returned when `control get` is given missing, extra, or unparseable arguments.
const CONTROL_GET_USAGE: &str = "usage: flat3d-inject control get <game>";

/// Usage synopsis returned when `control set` is given missing or invalid arguments.
const CONTROL_SET_USAGE: &str =
    "usage: flat3d-inject control set <game> [--depth <n>] [--stereo-3d on|off] [--sbs on|off]";

/// Usage synopsis returned when `control` is given an unknown or missing sub-verb.
const CONTROL_USAGE: &str = "usage: flat3d-inject control get <game> | control set <game> [--depth <n>] [--stereo-3d on|off] [--sbs on|off]";

/// Usage synopsis returned when `glasses mode` is given missing or invalid arguments.
const GLASSES_MODE_USAGE: &str = "usage: flat3d-inject glasses mode 2d|3d";

/// Parses `Engine`-group arguments (`list`, `status`, `inject <appid>`, `undo <appid>`, and
/// optional `--json` anywhere in `args`) by delegating directly to the `Engine` rows in
/// [`COMMANDS`].
///
/// Returns `Err` containing [`INJECT_USAGE`], [`UNDO_USAGE`], or [`USAGE`] on invalid syntax.
pub fn parse(args: &[String]) -> Result<Cli, String> {
    let json = args.iter().any(|a| a == "--json");
    let words: Vec<String> = args
        .iter()
        .filter(|a| a.as_str() != "--json")
        .cloned()
        .collect();
    for spec in COMMANDS.iter().filter(|spec| spec.group == "Engine") {
        if let Some(result) = (spec.parse)(&words) {
            return match result {
                Ok(AnyCommand::Engine(command)) => Ok(Cli { command, json }),
                Ok(other) => unreachable!("Engine row parsed non-Engine variant {other:?}"),
                Err(msg) => Err(msg),
            };
        }
    }
    Err(USAGE.to_string())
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
/// Allows integration tests to invoke [`execute_with`] and [`dispatch`] against isolated temp
/// directories and a [`crate::testing::FakeRunner`] without touching real `$HOME` or spawning OS
/// processes.
pub struct Ctx<'a> {
    /// Resolved XDG, Steam, recipe, system, cache, and log directories.
    pub paths: &'a EnginePaths,
    /// Subprocess execution seam ([`SystemRunner`] in production, `FakeRunner` in tests).
    pub runner: &'a mut dyn CommandRunner,
    /// Whether `--json` output was requested before `--`.
    pub json: bool,
}

/// Top-level parsed CLI invocation covering all command groups plus `--json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnyCli {
    /// Concrete subcommand across `Engine`, `System`, `Switch`, `View`, `Setup`, or `Doctor`.
    pub command: AnyCommand,
    /// `true` when `--json` appeared ahead of any `--` separator.
    pub json: bool,
}

/// Per-game 3D opt-out switch subcommands (`switch get` and `switch set`) backed by
/// [`crate::switches`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchCommand {
    /// `switch get <appid>`: reads whether 3D mode is enabled for `appid` (defaults to `true`).
    Get {
        /// Target Steam application ID.
        appid: u32,
    },
    /// `switch set <appid> on|off`: persists the per-game 3D switch in
    /// `~/.config/flat3d/settings`.
    Set {
        /// Target Steam application ID.
        appid: u32,
        /// Desired switch state (`true` removes from `off` set, `false` records `game-off`).
        on: bool,
    },
}

/// Per-game live 3D control commands (`control get` and `control set`) backed by
/// [`crate::live_control`] (`SPEC.md` M41, ruling 79).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlCommand {
    /// `control get <game>`: reads `game`'s live control record (depth, `stereo_3d`, `sbs`, counter).
    Get {
        /// Store-qualified target game key.
        key: crate::recipes::StoreKey,
    },
    /// `control set <game> [--depth <n>] [--stereo-3d on|off] [--sbs on|off]`: updates `game`'s live
    /// control record and bumps its change counter.
    Set {
        /// Store-qualified target game key.
        key: crate::recipes::StoreKey,
        /// New depth slider value (`None` leaves the current depth unchanged).
        depth: Option<u32>,
        /// New in-game 3D switch state (`None` leaves it unchanged).
        stereo_3d: Option<bool>,
        /// New in-game SBS switch state (`None` leaves it unchanged).
        sbs: Option<bool>,
    },
}

/// Xreal One Pro USB display-mode subcommands (`glasses mode 2d|3d`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlassesCommand {
    /// `glasses mode 2d|3d`: switches connected Xreal glasses between Normal 2D (`1920x1080`) and
    /// Full-SBS 3D (`3840x1080`) over USB (`169.254.2.1:52999`).
    Mode {
        /// `true` for Full-SBS 3D (`3840x1080`), `false` for Normal 2D (`1920x1080`).
        stereo_3d: bool,
    },
}

/// Discriminated union of every subcommand family accepted by `flat3d-inject`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnyCommand {
    /// Core catalog/route commands (`list`, `inject`, `status`, `undo`).
    Engine(Command),
    /// Host installation and direct launch-wrapper commands (`install`, `uninstall`, `run`).
    System(system::SystemCommand),
    /// Per-game 3D opt-out switch commands (`switch get`, `switch set`).
    Switch(SwitchCommand),
    /// Per-game live 3D control commands (`control get`, `control set`).
    Control(ControlCommand),
    /// Xreal glasses display-mode control (`glasses mode`).
    Glasses(GlassesCommand),
    /// Shared face presentation queries and launch-option transformers (`rows`, `launch`,
    /// `collection`, `logs`, `xray`).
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
    /// in a Steam launch-option string (persisting a [`crate::undo::JournalEntry::LaunchOptions`]
    /// journal entry on `add` when `appid` is supplied).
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
    /// `xray [path] [--appid <appid>] [--ceiling-deg <deg>]`: analyzes a Full-SBS screenshot for
    /// stereo comfort disparity, HUD alignment, eye order, and recommended safe max depth.
    Xray {
        /// Optional explicit screenshot path (`None` auto-discovers the newest Steam screenshot).
        path: Option<String>,
        /// Optional Steam application ID to filter discovery and enrich `recommended_depth`.
        appid: Option<u32>,
        /// Optional comfort ceiling in millidegrees (`(0, 10_000]`; `None` uses `DEFAULT_CEILING_DEG`).
        ceiling_millideg: Option<u32>,
    },
}

/// Subcommands belonging to the `Setup` group ([`crate::injectors::fetch::setup_fetch`]).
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

/// Row-level argument parser function pointer stored on each [`CommandSpec`] in [`COMMANDS`].
///
/// Receives the `--json`-stripped argument slice (preserving `"--"` and trailing words for `run`)
/// and returns:
/// - `Some(Ok(cmd))` when this row owns the invocation and its arguments are valid;
/// - `Some(Err(usage_line))` when this row owns the command prefix but its arguments are malformed;
/// - `None` when the invocation targets a different row.
pub type CommandParser = fn(&[String]) -> Option<Result<AnyCommand, String>>;

/// Row-level execution handler function pointer stored on each [`CommandSpec`] in [`COMMANDS`].
///
/// Invoked directly by [`dispatch`] / [`execute_with`] on the matched [`CommandSpec`] row to run
/// the command and serialize its payload into a `serde_json::Value`.
pub type CommandHandler = fn(&AnyCommand, &mut Ctx<'_>) -> Result<Value, ApiError>;

/// Static specification of one CLI subcommand in [`COMMANDS`], coupling its documented contract
/// metadata (`id`, `group`, `args`, `output`, `effects` in `docs/code-map.md`) directly with its
/// argument [`CommandSpec::parse`] function and execution [`CommandSpec::run`] handler.
#[derive(Clone, Copy)]
pub struct CommandSpec {
    /// Canonical command identifier (such as `"list"`, `"switch set"`, or `"setup fetch"`).
    pub id: &'static str,
    /// Functional command group (`"Engine"`, `"System"`, `"Switch"`, `"View"`, `"Setup"`, or
    /// `"Doctor"`).
    pub group: &'static str,
    /// Positional and flag synopsis following `id`.
    pub args: &'static str,
    /// Name of the [`crate::api`] payload type serialized in `Response.data` (empty for `run`).
    pub output: &'static str,
    /// Declared [`SideEffect`] slice for this command.
    pub effects: &'static [SideEffect],
    /// Row-specific parser invoked by [`parse_any`] and [`parse`] when scanning [`COMMANDS`].
    pub parse: CommandParser,
    /// Row-specific execution handler invoked by [`dispatch`] and [`execute_with`].
    pub run: CommandHandler,
}

impl fmt::Debug for CommandSpec {
    /// Formats the declarative metadata fields of this [`CommandSpec`] (omitting raw `fn` addresses
    /// for deterministic debug output).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CommandSpec")
            .field("id", &self.id)
            .field("group", &self.group)
            .field("args", &self.args)
            .field("output", &self.output)
            .field("effects", &self.effects)
            .finish()
    }
}

impl PartialEq for CommandSpec {
    /// Compares declarative command metadata (`id`, `group`, `args`, `output`, `effects`) without
    /// comparing raw function pointer addresses across codegen units.
    fn eq(&self, other: &Self) -> bool {
        (self.id, self.group, self.args, self.output, self.effects)
            == (
                other.id,
                other.group,
                other.args,
                other.output,
                other.effects,
            )
    }
}

impl Eq for CommandSpec {}

/// Reusable [`SideEffect`] slice for pure [`SideEffect::ReadOnly`] commands.
const RO: &[SideEffect] = &[SideEffect::ReadOnly];

/// Reusable [`SideEffect`] slice for read-only hardware/OS [`SideEffect::Probes`] (`doctor`).
const PROBE: &[SideEffect] = &[SideEffect::Probes];

/// Reusable [`SideEffect`] slice for commands that only mutate local files ([`SideEffect::WritesFiles`]).
const WRITE: &[SideEffect] = &[SideEffect::WritesFiles];

/// Reusable [`SideEffect`] slice for commands that both write files and run external commands.
const WRUN: &[SideEffect] = &[SideEffect::WritesFiles, SideEffect::RunsCommands];

/// Authoritative table of all 18 `flat3d-inject` commands driving both argument parsing
/// ([`parse_any`], [`parse`]) and execution dispatch ([`dispatch`], [`execute_with`]), kept in
/// lockstep with `docs/code-map.md`.
pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "list",
        group: "Engine",
        args: "",
        output: "Game (array)",
        effects: RO,
        parse: parse_list,
        run: run_list,
    },
    CommandSpec {
        id: "inject",
        group: "Engine",
        args: "<appid>",
        output: "InjectResult",
        effects: WRUN,
        parse: parse_inject,
        run: run_inject,
    },
    CommandSpec {
        id: "status",
        group: "Engine",
        args: "",
        output: "StatusReport",
        effects: RO,
        parse: parse_status,
        run: run_status,
    },
    CommandSpec {
        id: "undo",
        group: "Engine",
        args: "<appid>",
        output: "UndoResult",
        effects: WRITE,
        parse: parse_undo,
        run: run_undo,
    },
    CommandSpec {
        id: "install",
        group: "System",
        args: "",
        output: "InstallReport",
        effects: WRUN,
        parse: system::parse_install,
        run: system::run_install,
    },
    CommandSpec {
        id: "uninstall",
        group: "System",
        args: "",
        output: "InstallReport",
        effects: WRUN,
        parse: system::parse_uninstall,
        run: system::run_uninstall,
    },
    CommandSpec {
        id: "switch get",
        group: "Switch",
        args: "<appid>",
        output: "SwitchState",
        effects: RO,
        parse: parse_switch_get,
        run: run_switch_get,
    },
    CommandSpec {
        id: "switch set",
        group: "Switch",
        args: "<appid> on|off",
        output: "SwitchState",
        effects: WRITE,
        parse: parse_switch_set,
        run: run_switch_set,
    },
    CommandSpec {
        id: "control get",
        group: "Control",
        args: "<game>",
        output: "LiveControlState",
        effects: RO,
        parse: parse_control_get,
        run: run_control_get,
    },
    CommandSpec {
        id: "control set",
        group: "Control",
        args: "<game> [--depth <n>] [--stereo-3d on|off] [--sbs on|off]",
        output: "LiveControlState",
        effects: WRITE,
        parse: parse_control_set,
        run: run_control_set,
    },
    CommandSpec {
        id: "glasses mode",
        group: "Glasses",
        args: "2d|3d",
        output: "StatusReport",
        effects: WRITE,
        parse: parse_glasses_mode,
        run: run_glasses_mode,
    },
    CommandSpec {
        id: "run",
        group: "System",
        args: "<appid> -- <command...>",
        output: "",
        effects: WRUN,
        parse: system::parse_run,
        run: system::run_exec,
    },
    CommandSpec {
        id: "rows",
        group: "View",
        args: "[--filter <status>|all]",
        output: "GameRow (array)",
        effects: RO,
        parse: view::parse_rows,
        run: view::run_rows,
    },
    CommandSpec {
        id: "launch",
        group: "View",
        args: "add|remove [--appid <appid>] --options <options>",
        output: "LaunchText",
        effects: WRITE,
        parse: view::parse_launch,
        run: view::run_launch,
    },
    CommandSpec {
        id: "collection",
        group: "View",
        args: "[--current <appids>]",
        output: "CollectionPlan",
        effects: RO,
        parse: view::parse_collection,
        run: view::run_collection,
    },
    CommandSpec {
        id: "logs",
        group: "View",
        args: "[--limit <n>]",
        output: "LogLines",
        effects: RO,
        parse: view::parse_logs,
        run: view::run_logs,
    },
    CommandSpec {
        id: "xray",
        group: "View",
        args: "[path] [--appid <appid>] [--ceiling-deg <deg>]",
        output: "XrayReport",
        effects: RO,
        parse: view::parse_xray,
        run: view::run_xray,
    },
    CommandSpec {
        id: "setup fetch",
        group: "Setup",
        args: "<key>",
        output: "SetupReport",
        effects: WRUN,
        parse: parse_setup_fetch,
        run: run_setup_fetch,
    },
    CommandSpec {
        id: "doctor",
        group: "Doctor",
        args: "",
        output: "DoctorReport",
        effects: PROBE,
        parse: doctor::parse,
        run: doctor::run_command,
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
                system::SystemCommand::Run { .. } => "run",
            },
            Self::Switch(c) => match c {
                SwitchCommand::Get { .. } => "switch get",
                SwitchCommand::Set { .. } => "switch set",
            },
            Self::Control(c) => match c {
                ControlCommand::Get { .. } => "control get",
                ControlCommand::Set { .. } => "control set",
            },
            Self::Glasses(c) => match c {
                GlassesCommand::Mode { .. } => "glasses mode",
            },
            Self::View(c) => match c {
                ViewCommand::Rows { .. } => "rows",
                ViewCommand::Launch { .. } => "launch",
                ViewCommand::Collection { .. } => "collection",
                ViewCommand::Logs { .. } => "logs",
                ViewCommand::Xray { .. } => "xray",
            },
            Self::Setup(c) => match c {
                SetupCommand::Fetch { .. } => "setup fetch",
            },
            Self::Doctor(_) => "doctor",
        }
    }
}

/// Row parser for `flat3d-inject list`.
fn parse_list(args: &[String]) -> Option<Result<AnyCommand, String>> {
    match args.first().map(String::as_str) {
        Some("list") if args.len() == 1 => Some(Ok(AnyCommand::Engine(Command::List))),
        Some("list") => Some(Err(USAGE.to_string())),
        _ => None,
    }
}

/// Row parser for `flat3d-inject inject <appid>`.
fn parse_inject(args: &[String]) -> Option<Result<AnyCommand, String>> {
    match args {
        [verb, appid] if verb == "inject" => Some(
            appid
                .parse::<u32>()
                .map(|appid| AnyCommand::Engine(Command::Inject { appid }))
                .map_err(|_| INJECT_USAGE.to_string()),
        ),
        [verb, ..] if verb == "inject" => Some(Err(INJECT_USAGE.to_string())),
        _ => None,
    }
}

/// Row parser for `flat3d-inject status`.
fn parse_status(args: &[String]) -> Option<Result<AnyCommand, String>> {
    match args.first().map(String::as_str) {
        Some("status") if args.len() == 1 => Some(Ok(AnyCommand::Engine(Command::Status))),
        Some("status") => Some(Err(USAGE.to_string())),
        _ => None,
    }
}

/// Row parser for `flat3d-inject undo <appid>`.
fn parse_undo(args: &[String]) -> Option<Result<AnyCommand, String>> {
    match args {
        [verb, appid] if verb == "undo" => Some(
            appid
                .parse::<u32>()
                .map(|appid| AnyCommand::Engine(Command::Undo { appid }))
                .map_err(|_| UNDO_USAGE.to_string()),
        ),
        [verb, ..] if verb == "undo" => Some(Err(UNDO_USAGE.to_string())),
        _ => None,
    }
}

/// Row parser for `flat3d-inject switch get <appid>`.
fn parse_switch_get(args: &[String]) -> Option<Result<AnyCommand, String>> {
    match args {
        [head, verb, appid] if head == "switch" && verb == "get" => Some(
            appid
                .parse::<u32>()
                .map(|appid| AnyCommand::Switch(SwitchCommand::Get { appid }))
                .map_err(|_| SWITCH_GET_USAGE.to_string()),
        ),
        [head, verb, ..] if head == "switch" && verb == "get" => {
            Some(Err(SWITCH_GET_USAGE.to_string()))
        }
        _ => None,
    }
}

/// Row parser for `flat3d-inject switch set <appid> on|off` (also reporting [`SWITCH_USAGE`] when
/// `"switch"` is invoked with an unknown or missing sub-verb).
fn parse_switch_set(args: &[String]) -> Option<Result<AnyCommand, String>> {
    match args {
        [head, verb, ..] if head == "switch" && verb == "get" => None,
        [head, verb, appid, state] if head == "switch" && verb == "set" => {
            let on = match state.as_str() {
                "on" => Some(true),
                "off" => Some(false),
                _ => None,
            };
            match (appid.parse::<u32>().ok(), on) {
                (Some(appid), Some(on)) => {
                    Some(Ok(AnyCommand::Switch(SwitchCommand::Set { appid, on })))
                }
                _ => Some(Err(SWITCH_SET_USAGE.to_string())),
            }
        }
        [head, verb, ..] if head == "switch" && verb == "set" => {
            Some(Err(SWITCH_SET_USAGE.to_string()))
        }
        [head, ..] if head == "switch" => Some(Err(SWITCH_USAGE.to_string())),
        _ => None,
    }
}

/// Parses a `<game>` argument into a [`crate::recipes::StoreKey`]: a bare number is a Steam appid
/// (`StoreKey::Steam`), while `store:id` (`steam:2651280`, `epic:AlanWake2`) is parsed as-is.
fn parse_game_key(text: &str) -> Option<crate::recipes::StoreKey> {
    if text.contains(':') {
        text.parse::<crate::recipes::StoreKey>().ok()
    } else {
        text.parse::<u32>()
            .ok()
            .map(crate::recipes::StoreKey::Steam)
    }
}

/// Parses an `on` / `off` control flag.
fn parse_on_off(text: &str) -> Option<bool> {
    match text {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// Row parser for `flat3d-inject control get <game>`.
fn parse_control_get(args: &[String]) -> Option<Result<AnyCommand, String>> {
    match args {
        [head, verb, game] if head == "control" && verb == "get" => Some(
            parse_game_key(game)
                .map(|key| AnyCommand::Control(ControlCommand::Get { key }))
                .ok_or_else(|| CONTROL_GET_USAGE.to_string()),
        ),
        [head, verb, ..] if head == "control" && verb == "get" => {
            Some(Err(CONTROL_GET_USAGE.to_string()))
        }
        _ => None,
    }
}

/// Row parser for `flat3d-inject control set <game> [--depth <n>] [--stereo-3d on|off]
/// [--sbs on|off]` (also reporting [`CONTROL_USAGE`] when `"control"` is invoked with an unknown or
/// missing sub-verb).
fn parse_control_set(args: &[String]) -> Option<Result<AnyCommand, String>> {
    match args {
        [head, verb, ..] if head == "control" && verb == "get" => None,
        [head, verb, game, rest @ ..] if head == "control" && verb == "set" => {
            let Some(key) = parse_game_key(game) else {
                return Some(Err(CONTROL_SET_USAGE.to_string()));
            };
            let (mut depth, mut stereo_3d, mut sbs) = (None, None, None);
            let mut index = 0;
            while index < rest.len() {
                let (flag, value) = (rest[index].as_str(), rest.get(index + 1));
                let parsed = match (flag, value) {
                    ("--depth", Some(value)) => value.parse::<u32>().ok().map(|n| depth = Some(n)),
                    ("--stereo-3d", Some(value)) => {
                        parse_on_off(value).map(|on| stereo_3d = Some(on))
                    }
                    ("--sbs", Some(value)) => parse_on_off(value).map(|on| sbs = Some(on)),
                    _ => None,
                };
                if parsed.is_none() {
                    return Some(Err(CONTROL_SET_USAGE.to_string()));
                }
                index += 2;
            }
            if depth.is_none() && stereo_3d.is_none() && sbs.is_none() {
                return Some(Err(CONTROL_SET_USAGE.to_string()));
            }
            Some(Ok(AnyCommand::Control(ControlCommand::Set {
                key,
                depth,
                stereo_3d,
                sbs,
            })))
        }
        [head, verb, ..] if head == "control" && verb == "set" => {
            Some(Err(CONTROL_SET_USAGE.to_string()))
        }
        [head, ..] if head == "control" => Some(Err(CONTROL_USAGE.to_string())),
        _ => None,
    }
}

/// Row parser for `flat3d-inject glasses mode 2d|3d`.
fn parse_glasses_mode(args: &[String]) -> Option<Result<AnyCommand, String>> {
    match args {
        [head, verb, mode] if head == "glasses" && verb == "mode" => match mode.as_str() {
            "2d" => Some(Ok(AnyCommand::Glasses(GlassesCommand::Mode {
                stereo_3d: false,
            }))),
            "3d" => Some(Ok(AnyCommand::Glasses(GlassesCommand::Mode {
                stereo_3d: true,
            }))),
            _ => Some(Err(GLASSES_MODE_USAGE.to_string())),
        },
        [head, ..] if head == "glasses" => Some(Err(GLASSES_MODE_USAGE.to_string())),
        _ => None,
    }
}

/// Row parser for `flat3d-inject setup fetch <key>`.
fn parse_setup_fetch(args: &[String]) -> Option<Result<AnyCommand, String>> {
    match args {
        [head, verb, key] if head == "setup" && verb == "fetch" && key != "--" => {
            Some(Ok(AnyCommand::Setup(SetupCommand::Fetch {
                key: key.clone(),
            })))
        }
        [head, ..] if head == "setup" => Some(Err(SETUP_FETCH_USAGE.to_string())),
        _ => None,
    }
}

/// Row execution handler for `flat3d-inject list`: loads the joined Steam + recipe catalog for
/// `ctx.paths` via [`crate::catalog::catalog`].
fn run_list(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<Value, ApiError> {
    if !matches!(cmd, AnyCommand::Engine(Command::List)) {
        return Err(ApiError::new("usage", USAGE));
    }
    let games = crate::catalog::catalog(ctx.paths)?.games;
    serde_json::to_value(games).map_err(|e| ApiError::new("command-failed", &e.to_string()))
}

/// Row execution handler for `flat3d-inject inject <appid>`: manually stages stereo route files via
/// [`crate::injectors::inject`].
fn run_inject(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<Value, ApiError> {
    let AnyCommand::Engine(Command::Inject { appid }) = cmd else {
        return Err(ApiError::new("usage", INJECT_USAGE));
    };
    let result = crate::injectors::inject(ctx.paths, *appid, ctx.runner)?;
    serde_json::to_value(result).map_err(|e| ApiError::new("io", &e.to_string()))
}

/// Row execution handler for `flat3d-inject status`: probes DRM connector sysfs state against
/// `.display` profiles via [`crate::glasses::detect_in_paths`].
fn run_status(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<Value, ApiError> {
    if !matches!(cmd, AnyCommand::Engine(Command::Status)) {
        return Err(ApiError::new("usage", USAGE));
    }
    let report: StatusReport = crate::glasses::detect_in_paths(ctx.paths)
        .map_err(|e| ApiError::new("io", &e.to_string()))?
        .to_status_report();
    serde_json::to_value(report).map_err(|e| ApiError::new("command-failed", &e.to_string()))
}

/// Row execution handler for `flat3d-inject undo <appid>`: reverses every journaled stereo route
/// change for `appid` via [`crate::undo::undo_game`].
fn run_undo(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<Value, ApiError> {
    let AnyCommand::Engine(Command::Undo { appid }) = cmd else {
        return Err(ApiError::new("usage", UNDO_USAGE));
    };
    let result = crate::undo::undo_game(&ctx.paths.data, *appid)?;
    serde_json::to_value(result).map_err(|e| ApiError::new("command-failed", &e.to_string()))
}

/// Row execution handler for `flat3d-inject switch get <appid>`: reads per-game switch state from
/// `~/.config/flat3d/settings` via [`crate::switches::read_settings`].
fn run_switch_get(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<Value, ApiError> {
    let AnyCommand::Switch(SwitchCommand::Get { appid }) = cmd else {
        return Err(ApiError::new("usage", SWITCH_GET_USAGE));
    };
    let settings = crate::switches::read_settings(&ctx.paths.settings())
        .map_err(|e| ApiError::new("io", &e))?;
    let status = crate::recipes::find_recipe(
        &ctx.paths.recipe_dirs,
        &crate::recipes::StoreKey::Steam(*appid),
    )
    .ok()
    .flatten()
    .and_then(|(_, text)| crate::recipes::parse_recipe(*appid, &text).ok())
    .map(|r| r.status);
    serde_json::to_value(SwitchState {
        appid: *appid,
        on: settings.game_on_for_status(*appid, status.as_deref()),
    })
    .map_err(|e| ApiError::new("command-failed", &e.to_string()))
}

/// Row execution handler for `flat3d-inject switch set <appid> on|off`: atomically updates
/// `~/.config/flat3d/settings`, syncs live control, and stages/unstages route files when idle.
fn run_switch_set(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<Value, ApiError> {
    let AnyCommand::Switch(SwitchCommand::Set { appid, on }) = cmd else {
        return Err(ApiError::new("usage", SWITCH_SET_USAGE));
    };
    let state = crate::injectors::set_game_switch(ctx.paths, ctx.runner, *appid, *on, false)?;
    serde_json::to_value(state).map_err(|e| ApiError::new("command-failed", &e.to_string()))
}

/// Row execution handler for `flat3d-inject control get <game>`: reads `game`'s live control record
/// via [`crate::live_control::state`].
fn run_control_get(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<Value, ApiError> {
    let AnyCommand::Control(ControlCommand::Get { key }) = cmd else {
        return Err(ApiError::new("usage", CONTROL_GET_USAGE));
    };
    let state = crate::live_control::state(ctx.paths, key)?;
    serde_json::to_value(state).map_err(|e| ApiError::new("command-failed", &e.to_string()))
}

/// Row execution handler for `flat3d-inject control set <game> ...`: updates `game`'s live control
/// record and bumps its change counter via [`crate::live_control::set`].
fn run_control_set(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<Value, ApiError> {
    let AnyCommand::Control(ControlCommand::Set {
        key,
        depth,
        stereo_3d,
        sbs,
    }) = cmd
    else {
        return Err(ApiError::new("usage", CONTROL_SET_USAGE));
    };
    let state = crate::live_control::set(ctx.paths, key, *depth, *stereo_3d, *sbs)?;
    serde_json::to_value(state).map_err(|e| ApiError::new("command-failed", &e.to_string()))
}

/// Row execution handler for `flat3d-inject glasses mode 2d|3d`: switches connected Xreal glasses
/// over USB (`169.254.2.1:52999`) and polls DRM sysfs until the connector mode settles.
fn run_glasses_mode(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<Value, ApiError> {
    let AnyCommand::Glasses(GlassesCommand::Mode { stereo_3d }) = cmd else {
        return Err(ApiError::new("usage", GLASSES_MODE_USAGE));
    };
    let target = if *stereo_3d {
        crate::xreal_host::XrealDisplayMode::Stereo3d
    } else {
        crate::xreal_host::XrealDisplayMode::Normal2d
    };
    let report = crate::xreal_host::switch_and_wait_drm_for_paths(
        ctx.paths,
        target,
        std::time::Duration::from_secs(5),
    )?;
    serde_json::to_value(report).map_err(|e| ApiError::new("command-failed", &e.to_string()))
}

/// Row execution handler for `flat3d-inject setup fetch <key>`: pre-fetches and SHA-256-verifies
/// `<key>` from `packaging/pins` via [`crate::injectors::fetch::setup_fetch`].
fn run_setup_fetch(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<Value, ApiError> {
    let AnyCommand::Setup(SetupCommand::Fetch { key }) = cmd else {
        return Err(ApiError::new("usage", SETUP_FETCH_USAGE));
    };
    let report = crate::injectors::fetch::setup_fetch(key, ctx.paths, ctx.runner)?;
    serde_json::to_value(report).map_err(|e| ApiError::new("command-failed", &e.to_string()))
}

/// Checks whether `"--json"` appears in `args` strictly *before* the first `"--"` argument
/// separator so child-command flags after `"--"` (in `flat3d-inject run <appid> -- <cmd> --json`)
/// never accidentally enable JSON envelope mode on `flat3d-inject` itself.
fn json_before_separator(args: &[String]) -> bool {
    let sep = args.iter().position(|x| x == "--").unwrap_or(args.len());
    args[..sep].iter().any(|x| x == "--json")
}

/// Looks up the [`CommandSpec`] row in [`COMMANDS`] matching `id`.
pub fn find_command(id: &str) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|spec| spec.id == id)
}

/// Scans [`COMMANDS`] in registry order after stripping `--json` ahead of any `"--"` separator,
/// returning both the matched [`CommandSpec`] row and the parsed [`AnyCli`].
fn parse_matched(args: &[String]) -> Result<(&'static CommandSpec, AnyCli), ApiError> {
    let sep = args.iter().position(|x| x == "--").unwrap_or(args.len());
    let json = json_before_separator(args);
    let mut cleaned: Vec<String> = args[..sep]
        .iter()
        .filter(|x| x.as_str() != "--json")
        .cloned()
        .collect();
    if sep < args.len() {
        cleaned.push("--".into());
        cleaned.extend(args[sep + 1..].iter().cloned());
    }
    for spec in COMMANDS {
        if let Some(result) = (spec.parse)(&cleaned) {
            return result
                .map(|command| (spec, AnyCli { command, json }))
                .map_err(|e| ApiError::new("usage", &e));
        }
    }
    Err(ApiError::new("usage", USAGE))
}

/// Parses any full `flat3d-inject` argument slice (excluding `argv[0]`) into an [`AnyCli`] by
/// iterating directly over [`COMMANDS`].
///
/// Strips `--json` only from arguments preceding `"--"`, preserves everything after `"--"` verbatim
/// for `run <appid> -- <argv...>`, and converts any syntax mismatch into `ApiError("usage", ...)`.
pub fn parse_any(args: &[String]) -> Result<AnyCli, ApiError> {
    parse_matched(args).map(|(_, cli)| cli)
}

/// Post-success exit-code hook allowing `flat3d-inject doctor` to return POSIX exit status `1`
/// when `DoctorReport.ok == false` even though the command executed and rendered a
/// `Response::success` payload. All other successful commands exit `0`.
pub fn ok_exit(cmd: &AnyCommand, data: &Value) -> i32 {
    if matches!(cmd, AnyCommand::Doctor(DoctorCommand::Run))
        && data.get("ok") == Some(&Value::Bool(false))
    {
        1
    } else {
        0
    }
}

/// Dispatches a parsed [`AnyCommand`] directly through its [`CommandSpec::run`] handler in
/// [`COMMANDS`] without a separate hand-written command match table.
pub fn dispatch(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<Value, ApiError> {
    let spec = find_command(cmd.id()).ok_or_else(|| {
        ApiError::new(
            "command-failed",
            &format!("unregistered command {}", cmd.id()),
        )
    })?;
    (spec.run)(cmd, ctx)
}

/// Parses, dispatches via the matched [`CommandSpec::run`] pointer, and renders `args` against a
/// caller-provided [`Ctx`] (used directly by hermetic integration tests and called by [`execute`]).
///
/// Note that [`Response::command`] uses the top-level command word (`"switch"` for `"switch get"` /
/// `"switch set"`, `"setup"` for `"setup fetch"`, `""` on parse errors) so envelope command tags
/// stay concise and backwards-compatible across sub-verbs.
pub fn execute_with(args: &[String], ctx: &mut Ctx<'_>) -> Output {
    match parse_matched(args) {
        Ok((spec, parsed)) => {
            let name = spec.id.split_whitespace().next().unwrap_or("");
            let result = (spec.run)(&parsed.command, ctx);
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
