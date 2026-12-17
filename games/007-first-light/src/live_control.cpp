/**
 * @file live_control.cpp
 * @brief Poller for the engine's per-game `flat3d-live 1` control record (`SPEC.md` M41, ruling 79).
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * At plugin start [`InitLiveControlFromEnvironment`] reads the record's Wine `Z:` path from
 * `FLAT3D_LIVE_CONTROL` and the game's saved depth from `FLAT3D_LIVE_DEPTH` (both written by
 * `crates/engine/src/wrapper.rs`), applies the launch depth, and takes one record sample. The present
 * loop then calls [`PollLiveControl`], which re-reads the record at most once every 750 ms and hands
 * a newer depth, 3D switch or SBS switch to `ZRenderVRDeviceDummy` without a restart.
 *
 * The record read uses a fixed stack buffer, so nothing is allocated on the draw path.
 *
 * # Live SBS Off (`SPEC.md` M40)
 * The Glacier workaround creates its `3840x1080` Full-SBS swapchain at launch. There is no live
 * resize that returns the game to its own flat `1920x1080` picture, so `sbs=0` keeps SBS and logs
 * once that SBS off requires a restart; the faces show that restart notice.
 */

#include <windows.h>

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <string_view>

#include "glaciersbs/live_control.hpp"
#include "glaciersbs/runtime.hpp"

