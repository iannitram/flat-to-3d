//! Domain model and pure state transitions for Xreal One Pro host controls (`#512`).
//!
//! Host-side controls let the Desktop Mode app track display mode reported by DRM/sysfs alongside
//! local host preferences (keep-awake and target brightness), while remaining transparent about
//! hardware controls that require the glasses' physical buttons unless USB host control is active.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream};
use std::time::{Duration, Instant};

use crate::api::GlassesState;
use crate::exec::CommandRunner;
use crate::paths::EnginePaths;

/// Default target brightness percentage (`0..=100`) reported on initial host probe.
pub const DEFAULT_BRIGHTNESS: u8 = 80;
/// Default Xreal One Pro USB-network control channel endpoint.
pub const DEFAULT_CONTROL_ADDR: &str = "169.254.2.1:52999";
/// Short TCP connect/read/write timeout used for interactive host control commands.
pub const DEFAULT_CONTROL_TIMEOUT: Duration = Duration::from_millis(800);
/// Extended TCP connect/read/write timeout used for 2D/3D EDID + input-mode transitions.
pub const MODE_SWITCH_CONTROL_TIMEOUT: Duration = Duration::from_millis(2500);
/// Bounded TCP timeout used when restoring Normal 2D on game exit inside `flat3d-run`.
pub const FAST_RESTORE_CONTROL_TIMEOUT: Duration = Duration::from_millis(800);
/// Official Xreal web OTA firmware updater URL.
pub const XREAL_OTA_URL: &str = "https://www.xreal.com/ota";
/// Fallback latest Xreal One Pro firmware version when offline or unconfigured.
pub const FALLBACK_LATEST_FIRMWARE: &str = "1.9.2";

/// Status code returned by Xreal One / One Pro display setters while a display change settles.
pub const BUSY_STATUS: u64 = 5001;
/// Maximum retry window when the glasses answer [`BUSY_STATUS`].
pub const BUSY_DEADLINE: Duration = Duration::from_secs(8);
/// Pause between retries when the glasses answer [`BUSY_STATUS`].
pub const BUSY_PAUSE: Duration = Duration::from_millis(250);
/// Highest hardware brightness step accepted by `SET_BRIGHTNESS` (`0..=9`).
pub const MAX_BRIGHTNESS_LEVEL: u8 = 9;
/// Default wear-detection state restored when turning keep-awake off without a saved snapshot.
pub const DEFAULT_WEAR_DETECTION: bool = true;
/// Default sleep timer level restored when turning keep-awake off without a saved snapshot.
pub const DEFAULT_SLEEP_LEVEL: u32 = 2;
/// Fallback highest sleep timer level used when `GET_SLEEP_LEVEL_COUNT` is unavailable.
pub const FALLBACK_KEEP_AWAKE_SLEEP_LEVEL: u32 = 5;

const REQUEST_BIT: u32 = 0x8000_0000;
const GET_BODY: [u8; 2] = [0x18, 0x00];
const ACTION_BODY: [u8; 2] = [0x1A, 0x00];
const MAX_FRAME_LEN: usize = 65_536;
const MAX_SKIPPED_FRAMES: usize = 32;

/// Allow-listed Xreal One / One Pro TCP control opcodes matching `third_party/xreal/xreal_one_protocol.py`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum XrealOp {
    GetWearDetection = 0x2718,
    SetWearDetection = 0x2719,
    GetBrightness = 0x271B,
    SetBrightness = 0x271C,
    GetVersion = 0x271D,
    GetDimmer = 0x2726,
    SetDimmer = 0x2727,
    GetWearingState = 0x273C,
    SetScreenEnable = 0x2753,
    GetScreenEnable = 0x2754,
    GetEdid = 0x275E,
    SetEdid = 0x275F,
    GetTemperature = 0x2789,
    GetSleepLevelCount = 0x2805,
    GetSleepLevel = 0x2806,
    SetSleepLevel = 0x2807,
    GetColorTemp = 0x281F,
    SetColorTemp = 0x2820,
    GetInputMode = 0x2821,
    SetInputMode = 0x2822,
    GetUltrawide = 0x2825,
    SetUltrawide = 0x2826,
    Recenter = 0x2827,
    SetSpatialMode = 0x282C,
    GetSpatialMode = 0x28B5,
}

impl XrealOp {
    /// Wire message identifier (`u16` big-endian).
    pub const fn code(self) -> u16 {
        self as u16
    }

    /// Protocol operation name used in diagnostics.
    pub const fn name(self) -> &'static str {
        match self {
            Self::GetWearDetection => "GET_WEAR_DETECTION",
            Self::SetWearDetection => "SET_WEAR_DETECTION",
            Self::GetBrightness => "GET_BRIGHTNESS",
            Self::SetBrightness => "SET_BRIGHTNESS",
            Self::GetVersion => "GET_VERSION",
            Self::GetDimmer => "GET_DIMMER",
            Self::SetDimmer => "SET_DIMMER",
            Self::GetWearingState => "GET_WEARING_STATE",
            Self::SetScreenEnable => "SET_SCREEN_ENABLE",
            Self::GetScreenEnable => "GET_SCREEN_ENABLE",
            Self::GetEdid => "GET_EDID",
            Self::SetEdid => "SET_EDID",
            Self::GetTemperature => "GET_TEMPERATURE",
            Self::GetSleepLevelCount => "GET_SLEEP_LEVEL_COUNT",
            Self::GetSleepLevel => "GET_SLEEP_LEVEL",
            Self::SetSleepLevel => "SET_SLEEP_LEVEL",
            Self::GetColorTemp => "GET_COLOR_TEMP",
            Self::SetColorTemp => "SET_COLOR_TEMP",
            Self::GetInputMode => "GET_INPUT_MODE",
            Self::SetInputMode => "SET_INPUT_MODE",
            Self::GetUltrawide => "GET_ULTRAWIDE",
            Self::SetUltrawide => "SET_ULTRAWIDE",
            Self::Recenter => "RECENTER",
            Self::SetSpatialMode => "SET_SPATIAL_MODE",
            Self::GetSpatialMode => "GET_SPATIAL_MODE",
        }
    }
}

/// Electrochromic dimmer levels supported by `GET_DIMMER` / `SET_DIMMER`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u64)]
pub enum XrealDimmer {
    Clear = 0,
    Shade = 1,
    Theatre = 2,
}

impl TryFrom<u64> for XrealDimmer {
    type Error = XrealControlError;

    fn try_from(value: u64) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Clear),
            1 => Ok(Self::Shade),
            2 => Ok(Self::Theatre),
            other => Err(XrealControlError::Protocol(format!(
                "unknown dimmer level {other}"
            ))),
        }
    }
}

/// Spatial screen modes supported by `GET_SPATIAL_MODE` / `SET_SPATIAL_MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u64)]
pub enum XrealSpatialMode {
    Anchor = 0,
    Follow = 1,
    SideView = 2,
}

impl TryFrom<u64> for XrealSpatialMode {
    type Error = XrealControlError;

    fn try_from(value: u64) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Anchor),
            1 => Ok(Self::Follow),
            2 => Ok(Self::SideView),
            other => Err(XrealControlError::Protocol(format!(
                "unknown spatial mode {other}"
            ))),
        }
    }
}

/// Error returned by the pure-Rust Xreal One Pro TCP control channel client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XrealControlError {
    InvalidAddress(String),
    Io(String),
    Protocol(String),
    Rejected { op: XrealOp, status: u64 },
    Timeout(String),
    InvalidArgument(String),
}

impl fmt::Display for XrealControlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidAddress(msg) => write!(f, "invalid control address: {msg}"),
            Self::Io(msg) => write!(f, "control channel io: {msg}"),
            Self::Protocol(msg) => write!(f, "control protocol error: {msg}"),
            Self::Rejected { op, status } => {
                write!(f, "glasses rejected {}: status {status}", op.name())
            }
            Self::Timeout(msg) => write!(f, "control channel timeout: {msg}"),
            Self::InvalidArgument(msg) => write!(f, "invalid control argument: {msg}"),
        }
    }
}

impl std::error::Error for XrealControlError {}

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

/// Default color temperature level (`0..=8`).
pub const DEFAULT_COLOR_TEMP: u8 = 5;
/// EDID selector reported in Normal 2D mode on Xreal One Pro.
pub const EDID_NORMAL_2D: u64 = 9;
/// EDID selector reported in Full-SBS 3D (`3840x1080`) mode on Xreal One Pro.
pub const EDID_FULL_SBS_3D: u64 = 5;

/// Snapshot of host-side Xreal One Pro control state surfaced to Desktop Mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct XrealHostState {
    /// `true` when Xreal glasses are currently connected (in either 2D or 3D mode).
    pub available: bool,
    /// Whether the host requests keeping the glasses display awake.
    pub keep_awake: bool,
    /// Target brightness level clamped to `0..=100`.
    pub brightness: u8,
    /// Electrochromic dimmer level (`0` = clear, `1` = shade, `2` = theatre).
    #[serde(default)]
    pub dimmer: u8,
    /// Display color temperature level (`0` warmest .. `8` coolest).
    #[serde(default)]
    pub color_temp: u8,
    /// Whether the glasses OLED panels are enabled (`true` = on, `false` = blanked).
    #[serde(default)]
    pub screen_enabled: bool,
    /// Proximity sensor wearing state (`Some(true)` = worn, `Some(false)` = on desk).
    #[serde(default)]
    pub wearing: Option<bool>,
    /// Live glasses temperature in degrees Celsius, when available.
    #[serde(default)]
    pub temperature_c: Option<i32>,
    /// Detected display mode mapped from [`GlassesState`].
    pub display_mode: XrealDisplayMode,
    /// Human-readable explanation of current host vs. on-glasses controls.
    pub detail: String,
}

impl Default for XrealHostState {
    fn default() -> Self {
        Self {
            available: false,
            keep_awake: false,
            brightness: DEFAULT_BRIGHTNESS,
            dimmer: 0,
            color_temp: DEFAULT_COLOR_TEMP,
            screen_enabled: true,
            wearing: None,
            temperature_c: None,
            display_mode: XrealDisplayMode::Unknown,
            detail: String::new(),
        }
    }
}

