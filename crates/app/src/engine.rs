//! Single I/O boundary for `flat3d-app`: resolves [`EnginePaths`] and calls `flat3d_inject` Rust
//! library functions directly on worker threads with zero external CLI subprocesses (`#438`).
//!
//! # Why All Side Effects Live Here
//!
//! `tools/check.sh` (`step_app_io`) and `crates/app/tests/app_wiring.rs` keep filesystem and
//! worker-thread calls strictly confined to `engine.rs` so page reducers and widget builders remain
//! deterministic functions of state. Every [`Effect`] is fulfilled in-process by calling linked
//! `flat3d_inject` functions ([`glasses::detect_in_paths`], [`desktop::active_game_running`],
//! [`catalog::catalog`], [`switches::read_settings`], [`switches::write_settings`],
//! [`live_control::set`], [`rows::game_rows`], [`undo::undo_game`],
//! [`cli::doctor::doctor_report`], and [`read_logs`]) without spawning external processes or
//! serializing CLI stdout envelopes.

use crate::{games_page, logs_page, setup_page, Effect, Message};
use flat3d_inject::api::{ApiError, DoctorReport};
use flat3d_inject::face::desktop;
use flat3d_inject::face::logs::{read_logs, DEFAULT_LOG_LINES};
use flat3d_inject::glasses::GlassesReport;
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::recipes::StoreKey;
use flat3d_inject::rows::GameRow;
use flat3d_inject::{catalog, cli, exec, glasses, live_control, rows, switches, sys, undo};
use std::future::Future;

/// Resolves XDG and `$FLAT3D_SRC_DIR` paths from the live process environment and effective UID.
pub fn paths() -> Result<EnginePaths, ApiError> {
    EnginePaths::from_env(&std::env::vars().collect(), sys::current_uid())
}

