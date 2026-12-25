//! User-facing copy, status banner formatters, mid-game mode-switch notices, and active run-record
//! probes for the SteamOS Desktop Mode `iced` window (`#438`, `SPEC.md` M24, M35, M40).
//!
//! # Architectural Role (Zero UI Prose in `crates/app`)
//! Following the *Two faces, one engine* contract (`SPEC.md` rulings 39, 40, 62), `crates/app`
//! owns only pure state transitions and `iced` widget layout—never hardcoded user-facing sentences
//! or domain classification rules. Every window title, navigation tab label, glasses banner
//! heading, mid-game restart reminder (`SPEC.md` M40), `doctor` checklist line formatter, per-row
//! 3D/flat launch-outcome caption, and error string rendered by `flat3d-app` is produced by pure
//! functions and constants in this module.
//!
//! In addition, [`active_game_running`] and [`active_game_running_with`] inspect ephemeral
//! `flat3d-run` session records under `<state_dir>/runs/run-<pid>.txt` via
//! [`crate::runs::parse_run_record`] and [`crate::runs::running_modes`] so Desktop Mode's worker
//! thread can tell whether a wrapped game is currently running when the user plugs in, unplugs, or
//! switches the glasses between normal (`1920x1080`) and 3D (`3840x1080`) mode.

use std::fmt::Display;
use std::fs;
use std::path::Path;

use super::rows::GameRow;
use crate::api::{ApiError, GlassesState};
use crate::paths::EnginePaths;
use crate::runs::{parse_run_record, running_modes, RunRecord};
use crate::state::runs_dir;
use crate::status::STATUSES;

/// Native Wayland/X11 window title for the Desktop Mode application (`#553`, ruling 80).
pub const WINDOW_TITLE: &str = "Dimensions";

/// Navigation bar button label for the **Setup** tab (`doctor` readiness checks).
pub const TAB_SETUP: &str = "Setup";

/// Navigation bar button label for the **Games** tab (catalog, 3D switches, and `Undo`).
pub const TAB_GAMES: &str = "Games";

/// Navigation bar button label for the **Logs** tab (`run.log` and active session tail).
pub const TAB_LOGS: &str = "Logs";

/// Navigation bar button label for the **Glasses** tab (display profile, calibration, host controls).
pub const TAB_GLASSES: &str = "Glasses";

/// Initial top-banner text shown briefly before the first background DRM probe completes.
pub const GLASSES_SCANNING: &str = "Checking connected displays…";

/// Button label allowing the user to acknowledge and clear a mid-game mode-change reminder banner.
pub const DISMISS_NOTICE_BUTTON: &str = "Dismiss";

/// Onboarding copy displayed on the **Setup** tab before `doctor` has been executed.
pub const SETUP_INTRO: &str =
    "Plug in the glasses, switch them to 3D mode (3840x1080), and run doctor to check setup.";

/// Action button label on the **Setup** tab that runs the in-process `doctor` readiness suite.
pub const RUN_DOCTOR_BUTTON: &str = "Run doctor";

/// Filter key on the **Games** tab selecting all installed games regardless of status tier.
pub const ALL_GAMES_FILTER: &str = "all";

/// Default filter key on the **Games** tab selecting verified `"works-now"` games (`#553`).
pub const WORKS_NOW_FILTER: &str = "works-now";

/// Per-card button label on the **Games** tab that launches the game through Steam (`#553`).
pub const PLAY_BUTTON: &str = "Play";

/// Per-card button label expanding secondary game actions (Presets, X-Ray, Undo).
pub const ADVANCED_SHOW_BUTTON: &str = "Advanced";

/// Per-card button label collapsing secondary game actions.
pub const ADVANCED_HIDE_BUTTON: &str = "Hide Advanced";

/// Header quick-toggle button label switching connected glasses to Normal 2D (`1920x1080`).
pub const GLASSES_QUICK_2D_BUTTON: &str = "2D";

/// Header quick-toggle button label switching connected glasses to Full-SBS 3D (`3840x1080`).
pub const GLASSES_QUICK_3D_BUTTON: &str = "3D";

/// Desktop launch-outcome caption shown when connected Xreal glasses are in Normal 2D mode and
/// `flat3d-run` will switch them automatically to Full-SBS 3D at game launch (`#553`, ruling 80).
pub const AUTO_3D_AT_LAUNCH_LABEL: &str = "Plays in 3D (switches glasses to 3D on launch)";

/// Informational banner shown when Steam is running without CEF remote debugging enabled yet.
pub const STEAM_RESTART_CEF_NOTE: &str =
    "Restart Steam once so Dimensions can wire launch options live (.cef-enable-remote-debugging created).";

/// Per-row button label on the **Games** tab that reverses journaled stereo route edits for a game.
pub const UNDO_BUTTON: &str = "Undo";

/// Per-row launch-outcome caption shown when [`GameRow::plays_3d`] is `true` (recipe ready, switch
/// enabled, and glasses currently in Full-SBS 3D mode).
pub const PLAYS_IN_3D_LABEL: &str = "Plays in 3D";

/// Per-row label above the 3DS-style depth slider on the **Games** tab (`SPEC.md` M41).
pub const DEPTH_LABEL: &str = "Depth";

/// Per-row label beside the in-game 3D switch on the **Games** tab (`SPEC.md` M41).
pub const STEREO_3D_LABEL: &str = "3D";

