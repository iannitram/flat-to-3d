//! Northlight `rend::View` double/float stereo camera math (`W3` `#299`), Ruling-44 alternate-eye
//! per-eye `prev_view` & `3840x1080` Full-SBS frame-pair state machine (`W4` `#300`), and
//! thread-local `renderWorldInternal` HUD/video isolation (`W5` `#301`).
//!
//! # Verified `rend::View` Memory Layout (`docs/hooks/epic-alan-wake-2.md`)
//!
//! In `AlanWake2.exe` Epic `1.2.11`, `rend::View` embeds `m::View` at `+0x00` and uses row-vector
//! multiplication (`v_out = v_in * M`, translation in the fourth row `floats[12..15]`, left-handed
//! view space looking down `+Z`). Every offset accessed here is `verified` in
//! `docs/hooks/epic-alan-wake-2.md` (zero `lead` offsets are read or written):
//!
//! - **Double-precision (`f64`) fields**:
//!   - `+0x10`: `world_to_view` (`[f64; 12]`, 4 rows x 3 cols)
//!   - `+0x70`: `view_to_world` (`[f64; 12]`, 4 rows x 3 cols: Row 0 = `right`, Row 1 = `up`,
//!     Row 2 at `+0xa0` = `view_dir`, Row 3 at `+0xb8` = `view_point`)
//!   - `+0xa0`: `view_dir` (`[f64; 3]`, Row 2 of `view_to_world`)
//!   - `+0xb8`: `view_point` (`[f64; 3]`, Row 3 of `view_to_world`)
//!   - `+0xd0`: `view_to_clip` (`[f64; 16]`, 4x4 projection)
//!   - `+0x150`: `clip_to_view` (`[f64; 16]`, 4x4 inverse projection)
//! - **Single-precision (`f32`) shader-constant slots**:
//!   - `+0x4b0`: `g_mWorldToView` (`[f32; 16]`)
//!   - `+0x4f0`: `g_mViewToWorld` (`[f32; 16]`)
//!   - `+0x530`: `g_mViewToClip` (`[f32; 16]`)
//!   - `+0x570`: `g_mClipToView` (`[f32; 16]`)
//!   - `+0x5b0`: `g_mWorldToClip` (`[f32; 16]`)
//!   - `+0x5f0`: `g_mClipToWorld` (`[f32; 16]`)
//!   - `+0x630`: `g_mClipToPreviousClip` (`[f32; 16]`)
//!   - `+0x670`: `g_mViewToPreviousClip` (`[f32; 16]`)
//!   - `+0x6b0`: `g_mPreviousWorldToView` (`[f32; 16]`)
//!   - `+0x6f0`: `g_mPreviousViewToView` (`[f32; 16]`)
//!   - `+0x730`: `g_mPreviousClipToClipNoJitter` (`[f32; 16]`)
//!   - `+0x770`: `g_mClipToPreviousClipNoJitter` (`[f32; 16]`)
//!   - `+0x7b0`: `g_vViewPoint` (`[f32; 4]`)
//!   - `+0x7c0`: `g_vViewDir` (`[f32; 4]`)

use std::cell::Cell;
use std::ops::Range;

use crate::config::{ShiftMode, StereoConfig};

/// Verified `rend::View` offset of `world_to_view` (`4x3 f64`, 96 bytes).
pub const OFFSET_WORLD_TO_VIEW_F64: usize = 0x10;
/// Verified `rend::View` offset of `view_to_world` (`4x3 f64`, 96 bytes).
pub const OFFSET_VIEW_TO_WORLD_F64: usize = 0x70;
/// Verified `rend::View` offset of `view_dir` (`[f64; 3]`, Row 2 of `view_to_world`).
pub const OFFSET_VIEW_DIR_F64: usize = 0xa0;
/// Verified `rend::View` offset of `view_point` (`[f64; 3]`, Row 3 of `view_to_world`).
pub const OFFSET_VIEW_POINT_F64: usize = 0xb8;
/// Verified `rend::View` offset of `view_to_clip` (`4x4 f64`, 128 bytes).
pub const OFFSET_VIEW_TO_CLIP_F64: usize = 0xd0;
/// Verified `rend::View` offset of `clip_to_view` (`4x4 f64`, 128 bytes).
pub const OFFSET_CLIP_TO_VIEW_F64: usize = 0x150;

/// Verified `rend::View` offset of `g_mWorldToView` (`[f32; 16]`).
pub const OFFSET_G_WORLD_TO_VIEW_F32: usize = 0x4b0;
/// Verified `rend::View` offset of `g_mViewToWorld` (`[f32; 16]`).
pub const OFFSET_G_VIEW_TO_WORLD_F32: usize = 0x4f0;
/// Verified `rend::View` offset of `g_mViewToClip` (`[f32; 16]`).
pub const OFFSET_G_VIEW_TO_CLIP_F32: usize = 0x530;
/// Verified `rend::View` offset of `g_mClipToView` (`[f32; 16]`).
pub const OFFSET_G_CLIP_TO_VIEW_F32: usize = 0x570;
/// Verified `rend::View` offset of `g_mWorldToClip` (`[f32; 16]`).
pub const OFFSET_G_WORLD_TO_CLIP_F32: usize = 0x5b0;
/// Verified `rend::View` offset of `g_mClipToWorld` (`[f32; 16]`).
pub const OFFSET_G_CLIP_TO_WORLD_F32: usize = 0x5f0;
/// Verified `rend::View` offset of `g_mClipToPreviousClip` (`[f32; 16]`).
pub const OFFSET_G_CLIP_TO_PREV_CLIP_F32: usize = 0x630;
/// Verified `rend::View` offset of `g_mViewToPreviousClip` (`[f32; 16]`).
pub const OFFSET_G_VIEW_TO_PREV_CLIP_F32: usize = 0x670;
/// Verified `rend::View` offset of `g_mPreviousWorldToView` (`[f32; 16]`).
pub const OFFSET_G_PREV_WORLD_TO_VIEW_F32: usize = 0x6b0;
/// Verified `rend::View` offset of `g_mPreviousViewToView` (`[f32; 16]`).
pub const OFFSET_G_PREV_VIEW_TO_VIEW_F32: usize = 0x6f0;
/// Verified `rend::View` offset of `g_mPreviousClipToClipNoJitter` (`[f32; 16]`).
pub const OFFSET_G_PREV_CLIP_TO_CLIP_NO_JITTER_F32: usize = 0x730;
/// Verified `rend::View` offset of `g_mClipToPreviousClipNoJitter` (`[f32; 16]`).
pub const OFFSET_G_CLIP_TO_PREV_CLIP_NO_JITTER_F32: usize = 0x770;
/// Verified `rend::View` offset of `g_vViewPoint` (`[f32; 4]`).
pub const OFFSET_G_VIEW_POINT_F32: usize = 0x7b0;
/// Verified `rend::View` offset of `g_vViewDir` (`[f32; 4]`).
pub const OFFSET_G_VIEW_DIR_F32: usize = 0x7c0;

/// Minimum `rend::View` byte span covering all verified double and float camera fields
/// (`OFFSET_G_VIEW_DIR_F32 + 16 = 0x7d0`).
pub const MIN_VIEW_SPAN_BYTES: usize = 0x7d0;

thread_local! {
    /// Per-thread nesting depth inside `rend::RendererInterface::renderWorldInternal` (`W5`, `#301`).
    static RENDER_WORLD_DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// RAII scope token keeping `is_in_render_world_internal()` `true` on the calling render thread
/// while `renderWorldInternal` executes (`W5`, `#301`).
pub struct RenderWorldScopeGuard {
    _private: (),
}

impl Drop for RenderWorldScopeGuard {
    fn drop(&mut self) {
        RENDER_WORLD_DEPTH.with(|depth| {
            depth.set(depth.get().saturating_sub(1));
        });
    }
}

/// Marks entry into `rend::RendererInterface::renderWorldInternal` on the current thread (`#301`).
#[must_use]
pub fn enter_render_world_internal() -> RenderWorldScopeGuard {
    RENDER_WORLD_DEPTH.with(|depth| {
        depth.set(depth.get().saturating_add(1));
    });
    RenderWorldScopeGuard { _private: () }
}

/// Returns `true` when the calling thread is currently executing inside `renderWorldInternal`.
///
/// When `false`, `rend::View` setter hooks pass through untouched so Coherent Gameface 2D HUD,
/// Mind Place UI boards, pause screens, and Bink 2 live-action video overlays remain pinned at
/// `~0 px` screen-plane disparity (`W5`, `#301`).
#[must_use]
pub fn is_in_render_world_internal() -> bool {
    RENDER_WORLD_DEPTH.with(|depth| depth.get() > 0)
}

/// Stereoscopic eye selector (`Left` on even AER frames, `Right` on odd AER frames).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eye {
    /// Left eye (`index = 0`, `sign = -1.0`, Full-SBS horizontal region `[0..1920)`).
    Left,
    /// Right eye (`index = 1`, `sign = +1.0`, Full-SBS horizontal region `[1920..3840)`).
    Right,
}