/// Formats an [`ApiError`] for display in UI error banners via [`desktop::format_api_error`].
pub fn error_text(error: &ApiError) -> String {
    desktop::format_api_error(error)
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

/// Probes live DRM glasses state and active wrapped-game run records against `p`.
fn load_glasses(p: &EnginePaths) -> Result<(GlassesReport, bool), String> {
    let report = glasses::detect_in_paths(p).map_err(|e| desktop::format_io_error(&e))?;
    let running = desktop::active_game_running(p);
    Ok((report, running))
}

/// Loads the installed game catalog, user switch settings, and live glasses mode against `p`,
/// projecting sorted and filtered [`GameRow`] items via [`rows::game_rows`].
fn load_rows(p: &EnginePaths, filter: &str) -> Result<Vec<GameRow>, String> {
    let cat = catalog::catalog(p).map_err(|e| error_text(&e))?;
    let settings =
        switches::read_settings(&p.settings()).map_err(|e| desktop::format_io_error(&e))?;
    let state = glasses::detect_in_paths(p)
        .map_err(|e| desktop::format_io_error(&e))?
        .state;
    let live = |key: &flat3d_inject::recipes::StoreKey| {
        flat3d_inject::live_control::read(&flat3d_inject::live_control::record_path(
            &p.live_dir(),
            key,
        ))
        .ok()
        .flatten()
    };
    Ok(rows::game_rows_with_live(
        &cat.games,
        &cat.recipes,
        filter,
        &settings,
        state,
        &live,
    ))
}

/// Atomically updates `appid`'s per-game 3D switch to `on` inside `p.settings()`.
fn set_switch(p: &EnginePaths, appid: u32, on: bool) -> Result<(), String> {
    let path = p.settings();
    let mut settings = switches::read_settings(&path).map_err(|e| desktop::format_io_error(&e))?;
    settings.set_game(appid, on);
    switches::write_settings(&path, &settings).map_err(|e| desktop::format_io_error(&e))
}

/// Writes `appid`'s live 3D control change (depth, in-game 3D switch, and/or SBS switch) into its
/// per-game record under `<data>/live/` via [`flat3d_inject::live_control::set`] (`SPEC.md` M41).
///
/// The record's depth is clamped to the recipe's `depth-min`/`depth-max` and its monotonic change
/// counter is bumped, so a running stereo route applies the change without a restart (ruling 79).
fn set_live_control(
    p: &EnginePaths,
    appid: u32,
    depth: Option<u32>,
    stereo_3d: Option<bool>,
    sbs: Option<bool>,
) -> Result<(), String> {
    live_control::set(p, &StoreKey::Steam(appid), depth, stereo_3d, sbs)
        .map(|_| ())
        .map_err(|e| error_text(&e))
}

/// Runs the in-process `doctor` suite directly against `p` using [`exec::SystemRunner`] and
/// [`cli::doctor::doctor_report`].
fn run_doctor(p: &EnginePaths) -> Result<DoctorReport, String> {
    let mut runner = exec::SystemRunner;
    Ok(cli::doctor::doctor_report(p, &mut runner))
}

/// Executes a single non-clipboard [`Effect`] in-process against an explicit [`EnginePaths`] and
/// converts its outcome into the corresponding UI [`Message`].
///
/// Exposed alongside [`perform`] so hermetic integration tests can exercise every direct engine
/// path against temporary directories without mutating process-global environment variables.
pub fn perform_at(p: &EnginePaths, effect: Effect) -> Message {
    match effect {
        Effect::LoadGlasses => Message::GlassesLoaded(load_glasses(p)),
        Effect::LoadRows { filter } => Message::Games(games_page::Msg::Rows(load_rows(p, &filter))),
        Effect::SetSwitch { appid, on } => Message::SwitchSaved(set_switch(p, appid, on)),
        Effect::SetLiveControl {
            appid,
            depth,
            stereo_3d,
            sbs,
        } => Message::LiveControlSaved(set_live_control(p, appid, depth, stereo_3d, sbs)),
        Effect::Undo(appid) => Message::Games(games_page::Msg::UndoDone(
            undo::undo_game(&p.data, appid)
                .map(|result| result.summary)
                .map_err(|e| error_text(&e)),
        )),
        Effect::RunSetup(setup_page::SetupKind::Doctor) => {
            Message::Setup(setup_page::Msg::Done(run_doctor(p)))
        }
        Effect::LoadLogs => Message::Logs(logs_page::Msg::Lines(read_logs(p, DEFAULT_LOG_LINES))),
        Effect::Copy(_) => unreachable!(),
    }
}

/// Executes a single non-clipboard [`Effect`] synchronously on a background thread using host
/// [`paths`] and converts its outcome into the corresponding UI [`Message`].
pub fn perform(effect: Effect) -> Message {
    match paths() {
        Ok(p) => perform_at(&p, effect),
        Err(e) => error_message(&effect, error_text(&e)),
    }
}

/// Routes a failure message string back to the specific page message variant expecting `effect`'s
/// result so errors never get lost or misattributed across tabs.
fn error_message(effect: &Effect, text: String) -> Message {
    match effect {
        Effect::LoadGlasses => Message::GlassesLoaded(Err(text)),
        Effect::LoadRows { .. } => Message::Games(games_page::Msg::Rows(Err(text))),
        Effect::SetSwitch { .. } => Message::SwitchSaved(Err(text)),
        Effect::SetLiveControl { .. } => Message::LiveControlSaved(Err(text)),
        Effect::Undo(_) => Message::Games(games_page::Msg::UndoDone(Err(text))),
        Effect::RunSetup(_) => Message::Setup(setup_page::Msg::Done(Err(text))),
        Effect::LoadLogs => Message::Logs(logs_page::Msg::Failed(text)),
        Effect::Copy(_) => unreachable!(),
    }
}

/// Builds the fallback failure [`Message`] emitted if an [`off_thread`] worker terminates
/// unexpectedly without delivering a value.
pub fn worker_stopped(effect: &Effect) -> Message {
    error_message(effect, desktop::WORKER_STOPPED.to_string())
}
