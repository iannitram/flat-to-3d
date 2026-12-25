// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) stereo camera shift, asymmetric convergence
// frustum shear, per-eye temporal history cache, and D2 F8/F9 state machine (#445, SPEC M37,
// rulings 44, 64, 66, 71, 78).

#pragma once

#include <cmath>
#include <cstdint>

#include "ds2sbs/decima_types.hpp"

namespace ds2sbs::stereo {

/// Eye index inside a stereo pair (`0` = left eye `[0..1920)`, `1` = right eye `[1920..3840)`).
enum class Eye : std::uint8_t {
    Left = 0,
    Right = 1,
};

// Stereo is always two real views per engine frame (`stereo_mode=dual`, `>= 30` real fps).
// Alternate-eye rendering is never used (ruling 78), so there is no submission-mode switch.

/// Interactive D2 debug & runtime camera mode toggled by `VK_F8` and `VK_F9`:
/// - `LeftShiftOnly` (`-1`): single view shifted `-0.5 * IPD` (`D2` left-eye verification)
/// - `FlatCenter` (`0`): unshifted flat center camera (`D2` baseline comparison)
/// - `RightShiftOnly` (`+1`): single view shifted `+0.5 * IPD` (`D2` right-eye verification)
/// - `StereoSbs` (`2`): `3840x1080` Full-SBS stereo (two real views per frame)
enum class DebugViewMode : std::int8_t {
    LeftShiftOnly = -1,
    FlatCenter = 0,
    RightShiftOnly = 1,
    StereoSbs = 2,
};

/// Stereo parameters loaded from `flat3d-decima.ini`.
struct StereoParams {
    float ipd_mm = 64.0f;
    float convergence_m = 3.0f;
    std::uint32_t sbs_width = 3840;
    std::uint32_t sbs_height = 1080;
    std::uint32_t eye_width = 1920;
    std::uint32_t eye_height = 1080;
    bool disable_motion_blur = true;
    bool disable_chromatic_aberration = true;
    bool disable_vsync = true;
    /// `stereo_mode=dual`: the game draws two real views side by side in one frame (#446).
    bool two_views = true;
    /// `ds2_aa_off` (default 1). Two views always force anti-aliasing off and DRS off; a 0 here
    /// is overridden and logged until each eye has its own temporal history.
    bool aa_off = true;
    /// Fixed per-eye internal render scale when DRS is forced off (`[0.50, 1.00]`, default `0.60`
    /// so two real views sustain `>= 30` real fps at `3840x1080` Full-SBS per Ruling 66).
    float render_scale = 0.60f;

    [[nodiscard]] constexpr float ipd_metres() const noexcept { return ipd_mm * 0.001f; }
};

/// Runtime state machine managing `VK_F8` (`-IPD -> 0 -> +IPD` cycle), `VK_F9` (Full-SBS stereo
/// toggle), a frame counter for logging, and independent per-eye `prev_world_to_projected[2]`
/// matrices so TAA / PICO temporal upscalers never cross-contaminate left and right eye history.
class StereoCameraRig {
public:
    explicit StereoCameraRig(StereoParams params = {}) noexcept : params_(params) {}

    void SetParams(const StereoParams& params) noexcept { params_ = params; }
    [[nodiscard]] const StereoParams& Params() const noexcept { return params_; }

    [[nodiscard]] DebugViewMode Mode() const noexcept { return mode_; }
    void SetMode(DebugViewMode mode) noexcept { mode_ = mode; }

    /// `VK_F8`: toggles between `StereoSbs` (`2`) and `FlatCenter` (`0`) (`#553`, ruling 80).
    DebugViewMode ToggleF8StereoSbs() noexcept {
        if (mode_ == DebugViewMode::StereoSbs) {
            mode_ = DebugViewMode::FlatCenter;
        } else {
            mode_ = DebugViewMode::StereoSbs;
        }
        return mode_;
    }

    /// `VK_F9`: cycles `-0.5 * IPD` -> `0` (flat center) -> `+0.5 * IPD` for `D2` (`#445`).
    DebugViewMode CycleF9DebugShift() noexcept {
        switch (mode_) {
            case DebugViewMode::LeftShiftOnly:
                mode_ = DebugViewMode::FlatCenter;
                break;
            case DebugViewMode::FlatCenter:
                mode_ = DebugViewMode::RightShiftOnly;
                break;
            case DebugViewMode::RightShiftOnly:
            case DebugViewMode::StereoSbs:
                mode_ = DebugViewMode::LeftShiftOnly;
                break;
        }
        return mode_;
    }

    /// Advances the frame counter (used for logging only).
    void AdvanceFrame() noexcept { ++frame_index_; }

    [[nodiscard]] std::uint64_t FrameIndex() const noexcept { return frame_index_; }

    /// Returns the signed eye sign (`-1.0f` for left eye, `+1.0f` for right eye, `0.0f` for flat).
    [[nodiscard]] float EyeSign(Eye active_eye) const noexcept {
        switch (mode_) {
            case DebugViewMode::LeftShiftOnly:
                return -1.0f;
            case DebugViewMode::FlatCenter:
                return 0.0f;
            case DebugViewMode::RightShiftOnly:
                return +1.0f;
            case DebugViewMode::StereoSbs:
                return active_eye == Eye::Left ? -1.0f : +1.0f;
        }
        return 0.0f;
    }

