//! Single I/O boundary for `flat3d-app`: resolves paths, invokes `flat3d-inject --json` on worker
//! threads, parses single-line JSON envelopes, and reads recent log lines.
//!
//! # Why All Side Effects Live Here
//!
//! `tools/check.sh` (`step_app_io`) and `crates/app/tests/app_wiring.rs` forbid `std::fs`,
//! `std::process`, `std::net`, `std::thread`, and `Command::new` in every other `crates/app/src/`
//! module. Isolating side effects in `engine.rs` guarantees that page reducers and views stay
//! deterministic functions of state.
//!
//! # Key Subtlety: `doctor` Non-Zero Exit Codes (Ruling D4)
//!
//! `flat3d-inject doctor --json` exits with status `1` when `report.ok == false`, yet still prints
//! a valid `{"ok": true, "command": "doctor", "data": { ... }}` JSON envelope to stdout so faces
//! can render each failing check and its runnable `fix`. [`run_cli_at`] intentionally parses stdout
//! through [`parse_envelope`] regardless of exit code instead of treating exit `1` as a transport
//! error.

use crate::{Effect, Message};
use flat3d_inject::api::{ApiError, DoctorReport};
use flat3d_inject::face::logs::{read_logs, DEFAULT_LOG_LINES};
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::rows::GameRow;
use flat3d_inject::sys;
use serde_json::Value;
use std::future::Future;
use std::path::{Path, PathBuf};

/// Resolves XDG and `$FLAT3D_SRC_DIR` paths from the live process environment and effective UID.
pub fn paths() -> Result<EnginePaths, ApiError> {
    EnginePaths::from_env(&std::env::vars().collect(), sys::current_uid())
}

/// Locates the `flat3d-inject` binary across packaged AppImage, development checkout, and CWD
/// layouts using an injected `exists` predicate for unit testing.
///
/// Search precedence:
/// 1. Sibling next to the running `flat3d-app` executable (AppImage `usr/bin/flat3d-inject` or
///    `target/debug/flat3d-inject`).
/// 2. `$FLAT3D_SRC_DIR/bin/flat3d-inject` when overridden by packaging/AppRun.
/// 3. Fallback `bin` path (`bin/flat3d-inject`).
pub fn cli_path(
    exe: &Path,
    src_dir: Option<&str>,
    bin: &Path,
    exists: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let sibling = exe.parent().map(|parent| parent.join("flat3d-inject"));
    sibling
        .filter(|path| exists(path))
        .or_else(|| {
            src_dir
                .map(|dir| Path::new(dir).join("bin/flat3d-inject"))
                .filter(|path| exists(path))
        })
        .or_else(|| exists(bin).then(|| bin.to_path_buf()))
}

/// Maps a CLI-backed [`Effect`] to its exact `flat3d-inject` argv tokens (excluding `--json`,
/// which [`run_cli_at`] appends).
///
/// Returns `None` for [`Effect::LoadLogs`] (handled directly via [`read_logs`]) and
/// [`Effect::Copy`] (handled on the UI thread via `iced::clipboard`).
pub fn effect_args(effect: &Effect) -> Option<Vec<String>> {
    match effect {
        Effect::LoadRows { filter } => Some(vec!["rows".into(), "--filter".into(), filter.clone()]),
        Effect::SetSwitch { appid, on } => Some(vec![
            "switch".into(),
            "set".into(),
            appid.to_string(),
            bool_word(*on).into(),
        ]),
        Effect::Undo(id) => Some(vec!["undo".into(), id.to_string()]),
        Effect::RunSetup(kind) => Some(kind.args().iter().map(|s| (*s).into()).collect()),
        Effect::LoadLogs | Effect::Copy(_) => None,
    }
}

/// Formats a boolean switch value into the CLI's `"on"` / `"off"` grammar.
fn bool_word(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

/// Unwraps one single-line JSON `Response<Value>` envelope printed by `flat3d-inject --json`.
///
/// - `{"ok": true, "data": ...}` yields `Ok(data)` (`Value::Null` if `data` was omitted).
/// - `{"ok": false, "error": {"code": ..., "message": ...}}` yields `Err(ApiError)`.
/// - Malformed JSON or missing envelope fields yield `Err(ApiError::new("command-failed", ...))`
///   with up to 200 characters of stdout context.
pub fn parse_envelope(stdout: &str) -> Result<Value, ApiError> {
    let parsed: Value = serde_json::from_str(stdout).map_err(|_| {
        ApiError::new(
            "command-failed",
            &format!(
                "bad engine output: {}",
                stdout.chars().take(200).collect::<String>()
            ),
        )
    })?;
    if parsed.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(parsed.get("data").cloned().unwrap_or(Value::Null));
    }
    if parsed.get("ok").and_then(Value::as_bool) == Some(false) {
        let error = parsed
            .get("error")
            .ok_or_else(|| ApiError::new("command-failed", "bad engine output: missing error"))?;
        let code = error.get("code").and_then(Value::as_str).ok_or_else(|| {
            ApiError::new("command-failed", "bad engine output: missing error code")
        })?;
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                ApiError::new("command-failed", "bad engine output: missing error message")
            })?;
        return Err(ApiError::new(code, message));
    }
    Err(ApiError::new(
        "command-failed",
        "bad engine output: missing ok flag",
    ))
}

/// Formats an [`ApiError`] for display in UI error banners, highlighting `"usage"` errors as an
/// internal `app/CLI mismatch` between [`effect_args`] and `flat3d-inject`.
pub fn error_text(error: &ApiError) -> String {
    if error.code == "usage" {
        format!("app/CLI mismatch: {}", error.message)
    } else {
        format!("{}: {}", error.code, error.message)
    }
}

