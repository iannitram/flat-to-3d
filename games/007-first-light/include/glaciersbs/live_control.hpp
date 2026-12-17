/**
 * @file live_control.hpp
 * @brief Pure C++20 parser and depth mapping for the engine's per-game `flat3d-live 1` control
 *        record (`SPEC.md` M41, ruling 79).
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * # Architectural Role
 * While 007 First Light runs on its Glacier `stereo3d` Full-SBS route, the Decky panel and the
 * Desktop Mode app move a depth slider (3DS style; `0` is flat), flip a 3D switch and flip an SBS
 * switch. There is no background service (ruling 61): the faces write one small text file per game
 * and the running route reads it directly. `crates/engine/src/live_control.rs` writes the record and
 * `crates/engine/src/wrapper.rs` hands the running route its Wine `Z:` path and the game's saved
 * depth through the `FLAT3D_LIVE_CONTROL` and `FLAT3D_LIVE_DEPTH` environment variables at launch
 * (`SPEC.md` M9, M41).
 *
 * # On-Disk `flat3d-live 1` Wire Format
 * Plain UTF-8, one tab-separated `key\tvalue` row per setting after a version header:
 * ```text
 * flat3d-live 1
 * depth<TAB>40
 * stereo-3d<TAB>1
 * sbs<TAB>1
 * seq<TAB>3
 * ```
 * Reading is deliberately forgiving, matching the engine's `live_control::parse`: a missing header,
 * an unknown key or a malformed value leaves that field at its default so a damaged control file can
 * never block a game launch. The route only acts on a record whose header parsed, so a torn read
 * never blanks the picture.
 *
 * # Depth And Eye Separation
 * [`DepthToSeparationMillimetres`] maps the slider onto the eye separation in millimetres the Glacier
 * `ZRenderVRDeviceDummy` receives at `+0x10` / `+0x14`: `separation = base_ipd_mm * depth / kDepthMax`,
 * and `0` is exactly zero separation. [`EffectiveDepth`] returns `0` while the `stereo-3d` switch is
 * off so both halves show the centre view (`SPEC.md` M41).
 */

#pragma once

#include <cstddef>
#include <cstdint>
#include <string_view>

