//! Pre-formatted library row view-models ([`GameRow`]) shared by Desktop Mode (`iced`) and Game
//! Mode (`decky`).
//!
//! # Architectural Role
//! Rather than letting Desktop Mode and Decky independently join [`crate::api::Game`] records with
//! `~/.config/flat3d/settings` switches, validated `.recipe` metadata, status badge colours, and
//! [`GlassesState`]—which would risk diverging explanations for *why* a game launches flat instead
//! of 3D—[`game_rows`] computes every UI cell in one pure pass via
//! [`crate::launch_decision::decide`] (re-exported as [`crate::api::GameRow`] and served over JSON
//! by `flat3d-inject rows [--filter <status>|all] --json`).

use std::collections::BTreeMap;

use super::{status_colour, status_label};
use crate::api::{Game, GlassesState};
use crate::launch_decision::{decide, LaunchDecision};
use crate::live_control::LiveControl;
use crate::recipes::{Recipe, StoreKey};
use crate::status::{filter_by_status, sort_games};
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
    /// `true` when a shipped `.recipe` was found for this title, so the live depth slider and 3D
    /// and SBS switches apply (`SPEC.md` M24, M41, ruling 79).
    pub has_recipe: bool,
    /// Current per-game 3D toggle state from `~/.config/flat3d/settings` (defaults to `true`).
    pub switch_on: bool,
    /// `true` iff launching this game right now will activate Full-SBS 3D (`flat_reason.is_none()`).
    pub plays_3d: bool,
    /// When `plays_3d` is `false`, explains the highest-priority blocker causing the game to launch
    /// flat via [`crate::launch_decision::FlatReason::ui_reason`]. `None` when `plays_3d` is `true`.
    pub flat_reason: Option<String>,
    /// Current live depth slider value (`0` is flat), from the per-game control record or the
    /// recipe's `depth-default` (`SPEC.md` M41).
    pub depth: u32,
    /// Lowest depth slider value from the recipe's `depth-min` (`0` when omitted).
    pub depth_min: u32,
    /// Highest depth slider value from the recipe's `depth-max` (`100` when omitted).
    pub depth_max: u32,
    /// Depth used before the owner moves the slider, from the recipe's `depth-default`.
    pub depth_default: u32,
    /// `true` while the in-game 3D switch is on (defaults to `true`).
    pub stereo_3d: bool,
    /// `true` while the in-game SBS switch is on (defaults to `true`).
    pub sbs: bool,
    /// Monotonic live control change counter (`0` when the game has no record yet).
    pub control_seq: u64,
}

/// Evaluates why a game would launch flat instead of in Full-SBS 3D, returning `None` when
/// [`crate::launch_decision::decide`] selects [`LaunchDecision::ThreeD`].
///
/// Delegates 100% of both decision precedence and human wording to [`crate::launch_decision`] so
/// UI row subtitles always match `flat3d-run` logs and `"3D Ready"` collection membership.
pub fn flat_reason(
    glasses: GlassesState,
    switch_on: bool,
    recipe: Option<&Recipe>,
) -> Option<String> {
    match decide(glasses, switch_on, recipe) {
        LaunchDecision::ThreeD { .. } => None,
        LaunchDecision::Flat { reason } => Some(reason.ui_reason()),
    }
}

/// Filters, sorts, and projects installed `games` into UI-ready [`GameRow`] records.
///
/// Applies [`filter_by_status`] (`"all"` or a specific tier) and [`sort_games`] (status rank ->
/// case-insensitive title -> store key), joins each title's per-game switch from `settings` and
/// validated [`Recipe`] from `recipes`, and derives `plays_3d` / `flat_reason` against `glasses`
/// via [`flat_reason`].
pub fn game_rows(
    games: &[Game],
    recipes: &BTreeMap<StoreKey, Recipe>,
    filter: &str,
    settings: &Settings,
    glasses: GlassesState,
) -> Vec<GameRow> {
    game_rows_with_live(games, recipes, filter, settings, glasses, &|_| None)
}

/// Like [`game_rows`], but joins each game's live control record through `live` (`SPEC.md` M41).
///
/// `live` is looked up by [`crate::recipes::StoreKey`] and returns the game's persisted
/// [`LiveControl`] (or `None` before the owner has changed anything). The depth is clamped to the
/// recipe's range, while `stereo_3d` / `sbs` default to on and the change counter to `0`.
pub fn game_rows_with_live(
    games: &[Game],
    recipes: &BTreeMap<StoreKey, Recipe>,
    filter: &str,
    settings: &Settings,
    glasses: GlassesState,
    live: &dyn Fn(&StoreKey) -> Option<LiveControl>,
) -> Vec<GameRow> {
    sort_games(&filter_by_status(games, filter))
        .into_iter()
        .map(|game| {
            let recipe = game.has_recipe.then(|| recipes.get(&game.key())).flatten();
            let switch_on =
                settings.game_on_for_status(game.appid, recipe.map(|r| r.status.as_str()));
            let reason = match crate::launch_decision::decide_for_settings(
                glasses, settings, game.appid, recipe,
            ) {
                LaunchDecision::ThreeD { .. } => None,
                LaunchDecision::Flat { reason } => Some(reason.ui_reason()),
            };
            let range = recipe.map(|recipe| recipe.depth).unwrap_or_default();
            let record = live(&game.key());
            let depth = record
                .as_ref()
                .map(|record| record.depth)
                .unwrap_or(range.default);
            let live_on = record.as_ref().is_none_or(|record| record.stereo_3d);
            GameRow {
                appid: game.appid,
                name: game.name.clone(),
                status_label: status_label(&game.status).to_string(),
                status_colour: status_colour(&game.status).to_string(),
                status: game.status.clone(),
                has_recipe: game.has_recipe,
                switch_on,
                plays_3d: reason.is_none(),
                flat_reason: reason,
                depth: crate::live_control::clamp(depth, &range),
                depth_min: range.min,
                depth_max: range.max,
                depth_default: range.default,
                stereo_3d: live_on,
                sbs: record.as_ref().is_none_or(|record| record.sbs),
                control_seq: record.as_ref().map_or(0, |record| record.seq),
            }
        })
        .collect()
}
