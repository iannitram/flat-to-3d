/**
 * @file stereo_math.hpp
 * @brief Pure C++20 fixed-screen converged stereo math, Halton(2,3) sub-pixel TAA jitter,
 *        and per-eye bloom/flare descriptor field gates for Marvel's Spider-Man 2.
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Provenance & Credits:
 * - howesjamie5-code/SM2VR @ f5f99d102224ce16fe8d6cd281f20b3aed3a965d (GPL-3.0),
 *   ported from IlyaMez/SpidyVR by Ilya Mezerowsky:
 *   ViewSettings (0x38 bytes), Descriptor (0x440 bytes), and converged fixed-screen
 *   stereo placement (`native_eyes::stereoEyes`).
 * - lecutis7of9/HEROVR @ 5d0fc4f78cc604095073ad359789a22977a298e9 (v0.0.83, GPL-3.0,
 *   Agent Mulder / lecutis7of9):
 *   Zero-RVA 16-step Halton(2,3) sub-pixel lens jitter (`eye_taa.hpp`) and per-eye
 *   view-descriptor bloom/flare zeroing field table (`view_gates.hpp`).
 */

#pragma once

#include <algorithm>
#include <array>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>

namespace sm2sbs {

/** @brief 3D Cartesian vector in engine world units (metres). */
struct Vec3 {
    float x{};
    float y{};
    float z{};

    constexpr Vec3 operator+(Vec3 b) const noexcept { return {x + b.x, y + b.y, z + b.z}; }
    constexpr Vec3 operator-(Vec3 b) const noexcept { return {x - b.x, y - b.y, z - b.z}; }
    constexpr Vec3 operator*(float s) const noexcept { return {x * s, y * s, z * s}; }
};

/** @brief Dot product of two 3D vectors. */
constexpr float dot(Vec3 a, Vec3 b) noexcept {
    return a.x * b.x + a.y * b.y + a.z * b.z;
}

/** @brief Cross product of two 3D vectors. */
constexpr Vec3 cross(Vec3 a, Vec3 b) noexcept {
    return {
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    };
}

/** @brief Euclidean length of a 3D vector. */
inline float length(Vec3 v) noexcept {
    return std::sqrt(dot(v, v));
}

/** @brief Row-major 4x4 transform matrix; engine pose rows are right, down, forward, position. */
using Mat4 = std::array<float, 16>;

/**
 * @brief Validates that a 4x4 native camera pose is finite and orthonormal.
 * @param m Candidate 4x4 pose read from the primary ViewContext descriptor.
 */
inline bool valid_pose(const Mat4& m) noexcept {
    for (float f : m) {
        if (!std::isfinite(f) || std::abs(f) > 1.0e6f) {
            return false;
        }
    }
    const Vec3 x{m[0], m[1], m[2]};
    const Vec3 y{m[4], m[5], m[6]};
    const Vec3 z{m[8], m[9], m[10]};
    return std::abs(length(x) - 1.0f) < 0.01f &&
           std::abs(length(y) - 1.0f) < 0.01f &&
           std::abs(length(z) - 1.0f) < 0.01f &&
           std::abs(dot(x, y)) < 0.01f &&
           std::abs(dot(y, z)) < 0.01f &&
           std::abs(dot(x, z)) < 0.01f &&
           dot(cross(x, y), z) > 0.99f &&
           (std::abs(m[3]) + std::abs(m[7]) + std::abs(m[11])) < 0.01f &&
           std::abs(m[15] - 1.0f) < 0.01f;
}

/**
 * @brief Native Insomniac camera lens/pose descriptor (`0x440` bytes) consumed by
 *        `view_descriptor_submit`, `lens_ctor_12`, and `pose_setter`.
 */
struct Descriptor {
    float values[272]{};

    Mat4 pose() const noexcept {
        Mat4 result{};
        std::memcpy(result.data(), values, 64);
        return result;
    }

