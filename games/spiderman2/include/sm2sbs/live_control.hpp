/**
 * @file live_control.hpp
 * @brief Poller, two-way `F8` write-back, and depth/2D/SBS mapping for the engine's `flat3d-live 1`
 *        control record (`SPEC.md` M41, rulings 79 & 80) in Marvel's Spider-Man 2.
 *
 * SPDX-License-Identifier: GPL-3.0-only
 */

#pragma once

#include <cstdint>

namespace sm2sbs::live {

/** @brief Reads `FLAT3D_LIVE_CONTROL` (with Wine `Z:` XDG fallback) and `FLAT3D_LIVE_DEPTH` at startup. */
void init_from_environment(float base_ipd_mm) noexcept;

/** @brief Polls the `flat3d-live 1` file at most once every 500 ms (zero heap allocation). */
void poll() noexcept;

/** @brief Effective eye separation in metres (`0.0f` when depth=0 or stereo-3d=0 or sbs=0). */
float effective_ipd_metres() noexcept;

/** @brief True when user-controlled 3D stereo is enabled (`stereo-3d=1` and `sbs=1`). */
bool stereo_3d() noexcept;

/** @brief True when the live control record asks for 2D (`stereo-3d=0` or `sbs=0`). */
bool force_2d() noexcept;

/**
 * @brief Toggles user-controlled `3D <-> 2D` (`VK_F8` / `Back+LB`), bumps `seq`, and atomically
 *        queues a background `.tmp` + `MoveFileExW` write-back to `flat3d-live 1`.
 * @return The new `stereo_3d()` state (`true` = 3D, `false` = 2D).
 */
bool toggle_stereo_3d() noexcept;

} // namespace sm2sbs::live
