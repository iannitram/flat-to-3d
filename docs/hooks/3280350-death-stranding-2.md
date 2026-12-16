# DEATH STRANDING 2: ON THE BEACH: hook-point map (DR, #444)

Ruling 52 hook-point preparation for `steam:3280350` (`SPEC.md` M36, M37, M38; rulings 52, 64, 66, 71, 78; ruling 44 is superseded by 78). The exe identity below was read from the installed `DS2.exe` on 2026-12-15. Rows 1 and 2 and all 48 rows of the "Two real views" table are `verified`; every other row of the main map still carries status `lead` from audited `GPL-3.0` / `MIT` peer sources ([third_party/ds2-decima/README.md](../../third_party/ds2-decima/README.md) and [third_party/threshold-sbs/README.md](../../third_party/threshold-sbs/README.md)) as a Ruling-52 verification checklist until confirmed on the installed `DS2.exe`. No runtime code in [games/death-stranding-2/README.md](../../games/death-stranding-2/README.md) uses a hardcoded RVA.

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
previous; half width rounded down to a multiple of 8) and `+0x18 = {0,0}`. Each eye's camera is
rebuilt from the record's `ViewFrustumInfo` (`+0x20`): moved `-IPD/2` (left) or `+IPD/2` (right)
along `orientation.col0`, horizontal frustum halved around its centre and shifted by
`-d * near / convergence`, then `CameraStateSetFromFrustum` builds the camera, `RecordFromCamera`
writes it into the record, and the CamSnap at `+0x430` (0x90 bytes) is copied to `+0x4c0`. Each
frame the view-mode array (global pointer at RVA `0x6f38b30`, read by `ViewModeArrayRead`) gets
`[1] = 1` so view 1 is post-processed. The game draws the side-by-side frame itself, so `Present`
passes it through unchanged. Two views from the very first scene frame hung the game (cause
unknown); hence the 300-frame warm-up.

**Ruling 52.** Every site below is found by its pattern, which must match exactly once in `.text`;
the bytes at the site are then checked (`old`). Only when every site of the enabled groups is
found and checked does the DLL write anything; otherwise it logs each missing site
(`ruling-52: two-views site ...`) and the game runs flat with nothing changed. `AntiAliasOff`
sites are always needed with two views: anti-aliasing is forced off, and `ds2_aa_off=0` is overridden (logged) because the two views share one temporal history until each eye gets its own. Matches were counted in `.text` of the
build above with `probe.py count` and `tools/re/test_ds2_decima.py`.

