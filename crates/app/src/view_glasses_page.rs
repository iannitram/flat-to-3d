//! Pure `iced` 0.14 widget tree for the **Glasses** tab ([`crate::glasses_page::GlassesPageState`]).
//!
//! Renders three SteamOS-styled cards with zero hardcoded UI prose (every label comes from
//! [`flat3d_inject::face::desktop`]):
//! 1. **Connected Display & Profile**: Live [`GlassesState`] badge and connector detail.
//! 2. **SBS Stereo Calibration**: Interactive Left/Right eye preview panes with stereo-shifted
//!    depth bars derived from `state.test_depth`, optional alignment crosshairs, and L/R swap.
//! 3. **Xreal One Pro Host Controls**: Keep-awake toggler, brightness slider (`0..=100`),
//!    Normal 2D / Full-SBS 3D mode buttons, and host status caption.

use crate::glasses_page::{GlassesMessage, GlassesPageState};
use crate::theme;
use flat3d_inject::api::GlassesState;
use flat3d_inject::face::desktop;
use flat3d_inject::xreal_host::{FirmwareStatus, XrealDisplayMode};
use iced::border::Radius;
use iced::widget::{button, column, container, row, scrollable, slider, text, toggler, Space};
use iced::{Alignment, Background, Border, Color, Element, Length};

/// Maximum horizontal parallax shift (in logical pixels) applied to the calibration depth bar.
const MAX_PARALLAX_PX: f32 = 36.0;
/// Base inset (in logical pixels) keeping the depth bar comfortably inside each eye pane.
const BASE_INSET_PX: f32 = 40.0;
/// Width of the stereo depth bar rendered inside each eye pane.
const DEPTH_BAR_WIDTH_PX: f32 = 72.0;
/// Height of the stereo depth bar rendered inside each eye pane.
const DEPTH_BAR_HEIGHT_PX: f32 = 14.0;
/// Width of sliders in the calibration and host-control cards.
const CONTROL_SLIDER_WIDTH: f32 = 220.0;

/// Renders [`GlassesPageState`] cards without an outer scroll wrapper for composition.
pub fn view_cards<'a>(
    state: &'a GlassesPageState,
    glasses: Option<GlassesState>,
    glasses_detail: &'a str,
) -> Element<'a, GlassesMessage> {
    let profile_card = view_profile_card(glasses, glasses_detail);
    let firmware_card = view_firmware_card(state);
    let calibration_card = view_calibration_card(state);
    let host_card = view_host_card(state);

    column![profile_card, firmware_card, calibration_card, host_card]
        .spacing(16)
        .width(Length::Fill)
        .into()
}

/// Renders [`GlassesPageState`] into an `iced` [`Element`] parameterized over [`GlassesMessage`].
pub fn view<'a>(
    state: &'a GlassesPageState,
    glasses: Option<GlassesState>,
    glasses_detail: &'a str,
) -> Element<'a, GlassesMessage> {
    scrollable(view_cards(state, glasses, glasses_detail))
        .width(Length::Fill)
        .into()
}

fn view_profile_card<'a>(
    glasses: Option<GlassesState>,
    glasses_detail: &'a str,
) -> Element<'a, GlassesMessage> {
    let (badge_label, badge_color) = match glasses {
        Some(GlassesState::ThreeD) => (
            desktop::glasses_heading(GlassesState::ThreeD),
            theme::STATUS_READY,
        ),
        Some(GlassesState::Normal) => (
            desktop::glasses_heading(GlassesState::Normal),
            theme::ACCENT_BLUE,
        ),
        Some(GlassesState::NotConnected) => (
            desktop::glasses_heading(GlassesState::NotConnected),
            theme::STATUS_WARN,
        ),
        None => (desktop::GLASSES_SCANNING, theme::TEXT_MUTED),
    };

    let badge = container(text(badge_label).size(13))
        .padding([4, 10])
        .style(theme::pill_style(badge_color));

    let header = row![
        text(desktop::GLASSES_PROFILE_HEADING)
            .size(18)
            .color(theme::TEXT_PRIMARY),
        Space::new().width(Length::Fill),
        badge,
    ]
    .align_y(Alignment::Center)
    .spacing(12);

    let detail_line = glasses_detail.trim();
    let mut content = column![header].spacing(10);
    if !detail_line.is_empty() {
        content = content.push(text(detail_line).size(14).color(theme::TEXT_MUTED));
    }

    container(content)
        .padding(16)
        .width(Length::Fill)
        .style(theme::card_style(false))
        .into()
}

