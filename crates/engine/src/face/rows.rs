use crate::api::Game;
use crate::status::{filter_by_status, sort_games, status_colour, status_label};
use crate::switches::Settings;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GameRow {
    pub appid: u32,
    pub name: String,
    pub status: String,
    pub status_label: String,
    pub status_colour: String,
    pub switch_on: bool,
    pub plays_3d: bool,
    pub flat_reason: Option<String>,
}

pub fn flat_reason(
    glasses_3d: bool,
    switch_on: bool,
    has_recipe: bool,
    status: &str,
) -> Option<String> {
    if !has_recipe {
        return Some("No recipe yet".into());
    }
    if status != "works-now" {
        return Some(format!("Status is {}", status_label(status)));
    }
    if !switch_on {
        return Some("3D switch is off".into());
    }
    if !glasses_3d {
        return Some("Glasses are not in 3D mode".into());
    }
    None
}

pub fn game_rows(
    games: &[Game],
    filter: &str,
    settings: &Settings,
    glasses_3d: bool,
) -> Vec<GameRow> {
    sort_games(&filter_by_status(games, filter))
        .into_iter()
        .map(|game| {
            let switch_on = settings.game_on(game.appid);
            let reason = flat_reason(glasses_3d, switch_on, game.has_recipe, &game.status);
            GameRow {
                appid: game.appid,
                name: game.name.clone(),
                status_label: status_label(&game.status).to_string(),
                status_colour: status_colour(&game.status).to_string(),
                status: game.status.clone(),
                switch_on,
                plays_3d: reason.is_none(),
                flat_reason: reason,
            }
        })
        .collect()
}
