# Death Stranding 2: two real views per frame (#446) — research

## Question
The mod (`games/death-stranding-2/`) shifts the one game camera left/right on alternate frames (AER).
For true Full-SBS like Spider-Man 2, the engine must render the world twice per frame (left and right eye)
into separate targets. Which Decima (DS2.exe v1.10.89.0) code renders a camera/view to a target, and can
we make it render a second, offset view each frame?

## Known
- Hooks already working (pattern-scanned): `StreamingManager::StreamingManager`, `CameraState::SetFromViewFrustumInfo`
  (see `games/death-stranding-2/src/camera_hook.cpp`, `docs/hooks/3280350-death-stranding-2.md`).
- Decima RTTI layouts for ViewFrustumInfo / CameraState: `third_party/ds2-decima/odradek_ds2_camera_types.json`.
- The exe has strings "Offscreen*", "RenderTexture", "PhotoMode", "SplitScreen", "Stereo*", "Portal", "Mirror".

## Peer: Death Stranding VR (DS1 Director's Cut, MIT) — the method to port
Source copied to `third_party/ds-vr/dsvr_main.cpp` (reference only). Key parts (line numbers in that file):
- Signature table at lines ~160-260: `camera_state_set`, `camera_state_set_call_viewport`, `camera_state_set_call_single`,
  `game_view_update`, `viewport_set_rects`, `main_view_index_set_call`, `view_manager_get_main_rect`, `view_modes_init`, ...
  Their bytes are for DS1 and do NOT match DS2.exe (2 of 96 match), so each must be found again in DS2.exe.
- `H_Gvu` (game_view_update hook, ~line 4524): every frame, viewport 0 = `**(mgr+0x90)` (count `mgr+0x88`); rect count
  `vp0+0x5f8`, rect array `vp0+0x600` (int32 l,t,r,b; stride 0x30). Calls `viewport_set_rects(vp0, &{count=2, pad, int32* rects}, 0)`
  with left half / right half. The engine then draws two views side by side in one render target.
- `H_Css` (camera_state_set hook, ~line 2175): called once per view per tick from two known call sites (viewport and single);
  by call order, view 0 gets the left-eye camera and view 1 the right-eye camera (position shifted along the right axis,
  frustum edges at +0x40.. rewritten).
- Many per-pass fixes follow (tile lists, light history, clouds, occlusion culling off with two views, a per-tile lock for
  visibility walks to avoid a crash): see the FIX functions ~lines 2250-3300.
- DS2 mod already hooks `CameraState::SetFromViewFrustumInfo` (DS2 equivalent of `camera_state_set`) by pattern.

## Method used for this pass
Static, read-only, offline. Probe = `.venv-re/bin/python tools/xmatch/probe.py .re/DS2.exe ...` plus capstone
helpers over `.re/DS2.exe`. DS2.exe is PE32+ x64, image base `0x140000000`, file version `1.10.89.0`. All addresses
below are **RVAs** (address minus image base). Every pattern was confirmed to match **once** in `.text`
(`probe.unique_pattern`). RTTI class names were resolved from `.rdata` MSVC type descriptors (`probe.vt`).

Confidence is stated per claim: **[confirmed]** = direct evidence shown; **[likely]** = strong structural
evidence, one assumption; **[guess]** = inference only.

---

## Findings

### 1. Anchor: `CameraState::SetFromViewFrustumInfo` — RVA `0x2731730` **[confirmed]**

`games/death-stranding-2/src/camera_hook.cpp` `kSigCameraStateSetFromFrustum` matches exactly once:

```
48 89 5c 24 18 56 57 41 56 48 81 ec f0 00 00 00 48 8b 05 ?? ?? ?? ?? 48 33 c4 48 89 84 24 e0 00 00 00 c5 fc 10 02
```

Prologue (`mov [rsp+18h],rbx; push rsi; push rdi; push r14; sub rsp,0F0h`) is self-contained (no RIP operand)
so the existing 16-byte trampoline is clean. `(rcx = dst CameraState*, rdx = src ViewFrustumInfo*)`.
The body copies `0x60` bytes `rdx -> rcx` (`vmovups ymm0,[rdx]; vmovups [rcx],ymm0` x3), then calls
`0x208a9a0` / `0x208b100` and writes `[rdi+0x60]` (BaseFrustum), `[rdi+0x110]` / `[rdi+0x130]`
(CameraToProjected), `[rdi+0x150]` (ProjectedToCamera) — exactly the `CameraState` RTTI layout in
`third_party/ds2-decima/odradek_ds2_camera_types.json` (ViewFrustumInfo `+0x00..0x5f`, BaseFrustum `+0x60`,
CameraToProjected `+0x110`, ProjectedToCamera `+0x150`, WorldToProjected `+0x1a0`). **[confirmed]**

