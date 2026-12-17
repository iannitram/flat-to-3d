//! Single I/O boundary for `flat3d-app`: resolves [`EnginePaths`] and calls `flat3d_inject` Rust
//! library functions directly on worker threads with zero subprocess spawns in `app`.

use crate::{gamepad, games_page, logs_page, setup_page, xray_page, Effect, Message};
use flat3d_inject::api::{ApiError, DoctorReport};
use flat3d_inject::face::logs::{read_logs, DEFAULT_LOG_LINES};
use flat3d_inject::face::{desktop, xray};
use flat3d_inject::glasses::GlassesReport;
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::presets::PresetStore;
use flat3d_inject::recipes::StoreKey;
use flat3d_inject::rows::GameRow;
use flat3d_inject::stereo_xray::{self, ComfortVerdict, XrayReport};
use flat3d_inject::xreal_host::{
    apply_brightness_live, apply_color_temp_live, apply_dimmer_live, apply_display_mode_live,
    apply_keep_awake_live, apply_recenter_live, apply_screen_enabled_live,
    brightness_level_to_percent, check_firmware, control_addr_for_paths, load_host_prefs,
    save_host_prefs, FirmwareInfo, XrealControlClient, XrealHostCommand, XrealHostPrefs,
    DEFAULT_CONTROL_TIMEOUT,
};
use flat3d_inject::{catalog, cli, exec, glasses, live_control, rows, steam, switches, sys, undo};
use std::future::Future;
use std::io::Read;
use std::time::{Duration, Instant};

const AXIS_INITIAL_REPEAT: Duration = Duration::from_millis(350);
const AXIS_REPEAT_INTERVAL: Duration = Duration::from_millis(120);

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

/// Background subscription polling `/dev/input/js0..js3` (when available) for gamepad navigation.
pub fn gamepad_subscription() -> iced::Subscription<gamepad::NavAction> {
    iced::Subscription::run(gamepad_stream)
}

fn open_first_joystick() -> Option<std::fs::File> {
    for idx in 0..4u8 {
        let mut device_path = String::from(desktop::JOYSTICK_DEVICE_PREFIX);
        device_path.push((b'0' + idx) as char);
        if let Ok(file) = std::fs::File::open(&device_path) {
            return Some(file);
        }
    }
    None
}

