/**
 * @file live_control.hpp
 * @brief Poller and depth/2D/SBS mapping for the engine's `flat3d-live 1` control record
 *        (`SPEC.md` M41, ruling 79) in Marvel's Spider-Man 2.
 *
 * SPDX-License-Identifier: GPL-3.0-only
 */

#pragma once

#include <cstdint>

namespace sm2sbs::live {

/** @brief Reads `FLAT3D_LIVE_CONTROL` and `FLAT3D_LIVE_DEPTH` at startup. */
void init_from_environment(float base_ipd_mm) noexcept;

/** @brief Polls the `flat3d-live 1` file at most once every 500 ms (zero heap allocation). */
void poll() noexcept;

/** @brief Effective eye separation in metres (`0.0f` when depth=0 or stereo-3d=0 or sbs=0). */
float effective_ipd_metres() noexcept;

/** @brief True when the live control record asks for 2D (`stereo-3d=0` or `sbs=0`). */
bool force_2d() noexcept;

} // namespace sm2sbs::live
