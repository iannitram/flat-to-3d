//! INI configuration parser, environment overrides, and `VK_F8` / `VK_F9` runtime [`ShiftMode`]
//! cycling for the Alan Wake 2 Northlight stereo proxy (`#299`, `#300`).
//!
//! Reads an optional `flat3d-aw2.ini` file placed beside `AlanWake2.exe` (defaulting cleanly when
//! absent so `injectors/aw2.rs` only needs to stage `version.dll` and patch `renderer.ini`) and
//! layers optional `FLAT3D_AW2_*` environment overrides on top for on-device tuning sessions.

/// Active camera-shift mode controlled by `flat3d-aw2.ini` and live `VK_F8` / `VK_F9` hotkeys
/// (`#299`).
///
/// There is no stereo output mode: the old alternate-eye mode (`AerSbs`) was removed because
/// alternate-eye rendering is never used (ruling 78). Stereo here must be two real views rendered
/// in the same frame; that route is still open, so the proxy only offers single-eye diagnostic
/// shifts and flat until it lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShiftMode {
    /// W3 single-eye diagnostic: shifts every world frame to the left eye (`-0.5 * ipd_m`).
    LeftOnly,
    /// Unmodified monocular passthrough (`0.0` camera shift, no SBS half packing).
    Flat,
    /// W3 single-eye diagnostic: shifts every world frame to the right eye (`+0.5 * ipd_m`).
    RightOnly,
    /// W4 (`#300`): renders two real views (left then right) in the same frame via `renderWorld`
    /// (never alternate-eye rendering, ruling 78).
    TwoView,
}

impl ShiftMode {
    /// Cycles forward on `VK_F8`: `LeftOnly -> Flat -> RightOnly -> LeftOnly` (from `TwoView`,
    /// returns to `Flat`).
    #[must_use]
    pub const fn cycle_f8(self) -> Self {
        match self {
            Self::LeftOnly => Self::Flat,
            Self::Flat => Self::RightOnly,
            Self::RightOnly => Self::LeftOnly,
            Self::TwoView => Self::Flat,
        }
    }

    /// `VK_F9` toggles two-real-views-per-frame stereo (`TwoView <-> Flat`, ruling 78).
    #[must_use]
    pub const fn cycle_f9(self) -> Self {
        match self {
            Self::TwoView => Self::Flat,
            Self::Flat | Self::LeftOnly | Self::RightOnly => Self::TwoView,
        }
    }

    /// Canonical lowercase identifier written to `flat3d-aw2-proxy.log` and accepted in
    /// `flat3d-aw2.ini` (`mode = ...`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LeftOnly => "left",
            Self::Flat => "flat",
            Self::RightOnly => "right",
            Self::TwoView => "two-view",
        }
    }

    /// Parses a case-insensitive mode token from `flat3d-aw2.ini` or `FLAT3D_AW2_MODE`.
    ///
    /// Legacy `aer` / `aer-sbs` / `sbs` tokens are not recognised (ruling 78).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "left" | "left-only" | "left_only" => Some(Self::LeftOnly),
            "flat" | "mono" | "center" | "off" | "0" => Some(Self::Flat),
            "right" | "right-only" | "right_only" => Some(Self::RightOnly),
            "two-view" | "two_view" | "twoview" | "dual" | "stereo" => Some(Self::TwoView),
            _ => None,
        }
    }
}

/// Minimum allowed interpupillary distance in millimeters (`40.0` mm).
pub const MIN_IPD_MM: f64 = 40.0;

/// Maximum allowed interpupillary distance in millimeters (`85.0` mm).
pub const MAX_IPD_MM: f64 = 85.0;

/// Default interpupillary distance in millimeters (`64.0` mm = `0.064` m).
pub const DEFAULT_IPD_MM: f64 = 64.0;

/// Minimum allowed screen-plane convergence distance in meters (`0.3` m).
pub const MIN_CONVERGENCE_M: f64 = 0.3;

/// Maximum allowed screen-plane convergence distance in meters (`50.0` m).
pub const MAX_CONVERGENCE_M: f64 = 50.0;

/// Default screen-plane convergence distance in meters (`2.5` m, suited to Alan Wake 2's close
/// over-the-shoulder third-person camera).
pub const DEFAULT_CONVERGENCE_M: f64 = 2.5;

/// Default Full-SBS output frame width on Xreal One Pro glasses in 3D mode (`3840` px).
pub const DEFAULT_SBS_WIDTH: u32 = 3840;

