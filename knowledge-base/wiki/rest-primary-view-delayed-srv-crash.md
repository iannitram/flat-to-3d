---
title: Resting the Primary View Causes a Delayed Crash in Global Compute Passes (Empty Transient SRV Tables)
date: 2026-12-16
engine:
  - insomniac-engine
api:
  - directx-12
  - vkd3d-proton
game-types:
  - third-person-action
  - open-world
  - offscreen-view-stereo
display:
  - xreal-one-pro
  - full-sbs-3840x1080
symptoms:
  - low-fps-from-three-scene-renders
  - delayed-crash-when-resting-main-view
  - null-pointer-deref-after-hundreds-of-frames
  - menus-or-overlays-missing-when-resting-primary
fix-pattern:
  - ui-only-primary-submit
  - diegetic-3d-slowmo-ui-unfilter
  - rest-primary-view-in-stereo-only
  - guard-global-compute-pass-on-srv-valid-flags
  - redirect-eye-drawn-instance-marks
  - veh-stack-rva-crash-triage
---

# Resting the Primary View Causes a Delayed Crash in Global Compute Passes (Empty Transient SRV Tables)

## Tags

| Category | Tags |
|---|---|
| **Engine** | `insomniac-engine` |
| **API** | `directx-12`, `vkd3d-proton` |
| **Game Types** | `third-person-action`, `open-world`, `offscreen-view-stereo` |
| **Display** | `xreal-one-pro`, `full-sbs-3840x1080` |
| **Symptoms** | `low-fps-from-three-scene-renders`, `delayed-crash-when-resting-main-view`, `null-pointer-deref-after-hundreds-of-frames`, `menus-or-overlays-missing-when-resting-primary` |
| **Fix Pattern** | `ui-only-primary-submit`, `diegetic-3d-slowmo-ui-unfilter`, `rest-primary-view-in-stereo-only`, `guard-global-compute-pass-on-srv-valid-flags`, `redirect-eye-drawn-instance-marks`, `veh-stack-rva-crash-triage` |

## Symptom

In offscreen-view stereo, the engine renders three full 3D scenes per frame (its own primary view plus left and right offscreen eye views), capping gameplay around **27–30 fps** even though the primary view is discarded in 3D. Clearing the primary view's `renders` flag (`+0x13f8 = 0`) skips its `SubmitScene` work and doubles FPS to **60.0 fps**, but the game crashes (~`0xc0000005` read at `0x98`) **650–780 frames** after resting begins.

## The general pattern

1. **Why resting a view crashes hundreds of frames later (not on frame 1):**
   A rested view's `SubmitScene` is skipped, so its transient shader-resource / sub-pass tables stop being populated every frame. Once the engine's ring/frame lifetime ages out the old entries (~650–780 frames), those validity flags drop to `0`. A separate global compute/render pass that still reads the primary view global assumes those tables are populated and passes `(SubStruct*)nullptr + offset` (here literal `0x98`) into `BindShaderResources`, faulting on `mov rsi, [r14]`.
2. **Do not blame peer offsets without checking the crash RVA:**
   It is tempting to assume a ported offset (like `setupModels` `job+0x340`) is wrong. In Spider-Man 2 `2.810.0.0`, all `setupModels` and `SubmitScene` offsets matched disassembly; the real fault was in a completely different compute pass (`0x2dd8d20`) reading an unrelated global (`0xc2c6af0`).

## How to diagnose fast under Proton (`VEH` + stack-RVA scan)

When a game crashes under Proton/Wine with only a generic crash handler dialog:

1. Register a lightweight `AddVectoredExceptionHandler(1, ...)` in the mod for `EXCEPTION_ACCESS_VIOLATION` / `EXCEPTION_ILLEGAL_INSTRUCTION` / `EXCEPTION_INT_DIVIDE_BY_ZERO` / `EXCEPTION_STACK_OVERFLOW`.
2. Log `code`, `rip - module_base` (exact faulting RVA), `ExceptionInformation[0..1]` (read/write + faulting address), and key registers (`rcx, rdx, r8, r9, rbp, r14, rsp`).
3. Safely scan `[Rsp, Rsp + 0x400)` in 8-byte steps and log any qword inside `[module_base + 0x1000, module_base + text_size)` as `val - module_base`.
4. Disassemble the faulting RVA and its callers from `stack_rvas` — one run pins the exact failing pass and the null-check it skipped.

## Fix Pattern (Spider-Man 2 `#483`)

In `games/spiderman2/src/stereo_rig.cpp` (and verified RVAs in `games/spiderman2/map.toml`):

1. **Rest only while showing the stereo eyes:**
   Clear `primary_view + 0x13f8` only when `!showing_2d()` (never in auto-2D or force-2D, which need the primary mono frame), and restore `1` on mode switch, view replacement, or `StereoRig::stop()`.
