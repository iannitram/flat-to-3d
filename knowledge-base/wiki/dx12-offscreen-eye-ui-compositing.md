---
title: DX12 Offscreen-Eye + Coherent UI Alpha Compositing in Full-SBS 3D
date: 2026-12-14
engine:
  - insomniac-engine
  - custom-dx12-offscreen-views
api:
  - directx-12
  - dxgi
  - vkd3d-proton
ui-middleware:
  - coherent-gameface
  - html5-offscreen-ui
  - 2d-overlay-render-target
game-types:
  - third-person-action
  - open-world
  - native-dual-eye-hook
  - offscreen-view-stereo
display:
  - xreal-one-pro
  - full-sbs-3840x1080
  - steamos-desktop
  - proton
symptoms:
  - invisible-boot-menu
  - invisible-pause-menu
  - missing-hud
  - black-opening-videos
  - 2d-3d-montage-flicker
  - menu-half-swap
  - duplicate-present
  - aspect-ratio-squeeze
  - frustum-dedraw-culling
fix-pattern:
  - resource-barrier-ui-probe
  - premultiplied-alpha-sbs-blend
  - idempotent-mono-video-copy
  - fullscreen-triangle-pso
---

# DX12 Offscreen-Eye + Coherent UI Alpha Compositing in Full-SBS 3D

## Tags

| Category | Tags |
|---|---|
| **Engine** | `insomniac-engine`, `custom-dx12-offscreen-views` |
| **API** | `directx-12`, `dxgi`, `vkd3d-proton` |
| **UI Middleware** | `coherent-gameface`, `html5-offscreen-ui`, `2d-overlay-render-target` |
| **Game Types** | `third-person-action`, `open-world`, `native-dual-eye-hook`, `offscreen-view-stereo` |
| **Display** | `xreal-one-pro`, `full-sbs-3840x1080`, `steamos-desktop`, `proton` |
| **Symptoms** | `invisible-boot-menu`, `invisible-pause-menu`, `missing-hud`, `black-opening-videos`, `2d-3d-montage-flicker`, `menu-half-swap`, `duplicate-present`, `aspect-ratio-squeeze`, `frustum-dedraw-culling` |
| **Fix Patterns** | `resource-barrier-ui-probe`, `premultiplied-alpha-sbs-blend`, `idempotent-mono-video-copy`, `fullscreen-triangle-pso` |

---

## Symptoms

When injecting native dual-eye offscreen views (`1920x1080` left + `1920x1080` right) into a DX12 game on a `3840x1080` Full-SBS display:

1. **Black opening videos, invisible boot menu, invisible pause menu, missing HUD:** Replacing the swapchain `backbuffer` in `IDXGISwapChain::Present` with `eye[0]` and `eye[1]` erases everything the engine only draws onto the main view / backbuffer (pre-rendered intro videos and Coherent Gameface HTML5 UI).
2. **Why `auto_2d` (static-camera pass-through) fails on menus:**
   - **Boot-menu montage flicker (`2d-3d-montage-flicker`):** Animated title-screen montages mix moving cameras, slow-drifting cameras, and static cuts, causing camera-motion heuristics to oscillate between flat 2D and 3D SBS — and stripping 3D depth from title-screen characters.
   - **Menu half-swap (`[RIGHT | LEFT]`) on duplicate `Present`:** Copying a `1920x1080` pillarboxed menu (`[960..2880)`) out of `backbuffer` in-place is *not idempotent*. If `vkd3d-proton` or the game invokes `Present` twice on the same backbuffer, pass 1 turns `[BLACK | LEFT | RIGHT | BLACK]` into `[LEFT | RIGHT | LEFT | RIGHT]`, and pass 2 reads `[960..2880)` = `[RIGHT | LEFT]` and writes `[RIGHT | LEFT | RIGHT | LEFT]`.
   - **Edge clipping:** UI panels slightly wider than the centered `1920` crop get clipped on the left/right edges.

---

## Root Cause

