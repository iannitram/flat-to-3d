//! Stateless `iced` SteamOS-native dark view builder for the **Setup** tab.

use crate::setup_page::{self, Msg, SetupKind, SetupState};
use crate::theme;
use flat3d_inject::api::GlassesState;
use flat3d_inject::face::desktop;
use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Length};

/// Builds the default widget tree for [`SetupState`].
pub fn view(s: &SetupState) -> Element<'_, Msg> {
    view_with_context(s, None, 0)
}

/// Builds the **Setup** view with guided onboarding context (glasses state & 3D-ready count).
pub fn view_with_context(
    s: &SetupState,
    glasses: Option<GlassesState>,
    ready_games: usize,
) -> Element<'_, Msg> {
    let doctor_ok = s.report.as_ref().map(|r| r.ok);
    let onboarding = desktop::onboarding_steps(glasses, doctor_ok, ready_games);

    let mut onboarding_col = column![text(desktop::ONBOARDING_HEADING)
        .size(16)
        .color(theme::TEXT_PRIMARY)]
    .spacing(8);

    for step in onboarding {
        let color = if step.done {
            theme::STATUS_READY
        } else {
            theme::TEXT_MUTED
        };
        let line = desktop::format_step_line(step.done, &step.title, &step.detail);
        onboarding_col = onboarding_col.push(text(line).size(13).color(color));
    }

    let onboarding_card = container(onboarding_col)
        .padding(14)
        .width(Length::Fill)
        .style(theme::card_style(false));

    let mut checks_col = column![].spacing(8);
    let items = setup_page::steps(s.report.as_ref());
    if items.is_empty() {
        checks_col = checks_col.push(text(desktop::SETUP_INTRO).size(14).color(theme::TEXT_MUTED));
    } else {
        for step in items {
            let color = if step.done {
                theme::STATUS_READY
            } else {
                theme::STATUS_WARN
            };
            checks_col = checks_col.push(
                container(
                    text(desktop::format_step_line(
                        step.done,
                        &step.title,
                        &step.hint,
                    ))
                    .size(13)
                    .color(color),
                )
                .padding(10)
                .width(Length::Fill)
                .style(theme::card_style(false)),
            );
        }
    }

    let run_btn = if s.busy {
        button(text(desktop::RUN_DOCTOR_BUTTON).size(14)).style(theme::secondary_button_style())
    } else {
        button(text(desktop::RUN_DOCTOR_BUTTON).size(14))
            .style(theme::primary_button_style())
            .on_press(Msg::RunPressed(SetupKind::Doctor))
    };

    let mut content = column![
        onboarding_card,
        row![run_btn].align_y(Alignment::Center).spacing(12),
        scrollable(checks_col).height(Length::Fill),
    ]
    .spacing(14)
    .height(Length::Fill);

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