| Site | Group | Kind | RVA | Pattern | Site offset | Bytes | Matches | How found | Status |
|---|---|---|---|---|---|---|---|---|---|
| SourceSetConsumer | Core | Hook | `0x25d3150` | `48 8B C4 56 41 56 48 81 EC 48 01 00 00 48 83 B9 A8 00 00 00 00` | +0 | checks `48 8B C4 56 41 56 48 81 EC 48 01 00 00 48 83 B9 A8 00 00 00 00` | 1 | live probe 2026-12-15 (RenderSystem source-set consumer, called from RepresentationManagerGame); prologue pattern | verified (static + live) |
| CameraStateSetFromFrustum | Core | Function | `0x2731730` | `48 89 5C 24 18 56 57 41 56 48 81 EC F0 00 00 00 48 8B 05 ?? ?? ?? ?? 48 33 C4 48 89 84 24 E0 00 00 00 C5 FC 10 02` | +0 | checks `48 89 5C 24 18 56 57 41 56 48 81 EC F0 00 00 00` | 1 | peer-style prologue pattern from the probe build; probe.py count | verified (static + live) |
| RecordFromCamera | Core | Function | `0x263e310` | `48 8B C4 48 89 58 10 48 89 70 18 57 41 56 41 57 48 81 EC A0 00 00 00` | +0 | checks `48 8B C4 48 89 58 10 48 89 70 18` | 1 | live probe 2026-12-15 (fills record +0x20..+0x1ff, +0x2f0, +0x430, +0x570, +0x7f0); prologue pattern | verified (static + live) |
| ViewModeArrayRead | Core | RipRead | `0x2509e70` | `48 8B 05 ?? ?? ?? ?? 41 80 3C 06 01 0F 87 ?? ?? ?? ?? C5 FC 10 85 B0 00 00 00` | +0 | checks `48 8B 05` | 1 | probe.py callers of the view-mode array pointer; the read in PostProcessingJobID; disp32 at +3, next at +7 | verified (static + live) |
| PrioritizeLightsViewLoop | Core | Patch | `0x2600af5` | `48 63 35 ?? ?? ?? ?? 4C 8D 3D ?? ?? ?? ?? 33 DB 89 75 9F` | +0 | `48 63 35 5C 5D C6 03` -> `48 63 32 48 FF CE 90` | 1 | live probe 2026-12-15: view 1's light list was never built; `movsxd rsi,[rip+X]` -> `movsxd rsi,[rdx]; dec rsi; nop` | verified (static + live) |
| ApplyColorizeMainView | Core | Patch | `0x2603978` | `3B F2 75 04 33 C9 EB 05 B9 01 00 00 00` | +2 | `75 04` -> `90 90` | 1 | live probe 2026-12-15: non-main views got a raw copy; pattern starts 2 bytes before at `cmp esi, edx` | verified (static + live) |
| WaterSurfaceDepth | Core | Patch | `0x26013c6` | `0F 85 ?? ?? ?? ?? 48 8B 3D ?? ?? ?? ?? 8B DE 83 E3 03` | +0 | `0F 85 ED 00 00 00` -> `90 90 90 90 90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| VolumeLightAmount | Core | Patch | `0x2601a00` | `0F 85 ?? ?? ?? ?? 4C 8B 3D ?? ?? ?? ?? 8B DF 83 E3 03` | +0 | `0F 85 19 03 00 00` -> `90 90 90 90 90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| LightComposeMirrorSkip | Core | Patch | `0x2603429` | `74 19 E8 ?? ?? ?? ?? 48 85 C0 74 0F E8 ?? ?? ?? ?? 80 78 63 00 0F 85 ?? ?? ?? ?? 48 8B 8F 80 00 00 00` | +0 | `74 19` -> `EB 19` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| LightComposeDdgiPass0 | Core | Patch | `0x2603569` | `0F 85 ?? ?? ?? ?? 4C 8B 35 ?? ?? ?? ?? 8B DE B9 10 12 00 00` | +0 | `0F 85 B8 00 00 00` -> `90 90 90 90 90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| FullResCustomForward | Core | Patch | `0x26043f6` | `0F 85 ?? ?? ?? ?? 48 8B 35 ?? ?? ?? ?? 8B DF 83 E3 03` | +0 | `0F 85 C3 01 00 00` -> `90 90 90 90 90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| ForwardBgFgOutlineBg | Core | Patch | `0x2604f95` | `75 76 48 8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 4C 8B 85 80 00 00 00` | +0 | `75 76` -> `90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| ForwardBgFgOutlineFg | Core | Patch | `0x2604fd4` | `75 37 48 8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 4C 8B 85 80 00 00 00` | +0 | `75 37` -> `90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| GBufferFinalizeMirrorFlag | Core | Patch | `0x2601f2b` | `74 1A E8 ?? ?? ?? ?? 48 85 C0 74 10 E8 ?? ?? ?? ?? 80 78 63 00` | +0 | `74 1A` -> `EB 1A` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| GBufferFinalizeFull | Core | Patch | `0x2601fa1` | `0F 85 ?? ?? ?? ?? 4C 8B C6 48 8B D3 49 8B CE` | +0 | `0F 85 F9 01 00 00` -> `90 90 90 90 90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| SsaoJob | Core | Patch | `0x2602486` | `0F 84 ?? ?? ?? ?? E8 ?? ?? ?? ?? 48 85 C0 0F 84 ?? ?? ?? ?? E8 ?? ?? ?? ?? 80 78 62 00` | +0 | `0F 84 88 00 00 00` -> `E9 89 00 00 00 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| SsaoMainPath | Core | Patch | `0x25f668d` | `0F 95 C3 88 5C 24 68 E8 ?? ?? ?? ?? 48 85 C0` | +0 | `0F 95 C3` -> `30 DB 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| ColorizeVolumetricFog | Core | Patch | `0x258d440` | `74 03 44 8B F9 4C 8B AA 38 01 00 00 C4 41 78 10 B6 00 02 00 00` | +0 | `74 03` -> `EB 03` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| ColorizeRealSrv | Core | Patch | `0x258d68a` | `74 32 48 8D 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 4C 8B 15 ?? ?? ?? ??` | +0 | `74 32` -> `EB 32` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| ComposeMainFlag | Core | Patch | `0x255bc26` | `0F 94 C3 88 5C 24 40 E8 ?? ?? ?? ?? 48 85 C0` | +0 | `0F 94 C3` -> `B3 01 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| ComposePipeline | Core | Patch | `0x255d34b` | `8B 05 ?? ?? ?? ?? C5 78 28 8C 24 50 4E 00 00 41 39 85 9C 08 00 00 75 1B` | +22 | `75 1B` -> `90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| ComposeSubPass | Core | Patch | `0x255d53d` | `75 0B 48 8B D6 49 8B CE E8 ?? ?? ?? ?? 41 B9 C6 D3 D7 59` | +0 | `75 0B` -> `90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| ComposeRealTexture | Core | Patch | `0x255d5e3` | `75 14 48 8B 0D ?? ?? ?? ?? 4C 8D 84 24 E0 06 00 00 E8 ?? ?? ?? ??` | +0 | `75 14` -> `90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| DdgiSampling | Core | Patch | `0x2598a94` | `75 25 41 0F B7 50 04 BE 01 00 00 00 0F B6 C2` | +0 | `75 25` -> `90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| ForwardDrawMainPath | Core | Patch | `0x2545614` | `75 39 8B 53 20 8D 0C 89 48 8B 05 ?? ?? ?? ??` | +0 | `75 39` -> `90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| ForwardRealSrv | Core | Patch | `0x2543e3e` | `74 36 48 8D 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? C6 84 24 9C 00 00 00 00` | +0 | `74 36` -> `EB 36` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| ForwardMode | Core | Patch | `0x2542ffa` | `41 0F 44 C7 89 44 24 28 48 89 7C 24 20 E8 ?? ?? ?? ??` | +0 | `41 0F 44 C7` -> `44 89 F8 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| ForwardMaterialBind | Core | Patch | `0x25442c8` | `0F 85 ?? ?? ?? ?? 8B 17 8B C2 C1 E8 0E` | +0 | `0F 85 C0 00 00 00` -> `90 90 90 90 90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| OutlineDrawMode | Core | Patch | `0x221457b` | `0F 44 C1 48 8D 8C 24 C0 00 00 00 89 44 24 28 48 8D 44 24 50` | +0 | `0F 44 C1` -> `31 C0 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| OutlinePrepare | Core | Patch | `0x25ff4b6` | `0F 85 ?? ?? ?? ?? 49 8B 06 49 8D 7F 50 48 89 84 24 A0 01 00 00` | +0 | `0F 85 B9 02 00 00` -> `90 90 90 90 90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| LightPreparePingpong | Core | Patch | `0x2608a83` | `75 2A 48 8B 84 31 70 DA FF FF 0F B7 40 04 C0 E8 04` | +0 | `75 2A` -> `90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| LightWorkerMirrorSkip | Core | Patch | `0x2606701` | `74 19 E8 ?? ?? ?? ?? 48 85 C0 74 0F E8 ?? ?? ?? ?? 80 78 63 00 0F 85 ?? ?? ?? ?? 41 83 7E 20 00` | +0 | `74 19` -> `EB 19` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| LightHelperMirrorSkip | Core | Patch | `0x24d7359` | `74 19 E8 ?? ?? ?? ?? 48 85 C0 74 0F E8 ?? ?? ?? ?? 80 78 63 00 0F 85 ?? ?? ?? ?? 48 8B 84 24 F0 10 00 00` | +0 | `74 19` -> `EB 19` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| LightParamMain | Core | Patch | `0x260ce45` | `0F 94 C0 88 44 24 28 49 8B D7 48 89 4C 24 20` | +0 | `0F 94 C0` -> `B0 01 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| VolumetricA | Core | Patch | `0x260d513` | `0F 85 ?? ?? ?? ?? 48 8B 06 48 8D 55 30 48 8B CE` | +0 | `0F 85 BD 03 00 00` -> `90 90 90 90 90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| VolumetricB | Core | Patch | `0x260d98c` | `0F 85 ?? ?? ?? ?? 49 8B 45 00 48 8D 55 70 49 8B CD` | +0 | `0F 85 03 05 00 00` -> `90 90 90 90 90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| MainViewEarlyReturn | Core | Patch | `0x260e4a9` | `4D 63 F1 33 FF 44 3B 35 ?? ?? ?? ?? 49 8B F0 4C 8B FA 4C 8B E9 74 07` | +21 | `74 07` -> `EB 07` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| SecondaryLight | Core | Patch | `0x260f100` | `0F 85 ?? ?? ?? ?? C4 C1 7A 10 86 10 08 00 00 C5 FA 6F 2D ?? ?? ?? ?? C4 C1 7B 10 A6 08 08 00 00` | +0 | `0F 85 3D 03 00 00` -> `90 90 90 90 90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| LightSubPass | Core | Patch | `0x2610f89` | `75 69 48 8D 84 24 A0 01 00 00 45 8B C8 4C 8B 84 24 C0 00 00 00` | +0 | `75 69` -> `90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| LightSubCall | Core | Patch | `0x2611b6c` | `75 15 48 89 44 24 28 45 8B C7 48 8B CF` | +0 | `75 15` -> `90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| VolumetricSun | Core | Patch | `0x2613a6f` | `0F 85 ?? ?? ?? ?? 49 8B D9 4D 8B D1 8B CE` | +0 | `0F 85 05 10 00 00` -> `90 90 90 90 90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| SunMainBranch | Core | Patch | `0x2613ab5` | `75 BE 44 89 4C 24 48 4C 89 44 24 40 4C 8B C0` | +0 | `75 BE` -> `90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| SunFlag | Core | Patch | `0x26140ad` | `0F 94 44 24 50 4C 8B 44 24 70 41 0F B7 0E 49 0F BA F0 18` | +0 | `0F 94 44 24 50` -> `C6 44 24 50 01` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| SecondarySun | Core | Patch | `0x26153b8` | `75 2E 4C 89 54 24 30 48 8D 84 24 E0 00 00 00 48 89 74 24 28` | +0 | `75 2E` -> `90 90` | 1 | full-quality gate report 2026-12-15 (byte-checked probe patch) | verified (static + live) |
| AaResolveMode | AntiAliasOff | Patch | `0x25d6d61` | `44 8B 9F 90 00 00 00 41 83 FB FF 75 15 44 8B 9F 94 00 00 00` | +0 | `44 8B 9F 90 00 00 00` -> `45 31 DB 90 90 90 90` | 1 | AA-mode consumer, verified in .re/DS2.exe 2026-12-15 | verified (static + live) |
| AaJitterMode | AntiAliasOff | Patch | `0x25d2e84` | `44 8B 8D 90 00 00 00 45 33 F6 41 8B F1 41 83 F9 FF` | +0 | `44 8B 8D 90 00 00 00` -> `45 31 C9 90 90 90 90` | 1 | AA-mode consumer, verified in .re/DS2.exe 2026-12-15 | verified (static + live) |
| AaDrsMode | AntiAliasOff | Patch | `0x25d564b` | `8B 99 90 00 00 00 48 8B F9 C5 F8 29 B4 24 B0 00 00 00 C5 FA 10 35 ?? ?? ?? ??` | +0 | `8B 99 90 00 00 00` -> `31 DB 90 90 90 90` | 1 | AA-mode consumer, verified in .re/DS2.exe 2026-12-15 | verified (static + live) |
| AaDrsOff | AntiAliasOff | Patch | `0x25d56b6` | `0F 84 ?? ?? ?? ?? 83 FB 08 0F 87 ?? ?? ?? ?? B8 BD 01 00 00` | +0 | `0F 84 42 04 00 00` -> `E9 43 04 00 00 90` | 1 | AA-mode consumer, verified in .re/DS2.exe 2026-12-15 | verified (static + live) |

