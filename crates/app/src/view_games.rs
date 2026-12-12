//! Pure `iced` widget tree for the **Games** tab ([`crate::games_page::GamesState`]).
//!
//! # Layout & Presentation Rules
//!
//! Contains zero state transitions or I/O: every widget reads borrowed fields from [`GamesState`]
//! and maps user interactions directly to [`Msg`]:
//! 1. **Status filter dropdown** (`pick_list`): `"all"` followed by the canonical status slugs in
//!    [`flat3d_inject::status::STATUSES`], emitting [`Msg::Filter`].
//! 2. **Scrollable game list**: One horizontal row per [`flat3d_inject::rows::GameRow`] showing:
//!    - Game title (`game.name`).
//!    - Engine-computed status badge (`game.status_label`) tinted by parsing `game.status_colour`
//!      (hex CSS colour string, falling back cleanly to `Color::WHITE` if unparseable).
//!    - Per-game 3D switch (`toggler(game.switch_on)`) emitting [`Msg::Switch`].
//!    - `Undo` button emitting [`Msg::UndoPressed`] to restore modified game files back to flat.
//!    - Optional `flat_reason` explanation shown inline whenever `game.plays_3d` is `false` (for
//!      example, when the 3D switch is off, the glasses are not in 3D mode, or no `works-now`
//!      recipe exists).
//! 3. **Footer feedback**: Optional last-undo `note` summary and/or `error` banner at the bottom.

use crate::games_page::{GamesState, Msg};
use flat3d_inject::status::STATUSES;
use iced::widget::{button, column, pick_list, row, scrollable, text, toggler};
use iced::{Color, Element};

/// Renders [`GamesState`] into an `iced` [`Element`] parameterized over [`Msg`].
pub fn view(s: &GamesState) -> Element<'_, Msg> {
    let statuses: Vec<String> = std::iter::once("all".to_string())
        .chain(STATUSES.iter().map(|s| (*s).to_string()))
        .collect();
    let mut rows = column![].spacing(8);
    for game in &s.rows {
        let colour = game.status_colour.parse::<Color>().unwrap_or(Color::WHITE);
        let appid = game.appid;
        let mut line = row![
            text(&game.name),
            text(&game.status_label).color(colour),
            toggler(game.switch_on).on_toggle(move |on| Msg::Switch { appid, on }),
            button("Undo").on_press(Msg::UndoPressed(game.appid)),
        ]
        .spacing(12);
        if let Some(reason) = &game.flat_reason {
            line = line.push(text(reason));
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
