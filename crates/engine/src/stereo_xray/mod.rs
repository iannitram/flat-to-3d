//! Side-by-side (SBS) stereoscopic comfort X-ray analyzer.
//!
//! Splits a decoded Full-SBS or Half-SBS luminance frame into left and right eyes, downsamples
//! large eyes to at most 480 px wide via area averaging, and runs a 24×14 horizontal SAD block
//! matcher with parabolic sub-pixel refinement to detect:
//! - Excessive far-plane eye divergence relative to the display's angular comfort ceiling.
//! - Floating (misaligned) perimeter HUD elements on the top/bottom two grid rows.
//! - Swapped left/right eye ordering.
//! - Left/right frame desynchronization or heavy stereo mismatch.

#![allow(clippy::mod_module_files)]

pub mod image_decode;

use crate::api::ApiError;
use crate::glasses::load_all_displays;
use image_decode::LumaImage;
use std::path::{Path, PathBuf};

/// Default horizontal/optical field of view in degrees (Xreal One Pro specification).
pub const DEFAULT_FOV_DEG: f32 = 57.0;

/// Default maximum comfortable far-plane angular disparity in degrees.
pub const DEFAULT_CEILING_DEG: f32 = 1.0;

/// Number of horizontal analysis tiles across each eye.
pub const GRID_COLS: usize = 24;

/// Number of vertical analysis tiles across each eye.
pub const GRID_ROWS: usize = 14;

/// Maximum per-eye width after area downsampling before block matching.
const MAX_ANALYSIS_EYE_WIDTH: usize = 480;

/// Minimum Mean Absolute Deviation (0–255) for a tile to be considered textured.
const FLAT_TILE_MAD_THRESHOLD: f32 = 3.0;

/// Per-tile normalized sync score below which a textured tile is flagged as `Mismatch`.
const TILE_MISMATCH_SYNC_THRESHOLD: f32 = 0.45;

/// Overall L/R sync score below which the frame is classified as `Desynced`.
const FRAME_DESYNC_SCORE_THRESHOLD: f32 = 0.55;

/// Overall comfort verdict for an analyzed side-by-side stereo frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ComfortVerdict {
    /// Disparity is within the comfort ceiling with synced, properly ordered eyes.
    Comfortable,
    /// Far-plane disparity is approaching the comfort ceiling (75%–100%).
    NearLimit,
    /// Far-plane disparity exceeds the angular comfort ceiling.
    Diverged,
    /// Majority of the scene exhibits reversed (crossed) disparity indicating swapped L/R eyes.
    SwappedEyes,
    /// Left and right eye halves fail to correlate, indicating frame desync or non-SBS input.
    Desynced,
}

/// Per-tile classification in the 24×14 stereo disparity heatmap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TileZone {
    /// Tile lies near the zero-parallax screen/HUD plane.
    HudPlane,
    /// Tile disparity is comfortably within the stereo budget (or untextured/flat).
    SafeDepth,
    /// Tile far disparity is between 75% and 100% of the comfort ceiling.
    NearLimit,
    /// Tile far disparity exceeds the comfort ceiling.
    Diverged,
    /// Tile failed L/R block correlation (occlusion, specular artifact, or desync).
    Mismatch,
}

