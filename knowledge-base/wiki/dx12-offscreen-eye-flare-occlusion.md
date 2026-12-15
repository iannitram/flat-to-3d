---
title: Offscreen Stereo Eye Flare Occlusion & Query Pool Re-init
date: 2026-12-14
engine:
  - insomniac-engine
  - custom-dx12-offscreen-views
api:
  - directx-12
  - dxgi
  - vkd3d-proton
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
  - flare-bleed-through-geometry
  - blinking-light-coronas
  - skybox-hair-nan-corruption
  - inflated-present-fps
fix-pattern:
  - occlusion-query-pool-cap-hook
  - reinit-pool-pointer-match
  - dxgi-present-test-guard
---

# Offscreen Stereo Eye Flare Occlusion & Query Pool Re-init

## Tags

| Category | Tags |
|---|---|
| **Engine** | `insomniac-engine`, `custom-dx12-offscreen-views` |
| **API** | `directx-12`, `dxgi`, `vkd3d-proton` |
| **Game Types** | `third-person-action`, `open-world`, `native-dual-eye-hook`, `offscreen-view-stereo` |
| **Display** | `xreal-one-pro`, `full-sbs-3840x1080`, `steamos-desktop`, `proton` |
| **Symptoms** | `flare-bleed-through-geometry`, `blinking-light-coronas`, `skybox-hair-nan-corruption`, `inflated-present-fps` |
| **Fix Patterns** | `occlusion-query-pool-cap-hook`, `reinit-pool-pointer-match`, `dxgi-present-test-guard` |

---

## Symptoms

When rendering stereo eye views via offscreen `kind = 2` `ViewContext` instances in an Insomniac DX12 engine:

1. **World light flares / coronas bleed through solid geometry and blink on/off:** Bridge lights, streetlights, traffic lights, and car headlights shine directly through buildings, vehicles, and the player character, and flicker on and off every few seconds.
2. **Regression after toggling graphics settings:** Even if flare occlusion works on initial boot, toggling **Full Screen Effects** (or any graphics setting that rebuilds render targets) immediately brings back flare bleeding and blinking.

---

## Root Cause

1. **Hard-coded `256` query cap on `kind = 2` offscreen views:**
   - `create_offscreen_view` (`0x2c989f0..0x2c98a62` in `Spider-Man2.exe` v2.810.0.0) reads the main view's default occlusion query count (`[0xc35950c]`), allows `kind == 1` up to `1024`, and clamps `kind == 2` to `0x100` (`256`) before calling `occlusion_query_pool_init(view + 0x1c78, count, view)` (`0x2c8a810`).
   - Dense city scenes submit **>2,300** simultaneous flare/light occlusion queries per eye (peaking around `2350/4096` to `2728/4096`). Once the `256`-slot pool saturates, remaining world light flares skip depth-occlusion testing or recycle stale query slots, causing them to bleed through foreground geometry and blink.
2. **Render-target rebuilds re-initialize existing pools outside `create_offscreen_view`:**
   - Toggling graphics settings (such as Full Screen Effects) re-invokes `occlusion_query_pool_init` on the *already-created* `eye[0]` / `eye[1]` `ViewContext`s outside `create_offscreen_view`.
   - A hook that only checks a thread-local `g_creating_eye_view` flag misses those `reinit` calls, silently resetting both eyes back to `256/256`.

---

## Production Fix

1. **Hook `occlusion_query_pool_init` (`0x2c8a810`) for both creation and re-init:**
   - Match not only `g_creating_eye_view` (initial creation inside `view_maintenance`), but also existing stereo views by either `view_ctx == eye[i]` or `pool == eye[i] + 0x1c78`.
   - Whenever `is_eye && max_queries > 0 && max_queries < 4096`, override `max_queries` to `4096` (`kMinEyeOcclusionQueries`) before calling the original initializer.
2. **Keep `eye_occlusion = true` (`occlusion_builder` `0x2c9b8e0`):**
   - Running `occlusion_builder` on each eye view enables per-eye software occlusion culling (`view + 0x1a00`), which *improves* frame rate (`~25 fps` vs `~20-21.5 fps` with `eye_occlusion = false` on handheld hardware) while keeping query counts lower.

---

## Related Pitfalls & Guardrails

1. **Do not switch offscreen eyes to `ViewSettings.kind = 1` (`skybox-hair-nan-corruption`):**
   - `kind = 1` uses target mask `0x7ffff` instead of `kind = 2`'s `0x3fcc8`, sharing main-view targets (`GBuffer Hair Strands`, `Volumetric Clouds`, `GBuffer SkyInit`) and causing black/blocky-white skybox corruption and rainbow NaN pixels in character hair.
2. **Guard `DXGI_PRESENT_TEST` in `IDXGISwapChain::Present` (`inflated-present-fps`):**
   - `vkd3d-proton` / DXGI callers can invoke `Present` with `DXGI_PRESENT_TEST` (`0x1`). Running the SBS `UiBlendPass` + FXAA shader on `DXGI_PRESENT_TEST` calls wastes GPU time and doubles the apparent `Present()` FPS relative to `place_eyes()` stereo submissions. Return `g_orig_present(swap, sync_interval, flags)` immediately when `(flags & DXGI_PRESENT_TEST) != 0`.

---

## Reference Implementation

- Occlusion query pool hook & `occlusion_builder`: [`games/spiderman2/src/stereo_rig.cpp`](../../games/spiderman2/src/stereo_rig.cpp)
- `DXGI_PRESENT_TEST` guard & `perf:` `present_fps` / `stereo_fps` logging: [`games/spiderman2/src/sbs_compositor.cpp`](../../games/spiderman2/src/sbs_compositor.cpp)