impl Eye {
    /// Zero-based per-eye state index (`0` for [`Eye::Left`], `1` for [`Eye::Right`]).
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
        }
    }

    /// Lateral shift sign along `view_to_world` Row 0 (`-1.0` for left eye, `+1.0` for right eye).
    #[must_use]
    pub const fn sign(self) -> f64 {
        match self {
            Self::Left => -1.0,
            Self::Right => 1.0,
        }
    }

    /// Opposite eye (`Left <-> Right`).
    #[must_use]
    pub const fn other(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }

    /// Horizontal pixel range inside a Full-SBS frame of total width `sbs_width` (`0..1920` for
    /// [`Eye::Left`], `1920..3840` for [`Eye::Right`]).
    #[must_use]
    pub const fn sbs_x_range(self, sbs_width: u32) -> Range<u32> {
        let half = sbs_width / 2;
        match self {
            Self::Left => 0..half,
            Self::Right => half..sbs_width,
        }
    }
}

/// Exact snapshot of all `verified` camera fields inside one `rend::View` instance (`W4`, `#300`).
///
/// Storing and restoring strictly the verified double (`+0x10..+0x1d0`) and float (`+0x4b0..+0x7d0`)
/// slots preserves every surrounding engine-owned member in `prev_view` (`r8`) without touching any
/// unverified or `lead` byte offset.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewVerifiedSnapshot {
    pub world_to_view: [f64; 12],
    pub view_to_world: [f64; 12],
    pub view_to_clip: [f64; 16],
    pub clip_to_view: [f64; 16],
    pub g_world_to_view: [f32; 16],
    pub g_view_to_world: [f32; 16],
    pub g_view_to_clip: [f32; 16],
    pub g_clip_to_view: [f32; 16],
    pub g_world_to_clip: [f32; 16],
    pub g_clip_to_world: [f32; 16],
    pub g_clip_to_prev_clip: [f32; 16],
    pub g_view_to_prev_clip: [f32; 16],
    pub g_prev_world_to_view: [f32; 16],
    pub g_prev_view_to_view: [f32; 16],
    pub g_prev_clip_to_clip_no_jitter: [f32; 16],
    pub g_clip_to_prev_clip_no_jitter: [f32; 16],
    pub g_view_point: [f32; 4],
    pub g_view_dir: [f32; 4],
}

impl ViewVerifiedSnapshot {
    /// Extracts all verified double and float camera fields from a `rend::View` byte slice of
    /// length `>= MIN_VIEW_SPAN_BYTES`.
    #[must_use]
    pub fn read_from(view: &[u8]) -> Option<Self> {
        if view.len() < MIN_VIEW_SPAN_BYTES {
            return None;
        }
        Some(Self {
            world_to_view: read_f64_array(view, OFFSET_WORLD_TO_VIEW_F64),
            view_to_world: read_f64_array(view, OFFSET_VIEW_TO_WORLD_F64),
            view_to_clip: read_f64_array(view, OFFSET_VIEW_TO_CLIP_F64),
            clip_to_view: read_f64_array(view, OFFSET_CLIP_TO_VIEW_F64),
            g_world_to_view: read_f32_array(view, OFFSET_G_WORLD_TO_VIEW_F32),
            g_view_to_world: read_f32_array(view, OFFSET_G_VIEW_TO_WORLD_F32),
            g_view_to_clip: read_f32_array(view, OFFSET_G_VIEW_TO_CLIP_F32),
            g_clip_to_view: read_f32_array(view, OFFSET_G_CLIP_TO_VIEW_F32),
            g_world_to_clip: read_f32_array(view, OFFSET_G_WORLD_TO_CLIP_F32),
            g_clip_to_world: read_f32_array(view, OFFSET_G_CLIP_TO_WORLD_F32),
            g_clip_to_prev_clip: read_f32_array(view, OFFSET_G_CLIP_TO_PREV_CLIP_F32),
            g_view_to_prev_clip: read_f32_array(view, OFFSET_G_VIEW_TO_PREV_CLIP_F32),
            g_prev_world_to_view: read_f32_array(view, OFFSET_G_PREV_WORLD_TO_VIEW_F32),
            g_prev_view_to_view: read_f32_array(view, OFFSET_G_PREV_VIEW_TO_VIEW_F32),
            g_prev_clip_to_clip_no_jitter: read_f32_array(
                view,
                OFFSET_G_PREV_CLIP_TO_CLIP_NO_JITTER_F32,
            ),
            g_clip_to_prev_clip_no_jitter: read_f32_array(
                view,
                OFFSET_G_CLIP_TO_PREV_CLIP_NO_JITTER_F32,
            ),
            g_view_point: read_f32_array(view, OFFSET_G_VIEW_POINT_F32),
            g_view_dir: read_f32_array(view, OFFSET_G_VIEW_DIR_F32),
        })
    }

    /// Writes all verified double and float camera fields back into `view` (`len >= 0x7d0`),
    /// leaving all other bytes untouched.
    pub fn write_into(&self, view: &mut [u8]) -> bool {
        if view.len() < MIN_VIEW_SPAN_BYTES {
            return false;
        }
        write_f64_array(view, OFFSET_WORLD_TO_VIEW_F64, &self.world_to_view);
        write_f64_array(view, OFFSET_VIEW_TO_WORLD_F64, &self.view_to_world);
        write_f64_array(view, OFFSET_VIEW_TO_CLIP_F64, &self.view_to_clip);
        write_f64_array(view, OFFSET_CLIP_TO_VIEW_F64, &self.clip_to_view);
        write_f32_array(view, OFFSET_G_WORLD_TO_VIEW_F32, &self.g_world_to_view);
        write_f32_array(view, OFFSET_G_VIEW_TO_WORLD_F32, &self.g_view_to_world);
        write_f32_array(view, OFFSET_G_VIEW_TO_CLIP_F32, &self.g_view_to_clip);
        write_f32_array(view, OFFSET_G_CLIP_TO_VIEW_F32, &self.g_clip_to_view);
        write_f32_array(view, OFFSET_G_WORLD_TO_CLIP_F32, &self.g_world_to_clip);
        write_f32_array(view, OFFSET_G_CLIP_TO_WORLD_F32, &self.g_clip_to_world);
        write_f32_array(
            view,
            OFFSET_G_CLIP_TO_PREV_CLIP_F32,
            &self.g_clip_to_prev_clip,
        );
        write_f32_array(
            view,
            OFFSET_G_VIEW_TO_PREV_CLIP_F32,
            &self.g_view_to_prev_clip,
        );
        write_f32_array(
            view,
            OFFSET_G_PREV_WORLD_TO_VIEW_F32,
            &self.g_prev_world_to_view,
        );
        write_f32_array(
            view,
            OFFSET_G_PREV_VIEW_TO_VIEW_F32,
            &self.g_prev_view_to_view,
        );
        write_f32_array(
            view,
            OFFSET_G_PREV_CLIP_TO_CLIP_NO_JITTER_F32,
            &self.g_prev_clip_to_clip_no_jitter,
        );
        write_f32_array(
            view,
            OFFSET_G_CLIP_TO_PREV_CLIP_NO_JITTER_F32,
            &self.g_clip_to_prev_clip_no_jitter,
        );
        write_f32_array(view, OFFSET_G_VIEW_POINT_F32, &self.g_view_point);
        write_f32_array(view, OFFSET_G_VIEW_DIR_F32, &self.g_view_dir);
        true
    }
}

