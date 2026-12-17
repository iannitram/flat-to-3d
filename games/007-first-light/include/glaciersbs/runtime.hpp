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
    /** @brief Expected Steam build ID recorded by the recipe (e.g. `"27382578"`). */
    std::string checked_build = "27382578";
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

    /**
     * @brief Live stereo-gate step (#294): 0 = read-only gate log, 1 = layer-1 render gate writes,
     *        2 = also camera nodes for both eyes and the scene view bound to the 2-slice swapchain,
     *        3 = also shift eye 1 by `smoke_shift_m` for a parallax smoke test.
     *        4 = gates closed, two mono scene passes in one RenderViewports call (extra pass into the dummy
     *            swapchain texture, same camera); 5 = as 4 with the extra pass's camera moved by `smoke_shift_m`
     *            along its right vector (restored after the pass); 6 = stereo pair: left/right eye passes at
     *            -/+ IPD/2 with an off-axis projection (convergence_m) into eye_width x eye_height targets.
     */
    std::uint32_t gate_stage = 0U;
    /** @brief Eye-1 shift in metres used only by gate step 3 (smoke test; default 0.30). */
    float smoke_shift_m = 0.30f;
    /** @brief Two-pass debug only: D3D12 state the extra-pass texture is in at Present (default RENDER_TARGET). */
    std::uint32_t debug_src_state = 4U;
    /** @brief Two-pass debug: 0 = extra pass before the normal pass, 1 = after it (view fields restored). */
    std::uint32_t two_pass_order = 0U;
    /** @brief Test runs only: keep the game unpaused without window focus (see sbs_present.cpp). */
    bool test_keep_focus = false;
    /** @brief Stage 6: distance (metres) with zero disparity (off-axis projection shift). */
    float convergence_m = 2.0f;
    /** @brief Stage 6 test: skip the normal pass's scene traversal (the HUD-only frame experiment). */
    bool skip_normal_scene = false;
    /** @brief Stage 6: the game's normal pass renders the left eye (camera at -IPD/2), one extra pass the right eye. */
    bool main_is_left = false;
    /** @brief With main_is_left, what the right half shows over the right eye: 0 = the UI target (as before),
     *  1 = nothing (no HUD), 2 = the UI cut out of the game's frame where it differs from the HUD-less colour that
     *  the game hands to FidelityFX frame generation, 3 = debug: the UI target's alpha, 4 = debug: the HUD-less colour. */
    std::uint32_t right_ui = 0U;
    /** @brief Resize the game window to sbs_width x sbs_height on a monitor that large (off: leave it to the game). */
    bool sbs_window = true;
    /** @brief Tell the game an sbs_width x sbs_height window or monitor is eye_width x eye_height (16:9 render). */
    bool spoof_eye_size = false;
    /** @brief With spoof_eye_size: the real swapchain is sbs_width x sbs_height; the game is handed eye-size textures
     *  of ours as its back buffers (GetBuffer, GetDesc, ResizeBuffers wrapped), and Present draws each eye at full
     *  size into the real one. */
    bool own_sbs = false;
    /** @brief With skip_normal_scene: hand back a zeroed traversal result instead of the last real one. */
    bool skip_rect_zero = false;
    /** @brief With skip_normal_scene: run the normal pass with the camera lifted this many metres instead (0 = skip). */
    float normal_lift_m = 0.0f;
    /** @brief Stage 6: draw the eye pair over the backbuffer (0 shows the game's own frame). */
    bool pair_composite = true;
    /** @brief Stage 6: composite with a pixel shader (eye + HUD layer) instead of plain copies. */
    bool composite_shader = false;
    /** @brief Stage 6 TAA test: set view byte +0xab during the eye passes. */
    bool eye_view_reset = false;
    /** @brief Stage 6: per-eye ZRenderView clones (0 off, 1 copy every frame, 2 copy once and keep). */
    std::uint32_t eye_view_clone = 0U;
    /** @brief Stage 6: when Present comes twice per frame on one back buffer index, composite only on the second. */
    bool composite_repeat_only = false;
    /** @brief Hook depth-stencil view creation and depth clears (clear counts in the frame-rate log). */
    bool depth_clear_hooks = false;
    /** @brief With skip_normal_scene: clear depth targets of hud_depth_w x hud_depth_h to hud_depth_value. */
    bool hud_depth_clear = false;
    std::uint32_t hud_depth_w = 0U;
    std::uint32_t hud_depth_h = 0U;
    float hud_depth_value = 1.0f;
    /** @brief Composite the UI pass's own target (found by the draw probe) with its alpha, not the backbuffer. */
    bool hud_from_ui = false;
    /** @brief Skip draws into the UI pass's target that have a depth buffer bound (world-space UI, the bands). */
    std::uint32_t skip_ui_depth_draws = 0U;
    /** @brief Skip draws into the UI target with this many vertices/indices or more (0 = off). */
    std::uint32_t skip_ui_min_count = 0U;
    /** @brief Only those without a depth buffer bound. */
    bool skip_ui_min_count_no_depth = false;
    /** @brief Draw probe: hook pipeline creation, render targets and draws; log draws per pixel shader hash. */
    bool draw_probe = false;
    /** @brief Draw probe statistics and logs (off = only the skip rules run, for frame-rate runs). */
    bool draw_stats = true;
    /** @brief Draw probe: the target size whose draws are listed one by one. */
    std::uint32_t draw_log_w = 1920U;
    std::uint32_t draw_log_h = 1200U;
    /** @brief Skip draws with these pixel shader hashes (0 = unused), only into skip_rt_w x skip_rt_h if set. */
    std::uint64_t skip_ps_hash[16]{};
    /** @brief Skip draws made under GPU events (PIX markers) whose name contains one of these. */
    char skip_event[4][40]{};
    /** @brief Apply skip_ps_hash only to draws without a depth buffer bound. */
    bool skip_ps_no_depth_only = false;
    /** @brief Pixel shader hashes whose draws are skipped with or without a depth buffer bound. */
    std::uint64_t skip_ps_any[8]{};
    std::uint32_t skip_rt_w = 0U;
    std::uint32_t skip_rt_h = 0U;
    /** @brief Which clears of that size to replace, numbered from 0 after each Present (bit n = clear n). */
    std::uint32_t hud_depth_mask = 0U;
    /** @brief GPU capture (Present): read the eye textures back every N presents (0 = off). */
    std::uint32_t capture_every = 0U;
    /** @brief GPU capture: also write full-size eye/HUD/output dumps every N captures (0 = only on a trigger). */
    std::uint32_t capture_full_every = 0U;
    /** @brief GPU capture: full dump when an eye's detail drops below this share of its recent median (0 = off). */
    float capture_trigger = 0.0f;
    /** @brief GPU capture: most full dumps per run. */
    std::uint32_t capture_full_max = 40U;
    /** @brief GPU capture output folder (Windows path; empty = Retail\\flat3d-cap). */
    char capture_dir[260]{};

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