fn gamepad_stream() -> impl iced::futures::Stream<Item = gamepad::NavAction> {
    let (mut tx, rx) = iced::futures::channel::mpsc::channel(32);
    std::thread::spawn(move || {
        let mut last_axis_action: Option<gamepad::NavAction> = None;
        let mut last_axis_emit = Instant::now();
        let mut repeating = false;

        loop {
            if tx.is_closed() {
                return;
            }
            if let Some(mut file) = open_first_joystick() {
                let mut buf = [0u8; 8];
                while file.read_exact(&mut buf).is_ok() {
                    if tx.is_closed() {
                        return;
                    }
                    let value = i16::from_le_bytes([buf[4], buf[5]]);
                    let event_type = buf[6];
                    let number = buf[7];
                    let action = gamepad::map_linux_js_event(event_type, number, value);
                    let is_axis = (event_type & !0x80) == 2;

                    let to_send = if is_axis {
                        match action {
                            None => {
                                last_axis_action = None;
                                repeating = false;
                                None
                            }
                            Some(act) => {
                                let now = Instant::now();
                                if last_axis_action != Some(act) {
                                    last_axis_action = Some(act);
                                    last_axis_emit = now;
                                    repeating = false;
                                    Some(act)
                                } else {
                                    let threshold = if repeating {
                                        AXIS_REPEAT_INTERVAL
                                    } else {
                                        AXIS_INITIAL_REPEAT
                                    };
                                    if now.duration_since(last_axis_emit) >= threshold {
                                        last_axis_emit = now;
                                        repeating = true;
                                        Some(act)
                                    } else {
                                        None
                                    }
                                }
                            }
                        }
                    } else {
                        action
                    };

                    if let Some(act) = to_send {
                        if let Err(err) = tx.try_send(act) {
                            if err.is_disconnected() {
                                return;
                            }
                        }
                    }
                }
            }
            if tx.is_closed() {
                return;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
    rx
}

fn load_glasses(p: &EnginePaths) -> Result<(GlassesReport, bool), String> {
    let report = glasses::detect_in_paths(p).map_err(|e| desktop::format_io_error(&e))?;
    let running = desktop::active_game_running(p);
    Ok((report, running))
}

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

fn set_switch(p: &EnginePaths, appid: u32, on: bool) -> Result<(), String> {
    let path = p.settings();
    let mut settings = switches::read_settings(&path).map_err(|e| desktop::format_io_error(&e))?;
    settings.set_game(appid, on);
    switches::write_settings(&path, &settings).map_err(|e| desktop::format_io_error(&e))
}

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

fn load_host(p: &EnginePaths) -> Result<XrealHostPrefs, String> {
    let mut prefs = load_host_prefs(&p.config).map_err(|e| error_text(&e))?;
    let addr = control_addr_for_paths(p);
    if let Ok(mut client) = XrealControlClient::connect(&addr, DEFAULT_CONTROL_TIMEOUT) {
        if let Ok(level) = client.get_brightness() {
            prefs.brightness = brightness_level_to_percent(level);
        }
    }
    Ok(prefs)
}

fn apply_and_save_host_command(p: &EnginePaths, cmd: XrealHostCommand) -> Message {
    let mut prefs = load_host_prefs(&p.config).unwrap_or_default();
    let addr = control_addr_for_paths(p);
    match cmd {
        XrealHostCommand::SetKeepAwake(on) => {
            prefs.keep_awake = on;
            if let Ok((saved_wear, saved_sleep)) = apply_keep_awake_live(
                &addr,
                DEFAULT_CONTROL_TIMEOUT,
                on,
                prefs.saved_wear_detection,
                prefs.saved_sleep_level,
            ) {
                prefs.saved_wear_detection = saved_wear;
                prefs.saved_sleep_level = saved_sleep;
            }
            let _ = save_host_prefs(&p.config, &prefs);
        }
        XrealHostCommand::SetBrightness(level) => {
            let clamped = level.min(100);
            prefs.brightness = clamped;
            let _ = apply_brightness_live(&addr, DEFAULT_CONTROL_TIMEOUT, clamped);
            let _ = save_host_prefs(&p.config, &prefs);
        }
        XrealHostCommand::SetDimmer(level) => {
            let _ = apply_dimmer_live(&addr, DEFAULT_CONTROL_TIMEOUT, level);
        }
        XrealHostCommand::SetColorTemp(level) => {
            let _ = apply_color_temp_live(&addr, DEFAULT_CONTROL_TIMEOUT, level);
        }
        XrealHostCommand::SetScreenEnabled(on) => {
            let _ = apply_screen_enabled_live(&addr, DEFAULT_CONTROL_TIMEOUT, on);
        }
        XrealHostCommand::Recenter => {
            let _ = apply_recenter_live(&addr, DEFAULT_CONTROL_TIMEOUT);
        }
        XrealHostCommand::RequestMode(mode) => {
            let _ = apply_display_mode_live(&addr, DEFAULT_CONTROL_TIMEOUT, mode);
        }
    }
    Message::Noop
}

fn analyze_screenshot(
    p: &EnginePaths,
    appid: Option<u32>,
    ceiling_deg: f32,
    current_depth: Option<(u32, u32, u32)>,
) -> Result<XrayReport, String> {
    let steam_root = steam::screenshots::default_steam_root(&p.home);
    let path = steam::screenshots::find_latest_screenshot(&steam_root, appid)
        .ok_or_else(|| xray::NO_SCREENSHOT_FOUND.to_string())?;
    let fov_deg = stereo_xray::fov_from_display_dirs(&p.display_dirs);
    let mut report =
        stereo_xray::analyze_file(&path, fov_deg, ceiling_deg).map_err(|e| error_text(&e))?;
    if !report.eyes_swapped && report.verdict != ComfortVerdict::Desynced {
        if let Some((cur, min, max)) = current_depth {
            report.recommended_depth =
                stereo_xray::recommend_depth(cur, min, max, report.max_far_px, report.ceiling_px);
        }
    }
    Ok(report)
}

fn run_doctor(p: &EnginePaths) -> Result<DoctorReport, String> {
    let mut runner = exec::SystemRunner;
    Ok(cli::doctor::doctor_report(p, &mut runner))
}

/// Executes a single non-clipboard [`Effect`] in-process against an explicit [`EnginePaths`].
pub fn perform_at(p: &EnginePaths, effect: Effect) -> Message {
    match effect {
        Effect::LoadGlasses => Message::GlassesLoaded(load_glasses(p)),
        Effect::LoadRows { filter } => Message::Games(games_page::Msg::Rows(load_rows(p, &filter))),
        Effect::LoadPresets => Message::Games(games_page::Msg::PresetsLoaded(
            PresetStore::load(&p.config).map_err(|e| error_text(&e)),
        )),
        Effect::SavePresets(store) => {
            Message::PresetsSaved(store.save(&p.config).map_err(|e| error_text(&e)))
        }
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
        Effect::LoadHostPrefs => Message::HostPrefsLoaded(load_host(p)),
        Effect::ApplyHostCommand(cmd) => apply_and_save_host_command(p, cmd),
        Effect::LoadLogs => Message::Logs(logs_page::Msg::Lines(read_logs(p, DEFAULT_LOG_LINES))),
        Effect::ExportDiagnostics(content) => Message::Logs(logs_page::Msg::ExportDone(
            desktop::export_diagnostics_bundle(p, &content).map_err(|e| error_text(&e)),
        )),
        Effect::Notify(notif) => {
            let mut runner = exec::SystemRunner;
            desktop::send_desktop_notification(&mut runner, &notif);
            Message::Noop
        }
        Effect::AnalyzeScreenshot {
            appid,
            ceiling_deg,
            current_depth,
        } => Message::Xray(xray_page::XrayMsg::Analyzed(analyze_screenshot(
            p,
            appid,
            ceiling_deg,
            current_depth,
        ))),
        Effect::CheckFirmware => {
            let mut runner = exec::SystemRunner;
            let info = check_firmware(p, &mut runner);
            Message::Glasses(crate::glasses_page::GlassesMessage::FirmwareLoaded(info))
        }
        Effect::OpenUrl(url) => {
            let mut runner = exec::SystemRunner;
            desktop::open_external_url(&mut runner, &url);
            Message::Noop
        }
        Effect::Copy(_) => Message::Noop,
    }
}

/// Executes a single non-clipboard [`Effect`] synchronously on a background thread using host paths.
pub fn perform(effect: Effect) -> Message {
    match paths() {
        Ok(p) => perform_at(&p, effect),
        Err(e) => error_message(&effect, error_text(&e)),
    }
}

fn error_message(effect: &Effect, text: String) -> Message {
    match effect {
        Effect::LoadGlasses => Message::GlassesLoaded(Err(text)),
        Effect::LoadRows { .. } => Message::Games(games_page::Msg::Rows(Err(text))),
        Effect::LoadPresets => Message::Games(games_page::Msg::PresetsLoaded(Err(text))),
        Effect::SavePresets(_) => Message::PresetsSaved(Err(text)),
        Effect::SetSwitch { .. } => Message::SwitchSaved(Err(text)),
        Effect::SetLiveControl { .. } => Message::LiveControlSaved(Err(text)),
        Effect::Undo(_) => Message::Games(games_page::Msg::UndoDone(Err(text))),
        Effect::RunSetup(_) => Message::Setup(setup_page::Msg::Done(Err(text))),
        Effect::LoadHostPrefs => Message::HostPrefsLoaded(Err(text)),
        Effect::LoadLogs => Message::Logs(logs_page::Msg::Failed(text)),
        Effect::ExportDiagnostics(_) => Message::Logs(logs_page::Msg::ExportDone(Err(text))),
        Effect::AnalyzeScreenshot { .. } => Message::Xray(xray_page::XrayMsg::Analyzed(Err(text))),
        Effect::CheckFirmware => Message::Glasses(
            crate::glasses_page::GlassesMessage::FirmwareLoaded(FirmwareInfo::default()),
        ),
        Effect::ApplyHostCommand(_) | Effect::OpenUrl(_) | Effect::Notify(_) | Effect::Copy(_) => {
            Message::Noop
        }
    }
}

/// Builds the fallback failure [`Message`] emitted if an [`off_thread`] worker terminates early.
pub fn worker_stopped(effect: &Effect) -> Message {
    error_message(effect, desktop::WORKER_STOPPED.to_string())
}
