// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) internal runtime coordinator (#445).

#pragma once

#include <cstddef>
#include <cstdint>

#include "ds2sbs/code_patch.hpp"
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
/// `DS2.exe` continues running flat. Also installs the two-view route. Called only from `DllMain`
/// of a static load (before the exe's entry point and before any game thread); its log lines are
/// buffered and written on the first normal `version.dll` call.
bool InstallDecimaCameraHooks();

/// Wraps DXGI factory / swapchain `Present` for `3840x1080` `[0..1920)` / `[1920..3840)` Full-SBS
/// viewport staging and `VK_F8` / `VK_F9` hotkey polling outside `DllMain`'s loader lock.
bool InstallDxgiSbsHooks();

/// Polls edge-triggered `VK_F8` (`-0.5*IPD / 0 / +0.5*IPD`) and `VK_F9` (`Full-SBS` toggle) keys.
void PollStereoHotkeys();

/// Applies the active stereo shift to a live `decima::CameraState` instance.
void OnDecimaCameraStateUpdate(decima::CameraState* state, stereo::Eye eye);

/// Copies the `copy_len`-byte prologue at `target_fn` (checked against `expected_prefix`) into a
/// trampoline, publishes it in `*out_orig_fn`, then writes a 14-byte absolute jump to `hook_fn`
/// over the prologue with every other thread suspended. `copy_len` must cover whole instructions
/// with no RIP-relative operand and be 14..64.
bool InstallPrologueTrampoline(std::uintptr_t target_fn, const std::uint8_t* expected_prefix,
                               std::size_t copy_len, void* hook_fn, void** out_orig_fn);

/// Applies `writes` as one transaction (`patch::ApplyAll` over VirtualProtect / memcpy /
/// FlushInstructionCache). Only called at process start, when no other thread exists.
patch::ApplyResult ApplyCodeWrites(const patch::CodeWrite* writes, std::size_t n) noexcept;

/// A trampoline holding the first `copy_len` bytes of `target_fn` and a jump back after them.
std::uint8_t* BuildTrampoline(std::uintptr_t target_fn, std::size_t copy_len);

/// The `copy_len` bytes that jump to `hook_fn` (14-byte absolute jump, then NOPs).
bool MakeHookJump(void* hook_fn, std::size_t copy_len, std::uint8_t* out) noexcept;

/// One log-ready sentence for a failed `ApplyCodeWritesSuspended`; names the sites left patched.
const char* DescribeApplyFailure(const patch::ApplyResult& r, const patch::CodeWrite* writes,
                                 char* buf, std::size_t size);

/// Two real views in one frame (#446). Called from `DllMain` of a static load only (no game
/// thread exists yet): finds every site in `two_views::kSites` (exactly one match each, ruling 52)
/// and checks its bytes; only when all are present does it publish the trampoline and write the
/// patches and the source-set hook. Results are kept for `LogTwoViewInstall`.
bool InstallTwoViewRouteAtProcessStart(const pattern::SectionSpan& text,
                                       std::uintptr_t module_end) noexcept;

/// Logs what the process-start install found and did (call after `DllMain`, not under it).
void LogTwoViewInstall();

/// The ini has been read: the source-set hook may now act on `stereo_mode`.
void MarkTwoViewConfigReady() noexcept;

/// Records that `.text` could not be found at process start.
void NoteTwoViewNoTextSection() noexcept;

/// Ends `DllMain` log buffering (if still on) and writes the buffered lines to the log file.
void FlushDeferredLog();

/// True while the game is drawing two views side by side in its own frame.
[[nodiscard]] bool TwoViewsActive() noexcept;

}  // namespace ds2sbs