/// Deserializes a single JSON value into a [`GameRow`], returning `None` on schema mismatch.
pub fn row_from_json(value: &Value) -> Option<GameRow> {
    serde_json::from_value(value.clone()).ok()
}

/// Spawns `cli` with `args` plus `--json` and parses its stdout envelope.
///
/// Inspects stdout via [`parse_envelope`] even when `output.status` is non-zero so structured
/// failure envelopes and red `doctor` reports (exit `1`, `ok: true`) preserve their full payload.
pub fn run_cli_at(cli: &Path, args: &[String]) -> Result<Value, ApiError> {
    let output = std::process::Command::new(cli)
        .args(args)
        .arg("--json")
        .output()
        .map_err(|e| ApiError::new("io", &format!("{}: {e}", cli.display())))?;
    parse_envelope(&String::from_utf8_lossy(&output.stdout))
}

/// Resolves the installed or sibling `flat3d-inject` binary via [`cli_path`] and runs `args`.
pub fn run_cli(args: &[String]) -> Result<Value, ApiError> {
    let exe = std::env::current_exe().map_err(|e| ApiError::new("io", &e.to_string()))?;
    let src_dir = std::env::var("FLAT3D_SRC_DIR").ok();
    let cli = cli_path(
        &exe,
        src_dir.as_deref(),
        Path::new("bin/flat3d-inject"),
        &|p| p.exists(),
    )
    .ok_or_else(|| {
        ApiError::new(
            "not-found",
            "flat3d-inject not found next to flat3d-app, in $FLAT3D_SRC_DIR/bin or in bin/",
        )
    })?;
    run_cli_at(&cli, args)
}

/// Runs a blocking closure `f` on a fresh OS thread and bridges its result back into `iced`'s
/// async executor via a oneshot channel (`None` if the thread panicked before sending).
pub fn off_thread<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> impl Future<Output = Option<T>> {
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = sender.send(f());
    });
    async move { receiver.await.ok() }
}

/// Executes a single non-clipboard [`Effect`] synchronously on a background thread and converts
/// its outcome into the corresponding UI [`Message`].
pub fn perform(effect: Effect) -> Message {
    use crate::{games_page, logs_page, setup_page};
    let fail = |text: String| error_message(&effect, text);
    let p = match paths() {
        Ok(p) => p,
        Err(e) => return fail(error_text(&e)),
    };
    match &effect {
        Effect::LoadLogs => Message::Logs(logs_page::Msg::Lines(read_logs(&p, DEFAULT_LOG_LINES))),
        Effect::Copy(_) => unreachable!("Copy is handled on the UI thread"),
        Effect::Undo(_) => cli_result(&effect)
            .and_then(|data| {
                data.get("summary")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| "bad undo data: summary".into())
            })
            .map_or_else(
                |e| Message::Games(games_page::Msg::UndoDone(Err(e))),
                |v| Message::Games(games_page::Msg::UndoDone(Ok(v))),
            ),
        Effect::LoadRows { .. } => cli_result(&effect)
            .and_then(|data| {
                data.as_array()
                    .ok_or_else(|| "bad rows data: expected array".to_string())?
                    .iter()
                    .map(|v| row_from_json(v).ok_or_else(|| format!("bad row: {v}")))
                    .collect()
            })
            .map_or_else(
                |e| Message::Games(games_page::Msg::Rows(Err(e))),
                |v| Message::Games(games_page::Msg::Rows(Ok(v))),
            ),
        Effect::RunSetup(_) => cli_result(&effect)
            .and_then(|data| {
                serde_json::from_value::<DoctorReport>(data)
                    .map_err(|e| format!("bad doctor report: {e}"))
            })
            .map_or_else(
                |e| Message::Setup(setup_page::Msg::Done(Err(e))),
                |report| Message::Setup(setup_page::Msg::Done(Ok(report))),
            ),
        Effect::SetSwitch { .. } => cli_result(&effect).map(|_| ()).map_or_else(
            |e| Message::SwitchSaved(Err(e)),
            |_| Message::SwitchSaved(Ok(())),
        ),
    }
}

/// Routes a failure message string back to the specific page message variant expecting `effect`'s
/// result so errors never get lost or misattributed across tabs.
fn error_message(effect: &Effect, text: String) -> Message {
    use crate::{games_page, logs_page, setup_page};
    match effect {
        Effect::LoadRows { .. } => Message::Games(games_page::Msg::Rows(Err(text))),
        Effect::SetSwitch { .. } => Message::SwitchSaved(Err(text)),
        Effect::Undo(_) => Message::Games(games_page::Msg::UndoDone(Err(text))),
        Effect::RunSetup(_) => Message::Setup(setup_page::Msg::Done(Err(text))),
        Effect::LoadLogs => Message::Logs(logs_page::Msg::Failed(text)),
        Effect::Copy(_) => unreachable!("Copy is handled on the UI thread"),
    }
}

/// Builds the fallback failure [`Message`] emitted if an [`off_thread`] worker terminates
/// unexpectedly without delivering a value.
pub fn worker_stopped(effect: &Effect) -> Message {
    error_message(effect, "worker stopped".to_string())
}

/// Runs `effect` through [`effect_args`] + [`run_cli`], formatting any [`ApiError`] via
/// [`error_text`].
fn cli_result(effect: &Effect) -> Result<Value, String> {
    let args = effect_args(effect).expect("CLI effect has argv");
    run_cli(&args).map_err(|e| error_text(&e))
}