/// Structured stereo comfort X-ray report for a single SBS frame.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct XrayReport {
    /// Source file path or synthetic label for the analyzed frame.
    pub source_path: String,
    /// Full input SBS image width in pixels.
    pub width: u32,
    /// Full input SBS image height in pixels.
    pub height: u32,
    /// Number of columns in `tiles` (`GRID_COLS`).
    pub grid_cols: usize,
    /// Number of rows in `tiles` (`GRID_ROWS`).
    pub grid_rows: usize,
    /// Row-major `grid_cols * grid_rows` tile classifications.
    pub tiles: Vec<TileZone>,
    /// 5th-percentile disparity in native single-eye pixels (`x_R - x_L`).
    pub p5_px: f32,
    /// 50th-percentile (median) disparity in native single-eye pixels.
    pub p50_px: f32,
    /// 95th-percentile disparity in native single-eye pixels.
    pub p95_px: f32,
    /// Maximum positive (far-plane) disparity observed across matched tiles, in native eye pixels.
    pub max_far_px: f32,
    /// Median disparity of textured perimeter HUD tiles (top/bottom 2 rows), in native eye pixels.
    pub hud_disparity_px: f32,
    /// `true` when perimeter HUD disparity sits within screen-plane tolerance.
    pub hud_aligned: bool,
    /// `true` when the scene shows predominantly reversed disparity consistent with swapped eyes.
    pub eyes_swapped: bool,
    /// Mean L/R correlation score across textured tiles in `[0.0, 1.0]`.
    pub lr_sync_score: f32,
    /// Angular comfort ceiling in degrees used for this analysis.
    pub ceiling_deg: f32,
    /// Comfort ceiling converted to native single-eye pixels.
    pub ceiling_px: f32,
    /// Overall comfort classification for the frame.
    pub verdict: ComfortVerdict,
    /// Optional suggested depth setting when paired with a recipe's depth range.
    pub recommended_depth: Option<u32>,
}

/// Computes a reduced depth setting that scales `max_far_px` down within `ceiling_px`, clamped to
/// `[min, max]`.
///
/// Returns `None` if inputs are invalid, `max_far_px` is already within `ceiling_px`, or the
/// current depth cannot be reduced further without violating `min`.
pub fn recommend_depth(
    current: u32,
    min: u32,
    max: u32,
    max_far_px: f32,
    ceiling_px: f32,
) -> Option<u32> {
    if current == 0
        || min > max
        || !max_far_px.is_finite()
        || !ceiling_px.is_finite()
        || max_far_px <= 0.0
        || ceiling_px <= 0.0
        || max_far_px <= ceiling_px
    {
        return None;
    }

    let scaled = (current as f32 * (ceiling_px / max_far_px)).floor();
    let candidate = if scaled.is_finite() && scaled >= 0.0 {
        scaled as u32
    } else {
        min
    };
    let clamped = candidate.clamp(min, max);
    if clamped >= current {
        None
    } else {
        Some(clamped)
    }
}

/// Resolves the display field of view (in degrees) from `.display` profiles in `dirs`, falling
/// back to [`DEFAULT_FOV_DEG`] when no profile specifies a valid `field-of-view`.
pub fn fov_from_display_dirs(dirs: &[PathBuf]) -> f32 {
    let Ok(profiles) = load_all_displays(dirs) else {
        return DEFAULT_FOV_DEG;
    };
    for profile in profiles {
        if let Some(raw) = profile.extra.get("field-of-view") {
            let trimmed = raw
                .trim()
                .trim_end_matches("deg")
                .trim_end_matches('°')
                .trim();
            if let Ok(fov) = trimmed.parse::<f32>() {
                if fov.is_finite() && (1.0..=180.0).contains(&fov) {
                    return fov;
                }
            }
        }
    }
    DEFAULT_FOV_DEG
}

/// Decodes an image file at `path` and runs [`analyze_sbs_luma`] on it.
pub fn analyze_file(path: &Path, fov_deg: f32, ceiling_deg: f32) -> Result<XrayReport, ApiError> {
    let img = image_decode::decode_file(path).map_err(|e| ApiError::new("io", &e))?;
    let source = path.display().to_string();
    analyze_sbs_luma(&img, &source, fov_deg, ceiling_deg)
}