fn view_firmware_card(state: &GlassesPageState) -> Element<'_, GlassesMessage> {
    let check_btn = if state.firmware_loading {
        button(text(desktop::FIRMWARE_CHECKING).size(13))
            .padding([6, 12])
            .style(theme::secondary_button_style())
    } else {
        button(text(desktop::FIRMWARE_CHECK_BUTTON).size(13))
            .padding([6, 12])
            .style(theme::secondary_button_style())
            .on_press(GlassesMessage::CheckFirmware)
    };

    let header = row![
        text(desktop::FIRMWARE_HEADING)
            .size(18)
            .color(theme::TEXT_PRIMARY),
        Space::new().width(Length::Fill),
        check_btn,
    ]
    .align_y(Alignment::Center)
    .spacing(12);

    let installed_widget: Element<'_, GlassesMessage> =
        if state.firmware_loading && state.firmware.installed.is_none() {
            container(text(desktop::FIRMWARE_CHECKING).size(13))
                .padding([4, 10])
                .style(theme::pill_style(theme::TEXT_MUTED))
                .into()
        } else if state.firmware.status == FirmwareStatus::UpdateAvailable {
            if let Some(ver) = state.firmware.installed.as_deref() {
                button(text(desktop::format_firmware_installed_update(ver)).size(13))
                    .padding([6, 12])
                    .style(theme::danger_button_style())
                    .on_press(GlassesMessage::OpenFirmwareDownload)
                    .into()
            } else {
                container(text(desktop::FIRMWARE_NOT_DETECTED).size(13))
                    .padding([4, 10])
                    .style(theme::pill_style(theme::TEXT_MUTED))
                    .into()
            }
        } else if state.firmware.status == FirmwareStatus::UpToDate {
            if let Some(ver) = state.firmware.installed.as_deref() {
                row![
                    container(text(ver).size(13))
                        .padding([4, 10])
                        .style(theme::pill_style(theme::STATUS_READY)),
                    container(text(desktop::FIRMWARE_UP_TO_DATE).size(13))
                        .padding([4, 10])
                        .style(theme::pill_style(theme::STATUS_READY)),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .into()
            } else {
                container(text(desktop::FIRMWARE_NOT_DETECTED).size(13))
                    .padding([4, 10])
                    .style(theme::pill_style(theme::TEXT_MUTED))
                    .into()
            }
        } else {
            let label = state
                .firmware
                .installed
                .as_deref()
                .unwrap_or(desktop::FIRMWARE_NOT_DETECTED);
            container(text(label).size(13))
                .padding([4, 10])
                .style(theme::pill_style(theme::TEXT_MUTED))
                .into()
        };

    let installed_row = row![
        text(desktop::FIRMWARE_INSTALLED_LABEL)
            .size(14)
            .color(theme::TEXT_PRIMARY),
        installed_widget,
    ]
    .align_y(Alignment::Center)
    .spacing(10);

    let mut content = column![header, installed_row].spacing(10);

    if let Some(latest) = state.firmware.latest.as_deref() {
        let latest_text = desktop::format_firmware_latest(latest, state.firmware.source_online);
        let latest_row = row![
            text(desktop::FIRMWARE_LATEST_LABEL)
                .size(14)
                .color(theme::TEXT_PRIMARY),
            text(latest_text).size(14).color(theme::TEXT_MUTED),
        ]
        .align_y(Alignment::Center)
        .spacing(10);
        content = content.push(latest_row);
    }

    container(content)
        .padding(16)
        .width(Length::Fill)
        .style(theme::card_style(false))
        .into()
}

