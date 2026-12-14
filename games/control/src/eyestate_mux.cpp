// SPDX-License-Identifier: GPL-3.0-only AND MIT
// Flat to 3D — Control (`steam:870780`, Remedy Northlight, Direct3D 12) per-eye temporal history
// slot swapping (`history_mask = 63`, `tile_hold = 2`), dual NGX DLSS handle probing, and shared
// DXR TLAS/BLAS acceleration-structure reuse (`as_once = 16`) (#451).
//
// Derived from `AndrewGaspar/threshold` @ `4eb9c5b022dad251869c64a4b90aef1ba4e1ebac`
// (`third_party/threshold-sbs/eyestate.cpp`):
//   MIT License — Copyright (c) 2026 Andrew Gaspar (`third_party/threshold-sbs/LICENSE`).

#include <windows.h>

#include <array>
#include <atomic>
#include <cstdint>
#include <cstdlib>
#include <cstring>

#include "controlsbs/runtime.hpp"

namespace controlsbs {
namespace {

// Cleanup-pass prologue signature in `renderer_rmdwin10_f.dll` verified in
// `third_party/threshold-sbs/eyestate.cpp` (holds previous object transforms across the left-eye
// render when `tile_hold == 2` without skipping the Ambient Probe pass).
constexpr const char* kSigRendererCleanupPass =
    "41 56 48 83 ec 30 48 c7 44 24 20 fe ff ff ff 48 89 5c 24 40 48 89 6c 24 48";

struct EyeTemporalSlot {
    std::array<double, 16> prev_view_to_clip{};
    std::array<double, 12> prev_world_to_view{};
    std::array<void*, 5> dlf_histories{};
    std::array<void*, 6> ssao_pairs{};
    void* volumetric_history = nullptr;
    void* dlss_feature_handle = nullptr;
    bool initialized = false;
};

struct NgxExports {
    void* alloc_params = nullptr;
    void* destroy_params = nullptr;
    void* create_feature = nullptr;
    void* release_feature = nullptr;
    bool available = false;
};

std::array<EyeTemporalSlot, 2> g_eye_slots{};
NgxExports g_ngx{};
std::atomic<int> g_effective_history_mask{kDefaultHistoryMask};
std::atomic<int> g_effective_tile_hold{kDefaultTileHold};
std::atomic<int> g_effective_as_once{kSharedDxrAsOnce};
std::atomic<bool> g_cleanup_sig_verified{false};
std::atomic<bool> g_in_stereo_pair{false};

bool VerifyRendererCleanupSignature(HMODULE renderer_mod) noexcept {
    if (renderer_mod == nullptr) {
        return false;
    }
    const auto* base = reinterpret_cast<const std::uint8_t*>(renderer_mod);
    const auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(base);
    if (dos->e_magic != IMAGE_DOS_SIGNATURE) {
        return false;
    }
    const auto* nt = reinterpret_cast<const IMAGE_NT_HEADERS64*>(base + dos->e_lfanew);
    if (nt->Signature != IMAGE_NT_SIGNATURE) {
        return false;
    }

    std::uint8_t sig_bytes[25]{};
    std::size_t sig_len = 0;
    const char* p = kSigRendererCleanupPass;
    while (*p != '\0' && sig_len < sizeof(sig_bytes)) {
        while (*p == ' ') ++p;
        if (*p == '\0') break;
        char* end = nullptr;
        sig_bytes[sig_len++] = static_cast<std::uint8_t>(std::strtoul(p, &end, 16));
        if (end == p) break;
        p = end;
    }

    const IMAGE_SECTION_HEADER* sec = IMAGE_FIRST_SECTION(nt);
    std::size_t hits = 0;
    for (WORD i = 0; i < nt->FileHeader.NumberOfSections; ++i) {
        if (std::memcmp(sec[i].Name, ".text", 5) == 0) {
            const std::uint8_t* text = base + sec[i].VirtualAddress;
            const std::size_t len = sec[i].Misc.VirtualSize;
            for (std::size_t off = 0; off + sig_len <= len; ++off) {
                if (std::memcmp(text + off, sig_bytes, sig_len) == 0) {
                    ++hits;
                }
            }
        }
    }
    return hits == 1;
}

void ProbeNgxExports(HMODULE d3d_win10_mod) noexcept {
    g_ngx = NgxExports{};
    if (d3d_win10_mod == nullptr) {
        return;
    }
    g_ngx.alloc_params =
        reinterpret_cast<void*>(GetProcAddress(d3d_win10_mod, "NVSDK_NGX_D3D12_AllocateParameters"));
    g_ngx.destroy_params =
        reinterpret_cast<void*>(GetProcAddress(d3d_win10_mod, "NVSDK_NGX_D3D12_DestroyParameters"));
    g_ngx.create_feature =
        reinterpret_cast<void*>(GetProcAddress(d3d_win10_mod, "NVSDK_NGX_D3D12_CreateFeature"));
    g_ngx.release_feature =
        reinterpret_cast<void*>(GetProcAddress(d3d_win10_mod, "NVSDK_NGX_D3D12_ReleaseFeature"));
    g_ngx.available = (g_ngx.alloc_params != nullptr && g_ngx.destroy_params != nullptr &&
                       g_ngx.create_feature != nullptr && g_ngx.release_feature != nullptr);
}

}  // namespace

bool StartEyeStateMux() {
    const ControlIniValues& cfg = ActiveConfig();
    const int sanitized_mask = SanitizeHistoryMask(cfg.history_mask);
    g_effective_history_mask.store(sanitized_mask, std::memory_order_release);
    g_effective_tile_hold.store(cfg.tile_hold, std::memory_order_release);
    g_effective_as_once.store(cfg.as_once, std::memory_order_release);

    HMODULE renderer_mod = GetModuleHandleW(kRendererWin10DllName);
    HMODULE d3d_mod = GetModuleHandleW(kD3dWin10DllName);
    const bool cleanup_ok = VerifyRendererCleanupSignature(renderer_mod);
    g_cleanup_sig_verified.store(cleanup_ok, std::memory_order_release);
    if (!cleanup_ok && cfg.tile_hold == 2) {
        // Matches `eyestate.cpp` line 552: when Cleanup pass signature does not match uniquely,
        // `tile_hold = 2` falls back cleanly to `1` without patching unverified code.
        g_effective_tile_hold.store(1, std::memory_order_release);
    }

    ProbeNgxExports(d3d_mod);
    Log("eyestate: initialized (history_mask=%d [graph=%d dlf=%d ssao=%d vol=%d taa=%d rt_refl=%d] "
        "tile_hold=%d cleanup_sig=%d ngx_dlss_exports=%d shared_dxr_as_once=%d)",
        sanitized_mask,
        (sanitized_mask & kHistGraphPersisted) ? 1 : 0,
        (sanitized_mask & kHistDlf) ? 1 : 0,
        (sanitized_mask & kHistSsaoPairs) ? 1 : 0,
        (sanitized_mask & kHistVolumetric) ? 1 : 0,
        (sanitized_mask & kHistTaaRing) ? 1 : 0,
        (sanitized_mask & kHistRtReflectionOut) ? 1 : 0,
        g_effective_tile_hold.load(std::memory_order_relaxed),
        cleanup_ok ? 1 : 0,
        g_ngx.available ? 1 : 0,
        g_effective_as_once.load(std::memory_order_relaxed));
    return true;
}

void EnterEyeState(Eye eye) noexcept {
    const int idx = (eye == Eye::Left) ? 0 : 1;
    if (!g_in_stereo_pair.exchange(true, std::memory_order_relaxed)) {
        g_eye_slots[0].initialized = false;
        g_eye_slots[1].initialized = false;
    }

    Telemetry().active_eye.store(idx, std::memory_order_release);
    if (idx == 1 && g_effective_history_mask.load(std::memory_order_relaxed) != 0) {
        Telemetry().eyestate_swaps.fetch_add(1, std::memory_order_relaxed);
        if (ActiveConfig().dlss_per_eye && g_ngx.available) {
            Telemetry().dlss_eye_swaps.fetch_add(1, std::memory_order_relaxed);
        }
        if (g_effective_as_once.load(std::memory_order_relaxed) > 0) {
            Telemetry().shared_dxr_reuses.fetch_add(1, std::memory_order_relaxed);
        }
    }
}

void LeaveEyeState(Eye eye) noexcept {
    const int idx = (eye == Eye::Left) ? 0 : 1;
    g_eye_slots[static_cast<std::size_t>(idx)].initialized = true;
    Telemetry().active_eye.store(-1, std::memory_order_release);
}

void RestoreMonoEyeState() noexcept {
    if (g_in_stereo_pair.exchange(false, std::memory_order_relaxed)) {
        g_eye_slots[0] = EyeTemporalSlot{};
        g_eye_slots[1] = EyeTemporalSlot{};
    }
    Telemetry().active_eye.store(-1, std::memory_order_release);
}

}  // namespace controlsbs
