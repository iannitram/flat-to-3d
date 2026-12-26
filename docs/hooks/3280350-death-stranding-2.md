# DEATH STRANDING 2: ON THE BEACH: hook-point map (DR, #444)

Ruling 52 hook-point preparation for `steam:3280350` (`SPEC.md` M36, M37, M38; rulings 52, 64, 66, 71, 78; ruling 44 is superseded by 78). The exe identity below was read from the installed `DS2.exe` on 2026-12-15. Rows 1 and 2 and all 86 rows of the "Two real views" table are `verified`; every other row of the main map still carries status `lead` from audited `GPL-3.0` / `MIT` peer sources ([third_party/ds2-decima/README.md](../../third_party/ds2-decima/README.md) and [third_party/threshold-sbs/README.md](../../third_party/threshold-sbs/README.md)) as a Ruling-52 verification checklist until confirmed on the installed `DS2.exe`. No runtime code in [games/death-stranding-2/README.md](../../games/death-stranding-2/README.md) uses a hardcoded RVA.

| Header | Value |
|---|---|
| File | `DS2.exe` |
| SHA-256 | `bf3d1c665545930bc850d8f5df486f7395885bb729d4fd408fdb03390de0765b` |
| Size | `117851944` bytes |
| File version | `1.10.89.0` (PE version resource, `tools/re/exe_id.py`) |
| Steam build id | `pending: not read from appmanifest_3280350.acf yet` |
| Image base | `0x140000000` (PE OptionalHeader; TimeDateStamp `0x6a3dae46`); `.text` bounds are read at runtime from `IMAGE_NT_HEADERS64` |
| Researched | static peer/RTTI preparation (2026-12-13); exe identity, rows 1-2 and the two-view sites on 2026-12-15 (`tools/re/exe_id.py`, `third_party/ds2-decima/check_patterns.py`, `tools/xmatch/probe.py` on a local copy of this build, then a live run) |

## Conventions

- RVA = address minus image base. Offsets (`+0x...`) are byte offsets inside a Decima C++ / RTTI object.
- Pattern: hex bytes, `??` (or `?`) = wildcard byte for RIP-relative displacements or call targets. Each `.text` pattern must be searched across the executable's `.text` section and match **exactly once** (`count == 1`).
- Method abbreviations: **RTTI** = Decima `DecimaRTTICompound` reflection table (`odradek-game-ds2` / `libdecima_rtti`); **strxref** = RIP-relative `lea` to an ASCII/UTF-16 string; **disasm** = Ghidra / capstone disassembly; **scan** = masked byte-pattern search over `.text`; **import** = PE import / COM vtable wrap requiring no `.exe` RVA.
- **Ruling 52 enforcement:** No runtime hook activates on an unverified RVA; pattern scans verify uniqueness in `.text` at load time and abort cleanly to flat if a signature does not match uniquely (`count != 1`).

## Map

| # | Item | RVA / offset | Unique pattern (matches in `.text`) | How found (tool, method, date) | Status | Checklist |
|---|---|---|---|---|---|---|
| 1 | `StreamingManager::StreamingManager` ctor | `pending on-device scan` (resolved dynamically via `.text` scan) | `48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 48 89 7C 24 20 41 56 48 83 EC 20 33 ED 48 8D 05` (`1` in `.text`, file offset `0x26d8400`, `check_patterns.py` 2026-12-15) | scan, peer signature from `third_party/ds2-decima/ds2_camera_hooks.cpp` (`kSigConstructor`), 2026-12-13; matched once in the running game 2026-12-15 (the two-view route installs only after it) | verified (static + live) | `ds2-arachnophobia-mod` v1.10.89.0 (`kSigConstructor`) |
| 2 | `gStreamingManager` RIP-relative store | `pending on-device scan` (`mov [rip+disp32], rax`; disp32 at `+3`, next RIP at `+7`) | `48 89 05 ?? ?? ?? ?? E8 ?? ?? ?? ?? 33 D2 41 B8 F8 0A 00 00 48 8B C8 48 8B D8 E8` (`1` in `.text`, file offset `0x692a74`, `check_patterns.py` 2026-12-15) | scan, peer signature from `third_party/ds2-decima/ds2_camera_hooks.cpp` (`kSigInstance`), 2026-12-13; matched once in the running game 2026-12-15 | verified (static + live) | `ds2-arachnophobia-mod` v1.10.89.0 (`kSigInstance`) |
| 3 | `IStreamingSystem*` pointer & `AddEventListener` | `StreamingManager + 0x578` (`IStreamingSystem*`); `vtable[3]` (`+0x18`) validated inside `DS2.exe` before calling `AddEventListener` | none (struct member read off row 1 / row 2 `StreamingManager*` instance after `VirtualQuery` + module-bounds check) | RTTI + disasm checklist from `ds2_camera_hooks.cpp` (`Register`: delivers live `(RTTIRefObject*, const RTTI*)` via `OnFinishLoadGroup` / `OnBeforeUnloadGroup`), 2026-12-13 | lead | `death-stranding-2-localizer` / `ds2-arachnophobia-mod` (`kStreamingSystemOffset = 0x578`) |
| 4 | `ViewFrustumInfo` layout | size `0x60` (`96` B): `WorldTransform` `+0x00` (`Position` `3 x f64` `+0x00`, `Orientation` `RotMatrix` `+0x18` with right-vector `Col0` `+0x18`), `Near` `+0x40`, `Far` `+0x44`, `Top` `+0x48`, `Bottom` `+0x4c`, `Left` `+0x50`, `Right` `+0x54`, `ProjectionMode` `+0x58` | none (RTTI compound layout; cross-check `DecimaRTTICompound::size == 0x60` and attribute offsets on device) | RTTI dump inspection (`third_party/ds2-decima/odradek_ds2_camera_types.json`), 2026-12-13 | lead | `odradek-game-ds2` `types.json` (`ViewFrustumInfo`) |
| 5 | `CameraState` layout | inherits `ViewFrustumInfo` `+0x00` (`0x60` B); `BaseFrustum` `+0x60` (`Frustum`, `0x70` B), `WorldToCamera` `+0xd0` (`WorldTransform`, `0x40` B), `CameraToProjected` `+0x110` (`Mat44`, `0x40` B), `ProjectedToCamera` `+0x150` (`Mat44`, `0x40` B), `WorldToProjected` `+0x1a0` (`Mat44`, `0x40` B) | none (RTTI compound layout; cross-check via live `DecimaRTTICompound` descriptor and Ghidra write-xrefs on device) | RTTI dump inspection (`third_party/ds2-decima/odradek_ds2_camera_types.json`), 2026-12-13 | lead | `odradek-game-ds2` `types.json` (`CameraState`) |
| 6 | `CameraEntity` layout | inherits `Entity` `+0x00`; `Orientation` `+0xe8` (`WorldTransform`), `FOV` `+0x3d4` (`f32`), `NearFuzzy` `+0x3f8`, `NearPlane` `+0x43c` (`f32`), `FarPlane` `+0x440` (`f32`) | none (streamed `RTTIRefObject` discovered by `strcmp(compound->type_name, "CameraEntity") == 0`) | RTTI dump inspection (`odradek_ds2_camera_types.json` + `games/death-stranding-2/README.md`), 2026-12-13 | lead | `odradek-game-ds2` `types.json` (`CameraEntity`) |
| 7 | `DSCameraParameter` layout | inherits `CoreObject` `+0x00`; `Type` `+0x28` (`EDSCameraType`, `u8`, `Around == 12`), `BaseOffset` `+0x30` (`CameraParmVec3`, `.Val` `+0x10`), `Distance` `+0x98` (`CameraParmFloat`, `.Val` `+0x10`), `Offset` `+0xd0` (`CameraParmVec3`, `.Val` `+0x10`), `FOV` `+0xf0` (`CameraParmFloat`, `.Val` `+0x10`), `CenterShift` `+0x130` (`CameraParmVec2`, `.Val` `+0x10`), `NearPlane` `+0x4d0` (`CameraParmFloat`, `.Val` `+0x10`) | none (streamed `RTTIRefObject` discovered via row 3 listener with `compound->size >= 464`) | RTTI dump + runtime offset cross-check (`odradek_ds2_camera_types.json` + `ds2_camera_hooks.cpp` lines 78-126), 2026-12-13 | lead | `odradek-game-ds2` + `ds2-arachnophobia-mod` (`kCamTypeOffset = 40`, `kCamDistanceOffsets = {152, 416, 440}`, `kParmValOffset = 16`): **agrees** |
| 8 | `CameraState` matrix builder (`WorldToCamera` -> `WorldToProjected`) | `pending on-device Ghidra disasm` (function writing `CameraState + 0x110` `CameraToProjected` and `CameraState + 0x1a0` `WorldToProjected` from `ViewFrustumInfo`) | `pending on-device .text pattern extraction` (must verify `count == 1` across `.text`) | disasm plan: locate `DecimaRTTICompound` for `"CameraState"` via string xref, trace callers / SIMD matrix stores to displacements `0x110`, `0x150`, and `0x1a0`, 2026-12-13 | lead | `odradek-game-ds2` `CameraState` offsets (`+0xd0`, `+0x110`, `+0x150`, `+0x1a0`) |
| 9 | `prevViewProj` / motion-vector temporal history buffer (`EAAMode`) | `pending on-device Ghidra disasm` (`EAAMode` enum: `4 = TAA`, `5 = PICO`, `6 = INTEL_TAA`, `7 = NX UPSCALER`, `8 = NX UPSCALER NATIVE`) | `pending on-device .text pattern extraction` | RTTI + disasm plan: trace readers of `CameraState + 0x1a0` (`WorldToProjected`) into the per-frame D3D12 camera constant buffer and previous-frame `WorldToProjected` ring slot, 2026-12-13 | lead | `odradek-game-ds2` `EAAMode` + `threshold-sbs/eyestate.h` per-eye history swap |
| 10 | DXGI / D3D12 swapchain `Present` & `ExecuteCommandLists` | no `.exe` RVA required (`dxgi.dll` `CreateDXGIFactory1` / `CreateDXGIFactory2` export & COM vtable slots: `IDXGISwapChain::Present` slot 8, `ID3D12CommandQueue::ExecuteCommandLists` slot 10, `ID3D12GraphicsCommandList::RSSetViewports` slot 21, `RSSetScissorRects` slot 22) | none (`GetModuleHandleW(L"dxgi.dll")` / `GetProcAddress` + COM interface vtable wrap) | import / COM vtable architecture from `third_party/threshold-sbs/gpu.h` & `window.h`, 2026-12-13 | lead | `threshold-sbs` (`gpu_attach`, `window_present`) & `3768760-007-first-light.md` row 15 |
| 11 | Decima 2D UI / HUD render pass boundary | `pending on-device RenderDoc / command-list viewport probe` (screen-depth `~0 px` disparity pass after world post-process and before `IDXGISwapChain::Present`) | `pending on-device pass boundary or draw-duplication arm point` | D3D12 command-list viewport/draw inspection plan (`threshold-sbs` `gpu_dup_arm(+1920)` HUD draw replay into `[0..1920)` and `[1920..3840)`), 2026-12-13 | lead | `threshold-sbs/gpu.h` (`gpu_dup_install`, `gpu_dup_arm`) for `D4` (`#447`) |