fn view_calibration_card(state: &GlassesPageState) -> Element<'_, GlassesMessage> {
    let header = column![
        text(desktop::CALIBRATION_HEADING)
            .size(18)
            .color(theme::TEXT_PRIMARY),
        text(desktop::CALIBRATION_SUBTITLE)
            .size(13)
            .color(theme::TEXT_MUTED),
    ]
    .spacing(4);

    let mut content = column![header].spacing(14);

    if state.sbs_preview_active {
        let left_is_primary = !state.swap_eyes;
        let left_label = if left_is_primary {
            desktop::CALIBRATION_LEFT_EYE
        } else {
            desktop::CALIBRATION_RIGHT_EYE
        };
        let right_label = if left_is_primary {
            desktop::CALIBRATION_RIGHT_EYE
        } else {
            desktop::CALIBRATION_LEFT_EYE
        };

        let left_pane = view_eye_pane(
            left_label,
            left_is_primary,
            state.test_depth,
            state.show_crosshair,
        );
        let right_pane = view_eye_pane(
            right_label,
            !left_is_primary,
            state.test_depth,
            state.show_crosshair,
        );

        content = content.push(row![left_pane, right_pane].spacing(12).width(Length::Fill));
    }

    let depth_row = row![
        text(desktop::CALIBRATION_DEPTH_LABEL)
            .size(14)
            .color(theme::TEXT_PRIMARY),
        slider(0.0..=1.0, state.test_depth, GlassesMessage::SetTestDepth)
            .step(0.05_f32)
            .width(CONTROL_SLIDER_WIDTH),
        text(desktop::format_depth_percent(state.test_depth))
            .size(13)
            .color(theme::TEXT_MUTED),
    ]
    .align_y(Alignment::Center)
    .spacing(12);

    let toggles_row = row![
        toggler(state.show_crosshair)
            .label(desktop::CALIBRATION_CROSSHAIR_LABEL)
            .on_toggle(GlassesMessage::ToggleCrosshair),
        Space::new().width(16),
        toggler(state.swap_eyes)
            .label(desktop::CALIBRATION_SWAP_LABEL)
            .on_toggle(GlassesMessage::ToggleSwapEyes),
    ]
    .align_y(Alignment::Center)
    .spacing(12);

    content = content.push(depth_row).push(toggles_row);

    container(content)
        .padding(16)
        .width(Length::Fill)
        .style(theme::card_style(false))
        .into()
}

fn view_eye_pane<'a>(
    label: &'a str,
    is_left: bool,
    test_depth: f32,
    show_crosshair: bool,
) -> Element<'a, GlassesMessage> {
    let shift = test_depth.clamp(0.0, 1.0) * MAX_PARALLAX_PX;
    let bar_offset = if is_left {
        BASE_INSET_PX + shift
    } else {
        (BASE_INSET_PX - shift).max(4.0)
    };
    let bar_color = if is_left {
        theme::ACCENT_BLUE
    } else {
        theme::STATUS_READY
    };

    let depth_bar = container(
        Space::new()
            .width(DEPTH_BAR_WIDTH_PX)
            .height(DEPTH_BAR_HEIGHT_PX),
    )
    .style(move |_theme| container::Style {
        background: Some(Background::Color(bar_color)),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: Radius::from(6.0),
        },
        ..Default::default()
    });

    let shifted_bar_row = row![Space::new().width(Length::Fixed(bar_offset)), depth_bar]
        .align_y(Alignment::Center)
        .width(Length::Fill);

    let mut pane_col = column![
        text(label).size(13).color(theme::TEXT_MUTED),
        Space::new().height(8),
        shifted_bar_row,
    ]
    .spacing(8)
    .width(Length::Fill);

    if show_crosshair {
        let crosshair = row![
            Space::new().width(Length::Fill),
            container(Space::new().width(24.0).height(2.0)).style(|_theme| container::Style {
                background: Some(Background::Color(theme::TEXT_MUTED)),
                ..Default::default()
            }),
            Space::new().width(Length::Fill),
        ]
        .align_y(Alignment::Center)
        .width(Length::Fill);
        pane_col = pane_col.push(Space::new().height(4)).push(crosshair);
    }

    container(pane_col)
        .padding(12)
        .width(Length::Fill)
        .style(theme::eye_pane_style(is_left))
        .into()
}