/// User-initiated command sent from the Desktop Mode UI to update [`XrealHostState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XrealHostCommand {
    /// Toggle host keep-awake preference.
    SetKeepAwake(bool),
    /// Set target brightness percentage (clamped to `0..=100`).
    SetBrightness(u8),
    /// Set electrochromic dimmer level (`0..=2`).
    SetDimmer(u8),
    /// Set display color temperature level (`0..=8`).
    SetColorTemp(u8),
    /// Enable or blank the glasses OLED panels.
    SetScreenEnabled(bool),
    /// Recenter the glasses virtual screen.
    Recenter,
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
            display_mode: XrealDisplayMode::Unknown,
            detail: format!(
                "Glasses not connected{hint}. Connect Xreal One Pro to use host keep-awake and brightness controls; hardware 2D/3D switching uses the on-glasses button."
            ),
            ..XrealHostState::default()
        },
        GlassesState::Normal => XrealHostState {
            available: true,
            display_mode: XrealDisplayMode::Normal2d,
            detail: format!(
                "Connected in Normal 2D mode{hint}. Keep-awake and brightness can be adjusted from the host; use the on-glasses button to switch to Full-SBS 3D."
            ),
            ..XrealHostState::default()
        },
        GlassesState::ThreeD => XrealHostState {
            available: true,
            display_mode: XrealDisplayMode::Stereo3d,
            detail: format!(
                "Connected in Full-SBS 3D mode{hint}. Keep-awake and brightness can be adjusted from the host; use the on-glasses button to return to Normal 2D."
            ),
            ..XrealHostState::default()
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
        XrealHostCommand::SetDimmer(level) => {
            let clamped = level.min(2);
            next.dimmer = clamped;
            let label = match clamped {
                0 => "Clear",
                1 => "Shade",
                _ => "Theatre",
            };
            next.detail = format!("Electrochromic dimmer set to {label}.");
        }
        XrealHostCommand::SetColorTemp(level) => {
            let clamped = level.min(8);
            next.color_temp = clamped;
            next.detail = format!("Color temperature set to {clamped}/8.");
        }
        XrealHostCommand::SetScreenEnabled(on) => {
            next.screen_enabled = on;
            next.detail = if on {
                "Glasses display enabled.".to_string()
            } else {
                "Glasses display blanked.".to_string()
            };
        }
        XrealHostCommand::Recenter => {
            next.detail = if next.available {
                "Recentered glasses virtual screen.".to_string()
            } else {
                "Connect Xreal One Pro before recentering.".to_string()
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
    /// Pre-keep-awake wear-detection state captured from the glasses so disabling keep-awake
    /// restores the user's original setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_wear_detection: Option<bool>,
    /// Pre-keep-awake sleep timer level captured from the glasses for restoration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_sleep_level: Option<u32>,
    /// Pre-3D Normal-mode EDID selector (`GET_EDID`, `0x275E`) captured before switching to
    /// [`EDID_FULL_SBS_3D`] so returning to 2D restores the user's active refresh-rate slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_normal_edid: Option<u64>,
    /// Pre-3D UltraWide mode state (`GET_ULTRAWIDE`, `0x2825`) captured before switching to
    /// Full-SBS 3D.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_normal_ultrawide: Option<bool>,
}

impl Default for XrealHostPrefs {
    fn default() -> Self {
        Self {
            keep_awake: false,
            brightness: DEFAULT_BRIGHTNESS,
            saved_wear_detection: None,
            saved_sleep_level: None,
            saved_normal_edid: None,
            saved_normal_ultrawide: None,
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

/// Comparison state between the glasses' installed firmware and the latest known release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FirmwareStatus {
    /// Installed or latest firmware version is unavailable or could not be parsed.
    #[default]
    Unknown,
    /// Installed firmware is at or newer than the latest known release.
    UpToDate,
    /// Installed firmware is older than the latest known release.
    UpdateAvailable,
}

/// Snapshot of installed vs. latest Xreal One Pro firmware surfaced to the Glasses tab.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FirmwareInfo {
    /// Firmware version reported live by the connected glasses, if reachable.
    pub installed: Option<String>,
    /// Latest known firmware version (from an online feed or the local display profile).
    pub latest: Option<String>,
    /// Comparison verdict between `installed` and `latest`.
    pub status: FirmwareStatus,
    /// Official firmware update URL opened when the user clicks an outdated firmware alert.
    pub download_url: String,
    /// `true` when `latest` was fetched from an online feed rather than the local fallback.
    pub source_online: bool,
    /// Diagnostic summary describing the probe result.
    pub detail: String,
}

/// Parses a dotted firmware string like `"1.7.0.20250925155123"` or `"v1.9.2"` into
/// `(major, minor, patch, optional_build)`.
pub fn parse_version_tuple(raw: &str) -> Option<(u32, u32, u32, Option<u64>)> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let mut parts = stripped.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next()?.parse::<u32>().ok()?;
    let build = match parts.next() {
        Some(seg) if !seg.is_empty() => Some(seg.parse::<u64>().ok()?),
        _ => None,
    };
    Some((major, minor, patch, build))
}

/// Compares `installed` against `latest`, returning [`FirmwareStatus::UpdateAvailable`] when
/// `installed` is behind `latest`.
pub fn compare_firmware_versions(installed: &str, latest: &str) -> FirmwareStatus {
    let (Some(inst), Some(lat)) = (parse_version_tuple(installed), parse_version_tuple(latest))
    else {
        return FirmwareStatus::Unknown;
    };
    let inst_sem = (inst.0, inst.1, inst.2);
    let lat_sem = (lat.0, lat.1, lat.2);
    if inst_sem < lat_sem {
        return FirmwareStatus::UpdateAvailable;
    }
    if inst_sem > lat_sem {
        return FirmwareStatus::UpToDate;
    }
    match (inst.3, lat.3) {
        (Some(a), Some(b)) if a < b => FirmwareStatus::UpdateAvailable,
        _ => FirmwareStatus::UpToDate,
    }
}

/// Maps a UI brightness percentage (`0..=100`) to the Xreal hardware step (`0..=9`).
pub fn percent_to_brightness_level(percent: u8) -> u8 {
    ((u16::from(percent.min(100)) * u16::from(MAX_BRIGHTNESS_LEVEL) + 50) / 100) as u8
}

/// Maps an Xreal hardware brightness step (`0..=9`) to a UI brightness percentage (`0..=100`).
pub fn brightness_level_to_percent(level: u8) -> u8 {
    ((u16::from(level.min(MAX_BRIGHTNESS_LEVEL)) * 100 + 4) / u16::from(MAX_BRIGHTNESS_LEVEL)) as u8
}

/// Encodes an unsigned protobuf varint.
pub fn encode_varint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while value >= 0x80 {
        out.push(((value & 0x7F) as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
    out
}

/// Encodes a protobuf integer setter payload (`1a <len> 08 <varint>`), matching
/// `xreal_one_protocol.set_int_body`.
pub fn encode_set_int_body(value: u64) -> Vec<u8> {
    let mut inner = Vec::with_capacity(11);
    inner.push(0x08);
    inner.extend_from_slice(&encode_varint(value));
    let mut out = Vec::with_capacity(2 + inner.len());
    out.push(0x1A);
    out.extend_from_slice(&encode_varint(inner.len() as u64));
    out.extend_from_slice(&inner);
    out
}

/// Encodes a complete Xreal One control frame (`msg_id`, `len`, `txid | REQUEST_BIT`, `body`).
pub fn encode_frame(op: XrealOp, txid: u32, body: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(10 + body.len());
    let len_after_header = (4 + body.len()) as u32;
    frame.extend_from_slice(&op.code().to_be_bytes());
    frame.extend_from_slice(&len_after_header.to_be_bytes());
    frame.extend_from_slice(&(txid | REQUEST_BIT).to_be_bytes());
    frame.extend_from_slice(body);
    frame
}

/// Encodes a `GET_*` request frame (`GET_BODY = [0x18, 0x00]`).
pub fn encode_get_frame(op: XrealOp, txid: u32) -> [u8; 12] {
    let mut frame = [0u8; 12];
    let len_after_header = (4 + GET_BODY.len()) as u32;
    frame[0..2].copy_from_slice(&op.code().to_be_bytes());
    frame[2..6].copy_from_slice(&len_after_header.to_be_bytes());
    frame[6..10].copy_from_slice(&(txid | REQUEST_BIT).to_be_bytes());
    frame[10..12].copy_from_slice(&GET_BODY);
    frame
}

/// Encodes a `SET_*` integer request frame (`1a <len> 08 <varint>`).
pub fn encode_set_int_frame(op: XrealOp, txid: u32, value: u64) -> Vec<u8> {
    encode_frame(op, txid, &encode_set_int_body(value))
}

/// Encodes an action request frame (`ACTION_BODY = [0x1A, 0x00]`, e.g. `RECENTER`).
pub fn encode_action_frame(op: XrealOp, txid: u32) -> [u8; 12] {
    let mut frame = [0u8; 12];
    let len_after_header = (4 + ACTION_BODY.len()) as u32;
    frame[0..2].copy_from_slice(&op.code().to_be_bytes());
    frame[2..6].copy_from_slice(&len_after_header.to_be_bytes());
    frame[6..10].copy_from_slice(&(txid | REQUEST_BIT).to_be_bytes());
    frame[10..12].copy_from_slice(&ACTION_BODY);
    frame
}

/// Encodes one `GET_VERSION` (`0x271D`) request frame for the Xreal One control channel.
pub fn encode_get_version_frame(txid: u32) -> [u8; 12] {
    encode_get_frame(XrealOp::GetVersion, txid)
}

fn read_varint(buf: &[u8], idx: &mut usize) -> Result<u64, String> {
    let mut result = 0u64;
    let mut shift = 0u32;
    loop {
        let b = *buf.get(*idx).ok_or("truncated varint")?;
        *idx += 1;
        result |= u64::from(b & 0x7F) << shift;
        if (b & 0x80) == 0 {
            return Ok(result);
        }
        shift += 7;
        if shift > 63 {
            return Err("varint too long".into());
        }
    }
}

fn skip_field(buf: &[u8], idx: &mut usize, wire: u64) -> Result<(), String> {
    match wire {
        0 => {
            let _ = read_varint(buf, idx)?;
            Ok(())
        }
        1 => {
            if *idx + 8 > buf.len() {
                return Err("truncated fixed64 field".into());
            }
            *idx += 8;
            Ok(())
        }
        2 => {
            let len = read_varint(buf, idx)? as usize;
            if *idx + len > buf.len() {
                return Err("truncated length-delimited field".into());
            }
            *idx += len;
            Ok(())
        }
        5 => {
            if *idx + 4 > buf.len() {
                return Err("truncated fixed32 field".into());
            }
            *idx += 4;
            Ok(())
        }
        _ => Err(format!("unsupported protobuf wire type {wire}")),
    }
}

fn extract_field_bytes(buf: &[u8], target: u64) -> Result<Option<&[u8]>, String> {
    let mut idx = 0;
    let mut found = None;
    while idx < buf.len() {
        let key = read_varint(buf, &mut idx)?;
        let number = key >> 3;
        let wire = key & 7;
        if number == target && wire == 2 {
            let len = read_varint(buf, &mut idx)? as usize;
            if idx + len > buf.len() {
                return Err("truncated bytes field".into());
            }
            found = Some(&buf[idx..idx + len]);
            idx += len;
        } else {
            skip_field(buf, &mut idx, wire)?;
        }
    }
    Ok(found)
}

enum FieldValue<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Fixed32(f32),
}

fn parse_response_field2(
    op: XrealOp,
    payload: &[u8],
) -> Result<Option<FieldValue<'_>>, XrealControlError> {
    let nested = extract_field_bytes(payload, 4)
        .map_err(XrealControlError::Protocol)?
        .ok_or_else(|| {
            XrealControlError::Protocol(format!("{}: missing response field 4", op.name()))
        })?;
    let mut idx = 0;
    let mut status = 0u64;
    let mut value: Option<FieldValue<'_>> = None;
    while idx < nested.len() {
        let key = read_varint(nested, &mut idx).map_err(XrealControlError::Protocol)?;
        let number = key >> 3;
        let wire = key & 7;
        match (number, wire) {
            (1, 0) => {
                status = read_varint(nested, &mut idx).map_err(XrealControlError::Protocol)?;
            }
            (2, 0) => {
                let v = read_varint(nested, &mut idx).map_err(XrealControlError::Protocol)?;
                value = Some(FieldValue::Varint(v));
            }
            (2, 2) => {
                let len =
                    read_varint(nested, &mut idx).map_err(XrealControlError::Protocol)? as usize;
                if idx + len > nested.len() {
                    return Err(XrealControlError::Protocol(format!(
                        "{}: truncated response value",
                        op.name()
                    )));
                }
                value = Some(FieldValue::Bytes(&nested[idx..idx + len]));
                idx += len;
            }
            (2, 5) => {
                if idx + 4 > nested.len() {
                    return Err(XrealControlError::Protocol(format!(
                        "{}: truncated float response value",
                        op.name()
                    )));
                }
                let raw = [
                    nested[idx],
                    nested[idx + 1],
                    nested[idx + 2],
                    nested[idx + 3],
                ];
                value = Some(FieldValue::Fixed32(f32::from_le_bytes(raw)));
                idx += 4;
            }
            _ => skip_field(nested, &mut idx, wire).map_err(XrealControlError::Protocol)?,
        }
    }
    if status != 0 {
        return Err(XrealControlError::Rejected { op, status });
    }
    Ok(value)
}

/// Decodes a status-only response (used by `SET_*` and `RECENTER`).
pub fn decode_status_response(op: XrealOp, payload: &[u8]) -> Result<(), XrealControlError> {
    let _ = parse_response_field2(op, payload)?;
    Ok(())
}

/// Decodes an integer response (proto3 omits field 2 when its value is `0`).
pub fn decode_int_response(op: XrealOp, payload: &[u8]) -> Result<u64, XrealControlError> {
    match parse_response_field2(op, payload)? {
        None => Ok(0),
        Some(FieldValue::Varint(v)) => Ok(v),
        Some(FieldValue::Bytes(_)) | Some(FieldValue::Fixed32(_)) => Err(
            XrealControlError::Protocol(format!("{}: expected varint in field 2", op.name())),
        ),
    }
}

/// Decodes an IEEE-754 little-endian `f32` response (e.g. `GET_TEMPERATURE`).
pub fn decode_f32_response(op: XrealOp, payload: &[u8]) -> Result<f32, XrealControlError> {
    match parse_response_field2(op, payload)? {
        None => Ok(0.0),
        Some(FieldValue::Fixed32(v)) => Ok(v),
        Some(FieldValue::Varint(_)) | Some(FieldValue::Bytes(_)) => Err(
            XrealControlError::Protocol(format!("{}: expected float in field 2", op.name())),
        ),
    }
}

/// Decodes a UTF-8 string response (e.g. `GET_VERSION`).
pub fn decode_string_response(op: XrealOp, payload: &[u8]) -> Result<String, XrealControlError> {
    match parse_response_field2(op, payload)? {
        Some(FieldValue::Bytes(raw)) => {
            let text = std::str::from_utf8(raw)
                .map_err(|e| {
                    XrealControlError::Protocol(format!("{}: invalid utf8: {e}", op.name()))
                })?
                .trim()
                .to_string();
            if text.is_empty() {
                return Err(XrealControlError::Protocol(format!(
                    "{}: empty string response",
                    op.name()
                )));
            }
            Ok(text)
        }
        Some(FieldValue::Varint(_)) | Some(FieldValue::Fixed32(_)) => Err(
            XrealControlError::Protocol(format!("{}: expected string bytes in field 2", op.name())),
        ),
        None => Err(XrealControlError::Protocol(format!(
            "{}: missing string in response",
            op.name()
        ))),
    }
}

/// Decodes a `GET_VERSION` protobuf payload (after the 4-byte txid) into the firmware string.
pub fn decode_version_response(payload: &[u8]) -> Result<String, String> {
    decode_string_response(XrealOp::GetVersion, payload).map_err(|e| e.to_string())
}

/// Pure-Rust synchronous TCP client for the Xreal One Pro USB-network control channel
/// (`169.254.2.1:52999`).
pub struct XrealControlClient<S = TcpStream> {
    stream: S,
    txid: u32,
    busy_deadline: Duration,
    busy_pause: Duration,
}

fn is_ignored_virtual_iface(iface: &str) -> bool {
    iface == "lo"
        || [
            "tailscale",
            "wg",
            "tun",
            "tap",
            "mullvad",
            "virbr",
            "docker",
            "veth",
            "br-",
        ]
        .iter()
        .any(|prefix| iface.starts_with(prefix))
}

fn is_xreal_usb_net_iface(iface: &str) -> bool {
    for rel in ["../idVendor", "../../idVendor"] {
        let path = format!("/sys/class/net/{iface}/device/{rel}");
        if let Ok(vid) = std::fs::read_to_string(path) {
            if vid.trim().eq_ignore_ascii_case("3318") {
                return true;
            }
        }
    }
    false
}

/// Finds the most specific non-loopback, non-VPN/container interface in `/proc/net/route` matching
/// `target` (preferring an Xreal USB-C NIC with VID `0x3318` when present).
pub fn find_link_local_iface(route_table: &str, target: Ipv4Addr) -> Option<String> {
    let target_le = u32::from_le_bytes(target.octets());
    let mut best: Option<((bool, u32), String)> = None;
    for line in route_table.lines().skip(1) {
        let mut cols = line.split_whitespace();
        let Some(iface) = cols.next() else {
            continue;
        };
        if is_ignored_virtual_iface(iface) {
            continue;
        }
        let Some(dest_hex) = cols.next() else {
            continue;
        };
        // Skip Gateway, Flags, RefCnt, Use, Metric (cols 2..=6) to reach Mask (col 7).
        let Some(mask_hex) = cols.nth(5) else {
            continue;
        };
        let (Ok(dest), Ok(mask)) = (
            u32::from_str_radix(dest_hex, 16),
            u32::from_str_radix(mask_hex, 16),
        ) else {
            continue;
        };
        if mask == 0 {
            continue;
        }
        if (target_le & mask) == (dest & mask) {
            let rank = (is_xreal_usb_net_iface(iface), mask.count_ones());
            if best.as_ref().is_none_or(|(b, _)| rank > *b) {
                best = Some((rank, iface.to_string()));
            }
        }
    }
    best.map(|(_, iface)| iface)
}

#[cfg(target_os = "linux")]
fn connect_bound_to_device(
    v4: SocketAddrV4,
    iface: &str,
    timeout: Duration,
) -> std::io::Result<TcpStream> {
    use std::os::fd::FromRawFd;

    #[repr(C)]
    struct SockAddrIn {
        sin_family: u16,
        sin_port: u16,
        sin_addr: u32,
        sin_zero: [u8; 8],
    }

    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }

    const AF_INET: i32 = 2;
    const SOCK_STREAM: i32 = 1;
    const SOCK_NONBLOCK: i32 = 0o4000;
    const SOCK_CLOEXEC: i32 = 0o2000000;
    const SOL_SOCKET: i32 = 1;
    const SO_ERROR: i32 = 4;
    const SO_BINDTODEVICE: i32 = 25;
    const F_GETFL: i32 = 3;
    const F_SETFL: i32 = 4;
    const O_NONBLOCK: i32 = 0o4000;
    const POLLOUT: i16 = 0x0004;
    const EINPROGRESS: i32 = 115;

    extern "C" {
        fn socket(domain: i32, ty: i32, protocol: i32) -> i32;
        fn setsockopt(fd: i32, level: i32, optname: i32, optval: *const u8, optlen: u32) -> i32;
        fn getsockopt(fd: i32, level: i32, optname: i32, optval: *mut u8, optlen: *mut u32) -> i32;
        fn connect(fd: i32, addr: *const SockAddrIn, addrlen: u32) -> i32;
        fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
        fn fcntl(fd: i32, cmd: i32, ...) -> i32;
        fn close(fd: i32) -> i32;
    }

    let Ok(if_bytes) = std::ffi::CString::new(iface) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid interface name",
        ));
    };
    let fd = unsafe { socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let close_guard = |raw_fd: i32| {
        let _ = unsafe { close(raw_fd) };
    };

    let bytes = if_bytes.as_bytes_with_nul();
    if unsafe {
        setsockopt(
            fd,
            SOL_SOCKET,
            SO_BINDTODEVICE,
            bytes.as_ptr(),
            bytes.len() as u32,
        )
    } < 0
    {
        let err = std::io::Error::last_os_error();
        close_guard(fd);
        return Err(err);
    }

    let sa = SockAddrIn {
        sin_family: AF_INET as u16,
        sin_port: v4.port().to_be(),
        sin_addr: u32::from_ne_bytes(v4.ip().octets()),
        sin_zero: [0; 8],
    };
    let rc = unsafe {
        connect(
            fd,
            &sa as *const SockAddrIn,
            std::mem::size_of::<SockAddrIn>() as u32,
        )
    };
    if rc < 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() != Some(EINPROGRESS) {
            close_guard(fd);
            return Err(err);
        }
        let mut pfd = PollFd {
            fd,
            events: POLLOUT,
            revents: 0,
        };
        let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
        let prc = unsafe { poll(&mut pfd as *mut PollFd, 1, ms) };
        if prc == 0 {
            close_guard(fd);
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "timed out",
            ));
        }
        if prc < 0 {
            let perr = std::io::Error::last_os_error();
            close_guard(fd);
            return Err(perr);
        }
        let mut so_err: i32 = 0;
        let mut optlen = std::mem::size_of::<i32>() as u32;
        if unsafe {
            getsockopt(
                fd,
                SOL_SOCKET,
                SO_ERROR,
                (&mut so_err as *mut i32).cast::<u8>(),
                &mut optlen,
            )
        } < 0
        {
            let gerr = std::io::Error::last_os_error();
            close_guard(fd);
            return Err(gerr);
        }
        if so_err != 0 {
            close_guard(fd);
            return Err(std::io::Error::from_raw_os_error(so_err));
        }
    }

    let flags = unsafe { fcntl(fd, F_GETFL) };
    if flags >= 0 {
        let _ = unsafe { fcntl(fd, F_SETFL, flags & !O_NONBLOCK) };
    }
    Ok(unsafe { TcpStream::from_raw_fd(fd) })
}

