---
title: Per-Eye Camera Reruns Strobe Shadows and Drop the Second Eye While Moving
date: 2026-12-16
engine:
  - switch-emulated-nvn
api:
  - vulkan
ui-middleware: []
game-types:
  - emulated-console
  - second-record-stereo
display:
  - xreal-one-pro
  - full-sbs-3840x1080
symptoms:
  - shadows-strobe-while-moving
  - effects-shift-in-their-base-while-moving
  - half-image-in-each-eye-while-moving
  - flat-unless-moving
fix-pattern:
  - keep-shared-passes-mono
  - symmetric-offset-about-centre-rerun
  - always-record-second-eye
---

# Per-Eye Camera Reruns Strobe Shadows and Drop the Second Eye While Moving

## Tags

| Dimension | Values |
|---|---|
| engine | `switch-emulated-nvn` (Animal Crossing: New Horizons, through its recompiled runtime) |
| api | `vulkan` |
| symptoms | `shadows-strobe-while-moving`, `effects-shift-in-their-base-while-moving`, `half-image-in-each-eye-while-moving`, `flat-unless-moving` |
| fix-pattern | `keep-shared-passes-mono`, `symmetric-offset-about-centre-rerun`, `always-record-second-eye` |

## Symptoms

Stereo made by rerunning the game's camera upload per eye and recording the main pass twice:

- shadows strobe, and a campfire's flame shifts around inside its base, only while the player moves;
- while moving, each eye sometimes shows half a picture;
- the picture looks a little 3D while running and flat when standing still.

## Root Cause

1. **Shadow strobe:** the per-eye reruns also rewrote the shadow cascade matrices. The eyes share one set of shadow maps, and the game refits a cascade at a time, so tiny per-eye differences made the cascades jump between frames.
2. **Half images:** a block of camera data counted as per-eye only when a word moved by exactly ±offset. While walking, the camera moves on between the game's own upload and the reruns (about +0.5 units for one rerun), so no block qualified. The code then skipped the second record, and the plain frame was stretched across the side-by-side window.
3. **Flat when still:** in the older code, per-frame clock words always counted as changed, so the eyes differed only by clock and history, not by a camera offset.

## Discovery Playbook

- Log per frame how many camera blocks were found and which words changed per eye. Runs of frames with "0 view blocks" give the half images away.
- When a symptom happens only during motion, suspect that the eyes come from different moments. Log frame IDs for both eyes' view data.

## Production Fix

- Keep shared passes mono: shadow cascades, history and clock words stay the game's own values in both eyes.
- Compute each word's eye offset as `d = (L - R) / 2` from reruns placed symmetrically about a centre rerun taken at the same moment. Give each eye the game's own frame value ± `d`, so both eyes come from the same frame whether or not the player moves.
- Always record the second eye; never fall back to a single image in the middle of a session.
- Run a final centre upload so the next frame's "previous view" stays correct.

## Related Pitfalls & Guardrails

- Cache second-eye images against the base image's size and format, not only its pointer: dynamic resolution and pointer reuse otherwise hand back a twin with the wrong size.
- Queued per-eye data must travel with the submit that owns it; with threaded replay, recording can run two frames ahead.
- Parallel replay paths can bypass per-eye handling; turn them off while stereo is on, unless they handle eyes too.