/// Default Full-SBS output frame height on Xreal One Pro glasses in 3D mode (`1080` px).
pub const DEFAULT_SBS_HEIGHT: u32 = 1080;

/// Optional INI filename searched beside `AlanWake2.exe`.
pub const CONFIG_FILENAME: &str = "flat3d-aw2.ini";

/// Validated stereo camera and Full-SBS output parameters for Alan Wake 2.
#[derive(Debug, Clone, PartialEq)]
pub struct StereoConfig {
    /// Master enable flag (`false` leaves `version.dll` as a pure pass-through forwarder).
    pub enabled: bool,
    /// Interpupillary distance in millimeters, clamped to `[40.0, 85.0]`.
    pub ipd_mm: f64,
    /// Zero-parallax convergence plane distance in Northlight world meters, clamped to
    /// `[0.3, 50.0]`.
    pub convergence_m: f64,
    /// Initial [`ShiftMode`] before any `VK_F8` / `VK_F9` hotkey press.
    pub initial_mode: ShiftMode,
    /// Expected Full-SBS swapchain width in pixels (`3840`, `1920` per eye).
    pub sbs_width: u32,
    /// Expected Full-SBS swapchain height in pixels (`1080`).
    pub sbs_height: u32,
}

impl Default for StereoConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            ipd_mm: DEFAULT_IPD_MM,
            convergence_m: DEFAULT_CONVERGENCE_M,
            initial_mode: ShiftMode::Flat,
            sbs_width: DEFAULT_SBS_WIDTH,
            sbs_height: DEFAULT_SBS_HEIGHT,
        }
    }
}

impl StereoConfig {
    /// Returns the full interpupillary distance in Northlight world meters (`ipd_mm * 0.001`).
    #[must_use]
    pub fn ipd_meters(&self) -> f64 {
        self.ipd_mm * 0.001
    }

    /// Returns half the interpupillary distance in meters (`0.5 * ipd_meters()`), i.e. the
    /// magnitude of each eye's lateral camera translation from the center camera.
    #[must_use]
    pub fn half_ipd_meters(&self) -> f64 {
        self.ipd_meters() * 0.5
    }

    /// Returns the horizontal pixel width of a single eye viewport (`sbs_width / 2`, `1920` px).
    #[must_use]
    pub const fn eye_width(&self) -> u32 {
        self.sbs_width / 2
    }

    /// Parses `flat3d-aw2.ini` text (`key = value` or `key: value`, ignoring `#` / `;` comments,
    /// blank lines, `[section]` headers, and unknown keys) onto [`StereoConfig::default`].
    #[must_use]
    pub fn parse_ini(text: &str) -> Self {
        let mut cfg = Self::default();
        cfg.apply_ini(text);
        cfg
    }

