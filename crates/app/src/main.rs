//! Executable entry point wiring the pure [`flat3d_app`] Elm reducer into an `iced` 0.14 window.
//!
//! Keeps window bootstrap, initial glasses probe, 1 Hz timer subscription, clipboard access, and
//! off-UI-thread [`Effect`] scheduling in a thin shell so all application logic remains
//! unit-testable through [`flat3d_app::update`] and [`flat3d_app::view_glasses`].

use flat3d_app::{engine, update, view_glasses, App, Effect, Message, Tab};
use flat3d_inject::face::desktop;
use iced::widget::{button, column, row, text};
use iced::{Element, Task};
use std::time::Duration;

/// Launches the native Wayland/X11 `iced` desktop window with an immediate glasses probe and a
/// 1-second heartbeat subscription.
fn main() -> iced::Result {
    iced::application(boot, step, view)
        .title(desktop::WINDOW_TITLE)
        .subscription(|_| {
            iced::time::every(Duration::from_secs(1))
                .map(|_| Message::Tick(flat3d_inject::sys::unix_now()))
        })
        .run()
}

/// Initializes [`App::default`] and kicks off an immediate [`Effect::LoadGlasses`] probe so the
/// persistent glasses banner populates on launch without waiting for the first 1 Hz tick.
fn boot() -> (App, Task<Message>) {
    (App::default(), run_effect(Effect::LoadGlasses))
}

/// Bridges `iced`'s `Task`-returning update signature to [`flat3d_app::update`].
fn step(app: &mut App, message: Message) -> Task<Message> {
    Task::batch(update(app, message).into_iter().map(run_effect))
}

/// Converts a declarative [`Effect`] into an asynchronous `iced` [`Task`].
///
/// [`Effect::Copy`] runs directly through `iced::clipboard::write` on the UI thread; all blocking
/// engine operations run in-process on a background worker via [`engine::off_thread`] and fall back
/// to [`engine::worker_stopped`] if the worker channel closes unexpectedly.
fn run_effect(effect: Effect) -> Task<Message> {
    match effect {
        Effect::Copy(text) => iced::clipboard::write(text),
        effect => {
            let failed = engine::worker_stopped(&effect);
            Task::perform(
                engine::off_thread(move || engine::perform(effect)),
                move |result| result.unwrap_or(failed),
            )
        }
    }
}

/// Renders the persistent glasses status banner and top tab bar above the active page view.
fn view(app: &App) -> Element<'_, Message> {
    let tabs = row(Tab::ALL.into_iter().map(|tab| {
        button(text(tab.title()))
            .on_press(Message::Select(tab))
            .into()
    }))
    .spacing(8);
    let page = match app.active {
        Tab::Setup => flat3d_app::view_setup::view(&app.setup).map(Message::Setup),
        Tab::Games => flat3d_app::view_games::view(&app.games).map(Message::Games),
        Tab::Logs => flat3d_app::view_logs::view(&app.logs).map(Message::Logs),
    };
    column![view_glasses(app), tabs, page]
        .spacing(16)
        .padding(16)
        .into()
}