fn view_host_card(state: &GlassesPageState) -> Element<'_, GlassesMessage> {
    let mut header = row![text(desktop::XREAL_HOST_HEADING)
        .size(18)
        .color(theme::TEXT_PRIMARY)]
    .align_y(Alignment::Center)
    .spacing(10);

    if state.host.wearing.is_some() || state.host.temperature_c.is_some() {
        header = header.push(Space::new().width(Length::Fill));
        if let Some(worn) = state.host.wearing {
            let label = if worn {
                desktop::HOST_TELEMETRY_WEARING
            } else {
                desktop::HOST_TELEMETRY_DESK
            };
            let color = if worn {
                theme::STATUS_READY
            } else {
                theme::TEXT_MUTED
            };
            header = header.push(
                container(text(label).size(12))
                    .padding([3, 8])
                    .style(theme::pill_style(color)),
            );
        }
        if let Some(temp_c) = state.host.temperature_c {
            header = header.push(
                container(text(desktop::format_temperature_c(temp_c)).size(12))
                    .padding([3, 8])
                    .style(theme::pill_style(theme::ACCENT_BLUE)),
            );
        }
    }

    let keep_awake = toggler(state.host.keep_awake)
        .label(desktop::XREAL_KEEP_AWAKE_LABEL)
        .on_toggle(GlassesMessage::SetKeepAwake);

    let screen_toggle = toggler(state.host.screen_enabled)
        .label(desktop::HOST_SCREEN_ENABLE_LABEL)
        .on_toggle(GlassesMessage::SetScreenEnabled);

    let recenter_btn = button(text(desktop::HOST_RECENTER_BUTTON).size(13))
        .padding([6, 12])
        .style(theme::secondary_button_style())
        .on_press(GlassesMessage::Recenter);

    let toggles_row = row![
        keep_awake,
        Space::new().width(12),
        screen_toggle,
        Space::new().width(Length::Fill),
        recenter_btn
    ]
    .align_y(Alignment::Center)
    .spacing(10);

    let brightness_row = row![
        text(desktop::XREAL_BRIGHTNESS_LABEL)
            .size(14)
            .color(theme::TEXT_PRIMARY),
        slider(
            0u8..=100u8,
            state.host.brightness,
            GlassesMessage::SetBrightness
        )
        .width(CONTROL_SLIDER_WIDTH),
        text(desktop::format_percent(state.host.brightness))
            .size(13)
            .color(theme::TEXT_MUTED),
    ]
    .align_y(Alignment::Center)
    .spacing(12);

    let color_temp_row = row![
        text(desktop::HOST_COLOR_TEMP_LABEL)
            .size(14)
            .color(theme::TEXT_PRIMARY),
        slider(
            0u8..=8u8,
            state.host.color_temp,
            GlassesMessage::SetColorTemp
        )
        .width(CONTROL_SLIDER_WIDTH),
        text(desktop::format_color_temp(state.host.color_temp))
            .size(13)
            .color(theme::TEXT_MUTED),
    ]
    .align_y(Alignment::Center)
    .spacing(12);

    let dimmer_row = row![
        text(desktop::HOST_DIMMER_LABEL)
            .size(14)
            .color(theme::TEXT_PRIMARY),
        button(text(desktop::HOST_DIMMER_CLEAR).size(13))
            .padding([6, 12])
            .style(theme::chip_button_style(state.host.dimmer == 0))
            .on_press(GlassesMessage::SetDimmer(0)),
        button(text(desktop::HOST_DIMMER_SHADE).size(13))
            .padding([6, 12])
            .style(theme::chip_button_style(state.host.dimmer == 1))
            .on_press(GlassesMessage::SetDimmer(1)),
        button(text(desktop::HOST_DIMMER_THEATRE).size(13))
            .padding([6, 12])
            .style(theme::chip_button_style(state.host.dimmer == 2))
            .on_press(GlassesMessage::SetDimmer(2)),
    ]
    .align_y(Alignment::Center)
    .spacing(8);

    let is_2d = state.host.display_mode == XrealDisplayMode::Normal2d;
    let is_3d = state.host.display_mode == XrealDisplayMode::Stereo3d;

    let mode_buttons = row![
        button(text(desktop::XREAL_MODE_2D_BUTTON).size(14))
            .padding([8, 16])
            .style(theme::chip_button_style(is_2d))
            .on_press(GlassesMessage::RequestMode(XrealDisplayMode::Normal2d)),
        button(text(desktop::XREAL_MODE_3D_BUTTON).size(14))
            .padding([8, 16])
            .style(theme::chip_button_style(is_3d))
            .on_press(GlassesMessage::RequestMode(XrealDisplayMode::Stereo3d)),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    let mut content = column![
        header,
        toggles_row,
        brightness_row,
        color_temp_row,
        dimmer_row,
        mode_buttons
    ]
    .spacing(14);

    let host_detail = state.host.detail.trim();
    if !host_detail.is_empty() {
        content = content.push(text(host_detail).size(13).color(theme::TEXT_MUTED));
    }

    container(content)
        .padding(16)
        .width(Length::Fill)
        .style(theme::card_style(false))
        .into()
}