impl XrealControlClient<TcpStream> {
    /// Connects to the Xreal One Pro control channel at `addr` with a short connect/read/write
    /// `timeout`.
    pub fn connect(addr: &str, timeout: Duration) -> Result<Self, XrealControlError> {
        let sock_addr: SocketAddr = addr
            .parse()
            .map_err(|e| XrealControlError::InvalidAddress(format!("'{addr}': {e}")))?;
        #[cfg(target_os = "linux")]
        let stream = if let SocketAddr::V4(v4) = sock_addr {
            if v4.ip().is_link_local() {
                let iface = std::fs::read_to_string("/proc/net/route")
                    .ok()
                    .and_then(|table| find_link_local_iface(&table, *v4.ip()));
                if let Some(iface) = iface {
                    connect_bound_to_device(v4, &iface, timeout)
                        .map_err(|e| XrealControlError::Io(format!("connect {addr}: {e}")))?
                } else {
                    TcpStream::connect_timeout(&sock_addr, timeout)
                        .map_err(|e| XrealControlError::Io(format!("connect {addr}: {e}")))?
                }
            } else {
                TcpStream::connect_timeout(&sock_addr, timeout)
                    .map_err(|e| XrealControlError::Io(format!("connect {addr}: {e}")))?
            }
        } else {
            TcpStream::connect_timeout(&sock_addr, timeout)
                .map_err(|e| XrealControlError::Io(format!("connect {addr}: {e}")))?
        };
        #[cfg(not(target_os = "linux"))]
        let stream = TcpStream::connect_timeout(&sock_addr, timeout)
            .map_err(|e| XrealControlError::Io(format!("connect {addr}: {e}")))?;
        let _ = stream.set_read_timeout(Some(timeout));
        let _ = stream.set_write_timeout(Some(timeout));
        let _ = stream.set_nodelay(true);
        Ok(Self::from_stream(stream))
    }
}