    float near_z() const noexcept { return values[0x3f8 / 4]; }
    float far_z() const noexcept { return values[0x3fc / 4]; }
    float left_tan() const noexcept { return values[0x400 / 4]; }
    float right_tan() const noexcept { return values[0x404 / 4]; }
    float top_tan() const noexcept { return values[0x408 / 4]; }
    float bottom_tan() const noexcept { return values[0x40c / 4]; }
    float jitter_x() const noexcept { return values[0x428 / 4]; }
    float jitter_y() const noexcept { return values[0x42c / 4]; }
};
static_assert(sizeof(Descriptor) == 0x440, "Spider-Man 2 view Descriptor must be 0x440 bytes");

/** @brief Validates a primary view descriptor before cloning it into left/right off-screen eyes. */
inline bool valid_descriptor(const Descriptor& d) noexcept {
    if (!valid_pose(d.pose()) || !std::isfinite(d.near_z()) || !std::isfinite(d.far_z()) ||
        d.near_z() <= 0.0f || d.far_z() <= d.near_z() || d.far_z() > 1.0e6f) {
        return false;
    }
    for (int i = 0x400 / 4; i <= 0x40c / 4; ++i) {
        if (!std::isfinite(d.values[i]) || std::abs(d.values[i]) > 100.0f) {
            return false;
        }
    }
    return d.left_tan() < d.right_tan() && d.top_tan() < d.bottom_tan();
}

/**
 * @brief Spider-Man 2 `0x38`-byte off-screen view creation block passed to `create_offscreen_view`.
 *
 * Unlike Remastered/Miles Morales (positional arguments), Spider-Man 2 expects a contiguous
 * `0x38`-byte structure with `width` at `+0x14`, `owner` at `+0x20`, and `kind = 2` at `+0x2c`.
 */
struct ViewSettings {
    const char* name{};
    float near_z{0.1f};
    float far_z{10000.0f};
    float fov_deg{90.0f};
    uint32_t width{1920};
    uint32_t height{1080};
    uint32_t flags{28};
    void* owner{nullptr};
    uint8_t first{0};
    uint8_t second{1};
    uint16_t pad0{0};
    uint32_t kind{2};
    int32_t index{-1};
    uint32_t pad1{0};
};
static_assert(sizeof(ViewSettings) == 0x38, "ViewSettings must be 0x38 bytes");
static_assert(offsetof(ViewSettings, width) == 0x14, "ViewSettings::width must be at +0x14");
static_assert(offsetof(ViewSettings, owner) == 0x20, "ViewSettings::owner must be at +0x20");
static_assert(offsetof(ViewSettings, kind) == 0x2c, "ViewSettings::kind must be at +0x2c");

/** @brief Frustum tangent bounds (`+y` points down in the Insomniac descriptor layout). */
struct FrustumBounds {
    float left{-1.0f};
    float right{1.0f};
    float top{-0.5625f};
    float bottom{0.5625f};
};

/**
 * @brief Fixed-screen converged stereo configuration (rulings 69 & 70: identity head rotation,
 *        no head tracking, screen-anchored stereo on Xreal One Pro 3840x1080 Full-SBS).
 */
struct StereoParams {
    float ipd_m{0.064f};          /**< Interpupillary camera separation in metres (default 64 mm). */
    float convergence_m{2.50f};   /**< Zero-parallax screen convergence distance in metres. */
};

/** @brief Per-eye world pose and asymmetric frustum tangents for one rendered frame. */
struct EyeFrustum {
    Mat4 pose{};
    FrustumBounds bounds{};
    float lateral_offset_m{};
    float frustum_shift_tan{};
};

/** @brief Paired left/right converged eye placement for a single game camera frame. */
struct StereoEyePair {
    EyeFrustum eyes[2]{};
    float separation_m{};
    float shift_tan{};
    float convergence_m{};
};

/**
 * @brief Computes converged left (`index = 0`) and right (`index = 1`) eye poses and asymmetric
 *        horizontal frustum tangents from the game's mono camera pose and frustum bounds.
 *
 * Camera orientation is preserved identically (identity head rotation, zero head tracking):
 * - Left camera shifts `-0.5 * ipd_m` along the camera's right basis vector (`pose[0..2]`),
 *   and its frustum `[left, right]` tangents shift by `+(0.5 * ipd_m) / convergence_m`.
 * - Right camera shifts `+0.5 * ipd_m` along the camera's right basis vector (`pose[0..2]`),
 *   and its frustum `[left, right]` tangents shift by `-(0.5 * ipd_m) / convergence_m`.
 *
 * A world point at depth `z = convergence_m` on the optical axis projects to exact zero horizontal
 * pixel disparity across the two `1920x1080` eye views, while distant city geometry (`z > convergence_m`)
 * exhibits clean positive uncrossed parallax behind the Xreal One Pro screen plane.
 */
inline StereoEyePair compute_converged_eyes(
    const Mat4& base_pose,
    const FrustumBounds& base_bounds,
    const StereoParams& params) noexcept {
    const float ipd = std::clamp(params.ipd_m, 0.040f, 0.085f);
    const float conv = std::clamp(params.convergence_m, 0.50f, 20.0f);
    const float half_sep = 0.5f * ipd;
    const float shift = half_sep / conv;

    StereoEyePair out{};
    out.separation_m = ipd;
    out.shift_tan = shift;
    out.convergence_m = conv;

    for (unsigned idx = 0; idx < 2; ++idx) {
        const float side = (idx == 0) ? -half_sep : +half_sep;
        const float tan_shift = (idx == 0) ? +shift : -shift;
        EyeFrustum& eye = out.eyes[idx];
        eye.pose = base_pose;
        // Identity head rotation: basis rows [0..11] stay untouched; translate along camera right.
        eye.pose[12] += base_pose[0] * side;
        eye.pose[13] += base_pose[1] * side;
        eye.pose[14] += base_pose[2] * side;
        eye.bounds = {
            base_bounds.left + tan_shift,
            base_bounds.right + tan_shift,
            base_bounds.top,
            base_bounds.bottom,
        };
        eye.lateral_offset_m = side;
        eye.frustum_shift_tan = tan_shift;
    }
    return out;
}

/**
 * @brief Projects a camera-space point `(x_m, y_m, z_m)` (`z_m > 0` forward) into normalized
 *        horizontal screen coordinates `u in [0, 1]` for a given eye frustum (`0 = left edge`,
 *        `0.5 = center`, `1 = right edge`).
 */
inline float project_eye_u(const EyeFrustum& eye, float world_x_m, float world_z_m) noexcept {
    const float cam_x = world_x_m - eye.lateral_offset_m;
    const float x_tan = cam_x / world_z_m;
    return (x_tan - eye.bounds.left) / (eye.bounds.right - eye.bounds.left);
}

/**
 * @brief Zero-RVA 16-step Halton(2,3) temporal anti-aliasing helpers (HEROVR v0.0.83 `eye_taa.hpp`).
 */
namespace halton_taa {

inline constexpr uint32_t kSteps = 16;
inline constexpr uint32_t kHistoryBlendPercent = 88;
inline constexpr float kClampGive = 0.25f;

/** @brief Radical inverse of 1-based `index` in `base`. */
inline float radical_inverse(uint32_t index, uint32_t base) noexcept {
    float f = 1.0f;
    float r = 0.0f;
    while (index > 0) {
        f /= static_cast<float>(base);
        r += f * static_cast<float>(index % base);
        index /= base;
    }
    return r;
}

/** @brief Sub-pixel jitter offset `(jx, jy)` in `[-0.5, +0.5]` pixels for `frame_index`. */
inline void pixel_jitter(uint64_t frame_index, float& jx, float& jy) noexcept {
    const uint32_t idx = static_cast<uint32_t>(frame_index % kSteps) + 1u;
    jx = radical_inverse(idx, 2u) - 0.5f;
    jy = radical_inverse(idx, 3u) - 0.5f;
}

/** @brief Converts pixel jitter `(jx, jy)` into frustum tangent offsets `(dx_tan, dy_tan)`. */
inline void tangent_jitter(
    const FrustumBounds& b,
    uint32_t width,
    uint32_t height,
    uint64_t frame_index,
    float& dx_tan,
    float& dy_tan) noexcept {
    dx_tan = 0.0f;
    dy_tan = 0.0f;
    if (width == 0 || height == 0) {
        return;
    }
    float jx = 0.0f;
    float jy = 0.0f;
    pixel_jitter(frame_index, jx, jy);
    dx_tan = jx * (b.right - b.left) / static_cast<float>(width);
    dy_tan = jy * (b.bottom - b.top) / static_cast<float>(height);
}

} // namespace halton_taa

/**
 * @brief Zero-RVA view-settings bloom / lens-flare suppression offsets (HEROVR v0.0.83 `view_gates.hpp`).
 *
 * Off-screen eye views otherwise inherit mono-camera lens dirt, flares, and vignette fields that
 * diverge across left and right halves. Zeroing these engine-optional byte spans per eye keeps
 * stereo illumination clean without touching any unverified code RVAs.
 */
namespace bloom_gates {

struct FieldSpan {
    uint16_t offset;
    uint8_t bytes;
};

inline constexpr std::array<FieldSpan, 11> kSuppressSpans = {{
    {0x2b8, 4}, {0x2c4, 4}, {0x2cc, 4}, {0x2fc, 4},
    {0x328, 4}, {0x34c, 4}, {0x358, 8},
    {0x1e0, 4}, {0x1f0, 8}, {0x2d4, 4}, {0x2dc, 4},
}};

/** @brief Zeroes mono-lens flare/bloom fields inside a mutable `0x440`-byte view settings block. */
inline void suppress_mono_lens_fx(void* settings_block, size_t block_bytes) noexcept {
    if (!settings_block) {
        return;
    }
    auto* base = static_cast<uint8_t*>(settings_block);
    for (const auto& span : kSuppressSpans) {
        if (static_cast<size_t>(span.offset) + span.bytes <= block_bytes) {
            std::memset(base + span.offset, 0, span.bytes);
        }
    }
}

} // namespace bloom_gates

} // namespace sm2sbs