#### All callers (21 call sites)

`probe.callers(0x2731730)` returns 21 `(function, site)` pairs. The `rcx`/`rdx` shown are the last writes to
each before the `call` (walked from the function start so the decode is instruction-aligned).

| caller fn | call site | `rcx` (dst = stack CameraState) | `rdx` (src ViewFrustumInfo) | note |
|---|---|---|---|---|
| `0x2516a0` | `0x25171f` | `rcx` (in) | `rdx` (in) | 0x8d-byte **camera-state init** helper: writes constant frustum (`0x3f800000, 0x46000000, 0xbf800000, 0xbfaaaaab, 0x3faaaaab`) to `[rcx+0x40..]`, then calls the anchor as the last insn. 5 callers |
| `0x25bef0` | `0x25c015` | `lea rcx,[rsp+0xb0]` | `mov rdx,rax` | cache read |
| `0x6ab060` | `0x6ab400` | `lea rcx,[rsp+0x220]` | `mov rdx,rax` | caller 0x6ac3a0 |
| `0x6b4e00` | `0x6b55ef` | `lea rcx,[rsp+0x1d0]` | `mov rdx,rax` | 0x28-byte thunk |
| `0x78f8b0` | `0x78fa04` | `lea rcx,[rsp+0xa0]` | `lea rdx,[rsp+0x40]` | |
| `0xe32ca0` | `0xe331f3` | `lea rcx,[rsp+0x180]` | `lea rdx,[rsp+0x120]` | has a loop near the call |
| `0xf15850` | `0xf1591d` | `lea rcx,[rsp+0x40]` | `mov rdx,r8` | **17 callers** -> generic frustum->camera util |
| `0x1845b70` | `0x1845d47` | `lea rcx,[rsp+0x110]` | `lea rdx,[rsp+0x50]` | 51 callers |
| `0x1db3820` | `0x1db3e7e` | `lea rcx,[rsp+0x180]` | `mov rdx,rax` | |
| `0x1eeb1f0` | `0x1eeb3c9` | `mov rcx,rdi` | `lea rdx,[rsp+0x50]` | second camera-state init (same constants as 0x2516a0 at `[rdi+0x44..]`) |
| `0x2211300` | `0x22113fb` | `lea rcx,[rsp+0x200]` | `lea rdx,[rdi+0xd0]` | src is a **field** (`obj+0xd0`) |
| `0x224cc40` | `0x224ce42` | `lea rcx,[rsp+0x140]` | `lea rdx,[rsp+0xa0]` | |
| `0x225d8f0` | `0x225dd56` | `lea rcx,[rsp+0x2b0]` | `lea rdx,[rsp+0x80]` | |
| `0x2260030` | `0x2260166` | `lea rcx,[rsp+0x1f0]` | `mov rdx,rdi` | 0x1c-byte thin wrapper; 10 callers |
| `0x24c1a30` | `0x24c28c0` | `lea rcx,[rsp+0x1c0]` | `lea rdx,[rsp+0x120]` | caller 0x6ab060 |
| **`0x24cfd40`** | **`0x24cffe0`** | `lea rcx,[r11-0x258]` | `lea rdx,[r11-0x398]` | **per-view camera build helper (kinds 0/1)**; 3 callers: 0x24d2770 (x3), 0x24d50e0, 0x25429a0 |
| **`0x24d7300`** | **`0x24d7a43`** | `lea rcx,[rsp+0x3a0]` | `lea rdx,[rsp+0xf0]` | **per-view camera build (kind 2)**; caller 0x2614bb0 |
| `0x24f3d90` | `0x24f4808` | `lea rcx,[rsp+0xd00]` | `mov rdx,[rsp+0x40]` | 0xc5e-byte render fn |
| `0x2551600` | `0x2551b1e` | `lea rcx,[rsp+0xc20]` | `lea rdx,[rsp+0xf0]` | |
| `0x25fd510` | `0x25fd610` | `lea rcx,[rsp+0x80]` | `lea rdx,[rsp+0x20]` | edits frustum edges (near/far/aspect math) then builds a camera |
| `0x2663680` | `0x266387c` | `lea rcx,[rsp+0x110]` | `lea rdx,[rsp+0x70]` | |

