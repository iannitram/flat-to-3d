//! Pure state-machine core for the Desktop Mode `flat3d-app` GUI (`iced` 0.14).
//!
//! # Architectural Role & Elm-Style Purity
//!
//! `flat3d-app` is the SteamOS Desktop Mode (KDE Plasma) companion face for Flat to 3D (`#438`,
//! `SPEC.md` M24, M40). Every domain rule and user-facing sentence—Steam VDF catalog discovery,
//! `.recipe` parsing, DRM glasses detection, per-game switch storage, undo journaling, `doctor`
//! diagnostics, and status/notice wording—lives inside `crates/engine` (`flat3d_inject`). This
//! crate owns only UI state transitions and widget layout:
//!
//! - **Persistent Glasses Banner** ([`view_glasses`]): Displayed across the top of the window above
//!   all tabs, showing the engine-formatted connection state (`Not connected`,
//!   `Connected (normal mode)`, or `Connected (3D mode)`) plus an M40 restart reminder whenever the
//!   glasses change mode or disconnect while a wrapped game session is actively running.
//! - **[`Tab::Setup`]** ([`setup_page`], [`view_setup`]): Runs in-process `doctor` probes and
//!   renders per-check readiness markers and actionable remediation hints.
//! - **[`Tab::Games`]** ([`games_page`], [`view_games`]): Displays installed games sorted by
//!   stereo status (`works-now` first), lets the user filter by status, toggle per-game 3D
//!   switches, move each 3D-ready game's depth slider and flip its live 3D and SBS switches
//!   (`SPEC.md` M41), inspect each title's 3D-or-flat launch outcome, and invoke `Undo` to restore
//!   untouched game folders and Proton prefixes.
//! - **[`Tab::Logs`]** ([`logs_page`], [`view_logs`]): Tails recent `flat3d-run` launch-wrapper
//!   and session lines with an errors-only toggle and clipboard copy.
//!
//! # Strict I/O Boundary (`step_app_io` & `tests/app_wiring.rs`)
//!
//! All state transitions in [`update`] and the `*_page` modules are **100% pure and synchronous**:
//! [`update`] mutates [`App`] in place and returns declarative [`Effect`] values. Only
//! [`crate::engine`] is permitted to perform filesystem or worker-thread calls into
//! `flat3d_inject`, with zero external CLI subprocesses spawned anywhere in `crates/app`.

pub mod engine;
pub mod games_page;
pub mod logs_page;
pub mod setup_page;
pub mod view_games;
pub mod view_logs;
pub mod view_setup;

use flat3d_inject::api::GlassesState;
use flat3d_inject::face::desktop;
use flat3d_inject::glasses::GlassesReport;
use iced::widget::{button, column, row, text};
use iced::Element;

/// Top-level navigation tab in the Desktop Mode window.
///
/// Defaults to [`Tab::Setup`] so first-time users immediately see display readiness instructions
/// and the `Run doctor` button when opening the AppImage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    /// Readiness checks and in-process `doctor` diagnostic runner.
    #[default]
    Setup,
    /// Installed game catalog, status filter, per-game 3D switches, and one-click `Undo`.
    Games,
    /// Live-polled `run.log` viewer with error filtering and clipboard export.
    Logs,
}

impl Tab {
    /// Ordered navigation bar entries rendered across the top of the window.
    pub const ALL: [Tab; 3] = [Tab::Setup, Tab::Games, Tab::Logs];

    /// Engine-supplied button label for the navigation bar.
    pub fn title(self) -> &'static str {
        match self {
            Tab::Setup => desktop::TAB_SETUP,
            Tab::Games => desktop::TAB_GAMES,
            Tab::Logs => desktop::TAB_LOGS,
        }
    }
}

/// Complete, cloneable root model of the Desktop Mode application.
///
/// Keeping every field plain value data makes unit and integration tests deterministic: tests
/// construct `App::default()`, feed [`Message`] sequences into [`update`], and assert both the
/// mutated state and the returned `Vec<Effect>` without opening a display server.
#[derive(Debug, Default, Clone)]
pub struct App {
    /// Currently visible top-level tab.
    pub active: Tab,
    /// Most recent Unix epoch timestamp (seconds) received from the 1 Hz subscription tick.
    pub now: u64,
    /// Monotonic count of 1 Hz [`Message::Tick`] events processed since launch.
    pub ticks: u64,
    /// Latest detected stereoscopic glasses connection/mode state (`None` prior to first probe).
    pub glasses: Option<GlassesState>,
    /// Detailed connector/mode description or probe error from [`flat3d_inject::glasses`].
    pub glasses_detail: String,
    /// `true` when `<state_dir>/runs/` records at least one live wrapped game process.
    pub game_running: bool,
    /// Active `SPEC.md` M40 reminder shown when `glasses` changed mode while `game_running` was
    /// `true`, cleared once no game is running or when dismissed by the user.
    pub glasses_notice: Option<String>,
    /// Sub-state for [`Tab::Games`].
    pub games: games_page::GamesState,
    /// Sub-state for [`Tab::Setup`].
    pub setup: setup_page::SetupState,
    /// Sub-state for [`Tab::Logs`].
    pub logs: logs_page::LogsState,
}

