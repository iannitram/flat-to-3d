//! Stateless `iced` view builder for the Desktop Mode **Setup** tab.
//!
//! Renders either engine-supplied onboarding copy ([`desktop::SETUP_INTRO`] before `doctor` has
//! run) or a `✓`/`○` checklist of [`setup_page::Step`] items formatted by
//! [`desktop::format_step_line`], followed by any error banner and the `Run doctor` button
//! (disabled without an `on_press` handler while `s.busy` is `true`).

use crate::setup_page::{self, Msg, SetupKind, SetupState};
use flat3d_inject::face::desktop;
use iced::widget::{button, column, text};
use iced::Element;

/// Builds the widget tree for [`SetupState`].
pub fn view(s: &SetupState) -> Element<'_, Msg> {
    let mut content = column![].spacing(10);
    let items = setup_page::steps(s.report.as_ref());
    if items.is_empty() {
        content = content.push(text(desktop::SETUP_INTRO));
    } else {
        for step in items {
            content = content.push(text(desktop::format_step_line(
                step.done,
                &step.title,
                &step.hint,
            )));
        }
    }
    if let Some(error) = &s.error {
        content = content.push(text(error));
    }
    if s.busy {
        content = content.push(button(desktop::RUN_DOCTOR_BUTTON));
    } else {
        content = content
            .push(button(desktop::RUN_DOCTOR_BUTTON).on_press(Msg::RunPressed(SetupKind::Doctor)));
    }
    content.into()
}
