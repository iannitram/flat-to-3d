---
title: Offscreen Eye Views Miss a Special View's Look (Map Renders Grey in 3D)
date: 2026-12-15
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
  - map-washed-out-in-3d
  - eyes-lack-special-view-style
  - correct-in-2d-wrong-in-3d
fix-pattern:
  - copy-view-look-id-to-eyes
  - diff-special-view-against-eye-view
  - clear-after-n-stereo-frames
---

# Offscreen Eye Views Miss a Special View's Look (Map Renders Grey in 3D)

## Tags

| Category | Tags |
|---|---|
| **Engine** | `insomniac-engine` |
| **API** | `directx-12`, `vkd3d-proton` |
| **Game Types** | `third-person-action`, `open-world`, `offscreen-view-stereo` |
| **Display** | `xreal-one-pro`, `full-sbs-3840x1080` |
| **Symptoms** | `map-washed-out-in-3d`, `eyes-lack-special-view-style`, `correct-in-2d-wrong-in-3d` |
| **Fix Pattern** | `copy-view-look-id-to-eyes`, `diff-special-view-against-eye-view`, `clear-after-n-stereo-frames` |

## Symptom

Spider-Man 2 (#488): with the world map open and 3D forced (`F8`), both eyes showed a plain grey-white city. In 2D the game's own frame showed the map's dark-blue style. Everything else in the eyes was right.

## The general pattern

A stereo mod that draws its eyes through extra offscreen views gives them the gameplay camera's state. Some screens (a world map, a photo mode, a scanner, a menu backdrop) are drawn through a **special view of the game's own** that carries per-view style state. The eyes never get that state, so they draw the scene in the default look.

The test that finds it: compare 2D and 3D on the same screen. If 2D is right and 3D is wrong, the eyes are missing something only the game's view has. That can be a whole pass (see the HUD overlay pitfall in [sbs-monitor-aspect-ui-layout.md](sbs-monitor-aspect-ui-layout.md)) or a single field.

## How it was found

The map draws its city through its own offscreen view. Its name pointer (`view+0x1da90`) reads `PauseMapDisplayer`. A field-by-field diff of that view against an eye view in live game memory listed the map-only fields:
- flags `+0x1a38..+0x1ad8`;
- `+0x1d70`, `+0x1dae0` and `+0x1daf0`;
- the render size;
- a u64 at **`view+0x1e30`**.

Writing the `+0x1e30` value by hand into both eye views turned them blue. That u64 is the view's **look / preset ID**; the primary view and our eyes have 0.

Ruled out on the way:
- ColorScope (debug-gated);
- the colour-volume override fields (empty on the primary);
- sharing the primary's colour-volume context (it is per-frame scratch, and sharing it crashed);
- the tone-map tweak;
- the sRGB overlay alone;
- a profile swap.

The full search history is on #488.

## Fix (Spider-Man 2, PR #489)

In `games/spiderman2/src/stereo_rig.cpp`:
- The `display_setup` hook notes the look ID from the live `PauseMapDisplayer` view: index -1, not one of our eyes, ID non-zero, name matches. It records the stereo frame where the ID was seen, under one lock.
- `place_eyes` writes the ID into each eye view while the map view is live. It writes 0 once the map view has not been seen for **4 stereo frames**. The clock counts stereo submissions, so it pauses while the eyes are not placed.
- Writes are cached per eye slot and per eye view. A slot is forgotten when its eye view is removed or recreated, even at the same address. A failed write is retried, not cached.
- One mutex covers the cache and the writes. `StereoRig::stop()` clears the look on the eyes, and the per-frame write rechecks the stopping flag under that lock.
- The ini key `eye_map_look` (default on) turns it off.

## Applying it to another game

1. Find a screen that looks right in 2D and wrong in 3D.
2. Find the game's view for that screen: its name string, owner, or flags differ from gameplay.
3. Diff that view against your eye view while the screen is up, and copy fields one at a time into the eyes until the look matches. Style is often a single ID or preset handle, not a pass.
4. Copy only while the special view is live. Clear it after a short grace period, because the view can vanish for a frame. Forget your cache when the engine recreates your eye views.
