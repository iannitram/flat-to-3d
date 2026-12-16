// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) internal runtime coordinator (#445).

#pragma once

#include <cstddef>
#include <cstdint>

#include "ds2sbs/code_patch.hpp"
#include "ds2sbs/decima_types.hpp"
#include "ds2sbs/pattern_scan.hpp"
#include "ds2sbs/stereo_camera.hpp"
#include "ds2sbs/thread_freeze.hpp"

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
/// trampoline, publishes it in `*out_orig_fn`, then writes a 14-byte absolute jump to `hook_fn`
/// over the prologue with every other thread suspended. `copy_len` must cover whole instructions
/// with no RIP-relative operand and be 14..64.
bool InstallPrologueTrampoline(std::uintptr_t target_fn, const std::uint8_t* expected_prefix,
                               std::size_t copy_len, void* hook_fn, void** out_orig_fn);

enum class SuspendedApply : std::uint8_t {
    Done,              // `out` holds the result of `patch::ApplyAll`
    ThreadListFailed,  // thread listing unavailable; nothing written
    NotFrozen,         // no stable suspended set (see `SuspendReport`); nothing written
    ContextFailed,     // a suspended thread's context could not be read; nothing written
    Busy,              // a thread stayed inside a range to be written; nothing written
};

struct SuspendReport {
    freeze::FreezeStatus freeze = freeze::FreezeStatus::Frozen;
    std::uint32_t failed_thread = 0;
    int rounds = 0;
    int attempts = 0;
};

/// Suspends a stable set of every other thread (`freeze::FreezeStable`), and when none is
/// executing inside a range in `writes`, applies them all with `patch::ApplyAll` (rollback
/// included), then resumes. Retries a few times while a thread is inside a range.
SuspendedApply ApplyCodeWritesSuspended(const patch::CodeWrite* writes, std::size_t n,
                                        patch::ApplyResult& out, SuspendReport* report = nullptr);

/// A trampoline holding the first `copy_len` bytes of `target_fn` and a jump back after them.
std::uint8_t* BuildTrampoline(std::uintptr_t target_fn, std::size_t copy_len);

/// The `copy_len` bytes that jump to `hook_fn` (14-byte absolute jump, then NOPs).
bool MakeHookJump(void* hook_fn, std::size_t copy_len, std::uint8_t* out) noexcept;

/// One log-ready sentence for a failed `ApplyCodeWritesSuspended`; names the sites left patched.
const char* DescribeApplyFailure(SuspendedApply how, const SuspendReport& rep,
                                 const patch::ApplyResult& r, const patch::CodeWrite* writes,
                                 char* buf, std::size_t size);

/// Two real views in one frame (#446). Finds every site in `two_views::kSites` (exactly one match
/// each, ruling 52) and checks its bytes; only when all are present does it patch and hook. If
/// any is missing it logs which, changes nothing and returns false: the game runs flat.
bool InstallTwoViewRoute(const pattern::SectionSpan& text, std::uintptr_t module_end);

/// True while the game is drawing two views side by side in its own frame.
[[nodiscard]] bool TwoViewsActive() noexcept;

}  // namespace ds2sbs