/// Expands a Northlight `4x3` row-vector affine matrix (`[f64; 12]`) into a `4x4` `f64` matrix
/// (`[m0 m1 m2 0; m3 m4 m5 0; m6 m7 m8 0; m9 m10 m11 1]`), matching `AlanWake2.exe`'s verified
/// upload convention (`docs/hooks/epic-alan-wake-2.md`, "Matrix convention").
#[must_use]
pub const fn expand_4x3_to_4x4_f64(m: &[f64; 12]) -> [f64; 16] {
    [
        m[0], m[1], m[2], 0.0, m[3], m[4], m[5], 0.0, m[6], m[7], m[8], 0.0, m[9], m[10], m[11],
        1.0,
    ]
}

/// Converts a `4x4` `f64` matrix element-for-element to `f32` without transposing.
#[must_use]
pub fn cast_4x4_to_f32(m: &[f64; 16]) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for (dst, &src) in out.iter_mut().zip(m.iter()) {
        *dst = src as f32;
    }
    out
}

/// Multiplies two row-major `4x4` `f64` matrices (`C = A * B`, so `v * C = (v * A) * B`).
#[must_use]
pub fn mul_4x4_f64(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut out = [0.0f64; 16];
    for r in 0..4 {
        for c in 0..4 {
            out[r * 4 + c] = a[r * 4] * b[c]
                + a[r * 4 + 1] * b[4 + c]
                + a[r * 4 + 2] * b[8 + c]
                + a[r * 4 + 3] * b[12 + c];
        }
    }
    out
}

/// Transforms a homogeneous row vector `[x, y, z, w]` by a `4x4` matrix (`v_out = v * M`).
#[must_use]
pub fn transform_row_4x4(v: [f64; 4], m: &[f64; 16]) -> [f64; 4] {
    let mut out = [0.0f64; 4];
    for c in 0..4 {
        out[c] = v[0] * m[c] + v[1] * m[4 + c] + v[2] * m[8 + c] + v[3] * m[12 + c];
    }
    out
}

/// Inverts a Northlight `4x3` row-vector affine matrix (`w = v_xyz * A + t` ->
/// `v_xyz = w * A^-1 + (-t * A^-1)`), returning `None` if `A` is singular.
#[must_use]
pub fn invert_4x3_f64(m: &[f64; 12]) -> Option<[f64; 12]> {
    let (a00, a01, a02) = (m[0], m[1], m[2]);
    let (a10, a11, a12) = (m[3], m[4], m[5]);
    let (a20, a21, a22) = (m[6], m[7], m[8]);

    let c00 = a11 * a22 - a12 * a21;
    let c01 = -(a10 * a22 - a12 * a20);
    let c02 = a10 * a21 - a11 * a20;

    let det = a00 * c00 + a01 * c01 + a02 * c02;
    if !det.is_finite() || det.abs() < 1e-18 {
        return None;
    }
    let inv_det = 1.0 / det;

    let c10 = -(a01 * a22 - a02 * a21);
    let c11 = a00 * a22 - a02 * a20;
    let c12 = -(a00 * a21 - a01 * a20);

    let c20 = a01 * a12 - a02 * a11;
    let c21 = -(a00 * a12 - a02 * a10);
    let c22 = a00 * a11 - a01 * a10;

    // Adjugate is transpose of cofactor matrix.
    let i00 = c00 * inv_det;
    let i01 = c10 * inv_det;
    let i02 = c20 * inv_det;
    let i10 = c01 * inv_det;
    let i11 = c11 * inv_det;
    let i12 = c21 * inv_det;
    let i20 = c02 * inv_det;
    let i21 = c12 * inv_det;
    let i22 = c22 * inv_det;

    let (tx, ty, tz) = (m[9], m[10], m[11]);
    let itx = -(tx * i00 + ty * i10 + tz * i20);
    let ity = -(tx * i01 + ty * i11 + tz * i21);
    let itz = -(tx * i02 + ty * i12 + tz * i22);

    Some([i00, i01, i02, i10, i11, i12, i20, i21, i22, itx, ity, itz])
}

/// Inverts a general `4x4` `f64` matrix using Gauss-Jordan elimination with partial pivoting,
/// returning `None` if singular.
#[must_use]
pub fn invert_4x4_f64(m: &[f64; 16]) -> Option<[f64; 16]> {
    let mut aug = [[0.0f64; 8]; 4];
    for r in 0..4 {
        for c in 0..4 {
            aug[r][c] = m[r * 4 + c];
        }
        aug[r][4 + r] = 1.0;
    }

    for col in 0..4 {
        let mut pivot_row = col;
        let mut pivot_abs = aug[col][col].abs();
        for (r, row) in aug.iter().enumerate().skip(col + 1) {
            let candidate = row[col].abs();
            if candidate > pivot_abs {
                pivot_abs = candidate;
                pivot_row = r;
            }
        }
        if !pivot_abs.is_finite() || pivot_abs < 1e-18 {
            return None;
        }
        if pivot_row != col {
            aug.swap(col, pivot_row);
        }
        let inv_pivot = 1.0 / aug[col][col];
        for val in &mut aug[col] {
            *val *= inv_pivot;
        }
        let pivot_copy = aug[col];
        for (r, row) in aug.iter_mut().enumerate() {
            if r != col {
                let factor = row[col];
                if factor != 0.0 {
                    for (cell, &pcell) in row.iter_mut().zip(pivot_copy.iter()) {
                        *cell -= factor * pcell;
                    }
                }
            }
        }
    }

    let mut out = [0.0f64; 16];
    for r in 0..4 {
        for c in 0..4 {
            out[r * 4 + c] = aug[r][4 + c];
        }
    }
    Some(out)
}

/// Returns `true` when `view_to_clip` is a perspective projection (`w_clip` depends on `z_view`
/// rather than constant `1.0`), ensuring orthographic shadow-map or 2D passes are never sheared.
#[must_use]
pub fn is_perspective_projection(view_to_clip: &[f64; 16]) -> bool {
    let row_vec_persp = view_to_clip[11].abs() > 0.5 && view_to_clip[15].abs() < 1e-4;
    let col_vec_persp = view_to_clip[14].abs() > 0.5 && view_to_clip[15].abs() < 1e-4;
    (row_vec_persp || col_vec_persp) && view_to_clip[0].abs() > 1e-6
}

/// Applies converged horizontal frustum shear to a perspective `view_to_clip` matrix for lateral
/// view shift `delta_m = eye.sign() * 0.5 * ipd_m` so world points at `z = convergence_m` project
/// to identical normalized device X coordinates in both eyes (`0.0` screen-plane parallax).
#[must_use]
pub fn shear_perspective_projection(
    view_to_clip: &[f64; 16],
    delta_m: f64,
    convergence_m: f64,
) -> Option<[f64; 16]> {
    if !is_perspective_projection(view_to_clip) || convergence_m <= 1e-4 {
        return None;
    }
    let mut out = *view_to_clip;
    let p00 = out[0];
    if out[11].abs() > 0.5 {
        // Row-vector convention (`c = v * P`): `c_x = v_x * P[0,0] + v_z * P[2,0]`, `c_w = v_z * P[2,3]`.
        let z_sign = out[11].signum();
        out[8] += z_sign * (delta_m * p00) / convergence_m;
    } else {
        // Transposed fallback (`c = P * v`): `c_x = P[0,0] * v_x + P[0,2] * v_z`, `c_w = P[3,2] * v_z`.
        let z_sign = out[14].signum();
        out[2] += z_sign * (delta_m * p00) / convergence_m;
    }
    Some(out)
}