/// Analyzes a decoded side-by-side 8-bit luminance frame and produces an [`XrayReport`].
pub fn analyze_sbs_luma(
    img: &LumaImage,
    source_path: &str,
    fov_deg: f32,
    ceiling_deg: f32,
) -> Result<XrayReport, ApiError> {
    if img.width < 64 || !img.width.is_multiple_of(2) {
        return Err(ApiError::new(
            "usage",
            &format!(
                "SBS image width must be even and >= 64 pixels (got {})",
                img.width
            ),
        ));
    }
    if img.height < 32 {
        return Err(ApiError::new(
            "usage",
            &format!("SBS image height must be >= 32 pixels (got {})", img.height),
        ));
    }
    let expected_len = (img.width as usize)
        .checked_mul(img.height as usize)
        .ok_or_else(|| ApiError::new("usage", "SBS image dimensions overflow buffer size"))?;
    if img.pixels.len() != expected_len {
        return Err(ApiError::new(
            "usage",
            &format!(
                "SBS pixel buffer length mismatch: expected {expected_len}, got {}",
                img.pixels.len()
            ),
        ));
    }
    if !fov_deg.is_finite() || !(1.0..=180.0).contains(&fov_deg) {
        return Err(ApiError::new(
            "usage",
            &format!("field-of-view must be in 1..=180 degrees (got {fov_deg})"),
        ));
    }
    if !ceiling_deg.is_finite() || ceiling_deg <= 0.0 {
        return Err(ApiError::new(
            "usage",
            &format!("comfort ceiling must be > 0 degrees (got {ceiling_deg})"),
        ));
    }

    let full_w = img.width as usize;
    let eye_w = full_w / 2;
    let eye_h = img.height as usize;

    let (ds_w, ds_h, left, right) = split_and_downsample(&img.pixels, full_w, eye_w, eye_h);
    let scale_x = eye_w as f32 / ds_w as f32;
    let ceiling_px = (eye_w as f32) * (ceiling_deg / fov_deg);
    let hud_tol_px = (0.12 * ceiling_px).clamp(1.5, 4.0);
    let max_shift = ((ds_w as f32 * 0.12).round() as i32).clamp(8, 64);

    let mut tiles = Vec::with_capacity(GRID_COLS * GRID_ROWS);
    let mut matched_disps = Vec::new();
    let mut hud_disps = Vec::new();
    let mut sync_sum = 0.0_f32;
    let mut textured_count = 0usize;
    let mut mismatch_count = 0usize;

    for row in 0..GRID_ROWS {
        let y0 = row * ds_h / GRID_ROWS;
        let y1 = ((row + 1) * ds_h / GRID_ROWS).max(y0 + 1).min(ds_h);
        let is_perimeter = !(2..GRID_ROWS - 2).contains(&row);

        for col in 0..GRID_COLS {
            let x0 = col * ds_w / GRID_COLS;
            let x1 = ((col + 1) * ds_w / GRID_COLS).max(x0 + 1).min(ds_w);

            let mad = tile_mad(&left, ds_w, x0, x1, y0, y1);
            if mad < FLAT_TILE_MAD_THRESHOLD {
                tiles.push(TileZone::SafeDepth);
                continue;
            }

            textured_count += 1;
            let (subpixel_shift, best_sad) =
                match_tile_sad(&left, &right, ds_w, x0..x1, y0..y1, max_shift);
            let tile_sync = (1.0 - best_sad / (mad + 8.0)).clamp(0.0, 1.0);
            sync_sum += tile_sync;

            if tile_sync < TILE_MISMATCH_SYNC_THRESHOLD {
                mismatch_count += 1;
                tiles.push(TileZone::Mismatch);
                continue;
            }

            let disp_px = subpixel_shift * scale_x;
            matched_disps.push(disp_px);
            if is_perimeter {
                hud_disps.push(disp_px);
            }

            let zone = if disp_px > ceiling_px {
                TileZone::Diverged
            } else if disp_px >= 0.75 * ceiling_px {
                TileZone::NearLimit
            } else if disp_px.abs() <= hud_tol_px {
                TileZone::HudPlane
            } else {
                TileZone::SafeDepth
            };
            tiles.push(zone);
        }
    }

    let lr_sync_score = if textured_count > 0 {
        sync_sum / textured_count as f32
    } else {
        1.0
    };
    let mismatch_fraction = if textured_count > 0 {
        mismatch_count as f32 / textured_count as f32
    } else {
        0.0
    };

    matched_disps.sort_by(f32::total_cmp);
    let p5_px = percentile(&matched_disps, 0.05);
    let p50_px = percentile(&matched_disps, 0.50);
    let p95_px = percentile(&matched_disps, 0.95);
    let max_far_px = matched_disps.iter().copied().fold(0.0_f32, f32::max);

    hud_disps.sort_by(f32::total_cmp);
    let hud_disparity_px = if hud_disps.is_empty() {
        0.0
    } else {
        percentile(&hud_disps, 0.50)
    };
    let hud_aligned = hud_disparity_px.abs() <= hud_tol_px;

    let swap_thresh = (0.15 * ceiling_px).max(1.5);
    let neg_count = matched_disps
        .iter()
        .filter(|&&d| d < -swap_thresh * 0.5)
        .count();
    let neg_fraction = if matched_disps.is_empty() {
        0.0
    } else {
        neg_count as f32 / matched_disps.len() as f32
    };
    let eyes_swapped = matched_disps.len() >= 4 && p50_px < -swap_thresh && neg_fraction >= 0.60;

    let verdict = if lr_sync_score < FRAME_DESYNC_SCORE_THRESHOLD || mismatch_fraction > 0.40 {
        ComfortVerdict::Desynced
    } else if eyes_swapped {
        ComfortVerdict::SwappedEyes
    } else if p95_px > ceiling_px {
        ComfortVerdict::Diverged
    } else if p95_px >= 0.75 * ceiling_px {
        ComfortVerdict::NearLimit
    } else {
        ComfortVerdict::Comfortable
    };

    Ok(XrayReport {
        source_path: source_path.to_string(),
        width: img.width,
        height: img.height,
        grid_cols: GRID_COLS,
        grid_rows: GRID_ROWS,
        tiles,
        p5_px,
        p50_px,
        p95_px,
        max_far_px,
        hud_disparity_px,
        hud_aligned,
        eyes_swapped,
        lr_sync_score,
        ceiling_deg,
        ceiling_px,
        verdict,
        recommended_depth: None,
    })
}