    /// Applies `key = value` lines from `text` in place, clamping numeric ranges safely.
    pub fn apply_ini(&mut self, text: &str) {
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty()
                || line.starts_with('#')
                || line.starts_with(';')
                || (line.starts_with('[') && line.ends_with(']'))
            {
                continue;
            }
            let Some((raw_key, raw_val)) = line.split_once('=').or_else(|| line.split_once(':'))
            else {
                continue;
            };
            let key = raw_key.trim().to_ascii_lowercase();
            let val = raw_val
                .split(['#', ';'])
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches('"');
            self.apply_kv(&key, val);
        }
    }

    /// Applies `FLAT3D_AW2_*` environment variable overrides from an iterator of `(key, value)`
    /// pairs.
    pub fn apply_env_pairs<'a, I>(&mut self, vars: I)
    where
        I: IntoIterator<Item = (&'a str, &'a str)>,
    {
        for (k, v) in vars {
            match k {
                "FLAT3D_AW2_ENABLED" => self.apply_kv("enabled", v),
                "FLAT3D_AW2_IPD_MM" => self.apply_kv("ipd_mm", v),
                "FLAT3D_AW2_CONVERGENCE_M" => self.apply_kv("convergence_m", v),
                "FLAT3D_AW2_MODE" => self.apply_kv("mode", v),
                "FLAT3D_AW2_SBS_WIDTH" => self.apply_kv("sbs_width", v),
                "FLAT3D_AW2_SBS_HEIGHT" => self.apply_kv("sbs_height", v),
                _ => {}
            }
        }
    }

    fn apply_kv(&mut self, key: &str, val: &str) {
        match key {
            "enabled" => {
                if let Some(b) = parse_bool(val) {
                    self.enabled = b;
                }
            }
            "ipd_mm" | "ipd-mm" => {
                if let Ok(v) = val.parse::<f64>() {
                    if v.is_finite() {
                        self.ipd_mm = v.clamp(MIN_IPD_MM, MAX_IPD_MM);
                    }
                }
            }
            "convergence_m" | "convergence-m" => {
                if let Ok(v) = val.parse::<f64>() {
                    if v.is_finite() {
                        self.convergence_m = v.clamp(MIN_CONVERGENCE_M, MAX_CONVERGENCE_M);
                    }
                }
            }
            "mode" | "shift_mode" | "shift-mode" => {
                if let Some(mode) = ShiftMode::parse(val) {
                    self.initial_mode = mode;
                }
            }
            "sbs_width" | "sbs-width" => {
                if let Ok(w) = val.parse::<u32>() {
                    if w >= 640 && w.is_multiple_of(2) {
                        self.sbs_width = w;
                    }
                }
            }
            "sbs_height" | "sbs-height" => {
                if let Ok(h) = val.parse::<u32>() {
                    if h >= 360 {
                        self.sbs_height = h;
                    }
                }
            }
            _ => {}
        }
    }
}

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_matches_xreal_one_pro_full_sbs_spec() {
        let cfg = StereoConfig::default();
        assert!(cfg.enabled);
        assert_eq!(cfg.ipd_mm, 64.0);
        assert!((cfg.ipd_meters() - 0.064).abs() < 1e-12);
        assert!((cfg.half_ipd_meters() - 0.032).abs() < 1e-12);
        assert_eq!(cfg.convergence_m, 2.5);
        assert_eq!(cfg.initial_mode, ShiftMode::Flat);
        assert_eq!(cfg.sbs_width, 3840);
        assert_eq!(cfg.sbs_height, 1080);
        assert_eq!(cfg.eye_width(), 1920);
    }

    #[test]
    fn parse_ini_clamps_bounds_and_handles_comments_and_sections() {
        let text = "\
            # Alan Wake 2 stereo tuning
            ; secondary comment
            [stereo]
            enabled = yes
            ipd_mm = 120.0 # clamped to 85.0
            convergence_m = 0.05 ; clamped to 0.3
            mode = left
            sbs_width = 3840
            sbs_height = 1080
            unknown_key = ignored
        ";
        let mut cfg = StereoConfig::parse_ini(text);
        assert!(cfg.enabled);
        assert_eq!(cfg.ipd_mm, MAX_IPD_MM);
        assert_eq!(cfg.convergence_m, MIN_CONVERGENCE_M);
        assert_eq!(cfg.initial_mode, ShiftMode::LeftOnly);

        cfg.apply_env_pairs([
            ("FLAT3D_AW2_IPD_MM", "62.5"),
            ("FLAT3D_AW2_CONVERGENCE_M", "3.2"),
            ("FLAT3D_AW2_MODE", "right"),
        ]);
        assert_eq!(cfg.ipd_mm, 62.5);
        assert_eq!(cfg.convergence_m, 3.2);
        assert_eq!(cfg.initial_mode, ShiftMode::RightOnly);
    }

    #[test]
    fn retired_alternate_eye_mode_tokens_do_not_parse() {
        // Ruling 78: an old `mode = aer-sbs` line must not select any stereo mode; the default
        // `Flat` stays in place.
        for token in ["aer", "aer-sbs", "aer_sbs", "sbs"] {
            assert_eq!(ShiftMode::parse(token), None, "{token}");
            let cfg = StereoConfig::parse_ini(&format!("mode = {token}\n"));
            assert_eq!(cfg.initial_mode, ShiftMode::Flat, "{token}");
        }
    }

    #[test]
    fn shift_mode_f8_and_f9_cycles_cover_all_three_modes() {
        let m0 = ShiftMode::LeftOnly;
        let m1 = m0.cycle_f8();
        let m2 = m1.cycle_f8();
        let m3 = m2.cycle_f8();
        assert_eq!(m1, ShiftMode::Flat);
        assert_eq!(m2, ShiftMode::RightOnly);
        assert_eq!(m3, ShiftMode::LeftOnly);

        assert_eq!(ShiftMode::Flat.cycle_f9(), ShiftMode::TwoView);
        assert_eq!(ShiftMode::TwoView.cycle_f9(), ShiftMode::Flat);
        assert_eq!(ShiftMode::LeftOnly.cycle_f9(), ShiftMode::TwoView);
        assert_eq!(ShiftMode::RightOnly.cycle_f9(), ShiftMode::TwoView);
        assert_eq!(ShiftMode::parse("two-view"), Some(ShiftMode::TwoView));
    }
}