/// Per-row label beside the side-by-side (SBS) switch on the **Games** tab (`SPEC.md` M41).
pub const SBS_LABEL: &str = "SBS";

/// Per-row reminder shown when a game is not on its stereo route: the depth slider and the 3D and
/// SBS switches only reach a game launched in 3D, so they need a restart (`SPEC.md` M41, M40).
pub const LIVE_CONTROLS_RESTART_NOTE: &str =
    "Restart the game in 3D to use the depth slider and the 3D and SBS switches.";

/// Dropdown option label on the **Logs** tab showing all merged log lines.
pub const LOGS_FILTER_ALL: &str = "All";

/// Dropdown option label on the **Logs** tab showing only lines classified by
/// [`crate::face::logs::is_error_line`].
pub const LOGS_FILTER_ERRORS: &str = "Errors";

/// Manual reload button label on the **Logs** tab.
pub const LOGS_REFRESH_BUTTON: &str = "Refresh";

/// Clipboard export button label on the **Logs** tab.
pub const LOGS_COPY_BUTTON: &str = "Copy";

/// Fallback diagnostic emitted if a background worker thread terminates without sending a message.
pub const WORKER_STOPPED: &str = "worker stopped";

/// Toggle label for the SBS-friendly 2D desktop layout mode.
pub const SBS_VIEW_LABEL: &str = "SBS 2D View";

/// Toggle label for desktop notification alerts on display mode transitions.
pub const NOTIFICATIONS_LABEL: &str = "Desktop alerts";

/// Status bar prefix for the system tray indicator summary.
pub const TRAY_STATUS_PREFIX: &str = "Tray";

/// Section heading for the connected display profile card on the **Glasses** tab.
pub const GLASSES_PROFILE_HEADING: &str = "Connected Display & Profile";

/// Section heading for the interactive SBS stereo calibration panel on the **Glasses** tab.
pub const CALIBRATION_HEADING: &str = "SBS Stereo Calibration";

/// Subtitle instructing the user how to verify left/right eye separation in Full-SBS 3D mode.
pub const CALIBRATION_SUBTITLE: &str =
    "Switch glasses to 3D mode (3840x1080) to verify left/right eye separation and comfort.";

/// Left-eye calibration pattern badge label.
pub const CALIBRATION_LEFT_EYE: &str = "LEFT EYE";

/// Right-eye calibration pattern badge label.
pub const CALIBRATION_RIGHT_EYE: &str = "RIGHT EYE";

/// Label for the calibration test depth slider.
pub const CALIBRATION_DEPTH_LABEL: &str = "Test Depth";

/// Toggle label for the stereo alignment crosshair overlay.
pub const CALIBRATION_CROSSHAIR_LABEL: &str = "Alignment Crosshair";

/// Toggle label for the left/right eye swap test in calibration mode.
pub const CALIBRATION_SWAP_LABEL: &str = "Swap L/R Test";

/// Section heading for Xreal One Pro host-side controls (`#512`).
pub const XREAL_HOST_HEADING: &str = "Xreal One Pro Host Controls";

/// Toggle label for keeping connected Xreal glasses awake.
pub const XREAL_KEEP_AWAKE_LABEL: &str = "Keep Glasses Awake";

/// Slider label for Xreal One Pro target brightness.
pub const XREAL_BRIGHTNESS_LABEL: &str = "Brightness";

/// Button label requesting standard 2D display mode on Xreal One Pro.
pub const XREAL_MODE_2D_BUTTON: &str = "Normal 2D";

/// Button label requesting Full-SBS 3D display mode on Xreal One Pro.
pub const XREAL_MODE_3D_BUTTON: &str = "Full-SBS 3D";

/// Section or row label for per-game stereo presets.
pub const PRESETS_LABEL: &str = "Presets";

/// Button label for saving the current live stereo settings as a named preset.
pub const SAVE_PRESET_BUTTON: &str = "Save Preset";

/// Button label for resetting a game's presets back to the built-in defaults.
pub const RESET_PRESETS_BUTTON: &str = "Reset";

/// Placeholder text inside the custom preset name input field.
pub const PRESET_NAME_PLACEHOLDER: &str = "Preset name…";

/// Placeholder text inside the log search filter input on the **Logs** tab.
pub const LOGS_SEARCH_PLACEHOLDER: &str = "Search logs…";

/// Button label for exporting a combined diagnostics bundle from the **Logs** tab.
pub const EXPORT_BUNDLE_BUTTON: &str = "Export Diagnostics";

/// Section heading for the guided quick-start checklist on the **Setup** tab.
pub const ONBOARDING_HEADING: &str = "Quick Start Checklist";

/// Footer navigation hint for Steam Deck / gamepad and keyboard users.
pub const GAMEPAD_HINT: &str =
    "D-Pad / Arrows: navigate • A / Enter: activate • LB/RB: switch tabs";

