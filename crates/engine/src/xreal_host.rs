//! Domain model and pure state transitions for Xreal One Pro host controls (`#512`).
//!
//! Host-side controls let the Desktop Mode app track display mode reported by DRM/sysfs alongside
//! local host preferences (keep-awake and target brightness), while remaining transparent about
//! hardware controls that require the glasses' physical buttons unless USB host control is active.

use serde::{Deserialize, Serialize};

use crate::api::GlassesState;

/// Default target brightness percentage (`0..=100`) reported on initial host probe.
pub const DEFAULT_BRIGHTNESS: u8 = 80;

/// Current display mode reported for connected Xreal One Pro glasses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum XrealDisplayMode {
    /// Glasses are not connected or their display mode cannot be determined.
    #[default]
    Unknown,
    /// Standard 2D single-eye display mode (`1920x1080`).
    Normal2d,
    /// Full Side-by-Side 3D display mode (`3840x1080`).
    Stereo3d,
}

impl XrealDisplayMode {
    /// Human-readable display mode name used in status summaries.
    fn label(self) -> &'static str {
        match self {
            Self::Unknown => "Unknown",
            Self::Normal2d => "Normal 2D",
            Self::Stereo3d => "Full-SBS 3D",
        }
    }
}

/// Snapshot of host-side Xreal One Pro control state surfaced to Desktop Mode.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct XrealHostState {
    /// `true` when Xreal glasses are currently connected (in either 2D or 3D mode).
    pub available: bool,
    /// Whether the host requests keeping the glasses display awake.
    pub keep_awake: bool,
    /// Target brightness level clamped to `0..=100`.
    pub brightness: u8,
    /// Detected display mode mapped from [`GlassesState`].
    pub display_mode: XrealDisplayMode,
    /// Human-readable explanation of current host vs. on-glasses controls.
    pub detail: String,
}

/// User-initiated command sent from the Desktop Mode UI to update [`XrealHostState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XrealHostCommand {
    /// Toggle host keep-awake preference.
    SetKeepAwake(bool),
    /// Set target brightness percentage (clamped to `0..=100`).
    SetBrightness(u8),
    /// Request switching between 2D and Full-SBS 3D display modes.
    RequestMode(XrealDisplayMode),
}

/// Builds an [`XrealHostState`] from the latest [`GlassesState`] and an optional sysfs/connector
/// hint string.
pub fn probe_host_state(glasses: GlassesState, sysfs_hint: Option<&str>) -> XrealHostState {
    let hint = sysfs_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!(" ({s})"))
        .unwrap_or_default();

    match glasses {
        GlassesState::NotConnected => XrealHostState {
            available: false,
            keep_awake: false,
            brightness: DEFAULT_BRIGHTNESS,
            display_mode: XrealDisplayMode::Unknown,
            detail: format!(
                "Glasses not connected{hint}. Connect Xreal One Pro to use host keep-awake and brightness controls; hardware 2D/3D switching uses the on-glasses button."
            ),
        },
        GlassesState::Normal => XrealHostState {
            available: true,
            keep_awake: false,
            brightness: DEFAULT_BRIGHTNESS,
            display_mode: XrealDisplayMode::Normal2d,
            detail: format!(
                "Connected in Normal 2D mode{hint}. Keep-awake and brightness can be adjusted from the host; use the on-glasses button to switch to Full-SBS 3D."
            ),
        },
        GlassesState::ThreeD => XrealHostState {
            available: true,
            keep_awake: false,
            brightness: DEFAULT_BRIGHTNESS,
            display_mode: XrealDisplayMode::Stereo3d,
            detail: format!(
                "Connected in Full-SBS 3D mode{hint}. Keep-awake and brightness can be adjusted from the host; use the on-glasses button to return to Normal 2D."
            ),
        },
    }
}

/// Applies `cmd` to `state`, returning an updated [`XrealHostState`].
///
/// Brightness values above `100` are clamped to `100`. Mode-switch requests update `detail`
/// honestly without pretending hardware mode switching succeeded when host USB control is inactive.
pub fn apply_host_command(state: &XrealHostState, cmd: XrealHostCommand) -> XrealHostState {
    let mut next = state.clone();
    match cmd {
        XrealHostCommand::SetKeepAwake(on) => {
            next.keep_awake = on;
            let status = if on { "enabled" } else { "disabled" };
            next.detail = if next.available {
                format!("Keep glasses awake {status} on host.")
            } else {
                format!("Keep glasses awake {status} (will apply once Xreal One Pro is connected).")
            };
        }
        XrealHostCommand::SetBrightness(level) => {
            let clamped = level.min(100);
            next.brightness = clamped;
            next.detail = if next.available {
                format!("Host brightness set to {clamped}%.")
            } else {
                format!(
                    "Host brightness set to {clamped}% (will apply once Xreal One Pro is connected)."
                )
            };
        }
        XrealHostCommand::RequestMode(mode) => {
            next.detail = if !next.available {
                "Connect Xreal One Pro before requesting a display mode change; hardware mode switching is performed on the glasses button unless host USB control is active.".to_string()
            } else if next.display_mode == mode {
                format!("Xreal One Pro is already in {} mode.", mode.label())
            } else {
                format!(
                    "Requested {} mode. Hardware mode switching on Xreal One Pro is performed on the glasses button unless host USB control is active.",
                    mode.label()
                )
            };
        }
    }
    next
}