impl<S: Read + Write> XrealControlClient<S> {
    /// Wraps an existing `Read + Write` stream (used in tests and by [`Self::connect`]).
    pub fn from_stream(stream: S) -> Self {
        Self {
            stream,
            txid: 0,
            busy_deadline: BUSY_DEADLINE,
            busy_pause: BUSY_PAUSE,
        }
    }

    /// Overrides the `BUSY` (`5001`) retry deadline and pause interval.
    pub fn with_busy_retry(mut self, deadline: Duration, pause: Duration) -> Self {
        self.busy_deadline = deadline;
        self.busy_pause = pause;
        self
    }

    fn next_txid(&mut self) -> u32 {
        self.txid = (self.txid % 0x7FFF_FFFF) + 1;
        self.txid
    }

    fn request_raw(&mut self, op: XrealOp, body: &[u8]) -> Result<Vec<u8>, XrealControlError> {
        let txid = self.next_txid();
        let frame = encode_frame(op, txid, body);
        self.stream
            .write_all(&frame)
            .map_err(|e| XrealControlError::Io(format!("write {}: {e}", op.name())))?;

        for _ in 0..MAX_SKIPPED_FRAMES {
            let mut hdr = [0u8; 6];
            self.stream
                .read_exact(&mut hdr)
                .map_err(|e| XrealControlError::Io(format!("read header {}: {e}", op.name())))?;
            let msg_id = u16::from_be_bytes([hdr[0], hdr[1]]);
            let len = u32::from_be_bytes([hdr[2], hdr[3], hdr[4], hdr[5]]) as usize;
            if len > MAX_FRAME_LEN {
                return Err(XrealControlError::Protocol(format!(
                    "{}: frame too large ({len} bytes)",
                    op.name()
                )));
            }
            let mut resp_body = vec![0u8; len];
            self.stream
                .read_exact(&mut resp_body)
                .map_err(|e| XrealControlError::Io(format!("read body {}: {e}", op.name())))?;
            if resp_body.len() >= 4 {
                let rx_txid =
                    u32::from_be_bytes([resp_body[0], resp_body[1], resp_body[2], resp_body[3]]);
                if msg_id == op.code() && (rx_txid & !REQUEST_BIT) == txid {
                    return Ok(resp_body[4..].to_vec());
                }
            }
        }
        Err(XrealControlError::Timeout(format!(
            "timed out waiting for {} response after {MAX_SKIPPED_FRAMES} frames",
            op.name()
        )))
    }

    fn set_int_with_busy_retry(
        &mut self,
        op: XrealOp,
        value: u64,
    ) -> Result<(), XrealControlError> {
        let body = encode_set_int_body(value);
        let deadline = Instant::now() + self.busy_deadline;
        loop {
            let payload = self.request_raw(op, &body)?;
            match decode_status_response(op, &payload) {
                Ok(()) => return Ok(()),
                Err(XrealControlError::Rejected {
                    status: BUSY_STATUS,
                    ..
                }) if Instant::now() + self.busy_pause <= deadline => {
                    std::thread::sleep(self.busy_pause);
                }
                Err(err) => return Err(err),
            }
        }
    }

    /// Queries installed firmware version (`GET_VERSION`, `0x271D`).
    pub fn get_version(&mut self) -> Result<String, XrealControlError> {
        let payload = self.request_raw(XrealOp::GetVersion, &GET_BODY)?;
        decode_string_response(XrealOp::GetVersion, &payload)
    }

    /// Queries hardware brightness step (`GET_BRIGHTNESS`, `0x271B`, returns `0..=9`).
    pub fn get_brightness(&mut self) -> Result<u8, XrealControlError> {
        let payload = self.request_raw(XrealOp::GetBrightness, &GET_BODY)?;
        let raw = decode_int_response(XrealOp::GetBrightness, &payload)?;
        u8::try_from(raw)
            .map_err(|_| XrealControlError::Protocol(format!("brightness out of range: {raw}")))
    }

    /// Sets hardware brightness step (`SET_BRIGHTNESS`, `0x271C`, valid range `0..=9`).
    pub fn set_brightness(&mut self, level: u8) -> Result<(), XrealControlError> {
        if level > MAX_BRIGHTNESS_LEVEL {
            return Err(XrealControlError::InvalidArgument(format!(
                "brightness level must be 0..={MAX_BRIGHTNESS_LEVEL}, got {level}"
            )));
        }
        self.set_int_with_busy_retry(XrealOp::SetBrightness, u64::from(level))
    }

    /// Queries proximity wear-detection state (`GET_WEAR_DETECTION`, `0x2718`).
    pub fn get_wear_detection(&mut self) -> Result<bool, XrealControlError> {
        let payload = self.request_raw(XrealOp::GetWearDetection, &GET_BODY)?;
        Ok(decode_int_response(XrealOp::GetWearDetection, &payload)? != 0)
    }

    /// Enables or disables proximity wear-detection (`SET_WEAR_DETECTION`, `0x2719`).
    pub fn set_wear_detection(&mut self, on: bool) -> Result<(), XrealControlError> {
        self.set_int_with_busy_retry(XrealOp::SetWearDetection, u64::from(on))
    }

    /// Queries the number of supported sleep timer levels (`GET_SLEEP_LEVEL_COUNT`, `0x2805`).
    pub fn get_sleep_level_count(&mut self) -> Result<u32, XrealControlError> {
        let payload = self.request_raw(XrealOp::GetSleepLevelCount, &GET_BODY)?;
        let raw = decode_int_response(XrealOp::GetSleepLevelCount, &payload)?;
        u32::try_from(raw).map_err(|_| {
            XrealControlError::Protocol(format!("sleep level count out of range: {raw}"))
        })
    }

    /// Queries the current sleep timer level (`GET_SLEEP_LEVEL`, `0x2806`).
    pub fn get_sleep_level(&mut self) -> Result<u32, XrealControlError> {
        let payload = self.request_raw(XrealOp::GetSleepLevel, &GET_BODY)?;
        let raw = decode_int_response(XrealOp::GetSleepLevel, &payload)?;
        u32::try_from(raw)
            .map_err(|_| XrealControlError::Protocol(format!("sleep level out of range: {raw}")))
    }

    /// Sets the sleep timer level (`SET_SLEEP_LEVEL`, `0x2807`).
    pub fn set_sleep_level(&mut self, level: u32) -> Result<(), XrealControlError> {
        self.set_int_with_busy_retry(XrealOp::SetSleepLevel, u64::from(level))
    }

    /// Queries the electrochromic dimmer level (`GET_DIMMER`, `0x2726`).
    pub fn get_dimmer(&mut self) -> Result<XrealDimmer, XrealControlError> {
        let payload = self.request_raw(XrealOp::GetDimmer, &GET_BODY)?;
        XrealDimmer::try_from(decode_int_response(XrealOp::GetDimmer, &payload)?)
    }

    /// Sets the electrochromic dimmer level (`SET_DIMMER`, `0x2727`).
    pub fn set_dimmer(&mut self, dimmer: XrealDimmer) -> Result<(), XrealControlError> {
        self.set_int_with_busy_retry(XrealOp::SetDimmer, dimmer as u64)
    }

    /// Queries the spatial screen mode (`GET_SPATIAL_MODE`, `0x28B5`).
    pub fn get_spatial_mode(&mut self) -> Result<XrealSpatialMode, XrealControlError> {
        let payload = self.request_raw(XrealOp::GetSpatialMode, &GET_BODY)?;
        XrealSpatialMode::try_from(decode_int_response(XrealOp::GetSpatialMode, &payload)?)
    }

    /// Sets the spatial screen mode (`SET_SPATIAL_MODE`, `0x282C`), retrying on `BUSY` (`5001`).
    pub fn set_spatial_mode(&mut self, mode: XrealSpatialMode) -> Result<(), XrealControlError> {
        self.set_int_with_busy_retry(XrealOp::SetSpatialMode, mode as u64)
    }

    /// Queries whether UltraWide mode is enabled (`GET_ULTRAWIDE`, `0x2825`).
    pub fn get_ultrawide(&mut self) -> Result<bool, XrealControlError> {
        let payload = self.request_raw(XrealOp::GetUltrawide, &GET_BODY)?;
        Ok(decode_int_response(XrealOp::GetUltrawide, &payload)? != 0)
    }

    /// Enables or disables UltraWide mode (`SET_ULTRAWIDE`, `0x2826`), retrying on `BUSY` (`5001`).
    pub fn set_ultrawide(&mut self, on: bool) -> Result<(), XrealControlError> {
        self.set_int_with_busy_retry(XrealOp::SetUltrawide, u64::from(on))
    }

    /// Recenters the virtual screen (`RECENTER`, `0x2827`).
    pub fn recenter(&mut self) -> Result<(), XrealControlError> {
        let payload = self.request_raw(XrealOp::Recenter, &ACTION_BODY)?;
        decode_status_response(XrealOp::Recenter, &payload)
    }

    /// Queries color temperature level (`GET_COLOR_TEMP`, `0x281F`, `0..=8`).
    pub fn get_color_temp(&mut self) -> Result<u8, XrealControlError> {
        let payload = self.request_raw(XrealOp::GetColorTemp, &GET_BODY)?;
        let raw = decode_int_response(XrealOp::GetColorTemp, &payload)?;
        u8::try_from(raw)
            .map_err(|_| XrealControlError::Protocol(format!("color temp out of range: {raw}")))
    }

    /// Sets color temperature level (`SET_COLOR_TEMP`, `0x2820`, `0..=8`).
    pub fn set_color_temp(&mut self, level: u8) -> Result<(), XrealControlError> {
        self.set_int_with_busy_retry(XrealOp::SetColorTemp, u64::from(level.min(8)))
    }