/// Section heading for Xreal One Pro firmware detection on the **Glasses** tab.
pub const FIRMWARE_HEADING: &str = "Glasses Firmware";
/// Label for the installed firmware version readout.
pub const FIRMWARE_INSTALLED_LABEL: &str = "Installed:";
/// Label for the latest known firmware version readout.
pub const FIRMWARE_LATEST_LABEL: &str = "Latest:";
/// Status text shown while probing the glasses firmware over USB.
pub const FIRMWARE_CHECKING: &str = "Checking…";
/// Status text shown when the glasses USB control channel is unreachable.
pub const FIRMWARE_NOT_DETECTED: &str = "Not detected";
/// Suffix shown when installed firmware matches or exceeds the latest release.
pub const FIRMWARE_UP_TO_DATE: &str = "Up to date";
/// Suffix on the clickable red alert when a newer firmware release is available.
pub const FIRMWARE_UPDATE_ACTION: &str = "Update available — Open download";
/// Button label to re-probe installed and online firmware versions.
pub const FIRMWARE_CHECK_BUTTON: &str = "Check";
/// Suffix shown next to the latest firmware version when using the cached display profile.
pub const FIRMWARE_CACHED_SUFFIX: &str = "(cached)";
/// Label for the electrochromic dimmer selector on the **Glasses** tab.
pub const HOST_DIMMER_LABEL: &str = "Electrochromic Dimmer";
/// Clear electrochromic dimmer level (`0`).
pub const HOST_DIMMER_CLEAR: &str = "Clear";
/// Shade electrochromic dimmer level (`1`).
pub const HOST_DIMMER_SHADE: &str = "Shade";
/// Theatre electrochromic dimmer level (`2`).
pub const HOST_DIMMER_THEATRE: &str = "Theatre";
/// Label for the color temperature slider (`0..=8`).
pub const HOST_COLOR_TEMP_LABEL: &str = "Color Temp";
/// Label for the glasses OLED display enable toggler.
pub const HOST_SCREEN_ENABLE_LABEL: &str = "Glasses Display On";
/// Button label to recenter the glasses virtual screen.
pub const HOST_RECENTER_BUTTON: &str = "Recenter";
/// Telemetry pill shown when proximity sensor reports the glasses are being worn.
pub const HOST_TELEMETRY_WEARING: &str = "Worn";
/// Telemetry pill shown when proximity sensor reports the glasses are on the desk.
pub const HOST_TELEMETRY_DESK: &str = "On desk";

/// Single step in the **Setup** tab's guided Quick Start Checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnboardingStep {
    /// Short action title for the checklist row.
    pub title: String,
    /// Contextual status or remediation detail for this step.
    pub detail: String,
    /// `true` when this onboarding milestone is satisfied.
    pub done: bool,
}

/// System tray badge, icon identifier, and hover tooltip derived from live glasses/session state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayStatus {
    /// Full hover tooltip text for the system tray item.
    pub tooltip: String,
    /// Compact 2-to-3 character badge text (`"3D"`, `"2D"`, `"OFF"`, or `"..."`).
    pub badge: &'static str,
    /// Symbolic icon name representing the current connection/mode state.
    pub icon_name: &'static str,
}

/// Desktop notification payload emitted when the glasses transition between display states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopNotification {
    /// Notification title / summary line.
    pub summary: String,
    /// Notification body text.
    pub body: String,
    /// `true` when the transition happened mid-game and requires user attention.
    pub urgent: bool,
}

/// Maps a [`GlassesState`] into its canonical Desktop Mode status heading (`#438`, `SPEC.md` M35).
///
/// Returns one of:
/// - `"Not connected"` ([`GlassesState::NotConnected`])
/// - `"Connected (normal mode)"` ([`GlassesState::Normal`])
/// - `"Connected (3D mode)"` ([`GlassesState::ThreeD`])
pub fn glasses_heading(state: GlassesState) -> &'static str {
    match state {
        GlassesState::NotConnected => "Not connected",
        GlassesState::Normal => "Connected (normal mode)",
        GlassesState::ThreeD => "Connected (3D mode)",
    }
}

/// Formats the persistent top-of-window glasses banner from the latest optional [`GlassesState`]
/// and DRM detection `detail` string.
///
/// - Before the first probe completes (`state == None`), returns `detail` if an early probe error
///   was recorded, or [`GLASSES_SCANNING`] when `detail` is empty.
/// - Once `state` is `Some(s)`, returns [`glasses_heading`] followed by `" — {detail}"` when
///   `detail` is non-empty.
pub fn format_glasses_banner(state: Option<GlassesState>, detail: &str) -> String {
    let detail = detail.trim();
    match state {
        None if detail.is_empty() => GLASSES_SCANNING.to_string(),
        None => detail.to_string(),
        Some(s) if detail.is_empty() => glasses_heading(s).to_string(),
        Some(s) => format!("{} — {detail}", glasses_heading(s)),
    }
}

/// Formats a display-profile or sysfs error encountered while probing glasses state for the banner.
pub fn format_glasses_error(error: &str) -> String {
    format!("Glasses check failed: {error}")
}

/// Returns the `SPEC.md` M40 reminder shown when the glasses are unplugged, plugged in, or switched
/// between normal (`1920x1080`) and 3D (`3840x1080`) mode while a wrapped game is actively running.
///
/// Because `flat3d-run` applies or restores stereo route hooks only at game launch and never kills
/// a running game mid-session, switching between flat and 3D requires quitting and restarting the
/// game from Steam.
pub fn mid_game_mode_change_notice(state: GlassesState) -> &'static str {
    match state {
        GlassesState::NotConnected => {
            "Glasses disconnected while a game is running. The game keeps running; restart the game to change between 3D and flat."
        }
        GlassesState::Normal => {
            "Glasses switched to normal mode while a game is running. Restart the game to change between 3D and flat."
        }
        GlassesState::ThreeD => {
            "Glasses switched to 3D mode while a game is running. Restart the game to change between 3D and flat."
        }
    }
}