## Two real views (#446)

Ruling 78: stereo is two real views in one frame, never alternate-eye. The release DLL
(`games/death-stranding-2/src/two_views.cpp`, table `include/ds2sbs/two_views.hpp`) renders
gameplay with both eyes side by side in one frame, each with its own camera. How it was found: a
probe build with fixed RVAs showed the route first (2026-12-15: lighting and fog matching, about
34 fps, no hang); this release DLL replaced every fixed RVA with the patterns below.

| Exe identity | Value |
|---|---|
| File | `DS2.exe` |
| SHA-256 | `bf3d1c665545930bc850d8f5df486f7395885bb729d4fd408fdb03390de0765b` |
| Size | `117851944` bytes |
| File version | `1.10.89.0` (`tools/re/exe_id.py` PE version resource) |
| Researched | 2026-12-15, static (`tools/xmatch/probe.py` on a local copy) and the live probe on the same build |

**How the route works.** `stereo_mode=dual` in `flat3d-decima.ini` turns it on (`ipd_mm`,
`convergence_m` from the same file). After 300 single-view frames, the hook on the RenderSystem
source-set consumer replaces the game's one-record view set by a 0x18-byte set of two 0xA60-byte
records: a copy of the game's record and a copy with view index `+0x89c = 1`; flags are the OR of
both records' `+0x898`. Each record gets half of the original rect (`+0x200` current, `+0x210`
previous; exact midpoint `(x1 - x0) / 2`) and `+0x18 = {0,0}`. Each eye's camera is
rebuilt from the record's `ViewFrustumInfo` (`+0x20`): moved `-IPD/2` (left) or `+IPD/2` (right)
along `orientation.col0`, horizontal frustum halved around its centre and shifted by
`-d * near / convergence`, then `CameraStateSetFromFrustum` builds the camera, `RecordFromCamera`
writes it into the record, and the CamSnap at `+0x430` (0x90 bytes) is copied to `+0x4c0`. Each
frame the view-mode array (global pointer at RVA `0x6f38b30`, read by `ViewModeArrayRead`) gets
`[1] = 1` so view 1 is post-processed. The game draws the side-by-side frame itself, so `Present`
passes it through unchanged. Two views from the very first scene frame hung the game (cause
unknown); hence the 300-frame warm-up.

**Anti-aliasing and dynamic resolution** are turned off with data writes, not code patches. Each
frame while two views are on, the source-set hook writes three fields of the RenderSystem it
receives as its first argument: `+0x90 = 0` (int32 AA mode), `+0x9c8 = 0` (DRS enable byte) and
`+0x5d4 = 1.0f` (DRS scale). The user's three values are saved when two views turn on and put back
when they turn off (F9 or `stereo_mode` not `dual`). The rcx of the consumer is
`[0x6f366c0]` (`g_RenderSystem`, loaded at `0x6add6d` before `call 0x25d3150`), and the three AA
readers take the same object: the resolve (`0x25d6bc0`, called from `0x677e47` with rcx =
`[0x6f366c0]`, reads `[rdi+0x90]`), the jitter (`0x25d2e50`, called from `0x6b5ccd` with rcx =
`[0x6f366c0]`, reads `[rbp+0x90]`) and DRS (`0x25d5640`, called with the RenderSystem from
`0x25d0a4a` and `0x6b5376`; reads `[rcx+0x90]`, then `cmp byte [rcx+0x9c8],0; je` to the
fixed-scale path that reads `[rcx+0x5d4]`). `ds2_aa_off=0` is overridden (and logged): both eyes
would share one temporal history until each gets its own.

**Ruling 52.** Every site below is found by its pattern, which must match exactly once in `.text`;
the bytes at the site are then checked (`old`). Only when every site is found and checked does the
DLL write anything; otherwise nothing is changed, the game runs flat, and each site's result is
logged (`ruling-52: two-views site ...`). Matches were counted in `.text` of the build above with
`probe.py count` and `tools/re/test_ds2_decima.py`.

**Install at process start.** `DS2.exe` imports `version.dll` statically (its import table lists
`VERSION.dll`). In `DllMain` (`DLL_PROCESS_ATTACH` with a non-null `lpReserved`, a static load)
the loader is still resolving the exe's imports: the exe's entry point has not run and no game
thread exists. Every site the DLL needs is validated first, before anything is written: the
StreamingManager ctor and store signatures (rows 1 and 2) and the ctor prologue bytes, then all 86
two-view sites; any miss writes nothing. Only then are all sites written there, so nothing else can be executing the bytes
being written and no thread suspension is needed. The install only reads PE headers, scans
`.text` with fixed tables (no allocation), allocates the trampoline (`VirtualAlloc`), publishes
it, and writes the 61 patches and then the hook jumps as one transaction (`VirtualProtect`,
`memcpy`, `FlushInstructionCache`). Each page's original protection is recorded on its first
unprotect and put back on success and on rollback; if it cannot be put back the whole batch is
rolled back, so success is never reported with a page left writable. A failed write rolls back
every earlier one; anything that could not be put back is reported by site name or page. The
StreamingManager ctor hook jump is part of the same transaction. Stereo needs the whole
transaction to succeed: the source-set hook does nothing but pass every call through to the game
(through its trampoline) until the install has fully succeeded, so a jump left in place by a
failed rollback stays a pass-through forever. Log lines from `DllMain` are formatted into a fixed buffer and written on the
first normal `version.dll` call. A dynamic (late) load installs nothing and says so in the log.
The hook passes the game's view set through unchanged until the ini has been read, and whenever
`stereo_mode` is not `dual` or F9 has switched to flat.

