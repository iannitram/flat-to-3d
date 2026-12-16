---
title: Borderless Game Renders One 32:9 Picture Across the SBS Display
date: 2026-12-16
engine:
  - glacier
api:
  - directx-12
  - dxgi
  - win32-user32
  - vkd3d-proton
ui-middleware: []
game-types:
  - third-person-action
  - extra-mono-pass-stereo
display:
  - xreal-one-pro
  - full-sbs-3840x1080
  - steamos-desktop
  - proton
symptoms:
  - eyes-too-narrow
  - people-tall-and-thin
  - resizebuffers-loop
  - frozen-after-swapchain-spoof
fix-pattern:
  - spoof-display-size-everywhere
  - stretch-1080p-swapchain
  - wrap-getbuffer-for-full-res-eyes
---

# Borderless Game Renders One 32:9 Picture Across the SBS Display

## Tags

| Dimension | Values |
|---|---|
| engine | `glacier` (007 First Light) |
| api | `directx-12`, `dxgi`, `win32-user32`, `vkd3d-proton` |
| display | `xreal-one-pro`, `full-sbs-3840x1080`, `proton` |
| symptoms | `eyes-too-narrow`, `people-tall-and-thin`, `resizebuffers-loop` |
| fix-pattern | `spoof-display-size-everywhere`, `stretch-1080p-swapchain`, `wrap-getbuffer-for-full-res-eyes` |

## Symptoms

In the glasses everything looks squeezed: people tall and thin, the scene about 2x too narrow per eye. The game's own settings say 1920x1080.

## Root Cause

In borderless fullscreen the game ignores its resolution setting and sizes the swapchain and the camera projection from the display: 3840x1080. The projection is 32:9 (`m00` about 0.76 instead of about 1.51 at 16:9). The side-by-side composite then rescales each eye's full 3840-wide render into its 1920-wide half. That squeezes a 32:9 field of view horizontally by 2x into a 16:9 half (it does not crop it).

Spoofing only the window (`WM_SIZE`, `GetClientRect`) is not enough. The engine reads the size from several places, and each one has to say 1920x1080:

1. `GetClientRect`, `GetWindowRect`, `GetMonitorInfoW` (through the exe's imports);
2. `EnumDisplaySettingsW`;
3. the DXGI output's `GetDesc` / `GetDesc1`;
4. the swapchain size at create and at `ResizeBuffers`.

Miss one and the game resizes back to 3840x1080.

## Discovery Playbook

- Log the first Present's backbuffer size and the projection's `m00`/`m11`. `m11/m00` must be 1.778 for 16:9.
- Add one spoof per live run and log the swapchain size the game asks for after each. The order above is the order this game needed.

## Production Fix

- **Interim (works, owner-approved):** all four spoofs, plus a 1920x1080 swapchain with stretch scaling across the 3840x1080 display. Each eye is squeezed to 960 px and stretched back: correct aspect, half horizontal sharpness.
- **Full sharpness per eye:** keep the real swapchain at 3840x1080, but hand the game its own 1920x1080 textures from a wrapped `GetBuffer`, with `GetDesc`/`GetDesc1` reporting 1920x1080. At Present, composite both eyes at full 1920 width into the real backbuffer. Not yet confirmed live.

## Related Pitfalls & Guardrails

- **Spoofing only the swapchain's `GetDesc` while the real backbuffer is 3840x1080** makes the game loop on `ResizeBuffers` (24 resizes in 3 s), then stop presenting. The game checks the backbuffer resource's own size, so the resource it gets must really be 1920x1080.
- A hang at startup right after spoofing work: keep resource creation and logging out of hooks that run inside the game's draw calls (do them on the Present thread).
- Related: [Menu UI Squashed Into the Centre Half on a 32:9 SBS Monitor](sbs-monitor-aspect-ui-layout.md) (a different engine reading the physical size instead).