/// Formats the status detail and optional remediation command for one `doctor` check in Desktop
/// Mode's **Setup** checklist.
///
/// Passing checks (`ok == true`) suppress `fix` even if provided; failing checks join non-empty
/// `detail` and `fix` with `" — "`.
pub fn format_step_hint(ok: bool, detail: &str, fix: &str) -> String {
    match (detail.is_empty(), fix.is_empty() || ok) {
        (false, true) => detail.to_string(),
        (true, false) => fix.to_string(),
        (false, false) => format!("{detail} — {fix}"),
        (true, true) => String::new(),
    }
}

/// Formats a single `✓`/`○` checklist line rendered on the **Setup** tab.
pub fn format_step_line(done: bool, title: &str, hint: &str) -> String {
    let marker = if done { "✓" } else { "○" };
    if hint.is_empty() {
        format!("{marker} {title}")
    } else {
        format!("{marker} {title} — {hint}")
    }
}

/// Human-labeled status filter option for the **Games** tab dropdown (`#553`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusFilterChoice {
    /// Canonical status slug (`"all"` or one of [`STATUSES`]).
    pub slug: String,
}

impl std::fmt::Display for StatusFilterChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.slug == ALL_GAMES_FILTER {
            f.write_str("All games")
        } else {
            f.write_str(super::status_label(&self.slug))
        }
    }
}

/// Returns the ordered list of status filter keys for the **Games** tab dropdown:
/// [`ALL_GAMES_FILTER`] (`"all"`) followed by every status slug in [`STATUSES`].
pub fn status_filter_options() -> Vec<String> {
    std::iter::once(ALL_GAMES_FILTER.to_string())
        .chain(STATUSES.iter().map(|s| (*s).to_string()))
        .collect()
}

/// Returns the ordered [`StatusFilterChoice`] items for the **Games** tab dropdown.
pub fn status_filter_choices() -> Vec<StatusFilterChoice> {
    status_filter_options()
        .into_iter()
        .map(|slug| StatusFilterChoice { slug })
        .collect()
}

/// Returns the per-row 3D-or-flat launch-outcome caption displayed on the **Games** tab:
/// [`PLAYS_IN_3D_LABEL`] (`"Plays in 3D"`) when `row.plays_3d` is `true`, or the engine-computed
/// `row.flat_reason` explanation from [`crate::launch_decision::decide`] when `row.plays_3d` is
/// `false`.
pub fn row_outcome_label(row: &GameRow) -> &str {
    if row.plays_3d {
        PLAYS_IN_3D_LABEL
    } else {
        row.flat_reason.as_deref().unwrap_or("")
    }
}

/// Returns `(caption, ready_for_3d)` for a Desktop Mode game card, accounting for `flat3d-run`'s
/// automatic USB `2D -> 3D` glasses mode switch when Xreal glasses are connected in Normal 2D mode
/// (`#553`, ruling 80).
pub fn desktop_row_outcome(row: &GameRow) -> (&str, bool) {
    if row.plays_3d {
        (PLAYS_IN_3D_LABEL, true)
    } else if row.switch_on
        && row.flat_reason.as_deref()
            == Some(
                crate::launch_decision::FlatReason::GlassesNormalMode
                    .ui_reason()
                    .as_str(),
            )
    {
        (AUTO_3D_AT_LAUNCH_LABEL, true)
    } else {
        (row.flat_reason.as_deref().unwrap_or(""), false)
    }
}

/// Returns `true` when **Games** shows the live depth slider and the 3D and SBS switches for `row`.
///
/// The list comes from the shipped recipes (`SPEC.md` M24, ruling 79): a title with no recipe has
/// no stereo route, so it gets no live controls.
pub fn shows_live_controls(row: &GameRow) -> bool {
    row.has_recipe
}

/// Formats the depth slider's current value for the **Games** tab (`SPEC.md` M41), where `0` is
/// flat.
pub fn format_depth_label(depth: u32) -> String {
    format!("{DEPTH_LABEL} {depth}")
}

/// Returns the per-row restart reminder for a game that is not on its stereo route, or `None`
/// while [`GameRow::plays_3d`] is `true` so the live controls apply immediately (`SPEC.md` M41).
pub fn live_controls_restart_note(row: &GameRow) -> Option<&'static str> {
    (!row.plays_3d).then_some(LIVE_CONTROLS_RESTART_NOTE)
}

/// Formats a structured [`ApiError`] into a compact `"<code>: <message>"` UI error banner line.
pub fn format_api_error(error: &ApiError) -> String {
    format!("{}: {}", error.code, error.message)
}

/// Wraps a filesystem or display-profile failure into the canonical `"io: <detail>"` UI error
/// banner format matching [`format_api_error`].
pub fn format_io_error(detail: &impl Display) -> String {
    format_api_error(&ApiError::new("io", &detail.to_string()))
}

/// Formats an unexpected JSON-to-[`crate::api::DoctorReport`] deserialization failure from an
/// in-process `doctor` execution.
pub fn format_doctor_decode_error(error: &impl Display) -> String {
    format!("command-failed: bad doctor report: {error}")
}