Engines using offscreen `ViewContext`s + **Coherent Gameface** (such as Insomniac's PC ports) render:
- **3D world views** into per-eye offscreen color targets (`eye[0]`, `eye[1]`), without UI or pre-rendered video.
- **Coherent Gameface UI** into its own `1920x1080` `DXGI_FORMAT_R8G8B8A8_UNORM` (`fmt=28`) offscreen render target with **premultiplied alpha**, then composite it over the main view before `Present`.
- **Opening videos / flat fallback frames** into a separate `1920x1080` `R8G8B8A8_UNORM` opaque render target before `Present`.

Because both intermediate textures already exist on the GPU before `Present`, we never need to scrape or toggle the swapchain `backbuffer` in-place.

---

## Discovery Playbook

When porting to a new DX12 game with missing UI/HUD/videos:

1. **Hook `ID3D12GraphicsCommandList::ResourceBarrier` (vtable slot `26`):**
   - Filter for transitions where `StateBefore == D3D12_RESOURCE_STATE_RENDER_TARGET` and `(StateAfter & (PIXEL_SHADER_RESOURCE | GENERIC_READ | COPY_SOURCE)) != 0`.
   - Exclude your known `eye[0]` / `eye[1]` resources.
   - Match `D3D12_RESOURCE_DIMENSION_TEXTURE2D` with `Width == eye_width`, `Height == eye_height` (`1920x1080`), and `R8G8B8A8_UNORM` / `R8G8B8A8_UNORM_SRGB` / `B8G8R8A8_UNORM`.
2. **Run a one-shot `D3D12_HEAP_TYPE_READBACK` alpha histogram + downsampled BMP dump:**
   - Snapshot up to 8 candidates, copy via a command ring into `D3D12_HEAP_TYPE_READBACK`, wait on the fence, and count `a == 0`, `0 < a < 255`, `a == 255`, and non-black RGB pixels.
   - **UI overlay signature:** predominantly transparent (`a == 0` high, `0 < a < 255` non-zero, `nonblack > 0`) — in Spider-Man 2, `cand[0]` had `a0=1506234, aMid=557360, a255=10006, nonblack=435796` and showed the unclipped Coherent Gameface menu on transparent black.
   - **Mono video / flat frame signature:** completely opaque (`a255 == width * height`) — in Spider-Man 2, `cand[1]` had `a255=2073600, nonblack=2073600`.
3. **Keep tracking `StateAfter` in `hk_resource_barrier`** for both `g_ui_tex` and `g_mono_tex` so `hk_present` always transitions from the texture's exact live state.

---

## Production Fix

1. **3D + UI Alpha-Blend Pass (`UiBlendPass`):**
   - Compile a minimal HLSL `vs_5_0` / `ps_5_0` shader with `D3DCompile` (3-vertex fullscreen triangle from `SV_VertexID`, no vertex buffer needed):
     ```hlsl
     float4 ps_main(VSOut i) : SV_Target {
         float4 e = eye_tex.Sample(samp, i.uv);
         float4 u = ui_tex.Sample(samp, i.uv);
         return float4(e.rgb * (1.0 - u.a) + u.rgb, 1.0); // premultiplied alpha over eye
     }
     ```
   - Create a 1-table root signature (`t0..t1` SRV table + static point clamp sampler `s0`), a single-RTV PSO, a 1-slot `RTV` heap, and a 4-slot shader-visible `CBV_SRV_UAV` heap (`(eye0, ui_tex)` at slots `0..1`, `(eye1, ui_tex)` at slots `2..3`).
   - Normalize `_TYPELESS` and `_UNORM_SRGB` view formats to `_UNORM` (`unorm_view_format`) for both the RTV and SRVs so `CreateShaderResourceView` succeeds on typeless textures and no double-gamma shift occurs.
   - In `hk_present`, draw the fullscreen triangle into viewport `[0, 0, half_w, h]` for `eye0 + ui_tex` and `[half_w, 0, half_w, h]` for `eye1 + ui_tex`. Both eyes get full 3D world depth while all Coherent menus and HUD float cleanly at `~0 px` screen disparity.
2. **Idempotent Opening Videos (`g_mono_tex`):**
   - Before the primary 3D camera first moves (`!g_ever_moved`), copy `g_mono_tex` (`cand[1]`) into both `[0..half_w)` and `[half_w..2*half_w)` of `backbuffer`. Because the source is `g_mono_tex` (not `backbuffer`), duplicate `Present` calls are 100% idempotent.

---

## Related Pitfalls & Guardrails

1. **Never apply post-process `bloom_gates` offsets to a camera `Descriptor` (`frustum-dedraw-culling`):**
   - Zeroing `+0x1e0..+0x358` on the `0x440`-byte camera `Descriptor` corrupts frustum culling planes / derived matrices and causes buildings and characters to dedraw out to the skybox at select angles. Only apply `suppress_mono_lens_fx` to the post-process `view_desc` in `display_setup`.
2. **Normalize horizontal frustum tangents (`aspect-ratio-squeeze`):**
   - If the game's main view runs at `21:9` (`FullscreenWidth=2560`, `aspect=2.370`), clamp/recompute each eye's `[left, right]` tangents around `0.5 * (left + right)` using `eye_width / eye_height` (`16:9` = `1.778`) and set `FullscreenWidth=1920`, `ForcedAspectRatio=0`.
3. **Avoid `vkd3d-proton` `Present` race & `g_gpu_lock` deadlock:**
   - Release `g_gpu_lock` after snapshotting `ComPtr<ID3D12Resource>` handles and before calling `g_ring.wait(g_ring.next_fence)` (otherwise `hk_execute_command_lists` / `hk_resource_barrier` contends on the lock).
   - Wait on `g_ring.next_fence` *before* calling `g_orig_present` so `vkd3d-proton` never presents a half-copied or stale flat backbuffer.
4. **Invalidate cached UI `ComPtr<ID3D12Resource>` handles on render-target recreation:**
   - Toggling V-Sync, resolution, or display options causes the engine to destroy and recreate its D3D12 render targets. Keep a `g_ui_tex` reference only while eye textures stay unchanged and `g_ui_tex` keeps transitioning in `ResourceBarrier`; reset `g_ui_tex` / `g_mono_tex` whenever eye targets are replaced or `g_ui_tex` goes untouched for `> 30` frames so the menu never freezes on a retired texture.
5. **Pre-Present shader-quad clears on triple-buffered Coherent RTs (`idx_draws == 1` vs `ClearRenderTargetView`):**
   - Some DX12 engines wipe Coherent Renoir's `1920x1080` `RGBA8` overlay targets *after* in-engine tonemapping and *before* `IDXGISwapChain::Present` using a **1-quad indexed clear shader (`DrawIndexedInstanced`, `idx_draws == 1`)** rather than `ID3D12GraphicsCommandList::ClearRenderTargetView`.
   - Sampling those targets at `Present` time sees `(0, 0, 0, 0)`, and snapshotting on `draws_since_clear > 0` inside `hk_resource_barrier` (`RENDER_TARGET -> GENERIC_READ`) will capture the 1-quad clear itself. Require `indexed_draws >= 4` (or `instanced_draws >= 2`) per command list before recording `cl->CopyResource(g_ui_snap_tex, src)`, and never let an unverified snapshot override a populated `g_ui_tex`.
6. **Xwayland fractional scaling (`1.5x` -> `5760x1620` logical HWND) & multi-tap compositor FXAA cost:**
   - When an internal panel uses `1.5x` Wayland scaling, Xwayland exposes a `3840x1080` Full-SBS external output to X11 clients as a `5760x1620` (`9.33M` px) client window. Capping the DXGI/Vulkan swapchain to `3840x1080` inside that `5760x1620` X11 window clips to the top-left `2/3 x 2/3` without viewport scaling, while running 12-step FXAA 3.11 across `9.33M` pixels costs ~11 ms/frame (`-18 fps`). Default `UiBlendPass` to a 2-tap bilinear/point fast PSO (`compositor_fxaa = false`) while keeping the swapchain matched to the X11 client rect.
7. **UI-only primary-view submission vs fully disabling the primary view:**
   - When offscreen stereo eye views (`index = -1`, `kind = 2`) skip the engine's post-tone UI overlay composite (`view_index >= 0` gate), disabling the primary view outright (`renders = 0`) eliminates the 3rd 3D scene pass (`+60%` FPS) but stops refreshing the Coherent `"Srgb Overlay Target"` and ages out primary-view transient SRV tables.
   - Instead, keep the primary view active (`renders = 1`), strip 3D scene/frustum/shadow/lighting bits from its `SubmitScene` flags while retaining display/overlay bits (`force_skip == 0` so `PrepareSrgbOverlay` still runs), skip pure-3D geometry/GBuffer/alpha/outline buckets inside `submit_render_pass`, forward drawn-instance marks from both stereo eyes into the primary view, and temporarily un-filter `SubmitScene(primary)` during slow-mo diegetic 3D UI overlays (`0.0 < dt < 0.10`). This preserves 2-view stereo frame rates (`49–54 fps`) while keeping `"Srgb Overlay Target"` live and uncleared at `Present` across HUD, menus, and world-attached overlays.

---

## Reference Implementation

- Compositor & `UiBlendPass`: [`games/spiderman2/src/sbs_compositor.cpp`](../../games/spiderman2/src/sbs_compositor.cpp)
- Stereo rig & `g_ever_moved` / frustum normalization: [`games/spiderman2/src/stereo_rig.cpp`](../../games/spiderman2/src/stereo_rig.cpp)
