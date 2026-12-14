/**
 * @file stereo_rig.hpp
 * @brief Fixed-screen converged off-screen stereo rig and `< 3 s` RenderAlloc ring enlargement
 *        for Marvel's Spider-Man 2 (`Spider-Man2.exe` v2.810.0.0).
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Provenance & Credits:
 * - howesjamie5-code/SM2VR @ f5f99d102224ce16fe8d6cd281f20b3aed3a965d (GPL-3.0),
 *   based on IlyaMez/SpidyVR by Ilya Mezerowsky.
 * - lecutis7of9/HEROVR @ 5d0fc4f78cc604095073ad359789a22977a298e9 (v0.0.83, GPL-3.0):
 *   zero-RVA 16-step Halton(2,3) sub-pixel lens jitter (`eye_taa.hpp`) and per-eye mono
 *   bloom/flare field suppression (`view_gates.hpp`).
 */

#pragma once

#include "sm2sbs/addresses.hpp"
#include "sm2sbs/config.hpp"
#include "sm2sbs/stereo_math.hpp"

#include <d3d12.h>
#include <cstdint>

namespace sm2sbs {

/**
 * @brief Manages the early `RenderAlloc` ring enlargement (`512 MB -> 1024 MB`) and the two
 *        `1920x1080` off-screen `ViewContext` stereo cameras (`kind = 2`).
 */
class StereoRig {
public:
    static StereoRig& instance() noexcept;

    /**
     * @brief Verifies all Ruling 52 RVAs against `map.toml` signatures and installs engine hooks:
     *        - `render_alloc_ring_create` (`0x2c6c110`) for early ring enlargement
     *        - `view_maintenance` (`0x2c9c780`) for off-screen eye slot allocation & D3D12 unwrap
     *        - `offscreen_render_setup` (`0x2d01600`) for converged `place_eyes()` submission
     *        - `display_setup` (`0x2d016d0`) for per-eye mono bloom/flare suppression
     */
    bool start(const Config& cfg, const rva::ResolvedAddresses& addrs) noexcept;

    /** @brief Marks active eye views for graceful engine retirement and unhooks cleanly. */
    void stop() noexcept;

    /** @brief Latest rendered stereo frame counter (`> 0` once both eyes render). */
    uint64_t rendered_frames() const noexcept;

    /** @brief Returns the unwrapped `ID3D12Resource*` color target for `eye_index` (`0 = L, 1 = R`). */
    ID3D12Resource* eye_resource(unsigned eye_index) const noexcept;

private:
    StereoRig() = default;
};

} // namespace sm2sbs