/// Builds the 4-step Quick Start Checklist for the **Setup** tab from current glasses state,
/// optional `doctor` pass/fail result, and count of 3D-ready games.
pub fn onboarding_steps(
    glasses: Option<GlassesState>,
    doctor_ok: Option<bool>,
    ready_games: usize,
) -> Vec<OnboardingStep> {
    let glasses_done = glasses == Some(GlassesState::ThreeD);
    let glasses_detail = match glasses {
        Some(GlassesState::ThreeD) => "Xreal glasses detected in Full-SBS 3D mode (3840x1080).",
        Some(GlassesState::Normal) => {
            "Glasses connected in 2D mode; switch them to Full-SBS 3D (3840x1080)."
        }
        Some(GlassesState::NotConnected) => {
            "Plug in Xreal glasses via USB-C and switch them to Full-SBS 3D mode."
        }
        None => "Checking connected displays…",
    };

    let doctor_done = doctor_ok == Some(true);
    let doctor_detail = match doctor_ok {
        Some(true) => "All system readiness checks passed.",
        Some(false) => "Some checks need attention — review the doctor list below.",
        None => "Click Run doctor to verify Steam, display profiles, and stereo hooks.",
    };

    let games_done = ready_games > 0;
    let games_detail = if ready_games == 1 {
        "1 installed game is ready to launch in 3D.".to_string()
    } else if ready_games > 1 {
        format!("{ready_games} installed games are ready to launch in 3D.")
    } else {
        "Enable the 3D switch on a supported game in the Games tab.".to_string()
    };

    let launch_ready = glasses_done && doctor_done && games_done;
    let launch_detail = if launch_ready {
        "Setup is ready — launch any enabled game from Steam to play in Full-SBS 3D."
    } else {
        "Complete the steps above, then launch a 3D-ready game from Steam."
    };

    vec![
        OnboardingStep {
            title: "Connect Xreal glasses in 3D mode".to_string(),
            detail: glasses_detail.to_string(),
            done: glasses_done,
        },
        OnboardingStep {
            title: "Run system doctor check".to_string(),
            detail: doctor_detail.to_string(),
            done: doctor_done,
        },
        OnboardingStep {
            title: "Verify 3D-ready games".to_string(),
            detail: games_detail,
            done: games_done,
        },
        OnboardingStep {
            title: "Launch from Steam".to_string(),
            detail: launch_detail.to_string(),
            done: false,
        },
    ]
}

/// Computes the system tray indicator badge, icon name, and tooltip for the current glasses and
/// active-game state.
pub fn tray_status(glasses: Option<GlassesState>, game_running: bool) -> TrayStatus {
    match glasses {
        None => TrayStatus {
            tooltip: format!("{WINDOW_TITLE} — {GLASSES_SCANNING}"),
            badge: "...",
            icon_name: "flat3d-scanning",
        },
        Some(GlassesState::NotConnected) => TrayStatus {
            tooltip: if game_running {
                format!(
                    "{WINDOW_TITLE} — {} (game running)",
                    glasses_heading(GlassesState::NotConnected)
                )
            } else {
                format!(
                    "{WINDOW_TITLE} — {}",
                    glasses_heading(GlassesState::NotConnected)
                )
            },
            badge: "OFF",
            icon_name: "flat3d-disconnected",
        },
        Some(GlassesState::Normal) => TrayStatus {
            tooltip: if game_running {
                format!(
                    "{WINDOW_TITLE} — {} (game running)",
                    glasses_heading(GlassesState::Normal)
                )
            } else {
                format!("{WINDOW_TITLE} — {}", glasses_heading(GlassesState::Normal))
            },
            badge: "2D",
            icon_name: "flat3d-2d",
        },
        Some(GlassesState::ThreeD) => TrayStatus {
            tooltip: if game_running {
                format!(
                    "{WINDOW_TITLE} — {} (game running in 3D)",
                    glasses_heading(GlassesState::ThreeD)
                )
            } else {
                format!("{WINDOW_TITLE} — {}", glasses_heading(GlassesState::ThreeD))
            },
            badge: "3D",
            icon_name: "flat3d-3d",
        },
    }
}

/// Returns a [`DesktopNotification`] when `prev` transitions to a different `next`
/// [`GlassesState`], or `None` on initial scan (`prev == None`) or unchanged state.
pub fn transition_notification(
    prev: Option<GlassesState>,
    next: GlassesState,
    game_running: bool,
) -> Option<DesktopNotification> {
    let previous = prev?;
    if previous == next {
        return None;
    }

    let summary = format!("{WINDOW_TITLE} — {}", glasses_heading(next));
    if game_running {
        return Some(DesktopNotification {
            summary,
            body: mid_game_mode_change_notice(next).to_string(),
            urgent: true,
        });
    }

    let body = match next {
        GlassesState::NotConnected => {
            "Xreal glasses disconnected. Future launches will start in standard 2D mode."
        }
        GlassesState::Normal => {
            "Xreal glasses are in normal 2D mode (1920x1080). Switch to Full-SBS 3D before launching to play in 3D."
        }
        GlassesState::ThreeD => {
            "Xreal glasses are ready in Full-SBS 3D mode (3840x1080). Enabled games will launch in 3D."
        }
    };

    Some(DesktopNotification {
        summary,
        body: body.to_string(),
        urgent: false,
    })
}

/// Maps a canonical store-qualified `game_id` prefix (`steam:`, `epic:`, `native:`) to its display
/// badge label (`"Steam"`, `"Epic"`, `"Native"`, or `"Local"`).
pub fn store_badge_label(game_id: &str) -> &'static str {
    if game_id.starts_with("steam:") {
        "Steam"
    } else if game_id.starts_with("epic:") {
        "Epic"
    } else if game_id.starts_with("native:") {
        "Native"
    } else {
        "Local"
    }
}

