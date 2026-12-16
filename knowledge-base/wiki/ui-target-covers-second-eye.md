---
title: UI Target Holds the Whole Frame and Covers the Second Eye
date: 2026-12-16
engine:
  - glacier
api:
  - directx-12
  - vkd3d-proton
ui-middleware:
  - in-engine-ui-pass
game-types:
  - third-person-action
  - extra-mono-pass-stereo
display:
  - xreal-one-pro
  - full-sbs-3840x1080
  - proton
symptoms:
  - both-halves-same-eye
  - hud-in-one-eye-only
  - looks-stereo-but-is-mono
fix-pattern:
  - before-after-ui-copy-mask
  - measure-stereo-never-eyeball
---

# UI Target Holds the Whole Frame and Covers the Second Eye

## Tags

| Dimension | Values |
|---|---|
| engine | `glacier` (007 First Light) |
| api | `directx-12`, `vkd3d-proton` |
| symptoms | `both-halves-same-eye`, `hud-in-one-eye-only`, `looks-stereo-but-is-mono` |
| fix-pattern | `before-after-ui-copy-mask`, `measure-stereo-never-eyeball` |

## Symptoms

The side-by-side output looks clean: no bands, HUD in both halves. But the right half is the game's mono frame, not the right eye. The right eye renders correctly (a different view, no HUD) and never reaches the screen. Once the overlay is dropped, the HUD shows in one eye only.

## Root Cause

The composite laid the game's UI render target over the right eye as a HUD layer. In this engine the UI target is not a transparent overlay: by the time UI draws, it already holds the whole scene with the UI on top. Its alpha is 255 on about 99% of pixels, so it covers the right eye completely.

The game hands FidelityFX no HUD-less colour either, because frame generation is off, so there is no ready-made UI-only layer.

## Discovery Playbook

- **Never verify stereo by eye.** Parallax of a few pixels is invisible in a downscaled screenshot. Measure instead:
  - the mean difference of the two halves in the scene region below the HUD (must be clearly nonzero);
  - the right half against the game's own backbuffer copy (must not match);
  - the HUD areas of the two halves (must match).
- Log the alpha statistics of any texture you treat as an overlay before trusting it.
- A one-line test that samples both halves from the same source proves which source a half really shows.

## Production Fix

Build the UI layer as a difference:

1. In the draw hook, record a copy of the UI target just before the first UI draw of each frame (no resource creation or logging inside the draw call).
2. At composite time, for the right half, take the final frame's pixel where the UI target differs from that copy, and the right eye everywhere else.
3. Sample both at the same shifted position as the left half, so the HUD sits at screen depth in both halves.
4. Find the UI target at the real backbuffer size; a size hard-coded for the laptop panel misses it on the glasses.

Limitation: the mask finds changed pixels; it does not recover the UI's own colour and alpha. Under translucent UI (panels, fades) the right half takes the left eye's scene from beneath the UI, so a translucent panel shows a little of the left eye. Opaque HUD text and icons are exact. A clean fix needs alpha reconstruction, for example from the UI over two known backgrounds, or a hook on the UI blend.

Measured result: the scene differs by 9-11 levels between the halves, the HUD areas match within 2-3 levels, and the owner confirmed the HUD in both eyes.

## Related Pitfalls & Guardrails

- The left eye from the game's upscaled main pass is about 2x softer than an eye rendered natively at half width. Compare sharpness per half (Laplacian variance) when matching the eyes.
- Related: [DX12 Offscreen-Eye + Coherent UI Alpha Compositing](dx12-offscreen-eye-ui-compositing.md) (a UI system that does draw into its own transparent target).
