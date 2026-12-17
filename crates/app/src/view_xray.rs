//! Pure `iced` 0.14 SteamOS-dark card view for the Stereo X-Ray comfort inspector
//! ([`crate::xray_page::XrayState`]).
//!
//! Zero I/O and zero hardcoded UI prose: every user-facing string comes from
//! [`flat3d_inject::face::xray`].

use crate::theme;
use crate::xray_page::{XrayMsg, XrayState, XrayViewMode, MAX_CEILING_DEG, MIN_CEILING_DEG};
use flat3d_inject::face::xray;
use flat3d_inject::stereo_xray::{ComfortVerdict, TileZone, XrayReport};
use iced::border::Radius;
use iced::widget::{button, column, container, row, slider, text, Space};
use iced::{Alignment, Background, Border, Color, Element, Length};

/// Width of the comfort-ceiling slider in logical pixels.
const CEILING_SLIDER_WIDTH: f32 = 180.0;
/// Number of columns in the Stereo X-Ray tile grid.
const GRID_COLS: usize = 24;
/// Height of each tile cell in logical pixels.
const TILE_HEIGHT_PX: f32 = 12.0;
/// Size of each legend color swatch in logical pixels.
const SWATCH_SIZE_PX: f32 = 10.0;

/// HUD plane zone accent (`#38BDF8`).
const ZONE_HUD: Color = Color::from_rgb(0.22, 0.74, 0.97);
/// Safe depth zone accent (`theme::STATUS_READY`).
const ZONE_SAFE: Color = theme::STATUS_READY;
/// Near comfort limit zone accent (`theme::STATUS_WARN`).
const ZONE_NEAR: Color = theme::STATUS_WARN;
/// Diverged / over-limit zone accent (`theme::STATUS_ERROR`).
const ZONE_DIVERGED: Color = theme::STATUS_ERROR;
/// Left/right mismatch zone accent (`#D946EF`).
const ZONE_MISMATCH: Color = Color::from_rgb(0.85, 0.27, 0.94);

/// Renders [`XrayState`] into a SteamOS-dark `iced` [`Element`] parameterized over [`XrayMsg`].
pub fn view<'a>(state: &'a XrayState) -> Element<'a, XrayMsg> {
    let header = view_header(state);
    let controls = view_controls(state);

    let mut content = column![header, controls].spacing(14).width(Length::Fill);

    if let Some(error) = &state.error {
        content = content.push(
            container(text(error).size(13).color(theme::STATUS_ERROR))
                .padding(10)
                .width(Length::Fill)
                .style(theme::notice_banner_style),
        );
    }

    match &state.report {
        None => {
            content = content.push(
                container(text(xray::EMPTY_STATE).size(13).color(theme::TEXT_MUTED))
                    .padding(14)
                    .width(Length::Fill)
                    .style(frame_style),
            );
        }
        Some(report) => {
            content = content
                .push(view_tile_grid(&report.tiles, state.view_mode))
                .push(view_legend())
                .push(view_metric_pills(report));

            if let Some(depth) = report.recommended_depth {
                content =
                    content.push(view_recommendation_row(depth, state.target_appid.is_some()));
            }
        }
    }

    container(content)
        .padding(16)
        .width(Length::Fill)
        .style(theme::card_style(false))
        .into()
}

fn view_header<'a>(state: &'a XrayState) -> Element<'a, XrayMsg> {
    let titles = column![
        text(xray::CARD_HEADING).size(18).color(theme::TEXT_PRIMARY),
        text(xray::CARD_SUBTITLE).size(13).color(theme::TEXT_MUTED),
    ]
    .spacing(4);

    let analyze_btn = if state.busy {
        button(text(xray::ANALYZING_LABEL).size(13))
            .padding([8, 14])
            .style(theme::secondary_button_style())
    } else {
        button(text(xray::ANALYZE_BUTTON).size(13))
            .padding([8, 14])
            .style(theme::primary_button_style())
            .on_press(XrayMsg::AnalyzePressed(state.target_appid))
    };

    let mut header = row![titles, Space::new().width(Length::Fill)]
        .align_y(Alignment::Center)
        .spacing(12)
        .width(Length::Fill);

    if let Some(report) = &state.report {
        header = header.push(view_verdict_pill(report.verdict));
    }

    header.push(analyze_btn).into()
}

