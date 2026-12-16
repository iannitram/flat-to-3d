// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) internal runtime coordinator (#445).

#pragma once

#include <cstddef>
#include <cstdint>

#include "ds2sbs/decima_types.hpp"
#include "ds2sbs/pattern_scan.hpp"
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

/// Copies the `copy_len`-byte prologue at `target_fn` (checked against `expected_prefix`) into a
/// trampoline, then writes a 14-byte absolute jump to `hook_fn` over it. `copy_len` must cover
/// whole instructions with no RIP-relative operand and be at least 14.
bool InstallPrologueTrampoline(std::uintptr_t target_fn, const std::uint8_t* expected_prefix,
                               std::size_t copy_len, void* hook_fn, void** out_orig_fn);

/// Two real views in one frame (#446). Finds every site in `two_views::kSites` (exactly one match
/// each, ruling 52) and checks its bytes; only when all are present does it patch and hook. If
/// any is missing it logs which, changes nothing and returns false: the game runs flat.
bool InstallTwoViewRoute(const pattern::SectionSpan& text, std::uintptr_t module_end);

/// True while the game is drawing two views side by side in its own frame.
[[nodiscard]] bool TwoViewsActive() noexcept;

}  // namespace ds2sbs
