//! Pure Elm state, messages, and transitions for the **Glasses** tab (`Tab::Glasses`).
//!
//! Manages the live SBS stereo calibration preview controls (`test_depth`, `show_crosshair`,
//! `swap_eyes`, `sbs_preview_active`) and delegates Xreal One Pro host controls (`keep_awake`,
//! `brightness`, `display_mode`) through [`flat3d_inject::xreal_host::apply_host_command`]
//! while emitting declarative [`GlassesEffect`] values. Zero I/O happens here.

use flat3d_inject::xreal_host::{
    apply_host_command, FirmwareInfo, XrealDisplayMode, XrealHostCommand, XrealHostState,
    XREAL_OTA_URL,
};

/// Maximum brightness percentage accepted by Xreal host controls.
const MAX_BRIGHTNESS: u8 = 100;

/// View-model state owned by the **Glasses** tab.
#[derive(Debug, Clone, PartialEq)]
pub struct GlassesPageState {
    /// Latest Xreal host-control state reported by or optimistically applied against the engine.
    pub host: XrealHostState,
    /// Normalized stereo separation depth (`0.0..=1.0`) for the SBS calibration preview.
    pub test_depth: f32,
    /// Whether alignment crosshairs are drawn inside each stereo calibration eye pane.
    pub show_crosshair: bool,
    /// Whether the left and right stereo preview panes are swapped for eye-dominance testing.
    pub swap_eyes: bool,
    /// Whether the interactive SBS calibration preview viewport is active.
    pub sbs_preview_active: bool,
    /// Latest installed vs. online Xreal One Pro firmware check result.
    pub firmware: FirmwareInfo,
    /// `true` while an asynchronous firmware probe is in flight.
    pub firmware_loading: bool,
}

impl Default for GlassesPageState {
    fn default() -> Self {
        Self {
            host: XrealHostState::default(),
            test_depth: 0.5,
            show_crosshair: true,
            swap_eyes: false,
            sbs_preview_active: true,
            firmware: FirmwareInfo {
                download_url: XREAL_OTA_URL.to_string(),
                ..FirmwareInfo::default()
            },
            firmware_loading: false,
        }
    }
}

/// Messages handled by the **Glasses** tab state machine.
#[derive(Debug, Clone, PartialEq)]
pub enum GlassesMessage {
    /// Fresh Xreal host-control state loaded from the engine.
    HostLoaded(XrealHostState),
    /// User toggled the Xreal keep-awake switch.
    SetKeepAwake(bool),
    /// User adjusted the Xreal brightness slider (`0..=100`).
    SetBrightness(u8),
    /// User selected an electrochromic dimmer level (`0` = Clear, `1` = Shade, `2` = Theatre).
    SetDimmer(u8),
    /// User adjusted the color temperature slider (`0..=8`).
    SetColorTemp(u8),
    /// User toggled the glasses OLED display on or off.
    SetScreenEnabled(bool),
    /// User clicked Recenter.
    Recenter,
    /// User pressed one of the display-mode buttons (Normal 2D or Full-SBS 3D).
    RequestMode(XrealDisplayMode),
    /// User moved the stereo calibration test-depth slider (`0.0..=1.0`).
    SetTestDepth(f32),
    /// User toggled calibration alignment crosshairs.
    ToggleCrosshair(bool),
    /// User toggled swapping the left and right calibration preview panes.
    ToggleSwapEyes(bool),
    /// User toggled the interactive SBS calibration preview on or off.
    ToggleCalibrationPreview(bool),
    /// User requested a fresh installed + online firmware check.
    CheckFirmware,
    /// Engine returned the latest installed + online firmware check result.
    FirmwareLoaded(FirmwareInfo),
    /// User clicked the red outdated-firmware alert to open the official download page.
    OpenFirmwareDownload,
}

/// Declarative side-effect emitted by [`update`] when a host command must be sent to the engine.
#[derive(Debug, Clone, PartialEq)]
pub enum GlassesEffect {
    /// Forward an [`XrealHostCommand`] to the engine's Xreal host bridge.
    ApplyHostCommand(XrealHostCommand),
    /// Probe the glasses' installed firmware and check the latest online release.
    CheckFirmware,
    /// Open an external `https://` URL in the user's browser.
    OpenUrl(String),
}