/// Refreshes the primary float shader-constant copies (`+0x4b0..+0x630`, `+0x7b0`, `+0x7c0`) from
/// the current double-precision matrices inside `view`.
pub fn refresh_primary_float_constants(view: &mut [u8]) -> bool {
    if view.len() < MIN_VIEW_SPAN_BYTES {
        return false;
    }
    let w2v = read_f64_array::<12>(view, OFFSET_WORLD_TO_VIEW_F64);
    let v2w = read_f64_array::<12>(view, OFFSET_VIEW_TO_WORLD_F64);
    let v2c = read_f64_array::<16>(view, OFFSET_VIEW_TO_CLIP_F64);
    let c2v = read_f64_array::<16>(view, OFFSET_CLIP_TO_VIEW_F64);

    let w2v_4 = expand_4x3_to_4x4_f64(&w2v);
    let v2w_4 = expand_4x3_to_4x4_f64(&v2w);
    let w2c_4 = mul_4x4_f64(&w2v_4, &v2c);
    let c2w_4 = mul_4x4_f64(&c2v, &v2w_4);

    write_f32_array(view, OFFSET_G_WORLD_TO_VIEW_F32, &cast_4x4_to_f32(&w2v_4));
    write_f32_array(view, OFFSET_G_VIEW_TO_WORLD_F32, &cast_4x4_to_f32(&v2w_4));
    write_f32_array(view, OFFSET_G_VIEW_TO_CLIP_F32, &cast_4x4_to_f32(&v2c));
    write_f32_array(view, OFFSET_G_CLIP_TO_VIEW_F32, &cast_4x4_to_f32(&c2v));
    write_f32_array(view, OFFSET_G_WORLD_TO_CLIP_F32, &cast_4x4_to_f32(&w2c_4));
    write_f32_array(view, OFFSET_G_CLIP_TO_WORLD_F32, &cast_4x4_to_f32(&c2w_4));

    let prev_vp = read_f32_array::<4>(view, OFFSET_G_VIEW_POINT_F32);
    let prev_vd = read_f32_array::<4>(view, OFFSET_G_VIEW_DIR_F32);
    let vp_w = if prev_vp[3] == 0.0 { 1.0 } else { prev_vp[3] };
    write_f32_array(
        view,
        OFFSET_G_VIEW_POINT_F32,
        &[v2w[9] as f32, v2w[10] as f32, v2w[11] as f32, vp_w],
    );
    write_f32_array(
        view,
        OFFSET_G_VIEW_DIR_F32,
        &[v2w[6] as f32, v2w[7] as f32, v2w[8] as f32, prev_vd[3]],
    );
    true
}

/// Refreshes `current_view`'s six previous-frame motion-vector float matrices (`+0x630..+0x770`)
/// against `prev_same_eye` (`W4`, `#300`) so Northlight's TAA / FSR2 velocity pass sees zero
/// inter-eye jump across alternating frames.
pub fn refresh_previous_eye_float_constants(
    current_view: &mut [u8],
    prev_same_eye: &ViewVerifiedSnapshot,
    current_eye_shear_p20: f64,
    prev_eye_shear_p20: f64,
) -> bool {
    if current_view.len() < MIN_VIEW_SPAN_BYTES {
        return false;
    }
    let cur_w2v = expand_4x3_to_4x4_f64(&read_f64_array::<12>(
        current_view,
        OFFSET_WORLD_TO_VIEW_F64,
    ));
    let cur_v2w = expand_4x3_to_4x4_f64(&read_f64_array::<12>(
        current_view,
        OFFSET_VIEW_TO_WORLD_F64,
    ));
    let cur_v2c = read_f64_array::<16>(current_view, OFFSET_VIEW_TO_CLIP_F64);
    let cur_c2v = read_f64_array::<16>(current_view, OFFSET_CLIP_TO_VIEW_F64);

    let prev_w2v = expand_4x3_to_4x4_f64(&prev_same_eye.world_to_view);
    let prev_v2w = expand_4x3_to_4x4_f64(&prev_same_eye.view_to_world);
    let prev_v2c = prev_same_eye.view_to_clip;

    let prev_w2c = mul_4x4_f64(&prev_w2v, &prev_v2c);
    // Current view -> world -> previous clip (`g_mViewToPreviousClip`, +0x670).
    let view_to_prev_clip = mul_4x4_f64(&cur_v2w, &prev_w2c);
    // Current clip -> current view -> previous clip (`g_mClipToPreviousClip`, +0x630).
    let clip_to_prev_clip = mul_4x4_f64(&cur_c2v, &view_to_prev_clip);
    // Previous view -> world -> current view (`g_mPreviousViewToView`, +0x6f0).
    let prev_view_to_view = mul_4x4_f64(&prev_v2w, &cur_w2v);

    // Strip sub-pixel TAA jitter while keeping each eye's constant convergence shear intact.
    let mut cur_v2c_unjittered = cur_v2c;
    let mut prev_v2c_unjittered = prev_v2c;
    if cur_v2c[11].abs() > 0.5 {
        cur_v2c_unjittered[8] = current_eye_shear_p20;
        cur_v2c_unjittered[9] = 0.0;
    }
    if prev_v2c[11].abs() > 0.5 {
        prev_v2c_unjittered[8] = prev_eye_shear_p20;
        prev_v2c_unjittered[9] = 0.0;
    }
    let cur_c2v_unjittered = invert_4x4_f64(&cur_v2c_unjittered).unwrap_or(cur_c2v);
    let prev_c2v_unjittered =
        invert_4x4_f64(&prev_v2c_unjittered).unwrap_or(prev_same_eye.clip_to_view);

    let cur_w2c_nj = mul_4x4_f64(&cur_w2v, &cur_v2c_unjittered);
    let prev_w2c_nj = mul_4x4_f64(&prev_w2v, &prev_v2c_unjittered);
    let cur_c2w_nj = mul_4x4_f64(&cur_c2v_unjittered, &cur_v2w);
    let prev_c2w_nj = mul_4x4_f64(&prev_c2v_unjittered, &prev_v2w);

    let clip_to_prev_clip_nj = mul_4x4_f64(&cur_c2w_nj, &prev_w2c_nj);
    let prev_clip_to_clip_nj = mul_4x4_f64(&prev_c2w_nj, &cur_w2c_nj);

    write_f32_array(
        current_view,
        OFFSET_G_CLIP_TO_PREV_CLIP_F32,
        &cast_4x4_to_f32(&clip_to_prev_clip),
    );
    write_f32_array(
        current_view,
        OFFSET_G_VIEW_TO_PREV_CLIP_F32,
        &cast_4x4_to_f32(&view_to_prev_clip),
    );
    write_f32_array(
        current_view,
        OFFSET_G_PREV_WORLD_TO_VIEW_F32,
        &cast_4x4_to_f32(&prev_w2v),
    );
    write_f32_array(
        current_view,
        OFFSET_G_PREV_VIEW_TO_VIEW_F32,
        &cast_4x4_to_f32(&prev_view_to_view),
    );
    write_f32_array(
        current_view,
        OFFSET_G_PREV_CLIP_TO_CLIP_NO_JITTER_F32,
        &cast_4x4_to_f32(&prev_clip_to_clip_nj),
    );
    write_f32_array(
        current_view,
        OFFSET_G_CLIP_TO_PREV_CLIP_NO_JITTER_F32,
        &cast_4x4_to_f32(&clip_to_prev_clip_nj),
    );
    true
}

/// Shifts `view`'s `view_to_world` (`+0x70`, updating `view_point` at `+0xb8`) laterally along Row
/// 0 (`right` basis vector) by `eye.sign() * 0.5 * ipd_m`, inverts `4x3` into `world_to_view`
/// (`+0x10`), and refreshes all primary float shader copies (`W3`, `#299`).
pub fn apply_eye_camera_translation(view: &mut [u8], eye: Eye, ipd_m: f64) -> bool {
    if view.len() < MIN_VIEW_SPAN_BYTES {
        return false;
    }
    let mut v2w = read_f64_array::<12>(view, OFFSET_VIEW_TO_WORLD_F64);
    let delta_m = eye.sign() * 0.5 * ipd_m;
    // Row 0 (`v2w[0..3]`) is the camera's world-space right (+X) basis vector; Row 3 (`v2w[9..12]`,
    // at `+0xb8`) is `view_point`.
    v2w[9] += delta_m * v2w[0];
    v2w[10] += delta_m * v2w[1];
    v2w[11] += delta_m * v2w[2];

    let Some(w2v) = invert_4x3_f64(&v2w) else {
        return false;
    };
    write_f64_array(view, OFFSET_VIEW_TO_WORLD_F64, &v2w);
    write_f64_array(view, OFFSET_WORLD_TO_VIEW_F64, &w2v);
    refresh_primary_float_constants(view)
}