namespace glaciersbs {
namespace {

static_assert(live::kControlPathEnv == "FLAT3D_LIVE_CONTROL");
static_assert(live::kDepthEnv == "FLAT3D_LIVE_DEPTH");

/** @brief Capacity of the wide control-file path buffer (a Wine `Z:` path plus a file name). */
constexpr std::uint32_t kControlPathChars = 1024U;

/** @brief Capacity of the narrow ascii buffer holding the `FLAT3D_LIVE_DEPTH` value. */
constexpr std::uint32_t kDepthChars = 16U;

/** @brief Record-file path (Wine `Z:` spelling) taken from `FLAT3D_LIVE_CONTROL` at start. */
wchar_t g_control_path[kControlPathChars] = {};

/** @brief `true` when [`g_control_path`] holds a usable path. */
bool g_path_valid = false;

/** @brief Saved launch depth from `FLAT3D_LIVE_DEPTH`, or full depth when it was not set. */
std::uint32_t g_launch_depth = live::kDepthMax;

/** @brief Eye separation in metres handed to `ZRenderVRDeviceDummy` (`+0x10` / `+0x14`). */
std::atomic<float> g_separation_metres{0.0640f};

/** @brief Change counter of the last record applied to the route. */
std::atomic<std::uint64_t> g_applied_seq{0};

/** @brief `true` once a record file (not just the launch depth) has been applied. */
std::atomic<bool> g_applied_record{false};

/** @brief Tick of the last record read, for the [`live::kPollIntervalMs`] throttle. */
std::atomic<std::uint64_t> g_last_poll_ms{0};

/** @brief `true` once a read attempt has happened, so the first call is never throttled. */
std::atomic<bool> g_polled_once{false};

/** @brief `true` once the SBS-off restart notice has been logged (`M40`). */
std::atomic<bool> g_sbs_restart_logged{false};

/** @brief Stores the separation a record asks for, matching the engine's depth-to-separation map. */
void StoreState(const live::ControlState& state) noexcept {
    const float base_ipd_mm = ActiveConfig().ipd_mm;
    const float separation_mm = live::SeparationMillimetresFor(state, base_ipd_mm, live::kDepthMax);
    g_separation_metres.store(separation_mm * 0.001f, std::memory_order_release);
    g_applied_seq.store(state.seq, std::memory_order_release);
    g_applied_record.store(true, std::memory_order_release);
}

/** @brief Stores the separation for a bare slider value (the saved launch depth before any record). */
void StoreLaunchDepth(std::uint32_t depth) noexcept {
    const float base_ipd_mm = ActiveConfig().ipd_mm;
    const float separation_mm =
        live::DepthToSeparationMillimetres(depth, live::kDepthMax, base_ipd_mm);
    g_separation_metres.store(separation_mm * 0.001f, std::memory_order_release);
}

}  // namespace

void InitLiveControlFromEnvironment() noexcept {
    const DWORD path_len =
        GetEnvironmentVariableW(L"FLAT3D_LIVE_CONTROL", g_control_path, kControlPathChars);
    g_path_valid = path_len > 0 && path_len < kControlPathChars;

    wchar_t depth_buf[kDepthChars] = {};
    const DWORD depth_len = GetEnvironmentVariableW(L"FLAT3D_LIVE_DEPTH", depth_buf, kDepthChars);
    if (depth_len > 0 && depth_len < kDepthChars) {
        char narrow[kDepthChars] = {};
        std::size_t n = 0;
        bool ascii = true;
        for (DWORD i = 0; i < depth_len && n < kDepthChars - 1U; ++i) {
            const wchar_t wide = depth_buf[i];
            if (wide > 127) {
                ascii = false;
                break;
            }
            narrow[n++] = static_cast<char>(wide);
        }
        std::uint32_t parsed = 0;
        if (ascii && live::ParseU32(std::string_view(narrow, n), parsed)) {
            g_launch_depth = parsed < live::kDepthMax ? parsed : live::kDepthMax;
        }
    }

    // Apply the engine's saved depth before the first stereo frame so a relaunch keeps the depth.
    StoreLaunchDepth(g_launch_depth);

    Log("live: control=%d saved_depth=%u separation=%.4f m (M41)",
        g_path_valid ? 1 : 0,
        g_launch_depth,
        static_cast<double>(g_separation_metres.load(std::memory_order_acquire)));

    // Sample the record immediately so an already-running session sees a change at once.
    PollLiveControl();
}

void PollLiveControl() noexcept {
    if (!g_path_valid) {
        return;
    }
    const std::uint64_t now = GetTickCount64();
    if (g_polled_once.load(std::memory_order_relaxed) &&
        now - g_last_poll_ms.load(std::memory_order_relaxed) < live::kPollIntervalMs) {
        return;
    }
    g_polled_once.store(true, std::memory_order_relaxed);
    g_last_poll_ms.store(now, std::memory_order_relaxed);

    HANDLE file = CreateFileW(g_control_path,
                              GENERIC_READ,
                              FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                              nullptr,
                              OPEN_EXISTING,
                              FILE_ATTRIBUTE_NORMAL,
                              nullptr);
    if (file == INVALID_HANDLE_VALUE) {
        return;
    }
    char buffer[live::kReadBufferBytes] = {};
    DWORD read = 0;
    const BOOL read_ok = ReadFile(file, buffer, live::kReadBufferBytes - 1U, &read, nullptr);
    CloseHandle(file);
    if (!read_ok) {
        return;
    }
    if (read >= live::kReadBufferBytes) {
        read = live::kReadBufferBytes - 1U;
    }
    buffer[read] = '\0';

    const live::ControlState state =
        live::ParseLiveControl(std::string_view(buffer, read), g_launch_depth);
    if (!state.header_ok) {
        // A torn or foreign file: keep the last good state rather than blanking the picture.
        return;
    }
    if (g_applied_record.load(std::memory_order_acquire) &&
        state.seq == g_applied_seq.load(std::memory_order_acquire)) {
        return;
    }

    StoreState(state);

    if (!state.sbs && !g_sbs_restart_logged.exchange(true, std::memory_order_acq_rel)) {
        Log("live: sbs=0 requested; the Glacier 3840x1080 swapchain is fixed at launch, so SBS off "
            "requires a restart (M40) - keeping SBS");
    }
    Log("live: applied seq=%llu depth=%u stereo3d=%d sbs=%d separation=%.4f m",
        static_cast<unsigned long long>(state.seq),
        state.depth,
        state.stereo_3d ? 1 : 0,
        state.sbs ? 1 : 0,
        static_cast<double>(g_separation_metres.load(std::memory_order_acquire)));
}

float LiveSeparationMetres() noexcept {
    return g_separation_metres.load(std::memory_order_acquire);
}

}  // namespace glaciersbs
