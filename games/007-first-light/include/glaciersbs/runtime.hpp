/**
 * @file runtime.hpp
 * @brief Shared runtime configuration (`flat3d-glacier.ini`), thread-safe diagnostic logger
 *        (`Retail/flat3d-glacier.log`), `ZRenderVRDeviceDummy` activation coordinator, and
 *        Direct3D 12 `3840x1080` Full-SBS swapchain compositor interface (`#291`–`#296`).
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Architectural Credits:
 * - `OrfeasZ/ZKntSDK` (GPL-3.0-or-later) & `OrfeasZ/ZHMModSDK` (GPL-3.0)
 * - `AndrewGaspar/threshold` (MIT, Copyright (c) 2026 Andrew Gaspar)
 */

#pragma once

#include <cstdint>
#include <string>

#ifdef _WIN32
#include <windows.h>
#include <d3d12.h>
#include <dxgi1_4.h>
#endif

namespace glaciersbs {

/**
 * @brief Runtime parameters parsed from `Retail/flat3d-glacier.ini` (`#298`).
 */
struct GlacierConfig {
    /** @brief Interpupillary distance in millimetres (`40.0..=85.0`, default `64.0`). */
    float ipd_mm = 64.0f;
    /** @brief Expected Steam build ID recorded by the recipe (e.g. `"27297822"`). */
    std::string checked_build = "27297822";
    /** @brief Block non-loopback WinSock `connect`/`WSAConnect` calls (`#290` offline mode). */
    bool offline = true;
    /** @brief Full-SBS swapchain width in pixels (`3840` on Xreal One Pro 3D mode). */
    std::uint32_t sbs_width = 3840U;
    /** @brief Full-SBS swapchain height in pixels (`1080` on Xreal One Pro 3D mode). */
    std::uint32_t sbs_height = 1080U;
    /** @brief Single-eye render width in pixels (`1920`). */
    std::uint32_t eye_width = 1920U;
    /** @brief Single-eye render height in pixels (`1080`). */
    std::uint32_t eye_height = 1080U;

    /** @brief Converts `ipd_mm` into Glacier's metres representation (`0.0640f` for `64.0 mm`). */
    [[nodiscard]] constexpr float ipd_metres() const noexcept {
        return ipd_mm * 0.001f;
    }
};

/**
 * @brief Appends a timestamped diagnostic line to `Retail/flat3d-glacier.log`.
 */
void Log(const char* fmt, ...);

/** @brief Restores every `ZRenderVRDeviceDummy` vtable slot the DLL patched (rollback and unload). */
bool RestoreDummyVtableHooks() noexcept;

/**
 * @brief Returns the active immutable configuration loaded from `Retail/flat3d-glacier.ini`.
 */
[[nodiscard]] const GlacierConfig& ActiveConfig() noexcept;

/**
 * @brief Returns `true` while `ZRenderVRDeviceDummy` is active (`+0x2ae == 1`) in `stereo3d` mode
 *        (`+0x298 != 0`, `view_count == 2`).
 */
[[nodiscard]] bool IsStereo3DActive() noexcept;

/**
 * @brief Updates the shared atomic `stereo3d` active flag read by the DX12 `Present` compositor.
 */
void SetStereo3DActive(bool active) noexcept;

/**
 * @brief Returns the number of `SRenderCameraData` (`0xfac130`) invocations observed for `eye_idx`
 *        (`0` = left eye, `1` = right eye) during the most recently completed engine frame.
 */
[[nodiscard]] std::uint32_t LastFrameEyeCameraCount(std::uint32_t eye_idx) noexcept;

/**
 * @brief Installs the optional WinSock non-loopback `connect` / `WSAConnect` offline mode guard
 *        when `offline = 1` in `flat3d-glacier.ini` (`#290`).
 */
bool InstallWinsockOfflineGuard() noexcept;

/**
 * @brief Verifies all Ruling-52 Glacier signatures (RVA-first with `.text` unique-scan fallback)
 *        and installs the `ZRenderDevice::Present`, `SRenderCameraData`, and
 *        `GetApplicationOptionBool` hooks (`#294` F3 & `#296` F5).
 *
 * @return `false` if any signature fails verification; in that case zero engine hooks are enabled
 *         and `007FirstLight.exe` runs unmodified flat.
 */
[[nodiscard]] bool VerifyAndInstallGlacierHooks() noexcept;

/**
 * @brief Installs loader-side `dxgi.dll` `CreateDXGIFactory` / `CreateDXGIFactory1` and swapchain
 *        `Present` hooks for `3840x1080` Full-SBS composition and `1920x1080` borderless window
 *        aspect spoofing (`#295` F4).
 */
bool InstallDxgiSbsHooks() noexcept;

/**
 * @brief Polls edge-triggered `VK_F8` to toggle `ZRenderVRDeviceDummy` live between `stereo3d`
 *        and `cinema`/flat rendering.
 */
void PollGlacierHotkeys() noexcept;

/**
 * @brief Requests a live `stereo3d` <-> `cinema`/flat toggle on the next `ZRenderDevice::Present`
 *        tick on the engine render thread.
 */
void RequestStereoModeToggle() noexcept;

/**
 * @brief Reads `FLAT3D_LIVE_CONTROL` / `FLAT3D_LIVE_DEPTH` once at plugin start, applies the saved
 *        launch depth, and takes the first control-record sample (`SPEC.md` M41, ruling 79).
 *
 * Call once, before `ApplyDummyMode` first runs, so the game's last depth survives a relaunch.
 */
void InitLiveControlFromEnvironment() noexcept;

/**
 * @brief Reads the per-game `flat3d-live 1` control record at most once every
 *        [`live::kPollIntervalMs`] and applies any newer depth, 3D switch or SBS switch
 *        (`SPEC.md` M41).
 *
 * Called from the present loop; uses a fixed stack buffer so it never allocates on the draw path.
 * `sbs=0` cannot be honoured live on the fixed `3840x1080` Glacier swapchain, so it logs once that
 * SBS off requires a restart and keeps SBS (`M40`).
 */
void PollLiveControl() noexcept;

/**
 * @brief Returns the eye separation in metres the route should write to `ZRenderVRDeviceDummy`
 *        (`+0x10` / `+0x14`), from the live control record's depth (or the saved launch depth).
 */
[[nodiscard]] float LiveSeparationMetres() noexcept;

#ifdef _WIN32
/**
 * @brief Registers a `1920x1080` (`eye_width x eye_height`) D3D12 eye color surface observed
 *        during stereo rendering so `IDXGISwapChain::Present` can composite left (`[0..1920)`)
 *        and right (`[1920..3840)`) halves if Glacier's mirror pass draws only one eye (`#295`).
 */
void RegisterEyeRenderTarget(std::uint32_t eye_index,
                             ID3D12Resource* resource,
                             D3D12_RESOURCE_STATES state) noexcept;
#endif

}  // namespace glaciersbs
