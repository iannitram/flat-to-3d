//! Stateless `iced` view builder for the Desktop Mode **Setup** tab.
//!
//! Renders either initial Xreal One Pro onboarding copy (before `doctor` has run) or a `✓`/`○`
//! checklist of [`setup_page::Step`] items, followed by any transport error and the `Run doctor`
//! button (disabled without an `on_press` handler while `s.busy` is `true`).

use crate::setup_page::{self, Msg, SetupKind, SetupState};
use iced::widget::{button, column, text};
use iced::Element;

/// Builds the widget tree for [`SetupState`].
pub fn view(s: &SetupState) -> Element<'_, Msg> {
    let mut content = column![].spacing(10);
    let items = setup_page::steps(s.report.as_ref());
    if items.is_empty() {
        content = content.push(text(
            "Plug in the glasses, switch them to 3D mode (3840x1080), and run doctor to check setup.",
        ));
    } else {
        for step in items {
            let marker = if step.done { "✓" } else { "○" };
            let line = if step.hint.is_empty() {
                format!("{marker} {}", step.title)
            } else {
                format!("{marker} {} — {}", step.title, step.hint)
            };
            content = content.push(text(line));
        }
    }
    if let Some(error) = &s.error {
        content = content.push(text(error));
    }
    if s.busy {
        content = content.push(button("Run doctor"));
    } else {
        content = content.push(button("Run doctor").on_press(Msg::RunPressed(SetupKind::Doctor)));
    }
    content.into()
}
