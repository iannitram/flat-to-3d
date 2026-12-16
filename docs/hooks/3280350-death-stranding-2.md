# DEATH STRANDING 2: ON THE BEACH: hook-point map (DR, #444)

Ruling 52 hook-point preparation for `steam:3280350` (`SPEC.md` M36, M37, M38; rulings 52, 64, 66, 71, 78; ruling 44 is superseded by 78). Because `DS2.exe` is installed on the owner's Strix Halo SteamOS machine and is not present in the CI build environment, no binary hash, file byte size, or executable RVA is fabricated below, and **zero rows are marked `verified`**. Every row carries status `lead` from audited `GPL-3.0` / `MIT` peer sources ([third_party/ds2-decima/README.md](../../third_party/ds2-decima/README.md) and [third_party/threshold-sbs/README.md](../../third_party/threshold-sbs/README.md)) as a Ruling-52 verification checklist until confirmed on the installed `DS2.exe`. No runtime code in [games/death-stranding-2/README.md](../../games/death-stranding-2/README.md) uses a hardcoded RVA.

| Header | Value |
|---|---|
| File | `DS2.exe` |
| SHA-256 | `pending on-device tools/re/exe_id.py` (never fabricated) |
| Size | `pending on-device stat` (never fabricated) |
| File version | `pending on-device PE version scan` (peer reference build: `1.10.89.0`) |
| Steam build id | `pending on-device appmanifest_3280350.acf` |
| Image base | `pending on-device PE OptionalHeader.ImageBase check` (standard x64 PE32+ image; `.text` bounds resolved dynamically at runtime from `IMAGE_NT_HEADERS64`) |
| Researched | static peer/RTTI preparation (2026-12-13); binary SHA-256 and RVA confirmation pending `tools/re/exe_id.py` + `tools/ghidra/headless.sh` + `third_party/ds2-decima/check_patterns.py` on the installed Strix Halo `DS2.exe`; peer reference build is `DS2.exe` v1.10.89.0 |

## Conventions

- RVA = address minus image base. Offsets (`+0x...`) are byte offsets inside a Decima C++ / RTTI object.
- Pattern: hex bytes, `??` (or `?`) = wildcard byte for RIP-relative displacements or call targets. Each `.text` pattern must be searched across the executable's `.text` section and match **exactly once** (`count == 1`).
- Method abbreviations: **RTTI** = Decima `DecimaRTTICompound` reflection table (`odradek-game-ds2` / `libdecima_rtti`); **strxref** = RIP-relative `lea` to an ASCII/UTF-16 string; **disasm** = Ghidra / capstone disassembly; **scan** = masked byte-pattern search over `.text`; **import** = PE import / COM vtable wrap requiring no `.exe` RVA.
- **Ruling 52 enforcement:** No runtime hook activates on an unverified RVA; pattern scans verify uniqueness in `.text` at load time and abort cleanly to flat if a signature does not match uniquely (`count != 1`).

## Map

