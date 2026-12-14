// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — ACE COMBAT 7: SKIES UNKNOWN (`steam:502500`, Unreal Engine 4.18, DX11)
// Clean-room 24-slot `IStereoRendering` device, SteamStub 3.1 post-unpack Ruling-52 pattern
// verifier, atomic `GEngine + 0xAC8` installer, and `F8` / `F9` hotkeys (#286, #41).
//
// License & provenance note (rulings 8, 16, 52, 64, 67, 70):
// Written from scratch under GPL-3.0-only using our own static disassembly table in
// `docs/hooks/502500-ace-combat-7.md` (`AR`, #286) and standard UE4 math formulas.
// Zero external VR runtime or non-free peer source code or headers are used.

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <atomic>
#include <cstdint>
#include <mutex>

#include "ac7sbs/ac7_addresses.hpp"
#include "ac7sbs/runtime.hpp"
#include "ac7sbs/ue4_stereo_math.hpp"

namespace ac7sbs {
namespace {

std::mutex g_tuning_mutex;
math::StereoTuning g_tuning{};

std::atomic<bool> g_stereo_enabled{true};
std::atomic<bool> g_stop_requested{false};
std::atomic<bool> g_device_installed{false};

std::atomic<std::uint64_t> g_left_passes{0};
std::atomic<std::uint64_t> g_right_passes{0};
std::atomic<std::uint64_t> g_paired_frames{0};
std::atomic<bool> g_saw_left_in_pair{false};

HANDLE g_watcher_thread = nullptr;

// ---------------------------------------------------------------------------
// Clean-room 24-slot `IStereoRendering` virtual method implementations
// (Microsoft x64 calling convention, verified against `0x118f3f0` & `0x183c010`)
// ---------------------------------------------------------------------------

std::uint64_t SlotNoopZero(void* /*self*/) noexcept {
    return 0;
}

bool Slot0_IsStereoEnabled(const void* /*self*/) noexcept {
    return g_stereo_enabled.load(std::memory_order_relaxed);
}

bool Slot1_IsStereoEnabledOnNextFrame(const void* /*self*/) noexcept {
    return g_stereo_enabled.load(std::memory_order_relaxed);
}

bool Slot2_EnableStereo(void* /*self*/, bool stereo) noexcept {
    const bool prev = g_stereo_enabled.exchange(stereo, std::memory_order_acq_rel);
    if (prev != stereo) {
        Log("stereo: EnableStereo(%s) via engine slot 2", stereo ? "true" : "false");
    }
    return stereo;
}

void Slot3_AdjustViewRect(const void* /*self*/,
                          std::int32_t pass,
                          std::int32_t* x,
                          std::int32_t* y,
                          std::uint32_t* size_x,
                          std::uint32_t* size_y) noexcept {
    if (x == nullptr || y == nullptr || size_x == nullptr || size_y == nullptr) {
        return;
    }
    const bool enabled = g_stereo_enabled.load(std::memory_order_relaxed);
    const std::int32_t in_x = *x;
    const std::uint32_t in_w = *size_x;
    const std::uint32_t in_h = *size_y;

    math::AdjustViewRectForPass(enabled, pass, *x, *y, *size_x, *size_y);

    if (!enabled) {
        return;
    }
    if (pass == static_cast<std::int32_t>(math::EStereoscopicPass::LeftEye)) {
        g_left_passes.fetch_add(1, std::memory_order_relaxed);
        g_saw_left_in_pair.store(true, std::memory_order_release);
    } else if (pass == static_cast<std::int32_t>(math::EStereoscopicPass::RightEye)) {
        g_right_passes.fetch_add(1, std::memory_order_relaxed);
        if (g_saw_left_in_pair.exchange(false, std::memory_order_acq_rel)) {
            const std::uint64_t pair_idx =
                g_paired_frames.fetch_add(1, std::memory_order_relaxed) + 1;
            if (pair_idx == 1 || (pair_idx % 300ULL) == 0ULL) {
                const math::StereoTuning snap = CurrentTuning();
                Log("frame: paired_sbs_frames=%llu left_passes=%llu right_passes=%llu "
                    "in_rect=(x=%d,%ux%u) right_rect=(x=%d,%ux%u) world_scale=%.1fx ipd=%.1fmm conv=%.1fm",
                    static_cast<unsigned long long>(pair_idx),
                    static_cast<unsigned long long>(g_left_passes.load(std::memory_order_relaxed)),
                    static_cast<unsigned long long>(g_right_passes.load(std::memory_order_relaxed)),
                    static_cast<int>(in_x),
                    static_cast<unsigned>(in_w),
                    static_cast<unsigned>(in_h),
                    static_cast<int>(*x),
                    static_cast<unsigned>(*size_x),
                    static_cast<unsigned>(*size_y),
                    snap.world_scale,
                    snap.ipd_mm,
                    snap.convergence_m);
            }
        }
    }
}

void Slot5_CalculateStereoViewOffset(void* /*self*/,
                                     std::int32_t pass,
                                     math::FRotator* view_rotation,
                                     float world_to_meters,
                                     math::FVector* view_location) noexcept {
    if (view_rotation == nullptr || view_location == nullptr) {
        return;
    }
    const bool enabled = g_stereo_enabled.load(std::memory_order_relaxed);
    const math::StereoTuning snap = CurrentTuning();
    math::CalculateStereoViewOffsetForPass(
        enabled, pass, *view_rotation, world_to_meters, *view_location, snap);
}

math::FMatrix* Slot7_GetStereoProjectionMatrix(const void* /*self*/,
                                               math::FMatrix* out_matrix,
                                               std::int32_t pass) noexcept {
    if (out_matrix == nullptr) {
        return nullptr;
    }
    const bool enabled = g_stereo_enabled.load(std::memory_order_relaxed);
    const math::StereoTuning snap = CurrentTuning();
    *out_matrix = math::BuildStereoProjectionMatrix(enabled, pass, snap);
    return out_matrix;
}

void* Slot13_GetRenderTargetManager(void* /*self*/) noexcept {
    // Returning nullptr instructs UE 4.18 to render both stereo eye views directly into the game's
    // own 3840x1080 DX11 scene-color / swapchain target with no external HMD render target manager.
    return nullptr;
}

void* Slot14_GetStereoLayers(void* /*self*/) noexcept {
    return nullptr;
}

// Explicit 24-slot `IStereoRendering` vtable (`+0x00`..`+0xB8`).
alignas(16) const void* const g_stereo_vtable[addr::kCleanRoomStereoVtableSlots] = {
    reinterpret_cast<const void*>(&Slot0_IsStereoEnabled),            // [0]  IsStereoEnabled
    reinterpret_cast<const void*>(&Slot1_IsStereoEnabledOnNextFrame), // [1]  IsStereoEnabledOnNextFrame
    reinterpret_cast<const void*>(&Slot2_EnableStereo),               // [2]  EnableStereo
    reinterpret_cast<const void*>(&Slot3_AdjustViewRect),             // [3]  AdjustViewRect
    reinterpret_cast<const void*>(&SlotNoopZero),                     // [4]  unused / safe default
    reinterpret_cast<const void*>(&Slot5_CalculateStereoViewOffset),  // [5]  CalculateStereoViewOffset
    reinterpret_cast<const void*>(&SlotNoopZero),                     // [6]  post-offset no-op
    reinterpret_cast<const void*>(&Slot7_GetStereoProjectionMatrix),  // [7]  GetStereoProjectionMatrix
    reinterpret_cast<const void*>(&SlotNoopZero),                     // [8]  InitCanvasFromView no-op
    reinterpret_cast<const void*>(&SlotNoopZero),                     // [9]  safe default
    reinterpret_cast<const void*>(&SlotNoopZero),                     // [10] safe default
    reinterpret_cast<const void*>(&SlotNoopZero),                     // [11] safe default
    reinterpret_cast<const void*>(&SlotNoopZero),                     // [12] safe default
    reinterpret_cast<const void*>(&Slot13_GetRenderTargetManager),    // [13] GetRenderTargetManager -> nullptr
    reinterpret_cast<const void*>(&Slot14_GetStereoLayers),           // [14] GetStereoLayers -> nullptr
    reinterpret_cast<const void*>(&SlotNoopZero),                     // [15] safe default
    reinterpret_cast<const void*>(&SlotNoopZero),                     // [16] safe default
    reinterpret_cast<const void*>(&SlotNoopZero),                     // [17] safe default
    reinterpret_cast<const void*>(&SlotNoopZero),                     // [18] safe default
    reinterpret_cast<const void*>(&SlotNoopZero),                     // [19] safe default
    reinterpret_cast<const void*>(&SlotNoopZero),                     // [20] safe default
    reinterpret_cast<const void*>(&SlotNoopZero),                     // [21] safe default
    reinterpret_cast<const void*>(&SlotNoopZero),                     // [22] safe default
    reinterpret_cast<const void*>(&SlotNoopZero),                     // [23] safe default
};

struct CleanRoomStereoDevice {
    const void* const* vtbl = g_stereo_vtable;
};

// Immortal `FReferenceControllerBase` companion for `TSharedPtr<IStereoRendering>` at
// `GEngine + 0xAC8` (`{ Object*, SharedReferenceCount* }`, 16 bytes ending at `+0xAD8`).
void RefControllerNoop(void* /*self*/) noexcept {}

alignas(16) const void* const g_ref_controller_vtable[4] = {
    reinterpret_cast<const void*>(&RefControllerNoop),
    reinterpret_cast<const void*>(&RefControllerNoop),
    reinterpret_cast<const void*>(&RefControllerNoop),
    reinterpret_cast<const void*>(&RefControllerNoop),
};

struct ImmortalReferenceController {
    const void* const* vtbl = g_ref_controller_vtable;
    std::int32_t shared_reference_count = 1000000;
    std::int32_t weak_reference_count = 1000000;
};

CleanRoomStereoDevice g_clean_room_device{};
ImmortalReferenceController g_immortal_ref_controller{};

void PollHotkeys(bool& prev_f8_down, bool& prev_f9_down) noexcept {
    const bool f8_down = (GetAsyncKeyState(VK_F8) & 0x8000) != 0;
    if (f8_down && !prev_f8_down) {
        const bool next = !g_stereo_enabled.load(std::memory_order_relaxed);
        g_stereo_enabled.store(next, std::memory_order_release);
        Log("hotkey: VK_F8 toggled stereo=%s", next ? "on" : "off (flat)");
    }
    prev_f8_down = f8_down;

    const bool f9_down = (GetAsyncKeyState(VK_F9) & 0x8000) != 0;
    if (f9_down && !prev_f9_down) {
        math::StereoTuning snap = CurrentTuning();
        snap.world_scale = math::CycleWorldScalePreset(snap.world_scale);
        SetCurrentTuning(snap);
        Log("hotkey: VK_F9 cycled world_scale=%.1fx (effective baseline=%.1fmm, conv=%.1fm)",
            snap.world_scale,
            snap.ipd_mm * snap.world_scale,
            snap.convergence_m);
    }
    prev_f9_down = f9_down;
}

DWORD WINAPI SteamStubWatcherThread(LPVOID /*param*/) noexcept {
    constexpr DWORD kPollIntervalMs = 50;
    constexpr unsigned kMaxUnpackTicks = 2400;  // 120 s ceiling for SteamStub + UE4 startup

    const HMODULE exe_module = GetModuleHandleW(nullptr);
    std::uintptr_t module_end = 0;
    const auto text_span = addr::FindModuleTextSection(exe_module, &module_end);
    if (!text_span.has_value()) {
        Log("ruling-52: failed to locate Ace7Game.exe .text section; running unmodified flat");
        return 0;
    }

    const auto gengine_hint_pat = addr::ParsePattern(addr::kSigGEngineStereoCheck);
    if (!gengine_hint_pat.has_value()) {
        Log("ruling-52: internal pattern parse error; running unmodified flat");
        return 0;
    }

    Log("watcher: polling Ace7Game.exe .text (base=0x%llx rva=0x%zx size=%zu) for SteamStub 3.1 unpack",
        static_cast<unsigned long long>(text_span->module_base),
        text_span->section_rva,
        text_span->size);

    addr::VerifiedStereoSites sites{};
    bool verified = false;
    const char* last_failed_sig = "SteamStub .text still encrypted";

    for (unsigned tick = 0; tick < kMaxUnpackTicks; ++tick) {
        if (g_stop_requested.load(std::memory_order_acquire)) {
            return 0;
        }

        // Fast O(M) check at verified RVA `0x118f45c` every 50 ms, plus a full `.text` scan once
        // per second in case a Steam build patch shifted `.text` offsets while preserving patterns.
        const bool hint_ready = addr::MatchesAtRvaHint(
            *text_span, addr::kVerifiedGEnginePatternRva, *gengine_hint_pat);
        if (hint_ready || ((tick + 1U) % 20U) == 0U) {
            if (addr::VerifyAndResolveStereoSites(
                    *text_span, module_end, sites, last_failed_sig)) {
                verified = true;
                break;
            }
        }
        Sleep(kPollIntervalMs);
    }

    if (!verified) {
        Log("ruling-52: pattern verification timed out or failed on '%s'; leaving Ace7Game.exe flat",
            last_failed_sig != nullptr ? last_failed_sig : "unknown");
        return 0;
    }

    const std::size_t resolved_gengine_rva = sites.gengine_global_addr - text_span->module_base;
    Log("ruling-52: SteamStub unpacked & all 4 UE 4.18 stereo patterns matched uniquely "
        "(gengine_pat=0x%zx->GEngine=0x%zx [expected 0x%zx], rect=0x%zx [expected 0x%zx], "
        "offset=0x%zx [expected 0x%zx], proj=0x%zx [expected 0x%zx])",
        sites.gengine_pattern_rva,
        resolved_gengine_rva,
        addr::kVerifiedGEngineGlobalRva,
        sites.adjust_view_rect_rva,
        addr::kVerifiedAdjustViewRectPatternRva,
        sites.calc_view_offset_rva,
        addr::kVerifiedCalcViewOffsetPatternRva,
        sites.get_proj_matrix_rva,
        addr::kVerifiedGetProjMatrixPatternRva);

    // Wait for UE 4.18 engine startup to allocate `GEngine` (`*GEngine != nullptr`).
    auto* gengine_ptr_addr =
        reinterpret_cast<std::uint8_t* volatile*>(sites.gengine_global_addr);
    std::uint8_t* gengine = nullptr;
    for (unsigned tick = 0; tick < kMaxUnpackTicks; ++tick) {
        if (g_stop_requested.load(std::memory_order_acquire)) {
            return 0;
        }
        gengine = *gengine_ptr_addr;
        if (gengine != nullptr) {
            break;
        }
        Sleep(kPollIntervalMs);
    }

    if (gengine == nullptr) {
        Log("stereo: timed out waiting for *GEngine != nullptr; leaving Ace7Game.exe flat");
        return 0;
    }

    auto* stereo_obj_slot =
        reinterpret_cast<PVOID volatile*>(gengine + addr::kUEngineStereoRenderingDeviceOffset);
    auto* stereo_ref_slot = reinterpret_cast<PVOID volatile*>(
        gengine + addr::kUEngineStereoRenderingDeviceOffset + sizeof(void*));

    if (*stereo_obj_slot != nullptr) {
        Log("stereo: GEngine+0x%zx already holds a non-null StereoRenderingDevice (%p); refusing overwrite",
            addr::kUEngineStereoRenderingDeviceOffset,
            *stereo_obj_slot);
        return 0;
    }

    // Publish the immortal reference controller at `+0xAD0` first, barrier, then atomically
    // install our clean-room 24-slot `IStereoRendering` device into `GEngine + 0xAC8`.
    *stereo_ref_slot = &g_immortal_ref_controller;
    MemoryBarrier();
    const PVOID prev =
        InterlockedCompareExchangePointer(stereo_obj_slot, &g_clean_room_device, nullptr);
    if (prev != nullptr) {
        Log("stereo: concurrent write detected at GEngine+0x%zx (%p); aborting install",
            addr::kUEngineStereoRenderingDeviceOffset,
            prev);
        return 0;
    }

    g_device_installed.store(true, std::memory_order_release);
    const math::StereoTuning cfg = CurrentTuning();
    Log("stereo: installed clean-room 24-slot IStereoRendering device at GEngine(%p)+0x%zx "
        "(sbs=%ux%u eye=%ux%u ipd=%.1fmm conv=%.1fm world_scale=%.1fx fov=%.1fdeg; F8=toggle, F9=scale)",
        static_cast<void*>(gengine),
        addr::kUEngineStereoRenderingDeviceOffset,
        cfg.sbs_width,
        cfg.sbs_height,
        cfg.eye_width,
        cfg.eye_height,
        cfg.ipd_mm,
        cfg.convergence_m,
        cfg.world_scale,
        cfg.fov_deg);

    bool prev_f8_down = false;
    bool prev_f9_down = false;
    while (!g_stop_requested.load(std::memory_order_acquire)) {
        // Re-check `*GEngine` in case engine teardown cleared it before exit.
        if (*gengine_ptr_addr == nullptr) {
            break;
        }
        PollHotkeys(prev_f8_down, prev_f9_down);
        Sleep(kPollIntervalMs);
    }
    return 0;
}

}  // namespace

math::StereoTuning CurrentTuning() noexcept {
    std::lock_guard<std::mutex> lock(g_tuning_mutex);
    return g_tuning;
}

void SetCurrentTuning(const math::StereoTuning& tuning) noexcept {
    std::lock_guard<std::mutex> lock(g_tuning_mutex);
    g_tuning = tuning;
}

void StartStereoDeviceWatcher() noexcept {
    g_stop_requested.store(false, std::memory_order_release);
    g_watcher_thread = CreateThread(nullptr, 0, &SteamStubWatcherThread, nullptr, 0, nullptr);
    if (g_watcher_thread == nullptr) {
        Log("watcher: CreateThread failed (err=%lu); leaving Ace7Game.exe flat",
            static_cast<unsigned long>(GetLastError()));
    }
}

void StopStereoDeviceWatcher(bool process_terminating) noexcept {
    g_stop_requested.store(true, std::memory_order_release);
    if (!process_terminating && g_watcher_thread != nullptr) {
        WaitForSingleObject(g_watcher_thread, 500);
        CloseHandle(g_watcher_thread);
        g_watcher_thread = nullptr;
    }
    if (g_device_installed.load(std::memory_order_acquire)) {
        Log("shutdown: paired_sbs_frames=%llu left_passes=%llu right_passes=%llu",
            static_cast<unsigned long long>(g_paired_frames.load(std::memory_order_relaxed)),
            static_cast<unsigned long long>(g_left_passes.load(std::memory_order_relaxed)),
            static_cast<unsigned long long>(g_right_passes.load(std::memory_order_relaxed)));
    }
}

}  // namespace ac7sbs
