//! Canonical stereo readiness status tiers and deterministic library sorting/filtering rules
//! (`docs/code-map.md`, *Parts*).
//!
//! # Architectural Role
//! `status.rs` owns the machine-readable readiness taxonomy ([`STATUSES`]), total game ordering
//! ([`compare_games`], [`sort_games`]), and tier filtering ([`filter_by_status`]). Human-facing
//! display labels and `#RRGGBB` badge colours live in [`crate::face`] and are re-exported here
//! ([`status_label`], [`status_colour`]) so existing callers and contract tests can import them
//! from either module.

use crate::api::Game;
use std::cmp::Ordering;

pub use crate::face::{status_colour, status_label};

/// Ordered hierarchy of the six valid stereo readiness tiers, ranked from most playable to least
/// tested.
///
/// 1. `"works-now"`: verified Full-SBS `3840x1080` stereo on Xreal One Pro; eligible for launch
///    injection and Steam's `"3D Ready"` collection.
/// 2. `"likely"`: engine/route expected to work with generic profile, pending on-device sign-off.
/// 3. `"build"`: in-process stereo hook or route is actively under construction on the roadmap.
/// 4. `"not-safe"`: blocked by kernel/online anti-cheat where DLL/hook injection risks account
///    bans.
/// 5. `"wont-work"`: incompatible renderer or architecture with no viable Full-SBS route.
/// 6. `"untested"`: installed Steam game with no `.recipe` file (or an unverified `"untested"`
///    recipe).
pub const STATUSES: [&str; 6] = [
    "works-now",
    "likely",
    "build",
    "not-safe",
    "wont-work",
    "untested",
];

/// Total ordering comparator for two [`Game`] entries in UI lists and CLI output.
///
/// # Sort Key Precedence
/// 1. **Status priority**: rank in [`STATUSES`] (`"works-now"` at index `0` first, down to
///    `"untested"` at index `5`, with any unrecognised status sorted last at `STATUSES.len()`).
/// 2. **Case-insensitive title**: Unicode `.to_lowercase()` lexicographical order so `"Alan Wake"`
///    and `"ACE COMBAT 7"` sort naturally regardless of publisher ALL-CAPS styling.
/// 3. **Store key tie-breaker**: [`Game::key`] (`StoreKey::Steam(appid)`) so two editions or demos
///    sharing an identical display name still have a strict, deterministic order.
pub fn compare_games(a: &Game, b: &Game) -> Ordering {
    let a_status_index = STATUSES
        .iter()
        .position(|&x| x == a.status)
        .unwrap_or(STATUSES.len());
    let b_status_index = STATUSES
        .iter()
        .position(|&x| x == b.status)
        .unwrap_or(STATUSES.len());

    match a_status_index.cmp(&b_status_index) {
        Ordering::Equal => {
            let a_name_lower = a.name.to_lowercase();
            let b_name_lower = b.name.to_lowercase();

            match a_name_lower.cmp(&b_name_lower) {
                Ordering::Equal => a.key().cmp(&b.key()),
                other => other,
            }
        }
        other => other,
    }
}

/// Returns a new `Vec<Game>` sorted according to [`compare_games`] without mutating the input
/// slice.
pub fn sort_games(games: &[Game]) -> Vec<Game> {
    let mut sorted = games.to_vec();
    sorted.sort_by(compare_games);
    sorted
}

/// Filters `games` to entries matching `status`, or returns all entries unchanged when
/// `status == "all"`.
///
/// Preserves the relative order of `games` (callers typically chain [`sort_games`] and
/// [`filter_by_status`], as [`crate::face::rows::game_rows`] and `flat3d-inject rows --filter` do).
pub fn filter_by_status(games: &[Game], status: &str) -> Vec<Game> {
    if status == "all" {
        games.to_vec()
    } else {
        games
            .iter()
            .filter(|game| game.status == status)
            .cloned()
            .collect()
    }
}