impl App {
    /// Formats the persistent top-of-window glasses status banner via
    /// [`flat3d_inject::face::desktop::format_glasses_banner`].
    pub fn glasses_banner(&self) -> String {
        desktop::format_glasses_banner(self.glasses, &self.glasses_detail)
    }
}

/// Top-level Elm event union dispatched by widgets, timer subscriptions, and completed effects.
#[derive(Debug, Clone)]
pub enum Message {
    /// User clicked one of the top-level navigation tabs.
    Select(Tab),
    /// Periodic 1 Hz heartbeat carrying the current Unix timestamp in seconds.
    Tick(u64),
    /// Completion callback from [`Effect::LoadGlasses`] carrying `(GlassesReport, game_running)`.
    GlassesLoaded(Result<(GlassesReport, bool), String>),
    /// User clicked `Dismiss` on the mid-game glasses mode-change reminder banner.
    DismissGlassesNotice,
    /// Event scoped to the Games tab ([`games_page::Msg`]).
    Games(games_page::Msg),
    /// Event scoped to the Setup tab ([`setup_page::Msg`]).
    Setup(setup_page::Msg),
    /// Event scoped to the Logs tab ([`logs_page::Msg`]).
    Logs(logs_page::Msg),
    /// Completion callback from [`Effect::SetSwitch`] (`Ok(())` triggers a row reload so
    /// `plays_3d` and `flat_reason` reflect the persisted switch).
    SwitchSaved(Result<(), String>),
    /// Completion callback from [`Effect::SetLiveControl`] (`Ok(())` triggers a row reload so
    /// `depth`, `stereo_3d`, `sbs`, and `control_seq` stay engine-computed, `SPEC.md` M41).
    LiveControlSaved(Result<(), String>),
}

/// Declarative side-effect description returned by [`update`] and executed by `main.rs` via
/// [`crate::engine`].
///
/// Modeling side effects as `Eq`-comparable values allows integration tests (`tests/app_wiring.rs`)
/// to verify exact engine calls and reload triggers without opening a display server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Probe live DRM glasses state and active run-record liveness via `flat3d_inject`.
    LoadGlasses,
    /// Fetch sorted, filtered [`flat3d_inject::face::rows::GameRow`] entries for `filter`.
    LoadRows {
        /// Status filter key (`"all"` or a tier from `flat3d_inject::status::STATUSES`).
        filter: String,
    },
    /// Persist a per-game 3D switch change in `~/.config/flat3d/settings`.
    SetSwitch {
        /// Target Steam application ID.
        appid: u32,
        /// Desired switch value (`true` enables 3D, `false` records `game-off`).
        on: bool,
    },
    /// Write a per-game live 3D control change (depth, in-game 3D switch, and/or SBS switch) into
    /// that game's control record (`SPEC.md` M41, ruling 79).
    SetLiveControl {
        /// Target Steam application ID.
        appid: u32,
        /// New depth slider value (`None` leaves the current depth unchanged).
        depth: Option<u32>,
        /// New in-game 3D switch state (`None` leaves it unchanged).
        stereo_3d: Option<bool>,
        /// New SBS switch state (`None` leaves it unchanged).
        sbs: Option<bool>,
    },
    /// Reverse all journaled route changes for a Steam application ID.
    Undo(u32),
    /// Run an in-process Setup diagnostic suite (`doctor`).
    RunSetup(setup_page::SetupKind),
    /// Read recent log lines from `~/.local/state/flat3d/run.log` and active run records.
    LoadLogs,
    /// Write `String` to the desktop system clipboard on the UI thread.
    Copy(String),
}