    /// Queries OLED screen enable state (`GET_SCREEN_ENABLE`, `0x2754`).
    pub fn get_screen_enable(&mut self) -> Result<bool, XrealControlError> {
        let payload = self.request_raw(XrealOp::GetScreenEnable, &GET_BODY)?;
        Ok(decode_int_response(XrealOp::GetScreenEnable, &payload)? != 0)
    }

    /// Enables or blanks the OLED panels (`SET_SCREEN_ENABLE`, `0x2753`).
    pub fn set_screen_enable(&mut self, on: bool) -> Result<(), XrealControlError> {
        self.set_int_with_busy_retry(XrealOp::SetScreenEnable, u64::from(on))
    }

    /// Queries active EDID selector (`GET_EDID`, `0x275E`).
    pub fn get_edid(&mut self) -> Result<u64, XrealControlError> {
        let payload = self.request_raw(XrealOp::GetEdid, &GET_BODY)?;
        decode_int_response(XrealOp::GetEdid, &payload)
    }

    /// Sets active EDID selector (`SET_EDID`, `0x275F`).
    pub fn set_edid(&mut self, edid: u64) -> Result<(), XrealControlError> {
        self.set_int_with_busy_retry(XrealOp::SetEdid, edid)
    }

    /// Queries display input mode (`GET_INPUT_MODE`, `0x2821`).
    pub fn get_input_mode(&mut self) -> Result<bool, XrealControlError> {
        let payload = self.request_raw(XrealOp::GetInputMode, &GET_BODY)?;
        Ok(decode_int_response(XrealOp::GetInputMode, &payload)? != 0)
    }

    /// Sets display input mode (`SET_INPUT_MODE`, `0x2822`, `0` = 2D, `1` = SBS).
    pub fn set_input_mode(&mut self, sbs: bool) -> Result<(), XrealControlError> {
        self.set_int_with_busy_retry(XrealOp::SetInputMode, u64::from(sbs))
    }

    /// Queries proximity wearing state (`GET_WEARING_STATE`, `0x273C`).
    pub fn get_wearing_state(&mut self) -> Result<bool, XrealControlError> {
        let payload = self.request_raw(XrealOp::GetWearingState, &GET_BODY)?;
        Ok(decode_int_response(XrealOp::GetWearingState, &payload)? != 0)
    }

    /// Queries glasses temperature in degrees Celsius (`GET_TEMPERATURE`, `0x2789`).
    pub fn get_temperature_c(&mut self) -> Result<f32, XrealControlError> {
        let payload = self.request_raw(XrealOp::GetTemperature, &GET_BODY)?;
        decode_f32_response(XrealOp::GetTemperature, &payload)
    }
}

/// Queries the connected Xreal One Pro glasses at `addr` (e.g. `169.254.2.1:52999`) for their
/// installed firmware version.
pub fn query_installed_firmware(addr: &str, timeout: Duration) -> Result<String, String> {
    let mut client = XrealControlClient::connect(addr, timeout).map_err(|e| e.to_string())?;
    client.get_version().map_err(|e| e.to_string())
}

/// Resolves the Xreal One Pro TCP control endpoint from `xreal-one-pro.display`, falling back to
/// [`DEFAULT_CONTROL_ADDR`].
pub fn control_addr_for_paths(p: &EnginePaths) -> String {
    read_xreal_display_text(p)
        .as_deref()
        .and_then(|txt| display_kv_value(txt, "control-endpoint"))
        .unwrap_or(DEFAULT_CONTROL_ADDR)
        .to_string()
}

/// Applies keep-awake live to the glasses at `addr`.
///
/// When `on` is `true`, captures the current wear-detection and sleep-level settings (unless
/// already saved), disables wear detection, and raises the sleep level to `count - 1` (or
/// [`FALLBACK_KEEP_AWAKE_SLEEP_LEVEL`]). When `on` is `false`, restores the saved (or default)
/// wear-detection and sleep-level values.
pub fn apply_keep_awake_live(
    addr: &str,
    timeout: Duration,
    on: bool,
    saved_wear: Option<bool>,
    saved_sleep: Option<u32>,
) -> Result<(Option<bool>, Option<u32>), XrealControlError> {
    let mut client = XrealControlClient::connect(addr, timeout)?;
    if on {
        let prev_wear = match saved_wear {
            Some(v) => v,
            None => client
                .get_wear_detection()
                .unwrap_or(DEFAULT_WEAR_DETECTION),
        };
        let prev_sleep = match saved_sleep {
            Some(v) => v,
            None => client.get_sleep_level().unwrap_or(DEFAULT_SLEEP_LEVEL),
        };
        let target_sleep = client
            .get_sleep_level_count()
            .ok()
            .filter(|&count| count > 0)
            .map(|count| count - 1)
            .unwrap_or(FALLBACK_KEEP_AWAKE_SLEEP_LEVEL);
        client.set_wear_detection(false)?;
        client.set_sleep_level(target_sleep)?;
        Ok((Some(prev_wear), Some(prev_sleep)))
    } else {
        let restore_wear = saved_wear.unwrap_or(DEFAULT_WEAR_DETECTION);
        let restore_sleep = saved_sleep.unwrap_or(DEFAULT_SLEEP_LEVEL);
        client.set_wear_detection(restore_wear)?;
        client.set_sleep_level(restore_sleep)?;
        Ok((None, None))
    }
}

/// Applies a UI brightness percentage (`0..=100`) live to the glasses at `addr`, returning the
/// hardware brightness step (`0..=9`) that was written.
pub fn apply_brightness_live(
    addr: &str,
    timeout: Duration,
    percent: u8,
) -> Result<u8, XrealControlError> {
    let mut client = XrealControlClient::connect(addr, timeout)?;
    let level = percent_to_brightness_level(percent);
    client.set_brightness(level)?;
    Ok(level)
}

/// Applies electrochromic dimmer level (`0..=2`) live to the glasses at `addr`.
pub fn apply_dimmer_live(
    addr: &str,
    timeout: Duration,
    level: u8,
) -> Result<(), XrealControlError> {
    let mut client = XrealControlClient::connect(addr, timeout)?;
    let dimmer = match level.min(2) {
        0 => XrealDimmer::Clear,
        1 => XrealDimmer::Shade,
        _ => XrealDimmer::Theatre,
    };
    client.set_dimmer(dimmer)
}

/// Applies color temperature level (`0..=8`) live to the glasses at `addr`.
pub fn apply_color_temp_live(
    addr: &str,
    timeout: Duration,
    level: u8,
) -> Result<(), XrealControlError> {
    let mut client = XrealControlClient::connect(addr, timeout)?;
    client.set_color_temp(level.min(8))
}

/// Enables or blanks the glasses OLED panels live at `addr`.
pub fn apply_screen_enabled_live(
    addr: &str,
    timeout: Duration,
    on: bool,
) -> Result<(), XrealControlError> {
    let mut client = XrealControlClient::connect(addr, timeout)?;
    client.set_screen_enable(on)
}

/// Recenters the virtual screen live on the glasses at `addr`.
pub fn apply_recenter_live(addr: &str, timeout: Duration) -> Result<(), XrealControlError> {
    let mut client = XrealControlClient::connect(addr, timeout)?;
    client.recenter()
}

fn set_input_mode_with_reconnect(
    client: &mut XrealControlClient<TcpStream>,
    addr: &str,
    timeout: Duration,
    sbs: bool,
) -> Result<(), XrealControlError> {
    match client.set_input_mode(sbs) {
        Ok(()) => Ok(()),
        Err(XrealControlError::Io(_) | XrealControlError::Timeout(_)) => {
            std::thread::sleep(Duration::from_millis(150));
            let mut retry = XrealControlClient::connect(addr, timeout)?;
            retry.set_input_mode(sbs)
        }
        Err(other) => Err(other),
    }
}

/// Switches between Normal 2D and Full-SBS 3D mode live at `addr`, snapshotting the user's pre-3D
/// Normal EDID selector (`GET_EDID`) and UltraWide state (`GET_ULTRAWIDE`) into `prefs` before
/// entering [`EDID_FULL_SBS_3D`] (`5`), and restoring them on return to [`XrealDisplayMode::Normal2d`].
pub fn apply_display_mode_with_prefs(
    addr: &str,
    timeout: Duration,
    mode: XrealDisplayMode,
    prefs: &mut XrealHostPrefs,
) -> Result<(), XrealControlError> {
    let mut client = XrealControlClient::connect(addr, timeout)?;
    match mode {
        XrealDisplayMode::Stereo3d => {
            let cur_edid = client.get_edid().ok();
            let cur_uw = client.get_ultrawide().ok();
            if let Some(edid) = cur_edid.filter(|&e| e != EDID_FULL_SBS_3D) {
                prefs.saved_normal_edid = Some(edid);
                prefs.saved_normal_ultrawide = cur_uw;
            } else if prefs.saved_normal_ultrawide.is_none() && cur_edid != Some(EDID_FULL_SBS_3D) {
                prefs.saved_normal_ultrawide = cur_uw;
            }
            if cur_uw == Some(true) {
                let _ = client.set_ultrawide(false);
            }
            client.set_edid(EDID_FULL_SBS_3D)?;
            set_input_mode_with_reconnect(&mut client, addr, timeout, true)
        }
        XrealDisplayMode::Normal2d => {
            let target_edid = prefs
                .saved_normal_edid
                .filter(|&e| e != EDID_FULL_SBS_3D)
                .unwrap_or(EDID_NORMAL_2D);
            let restore_uw = prefs.saved_normal_ultrawide.unwrap_or(false);
            client.set_edid(target_edid)?;
            set_input_mode_with_reconnect(&mut client, addr, timeout, false)?;
            if restore_uw && client.set_ultrawide(true).is_err() {
                std::thread::sleep(Duration::from_millis(120));
                if let Ok(mut retry) = XrealControlClient::connect(addr, timeout) {
                    let _ = retry.set_ultrawide(true);
                }
            }
            prefs.saved_normal_edid = None;
            prefs.saved_normal_ultrawide = None;
            Ok(())
        }
        XrealDisplayMode::Unknown => Ok(()),
    }
}

/// Switches between Normal 2D and Full-SBS 3D mode live at `addr` via `SET_EDID` +
/// `SET_INPUT_MODE`.
pub fn apply_display_mode_live(
    addr: &str,
    timeout: Duration,
    mode: XrealDisplayMode,
) -> Result<(), XrealControlError> {
    let mut prefs = XrealHostPrefs::default();
    apply_display_mode_with_prefs(addr, timeout, mode, &mut prefs)
}

/// Switches Xreal display mode using `paths` (`xreal-one-pro.display` endpoint + saved
/// `xreal-host.json` Normal EDID/UltraWide snapshot).
pub fn apply_display_mode_for_paths(
    paths: &EnginePaths,
    mode: XrealDisplayMode,
    timeout: Duration,
) -> Result<(), XrealControlError> {
    let addr = control_addr_for_paths(paths);
    let mut prefs = load_host_prefs(&paths.config).unwrap_or_default();
    apply_display_mode_with_prefs(&addr, timeout, mode, &mut prefs)?;
    let _ = save_host_prefs(&paths.config, &prefs);
    Ok(())
}

