---
title: Menu UI Squashed Into the Centre Half on a 32:9 SBS Monitor
date: 2026-12-15
engine:
  - insomniac-engine
api:
  - win32-gdi
  - win32-user32
  - directx-12
  - vkd3d-proton
game-types:
  - third-person-action
  - open-world
  - offscreen-view-stereo
display:
  - xreal-one-pro
  - full-sbs-3840x1080
  - steamos-desktop
  - proton
symptoms:
  - menu-ui-squashed-centre-half
  - map-double-ui-layer
  - missing-minimap
  - window-on-wrong-monitor
  - map-washed-out-in-3d
  - ui-too-bright-in-eyes
fix-pattern:
  - getdevicecaps-physical-size-spoof
  - iat-patch-over-inline-detour
  - move-window-to-sbs-monitor
  - map-camera-auto-2d
  - enqueue-srgb-overlay-for-eyes
---

# Menu UI Squashed Into the Centre Half on a 32:9 SBS Monitor

## Tags

| Category | Tags |
|---|---|
| **Engine** | `insomniac-engine` |
| **API** | `win32-gdi`, `win32-user32`, `directx-12`, `vkd3d-proton` |
| **Game Types** | `third-person-action`, `open-world`, `offscreen-view-stereo` |
| **Display** | `xreal-one-pro`, `full-sbs-3840x1080`, `steamos-desktop`, `proton` |
| **Symptoms** | `menu-ui-squashed-centre-half`, `map-double-ui-layer`, `missing-minimap`, `window-on-wrong-monitor`, `map-washed-out-in-3d`, `ui-too-bright-in-eyes` |
| **Fix Pattern** | `getdevicecaps-physical-size-spoof`, `iat-patch-over-inline-detour`, `move-window-to-sbs-monitor`, `map-camera-auto-2d`, `enqueue-srgb-overlay-for-eyes` |

## Symptom