#### The per-view render setup that calls the anchor **[likely]**

The peer's two sites (`camera_state_set_call_viewport` / `_single`) sit in the engine's per-view render setup. In
DS2 that path is reached through the class **`RenderingContext`** (RTTI vtable RVA `0x33e08b0`):

- `0x2616d90` allocates a `RenderingContext` (size `0x1210`) and calls `0x26066c0` — RVA `0x26066c0` is
  **`RenderingContext::Render`**-like. It is a dispatcher: it reads a 2-bit view kind from
  `mov eax,[rdx+0x14]; shr eax,0x19; and eax,3` and branches:
  - kind `0` -> `0x260e5c0` -> `0x24d2770`
  - kind `1` -> `0x2610330` -> `0x24d50e0`
  - kind `2` -> `0x2614bb0` (see below)
  (disassembly at `0x2606ffd`..`0x26070f1`; each branch is guarded by `test [r14+0x10],<mask>`).
- `0x2614bb0` is **per-view**: `movsxd r13,[rsp+0x250]` (view index); `imul rax,r13,0x1240`;
  `add rsi,rax` -> view record = `manager+0x10 + index*0x1240`; calls `0x2614aa0` (sets view rect from
  RTTI object `[rdx+0x6f8]+0x420`) and then **`0x24d7300`**.
- `0x24d2770` / `0x24d50e0` are also per-view: `imul rcx,rsi,0x1240` (`rsi = [rsp+0x3548]` index),
  view record = `arg8+0x10 + index*0x1240`; both call **`0x24cfd40`** to build the camera.

So the DS2 per-view setup reaches the anchor at two structurally distinct places, mirroring the peer's two sites:

| DS2 site | function | reached from | peer analogue (guess) |
|---|---|---|---|
| `0x24cffe0` | `0x24cfd40` | `RenderingContext::Render` kinds 0/1 (via `0x24d2770`/`0x24d50e0`) | `camera_state_set_call_viewport` |
| `0x24d7a43` | `0x24d7300` | `RenderingContext::Render` kind 2 (via `0x2614bb0`) | `camera_state_set_call_single` |

**View-record stride is `0x1240`, not the peer's `0xf40`.** Evidence: `imul r,r,0x1240` occurs at
`0x24d289b`, `0x24d518e`, `0x24d6f02`, `0x24d7479` and in the `0x260xxxx` render region (e.g. `0x2614c02`).
The peer's view-manager layout (`mgr+0x1c0` count / `mgr+0x1d0` array / stride `0xf40`, from the peer's
`CsCheckRecords`) therefore **has different offsets and stride** in DS2 — offsets must not be hardcoded. **[confirmed vs peer / likely for role]**

