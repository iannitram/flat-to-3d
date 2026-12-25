//! Pure `iced` SteamOS-native dark card view for the **Games** tab ([`crate::games_page::GamesState`]).

use crate::games_page::{GamesState, Msg};
use crate::theme;
use flat3d_inject::face::{desktop, xray};
use iced::widget::{
    button, column, container, pick_list, row, scrollable, slider, text, text_input, toggler, Space,
};
use iced::{Alignment, Element, Length};

const DEPTH_SLIDER_WIDTH: f32 = 210.0;
const PRESET_INPUT_WIDTH: f32 = 150.0;

/// Renders [`GamesState`] into a styled `iced` [`Element`] with optional gamepad focus index.
pub fn view(s: &GamesState) -> Element<'_, Msg> {
    view_with_context(s, None, false)
}

/// Renders [`GamesState`] highlighting `focused_index` for keyboard/gamepad navigation.
pub fn view_with_focus(s: &GamesState, focused_index: Option<usize>) -> Element<'_, Msg> {
    view_with_context(s, focused_index, false)
}

/// Renders [`GamesState`] with active-session awareness so the single `3D` toggle reflects live
/// in-game `F8` transitions while a game is running (`#553`, ruling 80).
pub fn view_with_context(
    s: &GamesState,
    focused_index: Option<usize>,
    game_running: bool,
) -> Element<'_, Msg> {
    let filter_choices = desktop::status_filter_choices();
    let selected_choice = desktop::StatusFilterChoice {
        slug: s.filter.clone(),
    };
    let mut cards = column![].spacing(12).width(Length::Fill);

    for (idx, game) in s.rows.iter().enumerate() {
        let accent = theme::status_color(&game.status_colour);
        let appid = game.appid;
        let store_key = desktop::steam_preset_key(appid);
        let store_label = desktop::store_badge_label(&store_key);
        let monogram = desktop::game_monogram(&game.name);
        let is_focused = focused_index == Some(idx);
        let advanced_open = s.expanded_advanced.contains(&appid);

        let cover_tile = container(text(monogram).size(20).color(theme::TEXT_PRIMARY))
            .width(56)
            .height(72)
            .center_x(56)
            .center_y(72)
            .style(theme::cover_art_tile_style(accent));

        let status_pill = container(text(&game.status_label).size(12).color(accent))
            .padding([3, 8])
            .style(theme::pill_style(accent));

        let store_pill = container(text(store_label).size(12).color(theme::ACCENT_BLUE))
            .padding([3, 8])
            .style(theme::pill_style(theme::ACCENT_BLUE));

        let prelaunch_on = game.switch_on;
        let unified_3d_on = if game_running && prelaunch_on {
            game.stereo_3d
        } else {
            prelaunch_on
        };

        let mut header_row = row![
            column![
                text(&game.name).size(17).color(theme::TEXT_PRIMARY),
                row![store_pill, status_pill].spacing(6),
            ]
            .spacing(6),
            Space::new().width(Length::Fill),
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        if appid > 0 {
            header_row = header_row.push(
                button(text(desktop::PLAY_BUTTON).size(13))
                    .style(theme::primary_button_style())
                    .on_press(Msg::PlayPressed(appid)),
            );
        }

        header_row = header_row.push(
            toggler(unified_3d_on)
                .label(desktop::STEREO_3D_LABEL)
                .on_toggle(move |on| {
                    if game_running && prelaunch_on {
                        Msg::Stereo3d { appid, on }
                    } else {
                        Msg::Switch { appid, on }
                    }
                }),
        );

        let adv_label = if advanced_open {
            desktop::ADVANCED_HIDE_BUTTON
        } else {
            desktop::ADVANCED_SHOW_BUTTON
        };
        header_row = header_row.push(
            button(text(adv_label).size(12))
                .style(theme::secondary_button_style())
                .on_press(Msg::ToggleAdvanced(appid)),
        );

        let mut details = column![header_row].spacing(10).width(Length::Fill);

        let (outcome, outcome_ready) = desktop::desktop_row_outcome(game);
        if !outcome.is_empty() {
            let outcome_color = if outcome_ready {
                theme::STATUS_READY
            } else {
                theme::TEXT_MUTED
            };
            details = details.push(text(outcome).size(13).color(outcome_color));
        }

        if desktop::shows_live_controls(game) {
            let mut controls_row = row![text(desktop::format_depth_label(game.depth))
                .size(13)
                .color(theme::TEXT_PRIMARY)]
            .spacing(12)
            .align_y(Alignment::Center);
            if game.depth_min < game.depth_max {
                controls_row = controls_row.push(
                    slider(game.depth_min..=game.depth_max, game.depth, move |depth| {
                        Msg::Depth { appid, depth }
                    })
                    .width(DEPTH_SLIDER_WIDTH),
                );
            }
            details = details.push(controls_row);
        }

        if advanced_open {
            if desktop::shows_live_controls(game) {
                let presets = s.presets_for(appid);
                let mut preset_row = row![text(desktop::PRESETS_LABEL)
                    .size(13)
                    .color(theme::TEXT_MUTED)]
                .spacing(6)
                .align_y(Alignment::Center);
                for preset in presets {
                    let label = desktop::format_preset_label(&preset.name, preset.depth);
                    preset_row = preset_row.push(
                        button(text(label).size(12))
                            .style(theme::chip_button_style(false))
                            .on_press(Msg::ApplyPreset { appid, preset }),
                    );
                }
                let draft_val = s
                    .preset_drafts
                    .get(&appid)
                    .map(String::as_str)
                    .unwrap_or_default();
                let preset_edit_row = row![
                    text_input(desktop::PRESET_NAME_PLACEHOLDER, draft_val)
                        .on_input(move |name| Msg::PresetDraftChanged { appid, name })
                        .on_submit(Msg::SavePreset(appid))
                        .width(PRESET_INPUT_WIDTH),
                    button(text(desktop::SAVE_PRESET_BUTTON).size(12))
                        .style(theme::primary_button_style())
                        .on_press(Msg::SavePreset(appid)),
                    button(text(desktop::RESET_PRESETS_BUTTON).size(12))
                        .style(theme::secondary_button_style())
                        .on_press(Msg::ResetPresets(appid)),
                ]
                .spacing(8)
                .align_y(Alignment::Center);

                details = details.push(preset_row).push(preset_edit_row);
            }

            let mut actions_row = row![].spacing(8).align_y(Alignment::Center);
            if game.has_recipe {
                actions_row = actions_row.push(
                    button(text(xray::GAME_ANALYZE_BUTTON).size(12))
                        .style(theme::secondary_button_style())
                        .on_press(Msg::AnalyzeGame(appid)),
                );
            }
            actions_row = actions_row.push(
                button(text(desktop::UNDO_BUTTON).size(12))
                    .style(theme::danger_button_style())
                    .on_press(Msg::UndoPressed(appid)),
            );
            details = details.push(actions_row);
        }

        let card = container(
            row![cover_tile, details]
                .spacing(14)
                .align_y(Alignment::Start),
        )
        .padding(14)
        .width(Length::Fill)
        .style(theme::card_style(is_focused));

        cards = cards.push(card);
    }

    let filter_bar = row![pick_list(filter_choices, Some(selected_choice), |choice| {
        Msg::Filter(choice.slug)
    })]
    .spacing(12)
    .align_y(Alignment::Center);

    let mut content = column![filter_bar, scrollable(cards).height(Length::Fill)]
        .spacing(14)
        .height(Length::Fill);

    if let Some(note) = &s.note {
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
