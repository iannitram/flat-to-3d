//! Pure `iced` widget tree for the **Logs** tab ([`crate::logs_page::LogsState`]).
//!
//! # Layout & Presentation Rules
//!
//! Renders a top control bar (`All` / `Errors` `pick_list`, `Refresh` button, `Copy` button) above
//! a `scrollable` column of visible log lines returned by [`logs_page::visible`], plus an optional
//! bottom `error` message if log loading failed. Contains zero state mutation or I/O.

use crate::logs_page::{self, Filter, LogsState, Msg};
use iced::widget::{button, column, pick_list, row, scrollable, text};
use iced::Element;

/// Renders [`LogsState`] into an `iced` [`Element`] parameterized over [`Msg`].
pub fn view(s: &LogsState) -> Element<'_, Msg> {
    let lines = logs_page::visible(s)
        .into_iter()
        .fold(column![].spacing(4), |col, line| col.push(text(line)));
    let content = column![
        row![
            pick_list(
                ["All", "Errors"],
                Some(match s.filter {
                    Filter::All => "All",
                    Filter::Errors => "Errors",
                }),
                |value| Msg::SetFilter(if value == "Errors" {
                    Filter::Errors
                } else {
                    Filter::All
                }),
            ),
            button("Refresh").on_press(Msg::Refresh),
            button("Copy").on_press(Msg::CopyPressed)
        ]
        .spacing(8),
        scrollable(lines),
    ]
    .spacing(12);
    if let Some(error) = &s.error {
        content.push(text(error)).into()
    } else {
        content.into()
    }
}