fn view_verdict_pill<'a>(verdict: ComfortVerdict) -> Element<'a, XrayMsg> {
    let color = verdict_color(verdict);
    let label = xray::verdict_label(verdict);
    container(text(label).size(12).color(color))
        .padding([4, 10])
        .style(theme::pill_style(color))
        .into()
}

fn verdict_color(verdict: ComfortVerdict) -> Color {
    match verdict {
        ComfortVerdict::Comfortable => theme::STATUS_READY,
        ComfortVerdict::NearLimit => theme::STATUS_WARN,
        ComfortVerdict::Diverged => theme::STATUS_ERROR,
        ComfortVerdict::SwappedEyes => theme::STATUS_ERROR,
        ComfortVerdict::Desynced => theme::TEXT_MUTED,
    }
}

fn view_controls<'a>(state: &'a XrayState) -> Element<'a, XrayMsg> {
    let ceiling_controls = row![
        text(xray::CEILING_LABEL)
            .size(13)
            .color(theme::TEXT_PRIMARY),
        slider(
            MIN_CEILING_DEG..=MAX_CEILING_DEG,
            state.ceiling_deg,
            XrayMsg::SetCeilingDeg,
        )
        .step(0.1_f32)
        .width(CEILING_SLIDER_WIDTH),
        text(xray::format_ceiling_deg(state.ceiling_deg))
            .size(13)
            .color(theme::TEXT_MUTED),
    ]
    .align_y(Alignment::Center)
    .spacing(10);

    let is_heatmap = state.view_mode == XrayViewMode::Heatmap;
    let is_lr_sync = state.view_mode == XrayViewMode::LrSync;

    let mode_buttons = row![
        button(text(xray::MODE_HEATMAP).size(13))
            .padding([6, 12])
            .style(theme::chip_button_style(is_heatmap))
            .on_press(XrayMsg::SetViewMode(XrayViewMode::Heatmap)),
        button(text(xray::MODE_LR_DIFF).size(13))
            .padding([6, 12])
            .style(theme::chip_button_style(is_lr_sync))
            .on_press(XrayMsg::SetViewMode(XrayViewMode::LrSync)),
    ]
    .align_y(Alignment::Center)
    .spacing(8);

    row![
        ceiling_controls,
        Space::new().width(Length::Fill),
        mode_buttons
    ]
    .align_y(Alignment::Center)
    .spacing(12)
    .width(Length::Fill)
    .into()
}

fn view_tile_grid<'a>(tiles: &'a [TileZone], mode: XrayViewMode) -> Element<'a, XrayMsg> {
    let mut grid = column![].spacing(2).width(Length::Fill);

    for row_tiles in tiles.chunks(GRID_COLS) {
        let mut tile_row = row![].spacing(2).width(Length::Fill);
        for &zone in row_tiles {
            let color = tile_color(zone, mode);
            let cell = container(Space::new().width(Length::Fill).height(TILE_HEIGHT_PX))
                .width(Length::Fill)
                .style(move |_theme| container::Style {
                    background: Some(Background::Color(color)),
                    border: Border {
                        color: Color::TRANSPARENT,
                        width: 0.0,
                        radius: Radius::from(2.0),
                    },
                    ..Default::default()
                });
            tile_row = tile_row.push(cell);
        }
        grid = grid.push(tile_row);
    }

    container(grid)
        .padding(6)
        .width(Length::Fill)
        .style(frame_style)
        .into()
}