**Why the patches can be installed unconditionally (neutral with one view).** Each of the 61
patches either changes what happens when a view's index differs from the main-view index (the
global at `0x6266858`, written by the view builder at `0x6a6c54` as the last view, so `0` when the
game draws one view), fixes a swapped `x0`/`y0` clip add where `x0 == y0 == 0`, or NOPs a `sub reg, x0` on a `(0,0)`-origin full-width dispatch where `x0 == 0`
for a single view. The "One view" column gives, for each patch, the instruction it changes and
the comparison with the main-view index or `x0` offset it depends on (`[main]` = `[0x6266858]`; checked by
disassembly of this build). With one view the view index is `0`, `x0` is `0`, and the main index is `0`, so
every patched branch, `setcc`, `cmov` and width computation already takes the single-view path; the PrioritizeLights
loop bound changes from the main index to the job's view count - 1, both `0`. None of the 61 is
non-neutral with one view. The one case where they would change the game's own rendering is a
frame in which the game itself sends more than one view (a planar-mirror view below the main
one): its non-main views would then take the full-quality paths. The hook logs once if the game
ever sends more than one view on its own.

| Site | Kind | RVA | Pattern | Site offset | Bytes | Matches | One view | How found | Status |
|---|---|---|---|---|---|---|---|---|---|
| SourceSetConsumer | Hook | `0x25d3150` | `48 8B C4 56 41 56 48 81 EC 48 01 00 00 48 83 B9 A8 00 00 00 00` | +0 | checks `48 8B C4 56 41 56 48 81 EC 48 01 00 00 48 83 B9 A8 00 00 00 00` | 1 | not a patch | live probe (RenderSystem source-set consumer, called from RepresentationManagerGame with rcx = the RenderSystem); prologue pattern, 2026-12-15 | verified (static + live) |
| CreateOrResizeTargets | Hook | `0x25d0310` | `48 89 4C 24 08 55 53 56 57 41 54 41 55 41 56 41 57 48 8D 6C 24 E1 48 81 EC B8 00 00 00 65 48 8B 04 25 58 00 00 00` | +0 | checks `48 89 4C 24 08 55 53 56 57 41 54 41 55 41 56 41 57` | 1 | not a patch | `RenderSystem::CreateOrResizeTargets` (`0x067558e` / `0x0693e3a -> 0x25d0310`); forces `[rs+0x90] = 0` before and `render_scale` after target-pool creation when `stereo_mode=dual` so startup FSR/upscaler settings allocate full `1920x1080` internal post-processor targets (`[rs+0x130]` `size_opt`) instead of `1280x720` (`1-view` neutral, `#548`), 2026-12-23 | verified (static) |
| UiComposite | Hook | `0x25d64f0` | `4C 89 44 24 18 55 56 57 41 54 41 56 41 57 48 81 EC 88 00 00 00` | +0 | checks `4C 89 44 24 18 55 56 57 41 54 41 56 41 57 48 81 EC 88 00 00 00` | 1 | not a patch | disassembly of UI composite callee from 0x25d6dff; intercepts `ui` texture and passes dummy UI to composite while publishing `ID3D12Resource*` for SBS overlay, 2026-12-16 | verified (static) |
| FinalTonemap | Hook | `0x2513bb0` | `48 8B C4 53 48 81 EC 70 02 00 00 C5 7A 2C 91 D4 09 00 00` | +0 | checks `48 8B C4 53 48 81 EC 70 02 00 00 C5 7A 2C 91 D4 09 00 00` | 1 | not a patch | `PostProcessor` final tonemap pass (`0x250b1c5 -> 0x2513bb0`); zeroes `cb_1a0+0x38` when `rect.x0 > 0` so View 1 samples its own `[x0..x1)` sub-rect instead of cloning View 0 (`#530`), 2026-12-19 | verified (static + live) |
| AutoExposure | Hook | `0x24e8b70` | `48 8B C4 4C 89 40 18 55 56 57 41 55 48 8D 68 D9 48 81 EC B8 00 00 00` | +0 | checks `48 8B C4 4C 89 40 18 55 56 57 41 55 48 8D 68 D9` | 1 | not a patch | `PostProcessor` shared auto-exposure update; skipped on View 1 (`u0 > 0`) so both eyes share identical exposure instead of double-stepping adaptation (`#530`), 2026-12-20 | verified (static + live) |
| VolumetricFogResolve | Hook | `0x25c41d0` | `48 89 5C 24 10 48 89 6C 24 18 57 48 83 EC 40 48 63 3D ?? ?? ?? ?? 48 8B 6C F9 08 83 E7 03` | +0 | checks `48 89 5C 24 10 48 89 6C 24 18 57 48 83 EC 40` | 1 | not a patch | async screen-space froxel fog resolve job wrapper; stashes both eye views before `VolFogRecordView` (`#530`), 2026-12-20 | verified (static + live) |
| VolFogRecordView | Hook | `0x2642090` | `40 53 56 57 41 54 41 55 41 56 41 57 B8 70 13 00 00` | +0 | checks `40 53 56 57 41 54 41 55 41 56 41 57 B8 70 13 00 00` | 1 | not a patch | inner volumetric-fog view recorder; records both eyes into the single async command list before its `0 -> 1` fence submit (`#530`), 2026-12-20 | verified (static + live) |
| VolumetricClouds | Hook | `0x25b40c0` | `48 89 5C 24 10 48 89 6C 24 18 56 48 81 EC 00 01 00 00 48 8B 05 ?? ?? ?? ?? 48 8B EA` | +0 | checks `48 89 5C 24 10 48 89 6C 24 18 56 48 81 EC 00 01 00 00` | 1 | not a patch | per-view volumetric clouds/sky wrapper; invoked for each view in stereo (`#530`), 2026-12-20 | verified (static + live) |
| VolumetricCloudsJob | Hook | `0x25b3ed0` | `48 83 EC 28 48 8B CA E8 ?? ?? ?? ?? B0 01 48 83 C4 28 C3 CC CC CC CC CC CC CC CC CC CC CC CC CC 48 83 EC 28 48 8B CA E8` | +0 | checks `48 83 EC 28 48 8B CA E8 34 FD 00 00 B0 01` | 1 | not a patch | render-graph job wrapper for compute volumetric clouds & atmospheric sky scattering; stashes `ViewSet` for `VolCloudsRecordView` (`#530`), 2026-12-20 | verified (static + live) |
| VolCloudsRecordView | Hook | `0x25c3fb0` | `48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 48 89 7C 24 20 41 56 48 81 EC 20 01 00 00` | +0 | checks `48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 48 89 7C 24 20` | 1 | not a patch | inner cloud raymarch + temporal resolve recorder; records both eyes into the single async compute list while swapping per-eye temporal history (`+0x1750`, `0xB0` B) (`#530`), 2026-12-20 | verified (static + live) |
| SceneRefractionMip | Hook | `0x25b3f10` | `48 89 5C 24 10 48 89 6C 24 18 56 48 83 EC 40 48 63 35 ?? ?? ?? ?? 48 8B 6C F2 08 83 E6 03 80 3D` | +0 | checks `48 89 5C 24 10 48 89 6C 24 18 56 48 83 EC 40` | 1 | not a patch | pre-forward refraction / SSR mip-pyramid render-graph job wrapper; stashes both eye views before `RefractionRecordView` (`#530`), 2026-12-20 | verified (static + live) |
| RefractionRecordView | Hook | `0x257a850` | `48 89 4C 24 08 53 56 57 41 54 41 56 48 81 EC 90 06 00 00` | +0 | checks `48 89 4C 24 08 53 56 57 41 54 41 56 48 81 EC 90 06 00 00` | 1 | not a patch | inner FidelityFX SSSR (`AmdSpd`, `ClassifyTiles`, `Intersect`, `SSRWaterDome`, `SSRDenoiser`) command-list recorder (`#530`), 2026-12-21 | verified (static + live) |
| AmdSpdSceneColor | Hook | `0x25757e0` | `48 89 5C 24 08 55 56 57 41 54 41 55 41 56 41 57 48 8D AC 24 B0 FE FF FF` | +0 | checks `48 89 5C 24 08 55 56 57 41 54 41 55 41 56 41 57` | 1 | not a patch | 13-mip `'DepthDownSamplesDesc'` `AmdSpd` pyramid builder (`[[rs+0xd0]+0x8a8]`); widens `(0,0)`-origin `desc[+0x240]` on per-eye calls so all 13 depth mips cover `[0..right.x1)` (`#530`), 2026-12-21 | verified (static + live) |
| ScreenSpaceShadows | Hook | `0x25adb30` | `40 57 41 55 41 56 41 57 48 81 EC 28 05 00 00 48 8B 05 ?? ?? ?? ?? 48 33 C4 48 89 84 24 70 04 00 00` | +0 | checks `40 57 41 55 41 56 41 57 48 81 EC 28 05 00 00` | 1 | not a patch | Bend `ScreenSpaceShadows` producer; stashes full-view rect origin `(ox, oy)` in TLS so `ScreenSpaceShadowPartition` and `ScreenSpaceShadowCamMatrix` translate `L.xy` and `c4` into View 1's `[ox..x1)` atlas region (`1-view` neutral when `ox == oy == 0`, `#548`), 2026-12-23 | verified (static + live) |
| ScreenSpaceShadowPartition | Hook | `0x25ad670` | `48 89 5C 24 18 55 56 57 41 54 41 55 41 56 41 57 48 83 EC 50 49 8B D8` | +0 | checks `48 89 5C 24 18 55 56 57 41 54 41 55 41 56 41 57` | 1 | not a patch | `64x64` 4-quadrant screen-space far-sun-shadow tile partitioner; subtracts full-view `(ox, oy)` from the clipped rect for local wavefront partitioning, then adds `(ox, oy)` only to `L.xy` (`out_srt[0..1]`) while keeping `WaveOffset` relative because the shader writes `floor(P)` with zero `ViewportOrigin` (`1-view` neutral when `ox == 0`, `#530`, `#539`, `#548`), 2026-12-23 | verified (static + live) |
| ScreenSpaceShadowCamMatrix | Hook | `0x211fda0` | `40 53 48 81 EC 70 01 00 00 48 8B C2 48 8B D9 48 8B C8 48 8D 94 24 A0 00 00 00` | +0 | checks `40 53 48 81 EC 70 01 00 00 48 8B C2 48 8B D9` | 1 | not a patch | camera-matrix helper called at `0x25ae54b` right after `ScreenSpaceShadows` stores local `SamplingBounds` `c4 = {0.5, 0.5, W-0.5, H-0.5}` at `out_mat + 0xC0`; translates `c4` by `(ox, oy, ox, oy)` when called for View 1 (`1-view` neutral, `#548`), 2026-12-23 | verified (static + live) |
| BuildPerViewCb | Hook | `0x25f1c60` | `48 8B C4 53 56 57 41 56 41 57 48 81 EC 40 05 00 00 C5 FC 10 82 30 04 00 00` | +0 | checks `48 8B C4 53 56 57 41 56 41 57 48 81 EC 40 05 00 00` | 1 | not a patch | per-view CB builder; overwrites only `CB+0x338` (`C3[51].z`) with `float(rect.x1)` when `rect.x0 != 0` so refractive lens-droplet shaders (`mirror(P'/D)`) sample View 1 while preserving `CB+0x330` (`1/w`) for clouds/sky (`1-view` neutral, `#540`), 2026-12-22 | verified (static + live) |
| StencilHighlightRender | Hook | `0x25c2b10` | `48 8B C4 48 89 58 08 48 89 70 10 48 89 78 18 4C 89 60 20 41 55 41 56 41 57 48 81 EC 40 01 00 00 4D 8B A0 08 02 00 00` | +0 | checks `48 8B C4 48 89 58 08 48 89 70 10 48 89 78 18` | 1 | not a patch | `StencilHighlight::Render` (`0x2603edb -> 0x25c2b10`); stashes View 1's normalized atlas UV endpoints `{x0/Wa, y0/Ha, x1/Wa, y1/Ha}` (`Wa=[rcx+0x20]`, `Ha=[rcx+0x24]`) in TLS around Draw 1 (`0x25c2d3d -> 0x25e0c30`) so scanned cargo/enemy stencil highlights sample View 1 instead of View 0 (`1-view` neutral when `x0 == y0 == 0`, `#548`), 2026-12-23 | verified (static) |
| StencilHighlightBlit | Hook | `0x25e0c30` | `48 89 5C 24 18 55 56 57 41 54 41 55 41 56 41 57 48 8D AC 24 60 FE FF FF 48 81 EC A0 02 00 00` | +0 | checks `48 89 5C 24 18 55 56 57 41 54 41 55 41 56 41 57` | 1 | not a patch | sub-rect blit helper called by `StencilHighlight::Render` Draw 1 (`0x25c2d3d`); substitutes `{x0/Wa, y0/Ha, x1/Wa, y1/Ha}` for `{0, 0, w/Wa, h/Ha}` in `uv` and `clamp` only while `StencilHighlightRender` TLS is active (`1-view` neutral, `#548`), 2026-12-23 | verified (static) |
| VolumetricCloudsCompute | Function | `0x25c3c10` | `40 53 55 41 57 48 83 EC 70 48 8B 05 ?? ?? ?? ?? 4C 8B F9 48 8B 98 20 09 00 00` | +0 | checks `40 53 55 41 57 48 83 EC 70` | 1 | not a patch | compute volumetric clouds & atmospheric sky pass called by `VolumetricCloudsJob` (`#530`), 2026-12-20 | verified (static + live) |
| CameraStateSetFromFrustum | Function | `0x2731730` | `48 89 5C 24 18 56 57 41 56 48 81 EC F0 00 00 00 48 8B 05 ?? ?? ?? ?? 48 33 C4 48 89 84 24 E0 00 00 00 C5 FC 10 02` | +0 | checks `48 89 5C 24 18 56 57 41 56 48 81 EC F0 00 00 00` | 1 | not a patch | peer-style prologue pattern from the probe build; probe.py count, 2026-12-15 | verified (static + live) |
| RecordFromCamera | Function | `0x263e310` | `48 8B C4 48 89 58 10 48 89 70 18 57 41 56 41 57 48 81 EC A0 00 00 00` | +0 | checks `48 8B C4 48 89 58 10 48 89 70 18` | 1 | not a patch | live probe (fills record +0x20..+0x1ff, +0x2f0, +0x430, +0x570, +0x7f0); prologue pattern, 2026-12-15 | verified (static + live) |
| ViewModeArrayRead | RipRead | `0x2509e70` | `48 8B 05 ?? ?? ?? ?? 41 80 3C 06 01 0F 87 ?? ?? ?? ?? C5 FC 10 85 B0 00 00 00` | +0 | checks `48 8B 05` | 1 | not a patch | probe.py callers of the view-mode array pointer; the read in PostProcessingJobID; disp32 at +3, next at +7, 2026-12-15 | verified (static + live) |
| PostProcMaskRead | RipRead | `0x250a14b` | `8B 35 ?? ?? ?? ?? 85 F6 74 1A F7 C6 FF DF FF FF 75 08` | +0 | checks `8B 35` | 1 | not a patch | `PostProcessor::RenderView` feature bitmask read (`dword [0x143b3626c]`); clears `kPostMaskStereoClearBits = 0x3004E` while two views run (`#511`, `#530`); disp32 at +2, next at +6, 2026-12-16 | verified (static + live) |
| MainViewIndexRead | RipRead | `0x25c41df` | `48 63 3D ?? ?? ?? ?? 48 8B 6C F9 08 83 E7 03 80 3D ?? ?? ?? ?? 00` | +0 | checks `48 63 3D` | 1 | not a patch | main-view index global read (`dword [0x146266858]`) in `VolumetricFogResolve`; disp32 at +3, next at +7 (`#530`), 2026-12-20 | verified (static + live) |
| VolumetricCloudsViewArg | Patch | `0x25b4130` | `48 63 05 ?? ?? ?? ?? B9 20 00 08 00 48 89 BC 24 10 01 00 00 48 8B 6C C5 08` | +0 | `48 63 05 21 27 CB 03` -> `48 63 45 04 90 90 90` | 1 | neutral: reads view index from `[rbp+0x04]` initialized to `[main]` (`0`) by `HookVolumetricClouds` | `VolumetricClouds` per-view index propagation (`#530`), 2026-12-20 | verified (static + live) |
| LookupSunViewZero | Patch | `0x2563636` | `4C 63 4F 10 41 8B CE C5 FA 10 25 ?? ?? ?? ?? 41 B8 01 00 00 00` | +4 | `41 8B CE` -> `31 C9 90` | 1 | neutral: `mov ecx, r14d` -> `xor ecx, ecx`; with one view `r14d == 0` | `LookupViewSunLight` tests sun mask bit `0` instead of `1 << view_index` so View 1 receives directional sunlight (`#530`), 2026-12-20 | verified (static + live) |
| ViewCullMainMask | Patch | `0x25a8468` | `45 3B D7 75 1D 8B 8B 94 06 00 00 85 C9 74 0C 83 E9 01` | +3 | `75 1D` -> `90 90` | 1 | neutral: `jne` after `cmp r15d, r10d` (`[main]`); differs only when view != main | per-view visibility culling mask gives View 1 full atmosphere/fog (`#530`), 2026-12-20 | verified (static + live) |
| ViewContextMainBit | Patch | `0x25a7e4f` | `41 3B D7 8B C7 0F 94 C0 FF C2 09 81 A0 9B FF FF` | +5 | `0F 94 C0` -> `B0 01 90` | 1 | neutral: `sete al` after `cmp edx, r15d` (`[main]`); differs only when view != main | per-view context bit gives View 1 main-view atmosphere flags (`#530`), 2026-12-20 | verified (static + live) |
| PrioritizeLightsViewLoop | Patch | `0x2600af5` | `48 63 35 ?? ?? ?? ?? 4C 8D 3D ?? ?? ?? ?? 33 DB 89 75 9F` | +0 | `48 63 35 5C 5D C6 03` -> `48 63 32 48 FF CE 90` | 1 | neutral: loop bound `movsxd rsi,[main]` becomes job view count - 1; one view: both 0 | live probe: view 1's light list was never built, 2026-12-15 | verified (static + live) |
| ApplyColorizeMainView | Patch | `0x2603978` | `3B F2 75 04 33 C9 EB 05 B9 01 00 00 00` | +2 | `75 04` -> `90 90` | 1 | neutral: `jne 0x260397e` after `mov edx, dword ptr [main]`; differs only when view != main | live probe: non-main views got a raw copy; pattern starts 2 bytes before at `cmp esi, edx`, 2026-12-15 | verified (static + live) |
| ApplyColorizeSkipClear | Patch | `0x26039b5` | `0F 85 ?? ?? ?? ?? 3B F2 0F 84 90 00 00 00 4C 8B B7 B0 00 00 00` | +8 | `0F 84 90 00 00 00` -> `E9 91 00 00 00 90` | 1 | neutral: `je` skipped clear on `esi == [main]`; `jmp` skips zero-clear on non-main views too | prevents `ApplyColorize` from zero-clearing View 1 target before grading (`#530`), 2026-12-20 | verified (static + live) |
| WaterSurfaceDepth | Patch | `0x26013c6` | `0F 85 ?? ?? ?? ?? 48 8B 3D ?? ?? ?? ?? 8B DE 83 E3 03` | +0 | `0F 85 ED 00 00 00` -> `90 90 90 90 90 90` | 1 | neutral: `jne 0x26014b9` after `cmp esi, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| LightComposeMirrorSkip | Patch | `0x2603429` | `74 19 E8 ?? ?? ?? ?? 48 85 C0 74 0F E8 ?? ?? ?? ?? 80 78 63 00 0F 85 ?? ?? ?? ?? 48 8B 8F 80 00 00 00` | +0 | `74 19` -> `EB 19` | 1 | neutral: `je 0x2603444` after `cmp r15d, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| LightComposeDdgiPass0 | Patch | `0x2603569` | `0F 85 ?? ?? ?? ?? 4C 8B 35 ?? ?? ?? ?? 8B DE B9 10 12 00 00` | +0 | `0F 85 B8 00 00 00` -> `90 90 90 90 90 90` | 1 | neutral: `jne 0x2603627` after `cmp r15d, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| FullResCustomForward | Patch | `0x26043f6` | `0F 85 ?? ?? ?? ?? 48 8B 35 ?? ?? ?? ?? 8B DF 83 E3 03` | +0 | `0F 85 C3 01 00 00` -> `90 90 90 90 90 90` | 1 | neutral: `jne 0x26045bf` after `cmp edi, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| ForwardBgFgOutlineBg | Patch | `0x2604f95` | `75 76 48 8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 4C 8B 85 80 00 00 00` | +0 | `75 76` -> `90 90` | 1 | neutral: `jne 0x260500d` after `cmp eax, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| ForwardBgFgOutlineFg | Patch | `0x2604fd4` | `75 37 48 8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 4C 8B 85 80 00 00 00` | +0 | `75 37` -> `90 90` | 1 | neutral: `jne 0x260500d` after `cmp eax, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| GBufferFinalizeMirrorFlag | Patch | `0x2601f2b` | `74 1A E8 ?? ?? ?? ?? 48 85 C0 74 10 E8 ?? ?? ?? ?? 80 78 63 00` | +0 | `74 1A` -> `EB 1A` | 1 | neutral: `je 0x2601f47` after `cmp r15d, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| GBufferFinalizeFull | Patch | `0x2601fa1` | `0F 85 ?? ?? ?? ?? 4C 8B C6 48 8B D3 49 8B CE` | +0 | `0F 85 F9 01 00 00` -> `90 90 90 90 90 90` | 1 | neutral: `jne 0x26021a0` after `cmp r15d, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| GBufferFinalizeFullWidth | Patch | `0x250000f` | `67 41 8B 90 08 02 00 00 45 8B 88 0C 02 00 00 41 2B 90 00 02 00 00 45 2B 88 04 02 00 00` | +15 | `41 2B 90 00 02 00 00` -> `90 90 90 90 90 90 90` | 1 | neutral: NOPs `sub edx, [r8+0x200]`; with one view `x0 == 0` | `GBufferFinalize` reactive-mask pass (`0x24ffff0`) dispatches from `(0,0)` across `[0..x1)` (`#530`), 2026-12-20 | verified (static + live) |
| GBufferDownscaleFullWidth | Patch | `0x24fd912` | `41 8B 81 08 02 00 00 48 8B FA 41 2B 81 00 02 00 00 48 8B D9` | +10 | `41 2B 81 00 02 00 00` -> `90 90 90 90 90 90 90` | 1 | neutral: NOPs `sub eax, [r9+0x200]`; with one view `x0 == 0` so `x1 - 0 == x1` | half-res GBuffer downscale (`0x24fd8f0`) dispatches from `(0,0)` across `[0..x1/2)` (`#530`), 2026-12-19 | verified (static + live) |
| RefractionCopyFullWidth | Patch | `0x257a78c` | `C4 C1 F9 7E C0 C4 E3 F9 16 C2 01 C5 E8 57 D2 48 8B C2 4C 8D 4C 24 40 48 C1 E8 20 41 2B D0` | +27 | `41 2B D0` -> `90 90 90` | 1 | neutral: NOPs `sub edx, r8d`; with one view `x0 == 0` | `PostProcessor` refraction `SceneColor` copy (`0x257a5b0 -> [0x146034ba8]`) blits from `(0,0)` across `[0..x1)` (`#530`), 2026-12-20 | verified (static + live) |
| SSRWaterDomeFullWidth | Patch | `0x257a18f` | `2B 74 24 44 41 B9 01 00 00 00 2B 7C 24 40 48 8B CB C6 44 24 20 00` | +10 | `2B 7C 24 40` -> `90 90 90 90` | 1 | neutral: NOPs `sub edi, [rsp+0x40]`; with one view `x0 == 0` | `SSRWaterDome` (`0x2579d10`) dispatches across `[0..x1)` so `ReflectionTexture` covers View 1 `[x0..x1)` (`#530`), 2026-12-21 | verified (static + live) |
| ForwardPostComputeFullWidth | Patch | `0x25470fd` | `48 8B 9C 24 40 0B 00 00 8B 97 60 11 00 00 44 8B 87 68 11 00 00 41 3B D0 74 24 8B 87 6C 11 00 00 39 87 64 11 00 00 74 16 C5 F8 10 87 60 11 00 00 C5 F9 7E C0 C4 E3 79 16 C1 02 2B C8 EB 30` | +58 | `2B C8` -> `90 90` | 1 | neutral: NOPs `sub ecx, eax`; with one view `x0 == 0` | `ForwardRefractionMip` `(0,0)`-origin post-forward compute pass covers `[0..x1)` (`#530`), 2026-12-21 | verified (static + live) |
| OrderFwdbgPreForwardCopy | Patch | `0x2604cd1` | `83 7C 24 74 5E 75 62 80 3D ?? ?? ?? ?? 00 74 59 48 8B 05 ?? ?? ?? ?? 48 8B D3 48 8B 88 D0 00 00 00` | +7 | `80 3D 12 D3 B9 07 00 74 59` -> `83 7C 24 70 00 74 5B 90 90` | 1 | neutral: tests `cmp dword ptr [rsp+0x70], 0; je 0x2604d33`; with one view `[rsp+0x70]` is always `0` | populates `TI[+0x098]` (`PreForwardSceneColor`) from `TI[+0x038]` (`SceneColor`) on View 1 right after Sky/Atmosphere (`0x2b8020`) and before `ORDER_FWDBG` / `FullResCustomForward` camera-lens water droplets sample it (`#530`), 2026-12-22 | verified (static + live) |
| SsaoJob | Patch | `0x2602486` | `0F 84 ?? ?? ?? ?? E8 ?? ?? ?? ?? 48 85 C0 0F 84 ?? ?? ?? ?? E8 ?? ?? ?? ?? 80 78 62 00` | +0 | `0F 84 88 00 00 00` -> `E9 89 00 00 00 90` | 1 | neutral: `je 0x2602514` after `cmp ebp, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| SsaoMainPath | Patch | `0x25f668d` | `0F 95 C3 88 5C 24 68 E8 ?? ?? ?? ?? 48 85 C0` | +0 | `0F 95 C3` -> `30 DB 90` | 1 | neutral: `setne bl` after `cmp ecx, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| ScreenSpaceShadowClipX1 | Patch | `0x25adcfb` | `EB 05 3B C3 0F 4F C3 C5 A2 59 49 0C C5 A2 5C D1 45 8D 1C 00 C5 F8 57 C0 C5 FA 2A C6` | +16 | `45 8D 1C 00` -> `44 8D 1C 02` | 1 | neutral: `lea r11d, [r8+rax]` -> `lea r11d, [rdx+rax]`; with one view `x0 == y0 == 0` | fixes swapped `y0` (`r8`) vs `x0` (`rdx`) add for clipped `rect.x1` in `ScreenSpaceShadows` (`0x25adb30`, `#539`), 2026-12-22 | verified (static) |
| ScreenSpaceShadowClipY0 | Patch | `0x25add39` | `41 8B C1 EB 05 3B C6 0F 4F C6 C5 A2 59 49 04 44 8D 0C 10 C5 A2 5C C9 C5 F2 59 C4` | +15 | `44 8D 0C 10` -> `45 8D 0C 00` | 1 | neutral: `lea r9d, [rax+rdx]` -> `lea r9d, [r8+rax]`; with one view `x0 == y0 == 0` | fixes swapped `x0` (`rdx`) vs `y0` (`r8`) add for clipped `rect.y0` in `ScreenSpaceShadows` (`0x25adb30`, `#539`), 2026-12-22 | verified (static) |
| ScreenSpaceShadowMainFlag | Patch | `0x25ae4ef` | `41 83 F8 01 C5 F8 11 94 24 20 02 00 00 0F 95 C0 C5 FA 2A C0 48 8B 84 24 88 05 00 00` | +13 | `0F 95 C0` -> `B0 01 90` | 1 | neutral: `setne al` after `cmp r8d, 1`; with one view `r8d == 0 != 1`, so `al == 1` | forces `CB+0xB0 = 1.0f` for View 1 in `ScreenSpaceShadows` (`0x25adb30`, `#539`), 2026-12-22 | verified (static) |
| SsaoDispatchFullWidth | Patch | `0x25f6527` | `41 8B 90 08 02 00 00 4D 8B F0 41 2B 90 00 02 00 00 41 8B 88 0C 02 00 00 41 2B 88 04 02 00 00` | +10 | `41 2B 90 00 02 00 00` -> `90 90 90 90 90 90 90` | 1 | neutral: NOPs `sub edx, [r8+0x200]`; with one view `x0 == 0` | `XeGTAO`/`SSAO` (`0x25f6490`) dispatches from `(0,0)` across `[0..x1)` (`#539`), 2026-12-22 | verified (static) |
| SsaoCbFullWidth | Patch | `0x25f6f4e` | `C5 F0 57 C9 C5 F2 2A C8 41 8B 86 08 02 00 00 41 2B 86 00 02 00 00 80 3D ?? ?? ?? ?? 00 C5 F8 57 C0` | +15 | `41 2B 86 00 02 00 00` -> `90 90 90 90 90 90 90` | 1 | neutral: NOPs `sub eax, [r14+0x200]`; with one view `x0 == 0` | `XeGTAO`/`SSAO` CB UV max covers `[0..x1)` (`#539`), 2026-12-22 | verified (static) |
| SsaoTemporalFullWidth | Patch | `0x25f7f18` | `C5 E8 57 D2 C5 EA 2A D0 41 8B 86 08 02 00 00 41 2B 86 00 02 00 00 C5 FA 2A C8 41 8B 86 1C 02 00 00` | +15 | `41 2B 86 00 02 00 00` -> `90 90 90 90 90 90 90` | 1 | neutral: NOPs `sub eax, [r14+0x200]`; with one view `x0 == 0` | `XeGTAO`/`SSAO` temporal denoise covers `[0..x1)` (`#539`), 2026-12-22 | verified (static) |
| SsaoTemporalPrevFullWidth | Patch | `0x25f7f68` | `C5 D8 57 E4 C5 DA 2A E0 41 8B 86 18 02 00 00 41 2B 86 10 02 00 00 C5 F2 2A C8` | +15 | `41 2B 86 10 02 00 00` -> `90 90 90 90 90 90 90` | 1 | neutral: NOPs `sub eax, [r14+0x210]`; with one view `prev_rect.x0 == 0` | `XeGTAO`/`SSAO` temporal denoise previous-frame extent matches `SsaoTemporalFullWidth` `[0..prev_x1)` (`1.0` ratio on View 1 instead of `0.5`, `#548`), 2026-12-23 | verified (static + live) |
| SsaoUpsampleFullWidth | Patch | `0x25f90ee` | `0F 95 C1 66 89 84 24 98 0B 00 00 41 2B 9E 00 02 00 00 41 2B BE 04 02 00 00 D3 EB D3 EF` | +11 | `41 2B 9E 00 02 00 00` -> `90 90 90 90 90 90 90` | 1 | neutral: NOPs `sub ebx, [r14+0x200]`; with one view `x0 == 0` | `XeGTAO`/`SSAO` final upsample to `TI_SSAO_OUTPUT` covers `[0..x1)` (`#539`), 2026-12-22 | verified (static) |
| ColorizeVolumetricFog | Patch | `0x258d440` | `74 03 44 8B F9 4C 8B AA 38 01 00 00 C4 41 78 10 B6 00 02 00 00` | +0 | `74 03` -> `EB 03` | 1 | neutral: `je 0x258d445` after `cmp eax, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| ColorizeRealSrv | Patch | `0x258d68a` | `74 32 48 8D 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 4C 8B 15 ?? ?? ?? ??` | +0 | `74 32` -> `EB 32` | 1 | neutral: `je 0x258d6be` after `cmp ecx, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| ComposeMainFlag | Patch | `0x255bc26` | `0F 94 C3 88 5C 24 40 E8 ?? ?? ?? ?? 48 85 C0` | +0 | `0F 94 C3` -> `B3 01 90` | 1 | neutral: `sete bl` after `cmp eax, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| ComposePipeline | Patch | `0x255d34b` | `8B 05 ?? ?? ?? ?? C5 78 28 8C 24 50 4E 00 00 41 39 85 9C 08 00 00 75 1B` | +22 | `75 1B` -> `90 90` | 1 | neutral: `jne 0x255d368` after `mov eax, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| ComposeSubPass | Patch | `0x255d53d` | `75 0B 48 8B D6 49 8B CE E8 ?? ?? ?? ?? 41 B9 C6 D3 D7 59` | +0 | `75 0B` -> `90 90` | 1 | neutral: `jne 0x255d54a` after `mov eax, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| ComposeRealTexture | Patch | `0x255d5e3` | `75 14 48 8B 0D ?? ?? ?? ?? 4C 8D 84 24 E0 06 00 00 E8 ?? ?? ?? ??` | +0 | `75 14` -> `90 90` | 1 | neutral: `jne 0x255d5f9` after `mov eax, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| DdgiSampling | Patch | `0x2598a94` | `75 25 41 0F B7 50 04 BE 01 00 00 00 0F B6 C2` | +0 | `75 25` -> `90 90` | 1 | neutral: `jne 0x2598abb` after `mov eax, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| ForwardRealSrv | Patch | `0x2543e3e` | `74 36 48 8D 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? C6 84 24 9C 00 00 00 00` | +0 | `74 36` -> `EB 36` | 1 | neutral: `je 0x2543e76` after `mov eax, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| ForwardMode | Patch | `0x2542ffa` | `41 0F 44 C7 89 44 24 28 48 89 7C 24 20 E8 ?? ?? ?? ??` | +0 | `41 0F 44 C7` -> `44 89 F8 90` | 1 | neutral: `cmove eax, r15d` after `cmp ecx, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| ForwardSubMode | Patch | `0x24ca668` | `41 0F 44 C4 89 44 24 28 48 89 7C 24 20 E8 ?? ?? ?? ?? 4D 8B CF` | +0 | `41 0F 44 C4` -> `44 89 E0 90` | 1 | neutral: `cmove eax, r12d` after `cmp ecx, dword ptr [main]`; differs only when view != main | forward sub-mode pass parity on View 1 (`#530`), 2026-12-20 | verified (static + live) |
| ForwardCollectMainFlag | Patch | `0x2540b09` | `75 03 83 C8 08 44 8B 65 7F 48 8D 4E 28 8B 55 DF` | +0 | `75 03` -> `90 90` | 1 | neutral: `jne` after `cmp eax, dword ptr [main]`; differs only when view != main | forward material/draw collection main-view flag (`#530`), 2026-12-20 | verified (static + live) |
| ForwardCollectMirrorSkipA | Patch | `0x2540b8c` | `74 23 E8 ?? ?? ?? ?? 48 85 C0 74 16 E8 ?? ?? ?? ?? 45 0F B6 E4 80 78 63 00` | +0 | `74 23` -> `EB 23` | 1 | neutral: `je` after `cmp eax, dword ptr [main]`; differs only when view != main | prevents forward draw collection from taking planar-mirror skip on View 1 (`#530`), 2026-12-20 | verified (static + live) |
| ForwardCollectMirrorSkipB | Patch | `0x2540c5e` | `0F 84 91 00 00 00 E8 ?? ?? ?? ?? 48 85 C0 0F 84 83 00 00 00 E8 ?? ?? ?? ?? 80 78 63 00` | +0 | `0F 84 91 00 00 00` -> `E9 92 00 00 00 90` | 1 | neutral: `je` after `cmp eax, dword ptr [main]`; differs only when view != main | unlocks `ForwardCollect` regional copy path on View 1 (`#530`), 2026-12-20 | verified (static + live) |
| ForwardRefractionMipMirrorSkip | Patch | `0x2545c1a` | `74 27 E8 ?? ?? ?? ?? 48 85 C0 74 1D E8 ?? ?? ?? ?? 80 78 63 00` | +0 | `74 27` -> `EB 27` | 1 | neutral: `je` after `cmp eax, dword ptr [main]`; differs only when view != main | prevents `ForwardRefractionMip` from taking mirror skip on View 1 (`#530`), 2026-12-20 | verified (static + live) |
| OutlineDrawMode | Patch | `0x221457b` | `0F 44 C1 48 8D 8C 24 C0 00 00 00 89 44 24 28 48 8D 44 24 50` | +0 | `0F 44 C1` -> `31 C0 90` | 1 | neutral: `cmove eax, ecx` after `cmp ecx, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| OutlinePrepare | Patch | `0x25ff4b6` | `0F 85 ?? ?? ?? ?? 49 8B 06 49 8D 7F 50 48 89 84 24 A0 01 00 00` | +0 | `0F 85 B9 02 00 00` -> `90 90 90 90 90 90` | 1 | neutral: `jne 0x25ff775` after `cmp esi, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| LightPreparePingpong | Patch | `0x2608a83` | `75 2A 48 8B 84 31 70 DA FF FF 0F B7 40 04 C0 E8 04` | +0 | `75 2A` -> `90 90` | 1 | neutral: `jne 0x2608aaf` after `mov r10d, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| LightWorkerMirrorSkip | Patch | `0x2606701` | `74 19 E8 ?? ?? ?? ?? 48 85 C0 74 0F E8 ?? ?? ?? ?? 80 78 63 00 0F 85 ?? ?? ?? ?? 41 83 7E 20 00` | +0 | `74 19` -> `EB 19` | 1 | neutral: `je 0x260671c` after `cmp eax, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| LightHelperMirrorSkip | Patch | `0x24d7359` | `74 19 E8 ?? ?? ?? ?? 48 85 C0 74 0F E8 ?? ?? ?? ?? 80 78 63 00 0F 85 ?? ?? ?? ?? 48 8B 84 24 F0 10 00 00` | +0 | `74 19` -> `EB 19` | 1 | neutral: `je 0x24d7374` after `cmp edi, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| LightParamMain | Patch | `0x260ce45` | `0F 94 C0 88 44 24 28 49 8B D7 48 89 4C 24 20` | +0 | `0F 94 C0` -> `B0 01 90` | 1 | neutral: `sete al` after `cmp eax, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| VolumetricA | Patch | `0x260d513` | `0F 85 ?? ?? ?? ?? 48 8B 06 48 8D 55 30 48 8B CE` | +0 | `0F 85 BD 03 00 00` -> `90 90 90 90 90 90` | 1 | neutral: `jne 0x260d8d6` after `cmp r14d, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| VolumetricB | Patch | `0x260d98c` | `0F 85 ?? ?? ?? ?? 49 8B 45 00 48 8D 55 70 49 8B CD` | +0 | `0F 85 03 05 00 00` -> `90 90 90 90 90 90` | 1 | neutral: `jne 0x260de95` after `cmp esi, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| MainViewEarlyReturn | Patch | `0x260e4a9` | `4D 63 F1 33 FF 44 3B 35 ?? ?? ?? ?? 49 8B F0 4C 8B FA 4C 8B E9 74 07` | +21 | `74 07` -> `EB 07` | 1 | neutral: `je 0x260e4b2` after `cmp r14d, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| SecondaryLight | Patch | `0x260f100` | `0F 85 ?? ?? ?? ?? C4 C1 7A 10 86 10 08 00 00 C5 FA 6F 2D ?? ?? ?? ?? C4 C1 7B 10 A6 08 08 00 00` | +0 | `0F 85 3D 03 00 00` -> `90 90 90 90 90 90` | 1 | neutral: `jne 0x260f443` after `cmp r12d, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| LightSubPass | Patch | `0x2610f89` | `75 69 48 8D 84 24 A0 01 00 00 45 8B C8 4C 8B 84 24 C0 00 00 00` | +0 | `75 69` -> `90 90` | 1 | neutral: `jne 0x2610ff4` after `cmp r8d, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| LightSubCall | Patch | `0x2611b6c` | `75 15 48 89 44 24 28 45 8B C7 48 8B CF` | +0 | `75 15` -> `90 90` | 1 | neutral: `jne 0x2611b83` after `cmp r15d, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| VolumetricSun | Patch | `0x2613a6f` | `0F 85 ?? ?? ?? ?? 49 8B D9 4D 8B D1 8B CE` | +0 | `0F 85 05 10 00 00` -> `90 90 90 90 90 90` | 1 | neutral: `jne 0x2614a7a` after `cmp r12d, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| SunMainBranch | Patch | `0x2613ab5` | `75 BE 44 89 4C 24 48 4C 89 44 24 40 4C 8B C0` | +0 | `75 BE` -> `90 90` | 1 | neutral: `jne 0x2613a75` after `cmp r12d, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| SunFlag | Patch | `0x26140ad` | `0F 94 44 24 50 4C 8B 44 24 70 41 0F B7 0E 49 0F BA F0 18` | +0 | `0F 94 44 24 50` -> `C6 44 24 50 01` | 1 | neutral: `sete byte ptr [rsp + 0x50]` after `cmp ecx, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |
| SecondarySun | Patch | `0x26153b8` | `75 2E 4C 89 54 24 30 48 8D 84 24 E0 00 00 00 48 89 74 24 28` | +0 | `75 2E` -> `90 90` | 1 | neutral: `jne 0x26153e8` after `cmp r13d, dword ptr [main]`; differs only when view != main | full-quality gate report (byte-checked probe patch), 2026-12-15 | verified (static + live) |

**Verified live, 2026-12-15:** four builds of this release DLL ran in the game: the first, the
round-2 build (writes with other threads suspended), the round-3 build (stable suspended set) and
the round-4 build (install at process start, AA and DRS by data writes). Each time every site
matched once in the running game, two views turned on after the warm-up and gameplay showed both
eyes side by side. Round 4 logged the process-start install (44 sites, 40 patches) and
`two-views: on ... anti-aliasing and dynamic resolution off`; F9 then switched to flat
(`two-views: off (flat); the game's single view is used`, the full single view on screen) and
back to two views, both working. The round-5 build (all sites validated before any write, the
hook gated on a fully successful install, cleanup when two views cannot be built) ran the same way:
installed at process start, two views on, F9 to flat and back again working.

