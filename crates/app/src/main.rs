//! Executable entry point wiring the pure [`flat3d_app`] Elm reducer into an `iced` 0.14 window.
//!
//! Keeps window bootstrap, 1 Hz timer subscription, clipboard access, and off-UI-thread [`Effect`]
//! scheduling in a thin ~45-line shell so all application logic remains unit-testable through
//! [`flat3d_app::update`].

use flat3d_app::{engine, update, App, Effect, Message, Tab};
use iced::widget::{button, column, row, text};
use iced::{Element, Task};
use std::time::Duration;

/// Launches the native Wayland/X11 `iced` desktop window with a 1-second heartbeat subscription.
fn main() -> iced::Result {
    iced::application(App::default, step, view)
        .title("Flat to 3D")
        .subscription(|_| {
            iced::time::every(Duration::from_secs(1))
                .map(|_| Message::Tick(flat3d_inject::sys::unix_now()))
        })
        .run()
}

/// Bridges `iced`'s `Task`-returning update signature to [`flat3d_app::update`].
fn step(app: &mut App, message: Message) -> Task<Message> {
    Task::batch(update(app, message).into_iter().map(run_effect))
}

/// Converts a declarative [`Effect`] into an asynchronous `iced` [`Task`].
///
/// [`Effect::Copy`] runs directly through `iced::clipboard::write` on the UI thread; all blocking
/// engine/CLI operations run on a dedicated background worker via [`engine::off_thread`] and fall
/// back to [`engine::worker_stopped`] if the worker thread panics and drops its channel sender.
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

/// Renders the persistent top tab bar above the currently selected page view.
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
    column![tabs, page].spacing(16).padding(16).into()
}
