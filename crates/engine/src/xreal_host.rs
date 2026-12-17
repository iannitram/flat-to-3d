//! Domain model and pure state transitions for Xreal One Pro host controls (`#512`).
//!
//! Host-side controls let the Desktop Mode app track display mode reported by DRM/sysfs alongside
//! local host preferences (keep-awake and target brightness), while remaining transparent about
//! hardware controls that require the glasses' physical buttons unless USB host control is active.

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use crate::api::GlassesState;
use crate::exec::CommandRunner;
use crate::paths::EnginePaths;

/// Default target brightness percentage (`0..=100`) reported on initial host probe.
pub const DEFAULT_BRIGHTNESS: u8 = 80;
/// Default Xreal One Pro USB-network control channel endpoint.
pub const DEFAULT_CONTROL_ADDR: &str = "169.254.2.1:52999";
/// Official Xreal web OTA firmware updater URL.
pub const XREAL_OTA_URL: &str = "https://www.xreal.com/ota";
/// Fallback latest Xreal One Pro firmware version when offline or unconfigured.
pub const FALLBACK_LATEST_FIRMWARE: &str = "1.9.2";

const OP_GET_VERSION: u16 = 0x271D;
const REQUEST_BIT: u32 = 0x8000_0000;
const GET_BODY: [u8; 2] = [0x18, 0x00];
const MAX_FRAME_LEN: usize = 65_536;
const MAX_SKIPPED_FRAMES: usize = 32;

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
    let (Some(inst), Some(lat)) = (
        parse_version_tuple(installed),
        parse_version_tuple(latest),
    ) else {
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

/// Encodes one `GET_VERSION` (`0x271D`) request frame for the Xreal One control channel.
pub fn encode_get_version_frame(txid: u32) -> [u8; 12] {
    let mut frame = [0u8; 12];
    let len_after_header = (4 + GET_BODY.len()) as u32;
    frame[0..2].copy_from_slice(&OP_GET_VERSION.to_be_bytes());
    frame[2..6].copy_from_slice(&len_after_header.to_be_bytes());
    frame[6..10].copy_from_slice(&(txid | REQUEST_BIT).to_be_bytes());
    frame[10..12].copy_from_slice(&GET_BODY);
    frame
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

/// Decodes a `GET_VERSION` protobuf payload (after the 4-byte txid) into the firmware string.
pub fn decode_version_response(payload: &[u8]) -> Result<String, String> {
    let nested = extract_field_bytes(payload, 4)?
        .ok_or_else(|| "missing response field 4".to_string())?;
    let mut idx = 0;
    let mut status = 0u64;
    let mut version_bytes: Option<&[u8]> = None;
    while idx < nested.len() {
        let key = read_varint(nested, &mut idx)?;
        let number = key >> 3;
        let wire = key & 7;
        match (number, wire) {
            (1, 0) => status = read_varint(nested, &mut idx)?,
            (2, 2) => {
                let len = read_varint(nested, &mut idx)? as usize;
                if idx + len > nested.len() {
                    return Err("truncated version string".into());
                }
                version_bytes = Some(&nested[idx..idx + len]);
                idx += len;
            }
            _ => skip_field(nested, &mut idx, wire)?,
        }
    }
    if status != 0 {
        return Err(format!("glasses rejected GET_VERSION: status {status}"));
    }
    let raw = version_bytes.ok_or_else(|| "missing version string in response".to_string())?;
    let version = std::str::from_utf8(raw)
        .map_err(|e| format!("invalid utf8 firmware version: {e}"))?
        .trim()
        .to_string();
    if version.is_empty() {
        return Err("empty firmware version string".into());
    }
    Ok(version)
}

/// Queries the connected Xreal One Pro glasses at `addr` (e.g. `169.254.2.1:52999`) for their
/// installed firmware version.
pub fn query_installed_firmware(addr: &str, timeout: Duration) -> Result<String, String> {
    let sock_addr: SocketAddr = addr
        .parse()
        .map_err(|e| format!("invalid control address '{addr}': {e}"))?;
    let mut stream =
        TcpStream::connect_timeout(&sock_addr, timeout).map_err(|e| format!("connect: {e}"))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let txid = 1u32;
    stream
        .write_all(&encode_get_version_frame(txid))
        .map_err(|e| format!("write: {e}"))?;

    for _ in 0..MAX_SKIPPED_FRAMES {
        let mut hdr = [0u8; 6];
        stream
            .read_exact(&mut hdr)
            .map_err(|e| format!("read header: {e}"))?;
        let msg_id = u16::from_be_bytes([hdr[0], hdr[1]]);
        let len = u32::from_be_bytes([hdr[2], hdr[3], hdr[4], hdr[5]]) as usize;
        if len > MAX_FRAME_LEN {
            return Err(format!("frame too large: {len} bytes"));
        }
        let mut body = vec![0u8; len];
        stream
            .read_exact(&mut body)
            .map_err(|e| format!("read body: {e}"))?;
        if body.len() >= 4 {
            let rx_txid = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
            if msg_id == OP_GET_VERSION && (rx_txid & !REQUEST_BIT) == txid {
                return decode_version_response(&body[4..]);
            }
        }
    }
    Err("timed out waiting for GET_VERSION response".into())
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
}
