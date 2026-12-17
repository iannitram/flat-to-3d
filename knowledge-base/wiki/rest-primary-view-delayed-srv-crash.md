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
fix-pattern:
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
| **Symptoms** | `low-fps-from-three-scene-renders`, `delayed-crash-when-resting-main-view`, `null-pointer-deref-after-hundreds-of-frames` |
| **Fix Pattern** | `rest-primary-view-in-stereo-only`, `guard-global-compute-pass-on-srv-valid-flags`, `redirect-eye-drawn-instance-marks`, `veh-stack-rva-crash-triage` |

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

## Applying it to another game

1. Before resting a primary view, check whether any global pass outside `SubmitScene` reads the primary view global directly.
2. If a delayed crash appears after hundreds of frames, drop in a 30-line VEH stack-RVA logger to capture the exact faulting RVA and caller chain in one run.
3. Either guard the offending pass on its own validity flags (matching its null-view early return) or keep only the minimal passes needed for gameplay/UI alive.