/// Switches connected Xreal glasses to `mode` over USB (`169.254.2.1:52999`, retrying transient
/// link-local startup errors) and waits up to `wait_drm` for two consecutive DRM sysfs probes to
/// settle on the target mode.
pub fn switch_and_wait_drm_for_paths(
    paths: &EnginePaths,
    mode: XrealDisplayMode,
    wait_drm: Duration,
) -> Result<crate::api::StatusReport, crate::api::ApiError> {
    let initial = crate::glasses::detect_in_paths(paths)
        .map_err(|e| crate::api::ApiError::new("io", &e.to_string()))?;
    if initial.state == GlassesState::NotConnected {
        return Err(crate::api::ApiError::new(
            "refused",
            "Xreal glasses are not connected",
        ));
    }
    let target = match mode {
        XrealDisplayMode::Stereo3d => GlassesState::ThreeD,
        XrealDisplayMode::Normal2d => GlassesState::Normal,
        XrealDisplayMode::Unknown => return Ok(initial.to_status_report()),
    };
    if initial.state == target {
        return Ok(initial.to_status_report());
    }

    let mut last_err = None;
    for attempt in 0..3 {
        match apply_display_mode_for_paths(paths, mode, MODE_SWITCH_CONTROL_TIMEOUT) {
            Ok(()) => {
                last_err = None;
                break;
            }
            Err(err) => {
                let retryable = matches!(
                    err,
                    XrealControlError::Io(_) | XrealControlError::Timeout(_)
                );
                last_err = Some(err);
                if !retryable || attempt == 2 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(350));
            }
        }
    }
    if let Some(err) = last_err {
        return Err(crate::api::ApiError::new(
            "command-failed",
            &format!("Xreal USB mode switch failed: {err}"),
        ));
    }

    let deadline = Instant::now() + wait_drm;
    let mut consecutive = 0u8;
    let mut latest = initial;
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(125));
        if let Ok(report) = crate::glasses::detect_in_paths(paths) {
            latest = report;
            if latest.state == target {
                consecutive += 1;
                if consecutive >= 2 {
                    return Ok(latest.to_status_report());
                }
            } else {
                consecutive = 0;
            }
        }
    }
    Ok(latest.to_status_report())
}

/// Snapshot of live host telemetry read from the glasses over `169.254.2.1:52999`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LiveHostTelemetry {
    pub brightness_pct: Option<u8>,
    pub dimmer: Option<u8>,
    pub color_temp: Option<u8>,
    pub screen_enabled: Option<bool>,
    pub wearing: Option<bool>,
    pub temperature_c: Option<i32>,
}

/// Probes live brightness, dimmer, color temp, screen power, wearing state, and temperature.
pub fn probe_live_host_telemetry(addr: &str, timeout: Duration) -> Option<LiveHostTelemetry> {
    let mut client = XrealControlClient::connect(addr, timeout).ok()?;
    Some(LiveHostTelemetry {
        brightness_pct: client
            .get_brightness()
            .ok()
            .map(brightness_level_to_percent),
        dimmer: client.get_dimmer().ok().map(|d| d as u8),
        color_temp: client.get_color_temp().ok(),
        screen_enabled: client.get_screen_enable().ok(),
        wearing: client.get_wearing_state().ok(),
        temperature_c: client
            .get_temperature_c()
            .ok()
            .filter(|t| t.is_finite())
            .map(|t| t.round() as i32),
    })
}

fn display_kv_value<'a>(text: &'a str, target_key: &str) -> Option<&'a str> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((key, val)) = trimmed.split_once(':') {
            if key.trim() == target_key {
                let value = val.trim();
                if !value.is_empty() {
                    return Some(value);
                }
            }
        }
    }
    None
}

/// Parses a latest-firmware response body in either JSON (`latest_firmware` / `latest` /
/// `version` + optional `download_url` / `url`) or key-value `.display` format.
pub fn parse_latest_firmware_text(text: &str) -> Option<(String, Option<String>)> {
    let trimmed = text.trim();
    if trimmed.starts_with('{') {
        let val: serde_json::Value = serde_json::from_str(trimmed).ok()?;
        let version = ["latest_firmware", "latest", "version"]
            .into_iter()
            .find_map(|k| val.get(k).and_then(|v| v.as_str()))
            .map(str::trim)
            .filter(|s| !s.is_empty())?
            .to_string();
        let url = ["download_url", "firmware_url", "url"]
            .into_iter()
            .find_map(|k| val.get(k).and_then(|v| v.as_str()))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        return Some((version, url));
    }
    let version = display_kv_value(trimmed, "latest-firmware")?.to_string();
    let url = display_kv_value(trimmed, "firmware-url").map(str::to_string);
    Some((version, url))
}

/// Fetches the latest firmware version from `feed_url` via `curl` through [`CommandRunner`],
/// falling back to `local_display_text` and [`FALLBACK_LATEST_FIRMWARE`] when offline.
pub fn fetch_latest_firmware(
    runner: &mut dyn CommandRunner,
    feed_url: Option<&str>,
    local_display_text: Option<&str>,
) -> (Option<String>, String, bool) {
    let fallback_ver = local_display_text
        .and_then(|txt| display_kv_value(txt, "latest-firmware"))
        .unwrap_or(FALLBACK_LATEST_FIRMWARE)
        .to_string();
    let fallback_url = local_display_text
        .and_then(|txt| display_kv_value(txt, "firmware-url"))
        .unwrap_or(XREAL_OTA_URL)
        .to_string();

    if let Some(url) = feed_url.map(str::trim).filter(|u| !u.is_empty()) {
        if url.starts_with("https://") || url.starts_with("http://") {
            let cmd = vec![
                "curl".to_string(),
                "-fsSL".to_string(),
                "--max-time".to_string(),
                "6".to_string(),
                url.to_string(),
            ];
            let out = runner.run(&cmd);
            if out.success {
                if let Some((ver, dl)) = parse_latest_firmware_text(&out.stdout) {
                    return (Some(ver), dl.unwrap_or(fallback_url), true);
                }
            }
        }
    }

    (Some(fallback_ver), fallback_url, false)
}

fn read_xreal_display_text(p: &EnginePaths) -> Option<String> {
    for dir in &p.display_dirs {
        let candidate = dir.join("xreal-one-pro.display");
        if let Ok(text) = std::fs::read_to_string(&candidate) {
            return Some(text);
        }
    }
    None
}