/// Applies converged horizontal frustum shear to `view`'s `view_to_clip` (`+0xd0`), updates
/// `clip_to_view` (`+0x150`), and refreshes primary float shader copies (`W3`, `#299`).
///
/// Returns `Some(shear_p20)` when `view_to_clip` is a valid perspective projection, or `None`
/// (leaving `view` unmodified) when `view` holds an orthographic shadow or UI projection.
pub fn apply_eye_projection_shear(
    view: &mut [u8],
    eye: Eye,
    ipd_m: f64,
    convergence_m: f64,
) -> Option<f64> {
    if view.len() < MIN_VIEW_SPAN_BYTES {
        return None;
    }
    let v2c = read_f64_array::<16>(view, OFFSET_VIEW_TO_CLIP_F64);
    let delta_m = eye.sign() * 0.5 * ipd_m;
    let sheared = shear_perspective_projection(&v2c, delta_m, convergence_m)?;
    let c2v = invert_4x4_f64(&sheared)?;
    let shear_term = if v2c[11].abs() > 0.5 {
        v2c[11].signum() * (delta_m * v2c[0]) / convergence_m
    } else {
        0.0
    };
    write_f64_array(view, OFFSET_VIEW_TO_CLIP_F64, &sheared);
    write_f64_array(view, OFFSET_CLIP_TO_VIEW_F64, &c2v);
    refresh_primary_float_constants(view);
    Some(shear_term)
}

/// Applies both lateral eye camera translation and converged perspective frustum shear to `view`
/// (`W3`, `#299`), returning `Some(shear_p20)` when `view` is a perspective 3D camera.
pub fn apply_full_eye_shift(
    view: &mut [u8],
    eye: Eye,
    ipd_m: f64,
    convergence_m: f64,
) -> Option<f64> {
    if view.len() < MIN_VIEW_SPAN_BYTES {
        return None;
    }
    let v2c = read_f64_array::<16>(view, OFFSET_VIEW_TO_CLIP_F64);
    if !is_perspective_projection(&v2c) {
        return None;
    }
    let shear_term = apply_eye_projection_shear(view, eye, ipd_m, convergence_m)?;
    if !apply_eye_camera_translation(view, eye, ipd_m) {
        return None;
    }
    Some(shear_term)
}

/// Action planned for the Direct3D 12 swapchain hook right before engine `Present` (`0x204b4e0`,
/// `W4` `#300`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SbsPresentPlan {
    /// Frame counter prior to increment (`even` -> Left eye, `odd` -> Right eye in `AerSbs`).
    pub frame_index: u64,
    /// Active [`ShiftMode`].
    pub mode: ShiftMode,
    /// Eye rendered during this frame (`None` in [`ShiftMode::Flat`]).
    pub rendered_eye: Option<Eye>,
    /// Horizontal destination slice in the `3840x1080` Full-SBS frame receiving this frame's eye
    /// (`0..1920` for Left, `1920..3840` for Right; `None` when not packing Full SBS).
    pub write_x_range: Option<Range<u32>>,
    /// Horizontal slice holding the retained opposite eye from `frame_index - 1` (`1920..3840` on
    /// even frames once primed, `0..1920` on odd frames).
    pub retained_other_x_range: Option<Range<u32>>,
    /// `true` once both Left and Right halves hold valid rendered eye images (frame `>= 1` after
    /// entering `AerSbs`).
    pub pair_complete: bool,
}

const MAX_TRACKED_VIEWS_PER_FRAME: usize = 16;

/// Stateful Ruling-44 alternate-eye camera controller, per-eye `prev_view` cache, and `3840x1080`
/// Full-SBS frame-pair retainer (`W3` `#299`, `W4` `#300`, `W5` `#301`).
pub struct StereoStateMachine {
    config: StereoConfig,
    mode: ShiftMode,
    frame_index: u64,
    prev_eye_views: [Option<(ViewVerifiedSnapshot, f64)>; 2],
    retained_eye_frames: [Option<u64>; 2],
    shifted_views: [usize; MAX_TRACKED_VIEWS_PER_FRAME],
    shifted_views_len: usize,
}

impl StereoStateMachine {
    /// Creates a new [`StereoStateMachine`] seeded from `config`.
    #[must_use]
    pub fn new(config: StereoConfig) -> Self {
        let mode = config.initial_mode;
        Self {
            config,
            mode,
            frame_index: 0,
            prev_eye_views: [None, None],
            retained_eye_frames: [None, None],
            shifted_views: [0; MAX_TRACKED_VIEWS_PER_FRAME],
            shifted_views_len: 0,
        }
    }

    /// Current stereo configuration.
    #[must_use]
    pub const fn config(&self) -> &StereoConfig {
        &self.config
    }

    /// Current runtime [`ShiftMode`].
    #[must_use]
    pub const fn mode(&self) -> ShiftMode {
        self.mode
    }

    /// Zero-based monotonically increasing frame index (`even` -> Left eye, `odd` -> Right eye in
    /// [`ShiftMode::AerSbs`]).
    #[must_use]
    pub const fn frame_index(&self) -> u64 {
        self.frame_index
    }

    /// Returns the active [`Eye`] for the current frame, or `None` in [`ShiftMode::Flat`] or when
    /// disabled.
    #[must_use]
    pub const fn active_eye(&self) -> Option<Eye> {
        if !self.config.enabled {
            return None;
        }
        match self.mode {
            ShiftMode::Flat => None,
            ShiftMode::LeftOnly => Some(Eye::Left),
            ShiftMode::RightOnly => Some(Eye::Right),
            ShiftMode::AerSbs => {
                if self.frame_index.is_multiple_of(2) {
                    Some(Eye::Left)
                } else {
                    Some(Eye::Right)
                }
            }
        }
    }

    /// Cycles [`ShiftMode`] via `VK_F8` (`AerSbs -> LeftOnly -> Flat -> RightOnly -> AerSbs`) and
    /// resets temporal eye caches so stale history never bleeds across mode transitions.
    pub fn on_hotkey_f8(&mut self) -> ShiftMode {
        self.set_mode(self.mode.cycle_f8());
        self.mode
    }

    /// Toggles [`ShiftMode`] via `VK_F9` (`AerSbs <-> Flat`) and resets temporal eye caches.
    pub fn on_hotkey_f9(&mut self) -> ShiftMode {
        self.set_mode(self.mode.cycle_f9());
        self.mode
    }

    /// Sets [`ShiftMode`] explicitly, clearing per-eye temporal history on transition.
    pub fn set_mode(&mut self, next: ShiftMode) {
        if self.mode != next {
            self.mode = next;
            self.prev_eye_views = [None, None];
            self.retained_eye_frames = [None, None];
            self.shifted_views_len = 0;
        }
    }

    /// Returns the stored previous-frame [`ViewVerifiedSnapshot`] for `eye`, if one has already
    /// been rendered.
    #[must_use]
    pub fn previous_eye_snapshot(&self, eye: Eye) -> Option<&ViewVerifiedSnapshot> {
        self.prev_eye_views[eye.index()].as_ref().map(|(s, _)| s)
    }

