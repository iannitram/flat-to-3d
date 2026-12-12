//! Pure state-machine core for the Desktop Mode `flat3d-app` GUI (`iced` 0.14).
//!
//! # Architectural Role & Elm-Style Purity
//!
//! `flat3d-app` is the SteamOS Desktop Mode (KDE Plasma) companion face for Flat to 3D. Every
//! domain rule — Steam VDF catalog discovery, `.recipe` parsing, per-game switch storage, undo
//! journaling, and `doctor` diagnostics — lives inside `crates/engine` (`flat3d_inject`). This
//! crate owns only UI state transitions and widget layout across three tabs:
//!
//! 1. **[`Tab::Setup`]** ([`setup_page`], [`view_setup`]): Runs `flat3d-inject doctor` and
//!    renders per-check readiness markers and actionable remediation hints.
//! 2. **[`Tab::Games`]** ([`games_page`], [`view_games`]): Displays installed games sorted by
//!    stereo status (`works-now` first), lets the user filter by status, toggle per-game 3D
//!    switches, and invoke `undo` to restore untouched game folders/prefixes.
//! 3. **[`Tab::Logs`]** ([`logs_page`], [`view_logs`]): Tails recent `flat3d-run` launch-wrapper
//!    and session lines with an errors-only toggle and clipboard copy.
//!
//! # Strict I/O Boundary (`step_app_io` & `tests/app_wiring.rs`)
//!
//! All state transitions in [`update`] and the `*_page` modules are **100% pure and synchronous**:
//! [`update`] mutates [`App`] in place and returns declarative [`Effect`] values. Only
//! [`crate::engine`] is permitted to perform filesystem, subprocess, or worker-thread operations
//! (enforced in CI by `tools/check.sh`'s `app-io` step and `crates/app/tests/app_wiring.rs`).

pub mod engine;
pub mod games_page;
pub mod logs_page;
pub mod setup_page;
pub mod view_games;
pub mod view_logs;
pub mod view_setup;

/// Top-level navigation tab in the Desktop Mode window.
///
/// Defaults to [`Tab::Setup`] so first-time users immediately see display readiness instructions
/// and the `Run doctor` button when opening the AppImage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    /// Readiness checks and `doctor` diagnostic runner.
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

    /// Human-readable button label for the navigation bar.
    pub fn title(self) -> &'static str {
        match self {
            Tab::Setup => "Setup",
            Tab::Games => "Games",
            Tab::Logs => "Logs",
        }
    }

    /// Fallback copy retained for layout harness tests before a page has loaded data.
    pub fn placeholder(self) -> &'static str {
        match self {
            Tab::Setup => "Setup: placeholder. The page is not built yet.",
            Tab::Games => "Games: placeholder. The page is not built yet.",
            Tab::Logs => "Logs: placeholder. The page is not built yet.",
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
    /// Sub-state for [`Tab::Games`].
    pub games: games_page::GamesState,
    /// Sub-state for [`Tab::Setup`].
    pub setup: setup_page::SetupState,
    /// Sub-state for [`Tab::Logs`].
    pub logs: logs_page::LogsState,
}

/// Top-level Elm event union dispatched by widgets, timer subscriptions, and completed effects.
#[derive(Debug, Clone)]
pub enum Message {
    /// User clicked one of the top-level navigation tabs.
    Select(Tab),
    /// Periodic 1 Hz heartbeat carrying the current Unix timestamp in seconds.
    Tick(u64),
    /// Event scoped to the Games tab ([`games_page::Msg`]).
    Games(games_page::Msg),
    /// Event scoped to the Setup tab ([`setup_page::Msg`]).
    Setup(setup_page::Msg),
    /// Event scoped to the Logs tab ([`logs_page::Msg`]).
    Logs(logs_page::Msg),
    /// Completion callback from [`Effect::SetSwitch`] (`Ok(())` triggers a row reload so
    /// `plays_3d` and `flat_reason` reflect the persisted switch).
    SwitchSaved(Result<(), String>),
}

/// Declarative side-effect description returned by [`update`] and executed by `main.rs` via
/// [`crate::engine`].
///
/// Modeling side effects as `Eq`-comparable values allows integration tests (`tests/app_wiring.rs`)
/// to verify exact CLI invocations and reload triggers without spawning processes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Fetch sorted, filtered [`flat3d_inject::face::rows::GameRow`] entries (`rows --filter <f>`).
    LoadRows { filter: String },
    /// Persist a per-game 3D switch change (`switch set <appid> on|off`).
    SetSwitch { appid: u32, on: bool },
    /// Reverse all journaled route changes for `<appid>` (`undo <appid>`).
    Undo(u32),
    /// Run a Setup diagnostic command (`doctor`).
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
/// - Switching to [`Tab::Games`] immediately queues [`Effect::LoadRows`] with the active filter;
///   switching to [`Tab::Logs`] immediately queues [`Effect::LoadLogs`]; switching to
///   [`Tab::Setup`] leaves any prior [`flat3d_inject::api::DoctorReport`] on screen until the user
///   presses `Run doctor`.
/// - The 1 Hz [`Message::Tick`] updates `now`/`ticks` and auto-refreshes logs only while
///   [`Tab::Logs`] is active, avoiding idle subprocess churn on other tabs.
/// - When [`Message::SwitchSaved`] succeeds, rows are reloaded so engine-computed `plays_3d` and
///   `flat_reason` fields stay authoritative over optimistic UI toggles.
pub fn update(app: &mut App, message: Message) -> Vec<Effect> {
    use Effect as E;
    match message {
        Message::Select(tab) => {
            app.active = tab;
            match tab {
                Tab::Games => vec![E::LoadRows {
                    filter: app.games.filter.clone(),
                }],
                Tab::Logs => vec![E::LoadLogs],
                Tab::Setup => vec![],
            }
        }
        Message::Tick(now) => {
            app.now = now;
            app.ticks += 1;
            if app.active == Tab::Logs {
                vec![E::LoadLogs]
            } else {
                vec![]
            }
        }
        Message::Games(message) => games_page::update(&mut app.games, message)
            .map(|a| match a {
                games_page::Action::LoadRows { filter } => E::LoadRows { filter },
                games_page::Action::SetSwitch { appid, on } => E::SetSwitch { appid, on },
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
    }
}