Spider-Man 2 in Full-SBS on a `3840x1080` panel (#479):

- The map and the pause-menu pages draw squashed to half width in the centre of each eye (`x = [0.25..0.75]` of the `1920x1080` Coherent UI target).
- Under them sits a second, correct-width, washed-out copy of the same UI, baked into the eye images.
- The gameplay minimap is missing.

The game's own mono view (`[mono]` in the readback probe) had the same squash. The bug was in the game's layout, not in our compositor.

## Root cause

The game reads the monitor aspect from the panel's **physical size**, not from pixels:

- A monitor callback calls `GetDeviceCaps(hdc, HORZSIZE)` / `GetDeviceCaps(hdc, VERTSIZE)` (millimetres, from EDID) and logs `Monitor 0: aspect = 3.55` in `Documents/Marvel's Spider-Man 2/Marvel's Spider-Man 2.log`.
- A second path calls `GetSystemMetrics(SM_CXSCREEN / SM_CYSCREEN)`.

The menu pages are a 16:9 frame fitted to that aspect. At 3.55 the frame covered the centre half of a layout that was then drawn into a 1920-wide target, so each page came out squashed 2:1.

Earlier spoofs (window rect, monitor info, display modes, DXGI output, swapchain and resource descs) all left this alone. The 3.55 in the game log was the clue.

The `GetSystemMetrics` inline detour also failed to install under Wine (`metrics=0` in the startup line). The game calls both functions through its import table.

## Fix

In `games/spiderman2/src/sbs_compositor.cpp`, in `install_early_window_hooks` (runs from `DllMain`, before the game creates its window):

1. `patch_iat` replaces the game's own IAT slots for `USER32!GetSystemMetrics` and `GDI32!GetDeviceCaps`. The startup log shows `iat_metrics=1 iat_devcaps=1`.
2. `hk_get_device_caps`: when the DC's `HORZRES x VERTRES` is the SBS size, return `HORZRES` / `DESKTOPHORZRES` as the eye width and scale `HORZSIZE` by `eye_width / sbs_width`.
3. `hk_get_system_metrics` (existing) now runs through the IAT patch.

After the fix the game log reads `aspect = 1.78`. The map, pause pages and minimap lay out full-width at 16:9. The baked-in eye copy lines up with the composited UI, so the double layer is gone.

## Related pitfall: window on the wrong monitor

The game reopens on the display it last used (`[Settings] Displaying on monitor: N`). A run made while the glasses were off saves the laptop panel. The next run then opens there at `1920x1200`, and the one-shot widen-to-`3840x1080` step skipped it.

`ensure_borderless_sbs_window` now moves the window to the `3840x1080` monitor when one is connected. `sbs_wndproc` re-runs it on `WM_DISPLAYCHANGE` and `WM_EXITSIZEMOVE`.

## Related pitfall: the map is washed out in 3D

With the aspect fixed, the map ground in the eyes was flat white and top-down. In forced 2D (`F8`), the game's own view shows a dark blue, tilted city. The eyes copy the primary camera, but they don't get the map's own tint pass.

The camera log (`pos`, `forward`) shows the map is easy to detect. The map swaps the primary camera to an overview about 2,950 m up, looking almost straight down (`pos.y = 2953`, `forward.y = -0.98`). Gameplay stays below about 600 m. At that range a 64 mm eye separation gives no visible depth.

*(Superseded for the tint: #488 found the cause, a per-view look ID; see [offscreen-eye-view-missing-look-id.md](offscreen-eye-view-missing-look-id.md). Auto-2D still applies by default.)* `place_eyes` in `games/spiderman2/src/stereo_rig.cpp` sets auto-2D while `pos.y > 1500` and `forward.y < -0.7`. The compositor then shows the game's mono frame, map tint and UI included, in both eyes. 3D returns when the map closes. The log line is `auto_2d=... map_camera=1`.

To compare 3D and 2D on any screen, toggle with `F8` (or gamepad Back+LB) and look at both. If 2D looks right and 3D doesn't, the eye views are missing a pass that only the primary view gets.

## Related pitfall: see-through UI too bright in 3D (white blocks)

After the aspect fix, every see-through UI element was too bright in the eyes: the minimap frame went white, the phone panel washed out, prompt boxes glowed. A probe showed solid white blocks under the UI in the `[eye0]` image. The `[ui]` target and the game's `[mono]` frame were both correct.

Cause: `display_setup` (RVA `0x2d016d0`) enqueues `PrepareSrgbOverlay` (command `0xaf`, on the view's `+0x1850` bucket) only for views with a non-negative index (`view+0xf94`). Our offscreen eyes have index -1, so their tonemap composited the HUD overlay unprepared, with the scene's HDR gain.

Fix (ported from SM2VR's `setupDisplay`, GPL-3.0): after the original `display_setup` runs for one of our eye views, call the game's enqueue (RVA `0x2c77810`) with `(view + 0x1850, 0xaf, 0, nullptr)`. With that, the eyes carry no HUD of their own, and the compositor's 0-disparity UI blend is the only UI layer. SM2VR's second change, `genericView = 0` plus the eye viewport in the tone hook (`0x2c32a70`), was tested separately: alone it left the white blocks, and with the enqueue it made the eyes bake a second, offset minimap. It stays opt-in (`eye_tone_generic_fix`). Both are switchable in `sm2vr-sbs.ini`.

Dead end worth knowing: the global at `0x14c2c7c10` is not the UI overlay. It is referenced about 40 times across the game, and a patch on its use in the `0x2c37140` tonemap never ran.

## How to debug this class of bug

- Read the game's own log for the aspect and monitor it chose before hooking more APIs.
- Find the code that logs it (string xref to `aspect = %1.2f`) and list the imports it calls.
- Compare the `[mono]` and `[ui]` readback probes. If the game's own mono frame shows the bug, fix the game's inputs, not the compositor.

## Repro

`tools/sm2-map-repro.sh` launches the game, continues the save, opens the map and takes a probe. Keys go through `xdotool` to the XWayland window, because `ydotool` input does not reach the game.

- Main menu: `Return`
- Map: `Tab` (`M` and `Escape` do not open it)
- 2D toggle: `F8`
