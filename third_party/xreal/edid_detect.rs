// Imported and ported to Rust for flat-to-3d (GPL-3.0-only).
// Source: https://github.com/Sparky-OS/glasses-keeper @ c5da2647f57dbf89726ded20f642e4f30c668927
// Upstream paths: src/edid.zig, src/glasses.zig, src/decision.zig
// License: GPL-3.0
// Credit: Daniel Campos Ramos (Sparky-OS)
// Note: Ported from Zig to dependency-free Rust for SteamOS /sys/class/drm detection (#431, M35)
// and verified against captured Strix Halo Xreal One Pro EDIDs (2026-12-06).

use std::fs;
use std::io;
use std::path::Path;

pub const EDID_BLOCK_LEN: usize = 128;
pub const XREAL_ONE_PRO_VENDOR: [u8; 3] = *b"MRG";
pub const XREAL_ONE_PRO_PRODUCT: u16 = 0x4100;
pub const XREAL_ONE_PRO_NAME: &str = "XREAL One Pro";
pub const XREAL_ONE_PRO_PANEL_WIDTH: u16 = 1920;
pub const XREAL_ONE_PRO_PANEL_HEIGHT: u16 = 1080;
pub const XREAL_ONE_PRO_SBS_WIDTH: u16 = 3840;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdidError {
    TooShort,
    BadHeader,
    BadChecksum,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetailedTiming {
    /// Pixel clock in kHz (EDID stores 10 kHz units).
    pub pixel_clock_khz: u32,
    pub width: u16,
    pub height: u16,
    pub h_blank: u16,
    pub v_blank: u16,
}

impl DetailedTiming {
    /// Refresh rate rounded to the nearest whole Hz (e.g., 60, 90, 120).
    pub fn refresh_hz(&self) -> u32 {
        let h_total = u32::from(self.width) + u32::from(self.h_blank);
        let v_total = u32::from(self.height) + u32::from(self.v_blank);
        let denom = h_total.saturating_mul(v_total);
        if denom == 0 {
            return 0;
        }
        let pixels_per_sec = u64::from(self.pixel_clock_khz) * 1_000;
        ((pixels_per_sec + u64::from(denom) / 2) / u64::from(denom)) as u32
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedEdid {
    pub vendor: [u8; 3],
    pub product_code: u16,
    pub serial: u32,
    pub manufacture_week: u8,
    pub manufacture_year: u16,
    pub edid_version: (u8, u8),
    pub monitor_name: Option<String>,
    pub timings: Vec<DetailedTiming>,
}

impl ParsedEdid {
    pub fn vendor_str(&self) -> &str {
        std::str::from_utf8(&self.vendor).unwrap_or("???")
    }

    pub fn matches_xreal_one_pro(&self) -> bool {
        (self.vendor == XREAL_ONE_PRO_VENDOR && self.product_code == XREAL_ONE_PRO_PRODUCT)
            || self.monitor_name.as_deref() == Some(XREAL_ONE_PRO_NAME)
    }
}

/// Parses a 128-byte VESA E-EDID base block (matching `src/edid.zig` in `glasses-keeper`).
pub fn parse_edid(raw: &[u8]) -> Result<ParsedEdid, EdidError> {
    if raw.len() < EDID_BLOCK_LEN {
        return Err(EdidError::TooShort);
    }
    let block = &raw[..EDID_BLOCK_LEN];
    if block[0..8] != [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00] {
        return Err(EdidError::BadHeader);
    }
    let checksum: u8 = block.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    if checksum != 0 {
        return Err(EdidError::BadChecksum);
    }

    let mfg = u16::from_be_bytes([block[8], block[9]]);
    let vendor = [
        (((mfg >> 10) & 0x1f) as u8).wrapping_add(b'A' - 1),
        (((mfg >> 5) & 0x1f) as u8).wrapping_add(b'A' - 1),
        ((mfg & 0x1f) as u8).wrapping_add(b'A' - 1),
    ];
    let product_code = u16::from_le_bytes([block[10], block[11]]);
    let serial = u32::from_le_bytes([block[12], block[13], block[14], block[15]]);
    let manufacture_week = block[16];
    let manufacture_year = 1990 + u16::from(block[17]);
    let edid_version = (block[18], block[19]);

    let mut monitor_name = None;
    let mut timings = Vec::with_capacity(4);

    for offset in (54..126).step_by(18) {
        let d = &block[offset..offset + 18];
        let raw_clock = u16::from_le_bytes([d[0], d[1]]);
        if raw_clock != 0 {
            let width = u16::from(d[2]) | (u16::from(d[4] & 0xf0) << 4);
            let h_blank = u16::from(d[3]) | (u16::from(d[4] & 0x0f) << 8);
            let height = u16::from(d[5]) | (u16::from(d[7] & 0xf0) << 4);
            let v_blank = u16::from(d[6]) | (u16::from(d[7] & 0x0f) << 8);
            timings.push(DetailedTiming {
                pixel_clock_khz: u32::from(raw_clock) * 10,
                width,
                height,
                h_blank,
                v_blank,
            });
        } else if d[2] == 0 && d[3] == 0xfc {
            // Monitor Name (`0xFC`): up to 13 ASCII bytes terminated by 0x0A or NUL/padding.
            let text_bytes = &d[5..18];
            let end = text_bytes
                .iter()
                .position(|&c| c == 0x0a || c == 0x00)
                .unwrap_or(text_bytes.len());
            let name = String::from_utf8_lossy(&text_bytes[..end]).trim().to_string();
            if !name.is_empty() {
                monitor_name = Some(name);
            }
        }
    }

    Ok(ParsedEdid {
        vendor,
        product_code,
        serial,
        manufacture_week,
        manufacture_year,
        edid_version,
        monitor_name,
        timings,
    })
}

/// Three states required by SPEC.md M35 (ruling 68).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlassesState {
    NotConnected,
    ConnectedNormal {
        connector: String,
        refresh_rates_hz: Vec<u32>,
    },
    Connected3dFullSbs {
        connector: String,
        width: u16,
        height: u16,
        refresh_hz: u32,
    },
}

/// Classifies a connected Xreal One Pro connector from its parsed EDID and optional sysfs `modes` lines.
pub fn classify_xreal_edid(
    connector_name: &str,
    edid: &ParsedEdid,
    sysfs_modes: &[&str],
    panel_width: u16,
    panel_height: u16,
) -> GlassesState {
    if !edid.matches_xreal_one_pro() {
        return GlassesState::NotConnected;
    }
    let sbs_width = panel_width.saturating_mul(2);

    // 1. Check EDID Detailed Timing Descriptors (ported from glasses-keeper src/glasses.zig).
    if let Some(t) = edid
        .timings
        .iter()
        .find(|t| t.width == sbs_width && t.height == panel_height)
    {
        return GlassesState::Connected3dFullSbs {
            connector: connector_name.to_string(),
            width: t.width,
            height: t.height,
            refresh_hz: t.refresh_hz(),
        };
    }

    // 2. Fallback check against `/sys/class/drm/<connector>/modes` (e.g., "3840x1080").
    let sbs_mode_token = format!("{sbs_width}x{panel_height}");
    if sysfs_modes.iter().any(|m| m.trim() == sbs_mode_token) {
        return GlassesState::Connected3dFullSbs {
            connector: connector_name.to_string(),
            width: sbs_width,
            height: panel_height,
            refresh_hz: 60,
        };
    }

    let mut rates: Vec<u32> = edid
        .timings
        .iter()
        .filter(|t| t.width == panel_width && t.height == panel_height)
        .map(DetailedTiming::refresh_hz)
        .collect();
    rates.sort_unstable();
    rates.dedup();

    GlassesState::ConnectedNormal {
        connector: connector_name.to_string(),
        refresh_rates_hz: rates,
    }
}

/// Scans `/sys/class/drm` (or a mock sysfs directory in unit tests) for Xreal One Pro state.
pub fn detect_xreal_state_in_sysfs(drm_root: &Path) -> io::Result<GlassesState> {
    let mut entries: Vec<_> = fs::read_dir(drm_root)?.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("card") || !name.contains('-') {
            continue;
        }
        let path = entry.path();
        let status = match fs::read_to_string(path.join("status")) {
            Ok(s) => s,
            Err(_) => continue,
        };
        if status.trim() != "connected" {
            continue;
        }
        let edid_bytes = match fs::read(path.join("edid")) {
            Ok(b) if b.len() >= EDID_BLOCK_LEN => b,
            _ => continue,
        };
        let parsed = match parse_edid(&edid_bytes) {
            Ok(p) => p,
            Err(_) => continue,
        };
        if !parsed.matches_xreal_one_pro() {
            continue;
        }
        let modes_raw = fs::read_to_string(path.join("modes")).unwrap_or_default();
        let modes: Vec<&str> = modes_raw.lines().collect();
        let state = classify_xreal_edid(
            &name,
            &parsed,
            &modes,
            XREAL_ONE_PRO_PANEL_WIDTH,
            XREAL_ONE_PRO_PANEL_HEIGHT,
        );
        if state != GlassesState::NotConnected {
            return Ok(state);
        }
    }

    Ok(GlassesState::NotConnected)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Captured on Strix Halo SteamOS Desktop Mode (card0-DP-1) on 2026-12-06:
    // docs/notes/evidence/2026-12-06-glasses/normal-mode.edid.hex
    const NORMAL_MODE_HEX: &str = concat!(
        "00ffffffffffff0036470041000000003122010380e28d780ee2f5a754499923",
        "105054000000010101010101010101010101010101010357801871382d40582c",
        "450080387400001e023a801871382d40582c450080387400001e047480187138",
        "2d40582c450080387400001e000000fc00585245414c204f6e652050726f0085"
    );

    // docs/notes/evidence/2026-12-06-glasses/3d-mode.edid.hex
    const FULL_SBS_3D_HEX: &str = concat!(
        "00ffffffffffff0036470041000000003122010380e28d780ee2f5a754499923",
        "1050540000000101010101010101010101010101010104740030f2382d40b058",
        "45000038f400001e000000000000000000000000000000000000000000000000",
        "000000000000000000000000000000fc00585245414c204f6e652050726f0000"
    );

    fn decode_hex(s: &str) -> Vec<u8> {
        assert_eq!(s.len() % 2, 0);
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn parses_verified_normal_mode_edid() {
        let bytes = decode_hex(NORMAL_MODE_HEX);
        let parsed = parse_edid(&bytes).expect("valid normal-mode EDID");
        assert_eq!(parsed.vendor_str(), "MRG");
        assert_eq!(parsed.product_code, 0x4100);
        assert_eq!(parsed.monitor_name.as_deref(), Some("XREAL One Pro"));
        assert_eq!(parsed.timings.len(), 3);
        for t in &parsed.timings {
            assert_eq!((t.width, t.height), (1920, 1080));
        }

        let state = classify_xreal_edid("card0-DP-1", &parsed, &["1920x1080"], 1920, 1080);
        assert_eq!(
            state,
            GlassesState::ConnectedNormal {
                connector: "card0-DP-1".to_string(),
                refresh_rates_hz: vec![60, 90, 120],
            }
        );
    }

    #[test]
    fn parses_verified_full_sbs_3d_mode_edid() {
        let bytes = decode_hex(FULL_SBS_3D_HEX);
        let parsed = parse_edid(&bytes).expect("valid 3d-mode EDID");
        assert_eq!(parsed.vendor_str(), "MRG");
        assert_eq!(parsed.product_code, 0x4100);
        assert_eq!(parsed.monitor_name.as_deref(), Some("XREAL One Pro"));
        assert_eq!(parsed.timings.len(), 1);
        assert_eq!(parsed.timings[0].width, 3840);
        assert_eq!(parsed.timings[0].height, 1080);
        assert_eq!(parsed.timings[0].pixel_clock_khz, 297_000);
        assert_eq!(parsed.timings[0].refresh_hz(), 60);

        let state = classify_xreal_edid("card0-DP-1", &parsed, &["3840x1080"], 1920, 1080);
        assert_eq!(
            state,
            GlassesState::Connected3dFullSbs {
                connector: "card0-DP-1".to_string(),
                width: 3840,
                height: 1080,
                refresh_hz: 60,
            }
        );
    }
}
