# Death Stranding VR (Director's Cut) reference import (#446)

| File | Source repo & commit | License | Credit |
|---|---|---|---|
| `dsvr_main.cpp` | `scubasteve2365/DeathStrandingVR` (`mod/src/main.cpp`, commit `08a5fbff55ba3ebf8f110c55d07fccd5aab75a2f`) | MIT | scubasteve2365 |

Native stereo for Death Stranding Director's Cut (Decima, game 1.0.0.4). Both eyes are drawn from the same game tick
through the engine's own two-rectangle path: each frame `game_view_update(mgr)` takes viewport 0
(`mgr+0x88` count, `mgr+0x90` array) and calls `viewport_set_rects(vp0, {count = 2, rects}, 0)` with the left and right
halves (`vp0+0x5f8` rect count, `vp0+0x600` rects, 4 x int32 each, stride 0x30). The engine then renders two views side
by side in one target and calls `camera_state_set` once per view; the hook gives view 0 the left eye and view 1 the right.
Its signatures are for DS1 DC and do not match DS2.exe (2 of 96 match); the method is what we reuse.
Reference only: not compiled.

MIT License, Copyright (c) scubasteve2365 (see the upstream LICENSE).