    /// Applies lateral `±0.5 * ipd_m` translation along `WorldTransform.Orientation.Col0`
    /// (camera right basis vector) plus asymmetric frustum convergence shift (`Left`/`Right` at
    /// `+0x50`/`+0x54` and `CameraToProjected.m[2][0]` shear) to a live `decima::CameraState`.
    ///
    /// Orthogonal cameras (`ProjectionMode == Orthogonal`, e.g. 2D UI or shadow cascades) are left
    /// untouched so HUD and orthographic passes stay at `~0 px` disparity.
    void ApplyToCameraState(decima::CameraState& state, Eye active_eye) noexcept {
        if (state.frustum_info.projection_mode != decima::EProjectionMode::Perspective) {
            return;
        }
        const float sign = EyeSign(active_eye);
        if (sign == 0.0f) {
            return;
        }

        const float half_ipd = 0.5f * params_.ipd_metres();
        const float lateral_m = sign * half_ipd;  // -0.5*IPD for Left, +0.5*IPD for Right

        // 1. World-space camera translation along camera right basis vector (`Orientation.col0`).
        const decima::Vec3Pack right = state.frustum_info.world_transform.orientation.col0;
        const double rx = static_cast<double>(right.x);
        const double ry = static_cast<double>(right.y);
        const double rz = static_cast<double>(right.z);
        const double norm_sq = rx * rx + ry * ry + rz * rz;
        if (norm_sq > 1e-8) {
            const double inv_norm = 1.0 / std::sqrt(norm_sq);
            const double dx = static_cast<double>(lateral_m) * (rx * inv_norm);
            const double dy = static_cast<double>(lateral_m) * (ry * inv_norm);
            const double dz = static_cast<double>(lateral_m) * (rz * inv_norm);
            state.frustum_info.world_transform.position.x += dx;
            state.frustum_info.world_transform.position.y += dy;
            state.frustum_info.world_transform.position.z += dz;

            // Keep `WorldToCamera` origin consistent with the shifted world camera origin.
            state.world_to_camera.position.x -= dx;
            state.world_to_camera.position.y -= dy;
            state.world_to_camera.position.z -= dz;
        }

        // 2. Asymmetric frustum tangent shift for zero-parallax convergence at `convergence_m`.
        // Left eye (`sign = -1`) shifts frustum right (`+frustum_shift`), right eye (`sign = +1`)
        // shifts frustum left (`-frustum_shift`) so objects at `z == convergence_m` project to the
        // same NDC X coordinate in both halves.
        const float conv = params_.convergence_m >= 0.5f ? params_.convergence_m : 3.0f;
        const float near_d = state.frustum_info.near_plane > 1e-4f
                                 ? state.frustum_info.near_plane
                                 : 0.1f;
        const float near_plane_shift = (-sign) * (half_ipd * near_d / conv);
        state.frustum_info.left += near_plane_shift;
        state.frustum_info.right += near_plane_shift;

        // Column-major perspective projection shear (`CameraToProjected.col2.x` == `m[2][0]`):
        // `x_clip = m[0][0] * x_cam + m[2][0] * z_cam`.
        const float proj_xscale = state.camera_to_projected.m[0][0];
        const float ndc_convergence_shear = (-sign) * (half_ipd / conv) * std::fabs(proj_xscale);
        state.camera_to_projected.m[2][0] += ndc_convergence_shear;

        // 3. Recompute `WorldToProjected` translation / frustum offset along camera right axis and
        // update this eye's dedicated temporal history slot (`prev_world_to_projected[eye]`).
        for (int row = 0; row < 4; ++row) {
            // Shifting camera by `+lateral_m * Right` shifts camera-space X of world points by
            // `-lateral_m`, adding `-lateral_m * col0 + z * ndc_convergence_shear` in clip X.
            state.world_to_projected.m[3][row] -=
                lateral_m * state.camera_to_projected.m[0][row];
        }
        state.world_to_projected.m[2][0] += ndc_convergence_shear;

        const std::size_t idx = active_eye == Eye::Left ? 0U : 1U;
        prev_world_to_projected_[idx] = current_world_to_projected_[idx];
        current_world_to_projected_[idx] = state.world_to_projected;
        has_history_[idx] = true;
    }

    [[nodiscard]] bool HasEyeHistory(Eye eye) const noexcept {
        return has_history_[eye == Eye::Left ? 0U : 1U];
    }

    [[nodiscard]] const decima::Mat44& PreviousWorldToProjected(Eye eye) const noexcept {
        const std::size_t idx = eye == Eye::Left ? 0U : 1U;
        return has_history_[idx] ? prev_world_to_projected_[idx]
                                 : current_world_to_projected_[idx];
    }

private:
    StereoParams params_{};
    DebugViewMode mode_ = DebugViewMode::StereoSbs;
    std::uint64_t frame_index_ = 0;
    decima::Mat44 current_world_to_projected_[2]{};
    decima::Mat44 prev_world_to_projected_[2]{};
    bool has_history_[2]{false, false};
};

[[nodiscard]] constexpr const char* DebugViewModeName(DebugViewMode mode) noexcept {
    switch (mode) {
        case DebugViewMode::LeftShiftOnly:
            return "left (-0.5*IPD)";
        case DebugViewMode::FlatCenter:
            return "flat (center)";
        case DebugViewMode::RightShiftOnly:
            return "right (+0.5*IPD)";
        case DebugViewMode::StereoSbs:
            return "stereo-sbs (3840x1080)";
    }
    return "unknown";
}

}  // namespace ds2sbs::stereo