/// Persisted Xreal One Pro host-preference filename inside `~/.config/flat3d/`.
pub const XREAL_HOST_FILE: &str = "xreal-host.json";

/// Persisted subset of [`XrealHostState`] saved across Desktop Mode sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct XrealHostPrefs {
    pub keep_awake: bool,
    pub brightness: u8,
}

impl Default for XrealHostPrefs {
    fn default() -> Self {
        Self {
            keep_awake: false,
            brightness: DEFAULT_BRIGHTNESS,
        }
    }
}

/// Loads saved Xreal host preferences from `config_dir/xreal-host.json`, falling back to defaults
/// if the file does not yet exist.
pub fn load_host_prefs(
    config_dir: &std::path::Path,
) -> Result<XrealHostPrefs, crate::api::ApiError> {
    let path = config_dir.join(XREAL_HOST_FILE);
    match std::fs::read_to_string(&path) {
        Ok(raw) => {
            let mut prefs: XrealHostPrefs = serde_json::from_str(&raw).map_err(|e| {
                crate::api::ApiError::new("parse", &format!("invalid xreal-host.json: {e}"))
            })?;
            prefs.brightness = prefs.brightness.min(100);
            Ok(prefs)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(XrealHostPrefs::default()),
        Err(e) => Err(crate::api::ApiError::new(
            "io",
            &format!("could not read xreal-host.json: {e}"),
        )),
    }
}

/// Atomically saves Xreal host preferences into `config_dir/xreal-host.json`.
pub fn save_host_prefs(
    config_dir: &std::path::Path,
    prefs: &XrealHostPrefs,
) -> Result<(), crate::api::ApiError> {
    let mut sanitized = prefs.clone();
    sanitized.brightness = sanitized.brightness.min(100);
    let json = serde_json::to_string_pretty(&sanitized).map_err(|e| {
        crate::api::ApiError::new(
            "serialize",
            &format!("could not encode xreal-host.json: {e}"),
        )
    })?;
    let path = config_dir.join(XREAL_HOST_FILE);
    crate::fsx::write_atomic(&path, json.as_bytes()).map_err(|e| {
        crate::api::ApiError::new("io", &format!("could not write xreal-host.json: {e}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_maps_all_glasses_states_and_optional_hint() {
        let disconnected = probe_host_state(GlassesState::NotConnected, None);
        assert!(!disconnected.available);
        assert_eq!(disconnected.display_mode, XrealDisplayMode::Unknown);
        assert_eq!(disconnected.brightness, DEFAULT_BRIGHTNESS);
        assert!(!disconnected.keep_awake);
        assert!(disconnected.detail.contains("not connected"));

        let normal = probe_host_state(GlassesState::Normal, Some("card0-DP-1"));
        assert!(normal.available);
        assert_eq!(normal.display_mode, XrealDisplayMode::Normal2d);
        assert!(normal.detail.contains("card0-DP-1"));
        assert!(normal.detail.contains("on-glasses button"));

        let three_d = probe_host_state(GlassesState::ThreeD, Some("  card0-DP-2  "));
        assert!(three_d.available);
        assert_eq!(three_d.display_mode, XrealDisplayMode::Stereo3d);
        assert!(three_d.detail.contains("card0-DP-2"));
        assert!(three_d.detail.contains("Full-SBS 3D"));
    }

    #[test]
    fn apply_keep_awake_and_brightness_clamping() {
        let base = probe_host_state(GlassesState::ThreeD, None);

        let awake = apply_host_command(&base, XrealHostCommand::SetKeepAwake(true));
        assert!(awake.keep_awake);
        assert!(awake.detail.contains("enabled"));

        let asleep = apply_host_command(&awake, XrealHostCommand::SetKeepAwake(false));
        assert!(!asleep.keep_awake);
        assert!(asleep.detail.contains("disabled"));

        let clamped = apply_host_command(&base, XrealHostCommand::SetBrightness(180));
        assert_eq!(clamped.brightness, 100);
        assert!(clamped.detail.contains("100%"));

        let zero = apply_host_command(&base, XrealHostCommand::SetBrightness(0));
        assert_eq!(zero.brightness, 0);
        assert!(zero.detail.contains("0%"));
    }

    #[test]
    fn apply_request_mode_reports_honest_hardware_behavior() {
        let normal = probe_host_state(GlassesState::Normal, None);
        let req_3d = apply_host_command(
            &normal,
            XrealHostCommand::RequestMode(XrealDisplayMode::Stereo3d),
        );
        assert_eq!(req_3d.display_mode, XrealDisplayMode::Normal2d);
        assert!(req_3d.detail.contains("Full-SBS 3D"));
        assert!(req_3d.detail.contains("glasses button"));
        assert!(req_3d.detail.contains("host USB control"));

        let req_same = apply_host_command(
            &normal,
            XrealHostCommand::RequestMode(XrealDisplayMode::Normal2d),
        );
        assert!(req_same.detail.contains("already in Normal 2D"));

        let disconnected = probe_host_state(GlassesState::NotConnected, None);
        let req_disc = apply_host_command(
            &disconnected,
            XrealHostCommand::RequestMode(XrealDisplayMode::Stereo3d),
        );
        assert!(!req_disc.available);
        assert!(req_disc.detail.contains("glasses button"));
    }
}