/// Pure reducer applying one [`GlassesMessage`] to [`GlassesPageState`].
///
/// - Clamps `test_depth` to `0.0..=1.0` (mapping `NaN` to `0.0`).
/// - Clamps `brightness` to `0..=100`.
/// - Applies host commands optimistically via [`apply_host_command`] and returns
///   `vec![GlassesEffect::ApplyHostCommand(...)]`.
pub fn update(state: &mut GlassesPageState, msg: GlassesMessage) -> Vec<GlassesEffect> {
    match msg {
        GlassesMessage::HostLoaded(host) => {
            state.host = host;
            vec![]
        }
        GlassesMessage::SetKeepAwake(on) => {
            state.host = apply_host_command(&state.host, XrealHostCommand::SetKeepAwake(on));
            vec![GlassesEffect::ApplyHostCommand(
                XrealHostCommand::SetKeepAwake(on),
            )]
        }
        GlassesMessage::SetBrightness(level) => {
            let clamped = level.min(MAX_BRIGHTNESS);
            state.host = apply_host_command(&state.host, XrealHostCommand::SetBrightness(clamped));
            vec![GlassesEffect::ApplyHostCommand(
                XrealHostCommand::SetBrightness(clamped),
            )]
        }
        GlassesMessage::SetDimmer(level) => {
            let clamped = level.min(2);
            state.host = apply_host_command(&state.host, XrealHostCommand::SetDimmer(clamped));
            vec![GlassesEffect::ApplyHostCommand(
                XrealHostCommand::SetDimmer(clamped),
            )]
        }
        GlassesMessage::SetColorTemp(level) => {
            let clamped = level.min(8);
            state.host = apply_host_command(&state.host, XrealHostCommand::SetColorTemp(clamped));
            vec![GlassesEffect::ApplyHostCommand(
                XrealHostCommand::SetColorTemp(clamped),
            )]
        }
        GlassesMessage::SetScreenEnabled(on) => {
            state.host = apply_host_command(&state.host, XrealHostCommand::SetScreenEnabled(on));
            vec![GlassesEffect::ApplyHostCommand(
                XrealHostCommand::SetScreenEnabled(on),
            )]
        }
        GlassesMessage::Recenter => {
            state.host = apply_host_command(&state.host, XrealHostCommand::Recenter);
            vec![GlassesEffect::ApplyHostCommand(XrealHostCommand::Recenter)]
        }
        GlassesMessage::RequestMode(mode) => {
            let mode_copy = duplicate_mode(&mode);
            state.host = apply_host_command(&state.host, XrealHostCommand::RequestMode(mode));
            vec![GlassesEffect::ApplyHostCommand(
                XrealHostCommand::RequestMode(mode_copy),
            )]
        }
        GlassesMessage::SetTestDepth(depth) => {
            state.test_depth = if depth.is_nan() {
                0.0
            } else {
                depth.clamp(0.0, 1.0)
            };
            vec![]
        }
        GlassesMessage::ToggleCrosshair(show) => {
            state.show_crosshair = show;
            vec![]
        }
        GlassesMessage::ToggleSwapEyes(swap) => {
            state.swap_eyes = swap;
            vec![]
        }
        GlassesMessage::ToggleCalibrationPreview(active) => {
            state.sbs_preview_active = active;
            vec![]
        }
        GlassesMessage::CheckFirmware => {
            state.firmware_loading = true;
            vec![GlassesEffect::CheckFirmware]
        }
        GlassesMessage::FirmwareLoaded(info) => {
            state.firmware_loading = false;
            state.firmware = info;
            vec![]
        }
        GlassesMessage::OpenFirmwareDownload => {
            let url = if state.firmware.download_url.is_empty() {
                XREAL_OTA_URL.to_string()
            } else {
                state.firmware.download_url.clone()
            };
            vec![GlassesEffect::OpenUrl(url)]
        }
    }
}

fn duplicate_mode(mode: &XrealDisplayMode) -> XrealDisplayMode {
    match mode {
        XrealDisplayMode::Unknown => XrealDisplayMode::Unknown,
        XrealDisplayMode::Normal2d => XrealDisplayMode::Normal2d,
        XrealDisplayMode::Stereo3d => XrealDisplayMode::Stereo3d,
    }
}
