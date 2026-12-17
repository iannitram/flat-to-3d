//! User-facing copy, metric formatters, and diagnostics section builder for Stereo Comfort X-Ray.
//!
//! # Architectural Role (Zero UI Prose in `crates/app`)
//! Owns all user-facing headings, button labels, legend captions, verdict labels, and metric
//! formatters consumed by `crates/app/src/view_xray.rs` and `flat3d-diagnostics.txt` exports so
//! Desktop Mode stays 100% free of hardcoded UI prose.

use crate::stereo_xray::{ComfortVerdict, XrayReport};

/// Card heading displayed at the top of the Stereo Comfort X-Ray panel.
pub const CARD_HEADING: &str = "Stereo Comfort X-Ray";

/// Card subtitle describing what Stereo Comfort X-Ray inspects.
pub const CARD_SUBTITLE: &str =
    "Analyze a 3840x1080 Full-SBS Steam screenshot for eye divergence, HUD alignment, and safe max depth.";

/// Primary action button label to run Stereo Comfort X-Ray on the latest Steam screenshot.
pub const ANALYZE_BUTTON: &str = "Analyze Latest Shot";

/// Busy button label shown while Stereo Comfort X-Ray analysis is running.
pub const ANALYZING_LABEL: &str = "Analyzing stereo disparity…";

/// Action button label to apply the recommended safe max depth to live controls.
pub const APPLY_DEPTH_BUTTON: &str = "Apply Safe Max Depth";

/// Action button label to save the recommended safe max depth as a per-game stereo preset.
pub const SAVE_PRESET_BUTTON: &str = "Save Safe Preset";

/// Label beside the comfort-ceiling degree slider.
pub const CEILING_LABEL: &str = "Comfort Ceiling";

/// View-mode toggle label for the 5-zone comfort disparity heatmap.
pub const MODE_HEATMAP: &str = "Comfort Heatmap";

/// View-mode toggle label for the binary L/R mismatch sync map.
pub const MODE_LR_DIFF: &str = "L/R Sync Map";

/// Legend caption for zero-parallax HUD-plane tiles.
pub const LEGEND_HUD: &str = "HUD (0 px)";

/// Legend caption for tiles within safe stereo depth.
pub const LEGEND_SAFE: &str = "Safe";

/// Legend caption for tiles approaching the comfort ceiling.
pub const LEGEND_NEAR: &str = "Near Limit";

/// Legend caption for tiles exceeding the far-plane comfort ceiling.
pub const LEGEND_DIVERGED: &str = "Diverged";

/// Legend caption for tiles with left/right eye desynchronization or mismatch.
pub const LEGEND_MISMATCH: &str = "L/R Desync";

/// Empty-state guidance shown before any Steam screenshot has been analyzed.
pub const EMPTY_STATE: &str =
    "Take a Steam screenshot while playing in 3D, then click Analyze Latest Shot.";

/// Error message shown when no supported Steam screenshot can be located on disk.
pub const NO_SCREENSHOT_FOUND: &str = "No 3840x1080 PNG/BMP/PPM Steam screenshot found yet.";

/// Default preset name used when saving the X-Ray recommended safe depth.
pub const PRESET_NAME_AUTO: &str = "X-Ray Safe";

/// Compact per-game action button label on the Games tab that triggers X-Ray for that game.
pub const GAME_ANALYZE_BUTTON: &str = "X-Ray";

/// Maps a [`ComfortVerdict`] to its user-facing pill label.
pub fn verdict_label(v: ComfortVerdict) -> &'static str {
    match v {
        ComfortVerdict::Comfortable => "Comfortable",
        ComfortVerdict::NearLimit => "Near Limit",
        ComfortVerdict::Diverged => "Diverged",
        ComfortVerdict::SwappedEyes => "Swapped Eyes",
        ComfortVerdict::Desynced => "L/R Desync",
    }
}

/// Formats the measured far-plane maximum disparity against the active pixel comfort ceiling
/// (e.g. `"Max far: 24.5 px / 33.7 px"`).
pub fn format_max_far(report: &XrayReport) -> String {
    format!(
        "Max far: {:.1} px / {:.1} px",
        report.max_far_px, report.ceiling_px
    )
}

/// Formats the measured HUD disparity and alignment state
/// (e.g. `"HUD: 0.4 px (Aligned)"` or `"HUD: 8.2 px (Drifted)"`).
pub fn format_hud_status(report: &XrayReport) -> String {
    let state = if report.hud_aligned {
        "Aligned"
    } else {
        "Drifted"
    };
    format!("HUD: {:.1} px ({state})", report.hud_disparity_px)
}

/// Formats the detected left/right eye ordering (`"Eyes: Normal (L/R)"` vs `"Eyes: Swapped!"`).
pub fn format_eye_order(report: &XrayReport) -> &'static str {
    if report.eyes_swapped {
        "Eyes: Swapped!"
    } else {
        "Eyes: Normal (L/R)"
    }
}

