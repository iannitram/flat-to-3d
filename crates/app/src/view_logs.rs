//! Pure `iced` SteamOS-native dark view for the **Logs** tab ([`crate::logs_page::LogsState`]).

use crate::logs_page::{self, Filter, LogsState, Msg};
use crate::theme;
use flat3d_inject::face::desktop;
use iced::widget::{button, column, container, pick_list, row, scrollable, text, text_input};
use iced::{Alignment, Element, Length};

const SEARCH_INPUT_WIDTH: f32 = 220.0;

/// Renders [`LogsState`] into an `iced` [`Element`] parameterized over [`Msg`].
pub fn view(s: &LogsState) -> Element<'_, Msg> {
    let lines = logs_page::visible(s).into_iter().fold(
        column![].spacing(4).width(Length::Fill),
        |col, line| {
            let color = if flat3d_inject::face::logs::is_error_line(line) {
                theme::STATUS_ERROR
            } else {
                theme::TEXT_PRIMARY
            };
            col.push(text(line).size(12).color(color))
        },
    );

    let toolbar = row![
        text_input(desktop::LOGS_SEARCH_PLACEHOLDER, &s.search)
            .on_input(Msg::SetSearch)
            .width(SEARCH_INPUT_WIDTH),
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
        if s.loading {
            button(text(desktop::LOGS_REFRESH_BUTTON).size(13))
                .style(theme::secondary_button_style())
        } else {
            button(text(desktop::LOGS_REFRESH_BUTTON).size(13))
                .style(theme::secondary_button_style())
                .on_press(Msg::Refresh)
        },
        if logs_page::visible(s).is_empty() {
            button(text(desktop::LOGS_COPY_BUTTON).size(13)).style(theme::secondary_button_style())
        } else {
            button(text(desktop::LOGS_COPY_BUTTON).size(13))
                .style(theme::secondary_button_style())
                .on_press(Msg::CopyPressed)
        },
        button(text(desktop::EXPORT_BUNDLE_BUTTON).size(13))
            .style(theme::primary_button_style())
            .on_press(Msg::ExportPressed),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let log_box = container(scrollable(lines).height(Length::Fill))
        .padding(12)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(theme::card_style(false));

    let mut content = column![toolbar, log_box].spacing(12).height(Length::Fill);

    if let Some(note) = &s.export_note {
        content = content.push(
            container(text(note).size(13).color(theme::STATUS_READY))
                .padding(10)
                .width(Length::Fill)
                .style(theme::card_style(false)),
        );
    }
    if let Some(error) = &s.error {
        content = content.push(
            container(text(error).size(13).color(theme::STATUS_ERROR))
                .padding(10)
                .width(Length::Fill)
                .style(theme::notice_banner_style),
        );
    }
    content.into()
}