fn view_legend<'a>() -> Element<'a, XrayMsg> {
    let items = [
        (ZONE_HUD, xray::LEGEND_HUD),
        (ZONE_SAFE, xray::LEGEND_SAFE),
        (ZONE_NEAR, xray::LEGEND_NEAR),
        (ZONE_DIVERGED, xray::LEGEND_DIVERGED),
        (ZONE_MISMATCH, xray::LEGEND_MISMATCH),
    ];

    let mut legend = row![]
        .align_y(Alignment::Center)
        .spacing(14)
        .width(Length::Fill);

    for (color, label) in items {
        let swatch = container(Space::new().width(SWATCH_SIZE_PX).height(SWATCH_SIZE_PX)).style(
            move |_theme| container::Style {
                background: Some(Background::Color(color)),
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: Radius::from(2.0),
                },
                ..Default::default()
            },
        );
        legend = legend.push(
            row![swatch, text(label).size(12).color(theme::TEXT_MUTED)]
                .align_y(Alignment::Center)
                .spacing(6),
        );
    }

    legend.into()
}

fn view_metric_pills<'a>(report: &'a XrayReport) -> Element<'a, XrayMsg> {
    let metrics = [
        xray::format_max_far(report),
        xray::format_hud_status(report),
        xray::format_eye_order(report).to_string(),
        xray::format_lr_sync(report),
    ];

    let mut pills = row![].align_y(Alignment::Center).spacing(8);
    for label in metrics {
        pills = pills.push(
            container(text(label).size(12).color(theme::TEXT_PRIMARY))
                .padding([4, 10])
                .style(theme::pill_style(theme::ACCENT_BLUE)),
        );
    }

    pills.into()
}

fn view_recommendation_row<'a>(depth: u32, can_apply: bool) -> Element<'a, XrayMsg> {
    let apply_btn = if can_apply {
        button(text(xray::APPLY_DEPTH_BUTTON).size(13))
            .padding([7, 14])
            .style(theme::primary_button_style())
            .on_press(XrayMsg::ApplyRecommendedDepth)
    } else {
        button(text(xray::APPLY_DEPTH_BUTTON).size(13))
            .padding([7, 14])
            .style(theme::primary_button_style())
    };

    let save_btn = if can_apply {
        button(text(xray::SAVE_PRESET_BUTTON).size(13))
            .padding([7, 14])
            .style(theme::secondary_button_style())
            .on_press(XrayMsg::SaveRecommendedPreset)
    } else {
        button(text(xray::SAVE_PRESET_BUTTON).size(13))
            .padding([7, 14])
            .style(theme::secondary_button_style())
    };

    let bar = row![
        text(xray::format_recommended_depth(depth))
            .size(13)
            .color(theme::TEXT_PRIMARY),
        Space::new().width(Length::Fill),
        apply_btn,
        save_btn,
    ]
    .align_y(Alignment::Center)
    .spacing(10)
    .width(Length::Fill);

    container(bar)
        .padding(10)
        .width(Length::Fill)
        .style(frame_style)
        .into()
}

fn zone_color(zone: TileZone) -> Color {
    match zone {
        TileZone::HudPlane => ZONE_HUD,
        TileZone::SafeDepth => ZONE_SAFE,
        TileZone::NearLimit => ZONE_NEAR,
        TileZone::Diverged => ZONE_DIVERGED,
        TileZone::Mismatch => ZONE_MISMATCH,
    }
}

fn tile_color(zone: TileZone, mode: XrayViewMode) -> Color {
    match mode {
        XrayViewMode::Heatmap => zone_color(zone),
        XrayViewMode::LrSync => match zone {
            TileZone::Mismatch => ZONE_MISMATCH,
            TileZone::HudPlane | TileZone::SafeDepth | TileZone::NearLimit | TileZone::Diverged => {
                ZONE_SAFE
            }
        },
    }
}

fn frame_style(_theme: &iced::Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(theme::BG_BASE)),
        text_color: Some(theme::TEXT_PRIMARY),
        border: Border {
            color: theme::BORDER_SUBTLE,
            width: 1.0,
            radius: Radius::from(8.0),
        },
        ..Default::default()
    }
}