/// Splits a full SBS frame into left/right eye buffers and area-downsamples to `<= 480px` wide.
fn split_and_downsample(
    pixels: &[u8],
    full_w: usize,
    eye_w: usize,
    eye_h: usize,
) -> (usize, usize, Vec<u8>, Vec<u8>) {
    if eye_w <= MAX_ANALYSIS_EYE_WIDTH {
        let mut left = Vec::with_capacity(eye_w * eye_h);
        let mut right = Vec::with_capacity(eye_w * eye_h);
        for y in 0..eye_h {
            let row = &pixels[y * full_w..(y + 1) * full_w];
            left.extend_from_slice(&row[..eye_w]);
            right.extend_from_slice(&row[eye_w..full_w]);
        }
        return (eye_w, eye_h, left, right);
    }

    let ds_w = MAX_ANALYSIS_EYE_WIDTH;
    let ds_h = ((eye_h as u64 * ds_w as u64) / eye_w as u64).max(GRID_ROWS as u64) as usize;
    let mut left = Vec::with_capacity(ds_w * ds_h);
    let mut right = Vec::with_capacity(ds_w * ds_h);

    for dy in 0..ds_h {
        let sy0 = dy * eye_h / ds_h;
        let sy1 = ((dy + 1) * eye_h / ds_h).max(sy0 + 1).min(eye_h);
        for dx in 0..ds_w {
            let sx0 = dx * eye_w / ds_w;
            let sx1 = ((dx + 1) * eye_w / ds_w).max(sx0 + 1).min(eye_w);
            let area = ((sy1 - sy0) * (sx1 - sx0)) as u32;
            let mut sum_l = 0u32;
            let mut sum_r = 0u32;
            for sy in sy0..sy1 {
                let row_base = sy * full_w;
                for sx in sx0..sx1 {
                    sum_l += u32::from(pixels[row_base + sx]);
                    sum_r += u32::from(pixels[row_base + eye_w + sx]);
                }
            }
            left.push(((sum_l + area / 2) / area) as u8);
            right.push(((sum_r + area / 2) / area) as u8);
        }
    }

    (ds_w, ds_h, left, right)
}