**Not found uniquely:** none. Two sites had no unique forward pattern at the patched byte
(`ComposePipeline`, `MainViewEarlyReturn`); their patterns start a few instructions earlier and
reach the site at the listed offset.

**Still owed:** the HUD. The game draws it once over the full side-by-side frame, so it spans both
eyes; splitting it per eye is not done yet.

## Two-real-views vs alternate-eye assessment (rulings 44, 66, 71)

*Ruling 78 (2026-12-15) supersedes ruling 44: alternate-eye is never used. The AER option below is kept as history only.*

`SPEC.md` M37 and rulings 44, 66, and 71 defined a two-tier rule (ruling 78 now leaves only the first tier: two real views) for *DEATH STRANDING 2: ON THE BEACH* on the Strix Halo integrated GPU driving the Xreal One Pro glasses at `3840x1080` @ `60.00 Hz` (`1920x1080` per eye):

1. **Primary target — `stereo_mode = dual` (two real views per engine frame, `>= 30` real fps):**
   - Within each game frame, the world pass executes twice at `1920x1080` per eye before UI composition:
     - **Left eye (`eye = 0`):** shifts `CameraState.WorldTransform.Position` by `-0.5 * ipd_m` along `WorldTransform.Orientation.Col0` (camera right unit vector), applies positive asymmetric frustum convergence shear (`+0.5 * ipd_m / convergence_m`) to `ViewFrustumInfo.Left`/`Right` (`+0x50`, `+0x54`) and `CameraToProjected.col2.x` (`+0x130`), swaps in `prev_world_to_projected[0]` for TAA/PICO motion vectors, and binds viewport/scissor `x = [0..1920)`.
     - **Right eye (`eye = 1`):** shifts `CameraState.WorldTransform.Position` by `+0.5 * ipd_m` along `Col0`, applies negative frustum convergence shear (`-0.5 * ipd_m / convergence_m`), swaps in `prev_world_to_projected[1]`, and binds viewport/scissor `x = [1920..3840)`.
     - **HUD / 2D pass (`D4`, `#447`):** disarms eye camera offset and duplicates 2D UI draws across both `[0..1920)` and `[1920..3840)` halves (`dx = +1920` per `threshold-sbs/gpu.h`) so menus, subtitles, cargo markers, and cutscene overlays sit cleanly at screen depth (`~0 px` disparity).
   - **Decision gate:** `dual` ships as the default (`decima-stereo-mode: dual` in `crates/engine/src/injectors/decima.rs`) whenever Decima's job-graph barriers allow two world submissions per frame without state corruption and `tools/stereo/fps.py` measures `>= 30` real frames per second at `1920x1080` per eye.