The above is the strongest evidence I found, but the mapping of exactly which branch is the main scene vs
an offscreen/shadow render pass is a **guess**: `RenderingContext` may be a render-to-texture context. A runtime
probe (a `csptr`-style return-address log like the peer's, build 70) is the way to confirm it — the mod already
prints `frustum-probe[n]` per call, so the call order within a frame is observable on device.

### 2. `viewport_set_rects` — **not found by the peer's shape; offsets changed** **[confirmed search / guess on replacement]**

The peer's signature

```
48 8B F9 48 81 C1 ?? ?? ?? ?? 41 8B F0 48 8B DA 39 01 74 0C 45 33 C0 8B D0 E8      (peer `viewport_set_rects`, adj -17)
```

decodes to a DynArray-assign: `mov rdi,rcx; add rcx,imm32; mov esi,r8d; mov rbx,rdx; cmp [rcx],eax; je +0xC;
xor r8d,r8d; mov edx,eax; call <grow>`. It is **absent** from DS2.exe:

- `41 8B F0 48 8B DA 39 01` -> 0 hits
- `48 81 C1 ?? ?? ?? ?? 41 8B F0 48 8B DA` -> 0 hits
- `39 01 74 ?? 45 33 C0 8B D0 E8` -> 0 hits
- the generic tails `45 33 C0 8B D0 E8` (7 hits) and `48 8B DA 39 01 74` (0 hits) at
  `0x7650fe, 0x160b8c1, 0x19c9986, 0x1de07ec, 0x2347ba2, 0x2347c44, 0x284b978` are all container/hash-map
  lookups (`xor r8d,r8d; mov edx,eax; call 0x270b850` / `0xa4600`), not rect-list assigns.

Also the peer's viewport field offsets do **not** describe DS2:
- `vp+0x5f8` / `vp+0x600` (rect count / array) appear in 20 unrelated sites (e.g. `0x6c9b70`
  is a destructor that does `add rcx,0x5f8; call 0xa69d0`).
- No DS2 function matches "add rcx,0x5f8 then compare count then grow".

**Conclusion:** the "set the viewport's rectangle list" operation exists but with different offsets/register
allocation, so it must be located by *structure* on device, not by the DS1 bytes. See Open questions. **[confirmed absence / guess]**

### 3. `game_view_update` (per-frame view manager update) — **class candidates located; function not pinned** **[likely class / guess function]**

DS2 RTTI (resolved from the type table) has these relevant classes: `GameView`, `GameViewGame`,
`GameViewResource`, `GameViewResourceGame`, `RenderingContext`, `GameModule`, `DSCameraModule`,
`SceneRendererDeferred`, `SceneRendererImp`, `TerrainTileGeometryObject`, `MsgActiveViewportsChanged`,
`ViewportRenderTextureStoreJob`, `ViewportSetupsResource`.

- `GameView` RTTI vtable `0x312c9b0` (object is only `0x50` bytes; `+0x88` dtor `0x2525c0`) — too small to
  own the viewports.
- `GameViewGame` vtable `0x3194db0` with real update-sized methods (`0x780e60` `~0x2f1`, `0x781320`,
  `0x781420`, `0x780850`) — a per-frame "game view" object. **[likely]**
- `GameModule` vtable `0x318a6e0`: slot `+0x20` -> `0x705d50` (`~0x1be3` bytes), a per-frame module update. **[likely]**

None of these vtables contains the anchor or its callers, so `game_view_update` is a plain (non-virtual)
per-frame function. The **view-manager offsets changed**: the peer reads viewport count `mgr+0x88` /
array `mgr+0x90`; DS2's view records are `manager+0x10 + index*0x1240` (see Finding 1) and functions in
this region also read a manager field at `manager+0x1500` (e.g. `0x24d28b2`) and `[r13+0x948]`/`[r13+0x9a0]`
(`0x24d6ef4`). **Do not carry `mgr+0x88/+0x90` over.** **[confirmed offsets differ / guess on manager]**

`view_manager_get_main_rect` (peer) matches DS2 generically at `0xa23200`, `0x1cab1b0`, `0x20091d0`
(all `lea rdx,[rsp+0x20]; mov rbx,rcx; call [rax+0xd0|0x188]`), and `main_view_index_set_call` /
`view_modes_init` match 0 — none is conclusive.

### 4. What the peer patches so two views do not crash — DS2 equivalents

The peer needs, with two views, a **per-tile lock** on the terrain visibility walk (`CRASH_VISWALK_ANSWER.md`,
peer lines 2511-2532) and **occlusion culling off** (`OcclusionForViews`, peer lines 3210-3222).

#### 4a. Terrain tile "visible in this view" callback — **DS2 has it: RVA `0x2241670`** **[confirmed]**

The peer names the target `TerrainTileGeometryObject +0x60 vtable slot +0x18`. DS2 **has the same class**:

- RTTI `. ?AVTerrainTileGeometryObject@@` -> primary vtable RVA `0x33f4f20` (COL offset `0x00`) and a
  secondary vtable RVA `0x33f4b48` at **object offset `0x60`**.
- That secondary vtable's **slot `+0x18` = RVA `0x2241670`** (verified: `0x33f4b48+0x18 = 0x33f4b60`
  holds the 8-byte pointer `0x1402241670`).