/// Pure root reducer: applies one [`Message`] to [`App`] and returns any follow-up [`Effect`]s.
///
/// # Transition Rules
///
/// - Switching tabs via [`Message::Select`] refreshes [`Effect::LoadGlasses`] and immediately loads
///   the target page's data ([`Effect::LoadRows`] on [`Tab::Games`], [`Effect::LoadLogs`] on
///   [`Tab::Logs`]), while preserving any prior [`flat3d_inject::api::DoctorReport`] on
///   [`Tab::Setup`].
/// - The 1 Hz [`Message::Tick`] updates `now`/`ticks`, polls [`Effect::LoadGlasses`] so the
///   persistent glasses banner updates within ~1 second of an OSD mode switch (`SPEC.md` M35), and
///   also refreshes logs when [`Tab::Logs`] is active.
/// - [`Message::GlassesLoaded`] updates `glasses`, `glasses_detail`, and `game_running`:
///   - When `game_running` is `true` and `glasses` transitioned from a previous state to a
///     different [`GlassesState`], sets `glasses_notice` to the engine's `SPEC.md` M40 restart
///     reminder.
///   - When `game_running` becomes `false` (or [`Message::DismissGlassesNotice`] arrives), clears
///     `glasses_notice`.
///   - When [`Tab::Games`] is active and `GlassesState` changed, automatically queues
///     [`Effect::LoadRows`] so each row's `plays_3d` and `flat_reason` reflect the new display
///     mode immediately.
/// - When [`Message::SwitchSaved`] succeeds, rows are reloaded so engine-computed `plays_3d` and
///   `flat_reason` fields stay authoritative over optimistic UI toggles.
/// - When [`Message::LiveControlSaved`] succeeds, rows are reloaded the same way so the game's
///   `depth`, `stereo_3d`, `sbs`, and `control_seq` (clamped and counter-bumped by
///   [`flat3d_inject::live_control`]) stay engine-computed (`SPEC.md` M41).
pub fn update(app: &mut App, message: Message) -> Vec<Effect> {
    use Effect as E;
    match message {
        Message::Select(tab) => {
            app.active = tab;
            match tab {
                Tab::Games => vec![
                    E::LoadGlasses,
                    E::LoadRows {
                        filter: app.games.filter.clone(),
                    },
                ],
                Tab::Logs => vec![E::LoadGlasses, E::LoadLogs],
                Tab::Setup => vec![E::LoadGlasses],
            }
        }
        Message::Tick(now) => {
            app.now = now;
            app.ticks += 1;
            if app.active == Tab::Logs {
                vec![E::LoadGlasses, E::LoadLogs]
            } else {
                vec![E::LoadGlasses]
            }
        }
        Message::GlassesLoaded(Ok((report, running))) => {
            let previous = app.glasses;
            let changed = previous != Some(report.state);
            app.glasses = Some(report.state);
            app.glasses_detail = report.detail;
            app.game_running = running;
            if !running {
                app.glasses_notice = None;
            } else if previous.is_some_and(|prev| prev != report.state) {
                app.glasses_notice =
                    Some(desktop::mid_game_mode_change_notice(report.state).to_string());
            }
            if changed && app.active == Tab::Games {
                vec![E::LoadRows {
                    filter: app.games.filter.clone(),
                }]
            } else {
                vec![]
            }
        }
        Message::GlassesLoaded(Err(error)) => {
            app.glasses_detail = desktop::format_glasses_error(&error);
            vec![]
        }
        Message::DismissGlassesNotice => {
            app.glasses_notice = None;
            vec![]
        }
        Message::Games(message) => games_page::update(&mut app.games, message)
            .map(|a| match a {
                games_page::Action::LoadRows { filter } => E::LoadRows { filter },
                games_page::Action::SetSwitch { appid, on } => E::SetSwitch { appid, on },
                games_page::Action::SetLiveControl {
                    appid,
                    depth,
                    stereo_3d,
                    sbs,
                } => E::SetLiveControl {
                    appid,
                    depth,
                    stereo_3d,
                    sbs,
                },
                games_page::Action::Undo(id) => E::Undo(id),
            })
            .into_iter()
            .collect(),
        Message::Setup(message) => setup_page::update(&mut app.setup, message)
            .map(|a| match a {
                setup_page::Action::RunSetup(kind) => E::RunSetup(kind),
            })
            .into_iter()
            .collect(),
        Message::Logs(message) => logs_page::update(&mut app.logs, message)
            .map(|a| match a {
                logs_page::Action::Load => E::LoadLogs,
                logs_page::Action::Copy(text) => E::Copy(text),
            })
            .into_iter()
            .collect(),
        Message::SwitchSaved(Ok(())) => vec![E::LoadRows {
            filter: app.games.filter.clone(),
        }],
        Message::SwitchSaved(Err(error)) => {
            app.games.error = Some(error);
            vec![]
        }
        Message::LiveControlSaved(Ok(())) => vec![E::LoadRows {
            filter: app.games.filter.clone(),
        }],
        Message::LiveControlSaved(Err(error)) => {
            app.games.error = Some(error);
            vec![]
        }
    }
}

/// Pure `iced` widget builder for the persistent top-of-window glasses banner and optional
/// `SPEC.md` M40 mid-game restart reminder.
pub fn view_glasses(app: &App) -> Element<'_, Message> {
    let mut banner = column![text(app.glasses_banner())].spacing(6);
    if let Some(notice) = &app.glasses_notice {
        banner = banner.push(
            row![
                text(notice),
                button(text(desktop::DISMISS_NOTICE_BUTTON))
                    .on_press(Message::DismissGlassesNotice)
            ]
            .spacing(12),
        );
    }
    banner.into()
}
