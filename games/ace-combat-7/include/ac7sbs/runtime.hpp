// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — ACE COMBAT 7: SKIES UNKNOWN (`steam:502500`, Unreal Engine 4.18, DX11)
// Internal runtime interface between `proxy_version.cpp` and `stereo_device.cpp` (#41).

#pragma once

#include "ac7sbs/ue4_stereo_math.hpp"

namespace ac7sbs {

/// Appends a timestamped diagnostic line to `<game_dir>\flat3d-ac7.log` inside `Ace7Game.exe`.
void Log(const char* fmt, ...);

/// Returns a thread-safe snapshot of the current stereo tuning (`ipd_mm`, `convergence_m`,
/// `world_scale`, `fov_deg`, `3840x1080` Full-SBS geometry).
[[nodiscard]] math::StereoTuning CurrentTuning() noexcept;

/// Updates the active stereo tuning parameters (called after parsing `flat3d-ac7.ini` and when
/// cycling `world_scale` via `VK_F9`).
void SetCurrentTuning(const math::StereoTuning& tuning) noexcept;

/// Spawns the post-loader-lock background thread that waits for SteamStub 3.1 `.text` decryption,
/// verifies Ruling 52 `.text` signatures, installs our clean-room 24-slot `IStereoRendering`
/// device into `GEngine + 0xAC8`, and polls `VK_F8` / `VK_F9` hotkeys.
void StartStereoDeviceWatcher() noexcept;

/// Requests watcher shutdown and writes final dual-eye pass totals to `flat3d-ac7.log`.
void StopStereoDeviceWatcher(bool process_terminating) noexcept;

}  // namespace ac7sbs