2. **Preserve gameplay drawn-instance marks:**
   Clear the rested view's drawn-instance byte array (`+0x19e0`, `+0x19e8` count) each frame and hook `setupModels` (`0x2b555e0`) so the eye views' model jobs mark into it (`job_ctx + 0x340`) — keeping on-screen targeting (Web-Strike, yank targets) working.
3. **Guard global compute passes that read the rested view:**
   Hook `0x2dd8d20`: while `g_rested` is active, read `v = *(0xc2c6af0)` and `sub = *(v + 0x18e0)`. If `!sub`, `[sub + 0x3800] == 0`, or `[v + 0x1170] == 0`, return early (matching the function's own `if (!v) return;` exit) instead of letting it pass `0x98` into `BindShaderResources` (`0x2cceb70`).

## Result

- **Baseline (`rest_main_view = false`):** `27.3 – 29.9 fps`
- **With `rest_main_view = true` + `0x2dd8d20` guard:** `59.8 – 60.1 fps` (locked at 60 Hz on Xreal One Pro), `8,219` rested frames and `6,449` guarded skips with zero crashes, including clean 2D↔3D round-trips across Map and Phone screens.

## Preferred Architecture: UI-Only Primary-View Submission (#552, #555)

While clearing `primary_view + 0x13f8 = 0` (`rest-primary-view-in-stereo-only`) plus the `0x2dd8d20` SRV-valid guard prevented the delayed crash, disabling `SubmitScene(primary)` outright still had a major side effect:

1. **Why `renders = 0` breaks menus, World Map, and diegetic UI:**
   - When `SubmitScene(primary)` returns `nullptr` (`renders = 0`), the engine skips `display_setup`, skips `ToneMap`'s post-tone UI composite (`view_index >= 0` gate — never run on `view_index = -1` offscreen stereo eyes), and skips `build_submit_render_job` (`0x2c51770`).
   - As a result, `"Srgb Overlay Target"` (`0xc2c7c10 + 0x1f8`) stops receiving the post-tone UI composite (leaving HUD/Title/Pause menus missing from one eye or hidden), and `kind = 3` overlay sub-views (such as `PauseMapDisplayer`) stop compositing altogether.
2. **Keep `primary` alive as a UI-only shell (`renders = 1`):**
   - Keep `primary_view + 0x13f8 = 1` so `SubmitScene(primary)` allocates its frame/render job, keeps `[primary + 0x18e0]` transient SRV tables refreshed every frame (preventing stale-SRV crashes by construction), and executes `display_setup` + post-tone UI composite into `"Srgb Overlay Target"`.
   - In `hk_submit_scene`, strip 3D scene/frustum/shadow/lighting bits from `r8d` (`r8d &= 0x8c48`: clearing `0x101` skips frustum culling automatically while retaining `0x0c00` keeps `(flags & 0x7fff) != 0` so `force_skip == 0` and `PrepareSrgbOverlay` still runs).
   - In `hk_submit_render_pass` (`0x2c828b0`, `rcx = ViewContext*`), skip the 13 pure-3D geometry/GBuffer/alpha/outline buckets (`0x09..0x39`) for `primary` while keeping paired post/init buckets (`0x05`, `0x1e`, `0x1f`, `0x43`).
   - Continue forwarding drawn-instance marks (`+0x19e0`) from both stereo eyes into `primary` via `hk_setup_models`.
3. **Un-filter `SubmitScene(primary)` during slow-mo diegetic 3D UI overlays (`0.0 < dt < 0.10`):**
   - Diegetic holographic/in-world UI (such as Spider-Man 2's FNSM Phone, `dt = 0.02500` on `TimeScaleSystem` `0xc323720`) is attached to a 3D world UI Actor and requires full `SubmitScene(primary)` to populate `"Srgb Overlay Target"`.
   - Temporarily running un-filtered `SubmitScene(primary)` while `0.0 < dt < 0.10` (keeping `auto_2d = false` so both stereo eyes stay in 3D) renders the diegetic UI across both eyes over live 3D stereo (`~33.5 fps`) and resumes UI-only primary submission (`49–54 fps`) the instant the overlay closes.

## Applying it to another game

1. **Prefer UI-only primary submission over `renders = 0`:** whenever offscreen stereo eyes skip the primary view's post-tone UI/overlay composite, keep `primary` active (`renders = 1`) and strip its 3D scene/frustum/GBuffer passes rather than disabling `SubmitScene(primary)` outright.
2. **Watch for diegetic 3D UI actors:** if a holographic phone, watch, or mind-place board vanishes under UI-only primary submission, un-filter `SubmitScene(primary)` only while that slow-mo / focus UI mode is active (`auto_2d` kept `false`).
3. **Keep the VEH stack-RVA logger handy:** if a custom pass ever faults hundreds of frames after skipping passes on a view, a 30-line VEH stack-RVA logger captures the exact faulting RVA and caller chain in one run.
