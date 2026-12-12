//! Canonical stereo readiness status tiers, human labels, hex badge colours, and deterministic
//! library sorting/filtering rules (`docs/code-map.md`, *Parts*).
//!
//! # Architectural Role (Zero Duplicated UI Logic)
//! Both user faces—Desktop Mode (`crates/app`, native `iced` widgets) and Game Mode (`decky/`,
//! TypeScript QAM panel via `flat3d-inject rows --json`)—consume the labels, `#RRGGBB` colour
//! tokens, and sort order computed here through [`crate::face::rows::game_rows`]. Keeping status
//! presentation in the engine guarantees that adding or re-styling a tier updates Desktop Mode,
//! Game Mode, and CLI tables identically.

use crate::api::Game;
use std::cmp::Ordering;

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

/// Maps a machine-readable status token from [`STATUSES`] to the exact badge label displayed in
/// Desktop Mode (`iced`), Game Mode (`decky`), and CLI tables.
///
/// Unknown strings safely fall back to `"Untested"` rather than panicking so malformed or newer
/// external data degrades gracefully.
pub fn status_label(s: &str) -> &'static str {
    match s {
        "works-now" => "Works now",
        "likely" => "Likely",
        "build" => "Needs a build",
        "not-safe" => "Not safe",
        "wont-work" => "Won't work",
        "untested" => "Untested",
        _ => "Untested",
    }
}

/// Maps a machine-readable status token from [`STATUSES`] to its 7-character `#RRGGBB` CSS/sRGB
/// badge colour.
///
/// Desktop Mode parses these hex strings into `iced::Color` values and Decky applies them directly
/// as CSS badge accents:
/// - `"works-now"` -> `#2e9e5b` (emerald green)
/// - `"likely"` -> `#8bc34a` (lime green)
/// - `"build"` -> `#e0a030` (amber)
/// - `"not-safe"` -> `#d6453d` (crimson red)
/// - `"wont-work"` -> `#6b6b6b` (dark neutral grey)
/// - `"untested"` / fallback -> `#b0b0b0` (light neutral grey)
pub fn status_colour(s: &str) -> &'static str {
    match s {
        "works-now" => "#2e9e5b",
        "likely" => "#8bc34a",
        "build" => "#e0a030",
        "not-safe" => "#d6453d",
        "wont-work" => "#6b6b6b",
        "untested" => "#b0b0b0",
        _ => "#b0b0b0",
    }
}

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
    // First compare by status order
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
            // If statuses are equal, compare by name (case insensitive)
            let a_name_lower = a.name.to_lowercase();
            let b_name_lower = b.name.to_lowercase();

            match a_name_lower.cmp(&b_name_lower) {
                Ordering::Equal => {
                    // If names are equal, compare by key
                    a.key().cmp(&b.key())
                }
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