| # | Item | RVA / offset | Unique pattern (matches in `.text`) | How found (tool, method, date) | Status | Checklist |
|---|---|---|---|---|---|---|
| 1 | `StreamingManager::StreamingManager` ctor | `pending on-device scan` (resolved dynamically via `.text` scan) | `48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 48 89 7C 24 20 41 56 48 83 EC 20 33 ED 48 8D 05` (expected `1` in `.text`; confirm via `check_patterns.py`) | scan, peer signature from `third_party/ds2-decima/ds2_camera_hooks.cpp` (`kSigConstructor`), 2026-12-13 | lead | `ds2-arachnophobia-mod` v1.10.89.0 (`kSigConstructor`) |
| 2 | `gStreamingManager` RIP-relative store | `pending on-device scan` (`mov [rip+disp32], rax`; disp32 at `+3`, next RIP at `+7`) | `48 89 05 ?? ?? ?? ?? E8 ?? ?? ?? ?? 33 D2 41 B8 F8 0A 00 00 48 8B C8 48 8B D8 E8` (expected `1` in `.text`; confirm via `check_patterns.py`) | scan, peer signature from `third_party/ds2-decima/ds2_camera_hooks.cpp` (`kSigInstance`), 2026-12-13 | lead | `ds2-arachnophobia-mod` v1.10.89.0 (`kSigInstance`) |
| 3 | `IStreamingSystem*` pointer & `AddEventListener` | `StreamingManager + 0x578` (`IStreamingSystem*`); `vtable[3]` (`+0x18`) validated inside `DS2.exe` before calling `AddEventListener` | none (struct member read off row 1 / row 2 `StreamingManager*` instance after `VirtualQuery` + module-bounds check) | RTTI + disasm checklist from `ds2_camera_hooks.cpp` (`Register`: delivers live `(RTTIRefObject*, const RTTI*)` via `OnFinishLoadGroup` / `OnBeforeUnloadGroup`), 2026-12-13 | lead | `death-stranding-2-localizer` / `ds2-arachnophobia-mod` (`kStreamingSystemOffset = 0x578`) |
| 4 | `ViewFrustumInfo` layout | size `0x60` (`96` B): `WorldTransform` `+0x00` (`Position` `3 x f64` `+0x00`, `Orientation` `RotMatrix` `+0x18` with right-vector `Col0` `+0x18`), `Near` `+0x40`, `Far` `+0x44`, `Top` `+0x48`, `Bottom` `+0x4c`, `Left` `+0x50`, `Right` `+0x54`, `ProjectionMode` `+0x58` | none (RTTI compound layout; cross-check `DecimaRTTICompound::size == 0x60` and attribute offsets on device) | RTTI dump inspection (`third_party/ds2-decima/odradek_ds2_camera_types.json`), 2026-12-13 | lead | `odradek-game-ds2` `types.json` (`ViewFrustumInfo`) |
| 5 | `CameraState` layout | inherits `ViewFrustumInfo` `+0x00` (`0x60` B); `BaseFrustum` `+0x60` (`Frustum`, `0x70` B), `WorldToCamera` `+0xd0` (`WorldTransform`, `0x40` B), `CameraToProjected` `+0x110` (`Mat44`, `0x40` B), `ProjectedToCamera` `+0x150` (`Mat44`, `0x40` B), `WorldToProjected` `+0x1a0` (`Mat44`, `0x40` B) | none (RTTI compound layout; cross-check via live `DecimaRTTICompound` descriptor and Ghidra write-xrefs on device) | RTTI dump inspection (`third_party/ds2-decima/odradek_ds2_camera_types.json`), 2026-12-13 | lead | `odradek-game-ds2` `types.json` (`CameraState`) |
| 6 | `CameraEntity` layout | inherits `Entity` `+0x00`; `Orientation` `+0xe8` (`WorldTransform`), `FOV` `+0x3d4` (`f32`), `NearFuzzy` `+0x3f8`, `NearPlane` `+0x43c` (`f32`), `FarPlane` `+0x440` (`f32`) | none (streamed `RTTIRefObject` discovered by `strcmp(compound->type_name, "CameraEntity") == 0`) | RTTI dump inspection (`odradek_ds2_camera_types.json` + `games/death-stranding-2/README.md`), 2026-12-13 | lead | `odradek-game-ds2` `types.json` (`CameraEntity`) |
| 7 | `DSCameraParameter` layout | inherits `CoreObject` `+0x00`; `Type` `+0x28` (`EDSCameraType`, `u8`, `Around == 12`), `BaseOffset` `+0x30` (`CameraParmVec3`, `.Val` `+0x10`), `Distance` `+0x98` (`CameraParmFloat`, `.Val` `+0x10`), `Offset` `+0xd0` (`CameraParmVec3`, `.Val` `+0x10`), `FOV` `+0xf0` (`CameraParmFloat`, `.Val` `+0x10`), `CenterShift` `+0x130` (`CameraParmVec2`, `.Val` `+0x10`), `NearPlane` `+0x4d0` (`CameraParmFloat`, `.Val` `+0x10`) | none (streamed `RTTIRefObject` discovered via row 3 listener with `compound->size >= 464`) | RTTI dump + runtime offset cross-check (`odradek_ds2_camera_types.json` + `ds2_camera_hooks.cpp` lines 78-126), 2026-12-13 | lead | `odradek-game-ds2` + `ds2-arachnophobia-mod` (`kCamTypeOffset = 40`, `kCamDistanceOffsets = {152, 416, 440}`, `kParmValOffset = 16`): **agrees** |
| 8 | `CameraState` matrix builder (`WorldToCamera` -> `WorldToProjected`) | `pending on-device Ghidra disasm` (function writing `CameraState + 0x110` `CameraToProjected` and `CameraState + 0x1a0` `WorldToProjected` from `ViewFrustumInfo`) | `pending on-device .text pattern extraction` (must verify `count == 1` across `.text`) | disasm plan: locate `DecimaRTTICompound` for `"CameraState"` via string xref, trace callers / SIMD matrix stores to displacements `0x110`, `0x150`, and `0x1a0`, 2026-12-13 | lead | `odradek-game-ds2` `CameraState` offsets (`+0xd0`, `+0x110`, `+0x150`, `+0x1a0`) |
| 9 | `prevViewProj` / motion-vector temporal history buffer (`EAAMode`) | `pending on-device Ghidra disasm` (`EAAMode` enum: `4 = TAA`, `5 = PICO`, `6 = INTEL_TAA`, `7 = NX UPSCALER`, `8 = NX UPSCALER NATIVE`) | `pending on-device .text pattern extraction` | RTTI + disasm plan: trace readers of `CameraState + 0x1a0` (`WorldToProjected`) into the per-frame D3D12 camera constant buffer and previous-frame `WorldToProjected` ring slot, 2026-12-13 | lead | `odradek-game-ds2` `EAAMode` + `threshold-sbs/eyestate.h` per-eye history swap |
| 10 | DXGI / D3D12 swapchain `Present` & `ExecuteCommandLists` | no `.exe` RVA required (`dxgi.dll` `CreateDXGIFactory1` / `CreateDXGIFactory2` export & COM vtable slots: `IDXGISwapChain::Present` slot 8, `ID3D12CommandQueue::ExecuteCommandLists` slot 10, `ID3D12GraphicsCommandList::RSSetViewports` slot 21, `RSSetScissorRects` slot 22) | none (`GetModuleHandleW(L"dxgi.dll")` / `GetProcAddress` + COM interface vtable wrap) | import / COM vtable architecture from `third_party/threshold-sbs/gpu.h` & `window.h`, 2026-12-13 | lead | `threshold-sbs` (`gpu_attach`, `window_present`) & `3768760-007-first-light.md` row 15 |
| 11 | Decima 2D UI / HUD render pass boundary | `pending on-device RenderDoc / command-list viewport probe` (screen-depth `~0 px` disparity pass after world post-process and before `IDXGISwapChain::Present`) | `pending on-device pass boundary or draw-duplication arm point` | D3D12 command-list viewport/draw inspection plan (`threshold-sbs` `gpu_dup_arm(+1920)` HUD draw replay into `[0..1920)` and `[1920..3840)`), 2026-12-13 | lead | `threshold-sbs/gpu.h` (`gpu_dup_install`, `gpu_dup_arm`) for `D4` (`#447`) |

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

Main table: 11 rows, **0 `verified`** and **11 `lead`** (Ruling 52 pre-device map; every row promotes to `verified` only after direct static/live analysis on the Strix Halo `DS2.exe`).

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