`0x2241670` is a per-tile, per-view walk (unique pattern `40 53 56 41 55 48 81 ec f0 01 00 00`): it reads a
global counter `[0x623fbc8+0x84a868]`, `xchg`s it with `[rcx+0x14c]` (the "already visited this frame/view"
tag — the peer reads the analogous pending count at `self+0x104`), compares two list heads
`[rcx+0x120]`/`[rcx+0x128]`, then walks the tile's element array `[rbx+0xb8]` with count `[rbx+0xb0]`
(entry stride `0x20`, `shl r14,5`). This is the code the peer wraps in `H_TileVis` so two views do not
flush/append the same bucket at once. **Offsets differ** (`+0x14c`/`+0xb0`/`+0xb8` vs peer's `+0x104`),
so a DS2 port needs its own striped lock around `0x2241670` keyed on `self`.

#### 4b. Occlusion culling switch — **peer signature absent; DS2 has the control properties** **[confirmed absence / guess]**

The peer's `occlusion_switch_reads` signature (`80 3D ?? ?? ?? ?? 00 48 8B 46 10 48 89 44 24 60 0F 84 66 02 00 00 ...`)
and its `g_pOcclusionOn` global-byte trick do **not** exist in DS2 (0 hits; the `48 8B 46 10 48 89 44 24 60` body is absent too).

DS2 does provide occlusion-culling control data (property-name strings, packed in the Decima name table):
- `DisableOcclusionCulling` @ `0x3150228`
- `OcclusionCullingEnable` @ `0x31607c0`
- `UseOcclusionCulling` @ `0x34107b0`
and RTTI classes `OcclusionBuffer`, `OcclusionBufferJob`, `OcclusionSystemAssets`,
`KJPOcclusionCullingDisableControlEventInstance/Rep/Resource`. So the two-view occlusion fix is possible in DS2
but the exact global/gate has to be found on device (the `KJPOcclusionCullingDisableControlEvent` path is the
most promising lead). **[guess]**

#### 4c. Everything else the peer does
The peer's other two-view fixes (per-pass tile lists, light history `[Fix] LightHistory`, cloud camera,
half-res rain composite, light shafts, forward-pass copy bounds, main-rect/TAA origin, held-menu handling —
peer lines 2266-3300) are all DS1 `exe+`-specific patches. None of their bytes are expected to match, and this
pass did not attempt them: they are per-pass correctness work that only matters once two views actually render.

---

## Proposal — what to build for our DS2 mod (#446)

Hook by **unique pattern** (`count == 1` at load, else fall back to flat, Ruling 52), never by hardcoded RVA:

1. **`CameraState::SetFromViewFrustumInfo` (RVA `0x2731730`)** — already hooked in `camera_hook.cpp`
   (`kSigCameraStateSetFromFrustum`, 16-byte trampoline). Keep it; it is how view 0/view 1 get their eye
   cameras. Today it shifts whatever main-perspective frustum is handed to it using `ActiveRenderEye()`. For
   Full-SBS it must instead shift by the **engine's view index** (call order within the frame), exactly as the
   peer's `H_Css` (`order = g_mainCallsThisFrame++`): call 0 -> left eye, call 1 -> right eye. The two DS2
   sites to key off (Finding 1) are `0x24cffe0` and `0x24d7a43` (return addresses `0x24cffe5` / `0x24d7a48`),
   assigned by `_ReturnAddress()` like the peer.

2. **Per-frame view manager update (`game_view_update`)** — locate by structure on device: the per-frame
   function that (a) runs on the game/render thread once per frame and (b) drives the per-view render through
   `RenderingContext::Render` (`0x26066c0`). Add a **probe hook** first (count calls, log the caller and the
   view-manager pointer) to pin it, then in its hook, each frame, set viewport 0 to **two rectangle entries**
   (left half / right half) by calling the engine's rect-list setter — this is what makes the engine draw two
   views side by side in one target. `viewport_set_rects` must be found by structure (Finding 2 / Open Q1);
   the robust fallback is to write the viewport's rect DynArray in place once its offsets are known from a
   runtime dump of viewport 0 (`**(mgr+0x90)` analogue).

3. **Eye cameras**: view 0 = left eye, view 1 = right eye, produced by the #1 hook from the game camera
   (copy the frustum, add `±0.5*ipd` along the orientation right axis, shear `Left`/`Right` by
   `-+0.5*ipd/convergence`). This already exists in `camera_hook.cpp` (`shifted.world_transform.position +=
   right_vec * half_ipd`, `shifted.left/right += frustum_shift`) — it only needs the eye = view index instead
   of the alternate-frame eye.

