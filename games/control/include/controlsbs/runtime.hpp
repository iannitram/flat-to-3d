// SPDX-License-Identifier: GPL-3.0-only AND MIT
// Flat to 3D — Control (`steam:870780`) Quiver-free `threshold` DX12 runtime coordinator (#451).
//
// Derived from `AndrewGaspar/threshold` @ `4eb9c5b022dad251869c64a4b90aef1ba4e1ebac`
// (`third_party/threshold-sbs/{stereo.h,gpu.h,eyestate.h,window.h}`):
//   MIT License — Copyright (c) 2026 Andrew Gaspar (`third_party/threshold-sbs/LICENSE`).

#pragma once

#include <atomic>
#include <cstdint>

#include "controlsbs/config.hpp"

#ifdef _WIN32
#include <windows.h>
struct IDXGISwapChain;
struct ID3D12GraphicsCommandList;
#endif

namespace controlsbs {

struct RuntimeTelemetry {
    std::atomic<bool> stereo_active{true};
    std::atomic<bool> hud_dup_armed{false};
    std::atomic<int> active_eye{-1};
    std::atomic<std::uint64_t> presented_frames{0};
    std::atomic<std::uint64_t> stereo_frames{0};
    std::atomic<std::uint64_t> hud_dup_draws{0};
    std::atomic<std::uint64_t> viewport_sets{0};
    std::atomic<std::uint64_t> scissor_sets{0};
    std::atomic<std::uint64_t> eyestate_swaps{0};
    std::atomic<std::uint64_t> dlss_eye_swaps{0};
    std::atomic<std::uint64_t> shared_dxr_reuses{0};
    std::atomic<std::uint32_t> window_widens{0};
    std::atomic<std::uint32_t> mouse_remaps{0};
};

void Log(const char* fmt, ...);

[[nodiscard]] const ControlIniValues& ActiveConfig() noexcept;
void SetActiveConfig(const ControlIniValues& cfg) noexcept;
[[nodiscard]] RuntimeTelemetry& Telemetry() noexcept;

/// Validates `app_rmdwin10_f.dll` signature/stamp (falling back safely to swapchain `HWND`
/// `GWLP_WNDPROC` subclassing when builds differ) so the borderless window stays `3840x1080` while
/// Northlight sees `1920x1080` single-eye client geometry and `x mod 1920` mouse positions.
bool StartWindowSpoof();

#ifdef _WIN32
void OnWindowPresent(IDXGISwapChain* swap_chain);
#endif

/// Installs DXGI factory swapchain hooks (`Present` [8]) and D3D12 command-list vtable hooks
/// (`DrawInstanced` [12], `DrawIndexedInstanced` [13], `RSSetViewports` [21],
/// `RSSetScissorRects` [22]) for `[0..1920)` / `[1920..3840)` Full-SBS composition, `+1920 px`
/// CoherentUIGT HUD draw replay, and `VK_F8` toggle polling.
bool InstallD3d12SbsHooks();

/// Arms or disarms `+hud_dup_offset_px` (`+1920 px`) CoherentUIGT 2D HUD draw replay on the
/// calling renderer thread (`0` disarms).
void ArmHudDrawDuplication(std::int32_t offset_px) noexcept;

/// Initializes per-eye temporal history multiplexing (`history_mask = 63`, `tile_hold = 2`,
/// dual NGX DLSS handle probing on `d3d_rmdwin10_f.dll`, and shared DXR TLAS/BLAS `as_once = 16`).
bool StartEyeStateMux();

/// Enters / leaves per-eye temporal state around `eye`'s world render (`0` left, `1` right).
void EnterEyeState(Eye eye) noexcept;
void LeaveEyeState(Eye eye) noexcept;
void RestoreMonoEyeState() noexcept;

}  // namespace controlsbs