/// Computes the Mean Absolute Deviation of a rectangular tile in `img`.
fn tile_mad(img: &[u8], stride: usize, x0: usize, x1: usize, y0: usize, y1: usize) -> f32 {
    let mut sum = 0u64;
    let count = (x1 - x0) * (y1 - y0);
    if count == 0 {
        return 0.0;
    }
    for y in y0..y1 {
        let row = &img[y * stride..y * stride + stride];
        for &px in &row[x0..x1] {
            sum += u64::from(px);
        }
    }
    let mean = sum as f32 / count as f32;
    let mut mad_sum = 0.0_f32;
    for y in y0..y1 {
        let row = &img[y * stride..y * stride + stride];
        for &px in &row[x0..x1] {
            mad_sum += (f32::from(px) - mean).abs();
        }
    }
    mad_sum / count as f32
}

/// Evaluates normalized horizontal SAD across `[-max_shift, max_shift]` and applies parabolic
/// sub-pixel refinement around the integer minimum.
fn match_tile_sad(
    left: &[u8],
    right: &[u8],
    width: usize,
    xs: std::ops::Range<usize>,
    ys: std::ops::Range<usize>,
    max_shift: i32,
) -> (f32, f32) {
    let tile_w = xs.end - xs.start;
    let min_overlap = (tile_w / 2).max(1);
    let span = (2 * max_shift + 1) as usize;
    let mut costs = vec![f32::INFINITY; span];

    let mut best_idx = 0usize;
    let mut best_cost = f32::INFINITY;

    for (idx, cost_slot) in costs.iter_mut().enumerate() {
        let shift = idx as i32 - max_shift;
        let x_start = xs.start.max((-shift).max(0) as usize);
        let x_end = if shift >= 0 {
            xs.end.min(width.saturating_sub(shift as usize))
        } else {
            xs.end
        };
        if x_end <= x_start || (x_end - x_start) < min_overlap {
            continue;
        }
        let mut sad = 0u64;
        let mut count = 0u64;
        let rx_start = (x_start as isize + shift as isize) as usize;
        let len = x_end - x_start;
        for y in ys.clone() {
            let row_l = &left[y * width..(y + 1) * width];
            let row_r = &right[y * width..(y + 1) * width];
            for (&pl, &pr) in row_l[x_start..x_end]
                .iter()
                .zip(&row_r[rx_start..rx_start + len])
            {
                sad += u64::from(pl.abs_diff(pr));
            }
            count += len as u64;
        }
        if count > 0 {
            let mean_sad = sad as f32 / count as f32;
            *cost_slot = mean_sad;
            if mean_sad < best_cost {
                best_cost = mean_sad;
                best_idx = idx;
            }
        }
    }

    let best_shift = best_idx as i32 - max_shift;
    let delta = if best_idx > 0 && best_idx + 1 < span {
        let c_m = costs[best_idx - 1];
        let c_0 = costs[best_idx];
        let c_p = costs[best_idx + 1];
        if c_m.is_finite() && c_0.is_finite() && c_p.is_finite() {
            let denom = c_m - 2.0 * c_0 + c_p;
            if denom > 1e-6 {
                (0.5 * (c_m - c_p) / denom).clamp(-0.5, 0.5)
            } else {
                0.0
            }
        } else {
            0.0
        }
    } else {
        0.0
    };

    (best_shift as f32 + delta, best_cost)
}

