// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) internal runtime coordinator (#445).

#pragma once

#include <cstdint>

#include "ds2sbs/decima_types.hpp"
#include "ds2sbs/stereo_camera.hpp"

#ifdef _WIN32
#include <windows.h>
#endif

namespace ds2sbs {

void Log(const char* fmt, ...);

[[nodiscard]] stereo::StereoCameraRig& GlobalRig() noexcept;

/// Scans `DS2.exe`'s `.text` section for unique (`count == 1`) Decima `StreamingManager`
/// signatures and registers the `IStreamingSystem` (`+0x578`) camera listener. If any pattern fails
/// to match uniquely, logs a Ruling-52 diagnostic, patches zero bytes, and returns `false` so
/// `DS2.exe` continues running flat.
bool InstallDecimaCameraHooks();

/// Wraps DXGI factory / swapchain `Present` for `3840x1080` `[0..1920)` / `[1920..3840)` Full-SBS
/// viewport staging and `VK_F8` / `VK_F9` hotkey polling outside `DllMain`'s loader lock.
bool InstallDxgiSbsHooks();

/// Polls edge-triggered `VK_F8` (`-0.5*IPD / 0 / +0.5*IPD`) and `VK_F9` (`Full-SBS` toggle) keys.
void PollStereoHotkeys();

/// Applies the active stereo shift to a live `decima::CameraState` instance.
void OnDecimaCameraStateUpdate(decima::CameraState* state, stereo::Eye eye);

/// Returns the active eye (`Left` or `Right`) currently being rendered for AER submission.
[[nodiscard]] stereo::Eye ActiveRenderEye() noexcept;

/// Updates the active eye (`Left` or `Right`) for the next rendered frame.
void SetActiveRenderEye(stereo::Eye eye) noexcept;

}  // namespace ds2sbs