2. **RETIRED by ruling 78 (history only, never used): Ruling 44 fallback — `stereo_mode = aer` (alternate-eye rendering at `>= 30` real fps per eye = `60` real fps total):**
   - If Decima's multi-threaded job graph or DirectStorage streaming fences forbid re-entering the world render graph twice inside one `Present` interval—or if two real views drop below `30` real fps on Strix Halo—ruling 44 and ruling 71 authorized `decima-stereo-mode: aer` (superseded: ruling 78 forbids it).
   - In `aer` mode:
     - Even frames (`frame_index & 1 == 0`) offset `CameraState` to the **left eye** (`-0.5 * ipd_m`, `+shear`), read/update `prev_world_to_projected[0]`, render one native `1920x1080` eye view, stash it into `eye_tex[0]`, and composite `[eye_tex[0] | eye_tex[1]]` into the `3840x1080` DX12 swapchain backbuffer at `Present`.
     - Odd frames (`frame_index & 1 == 1`) offset `CameraState` to the **right eye** (`+0.5 * ipd_m`, `-shear`), read/update `prev_world_to_projected[1]`, stash into `eye_tex[1]`, and composite `[eye_tex[0] | eye_tex[1]]` into the `3840x1080` backbuffer.
     - Keeping two independent `prev_world_to_projected[0..1]` matrices prevents Decima's TAA/PICO temporal upscaler from reprojecting frame `N`'s right eye against frame `N-1`'s left eye (`±IPD` oscillation).
   - **Frame-rate floor under ruling 44:** `aer` passes **only** if `DS2.exe` sustains `>= 60` real engine frames per second (`>= 30` real frames per second **per eye**), verified via `tools/stereo/fps.py --per-eye`.