/// Linear-interpolated percentile over a sorted slice (`q` in `[0.0, 1.0]`).
fn percentile(sorted: &[f32], q: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let pos = q.clamp(0.0, 1.0) * (sorted.len() - 1) as f32;
    let lo = pos.floor() as usize;
    let hi = (lo + 1).min(sorted.len() - 1);
    let frac = pos - lo as f32;
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texture_pixel(x: i32, y: i32, seed: u32) -> u8 {
        let mut h = (x.wrapping_mul(374_761_393) as u32)
            ^ (y.wrapping_mul(668_265_263) as u32)
            ^ seed.wrapping_mul(2_246_822_519);
        h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
        ((h ^ (h >> 16)) & 0xFF) as u8
    }

    /// Synthesizes an SBS luma frame where perimeter rows (top/bottom 2 tile rows) use `hud_shift`
    /// and interior rows use `scene_shift` (`x_R = x_L + shift`).
    fn make_sbs_frame(
        eye_w: u32,
        eye_h: u32,
        scene_shift: i32,
        hud_shift: i32,
        right_seed: Option<u32>,
    ) -> LumaImage {
        let full_w = eye_w * 2;
        let mut pixels = vec![0u8; (full_w * eye_h) as usize];
        let hud_band = (eye_h as usize * 2) / GRID_ROWS;
        let seed_l = 1u32;
        let seed_r = right_seed.unwrap_or(seed_l);

        for y in 0..eye_h as usize {
            let is_hud = y < hud_band || y >= eye_h as usize - hud_band;
            let shift = if is_hud { hud_shift } else { scene_shift };
            let row_base = y * full_w as usize;
            for x in 0..eye_w as usize {
                pixels[row_base + x] = texture_pixel(x as i32, y as i32, seed_l);
                // R[x] = L[x - shift] so feature at x_L appears at x_R = x_L + shift.
                pixels[row_base + eye_w as usize + x] =
                    texture_pixel(x as i32 - shift, y as i32, seed_r);
            }
        }
        LumaImage {
            width: full_w,
            height: eye_h,
            pixels,
        }
    }

    #[test]
    fn comfortable_frame_with_aligned_hud() {
        // eye_w = 320, fov = 57 -> ceiling_px ~= 5.61 px; shift = 3 px is comfortable.
        let img = make_sbs_frame(320, 180, 3, 0, None);
        let report = analyze_sbs_luma(&img, "synthetic.png", DEFAULT_FOV_DEG, DEFAULT_CEILING_DEG)
            .expect("analyze comfortable frame");
        assert_eq!(report.grid_cols, GRID_COLS);
        assert_eq!(report.grid_rows, GRID_ROWS);
        assert_eq!(report.tiles.len(), GRID_COLS * GRID_ROWS);
        assert_eq!(report.verdict, ComfortVerdict::Comfortable);
        assert!(report.hud_aligned);
        assert!(!report.eyes_swapped);
        assert!(report.lr_sync_score > 0.9);
        assert!((report.p50_px - 3.0).abs() < 0.75);
        assert!(report.tiles.contains(&TileZone::HudPlane));
    }

    #[test]
    fn diverged_frame_exercises_area_downsampling() {
        // eye_w = 960 (> 480 triggers 2x downsampling), fov = 57 -> ceiling_px ~= 16.84 px.
        // scene_shift = 30 px exceeds ceiling_px.
        let img = make_sbs_frame(960, 540, 30, 0, None);
        let report = analyze_sbs_luma(&img, "large.png", DEFAULT_FOV_DEG, DEFAULT_CEILING_DEG)
            .expect("analyze large diverged frame");
        assert_eq!(report.verdict, ComfortVerdict::Diverged);
        assert!(report.p95_px > report.ceiling_px);
        assert!(report.max_far_px > report.ceiling_px);
        assert!(report.tiles.contains(&TileZone::Diverged));
        assert!(report.hud_aligned);
    }

    #[test]
    fn detects_floating_hud_vs_aligned_hud() {
        let aligned = make_sbs_frame(320, 180, 3, 0, None);
        let rep_aligned = analyze_sbs_luma(
            &aligned,
            "aligned.png",
            DEFAULT_FOV_DEG,
            DEFAULT_CEILING_DEG,
        )
        .expect("analyze aligned HUD");
        assert!(rep_aligned.hud_aligned);
        assert!(rep_aligned.hud_disparity_px.abs() < 1.0);

        let floating = make_sbs_frame(320, 180, 3, 4, None);
        let rep_floating = analyze_sbs_luma(
            &floating,
            "floating.png",
            DEFAULT_FOV_DEG,
            DEFAULT_CEILING_DEG,
        )
        .expect("analyze floating HUD");
        assert!(!rep_floating.hud_aligned);
        assert!((rep_floating.hud_disparity_px - 4.0).abs() < 0.75);
    }

    #[test]
    fn detects_swapped_eyes() {
        let img = make_sbs_frame(320, 180, -8, 0, None);
        let report = analyze_sbs_luma(&img, "swapped.png", DEFAULT_FOV_DEG, DEFAULT_CEILING_DEG)
            .expect("analyze swapped eyes");
        assert!(report.eyes_swapped);
        assert_eq!(report.verdict, ComfortVerdict::SwappedEyes);
        assert!(report.p50_px < -4.0);
    }

    #[test]
    fn detects_lr_desync() {
        let img = make_sbs_frame(320, 180, 0, 0, Some(999));
        let report = analyze_sbs_luma(&img, "desync.png", DEFAULT_FOV_DEG, DEFAULT_CEILING_DEG)
            .expect("analyze desynced frame");
        assert_eq!(report.verdict, ComfortVerdict::Desynced);
        assert!(report.lr_sync_score < FRAME_DESYNC_SCORE_THRESHOLD);
        assert!(report.tiles.contains(&TileZone::Mismatch));
    }

    #[test]
    fn recommend_depth_math_and_guards() {
        // Proportional reduction: 100 * (20 / 40) = 50.
        assert_eq!(recommend_depth(100, 0, 200, 40.0, 20.0), Some(50));
        // Clamped to min when target falls below min.
        assert_eq!(recommend_depth(50, 20, 200, 100.0, 20.0), Some(20));
        // Already at min -> cannot reduce further.
        assert_eq!(recommend_depth(20, 20, 200, 100.0, 20.0), None);
        // Already within comfort ceiling -> no change needed.
        assert_eq!(recommend_depth(100, 0, 200, 18.0, 20.0), None);
        assert_eq!(recommend_depth(100, 0, 200, 20.0, 20.0), None);
        // Invalid / edge-case guards.
        assert_eq!(recommend_depth(0, 0, 200, 40.0, 20.0), None);
        assert_eq!(recommend_depth(100, 50, 10, 40.0, 20.0), None);
        assert_eq!(recommend_depth(100, 0, 200, f32::NAN, 20.0), None);
        assert_eq!(recommend_depth(100, 0, 200, 40.0, 0.0), None);
        assert_eq!(recommend_depth(100, 0, 200, -5.0, 20.0), None);
    }

    #[test]
    fn rejects_invalid_dimensions_and_buffers() {
        // Odd width.
        let odd = LumaImage {
            width: 65,
            height: 32,
            pixels: vec![0; 65 * 32],
        };
        assert!(analyze_sbs_luma(&odd, "odd", DEFAULT_FOV_DEG, DEFAULT_CEILING_DEG).is_err());

        // Too narrow.
        let narrow = LumaImage {
            width: 62,
            height: 32,
            pixels: vec![0; 62 * 32],
        };
        assert!(analyze_sbs_luma(&narrow, "narrow", DEFAULT_FOV_DEG, DEFAULT_CEILING_DEG).is_err());

        // Too short.
        let short = LumaImage {
            width: 64,
            height: 30,
            pixels: vec![0; 64 * 30],
        };
        assert!(analyze_sbs_luma(&short, "short", DEFAULT_FOV_DEG, DEFAULT_CEILING_DEG).is_err());

        // Buffer length mismatch.
        let bad_buf = LumaImage {
            width: 64,
            height: 32,
            pixels: vec![0; 10],
        };
        assert!(analyze_sbs_luma(&bad_buf, "bad", DEFAULT_FOV_DEG, DEFAULT_CEILING_DEG).is_err());
    }
}
