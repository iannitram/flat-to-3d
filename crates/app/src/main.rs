//! Executable entry point wiring the pure [`flat3d_app`] Elm reducer into an `iced` 0.14 window.

use flat3d_app::gamepad::NavAction;
use flat3d_app::{engine, theme, update, view_shell, App, Effect, Message};
use flat3d_inject::face::desktop;
use iced::event::{self, Event, Status};
use iced::keyboard::{self, key::Named, Key};
use iced::{Subscription, Task};
use std::time::Duration;

/// Launches the native Wayland/X11 `iced` desktop window with custom SteamOS dark theme,
/// immediate probes, 1 Hz heartbeat, keyboard nav, and Linux gamepad navigation.
fn main() -> iced::Result {
    iced::application(boot, step, view_shell)
        .title(desktop::WINDOW_TITLE)
        .theme(|_: &App| theme::app_theme())
        .subscription(subscription)
        .run()
}

fn boot() -> (App, Task<Message>) {
    (
        App::default(),
        Task::batch([
            run_effect(Effect::LoadGlasses),
            run_effect(Effect::LoadHostPrefs),
            run_effect(Effect::LoadPresets),
            run_effect(Effect::CheckFirmware),
            run_effect(Effect::SyncSteamBoot),
            run_effect(Effect::LoadRows {
                filter: desktop::WORKS_NOW_FILTER.into(),
            }),
        ]),
    )
}

fn step(app: &mut App, message: Message) -> Task<Message> {
    Task::batch(update(app, message).into_iter().map(run_effect))
}

fn subscription(_app: &App) -> Subscription<Message> {
    let tick = iced::time::every(Duration::from_secs(1))
        .map(|_| Message::Tick(flat3d_inject::sys::unix_now()));
    let keys = event::listen_with(|evt, status, _window| {
        if status == Status::Captured {
            return None;
        }
        match evt {
            Event::Keyboard(keyboard::Event::KeyPressed { key, .. }) => {
                map_key(&key).map(Message::Nav)
            }
            _ => None,
        }
    });
    let pad = engine::gamepad_subscription().map(Message::Nav);
    Subscription::batch([tick, keys, pad])
}

fn map_key(key: &Key) -> Option<NavAction> {
    match key {
        Key::Named(Named::ArrowUp) => Some(NavAction::Up),
        Key::Named(Named::ArrowDown) => Some(NavAction::Down),
        Key::Named(Named::ArrowLeft) => Some(NavAction::Left),
        Key::Named(Named::ArrowRight) => Some(NavAction::Right),
        Key::Named(Named::Enter) => Some(NavAction::Confirm),
        Key::Named(Named::Escape) => Some(NavAction::Back),
        Key::Named(Named::PageUp) => Some(NavAction::PrevTab),
        Key::Named(Named::PageDown) => Some(NavAction::NextTab),
        Key::Named(Named::F9) => Some(NavAction::ToggleSbs),
        _ => None,
    }
}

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