/// Probes connected Xreal One Pro glasses for installed firmware and checks the latest release.
pub fn check_firmware(p: &EnginePaths, runner: &mut dyn CommandRunner) -> FirmwareInfo {
    let display_text = read_xreal_display_text(p);
    let control_addr = display_text
        .as_deref()
        .and_then(|txt| display_kv_value(txt, "control-endpoint"))
        .unwrap_or(DEFAULT_CONTROL_ADDR);
    let env_feed = std::env::var("FLAT3D_FIRMWARE_FEED_URL")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let feed_url = env_feed.as_deref().or_else(|| {
        display_text
            .as_deref()
            .and_then(|txt| display_kv_value(txt, "firmware-feed-url"))
    });

    let installed_res = query_installed_firmware(control_addr, Duration::from_millis(800));
    let (latest, download_url, source_online) =
        fetch_latest_firmware(runner, feed_url, display_text.as_deref());

    let (installed, detail) = match installed_res {
        Ok(ver) => {
            let msg = format!("Installed firmware {ver}");
            (Some(ver), msg)
        }
        Err(err) => (None, format!("Firmware probe unavailable: {err}")),
    };

    let status = match (&installed, &latest) {
        (Some(inst), Some(lat)) => compare_firmware_versions(inst, lat),
        _ => FirmwareStatus::Unknown,
    };

    FirmwareInfo {
        installed,
        latest,
        status,
        download_url,
        source_online,
        detail,
    }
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

    #[test]
    fn wire_codec_round_trips_get_version_and_handles_rejections() {
        let frame = encode_get_version_frame(1);
        assert_eq!(
            frame,
            [0x27, 0x1D, 0x00, 0x00, 0x00, 0x06, 0x80, 0x00, 0x00, 0x01, 0x18, 0x00]
        );

        // Nested field 2 = "1.7.0.20250925155123" inside top-level field 4.
        let ver = b"1.7.0.20250925155123";
        let mut nested = vec![0x12, ver.len() as u8];
        nested.extend_from_slice(ver);
        let mut payload = vec![0x22, nested.len() as u8];
        payload.extend_from_slice(&nested);
        assert_eq!(
            decode_version_response(&payload).unwrap(),
            "1.7.0.20250925155123"
        );

        // Status 5001 (field 1 = varint 5001) -> Rejected error.
        let rejected_nested = [0x08, 0x89, 0x27];
        let mut rejected_payload = vec![0x22, rejected_nested.len() as u8];
        rejected_payload.extend_from_slice(&rejected_nested);
        let err = decode_version_response(&rejected_payload).unwrap_err();
        assert!(err.contains("5001"));
    }

    #[test]
    fn firmware_version_comparison_detects_behind_and_up_to_date() {
        assert_eq!(
            compare_firmware_versions("1.7.0.20250925155123", "1.9.2"),
            FirmwareStatus::UpdateAvailable
        );
        assert_eq!(
            compare_firmware_versions("1.9.2.20260901000000", "1.9.2"),
            FirmwareStatus::UpToDate
        );
        assert_eq!(
            compare_firmware_versions("v1.10.0", "1.9.2"),
            FirmwareStatus::UpToDate
        );
        assert_eq!(
            compare_firmware_versions("bad", "1.9.2"),
            FirmwareStatus::Unknown
        );
    }

    #[test]
    fn latest_firmware_parser_and_runner_support_online_and_offline_fallback() {
        let json = r#"{"latest_firmware":"1.9.5","download_url":"https://www.xreal.com/ota"}"#;
        assert_eq!(
            parse_latest_firmware_text(json),
            Some((
                "1.9.5".to_string(),
                Some("https://www.xreal.com/ota".to_string())
            ))
        );

        let display = "latest-firmware: 1.9.2\nfirmware-url: https://www.xreal.com/ota\n";
        assert_eq!(
            parse_latest_firmware_text(display),
            Some((
                "1.9.2".to_string(),
                Some("https://www.xreal.com/ota".to_string())
            ))
        );

        let mut ok_runner = crate::testing::FakeRunner::new().ok(&["curl"], json);
        let (ver, url, online) = fetch_latest_firmware(
            &mut ok_runner,
            Some("https://example.invalid/xreal.json"),
            Some(display),
        );
        assert_eq!(ver.as_deref(), Some("1.9.5"));
        assert_eq!(url, "https://www.xreal.com/ota");
        assert!(online);

        let mut offline_runner = crate::testing::FakeRunner::new().fail(&["curl"], "offline");
        let (ver_off, url_off, online_off) = fetch_latest_firmware(
            &mut offline_runner,
            Some("https://example.invalid/xreal.json"),
            Some(display),
        );
        assert_eq!(ver_off.as_deref(), Some("1.9.2"));
        assert_eq!(url_off, "https://www.xreal.com/ota");
        assert!(!online_off);
    }

    fn build_response_frame(op: XrealOp, txid: u32, status: u64, int_val: Option<u64>) -> Vec<u8> {
        let mut nested = Vec::new();
        if status != 0 {
            nested.push(0x08);
            nested.extend_from_slice(&encode_varint(status));
        }
        if let Some(v) = int_val {
            nested.push(0x10);
            nested.extend_from_slice(&encode_varint(v));
        }
        let mut payload = Vec::new();
        payload.push(0x22);
        payload.extend_from_slice(&encode_varint(nested.len() as u64));
        payload.extend_from_slice(&nested);

        let mut frame = Vec::new();
        let len = (4 + payload.len()) as u32;
        frame.extend_from_slice(&op.code().to_be_bytes());
        frame.extend_from_slice(&len.to_be_bytes());
        frame.extend_from_slice(&txid.to_be_bytes());
        frame.extend_from_slice(&payload);
        frame
    }

    fn read_request_frame(stream: &mut TcpStream) -> (u16, u32, Vec<u8>) {
        let mut hdr = [0u8; 6];
        stream.read_exact(&mut hdr).unwrap();
        let msg_id = u16::from_be_bytes([hdr[0], hdr[1]]);
        let len = u32::from_be_bytes([hdr[2], hdr[3], hdr[4], hdr[5]]) as usize;
        let mut body = vec![0u8; len];
        stream.read_exact(&mut body).unwrap();
        let txid = u32::from_be_bytes([body[0], body[1], body[2], body[3]]) & !REQUEST_BIT;
        (msg_id, txid, body[4..].to_vec())
    }

    #[test]
    fn wire_codecs_match_xreal_one_protocol_for_all_ops() {
        assert_eq!(encode_varint(0), vec![0x00]);
        assert_eq!(encode_varint(127), vec![0x7F]);
        assert_eq!(encode_varint(128), vec![0x80, 0x01]);
        assert_eq!(encode_varint(5001), vec![0x89, 0x27]);

        // GET_BRIGHTNESS (0x271B)
        assert_eq!(
            encode_get_frame(XrealOp::GetBrightness, 1),
            [0x27, 0x1B, 0x00, 0x00, 0x00, 0x06, 0x80, 0x00, 0x00, 0x01, 0x18, 0x00]
        );
        // GET_SLEEP_LEVEL_COUNT (0x2805)
        assert_eq!(
            encode_get_frame(XrealOp::GetSleepLevelCount, 2),
            [0x28, 0x05, 0x00, 0x00, 0x00, 0x06, 0x80, 0x00, 0x00, 0x02, 0x18, 0x00]
        );
        // SET_BRIGHTNESS (0x271C) = 7 -> body 1a 02 08 07
        assert_eq!(
            encode_set_int_frame(XrealOp::SetBrightness, 3, 7),
            vec![
                0x27, 0x1C, 0x00, 0x00, 0x00, 0x08, 0x80, 0x00, 0x00, 0x03, 0x1A, 0x02, 0x08, 0x07
            ]
        );
        // SET_WEAR_DETECTION (0x2719) = 0
        assert_eq!(
            encode_set_int_frame(XrealOp::SetWearDetection, 4, 0),
            vec![
                0x27, 0x19, 0x00, 0x00, 0x00, 0x08, 0x80, 0x00, 0x00, 0x04, 0x1A, 0x02, 0x08, 0x00
            ]
        );
        // SET_SLEEP_LEVEL (0x2807) = 5
        assert_eq!(
            encode_set_int_frame(XrealOp::SetSleepLevel, 5, 5),
            vec![
                0x28, 0x07, 0x00, 0x00, 0x00, 0x08, 0x80, 0x00, 0x00, 0x05, 0x1A, 0x02, 0x08, 0x05
            ]
        );
        // SET_DIMMER (0x2727) = Theatre (2)
        assert_eq!(
            encode_set_int_frame(XrealOp::SetDimmer, 6, XrealDimmer::Theatre as u64),
            vec![
                0x27, 0x27, 0x00, 0x00, 0x00, 0x08, 0x80, 0x00, 0x00, 0x06, 0x1A, 0x02, 0x08, 0x02
            ]
        );
        // SET_SPATIAL_MODE (0x282C) = Follow (1)
        assert_eq!(
            encode_set_int_frame(XrealOp::SetSpatialMode, 7, XrealSpatialMode::Follow as u64),
            vec![
                0x28, 0x2C, 0x00, 0x00, 0x00, 0x08, 0x80, 0x00, 0x00, 0x07, 0x1A, 0x02, 0x08, 0x01
            ]
        );
        // SET_ULTRAWIDE (0x2826) = 1
        assert_eq!(
            encode_set_int_frame(XrealOp::SetUltrawide, 8, 1),
            vec![
                0x28, 0x26, 0x00, 0x00, 0x00, 0x08, 0x80, 0x00, 0x00, 0x08, 0x1A, 0x02, 0x08, 0x01
            ]
        );
        // RECENTER (0x2827) uses ACTION_BODY [0x1A, 0x00]
        assert_eq!(
            encode_action_frame(XrealOp::Recenter, 9),
            [0x28, 0x27, 0x00, 0x00, 0x00, 0x06, 0x80, 0x00, 0x00, 0x09, 0x1A, 0x00]
        );

        // Proto3 omitted field 2 decodes as 0.
        assert_eq!(
            decode_int_response(XrealOp::GetBrightness, &[0x22, 0x00]).unwrap(),
            0
        );
        // Field 2 = varint 6.
        assert_eq!(
            decode_int_response(XrealOp::GetSleepLevelCount, &[0x22, 0x02, 0x10, 0x06]).unwrap(),
            6
        );
        // Status 5001 (BUSY) -> Rejected.
        assert_eq!(
            decode_status_response(XrealOp::SetSpatialMode, &[0x22, 0x03, 0x08, 0x89, 0x27]),
            Err(XrealControlError::Rejected {
                op: XrealOp::SetSpatialMode,
                status: BUSY_STATUS
            })
        );
    }

    #[test]
    fn brightness_percent_and_hardware_level_conversions_are_monotonic() {
        assert_eq!(percent_to_brightness_level(0), 0);
        assert_eq!(percent_to_brightness_level(50), 5);
        assert_eq!(percent_to_brightness_level(80), 7);
        assert_eq!(percent_to_brightness_level(100), 9);
        assert_eq!(percent_to_brightness_level(255), 9);

        assert_eq!(brightness_level_to_percent(0), 0);
        assert_eq!(brightness_level_to_percent(5), 56);
        assert_eq!(brightness_level_to_percent(9), 100);
        assert_eq!(brightness_level_to_percent(99), 100);
    }

    #[test]
    fn tcp_client_executes_all_ops_skips_events_and_retries_busy() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut spatial_attempts = 0u32;

            for _ in 0..11 {
                let (msg_id, txid, body) = read_request_frame(&mut stream);
                // Inject an unsolicited event frame before every response to verify skipping.
                let unsolicited = build_response_frame(XrealOp::GetVersion, 0x00FF, 0, Some(1));
                stream.write_all(&unsolicited).unwrap();

                let resp = match msg_id {
                    0x271B => {
                        assert_eq!(body, GET_BODY);
                        build_response_frame(XrealOp::GetBrightness, txid, 0, Some(6))
                    }
                    0x271C => {
                        assert_eq!(body, encode_set_int_body(8));
                        build_response_frame(XrealOp::SetBrightness, txid, 0, None)
                    }
                    0x2719 => {
                        assert_eq!(body, encode_set_int_body(0));
                        build_response_frame(XrealOp::SetWearDetection, txid, 0, None)
                    }
                    0x2805 => {
                        assert_eq!(body, GET_BODY);
                        build_response_frame(XrealOp::GetSleepLevelCount, txid, 0, Some(6))
                    }
                    0x2807 => {
                        assert_eq!(body, encode_set_int_body(5));
                        build_response_frame(XrealOp::SetSleepLevel, txid, 0, None)
                    }
                    0x2727 => {
                        assert_eq!(body, encode_set_int_body(XrealDimmer::Shade as u64));
                        build_response_frame(XrealOp::SetDimmer, txid, 0, None)
                    }
                    0x282C => {
                        assert_eq!(body, encode_set_int_body(XrealSpatialMode::Anchor as u64));
                        spatial_attempts += 1;
                        let status = if spatial_attempts < 3 { BUSY_STATUS } else { 0 };
                        build_response_frame(XrealOp::SetSpatialMode, txid, status, None)
                    }
                    0x2826 => {
                        assert_eq!(body, encode_set_int_body(1));
                        build_response_frame(XrealOp::SetUltrawide, txid, 0, None)
                    }
                    0x2827 => {
                        assert_eq!(body, ACTION_BODY);
                        build_response_frame(XrealOp::Recenter, txid, 0, None)
                    }
                    other => panic!("unexpected opcode 0x{other:04X}"),
                };
                stream.write_all(&resp).unwrap();
            }
            spatial_attempts
        });

        let mut client = XrealControlClient::connect(&addr, Duration::from_secs(2))
            .unwrap()
            .with_busy_retry(Duration::from_millis(500), Duration::from_millis(10));

        assert_eq!(client.get_brightness().unwrap(), 6);
        assert!(client.set_brightness(10).is_err());
        client.set_brightness(8).unwrap();
        client.set_wear_detection(false).unwrap();
        assert_eq!(client.get_sleep_level_count().unwrap(), 6);
        client.set_sleep_level(5).unwrap();
        client.set_dimmer(XrealDimmer::Shade).unwrap();
        client.set_spatial_mode(XrealSpatialMode::Anchor).unwrap();
        client.set_ultrawide(true).unwrap();
        client.recenter().unwrap();

        assert_eq!(server.join().unwrap(), 3);
    }

    #[test]
    fn apply_keep_awake_and_brightness_live_capture_and_restore_state() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();

        let server = std::thread::spawn(move || {
            let mut ops_seen = Vec::new();
            // Connection 1: keep_awake = true (get wear, get sleep, get sleep count, set wear 0, set sleep 5)
            {
                let (mut stream, _) = listener.accept().unwrap();
                for _ in 0..5 {
                    let (msg_id, txid, body) = read_request_frame(&mut stream);
                    ops_seen.push((msg_id, body.clone()));
                    let resp = match msg_id {
                        0x2718 => build_response_frame(XrealOp::GetWearDetection, txid, 0, Some(1)),
                        0x2806 => build_response_frame(XrealOp::GetSleepLevel, txid, 0, Some(2)),
                        0x2805 => {
                            build_response_frame(XrealOp::GetSleepLevelCount, txid, 0, Some(6))
                        }
                        0x2719 => build_response_frame(XrealOp::SetWearDetection, txid, 0, None),
                        0x2807 => build_response_frame(XrealOp::SetSleepLevel, txid, 0, None),
                        other => panic!("unexpected op 0x{other:04X}"),
                    };
                    stream.write_all(&resp).unwrap();
                }
            }
            // Connection 2: keep_awake = false (set wear 1, set sleep 2)
            {
                let (mut stream, _) = listener.accept().unwrap();
                for _ in 0..2 {
                    let (msg_id, txid, body) = read_request_frame(&mut stream);
                    ops_seen.push((msg_id, body.clone()));
                    let resp = match msg_id {
                        0x2719 => build_response_frame(XrealOp::SetWearDetection, txid, 0, None),
                        0x2807 => build_response_frame(XrealOp::SetSleepLevel, txid, 0, None),
                        other => panic!("unexpected op 0x{other:04X}"),
                    };
                    stream.write_all(&resp).unwrap();
                }
            }
            // Connection 3: brightness = 80% -> hardware level 7
            {
                let (mut stream, _) = listener.accept().unwrap();
                let (msg_id, txid, body) = read_request_frame(&mut stream);
                ops_seen.push((msg_id, body.clone()));
                let resp = build_response_frame(XrealOp::SetBrightness, txid, 0, None);
                stream.write_all(&resp).unwrap();
            }
            ops_seen
        });

        let (saved_wear, saved_sleep) =
            apply_keep_awake_live(&addr, Duration::from_secs(2), true, None, None).unwrap();
        assert_eq!(saved_wear, Some(true));
        assert_eq!(saved_sleep, Some(2));

        let (cleared_wear, cleared_sleep) = apply_keep_awake_live(
            &addr,
            Duration::from_secs(2),
            false,
            saved_wear,
            saved_sleep,
        )
        .unwrap();
        assert_eq!(cleared_wear, None);
        assert_eq!(cleared_sleep, None);

        let level = apply_brightness_live(&addr, Duration::from_secs(2), 80).unwrap();
        assert_eq!(level, 7);

        let ops = server.join().unwrap();
        assert_eq!(ops[3], (0x2719, encode_set_int_body(0)));
        assert_eq!(ops[4], (0x2807, encode_set_int_body(5)));
        assert_eq!(ops[5], (0x2719, encode_set_int_body(1)));
        assert_eq!(ops[6], (0x2807, encode_set_int_body(2)));
        assert_eq!(ops[7], (0x271C, encode_set_int_body(7)));
    }

    #[test]
    fn busy_retry_returns_rejected_once_deadline_expires() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut count = 0u32;
            while count < 4 {
                let mut hdr = [0u8; 6];
                if stream.read_exact(&mut hdr).is_err() {
                    break;
                }
                let len = u32::from_be_bytes([hdr[2], hdr[3], hdr[4], hdr[5]]) as usize;
                let mut body = vec![0u8; len];
                stream.read_exact(&mut body).unwrap();
                let txid = u32::from_be_bytes([body[0], body[1], body[2], body[3]]) & !REQUEST_BIT;
                count += 1;
                let resp = build_response_frame(XrealOp::SetUltrawide, txid, BUSY_STATUS, None);
                stream.write_all(&resp).unwrap();
            }
            count
        });

        let mut client = XrealControlClient::connect(&addr, Duration::from_secs(2))
            .unwrap()
            .with_busy_retry(Duration::from_millis(25), Duration::from_millis(10));

        let err = client.set_ultrawide(true).unwrap_err();
        assert_eq!(
            err,
            XrealControlError::Rejected {
                op: XrealOp::SetUltrawide,
                status: BUSY_STATUS
            }
        );
        drop(client);
        assert!(server.join().unwrap() >= 2);
    }

    #[test]
    fn host_prefs_round_trip_preserves_backwards_compatibility() {
        let dir = std::env::temp_dir().join(format!(
            "flat3d-xreal-host-prefs-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let legacy = r#"{"keep_awake":true,"brightness":90}"#;
        std::fs::write(dir.join(XREAL_HOST_FILE), legacy).unwrap();
        let loaded = load_host_prefs(&dir).unwrap();
        assert!(loaded.keep_awake);
        assert_eq!(loaded.brightness, 90);
        assert_eq!(loaded.saved_wear_detection, None);
        assert_eq!(loaded.saved_sleep_level, None);

        let updated = XrealHostPrefs {
            keep_awake: true,
            brightness: 75,
            saved_wear_detection: Some(true),
            saved_sleep_level: Some(2),
            saved_normal_edid: Some(8),
            saved_normal_ultrawide: Some(false),
        };
        save_host_prefs(&dir, &updated).unwrap();
        assert_eq!(load_host_prefs(&dir).unwrap(), updated);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_display_mode_with_prefs_snapshots_edid_retries_hotplug_and_restores_2d() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();

        let server = std::thread::spawn(move || {
            let mut ops = Vec::new();
            // Connection 1: switch to 3D -> GET_EDID=8, GET_ULTRAWIDE=1, SET_ULTRAWIDE=0, SET_EDID=5, then drop socket on SET_INPUT_MODE
            {
                let (mut stream, _) = listener.accept().unwrap();
                for step in 0..5 {
                    let (msg_id, txid, body) = read_request_frame(&mut stream);
                    ops.push((msg_id, body));
                    if step == 4 {
                        // Simulate USB/DP hotplug socket reset during SET_INPUT_MODE(1).
                        break;
                    }
                    let resp = match msg_id {
                        0x275E => build_response_frame(XrealOp::GetEdid, txid, 0, Some(8)),
                        0x2825 => build_response_frame(XrealOp::GetUltrawide, txid, 0, Some(1)),
                        0x2826 => build_response_frame(XrealOp::SetUltrawide, txid, 0, None),
                        0x275F => build_response_frame(XrealOp::SetEdid, txid, 0, None),
                        other => panic!("unexpected op 0x{other:04X}"),
                    };
                    stream.write_all(&resp).unwrap();
                }
            }
            // Connection 2: reconnect retry for SET_INPUT_MODE(1)
            {
                let (mut stream, _) = listener.accept().unwrap();
                let (msg_id, txid, body) = read_request_frame(&mut stream);
                ops.push((msg_id, body));
                assert_eq!(msg_id, 0x2822);
                let resp = build_response_frame(XrealOp::SetInputMode, txid, 0, None);
                stream.write_all(&resp).unwrap();
            }
            // Connection 3: restore Normal 2D -> SET_EDID=8, SET_INPUT_MODE=0, SET_ULTRAWIDE=1
            {
                let (mut stream, _) = listener.accept().unwrap();
                for _ in 0..3 {
                    let (msg_id, txid, body) = read_request_frame(&mut stream);
                    ops.push((msg_id, body));
                    let resp = match msg_id {
                        0x275F => build_response_frame(XrealOp::SetEdid, txid, 0, None),
                        0x2822 => build_response_frame(XrealOp::SetInputMode, txid, 0, None),
                        0x2826 => build_response_frame(XrealOp::SetUltrawide, txid, 0, None),
                        other => panic!("unexpected restore op 0x{other:04X}"),
                    };
                    stream.write_all(&resp).unwrap();
                }
            }
            ops
        });

        let mut prefs = XrealHostPrefs::default();
        apply_display_mode_with_prefs(
            &addr,
            Duration::from_secs(2),
            XrealDisplayMode::Stereo3d,
            &mut prefs,
        )
        .unwrap();
        assert_eq!(prefs.saved_normal_edid, Some(8));
        assert_eq!(prefs.saved_normal_ultrawide, Some(true));

        apply_display_mode_with_prefs(
            &addr,
            Duration::from_secs(2),
            XrealDisplayMode::Normal2d,
            &mut prefs,
        )
        .unwrap();
        assert_eq!(prefs.saved_normal_edid, None);
        assert_eq!(prefs.saved_normal_ultrawide, None);

        let ops = server.join().unwrap();
        assert_eq!(ops[2], (0x2826, encode_set_int_body(0)));
        assert_eq!(ops[3], (0x275F, encode_set_int_body(EDID_FULL_SBS_3D)));
        assert_eq!(ops[5], (0x2822, encode_set_int_body(1)));
        assert_eq!(ops[6], (0x275F, encode_set_int_body(8)));
        assert_eq!(ops[7], (0x2822, encode_set_int_body(0)));
        assert_eq!(ops[8], (0x2826, encode_set_int_body(1)));
    }

    #[test]
    fn find_link_local_iface_picks_most_specific_non_tailscale_iface() {
        let route_table = "\
Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT
wlan0\t00000000\t010010AC\t0003\t0\t0\t600\t00000000\t0\t0\t0
tailscale0\t0002FEA9\t00000000\t0001\t0\t0\t0\t00FFFFFF\t0\t0\t0
wg0\t0102FEA9\t00000000\t0001\t0\t0\t0\tFFFFFFFF\t0\t0\t0
mullvad0\t0102FEA9\t00000000\t0001\t0\t0\t0\tFFFFFFFF\t0\t0\t0
docker0\t0002FEA9\t00000000\t0001\t0\t0\t0\t00FFFFFF\t0\t0\t0
enp198s0f3u1i1\t0000FEA9\t0102FEA9\t0003\t0\t0\t101\t0000FFFF\t0\t0\t0
enp198s0f3u1i1\t0002FEA9\t00000000\t0001\t0\t0\t101\t00FFFFFF\t0\t0\t0
enp198s0f3u1i3\t0001FEA9\t00000000\t0001\t0\t0\t101\t00FFFFFF\t0\t0\t0
";
        assert_eq!(
            find_link_local_iface(route_table, Ipv4Addr::new(169, 254, 2, 1)).as_deref(),
            Some("enp198s0f3u1i1")
        );
        assert_eq!(
            find_link_local_iface(route_table, Ipv4Addr::new(192, 168, 1, 1)),
            None
        );
    }

    #[test]
    fn decode_f32_and_extended_host_commands_behave_cleanly() {
        // Nested field 2 wire type 5 (tag 0x15) = 50.0f32 LE
        let mut nested = vec![0x15];
        nested.extend_from_slice(&50.0_f32.to_le_bytes());
        let mut payload = vec![0x22, nested.len() as u8];
        payload.extend_from_slice(&nested);
        assert_eq!(
            decode_f32_response(XrealOp::GetTemperature, &payload).unwrap(),
            50.0
        );

        let base = probe_host_state(GlassesState::ThreeD, None);
        let d = apply_host_command(&base, XrealHostCommand::SetDimmer(9));
        assert_eq!(d.dimmer, 2);
        assert!(d.detail.contains("Theatre"));

        let c = apply_host_command(&d, XrealHostCommand::SetColorTemp(12));
        assert_eq!(c.color_temp, 8);
        assert!(c.detail.contains("8/8"));

        let s = apply_host_command(&c, XrealHostCommand::SetScreenEnabled(false));
        assert!(!s.screen_enabled);
        assert!(s.detail.contains("blanked"));

        let r = apply_host_command(&s, XrealHostCommand::Recenter);
        assert!(r.detail.contains("Recentered"));
    }
}