namespace glaciersbs::live {

/** @brief Version magic line required at the top of every `flat3d-live 1` record file. */
inline constexpr std::string_view kHeader = "flat3d-live 1";

/**
 * @brief Environment variable carrying the record's Wine `Z:` path to the running route
 *        (`crates/engine/src/live_control.rs` `LIVE_CONTROL_ENV`, `crates/engine/src/wrapper.rs`).
 */
inline constexpr std::string_view kControlPathEnv = "FLAT3D_LIVE_CONTROL";

/**
 * @brief Environment variable carrying the game's saved depth to the running route
 *        (`crates/engine/src/live_control.rs` `LIVE_DEPTH_ENV`, `crates/engine/src/wrapper.rs`).
 */
inline constexpr std::string_view kDepthEnv = "FLAT3D_LIVE_DEPTH";

/**
 * @brief Poll interval in milliseconds (at most once every 750 ms, so a change reaches the glasses
 *        within one second; `SPEC.md` M41).
 */
inline constexpr std::uint32_t kPollIntervalMs = 750U;

/**
 * @brief Slider maximum written by the engine for 007 First Light
 *        (`recipes/3768760-007-first-light.recipe`: `depth-min: 0`, `depth-max: 100`).
 */
inline constexpr std::uint32_t kDepthMax = 100U;

/** @brief Pre-allocated record read buffer size in bytes (a record is four short lines). */
inline constexpr std::uint32_t kReadBufferBytes = 512U;

/**
 * @brief Parsed `flat3d-live 1` record; every field carries the value the route should apply.
 */
struct ControlState {
    /** @brief Depth slider value (`0` is flat), from the record or the launch default. */
    std::uint32_t depth = 0;
    /** @brief `true` while the game should draw side-by-side 3D (`stereo-3d` switch). */
    bool stereo_3d = true;
    /** @brief `true` while the route should draw its side-by-side picture (`sbs` switch). */
    bool sbs = true;
    /** @brief Monotonic change counter the engine bumps on every control change. */
    std::uint64_t seq = 0;
    /** @brief `true` once the `flat3d-live 1` header has been seen (a record, not garbage). */
    bool header_ok = false;
};

/** @brief Trims ASCII whitespace (space, tab, CR, LF) from both ends of `s`. */
[[nodiscard]] inline std::string_view TrimAscii(std::string_view s) noexcept {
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

/**
 * @brief Parses a non-empty run of ASCII digits into `out`, rejecting overflow (`u64` range).
 */
[[nodiscard]] inline bool ParseU64(std::string_view s, std::uint64_t& out) noexcept {
    if (s.empty()) {
        return false;
    }
    const std::uint64_t max = ~static_cast<std::uint64_t>(0);
    std::uint64_t acc = 0;
    for (const char c : s) {
        if (c < '0' || c > '9') {
            return false;
        }
        const std::uint64_t digit = static_cast<std::uint64_t>(c - '0');
        if (acc > (max - digit) / 10U) {
            return false;
        }
        acc = acc * 10U + digit;
    }
    out = acc;
    return true;
}

/** @brief Parses a non-empty run of ASCII digits into `out`, rejecting anything above `u32`. */
[[nodiscard]] inline bool ParseU32(std::string_view s, std::uint32_t& out) noexcept {
    std::uint64_t wide = 0;
    if (!ParseU64(s, wide) || wide > 4294967295ULL) {
        return false;
    }
    out = static_cast<std::uint32_t>(wide);
    return true;
}

/**
 * @brief Decodes a `"1"` / `"0"` record flag; also accepts `on`/`off` and `true`/`false`.
 */
[[nodiscard]] inline bool ParseFlag(std::string_view s, bool& out) noexcept {
    if (s == "1" || s == "on" || s == "true") {
        out = true;
        return true;
    }
    if (s == "0" || s == "off" || s == "false") {
        out = false;
        return true;
    }
    return false;
}

/**
 * @brief Parses a `flat3d-live 1` payload, mirroring `live_control::parse`.
 *
 * The returned state starts from `fallback_depth` with both switches on, change counter `0`, and
 * `header_ok == false`. A record whose first line is exactly [`kHeader`] sets `header_ok`; each
 * later `key<TAB>value` row overrides its own field when the value is well formed. Unknown keys and
 * malformed values are ignored, and trailing carriage returns are tolerated.
 */
[[nodiscard]] inline ControlState ParseLiveControl(std::string_view text,
                                                   std::uint32_t fallback_depth) noexcept {
    ControlState out{};
    out.depth = fallback_depth;
    out.stereo_3d = true;
    out.sbs = true;
    out.seq = 0;
    out.header_ok = false;

    std::size_t pos = 0;
    bool first_line = true;
    while (pos <= text.size()) {
        const std::size_t newline = text.find('\n', pos);
        const std::size_t end = (newline == std::string_view::npos) ? text.size() : newline;
        std::string_view line = text.substr(pos, end - pos);
        if (!line.empty() && line.back() == '\r') {
            line.remove_suffix(1);
        }

        if (first_line) {
            if (line != kHeader) {
                return out;
            }
            out.header_ok = true;
            first_line = false;
        } else {
            const std::size_t tab = line.find('\t');
            if (tab != std::string_view::npos) {
                const std::string_view key = line.substr(0, tab);
                const std::string_view value = TrimAscii(line.substr(tab + 1));
                if (key == "depth") {
                    std::uint32_t depth = 0;
                    if (ParseU32(value, depth)) {
                        out.depth = depth;
                    }
                } else if (key == "stereo-3d") {
                    bool on = true;
                    if (ParseFlag(value, on)) {
                        out.stereo_3d = on;
                    }
                } else if (key == "sbs") {
                    bool on = true;
                    if (ParseFlag(value, on)) {
                        out.sbs = on;
                    }
                } else if (key == "seq") {
                    std::uint64_t seq = 0;
                    if (ParseU64(value, seq)) {
                        out.seq = seq;
                    }
                }
            }
        }

        if (newline == std::string_view::npos) {
            break;
        }
        pos = newline + 1;
    }
    return out;
}

/**
 * @brief Returns the depth the route should use: `0` while the `stereo-3d` switch is off, so both
 *        halves show the centre view (`SPEC.md` M41).
 */
[[nodiscard]] inline std::uint32_t EffectiveDepth(const ControlState& state) noexcept {
    return state.stereo_3d ? state.depth : 0U;
}

/**
 * @brief Maps a depth slider value onto the eye separation in millimetres.
 *
 * `base_ipd_mm` is the game's configured interpupillary distance (the ini's `ipd_mm`, `64.0` mm by
 * default) at full depth. The slider `0` yields exactly `0.0f` (flat / zero separation) and values
 * above `depth_max` clamp to `base_ipd_mm`.
 */
[[nodiscard]] inline float DepthToSeparationMillimetres(std::uint32_t depth,
                                                        std::uint32_t depth_max,
                                                        float base_ipd_mm) noexcept {
    if (depth_max == 0U) {
        return 0.0f;
    }
    const std::uint32_t clamped = depth < depth_max ? depth : depth_max;
    return base_ipd_mm * static_cast<float>(clamped) / static_cast<float>(depth_max);
}

/**
 * @brief Returns the eye separation in millimetres the given record asks for, using
 *        [`EffectiveDepth`] so a `stereo-3d=0` record maps to zero separation.
 */
[[nodiscard]] inline float SeparationMillimetresFor(const ControlState& state,
                                                    float base_ipd_mm,
                                                    std::uint32_t depth_max) noexcept {
    return DepthToSeparationMillimetres(EffectiveDepth(state), depth_max, base_ipd_mm);
}

}  // namespace glaciersbs::live
