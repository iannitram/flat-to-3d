//! Pure `iced` widget tree for the **Logs** tab ([`crate::logs_page::LogsState`]).
//!
//! # Layout & Presentation Rules
//!
//! Renders a top control bar (`All` / `Errors` `pick_list`, `Refresh` button, `Copy` button) using
//! labels from [`flat3d_inject::face::desktop`] above a `scrollable` column of visible log lines
//! returned by [`logs_page::visible`], plus an optional bottom `error` message if log loading
//! failed. Contains zero state mutation, I/O, or hardcoded UI strings.

use crate::logs_page::{self, Filter, LogsState, Msg};
use flat3d_inject::face::desktop;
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
                [desktop::LOGS_FILTER_ALL, desktop::LOGS_FILTER_ERRORS],
                Some(match s.filter {
                    Filter::All => desktop::LOGS_FILTER_ALL,
                    Filter::Errors => desktop::LOGS_FILTER_ERRORS,
                }),
                |value| Msg::SetFilter(if value == desktop::LOGS_FILTER_ERRORS {
                    Filter::Errors
                } else {
                    Filter::All
                }),
            ),
            button(desktop::LOGS_REFRESH_BUTTON).on_press(Msg::Refresh),
            button(desktop::LOGS_COPY_BUTTON).on_press(Msg::CopyPressed)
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