## Counts

Main table: rows 1-2 `verified (static + live)`, rows 3-11 `lead`.

Two real views table: 84 sites (17 hooks, 3 called functions, 3 global reads, 61 patches), each with exactly 1 match in `.text` of `DS2.exe` 1.10.89.0, all `verified` (2026-12-15..2026-12-23).

## On-device binary research commands

Run these read-only commands on the Strix Halo SteamOS machine (`$FLAT3D_RE_HOME` holds local executable copies and Ghidra projects outside git) after [sessions/ds2-d1-offline.toml](../../sessions/ds2-d1-offline.toml) passes and before promoting rows from `lead` to `verified` for [sessions/ds2-d2-shift.toml](../../sessions/ds2-d2-shift.toml):

1. **Record `DS2.exe` SHA-256, byte size, and PE version resource:**
   ```bash
   DS2_EXE="$FLAT3D_RE_HOME/exes/DS2.exe"
   sha256sum "$DS2_EXE"
   stat -c '%s bytes' "$DS2_EXE"
   python3 tools/re/exe_id.py "$DS2_EXE" --json
   ```
   *(Once `sha256sum` is recorded, register the `(slug, version)` entry in `KNOWN_BUILDS` inside `tools/re/exe_id.py` and copy the hash, size, PE version, and `appmanifest_3280350.acf` `buildid` into the header table above.)*

2. **Verify `.text` byte-pattern uniqueness (`count == 1`) offline:**
   ```bash
   python3 third_party/ds2-decima/check_patterns.py "$FLAT3D_RE_HOME/exes/DS2.exe"
   ```

3. **Import `DS2.exe` into memory-guarded headless Ghidra (`tools/ghidra/headless.sh`) and decompile `CameraState` / `StreamingManager` sites:**
   ```bash
   mkdir -p "$FLAT3D_RE_HOME/ghidra-projects/ds2"
   bash tools/ghidra/headless.sh \
     "$FLAT3D_RE_HOME/ghidra-projects/ds2" ds2 \
     -import "$FLAT3D_RE_HOME/exes/DS2.exe" \
     -scriptPath "$PWD/tools/ghidra" \
     -postScript DecompileAt.java
   ```
   Use the resulting decompilation of `CameraState` (`+0xd0` `WorldToCamera`, `+0x110` `CameraToProjected`, `+0x1a0` `WorldToProjected`) and `StreamingManager` (`+0x578` `IStreamingSystem*`) to fill rows 1–9 and 11 with unique `.text` byte patterns (`count == 1`) and promote confirmed rows from `lead` to `verified`.
