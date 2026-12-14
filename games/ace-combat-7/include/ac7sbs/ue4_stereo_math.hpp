// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — ACE COMBAT 7: SKIES UNKNOWN (`steam:502500`, Unreal Engine 4.18, DX11)
// Clean-room header-only C++20 UE 4.18 stereo viewport, camera right-axis offset, and reversed-Z
// asymmetric converged projection matrix math (#41, rulings 64, 67, 70).
//
// Portable across Windows x64 (`clang-cl`) and Linux host C++20 unit tests (`g++`/`clang++`).
// Zero external VR runtime headers or non-free peer code.

#pragma once

#include <algorithm>
#include <cmath>
#include <cstdint>

namespace ac7sbs::math {

inline constexpr float kPi = 3.14159265358979323846f;
inline constexpr float kDegToRad = kPi / 180.0f;

/// UE 4.18 `EStereoscopicPass` values passed in `edx` / `r8d` to `IStereoRendering` slots.
enum class EStereoscopicPass : std::int32_t {
    Full = 0,
    LeftEye = 1,
    RightEye = 2,
};

/// UE 4.18 3D world-space vector (`+X` Forward, `+Y` Right, `+Z` Up; Unreal Units, typically cm).
struct FVector {
    float x = 0.0f;
    float y = 0.0f;
    float z = 0.0f;
};
static_assert(sizeof(FVector) == 12, "UE4 FVector must be 12 bytes");

/// UE 4.18 Euler rotation in degrees (`Pitch` around +Y, `Yaw` around +Z, `Roll` around +X).
struct FRotator {
    float pitch = 0.0f;
    float yaw = 0.0f;
    float roll = 0.0f;
};
static_assert(sizeof(FRotator) == 12, "UE4 FRotator must be 12 bytes");

/// UE 4.18 16-byte-aligned `4x4` row-major projection matrix (`v_clip = v_view * M`).
struct alignas(16) FMatrix {
    float m[4][4]{};
};
static_assert(sizeof(FMatrix) == 64, "UE4 FMatrix must be 64 bytes");

/// Runtime stereo tuning parameters loaded from `flat3d-ac7.ini` and hot-adjustable via `F8`/`F9`.
struct StereoTuning {
    /// Physical interpupillary distance in millimetres (`40.0..=85.0`, default `64.0`).
    float ipd_mm = 64.0f;
    /// Zero-parallax convergence plane distance in game-world metres (`1.0..=500.0`, default `10.0`).
    float convergence_m = 10.0f;
    /// Baseline multiplier enlarging perceived depth at flight distances (`0.5..=20.0`, default `4.0`).
    float world_scale = 4.0f;
    /// Horizontal per-eye field of view in degrees (`60.0..=120.0`, default `90.0`).
    float fov_deg = 90.0f;
    /// Near clipping plane in Unreal Units (`GNearClippingPlane`, default `10.0` UU = `0.10 m`).
    float near_z_uu = 10.0f;
    /// Full-SBS window dimensions (`3840x1080` on Xreal One Pro 3D mode).
    std::uint32_t sbs_width = 3840;
    std::uint32_t sbs_height = 1080;
    /// Per-eye viewport dimensions (`1920x1080`, `16:9` per eye).
    std::uint32_t eye_width = 1920;
    std::uint32_t eye_height = 1080;
};

/// Computes the exact camera local Right (`+Y`) unit vector in UE4 left-handed Z-up world space
/// from `FRotator(Pitch, Yaw, Roll)` in degrees (`FRotationMatrix::GetScaledAxis(EAxis::Y)`):
///
///   Right = (sr*sp*cy - cr*sy, sr*sp*sy + cr*cy, -sr*cp)
///
/// Always unit-length and orthogonal to Forward `(cp*cy, cp*sy, sp)`, including during 90-degree
/// banked canyon turns (`Roll = ±90`) and vertical loops (`Pitch = ±90`).
[[nodiscard]] inline FVector CameraRightVector(const FRotator& rot) noexcept {
    const float p = rot.pitch * kDegToRad;
    const float y = rot.yaw * kDegToRad;
    const float r = rot.roll * kDegToRad;

    const float sp = std::sin(p);
    const float cp = std::cos(p);
    const float sy = std::sin(y);
    const float cy = std::cos(y);
    const float sr = std::sin(r);
    const float cr = std::cos(r);

    return FVector{
        sr * sp * cy - cr * sy,
        sr * sp * sy + cr * cy,
        -sr * cp,
    };
}

/// Returns `-1.0f` for `LeftEye` (`1`), `+1.0f` for `RightEye` (`2`), and `0.0f` otherwise.
[[nodiscard]] constexpr float EyeSign(bool stereo_enabled, std::int32_t pass) noexcept {
    if (!stereo_enabled) {
        return 0.0f;
    }
    if (pass == static_cast<std::int32_t>(EStereoscopicPass::LeftEye)) {
        return -1.0f;
    }
    if (pass == static_cast<std::int32_t>(EStereoscopicPass::RightEye)) {
        return 1.0f;
    }
    return 0.0f;
}

/// Implements `IStereoRendering::AdjustViewRect` (`vtbl + 0x18`, slot 3).
/// Splits a `3840x1080` borderless window into Left `[X=0, SizeX=1920, SizeY=1080]` (`Pass == 1`)
/// and Right `[X=1920, SizeX=1920, SizeY=1080]` (`Pass == 2`) directly inside UE4's DX11 frame.
inline void AdjustViewRectForPass(bool stereo_enabled,
                                  std::int32_t pass,
                                  std::int32_t& x,
                                  std::int32_t& /*y*/,
                                  std::uint32_t& size_x,
                                  std::uint32_t& /*size_y*/) noexcept {
    if (!stereo_enabled || size_x < 2U) {
        return;
    }
    if (pass == static_cast<std::int32_t>(EStereoscopicPass::LeftEye)) {
        size_x /= 2U;
    } else if (pass == static_cast<std::int32_t>(EStereoscopicPass::RightEye)) {
        const std::uint32_t half_width = size_x / 2U;
        x += static_cast<std::int32_t>(half_width);
        size_x = half_width;
    }
}

/// Implements `IStereoRendering::CalculateStereoViewOffset` (`vtbl + 0x28`, slot 5).
/// Translates `view_location` laterally along `CameraRightVector(view_rotation)` by
/// `±0.5f * ipd_m * WorldToMeters * world_scale` while leaving `view_rotation` completely
/// untouched (identity head pose / decoupled pitch off, Ruling 67).
inline void CalculateStereoViewOffsetForPass(bool stereo_enabled,
                                             std::int32_t pass,
                                             FRotator& view_rotation,
                                             float world_to_meters,
                                             FVector& view_location,
                                             const StereoTuning& tuning) noexcept {
    const float sign = EyeSign(stereo_enabled, pass);
    if (sign == 0.0f) {
        return;
    }

    const float wtm = (std::isfinite(world_to_meters) && world_to_meters > 0.0f)
                          ? world_to_meters
                          : 100.0f;
    const float ipd_m = std::clamp(tuning.ipd_mm, 40.0f, 85.0f) * 0.001f;
    const float scale = std::clamp(tuning.world_scale, 0.5f, 20.0f);
    const float offset_uu = sign * 0.5f * ipd_m * wtm * scale;

    const FVector right = CameraRightVector(view_rotation);
    view_location.x += right.x * offset_uu;
    view_location.y += right.y * offset_uu;
    view_location.z += right.z * offset_uu;
}

/// Implements `IStereoRendering::GetStereoProjectionMatrix` (`vtbl + 0x38`, slot 7).
/// Builds UE 4.18's reversed-Z infinite-far-plane asymmetric converged `FMatrix`:
/// - `M[0][0] = 1 / tan(HalfXFOV)`
/// - `M[1][1] = (eye_width / eye_height) / tan(HalfXFOV)` (`16:9` per eye, zero horizontal stretch)
/// - `M[2][0] = -frustum_shift` (`LeftEye`), `+frustum_shift` (`RightEye`), so a centered world
///   point at `Vz = convergence_m * WorldToMeters` has zero pixel disparity across both eyes, far
///   sky/clouds (`Vz > convergence_m`) have positive uncrossed parallax behind the screen plane,
///   and near effects (`Vz < convergence_m`) have negative crossed parallax in front of the screen.
/// - `M[2][2] = 0.0f`, `M[2][3] = 1.0f`, `M[3][2] = NearZ`, `M[3][3] = 0.0f` (reversed-Z: `NearZ`
///   maps to `NDC.z = 1.0`, `Vz -> +inf` maps to `NDC.z = 0.0`).
[[nodiscard]] inline FMatrix BuildStereoProjectionMatrix(bool stereo_enabled,
                                                         std::int32_t pass,
                                                         const StereoTuning& tuning) noexcept {
    FMatrix out{};
    const float clamped_fov = std::clamp(tuning.fov_deg, 60.0f, 120.0f);
    const float half_fov_rad = 0.5f * clamped_fov * kDegToRad;
    const float tan_half_fov = std::max(std::tan(half_fov_rad), 1.0e-4f);
    const float x_scale = 1.0f / tan_half_fov;

    const float eye_w = tuning.eye_width > 0U ? static_cast<float>(tuning.eye_width) : 1920.0f;
    const float eye_h = tuning.eye_height > 0U ? static_cast<float>(tuning.eye_height) : 1080.0f;
    const float aspect = eye_w / eye_h;
    const float y_scale = x_scale * aspect;

    const float sign = EyeSign(stereo_enabled, pass);
    const float ipd_m = std::clamp(tuning.ipd_mm, 40.0f, 85.0f) * 0.001f;
    const float scale = std::clamp(tuning.world_scale, 0.5f, 20.0f);
    const float conv_m = std::clamp(tuning.convergence_m, 1.0f, 500.0f);
    const float frustum_shift = (0.5f * ipd_m * scale / conv_m) * x_scale;
    const float near_z = (std::isfinite(tuning.near_z_uu) && tuning.near_z_uu > 0.1f)
                             ? tuning.near_z_uu
                             : 10.0f;

    out.m[0][0] = x_scale;
    out.m[1][1] = y_scale;
    // LeftEye (sign == -1): Vx_left = +half_sep > 0 -> M[2][0] = -frustum_shift < 0.
    // RightEye (sign == +1): Vx_right = -half_sep < 0 -> M[2][0] = +frustum_shift > 0.
    out.m[2][0] = sign * frustum_shift;
    out.m[2][2] = 0.0f;
    out.m[2][3] = 1.0f;
    out.m[3][2] = near_z;
    out.m[3][3] = 0.0f;
    return out;
}

/// Projects a centered-camera view-space point `(world_right_m, 0, depth_m)` through eye `pass`
/// into normalized horizontal eye viewport coordinate `u in [0, 1]` (for host math tests).
[[nodiscard]] inline float ProjectEyeHorizontalU(std::int32_t pass,
                                                 float world_right_m,
                                                 float depth_m,
                                                 const StereoTuning& tuning) noexcept {
    const FMatrix proj = BuildStereoProjectionMatrix(true, pass, tuning);
    const float sign = EyeSign(true, pass);
    const float ipd_m = std::clamp(tuning.ipd_mm, 40.0f, 85.0f) * 0.001f;
    const float scale = std::clamp(tuning.world_scale, 0.5f, 20.0f);
    const float eye_right_m = sign * 0.5f * ipd_m * scale;

    const float vx = world_right_m - eye_right_m;
    const float vz = std::max(depth_m, 1.0e-4f);
    const float clip_x = vx * proj.m[0][0] + vz * proj.m[2][0];
    const float clip_w = vz * proj.m[2][3];
    const float ndc_x = clip_x / clip_w;
    return 0.5f * (ndc_x + 1.0f);
}

/// Cycles `world_scale` through the four flight baseline presets (`1x -> 2x -> 4x -> 8x -> 1x`)
/// when the player presses `VK_F9`.
[[nodiscard]] constexpr float CycleWorldScalePreset(float current) noexcept {
    if (current < 1.5f) return 2.0f;
    if (current < 3.0f) return 4.0f;
    if (current < 6.0f) return 8.0f;
    return 1.0f;
}

}  // namespace ac7sbs::math