/// Formats the normalized `0.0..=1.0` left/right synchronization score as a rounded percentage
/// (e.g. `"L/R Sync: 96%"`).
pub fn format_lr_sync(report: &XrayReport) -> String {
    let pct = (report.lr_sync_score.clamp(0.0, 1.0) * 100.0).round() as u32;
    format!("L/R Sync: {pct}%")
}

/// Formats a comfort-ceiling angle in degrees with one decimal place (e.g. `"1.0°"`).
pub fn format_ceiling_deg(deg: f32) -> String {
    format!("{deg:.1}°")
}

/// Formats a recommended safe maximum depth slider value (e.g. `"Safe max depth: 48"`).
pub fn format_recommended_depth(depth: u32) -> String {
    format!("Safe max depth: {depth}")
}

/// Formats a compact multi-line `[Stereo X-Ray]` section for inclusion in `flat3d-diagnostics.txt`.
pub fn format_diagnostics_section(report: &XrayReport) -> String {
    let mut out = String::new();
    out.push_str("[Stereo X-Ray]\n");
    out.push_str(&format!(
        "Source: {} ({}x{})\n",
        report.source_path, report.width, report.height
    ));
    out.push_str(&format!(
        "Verdict: {} (ceiling {})\n",
        verdict_label(report.verdict),
        format_ceiling_deg(report.ceiling_deg)
    ));
    out.push_str(&format!(
        "{} | {} | {} | {}\n",
        format_max_far(report),
        format_hud_status(report),
        format_eye_order(report),
        format_lr_sync(report)
    ));
    out.push_str(&format!(
        "Disparity percentiles: p5={:.1} px, p50={:.1} px, p95={:.1} px\n",
        report.p5_px, report.p50_px, report.p95_px
    ));
    if let Some(depth) = report.recommended_depth {
        out.push_str(&format!("{}\n", format_recommended_depth(depth)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stereo_xray::{TileZone, GRID_COLS, GRID_ROWS};

    fn sample_report() -> XrayReport {
        XrayReport {
            source_path:
                "/home/deck/.local/share/Steam/userdata/1/760/remote/570/screenshots/shot.png"
                    .to_string(),
            width: 3840,
            height: 1080,
            grid_cols: GRID_COLS,
            grid_rows: GRID_ROWS,
            tiles: vec![TileZone::SafeDepth; GRID_COLS * GRID_ROWS],
            p5_px: -1.2,
            p50_px: 12.4,
            p95_px: 23.1,
            max_far_px: 24.5,
            hud_disparity_px: 0.4,
            hud_aligned: true,
            eyes_swapped: false,
            lr_sync_score: 0.96,
            ceiling_deg: 1.0,
            ceiling_px: 33.7,
            verdict: ComfortVerdict::Comfortable,
            recommended_depth: Some(48),
        }
    }

    #[test]
    fn verdict_labels_cover_all_variants() {
        assert_eq!(verdict_label(ComfortVerdict::Comfortable), "Comfortable");
        assert_eq!(verdict_label(ComfortVerdict::NearLimit), "Near Limit");
        assert_eq!(verdict_label(ComfortVerdict::Diverged), "Diverged");
        assert_eq!(verdict_label(ComfortVerdict::SwappedEyes), "Swapped Eyes");
        assert_eq!(verdict_label(ComfortVerdict::Desynced), "L/R Desync");
    }

    #[test]
    fn metric_formatters_render_expected_copy() {
        let mut r = sample_report();
        assert_eq!(format_max_far(&r), "Max far: 24.5 px / 33.7 px");
        assert_eq!(format_hud_status(&r), "HUD: 0.4 px (Aligned)");
        assert_eq!(format_eye_order(&r), "Eyes: Normal (L/R)");
        assert_eq!(format_lr_sync(&r), "L/R Sync: 96%");
        assert_eq!(format_ceiling_deg(1.0), "1.0°");
        assert_eq!(format_recommended_depth(48), "Safe max depth: 48");

        r.hud_aligned = false;
        r.hud_disparity_px = 8.2;
        r.eyes_swapped = true;
        assert_eq!(format_hud_status(&r), "HUD: 8.2 px (Drifted)");
        assert_eq!(format_eye_order(&r), "Eyes: Swapped!");
    }

    #[test]
    fn diagnostics_section_includes_header_metrics_and_optional_depth() {
        let mut r = sample_report();
        let text = format_diagnostics_section(&r);
        assert!(text.starts_with("[Stereo X-Ray]\n"));
        assert!(text.contains("3840x1080"));
        assert!(text.contains("Verdict: Comfortable (ceiling 1.0°)"));
        assert!(text.contains("Safe max depth: 48"));

        r.recommended_depth = None;
        let without_depth = format_diagnostics_section(&r);
        assert!(!without_depth.contains("Safe max depth:"));
    }
}