4. **Two-view stability**: wrap the terrain tile walk **`0x2241670`** in a striped per-tile lock (keyed on
   `self`, like the peer's `H_TileVis`) to avoid the visibility-walk crash, and disable occlusion culling
   while two views run (find the DS2 gate — likely via the `KJPOcclusionCullingDisableControlEvent` path).

### What could break
- **Wrong function**: `RenderingContext::Render` (`0x26066c0`) may be an offscreen/shadow context, not the
  main scene; then setting two rects there produces the wrong picture. Confirm with a runtime return-address probe.
- **Per-view record mutation**: writing two rects into the viewport records changes engine invariants
  (view count, scratch sizing, TAA history). The peer saw a **scratch out-of-memory fatal** and menu-held
  frames; expect the same class of failure.
- **Fixed offsets**: every DS2 offset here (`+0x1240` stride, `+0x14c`, `+0x1500`, manager layout) may change
  with a patch; resolve them at runtime or re-derive per build.
- **Threading**: the tile walk runs on workers; the lock must be correct and cheap.

## Open questions
- Q1: Which DS2 function is `viewport_set_rects`, and what are the viewport object's rect-count / rect-array
  offsets? (Not the peer's `+0x5f8`/`+0x600`.) Best found on device by dumping viewport 0 and watching which
  function reassigns its rect array when the game resizes.
- Q2: Which DS2 branch of `RenderingContext::Render` (`0x26066c0`, kinds 0/1/2) is the **main scene** rather
  than an offscreen/shadow pass, and which of `0x24cffe0` / `0x24d7a43` is view 0 vs view 1? Needs a
  `csptr`-style return-address log for one frame.
- Q3: Where is `game_view_update` exactly (the per-frame driver above `RenderingContext::Render`)? Candidate
  classes: `GameModule` (`0x705d50`), `GameViewGame` (`0x780e60`).
- Q4: What is the DS2 occlusion-culling gate (global byte vs property) and its RVA?
- Q5: Does DS2's scratch allocator admit two full views per frame at `1920x1080` (the peer hit its fatal
  scratch path)? Measure `gpu/scratch` on device.

## Live probe, 2026-12-15 (camera hook call sites per frame, gameplay, AER build on the laptop panel)
Return address two levels up for every `CameraState::SetFromViewFrustumInfo` call, averaged over 120 frames (~51 fps):

| returns to | called from | main-perspective filter | calls/frame | frustum L / R | reading |
|---|---|---|---|---|---|
| `+0x25FD615` (fn `0x25FD510`) | `+0x2407B42` | yes | 1.00 | -0.1566 / 0.1591 | **the rendered scene camera** (edges carry TAA jitter) |
| `+0x25FD615` | `+0x25FCC99` | yes | 1.00 | -0.1566 / 0.1591 | same camera, second consumer |
| `+0x1845D4C` (generic util) | `+0x16299F7`, `+0x1629A54` | yes | 30 + 30 | -0.15 / 0.15 | gameplay / UI projection queries |
| `+0x1845D4C` | 6 other sites | yes | 1-3 each | -0.15 / 0.15 | queries |
| `+0x251724` | `+0x1DA0941` | yes | 2.0 | -0.15 / 0.15 | camera-state init helper |
| `+0x6AB405` | `+0x6AC575` | yes | 1.0 | -0.15 / 0.15 | |
| `+0x24F480D` | `+0x24F1F98` | yes | 0.86 | -0.20 / 0.20 | |
| `+0x226016B`, `+0x225DD5B` | several | no | 1 each | ±32..±128, near 0 | orthographic (shadow cascades) |
| `+0x24D7A48` (fn `0x24D7300`) | `+0x2614E95` | no | 1.0 | ±573, near 0 | orthographic (RenderingContext kind 2) |

Conclusions:
- One scene view per frame; the render camera is built in `0x25FD510`, called from `0x2407B42` and `0x25FCC99`.
- The current AER code shifts every call that passes the "main perspective" filter (~90/frame), including gameplay and
  UI queries: it should shift only the scene camera (`ret == +0x25FD615`), or better, hook `0x25FD510` itself.
- The round-1 guess that `0x24cffe0` (in `0x24cfd40`) is the per-view setup is wrong for gameplay: it never fired.
- Next: trace upward from `0x2407B42` / `0x25FCC99` to the per-frame view loop and the viewport/rect state it reads.

## Live probe 2, 2026-12-15: the scene camera's call path and the job graph builder
- Scene camera stacks (both callers) end in the job system (`0xCF965` <- `0xCF7F2` <- `0xCFA90` <- `0x119B8A`, worker
  threads): the camera is built inside jobs. Callers by RTTI: `RepresentationManagerGame` vtable `0x3182a50` slot 27
  (`0x6b36c0`) and `DrawDownscaledForwardJob` vtable `0x3430018` slot 4 (`0x2605310`).
- `DrawDownscaledForwardJob` is constructed in **`SceneRendererDeferred::CreateRenderSceneJobGraph`** (RTTI lambda names),
  vtable `0x342fcf0` slot 5, RVA `0x25a8e80` (prologue `4C 8B DC 55 53 41 54 49 8D AB C8 FE FF FF`). It builds every
  scene pass job (G-buffer, lights, SSAO, forward, sky, weather, ViewportRenderTextureStoreJob, ...).
- Hooked live (log only): **one call per frame, one SceneRendererDeferred instance** (`this` constant), main thread,
  args `(this, JobGraphCreator*, ctx, 1)`. Call path:
  `0x25D4350` (calls `[[obj+0xa8]+0x10]->vtbl[5]`) <- `0x6AF230` (RepresentationManagerGame; passes `this+0xbdd0`)
  <- `0x6ADD00` <- `0x7113A0` (virtual call `[rax+0x58]`) <- `0x677B93` <- `0x6772D7` <- `0x6764D2` <- main loop.
- No loop over views anywhere on that path: DS2 renders one scene renderer per frame.
- The DS1 peer also has one renderer and sets two viewport rectangles inside it, so the DS2 equivalent should be found on
  the render-view/viewport object, most likely `RepresentationManagerGame + 0xbdd0` (passed as rdx to `0x25d4350` and to
  `0x2253be0(…, r9d = 2)`), and in how `CreateRenderSceneJobGraph` reads its viewport/rect state.
- Next: dump the object at `RepresentationManagerGame+0xbdd0` live (look for int32 rect l,t,r,b = 0,0,w,h and a count),
  and trace `0x25d4350`'s use of rdx.

## Round 2, static trace: viewports (DeepSeek Flash 4.1, 2026-12-15; out of steps before writing, copied from its reply; key claims checked)

### Q3 — DS2's renderer **already loops over views** [confirmed, strong]
- `SceneRendererDeferred` object size is `0x38730` (allocated in RenderSystem ctor at `0x25ce793`, `mov ecx,0x38730`).
- View count is at **`SceneRendererDeferred + 0x10818`** (int32); set by vtable **slot 3 = `0x25a7840`** (`mov [rcx+0x10818], r8d`, plus `+0x10810` and `+0x10820` pointers), which then loops `i < count` calling `0x25ac190` with per-view pointers `this+0x4d90/+0x6060/+0x7330/+0x8600 + i*0x6460`.
- `CreateRenderSceneJobGraph` (`0x25a8e80`) reads `[rdi+0x10818]` and loops over it repeatedly (e.g. `0x25a8f20`, `0x25a9220`, `0x25a9350`, `0x25a9eec`), building all per-view jobs (`ViewportRenderTextureStoreJob` at `0x25ab99a`, etc.) with **per-view record stride `0x6460`** (bases `+0x4c00, +0x4d90, +0x6060, +0x6b70, +0x7330, +0x8600, +0x9f68, +0x9fd8`). Slots 2 (`0x25a71a0`) and 6 (`0x25a8680`) also loop on the same count. With size 0x38730, up to ~8 view records fit, so `count=2` is structurally supported.

### Q2 — partial, not finished
- `MsgActiveViewportsChanged` handler is `0x6b5d70` (RMG method; vtable `0x3119a00`), comparing `[rdx+0x10]` to `RMG+0xbe68` and storing it back.
- The render context object is `[SceneRendererDeferred+0x3d30]`; a `RenderingContext` (RTTI vtable `0x33e08b0`, size `0x1210`) has rect-like int32 fields at **`+0x1150`** and **`+0x1160`** and dirty flags at `+0x1180`; `0x2614aa0` copies a rect from `[rdx+0x700]` / `[[rdx+0x6f8]+0x420]` into `+0x1150`. Function `0x6a83c0` builds a `RenderingContext` and sets its rect from `RenderSystem+0x2b8`/`+0x310`.
- A per-view record of **stride `0xa60`** has a viewport rect at **`+0x200..+0x20c`** (width = `[+0x208]-[+0x200]`, height = `[+0x20c]-[+0x204]`), used in `0x6a83c0` (`0x6a88aa`).
- I did **not** yet locate the writer(s) of the rect on resolution change/window resize, nor a `viewport_set_rects`-style list setter, nor the exact caller of `SetViews` (slot 3). The peer's DS1 offsets (`+0x5f8` count / `+0x600` array) do **not** apply: in DS2 `RenderingContext+0x600` is a render-texture pointer (see `ViewportRenderTextureStoreJob::Run` at `0x2601d80`, which stores `[this+0x70] = context+0x600` as a resource), not a rect array.


Checked by hand: `SetViews` (slot 3, `0x25a7840`) stores the count at `0x25a78bb` (`mov [rcx+0x10818], r12d`); `CreateRenderSceneJobGraph` reads/compares `[rdi+0x10818]` at `0x25a8efb`, `0x25a8f57`, `0x25a9266`, `0x25a92ec`, `0x25a931a`, `0x25a93b2`, `0x25a9edf`, `0x25a9f7b`; renderer alloc `mov ecx,0x38730` at `0x25ce793`; stride `0x6460` used 10 times in the builder.

## Recommendations for next steps
- To pin `SetViews`'s caller: disassemble the six RenderSystem candidates above and look for `call qword ptr [reg+0x18]` right after `mov rcx,[…+0x10]`; or hook slot 3 at `0x25a7840` live and log `r8d` (the count) and the caller return address.
- Live-check plan to confirm: dump `SceneRendererDeferred+0x10818` (view count) and the per-view record at `+0x4c00+i*0x6460` / `+0xa60`-stride rect at `+0x200`; read `RenderingContext+0x1150` (rect) and `+0x1180` (dirty); watch `RMG+0xbe68` on `MsgActiveViewportsChanged`; hook `0x25a7840` (SetViews) and `0x25a8e80` (CreateRenderSceneJobGraph) to log the count per frame.
- Smallest change hypothesis: make the game report **2 active viewports** (the value in `MsgActiveViewportsChanged` / `RMG+0xbe68`) and give each view a half-width rect (left half / right half) in its per-view record, so `CreateRenderSceneJobGraph`'s existing view loop draws two side-by-side views; camera per view via the existing `CameraState::SetFromViewFrustumInfo` hook keyed on view index — but this needs the Q2 writers confirmed before it is safe to claim.

**Note:** no files were modified; the deliverable section still has to be written.

## Live probe 3, 2026-12-15: SetViews in gameplay
Log-only hook on `SceneRendererDeferred::SetViews` (slot 3, `0x25a7840`, prologue `40 55 57 41 54 41 56 41 57 B8 00 10 00 00`):
- Called **every frame, count = 1**, main thread, same renderer `this` as `CreateRenderSceneJobGraph`.
- Caller path: `+0x25D40AC` (RenderSystem) <- `+0x25D3398` <- `+0x6ADD79` (RepresentationManagerGame `0x6ADD00`, just before
  the job-graph call at `0x6ADDDD`) <- `+0x711562` <- `+0x677B93` <- `+0x6772D7` <- `+0x6764D2` <- main loop.
- `views` (rdx) is a list of **view-object pointers**; entry 0 is the same object every frame. a4 = view+0xd8,
  a5 = view+0x28 (fields of that same view). The list pointer alternates between a few scratch slots.
- **Plan:** in the RenderSystem caller (`0x25D40AC` site), pass a two-entry list (the game's view + a second view object
  created like the first) and count = 2; the renderer's per-view loops (`+0x10818`, stride `0x6460`) then build both.
  Each view gets its eye camera through our camera hook. Still to find: how the view object is created/initialised
  (to make the second one), and its rect/size fields (half-width left/right rects for one 3840x1080 target, or two targets).

## Next section (in progress, 2026-12-15 3:40pm): the view object
The SetViews probe now also logs, once, the view object's vtable (for its RTTI class) and every field in its first
0x4000 bytes that holds 1920/1200/1080/3840 (int or float), to find the size/rect fields. The build is installed in the game;
the reading was not collected before the session paused. Then: find the view object's constructor from its vtable
(RIP-relative `lea` of the vtable), to create a second view for SetViews(count = 2).
