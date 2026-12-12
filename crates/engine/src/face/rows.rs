//! Pre-formatted library row view-models ([`GameRow`]) shared by Desktop Mode (`iced`) and Game
//! Mode (`decky`).
//!
//! # Architectural Role
//! Rather than letting Desktop Mode and Decky independently join [`crate::api::Game`] records with
//! `~/.config/flat3d/settings` switches, status badge colours, and Xreal One Pro glasses state—which
//! would risk diverging explanations for *why* a game launches flat instead of 3D—[`game_rows`]
//! computes every UI cell in one pure pass (re-exported as [`crate::api::GameRow`] and served over
//! JSON by `flat3d-inject rows [--filter <status>|all] --json`).

use crate::api::Game;
use crate::status::{filter_by_status, sort_games, status_colour, status_label};
use crate::switches::Settings;

/// Complete presentation row for one installed game in the **Games** tab of Desktop Mode or the
/// Decky Quick Access Menu panel.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GameRow {
    /// Numeric Steam application ID.
    pub appid: u32,
    /// Display title of the installed game.
    pub name: String,
    /// Machine-readable readiness token from [`crate::status::STATUSES`] (e.g. `"works-now"`).
    pub status: String,
    /// Human-readable readiness badge text (e.g. `"Works now"`, `"Needs a build"`).
    pub status_label: String,
    /// 7-character `#RRGGBB` hex accent colour for the readiness badge.
    pub status_colour: String,
    /// Current per-game 3D toggle state from `~/.config/flat3d/settings` (defaults to `true`).
    pub switch_on: bool,
    /// `true` iff launching this game right now will activate Full-SBS 3D (`flat_reason.is_none()`).
    pub plays_3d: bool,
    /// When `plays_3d` is `false`, explains the highest-priority blocker causing the game to launch
    /// flat (`"No recipe yet"`, `"Status is ..."`, `"3D switch is off"`, or
    /// `"Glasses are not in 3D mode"`). `None` when `plays_3d` is `true`.
    pub flat_reason: Option<String>,
}

/// Evaluates why a game would launch flat instead of in Full-SBS 3D, returning `None` when all
/// four preconditions for 3D play are satisfied.
///
/// # Blocker Precedence Order
/// Checks are ordered from static game support to transient session state so the UI always shows
/// the most fundamental explanation first:
/// 1. Missing `.recipe` file -> `"No recipe yet"`.
/// 2. Recipe not yet at `"works-now"` readiness -> `"Status is <label>"`.
/// 3. User turned off the per-game switch in `settings` -> `"3D switch is off"`.
/// 4. Xreal One Pro glasses are unplugged or in `1920x1080` 2D mode -> `"Glasses are not in 3D mode"`.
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

/// Filters, sorts, and projects installed `games` into UI-ready [`GameRow`] records.
///
/// Applies [`filter_by_status`] (`"all"` or a specific tier) and [`sort_games`] (status rank ->
/// case-insensitive title -> store key), joins each title's per-game switch from `settings`, and
/// attaches [`flat_reason`] against the current `glasses_3d` display state.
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
