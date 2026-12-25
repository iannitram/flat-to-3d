/**
 * @file sbs_compositor.hpp
 * @brief Direct3D 12 `IDXGISwapChain::Present` `3840x1080` Full-SBS backbuffer compositor,
 *        Halton(2,3) temporal history accumulator, and `1920x1080` borderless window aspect spoofer.
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Provenance & Credits:
 * - AndrewGaspar/threshold @ 4eb9c5b022dad251869c64a4b90aef1ba4e1ebac (MIT, Andrew Gaspar):
 *   D3D12 command-list ring + `CopyTextureRegion` `[0..1920)` / `[1920..3840)` swapchain placement
 *   (`gpu.cpp`) and `WM_SIZE` / mouse-coordinate `1920x1080` window aspect spoofing (`window.cpp`).
 * - howesjamie5-code/SM2VR @ f5f99d102224ce16fe8d6cd281f20b3aed3a965d (GPL-3.0, based on SpidyVR):
 *   Proton-compatible hidden-window D3D12 swapchain vtable discovery (`render_probe.cpp`) and
 *   command-list barrier state tracking (`eye_capture.cpp`).
 * - lecutis7of9/HEROVR @ 5d0fc4f78cc604095073ad359789a22977a298e9 (v0.0.83, GPL-3.0):
 *   zero-RVA 88% temporal history accumulation (`eye_taa.hpp`).
 */

#pragma once

#include "sm2sbs/config.hpp"

#include <d3d12.h>
#include <dxgi1_4.h>
#include <cstdint>

namespace sm2sbs {

/**
 * @brief Intercepts D3D12 command submission and `IDXGISwapChain::Present` to pack left and right
 *        `1920x1080` off-screen eye textures into the `3840x1080` backbuffer for Xreal One Pro.
 */
class SbsCompositor {
public:
    static SbsCompositor& instance() noexcept;

    /** @brief Installs synchronous early Win32 monitor/window spoofs before window/DXGI init. */
    void install_early_window_hooks(const Config& cfg) noexcept;

    /** @brief Discovers D3D12/DXGI vtables (Proton-compatible) and installs Present/queue hooks. */
    bool start(const Config& cfg, uintptr_t game_base, size_t game_image_size) noexcept;

    /** @brief Registers or updates the engine-owned `ID3D12Resource*` color texture for `eye_index`. */
    void register_eye_texture(unsigned eye_index, ID3D12Resource* resource) noexcept;

    /** @brief Registers the live Coherent Gameface UI `ID3D12Resource*` unwrapped from `0xc2c7c10 + 0x1f8`. */
    void register_coherent_ui_texture(ID3D12Resource* resource) noexcept;

    /** @brief Notifies the compositor whether `primary + 0x13f8 == 0` (`eye[1]` already bakes `1x` Coherent UI). */
    void set_primary_rested(bool rested) noexcept;

    /** @brief Marks that both left and right eye views were submitted for `frame_number`. */
    void notify_stereo_pair_submitted(uint64_t frame_number) noexcept;

    /** @brief Switches between automatic 2D pass-through (videos/menus) and 3D SBS gameplay. */
    void set_auto_2d(bool enabled) noexcept;

    /** @brief True when the compositor shows the game's own (mono) frame: force-2D, or auto-2D without force-3D. */
    bool showing_2d() const noexcept;

    /** @brief Restores subclassed `WNDPROC` and drains GPU fence work before shutdown. */
    void stop() noexcept;

    /** @brief Count of `3840x1080` Full-SBS frames composited into `Present`. */
    uint64_t composited_frames() const noexcept;

private:
    SbsCompositor() = default;
};

} // namespace sm2sbs