/// Extracts up to two uppercase alphanumeric initials from a game `title` for stylized cover-art
/// fallbacks.
pub fn game_monogram(title: &str) -> String {
    let words: Vec<&str> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect();

    match words.as_slice() {
        [] => String::new(),
        [single] => single
            .chars()
            .take(2)
            .flat_map(char::to_uppercase)
            .collect(),
        [first, second, ..] => first
            .chars()
            .take(1)
            .chain(second.chars().take(1))
            .flat_map(char::to_uppercase)
            .collect(),
    }
}

/// Formats a plain-text diagnostics bundle combining the current glasses banner, `doctor` lines,
/// and recent log lines for clipboard or file export.
pub fn format_diagnostics_bundle(
    glasses: Option<GlassesState>,
    glasses_detail: &str,
    doctor_lines: &[String],
    log_lines: &[String],
) -> String {
    let mut out = String::new();
    out.push_str("=== Dimensions Diagnostics ===\n\n");

    out.push_str("[Glasses]\n");
    out.push_str(&format_glasses_banner(glasses, glasses_detail));
    out.push_str("\n\n[Doctor]\n");
    if doctor_lines.is_empty() {
        out.push_str("(no doctor checks recorded)\n");
    } else {
        for line in doctor_lines {
            out.push_str(line);
            out.push('\n');
        }
    }

    out.push_str("\n[Logs]\n");
    if log_lines.is_empty() {
        out.push_str("(no log lines)\n");
    } else {
        for line in log_lines {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Checks whether a Linux OS process `pid` is currently alive by testing `/proc/<pid>` in procfs.
///
/// Returns `false` for `pid == 0` or once the process has exited and been reaped. Requires zero
/// privileges and zero `unsafe` FFI calls on SteamOS/Linux hosts.
pub fn pid_alive(pid: u32) -> bool {
    pid > 0 && Path::new(&format!("/proc/{pid}")).exists()
}

/// Scans `<paths.state_dir>/runs/run-*.txt` and returns `true` iff at least one valid
/// [`RunRecord`] belongs to a currently live process according to `alive(pid)`.
///
/// Missing `runs/` directories, non-`run-*.txt` files, malformed records, and stale records left
/// behind by exited processes (`!alive(record.pid)`) are ignored cleanly.
pub fn active_game_running_with(paths: &EnginePaths, alive: &dyn Fn(u32) -> bool) -> bool {
    let dir = runs_dir(&paths.state_dir.to_string_lossy());
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    let mut records: Vec<RunRecord> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("run-") || !name.ends_with(".txt") {
            continue;
        }
        let Ok(text) = fs::read_to_string(entry.path()) else {
            continue;
        };
        if let Some(record) = parse_run_record(&text) {
            records.push(record);
        }
    }
    let (three_d, flat) = running_modes(&records, alive);
    three_d || flat
}

/// Returns `true` iff `<paths.state_dir>/runs/` contains at least one [`RunRecord`] whose process
/// is currently alive on this Linux host ([`pid_alive`]).
pub fn active_game_running(paths: &EnginePaths) -> bool {
    active_game_running_with(paths, &pid_alive)
}

/// Custom theme display name for the Desktop Mode `iced` window.
pub const THEME_NAME: &str = "Dimensions Dark";

/// Compact subtitle displayed in the Desktop Mode navigation sidebar.
pub const SIDEBAR_SUBTITLE: &str = "Xreal One Pro • Full-SBS";

/// Short badge label shown when SBS-friendly 2D view mode is active.
pub const SBS_BADGE: &str = "SBS 2D";

/// Status caption shown when a diagnostics bundle has been exported.
pub const EXPORT_DONE_PREFIX: &str = "Diagnostics saved to ";

/// Filename used when writing a Desktop Mode diagnostics bundle into the state directory.
pub const DIAGNOSTICS_FILENAME: &str = "flat3d-diagnostics.txt";

/// Linux joystick device prefix probed for in-app gamepad navigation.
pub const JOYSTICK_DEVICE_PREFIX: &str = "/dev/input/js";

/// Formats an integer percentage (`0..=100`) for display next to sliders.
pub fn format_percent(val: u8) -> String {
    format!("{val}%")
}

/// Formats a normalized `0.0..=1.0` calibration depth ratio as a percentage string.
pub fn format_depth_percent(val: f32) -> String {
    let clamped = if val.is_finite() {
        val.clamp(0.0, 1.0)
    } else {
        0.0
    };
    format!("{}%", (clamped * 100.0).round() as u32)
}

/// Formats a preset chip label with its percentage depth.
pub fn format_preset_label(name: &str, depth_ratio: f32) -> String {
    format!("{name} ({})", format_depth_percent(depth_ratio))
}

/// Formats a store-keyed preset store identifier for a Steam app ID (`"steam:<appid>"`).
pub fn steam_preset_key(appid: u32) -> String {
    format!("steam:{appid}")
}

/// Dispatches a best-effort desktop notification via `notify-send` through [`crate::exec::Runner`].
///
/// Failures are intentionally ignored because `notify-send` is optional on minimal hosts.
pub fn send_desktop_notification(
    runner: &mut dyn crate::exec::CommandRunner,
    notif: &DesktopNotification,
) {
    let urgency = if notif.urgent { "critical" } else { "normal" };
    let cmd = vec![
        "notify-send".to_string(),
        "-a".to_string(),
        WINDOW_TITLE.to_string(),
        "-u".to_string(),
        urgency.to_string(),
        notif.summary.clone(),
        notif.body.clone(),
    ];
    let _ = runner.run(&cmd);
}

/// Formats the clickable red installed-firmware alert when an update is available.
pub fn format_firmware_installed_update(version: &str) -> String {
    format!("{version} — {FIRMWARE_UPDATE_ACTION}")
}

/// Formats the latest firmware version readout with a cached indicator when offline.
pub fn format_firmware_latest(version: &str, online: bool) -> String {
    if online {
        version.to_string()
    } else {
        format!("{version} {FIRMWARE_CACHED_SUFFIX}")
    }
}

/// Formats the color temperature level (`0..=8`) for display next to the slider.
pub fn format_color_temp(level: u8) -> String {
    format!("{}/8", level.min(8))
}

/// Formats the live glasses temperature in degrees Celsius.
pub fn format_temperature_c(temp_c: i32) -> String {
    format!("{temp_c}°C")
}

/// Opens an external `https://` URL in the user's default browser via `xdg-open`.
pub fn open_external_url(runner: &mut dyn crate::exec::CommandRunner, url: &str) -> bool {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") {
        return false;
    }
    let cmd = vec!["xdg-open".to_string(), trimmed.to_string()];
    runner.run(&cmd).success
}

/// Launches an installed Steam game (`steam://rungameid/<appid>`) via `xdg-open` in Desktop Mode.
pub fn launch_steam_game(runner: &mut dyn crate::exec::CommandRunner, appid: u32) -> bool {
    if appid == 0 {
        return false;
    }
    let cmd = vec!["xdg-open".to_string(), format!("steam://rungameid/{appid}")];
    runner.run(&cmd).success
}

/// Atomically writes a formatted diagnostics bundle into `<state_dir>/flat3d-diagnostics.txt`
/// and returns a user-facing confirmation message naming the saved file.
pub fn export_diagnostics_bundle(p: &EnginePaths, content: &str) -> Result<String, ApiError> {
    let dest = p.state_dir.join(DIAGNOSTICS_FILENAME);
    crate::fsx::write_atomic(&dest, content.as_bytes())
        .map_err(|e| ApiError::new("io", &format!("could not write diagnostics bundle: {e}")))?;
    Ok(format!("{EXPORT_DONE_PREFIX}{}", dest.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::RunMode;
    use std::collections::BTreeMap;

    #[test]
    fn glasses_headings_and_banners_cover_all_three_states() {
        assert_eq!(glasses_heading(GlassesState::NotConnected), "Not connected");
        assert_eq!(
            glasses_heading(GlassesState::Normal),
            "Connected (normal mode)"
        );
        assert_eq!(glasses_heading(GlassesState::ThreeD), "Connected (3D mode)");
        assert_eq!(format_glasses_banner(None, ""), GLASSES_SCANNING);
        assert_eq!(
            format_glasses_banner(
                Some(GlassesState::ThreeD),
                "Xreal One Pro connected on card0-DP-1 in 3D mode (3840x1080 @ 60 Hz)"
            ),
            "Connected (3D mode) — Xreal One Pro connected on card0-DP-1 in 3D mode (3840x1080 @ 60 Hz)"
        );
    }

    #[test]
    fn mid_game_notices_explain_restart_requirement() {
        for state in [
            GlassesState::NotConnected,
            GlassesState::Normal,
            GlassesState::ThreeD,
        ] {
            let notice = mid_game_mode_change_notice(state);
            assert!(
                notice.to_lowercase().contains("restart"),
                "notice for {state:?} must mention restart: {notice}"
            );
        }
    }

    #[test]
    fn step_and_row_formatters_preserve_expected_labels() {
        assert_eq!(format_step_hint(true, "ok", "fix"), "ok");
        assert_eq!(
            format_step_hint(false, "missing", "flat3d-inject install"),
            "missing — flat3d-inject install"
        );
        assert_eq!(format_step_line(true, "steam", "ready"), "✓ steam — ready");
        assert_eq!(format_step_line(false, "pins", ""), "○ pins");

        let three_d_row = GameRow {
            appid: 1,
            name: "G".into(),
            status: "works-now".into(),
            status_label: "Works now".into(),
            status_colour: "#2e9e5b".into(),
            has_recipe: true,
            switch_on: true,
            plays_3d: true,
            flat_reason: None,
            depth: 40,
            depth_min: 0,
            depth_max: 100,
            depth_default: 40,
            stereo_3d: true,
            sbs: true,
            control_seq: 1,
        };
        assert_eq!(row_outcome_label(&three_d_row), "Plays in 3D");
        assert!(shows_live_controls(&three_d_row));
        assert_eq!(format_depth_label(40), "Depth 40");
        assert_eq!(live_controls_restart_note(&three_d_row), None);

        let recipe_less_row = GameRow {
            has_recipe: false,
            ..three_d_row.clone()
        };
        assert!(!shows_live_controls(&recipe_less_row));

        let flat_row = GameRow {
            plays_3d: false,
            flat_reason: Some("3D switch is off".into()),
            ..three_d_row
        };
        assert_eq!(row_outcome_label(&flat_row), "3D switch is off");
        assert_eq!(
            live_controls_restart_note(&flat_row),
            Some(LIVE_CONTROLS_RESTART_NOTE)
        );
    }

    #[test]
    fn active_game_running_checks_live_pids_only() {
        let unique = format!(
            "flat3d-desktop-runs-{}-{}",
            std::process::id(),
            crate::sys::unix_now()
        );
        let root = std::env::temp_dir().join(unique);
        let env = BTreeMap::from([
            ("HOME".to_string(), root.display().to_string()),
            (
                "XDG_RUNTIME_DIR".to_string(),
                root.join("run").display().to_string(),
            ),
        ]);
        let paths = EnginePaths::from_env(&env, 1000).unwrap();
        let runs = paths.state_dir.join("runs");
        fs::create_dir_all(&runs).unwrap();
        let rec = RunRecord {
            appid: 2651280,
            pid: 4242,
            mode: RunMode::ThreeD,
        };
        fs::write(runs.join("run-4242.txt"), rec.to_text()).unwrap();

        assert!(!active_game_running_with(&paths, &|_| false));
        assert!(active_game_running_with(&paths, &|pid| pid == 4242));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn onboarding_steps_track_progress_across_all_four_milestones() {
        let initial = onboarding_steps(None, None, 0);
        assert_eq!(initial.len(), 4);
        assert!(initial.iter().all(|step| !step.done));

        let partial = onboarding_steps(Some(GlassesState::Normal), Some(false), 1);
        assert!(!partial[0].done);
        assert!(!partial[1].done);
        assert!(partial[2].done);
        assert!(partial[2].detail.contains("1 installed game"));
        assert!(!partial[3].done);

        let ready = onboarding_steps(Some(GlassesState::ThreeD), Some(true), 3);
        assert!(ready[0].done);
        assert!(ready[1].done);
        assert!(ready[2].done);
        assert!(ready[2].detail.contains("3 installed games"));
        assert!(!ready[3].done);
        assert!(ready[3].detail.contains("Setup is ready"));
    }

    #[test]
    fn tray_status_maps_glasses_and_running_game_states() {
        let scanning = tray_status(None, false);
        assert_eq!(scanning.badge, "...");
        assert_eq!(scanning.icon_name, "flat3d-scanning");
        assert!(scanning.tooltip.contains(GLASSES_SCANNING));

        let disconnected = tray_status(Some(GlassesState::NotConnected), false);
        assert_eq!(disconnected.badge, "OFF");
        assert_eq!(disconnected.icon_name, "flat3d-disconnected");

        let normal_running = tray_status(Some(GlassesState::Normal), true);
        assert_eq!(normal_running.badge, "2D");
        assert_eq!(normal_running.icon_name, "flat3d-2d");
        assert!(normal_running.tooltip.contains("game running"));

        let three_d_running = tray_status(Some(GlassesState::ThreeD), true);
        assert_eq!(three_d_running.badge, "3D");
        assert_eq!(three_d_running.icon_name, "flat3d-3d");
        assert!(three_d_running.tooltip.contains("3D"));
    }

    #[test]
    fn transition_notification_fires_only_on_changes_and_marks_mid_game_urgent() {
        assert_eq!(
            transition_notification(None, GlassesState::ThreeD, false),
            None
        );
        assert_eq!(
            transition_notification(Some(GlassesState::ThreeD), GlassesState::ThreeD, true),
            None
        );

        let idle = transition_notification(Some(GlassesState::Normal), GlassesState::ThreeD, false)
            .unwrap();
        assert!(!idle.urgent);
        assert!(idle.summary.contains("Connected (3D mode)"));
        assert!(idle.body.contains("3840x1080"));

        let mid_game =
            transition_notification(Some(GlassesState::ThreeD), GlassesState::NotConnected, true)
                .unwrap();
        assert!(mid_game.urgent);
        assert_eq!(
            mid_game.body,
            mid_game_mode_change_notice(GlassesState::NotConnected)
        );
    }

    #[test]
    fn store_badge_label_classifies_store_prefixes() {
        assert_eq!(store_badge_label("steam:2651280"), "Steam");
        assert_eq!(store_badge_label("epic:AlanWake2"), "Epic");
        assert_eq!(store_badge_label("native:quake"), "Native");
        assert_eq!(store_badge_label("custom-game"), "Local");
    }

    #[test]
    fn game_monogram_extracts_up_to_two_uppercase_initials() {
        assert_eq!(game_monogram("Spider-Man 2"), "SM");
        assert_eq!(game_monogram("Alan Wake 2"), "AW");
        assert_eq!(game_monogram("Hades"), "HA");
        assert_eq!(game_monogram("x"), "X");
        assert_eq!(game_monogram("   ---  "), "");
    }

    #[test]
    fn format_diagnostics_bundle_includes_all_sections_and_empty_fallbacks() {
        let empty = format_diagnostics_bundle(None, "", &[], &[]);
        assert!(empty.contains("[Glasses]"));
        assert!(empty.contains(GLASSES_SCANNING));
        assert!(empty.contains("(no doctor checks recorded)"));
        assert!(empty.contains("(no log lines)"));

        let populated = format_diagnostics_bundle(
            Some(GlassesState::ThreeD),
            "Xreal One Pro on card0-DP-1",
            &["✓ steam — ready".to_string()],
            &["launch app 2651280 in 3D".to_string()],
        );
        assert!(populated.contains("Connected (3D mode) — Xreal One Pro on card0-DP-1"));
        assert!(populated.contains("✓ steam — ready"));
        assert!(populated.contains("launch app 2651280 in 3D"));
    }
}