**Verified live twice, 2026-12-15, with this release DLL:** the first build, and the round-2 build (all code writes made with every other thread suspended). Both times every one of the 48 sites matched once in the running game (`two-views: armed (48 sites, 44 patches, anti-aliasing off)`), `two-views: on` followed after the warm-up, and gameplay showed both eyes side by side.

**How code is written.** Install runs at the first `version.dll` call (outside the loader lock), not in `DllMain`; game threads may already exist then, so every write (the 44 patches and the hook jump, one batch) happens with every other thread suspended. The suspended set must be stable: list the process's threads (`NtQuerySystemInformation` into a buffer reserved up front, because Wine's Toolhelp allocates from the heap), suspend each one not yet suspended, list again, and repeat until a list finds no new thread (at most 6 lists). A list error, or a thread that cannot be opened, suspended or have its context read, refuses the batch; only a thread that exited before it could be opened is skipped. Then the writes are made only when no thread's RIP is inside a range being written; otherwise everything is resumed and it retries, and after 8 tries writes nothing. The trampoline is published before its jump is written. Each page's original protection is recorded on its first unprotect and put back on success and on rollback; if it cannot be put back on success, the whole batch is rolled back, so success is never reported with a page left writable. A failed write puts back every earlier one; any byte restore or page protection that could not be put back is logged by site name or page. Nothing logs or allocates from the heap while threads are suspended.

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

Two real views table: 48 sites (1 hook, 2 called functions, 1 global read, 44 patches), each with exactly 1 match in `.text` of `DS2.exe` 1.10.89.0, all `verified (static + live)` (2026-12-15).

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
