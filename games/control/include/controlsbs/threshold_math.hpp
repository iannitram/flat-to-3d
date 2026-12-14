// SPDX-License-Identifier: GPL-3.0-only AND MIT
// Flat to 3D — Control (`steam:870780`, Remedy Northlight, Direct3D 12) pure C++20 viewport,
// scissor, `+1920 px` CoherentUIGT HUD draw replay, `3840x1080` -> `1920x1080` borderless window
// aspect spoof, `x mod 1920` mouse remap, `history_mask = 63` temporal state, and INI parser (#451).
//
// Derived from `AndrewGaspar/threshold` @ `4eb9c5b022dad251869c64a4b90aef1ba4e1ebac`
// (`third_party/threshold-sbs/{gpu.cpp,eyestate.cpp,window.cpp}`):
//   MIT License — Copyright (c) 2026 Andrew Gaspar
//   Permission is hereby granted, free of charge, to any person obtaining a copy of this software
//   and associated documentation files (the "Software"), to deal in the Software without
//   restriction, subject to the MIT license conditions in `third_party/threshold-sbs/LICENSE`.

#pragma once

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdlib>
#include <string>
#include <string_view>

namespace controlsbs {

inline constexpr std::uint32_t kFullSbsWidth = 3840;
inline constexpr std::uint32_t kFullSbsHeight = 1080;
inline constexpr std::uint32_t kSingleEyeWidth = 1920;
inline constexpr std::uint32_t kSingleEyeHeight = 1080;
inline constexpr std::int32_t kDefaultHudDupOffsetPx = 1920;

// Temporal history isolation bitmask flags matching `third_party/threshold-sbs/eyestate.cpp`:
//   1  = render-graph persisted resources (`kRvaGraphPrev`)
//   2  = DLF denoiser histories (`kRvaDlfHistory[0..3]`)
//   4  = SSAO buffer pairs (`kRSsao`)
//   8  = volumetric fog/lighting history & camera block (`kRVolumetric`)
//   16 = SSAA / TAA history ring (`kRSsaa`)
//   32 = RT reflection filter output history (`kRvaDlfHistory[4]`, coupled with bit 2)
inline constexpr int kHistGraphPersisted = 1;
inline constexpr int kHistDlf = 2;
inline constexpr int kHistSsaoPairs = 4;
inline constexpr int kHistVolumetric = 8;
inline constexpr int kHistTaaRing = 16;
inline constexpr int kHistRtReflectionOut = 32;
inline constexpr int kDefaultHistoryMask = 63;
inline constexpr int kDefaultTileHold = 2;
inline constexpr int kSharedDxrAsOnce = 16;

enum class Eye : int {
    Left = 0,
    Right = 1,
};

struct ViewportRect {
    float x = 0.0f;
    float y = 0.0f;
    float w = static_cast<float>(kSingleEyeWidth);
    float h = static_cast<float>(kSingleEyeHeight);
    float min_depth = 0.0f;
    float max_depth = 1.0f;
};

struct ScissorBox {
    std::int32_t left = 0;
    std::int32_t top = 0;
    std::int32_t right = static_cast<std::int32_t>(kSingleEyeWidth);
    std::int32_t bottom = static_cast<std::int32_t>(kSingleEyeHeight);
};

struct ShiftedDraw {
    ViewportRect viewport{};
    ScissorBox scissor{};
    bool visible = false;
};

struct ControlIniValues {
    bool stereo_enabled = true;
    float ipd_mm = 64.0f;
    float convergence_m = 2.0f;
    std::uint32_t sbs_width = kFullSbsWidth;
    std::uint32_t sbs_height = kFullSbsHeight;
    std::uint32_t eye_width = kSingleEyeWidth;
    std::uint32_t eye_height = kSingleEyeHeight;
    std::int32_t hud_dup_offset_px = kDefaultHudDupOffsetPx;
    int history_mask = kDefaultHistoryMask;
    int tile_hold = kDefaultTileHold;
    bool dlss_per_eye = true;
    int as_once = kSharedDxrAsOnce;
    bool disable_vsync = true;
};

/// Enforces `eyestate.cpp`'s RT-reflection-filter invariant: bit 32 (`kHistRtReflectionOut`) is
/// valid only when bit 2 (`kHistDlf`) is also active so Northlight never dereferences an
/// unallocated output history pointer.
[[nodiscard]] constexpr int SanitizeHistoryMask(int raw_mask) noexcept {
    int m = raw_mask & kDefaultHistoryMask;
    if ((m & kHistDlf) == 0) {
        m &= ~kHistRtReflectionOut;
    }
    return m;
}

/// Computes the half-frame viewport `[0..eye_w)` (left) or `[eye_w..2*eye_w)` (right) inside the
/// `3840x1080` Full-SBS swapchain backbuffer.
[[nodiscard]] constexpr ViewportRect MakeEyeViewport(
    Eye eye,
    std::uint32_t eye_w = kSingleEyeWidth,
    std::uint32_t eye_h = kSingleEyeHeight) noexcept {
    const float x_off = (eye == Eye::Left) ? 0.0f : static_cast<float>(eye_w);
    return ViewportRect{
        x_off,
        0.0f,
        static_cast<float>(eye_w),
        static_cast<float>(eye_h),
        0.0f,
        1.0f,
    };
}

/// Computes the half-frame scissor `[0..eye_w)` (left) or `[eye_w..2*eye_w)` (right).
[[nodiscard]] constexpr ScissorBox MakeEyeScissor(
    Eye eye,
    std::uint32_t eye_w = kSingleEyeWidth,
    std::uint32_t eye_h = kSingleEyeHeight) noexcept {
    const std::int32_t x_off =
        (eye == Eye::Left) ? 0 : static_cast<std::int32_t>(eye_w);
    return ScissorBox{
        x_off,
        0,
        x_off + static_cast<std::int32_t>(eye_w),
        static_cast<std::int32_t>(eye_h),
    };
}

/// Maps a game-submitted single-eye viewport (authored against `[0..engine_w)`) into `eye`'s half
/// (`[0..eye_w)` or `[eye_w..2*eye_w)`) of the Full-SBS backbuffer. If Northlight temporarily sets
/// a full `2 * eye_w` swapchain-wide viewport, halves its width into the target eye half.
[[nodiscard]] inline ViewportRect MapViewportToEyeHalf(
    const ViewportRect& game_vp,
    Eye eye,
    std::uint32_t engine_w = kSingleEyeWidth,
    std::uint32_t eye_w = kSingleEyeWidth) noexcept {
    if (engine_w == 0 || eye_w == 0) {
        return game_vp;
    }
    const float sbs_w = static_cast<float>(2U * eye_w);
    const float eng_wf = static_cast<float>(engine_w);
    const float eye_wf = static_cast<float>(eye_w);
    const float base_x = (eye == Eye::Left) ? 0.0f : eye_wf;

    ViewportRect out = game_vp;
    if (std::fabs(game_vp.w - sbs_w) < 0.5f && std::fabs(game_vp.x) < 0.5f) {
        out.x = base_x;
        out.w = eye_wf;
    } else {
        const float scale = eye_wf / eng_wf;
        out.x = base_x + game_vp.x * scale;
        out.w = game_vp.w * scale;
    }
    return out;
}

/// Maps a game-submitted single-eye scissor rect into `eye`'s `[0..eye_w)` or `[eye_w..2*eye_w)`
/// half and clamps it strictly inside that eye's bounds so draws never bleed across the SBS seam.
[[nodiscard]] inline ScissorBox MapScissorToEyeHalf(
    const ScissorBox& game_sc,
    Eye eye,
    std::uint32_t engine_w = kSingleEyeWidth,
    std::uint32_t eye_w = kSingleEyeWidth) noexcept {
    if (engine_w == 0 || eye_w == 0) {
        return game_sc;
    }
    const std::int32_t eye_wi = static_cast<std::int32_t>(eye_w);
    const std::int32_t sbs_wi = 2 * eye_wi;
    const std::int32_t base_x = (eye == Eye::Left) ? 0 : eye_wi;
    const std::int32_t hi_x = base_x + eye_wi;

    ScissorBox out = game_sc;
    if (game_sc.left == 0 && game_sc.right == sbs_wi) {
        out.left = base_x;
        out.right = hi_x;
    } else {
        const std::int64_t scaled_l =
            (static_cast<std::int64_t>(game_sc.left) * eye_wi) / static_cast<std::int64_t>(engine_w);
        const std::int64_t scaled_r =
            (static_cast<std::int64_t>(game_sc.right) * eye_wi) / static_cast<std::int64_t>(engine_w);
        out.left = std::clamp(base_x + static_cast<std::int32_t>(scaled_l), base_x, hi_x);
        out.right = std::clamp(base_x + static_cast<std::int32_t>(scaled_r), base_x, hi_x);
    }
    return out;
}

/// Mirrors `issue_at` in `third_party/threshold-sbs/gpu.cpp` for CoherentUIGT 2D HUD draw replay:
/// shifts `vp.x` by `offset_px` (typically `+1920.0f` for the right eye, plus optional screen-depth
/// convergence delta), shifts `sc.left`/`sc.right` by `lround(offset_px)`, and clips to
/// `[clip_lo, clip_hi)` when `clip_hi > clip_lo`.
[[nodiscard]] inline ShiftedDraw ShiftAndClipHudDraw(
    const ViewportRect& vp,
    const ScissorBox& sc,
    float offset_px,
    std::int32_t clip_lo = 0,
    std::int32_t clip_hi = 0) noexcept {
    ShiftedDraw out{};
    out.viewport = vp;
    out.viewport.x += offset_px;

    out.scissor = sc;
    const auto rounded = static_cast<std::int32_t>(std::lround(offset_px));
    out.scissor.left += rounded;
    out.scissor.right += rounded;

    if (clip_hi > clip_lo) {
        out.scissor.left = std::max(out.scissor.left, clip_lo);
        out.scissor.right = std::min(out.scissor.right, clip_hi);
        if (out.scissor.right <= out.scissor.left) {
            out.visible = false;
            return out;
        }
    }
    out.visible = (out.scissor.right > out.scissor.left) && (out.scissor.bottom > out.scissor.top);
    return out;
}

/// Mirrors `halve` in `third_party/threshold-sbs/window.cpp`: returns `true` for a doubled `32:9`
/// stereo desktop (`w >= 3 * h`, such as Xreal One Pro `3840x1080` where `3840 >= 3240`) so
/// Northlight sizes its single-eye render targets to `1920x1080` instead of `32:9`.
[[nodiscard]] constexpr bool ShouldHalveDoubledMonitor(std::int32_t width,
                                                       std::int32_t height) noexcept {
    return height > 0 && width >= 3 * height;
}

/// Spoofs the right edge of a monitor rectangle for Northlight's `app::getMonitorInfo` table.
[[nodiscard]] constexpr std::int32_t SpoofMonitorRightEdge(std::int32_t left,
                                                           std::int32_t top,
                                                           std::int32_t right,
                                                           std::int32_t bottom) noexcept {
    const std::int32_t w = right - left;
    const std::int32_t h = bottom - top;
    if (ShouldHalveDoubledMonitor(w, h)) {
        return left + (w / 2);
    }
    return right;
}

/// Mirrors `sub_proc` (`WM_SIZE`) in `third_party/threshold-sbs/window.cpp`: reports single-eye
/// width `engine_w` (`1920`) to Northlight whenever the real borderless client is `2 * engine_w`
/// (`3840`), preventing `32:9` UI aspect distortion.
[[nodiscard]] constexpr std::int32_t SpoofWmSizeWidth(std::int32_t real_client_w,
                                                      std::int32_t engine_w) noexcept {
    if (engine_w > 0 && real_client_w == 2 * engine_w) {
        return engine_w;
    }
    if (real_client_w > 1) {
        return real_client_w / 2;
    }
    return real_client_w;
}

/// Mirrors `sub_proc` (`WM_MOUSEMOVE..WM_MBUTTONDBLCLK`) in `third_party/threshold-sbs/window.cpp`:
/// Northlight normalises `WM_MOUSEMOVE` `LOWORD(lParam)` by the real client width (`3840`), so
/// remapping `x` to `((x % 1920) * 3840) / 1920` makes `x' / 3840 == (x mod 1920) / 1920` in both
/// the left `[0..1920)` and right `[1920..3840)` halves.
[[nodiscard]] constexpr std::int32_t RemapAbsoluteMouseLparamX(std::int32_t raw_x,
                                                               std::int32_t engine_w,
                                                               std::int32_t real_w) noexcept {
    if (engine_w <= 0 || real_w <= engine_w || raw_x < 0) {
        return raw_x;
    }
    return static_cast<std::int32_t>(
        (static_cast<std::int64_t>(raw_x % engine_w) * static_cast<std::int64_t>(real_w)) /
        static_cast<std::int64_t>(engine_w));
}

/// Mirrors `hk_cursor` (`Mouse::cursor`) in `third_party/threshold-sbs/window.cpp`: remaps a
/// `[0..1]` full-window cursor fraction to the `[0..1)` eye-local position (`x mod W / W`).
[[nodiscard]] inline float RemapNormalizedCursorX(float norm_x,
                                                  std::int32_t engine_w,
                                                  std::int32_t real_w) noexcept {
    if (engine_w <= 0 || real_w <= engine_w || norm_x < 0.0f || norm_x > 1.0f) {
        return norm_x;
    }
    const float scaled = norm_x * static_cast<float>(real_w) / static_cast<float>(engine_w);
    return scaled - std::floor(scaled);
}

[[nodiscard]] inline std::string_view TrimAsciiView(std::string_view s) noexcept {
    while (!s.empty() &&
           (s.front() == ' ' || s.front() == '\t' || s.front() == '\r' || s.front() == '\n')) {
        s.remove_prefix(1);
    }
    while (!s.empty() &&
           (s.back() == ' ' || s.back() == '\t' || s.back() == '\r' || s.back() == '\n')) {
        s.remove_suffix(1);
    }
    return s;
}

/// Pure text parser for `flat3d-control.ini`, shared between Windows runtime startup and Linux
/// host C++20 unit tests.
[[nodiscard]] inline ControlIniValues ParseControlIniText(std::string_view text) noexcept {
    ControlIniValues out{};
    std::size_t pos = 0;
    while (pos < text.size()) {
        const std::size_t eol = text.find('\n', pos);
        const std::string_view raw_line =
            (eol == std::string_view::npos) ? text.substr(pos) : text.substr(pos, eol - pos);
        pos = (eol == std::string_view::npos) ? text.size() : (eol + 1);

        const std::string_view line = TrimAsciiView(raw_line);
        if (line.empty() || line.front() == '#' || line.front() == ';' || line.front() == '[') {
            continue;
        }
        const std::size_t eq = line.find('=');
        if (eq == std::string_view::npos) {
            continue;
        }
        const std::string key(TrimAsciiView(line.substr(0, eq)));
        const std::string val(TrimAsciiView(line.substr(eq + 1)));
        if (val.empty()) {
            continue;
        }

        const auto parse_bool = [](const std::string& v) noexcept -> bool {
            return !(v == "0" || v == "false" || v == "off" || v == "no");
        };

        if (key == "stereo_enabled") {
            out.stereo_enabled = parse_bool(val);
        } else if (key == "ipd_mm") {
            const float f = std::strtof(val.c_str(), nullptr);
            if (f >= 40.0f && f <= 85.0f) out.ipd_mm = f;
        } else if (key == "convergence_m") {
            const float f = std::strtof(val.c_str(), nullptr);
            if (f >= 0.25f && f <= 50.0f) out.convergence_m = f;
        } else if (key == "sbs_width") {
            const unsigned long n = std::strtoul(val.c_str(), nullptr, 10);
            if (n >= 1280UL && n <= 16384UL) out.sbs_width = static_cast<std::uint32_t>(n);
        } else if (key == "sbs_height") {
            const unsigned long n = std::strtoul(val.c_str(), nullptr, 10);
            if (n >= 720UL && n <= 8192UL) out.sbs_height = static_cast<std::uint32_t>(n);
        } else if (key == "eye_width") {
            const unsigned long n = std::strtoul(val.c_str(), nullptr, 10);
            if (n >= 640UL && n <= 8192UL) out.eye_width = static_cast<std::uint32_t>(n);
        } else if (key == "eye_height") {
            const unsigned long n = std::strtoul(val.c_str(), nullptr, 10);
            if (n >= 720UL && n <= 8192UL) out.eye_height = static_cast<std::uint32_t>(n);
        } else if (key == "hud_dup_offset_px") {
            const long n = std::strtol(val.c_str(), nullptr, 10);
            if (n >= 0L && n <= 8192L) out.hud_dup_offset_px = static_cast<std::int32_t>(n);
        } else if (key == "history_mask") {
            const long n = std::strtol(val.c_str(), nullptr, 10);
            if (n >= 0L && n <= 63L) out.history_mask = SanitizeHistoryMask(static_cast<int>(n));
        } else if (key == "tile_hold") {
            const long n = std::strtol(val.c_str(), nullptr, 10);
            if (n >= 0L && n <= 2L) out.tile_hold = static_cast<int>(n);
        } else if (key == "dlss_per_eye") {
            out.dlss_per_eye = parse_bool(val);
        } else if (key == "as_once") {
            const long n = std::strtol(val.c_str(), nullptr, 10);
            if (n >= 0L && n <= 64L) out.as_once = static_cast<int>(n);
        } else if (key == "vsync") {
            out.disable_vsync = (val == "0" || val == "false" || val == "off");
        }
    }
    return out;
}

}  // namespace controlsbs
