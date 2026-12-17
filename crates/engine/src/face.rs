//! Shared UI presentation logic (`status_label`, `status_colour`, `collection`, `desktop`, `logs`,
//! `rows`) consumed across Flat to 3D's user faces.
//!
//! # Architectural Rule (Thin Faces, One Engine)
//! Neither user interface—Desktop Mode (`crates/app`, native `iced` GUI linking `flat3d_inject`
//! directly) nor Game Mode (`decky/`, TypeScript QAM panel invoking `flat3d-inject <view-cmd>
//! --json`)—is permitted to duplicate domain presentation rules such as status badge wording and
//! `#RRGGBB` accent colours, `"3D Ready"` collection membership, `run.log` tailing and error-line
//! highlighting, per-game `plays_3d` / `flat_reason` derivation, or user-facing desktop sentences.
//! All shared view projections live under `face` and core sub-modules are re-exported at the crate
//! root (`flat3d_inject::{collection, logs, rows}`).

pub mod collection;
pub mod desktop;
pub mod logs;
pub mod rows;
pub mod xray;

/// Maps a machine-readable status token from [`crate::status::STATUSES`] to the exact badge label
/// displayed in Desktop Mode (`iced`), Game Mode (`decky`), and CLI tables.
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

/// Maps a machine-readable status token from [`crate::status::STATUSES`] to its 7-character
/// `#RRGGBB` CSS/sRGB badge colour.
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