/** @brief Full path of a file next to the game exe (`Retail/`). */
[[nodiscard]] std::wstring RetailFilePath(const wchar_t* name);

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
 * @brief Returns the number of `SRenderCameraData` (`0xfac760`) invocations observed for `eye_idx`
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
/** @brief The game's D3D12 device, once its direct queue was seen (nullptr before). */
/** @brief Two-pass debug: the engine texture (ZRenderTexture2D*) the extra scene pass rendered into, or nullptr. */
[[nodiscard]] void* DebugExtraPassTexture() noexcept;

/** @brief Stage 6: the engine texture (ZRenderTexture2D*) of eye 0 (left) or 1 (right), or nullptr. */
[[nodiscard]] void* StereoEyeTexture(std::uint32_t eye) noexcept;

/** @brief Stage 6: convergence as an image shift per eye in pixels (left eye moves left, right eye right). */
[[nodiscard]] int StereoConvergenceShiftPx() noexcept;

/** @brief Test input for live runs without focus: hold `vk` (0 = release) on the DI keyboard and GetAsyncKeyState. */
void SetInjectedTestKey(UINT vk) noexcept;

/** @brief Test input: hold pad 0's right stick X at `rx` (0 = release) through XInputGetState. */
void SetInjectedTurn(int rx) noexcept;

/** @brief Stage 6 capture log: eye passes since the last call (reset to 0); `cam` = left-eye camera position xyz and
 *         quaternion xyzw before the eye offset. */
std::uint32_t StereoFrameStats(float cam[7]) noexcept;

/** @brief Eye passes run since the last StereoFrameStats call (not reset). */
std::uint32_t StereoEyePassesPending() noexcept;

/** @brief Test input: add `dx` to every DirectInput mouse X read (0 = stop). */
void SetInjectedMouseTurn(int dx) noexcept;

[[nodiscard]] ID3D12Device* CapturedD3D12Device() noexcept;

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
