//! Pure `iced` widget tree for the **Games** tab ([`crate::games_page::GamesState`]).
//!
//! # Layout & Presentation Rules
//!
//! Contains zero state transitions, I/O, or hardcoded UI prose: every widget reads borrowed fields
//! from [`GamesState`] and [`flat3d_inject::face::desktop`], mapping user interactions directly to
//! [`Msg`]:
//! 1. **Status filter dropdown** (`pick_list`): [`desktop::status_filter_options`] (`"all"`
//!    followed by [`flat3d_inject::status::STATUSES`]), emitting [`Msg::Filter`].
//! 2. **Scrollable game list**: One horizontal row per [`flat3d_inject::rows::GameRow`] showing:
//!    - Game title (`game.name`).
//!    - Engine-computed status badge (`game.status_label`) tinted by parsing `game.status_colour`
//!      (hex CSS colour string, falling back cleanly to `Color::WHITE` if unparseable).
//!    - Per-game 3D switch (`toggler(game.switch_on)`) emitting [`Msg::Switch`].
//!    - `Undo` button ([`desktop::UNDO_BUTTON`]) emitting [`Msg::UndoPressed`] to restore modified
//!      game files back to flat.
//!    - Engine-computed 3D-or-flat launch outcome ([`desktop::row_outcome_label`]): shows
//!      [`desktop::PLAYS_IN_3D_LABEL`] (`"Plays in 3D"`) when `game.plays_3d` is `true`, or
//!      `game.flat_reason` from `flat3d_inject::launch_decision` when the game would launch flat.
//! 3. **Footer feedback**: Optional last-undo `note` summary and/or `error` banner at the bottom.

use crate::games_page::{GamesState, Msg};
use flat3d_inject::face::desktop;
use iced::widget::{button, column, pick_list, row, scrollable, text, toggler};
use iced::{Color, Element};

/// Renders [`GamesState`] into an `iced` [`Element`] parameterized over [`Msg`].
pub fn view(s: &GamesState) -> Element<'_, Msg> {
    let statuses = desktop::status_filter_options();
    let mut rows = column![].spacing(8);
    for game in &s.rows {
        let colour = game.status_colour.parse::<Color>().unwrap_or(Color::WHITE);
        let appid = game.appid;
        let mut line = row![
            text(&game.name),
            text(&game.status_label).color(colour),
            toggler(game.switch_on).on_toggle(move |on| Msg::Switch { appid, on }),
            button(desktop::UNDO_BUTTON).on_press(Msg::UndoPressed(game.appid)),
        ]
        .spacing(12);
        let outcome = desktop::row_outcome_label(game);
        if !outcome.is_empty() {
            line = line.push(text(outcome));
        }
        rows = rows.push(line);
    }
    let mut content = column![
        pick_list(statuses, Some(s.filter.clone()), Msg::Filter),
        scrollable(rows)
    ]
    .spacing(12);
    if let Some(note) = &s.note {
        content = content.push(text(note));
    }
    if let Some(error) = &s.error {
        content = content.push(text(error));
    }
    content.into()
}