    /// Handles entry into `rend::RendererInterface::renderWorldInternal(this, current_view, prev_view, ...)`
    /// (`0x225ab60`, `W3`/`W4`):
    ///
    /// 1. Shifts `current_view` (`rdx`) for [`Self::active_eye`] (skipping if already shifted in
    ///    this frame or if `current_view` is non-perspective).
    /// 2. Saves the caller's original `prev_view` (`r8`) verified fields so the caller's buffer can
    ///    be restored cleanly after `renderWorldInternal` returns.
    /// 3. Writes the **same eye's** previous-frame snapshot (`frame_index - 2` in `AerSbs`) into
    ///    `prev_view` (`r8`) and recomputes `current_view`'s `+0x630..+0x770` motion-vector float
    ///    constants against that same-eye snapshot.
    /// 4. Records `current_view`'s newly shifted snapshot as the next previous-frame reference for
    ///    this eye.
    pub fn on_render_world_internal(
        &mut self,
        current_view_id: usize,
        current_view: &mut [u8],
        prev_view: Option<&mut [u8]>,
    ) -> Option<ViewVerifiedSnapshot> {
        let eye = self.active_eye()?;
        let ipd_m = self.config.ipd_meters();
        let conv_m = self.config.convergence_m;

        let mut shear_p20 = 0.0;
        if !self.was_shifted_this_frame(current_view_id) {
            shear_p20 = apply_full_eye_shift(current_view, eye, ipd_m, conv_m)?;
            self.mark_shifted_this_frame(current_view_id);
        }

        let mut caller_prev_backup = None;
        if let Some((ref prev_snap, prev_shear)) = self.prev_eye_views[eye.index()] {
            refresh_previous_eye_float_constants(current_view, prev_snap, shear_p20, prev_shear);
            if let Some(prev_buf) = prev_view {
                caller_prev_backup = ViewVerifiedSnapshot::read_from(prev_buf);
                prev_snap.write_into(prev_buf);
            }
        } else if let Some(cur_snap) = ViewVerifiedSnapshot::read_from(current_view) {
            // First frame for this eye: seed `prev_view` with `current_view` so frame 0 / frame 1
            // see zero spurious stereo velocity rather than the opposite eye's center/left camera.
            refresh_previous_eye_float_constants(current_view, &cur_snap, shear_p20, shear_p20);
            if let Some(prev_buf) = prev_view {
                caller_prev_backup = ViewVerifiedSnapshot::read_from(prev_buf);
                if let Some(updated_cur) = ViewVerifiedSnapshot::read_from(current_view) {
                    updated_cur.write_into(prev_buf);
                }
            }
        }

        if let Some(current_snapshot) = ViewVerifiedSnapshot::read_from(current_view) {
            self.prev_eye_views[eye.index()] = Some((current_snapshot, shear_p20));
        }

        caller_prev_backup
    }

    /// Post-hook for `rend::View::setWorldToView` / `rend::View::setViewToWorld`: shifts camera
    /// translation **only** when [`is_in_render_world_internal`] is `true` (`W5`, `#301`) and
    /// `view` carries a perspective projection.
    pub fn on_view_transform_setter(&mut self, view_id: usize, view: &mut [u8]) -> bool {
        if !is_in_render_world_internal() || view.len() < MIN_VIEW_SPAN_BYTES {
            return false;
        }
        let Some(eye) = self.active_eye() else {
            return false;
        };
        let v2c = read_f64_array::<16>(view, OFFSET_VIEW_TO_CLIP_F64);
        if !is_perspective_projection(&v2c) {
            return false;
        }
        let ok = apply_eye_camera_translation(view, eye, self.config.ipd_meters());
        if ok {
            self.mark_shifted_this_frame(view_id);
        }
        ok
    }

    /// Post-hook for `setViewToClip`: applies converged horizontal frustum shear **only** when
    /// [`is_in_render_world_internal`] is `true` (`W5`, `#301`) and the newly written matrix is a
    /// perspective projection.
    pub fn on_view_to_clip_setter(&self, view: &mut [u8]) -> bool {
        if !is_in_render_world_internal() {
            return false;
        }
        let Some(eye) = self.active_eye() else {
            return false;
        };
        apply_eye_projection_shear(
            view,
            eye,
            self.config.ipd_meters(),
            self.config.convergence_m,
        )
        .is_some()
    }

    /// Advances the frame counter at engine `Present` (`0x204b4e0`, below Streamline) and computes
    /// the `[0..1920)` / `[1920..3840)` `3840x1080` Full-SBS staging plan (`W4`, `#300`).
    pub fn on_present(&mut self, backbuffer_width: u32, _backbuffer_height: u32) -> SbsPresentPlan {
        let cur_frame = self.frame_index;
        let eye = self.active_eye();
        let mut write_x_range = None;
        let mut retained_other_x_range = None;
        let mut pair_complete = false;

        if self.mode == ShiftMode::AerSbs
            && backbuffer_width >= 2
            && backbuffer_width.is_multiple_of(2)
        {
            if let Some(active) = eye {
                self.retained_eye_frames[active.index()] = Some(cur_frame);
                write_x_range = Some(active.sbs_x_range(backbuffer_width));
                if self.retained_eye_frames[active.other().index()].is_some() {
                    retained_other_x_range = Some(active.other().sbs_x_range(backbuffer_width));
                    pair_complete = true;
                }
            }
        }

        self.frame_index = self.frame_index.wrapping_add(1);
        self.shifted_views_len = 0;

        SbsPresentPlan {
            frame_index: cur_frame,
            mode: self.mode,
            rendered_eye: eye,
            write_x_range,
            retained_other_x_range,
            pair_complete,
        }
    }

    fn was_shifted_this_frame(&self, view_id: usize) -> bool {
        view_id != 0 && self.shifted_views[..self.shifted_views_len].contains(&view_id)
    }

    fn mark_shifted_this_frame(&mut self, view_id: usize) {
        if view_id != 0
            && !self.was_shifted_this_frame(view_id)
            && self.shifted_views_len < MAX_TRACKED_VIEWS_PER_FRAME
        {
            self.shifted_views[self.shifted_views_len] = view_id;
            self.shifted_views_len += 1;
        }
    }
}

/// Packs a rendered single-eye `RGBA8` frame (either `eye_width x height` or horizontally
/// box-downsampled from `sbs_width x height`) into `eye`'s half (`[0..eye_width)` for Left,
/// `[eye_width..sbs_width)` for Right) of a persistent `sbs_width x height` RGBA8 Full-SBS canvas,
/// preserving the opposite eye's retained half (`W4`, `#300`).
pub fn pack_eye_rgba8_into_sbs_canvas(
    eye: Eye,
    src_rgba: &[u8],
    src_width: u32,
    height: u32,
    sbs_canvas_rgba: &mut [u8],
    sbs_width: u32,
) -> bool {
    if sbs_width < 2 || !sbs_width.is_multiple_of(2) || height == 0 {
        return false;
    }
    let eye_width = sbs_width / 2;
    let dst_row_bytes = (sbs_width as usize) * 4;
    let src_row_bytes = (src_width as usize) * 4;
    if sbs_canvas_rgba.len() < dst_row_bytes * (height as usize)
        || src_rgba.len() < src_row_bytes * (height as usize)
    {
        return false;
    }
    let dst_x_offset = match eye {
        Eye::Left => 0usize,
        Eye::Right => (eye_width as usize) * 4,
    };

    if src_width == eye_width {
        let copy_bytes = (eye_width as usize) * 4;
        for y in 0..(height as usize) {
            let src_start = y * src_row_bytes;
            let dst_start = y * dst_row_bytes + dst_x_offset;
            sbs_canvas_rgba[dst_start..dst_start + copy_bytes]
                .copy_from_slice(&src_rgba[src_start..src_start + copy_bytes]);
        }
        true
    } else if src_width == sbs_width {
        for y in 0..(height as usize) {
            let src_row = &src_rgba[y * src_row_bytes..(y + 1) * src_row_bytes];
            let dst_half = &mut sbs_canvas_rgba[y * dst_row_bytes + dst_x_offset
                ..y * dst_row_bytes + dst_x_offset + (eye_width as usize) * 4];
            for x in 0..(eye_width as usize) {
                let s0 = x * 8;
                let d0 = x * 4;
                for ch in 0..4 {
                    dst_half[d0 + ch] =
                        ((u16::from(src_row[s0 + ch]) + u16::from(src_row[s0 + 4 + ch])) / 2) as u8;
                }
            }
        }
        true
    } else {
        false
    }
}

fn read_f64_array<const N: usize>(buf: &[u8], offset: usize) -> [f64; N] {
    let mut out = [0.0f64; N];
    for (i, slot) in out.iter_mut().enumerate() {
        let pos = offset + i * 8;
        let bytes: [u8; 8] = buf[pos..pos + 8].try_into().expect("bounds checked");
        *slot = f64::from_le_bytes(bytes);
    }
    out
}

fn write_f64_array<const N: usize>(buf: &mut [u8], offset: usize, vals: &[f64; N]) {
    for (i, &val) in vals.iter().enumerate() {
        let pos = offset + i * 8;
        buf[pos..pos + 8].copy_from_slice(&val.to_le_bytes());
    }
}

fn read_f32_array<const N: usize>(buf: &[u8], offset: usize) -> [f32; N] {
    let mut out = [0.0f32; N];
    for (i, slot) in out.iter_mut().enumerate() {
        let pos = offset + i * 4;
        let bytes: [u8; 4] = buf[pos..pos + 4].try_into().expect("bounds checked");
        *slot = f32::from_le_bytes(bytes);
    }
    out
}

fn write_f32_array<const N: usize>(buf: &mut [u8], offset: usize, vals: &[f32; N]) {
    for (i, &val) in vals.iter().enumerate() {
        let pos = offset + i * 4;
        buf[pos..pos + 4].copy_from_slice(&val.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Constructs a realistic Northlight `rend::View` buffer (`0x800` bytes) with a yawed camera
    /// and a left-handed reversed-Z Direct3D 12 perspective projection.
    fn sample_northlight_view(yaw_rad: f64, pos: [f64; 3], jitter_x: f64) -> Vec<u8> {
        let mut buf = vec![0u8; 0x800];
        let (s, c) = yaw_rad.sin_cos();
        // Left-handed camera basis: Row 0 = right, Row 1 = up, Row 2 = forward (+Z).
        let v2w: [f64; 12] = [
            c, 0.0, -s, // right
            0.0, 1.0, 0.0, // up
            s, 0.0, c, // view_dir (+0xa0)
            pos[0], pos[1], pos[2], // view_point (+0xb8)
        ];
        let w2v = invert_4x3_f64(&v2w).expect("orthonormal 4x3 inverts");

        // Reversed-Z DX12 row-vector perspective (`near = 0.1` -> `z_ndc = 1`, infinite far -> `0`):
        // `c = v * P` => `c_x = v_x * fx + v_z * jitter_x`, `c_y = v_y * fy`, `c_z = 0.1`, `c_w = v_z`.
        let fx = 1.25;
        let fy = 2.222_222_222_222_222_3;
        let v2c: [f64; 16] = [
            fx, 0.0, 0.0, 0.0, // row 0
            0.0, fy, 0.0, 0.0, // row 1
            jitter_x, 0.0, 0.0, 1.0, // row 2 (`P[2,3] == 1.0`)
            0.0, 0.0, 0.1, 0.0, // row 3
        ];
        let c2v = invert_4x4_f64(&v2c).expect("perspective 4x4 inverts");

        write_f64_array(&mut buf, OFFSET_WORLD_TO_VIEW_F64, &w2v);
        write_f64_array(&mut buf, OFFSET_VIEW_TO_WORLD_F64, &v2w);
        write_f64_array(&mut buf, OFFSET_VIEW_TO_CLIP_F64, &v2c);
        write_f64_array(&mut buf, OFFSET_CLIP_TO_VIEW_F64, &c2v);
        assert!(refresh_primary_float_constants(&mut buf));
        buf
    }

    fn project_world_ndc_x(view: &[u8], world_pt: [f64; 3]) -> f64 {
        let w2v = expand_4x3_to_4x4_f64(&read_f64_array::<12>(view, OFFSET_WORLD_TO_VIEW_F64));
        let v2c = read_f64_array::<16>(view, OFFSET_VIEW_TO_CLIP_F64);
        let w2c = mul_4x4_f64(&w2v, &v2c);
        let clip = transform_row_4x4([world_pt[0], world_pt[1], world_pt[2], 1.0], &w2c);
        clip[0] / clip[3]
    }

    #[test]
    fn matrix_inversions_round_trip_to_double_precision_identity() {
        let view = sample_northlight_view(0.42, [12.5, 1.7, -8.3], 0.0015);
        let v2w = expand_4x3_to_4x4_f64(&read_f64_array::<12>(&view, OFFSET_VIEW_TO_WORLD_F64));
        let w2v = expand_4x3_to_4x4_f64(&read_f64_array::<12>(&view, OFFSET_WORLD_TO_VIEW_F64));
        let prod_view = mul_4x4_f64(&v2w, &w2v);
        for r in 0..4 {
            for c in 0..4 {
                let want = if r == c { 1.0 } else { 0.0 };
                assert!(
                    (prod_view[r * 4 + c] - want).abs() < 1e-13,
                    "4x3 inverse mismatch at ({r},{c}): {}",
                    prod_view[r * 4 + c]
                );
            }
        }

        let v2c = read_f64_array::<16>(&view, OFFSET_VIEW_TO_CLIP_F64);
        let c2v = read_f64_array::<16>(&view, OFFSET_CLIP_TO_VIEW_F64);
        let prod_proj = mul_4x4_f64(&v2c, &c2v);
        for r in 0..4 {
            for c in 0..4 {
                let want = if r == c { 1.0 } else { 0.0 };
                assert!(
                    (prod_proj[r * 4 + c] - want).abs() < 1e-13,
                    "4x4 inverse mismatch at ({r},{c}): {}",
                    prod_proj[r * 4 + c]
                );
            }
        }
    }

    #[test]
    fn stereo_eye_shift_has_zero_parallax_at_convergence_and_synced_float_constants() {
        let ipd_m = 0.064;
        let conv_m = 2.5;
        let yaw = 0.35;
        let cam_pos = [4.0, 1.6, -2.0];
        let base = sample_northlight_view(yaw, cam_pos, 0.0);

        let mut left = base.clone();
        let mut right = base.clone();
        assert!(apply_full_eye_shift(&mut left, Eye::Left, ipd_m, conv_m).is_some());
        assert!(apply_full_eye_shift(&mut right, Eye::Right, ipd_m, conv_m).is_some());

        // Forward direction in world space (`Row 2` at `+0xa0`):
        let forward = read_f64_array::<3>(&base, OFFSET_VIEW_DIR_F64);
        let right_vec = read_f64_array::<3>(&base, OFFSET_VIEW_TO_WORLD_F64);

        // Verify camera positions (`+0xb8` and `+0x7b0` `g_vViewPoint`) moved by `+-0.032 m`
        // strictly along `right_vec`, and inter-eye baseline equals `0.064 m`.
        let lp = read_f64_array::<3>(&left, OFFSET_VIEW_POINT_F64);
        let rp = read_f64_array::<3>(&right, OFFSET_VIEW_POINT_F64);
        let baseline =
            ((rp[0] - lp[0]).powi(2) + (rp[1] - lp[1]).powi(2) + (rp[2] - lp[2]).powi(2)).sqrt();
        assert!((baseline - ipd_m).abs() < 1e-12);
        let g_lp = read_f32_array::<4>(&left, OFFSET_G_VIEW_POINT_F32);
        assert!((f64::from(g_lp[0]) - lp[0]).abs() < 1e-5);
        assert!((f64::from(g_lp[3]) - 1.0).abs() < 1e-6);

        // 1. Point on the convergence plane (`z = conv_m`, arbitrary horizontal offset `x = 0.7 m`):
        //    zero screen-plane disparity (`ndc_right - ndc_left == 0`).
        let at_conv = [
            cam_pos[0] + forward[0] * conv_m + right_vec[0] * 0.7,
            cam_pos[1] + forward[1] * conv_m + right_vec[1] * 0.7,
            cam_pos[2] + forward[2] * conv_m + right_vec[2] * 0.7,
        ];
        let ndc_l_conv = project_world_ndc_x(&left, at_conv);
        let ndc_r_conv = project_world_ndc_x(&right, at_conv);
        assert!(
            (ndc_r_conv - ndc_l_conv).abs() < 1e-12,
            "expected zero parallax at convergence plane, got L={ndc_l_conv}, R={ndc_r_conv}"
        );

        // 2. Distant object (`z = 25.0 m > conv_m`): positive uncrossed disparity (`ndc_r > ndc_l`).
        let far_pt = [
            cam_pos[0] + forward[0] * 25.0,
            cam_pos[1] + forward[1] * 25.0,
            cam_pos[2] + forward[2] * 25.0,
        ];
        assert!(project_world_ndc_x(&right, far_pt) > project_world_ndc_x(&left, far_pt));

        // 3. Foreground object (`z = 1.0 m < conv_m`): negative crossed disparity (`ndc_r < ndc_l`).
        let near_pt = [
            cam_pos[0] + forward[0] * 1.0,
            cam_pos[1] + forward[1] * 1.0,
            cam_pos[2] + forward[2] * 1.0,
        ];
        assert!(project_world_ndc_x(&right, near_pt) < project_world_ndc_x(&left, near_pt));

        // 4. Float `g_mWorldToClip` (`+0x5b0`) matches `f32` projection of `at_conv`.
        let g_w2c_l = read_f32_array::<16>(&left, OFFSET_G_WORLD_TO_CLIP_F32);
        let g_w2c_r = read_f32_array::<16>(&right, OFFSET_G_WORLD_TO_CLIP_F32);
        let clip_f32_l = transform_row_4x4(
            [at_conv[0], at_conv[1], at_conv[2], 1.0],
            &g_w2c_l.map(f64::from),
        );
        let clip_f32_r = transform_row_4x4(
            [at_conv[0], at_conv[1], at_conv[2], 1.0],
            &g_w2c_r.map(f64::from),
        );
        assert!(((clip_f32_r[0] / clip_f32_r[3]) - (clip_f32_l[0] / clip_f32_l[3])).abs() < 1e-5);
    }

    #[test]
    fn aer_sbs_isolates_per_eye_prev_view_and_retains_3840x1080_halves() {
        let mut sm = StereoStateMachine::new(StereoConfig::default());
        let mono_stationary = sample_northlight_view(0.0, [0.0, 1.7, 0.0], 0.0);

        // Frame 0 (even -> Left eye):
        assert_eq!(sm.active_eye(), Some(Eye::Left));
        let mut cur0 = mono_stationary.clone();
        let mut prev0 = mono_stationary.clone();
        let backup0 = sm.on_render_world_internal(0x1000, &mut cur0, Some(&mut prev0));
        assert!(backup0.is_some());
        let left_frame0_x = read_f64_array::<3>(&cur0, OFFSET_VIEW_POINT_F64)[0];
        assert!((left_frame0_x - (-0.032)).abs() < 1e-12);
        let plan0 = sm.on_present(3840, 1080);
        assert_eq!(plan0.rendered_eye, Some(Eye::Left));
        assert_eq!(plan0.write_x_range, Some(0..1920));
        assert!(!plan0.pair_complete);

        // Frame 1 (odd -> Right eye): engine passes Frame 0 (Left eye!) in `prev1`, which `sm`
        // must replace with Right-eye state rather than letting Left->Right jump pollute TAA!
        assert_eq!(sm.active_eye(), Some(Eye::Right));
        let mut cur1 = mono_stationary.clone();
        let mut prev1 = cur0.clone(); // deliberately polluted with Left eye!
        let backup1 = sm
            .on_render_world_internal(0x1000, &mut cur1, Some(&mut prev1))
            .expect("caller prev1 backed up");
        let right_frame1_x = read_f64_array::<3>(&cur1, OFFSET_VIEW_POINT_F64)[0];
        let prev1_patched_x = read_f64_array::<3>(&prev1, OFFSET_VIEW_POINT_F64)[0];
        assert!((right_frame1_x - 0.032).abs() < 1e-12);
        assert!(
            (prev1_patched_x - 0.032).abs() < 1e-12,
            "prev_view on odd frame must hold Right eye (+0.032), not Left eye (-0.032)"
        );
        // Restore caller's buffer after renderWorldInternal completes:
        backup1.write_into(&mut prev1);
        assert!((read_f64_array::<3>(&prev1, OFFSET_VIEW_POINT_F64)[0] - (-0.032)).abs() < 1e-12);
        let plan1 = sm.on_present(3840, 1080);
        assert_eq!(plan1.rendered_eye, Some(Eye::Right));
        assert_eq!(plan1.write_x_range, Some(1920..3840));
        assert_eq!(plan1.retained_other_x_range, Some(0..1920));
        assert!(plan1.pair_complete);

        // Frame 2 (even -> Left eye): engine passes Frame 1 (Right eye!) in `prev2`; `sm` must
        // restore Frame 0's Left-eye snapshot so stationary world geometry has identity
        // `g_mPreviousViewToView` (`+0x6f0`) and `g_mClipToPreviousClipNoJitter` (`+0x770`)!
        assert_eq!(sm.active_eye(), Some(Eye::Left));
        let mut cur2 = mono_stationary.clone();
        let mut prev2 = cur1.clone(); // polluted with Right eye from Frame 1
        sm.on_render_world_internal(0x1000, &mut cur2, Some(&mut prev2));
        let prev2_patched_x = read_f64_array::<3>(&prev2, OFFSET_VIEW_POINT_F64)[0];
        assert!(
            (prev2_patched_x - (-0.032)).abs() < 1e-12,
            "Frame 2 Left eye must receive Frame 0 Left-eye prev_view (-0.032)"
        );
        let prev_v2v = read_f32_array::<16>(&cur2, OFFSET_G_PREV_VIEW_TO_VIEW_F32);
        let clip_to_prev_nj = read_f32_array::<16>(&cur2, OFFSET_G_CLIP_TO_PREV_CLIP_NO_JITTER_F32);
        for r in 0..4 {
            for c in 0..4 {
                let want = if r == c { 1.0f32 } else { 0.0f32 };
                assert!(
                    (prev_v2v[r * 4 + c] - want).abs() < 1e-5,
                    "stationary same-eye g_mPreviousViewToView[{r},{c}] = {}",
                    prev_v2v[r * 4 + c]
                );
                assert!(
                    (clip_to_prev_nj[r * 4 + c] - want).abs() < 1e-5,
                    "stationary same-eye g_mClipToPreviousClipNoJitter[{r},{c}] = {}",
                    clip_to_prev_nj[r * 4 + c]
                );
            }
        }

        // Verify RGBA8 3840x1080 Full-SBS canvas retention across even/odd eye updates.
        let mut canvas = vec![0u8; 8 * 2 * 4]; // miniature 8x2 Full-SBS frame (4x2 per eye)
        let left_img = vec![10u8; 4 * 2 * 4];
        let right_img = vec![240u8; 4 * 2 * 4];
        assert!(pack_eye_rgba8_into_sbs_canvas(
            Eye::Left,
            &left_img,
            4,
            2,
            &mut canvas,
            8
        ));
        assert!(pack_eye_rgba8_into_sbs_canvas(
            Eye::Right,
            &right_img,
            4,
            2,
            &mut canvas,
            8
        ));
        assert_eq!(&canvas[0..16], &[10u8; 16]); // row 0 left half [0..4)
        assert_eq!(&canvas[16..32], &[240u8; 16]); // row 0 right half [4..8)
    }

    #[test]
    fn hud_and_video_outside_render_world_internal_stay_unshifted_at_screen_depth() {
        let mut sm = StereoStateMachine::new(StereoConfig::default());
        let original = sample_northlight_view(0.1, [1.0, 2.0, 3.0], 0.0);
        let mut hud_view = original.clone();

        // Outside `renderWorldInternal` (Coherent Gameface HUD, Mind Place, Bink 2 FMV):
        assert!(!is_in_render_world_internal());
        assert!(!sm.on_view_to_clip_setter(&mut hud_view));
        assert!(!sm.on_view_transform_setter(0x2000, &mut hud_view));
        assert_eq!(
            hud_view, original,
            "2D HUD / FMV view must remain 100% unshifted"
        );

        // Inside `renderWorldInternal`: auxiliary perspective world view shifts, while an
        // orthographic shadow-cascade view is left untouched!
        {
            let _guard = enter_render_world_internal();
            assert!(is_in_render_world_internal());

            let mut world_aux = original.clone();
            assert!(sm.on_view_to_clip_setter(&mut world_aux));
            assert!(sm.on_view_transform_setter(0x3000, &mut world_aux));
            assert_ne!(world_aux, original);

            // Orthographic shadow cascade (`P[2,3] == 0.0, P[3,3] == 1.0`):
            let mut shadow_view = original.clone();
            let ortho: [f64; 16] = [
                0.05, 0.0, 0.0, 0.0, 0.0, 0.05, 0.0, 0.0, 0.0, 0.0, 0.01, 0.0, 0.0, 0.0, 0.0, 1.0,
            ];
            write_f64_array(&mut shadow_view, OFFSET_VIEW_TO_CLIP_F64, &ortho);
            let shadow_before = shadow_view.clone();
            assert!(!sm.on_view_to_clip_setter(&mut shadow_view));
            assert!(!sm.on_view_transform_setter(0x4000, &mut shadow_view));
            assert_eq!(shadow_view, shadow_before);
        }
        assert!(!is_in_render_world_internal());
    }
}
