# Death Stranding 2 (`steam:3280350`, Decima, DX12) — Peer Hook & RTTI Reference (`#444`, `#445`)

Actionable Decima engine entry points, PE byte signatures, and exact runtime camera / frustum RTTI
layouts gathered from three `GPL-3.0` peers to accelerate `DR` (`#444`, `M36`), `D2` (`#445`), and
`D3` (`#446`). All raw peer sources are staged under
[../../third_party/ds2-decima/README.md](../../third_party/ds2-decima/README.md).

## Execution gate (`M36`, ruling 7)

Per `M36`, before injecting any proxy DLL into `DS2.exe`, device check `DR` (`#444`) must first
verify unmodded offline launch on SteamOS (`flat3d-run` off, network off) and record the graphics
API (`DX12` via `vkd3d-proton` + `dstorage.dll`) and any PlayStation overlay behavior.

## Verified `DS2.exe` hook & loader findings (`ahvonenj/ds2-arachnophobia-mod`)

- **Proxy DLL vector:** `DS2.exe` (verified on Steam build `1.10.89.0`) loads `version.dll` from the
  executable folder under Windows/Proton without modifying game archives—the exact same proxy vector
  already built in `games/alan-wake-2/proxy/` (`flat3d-aw2-proxy`). Crash-reporter child processes
  also load `version.dll`, so `DllMain` must check `GetModuleFileNameW(nullptr)` for `DS2.exe`
  before attaching hooks.
- **Verified `.text` IDA byte patterns (`DS2.exe` v`1.10.89.0`):**
  - `StreamingManager::StreamingManager`:
    `48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 48 89 7C 24 20 41 56 48 83 EC 20 33 ED 48 8D 05`
  - `StreamingManager` singleton store (`mov cs:gStreamingManager, rax`):
    `48 89 05 ? ? ? ? E8 ? ? ? ? 33 D2 41 B8 F8 0A 00 00 48 8B C8 48 8B D8 E8`
  - `IStreamingSystem*` lives at `*(StreamingManager + 0x578)`; calling
    `system->AddEventListener(&listener)` delivers live `RTTIRefObject*` + `const RTTI*` pointers
    for every streamed `CameraEntity` and `DSCameraParameter` instance.
  - `tools/check_patterns.py` (`third_party/ds2-decima/check_patterns.py`) checks pattern uniqueness
    offline against `DS2.exe`'s `.text` section before running on device.

## Exact DS2 Decima camera & frustum RTTI layouts (`ShadelessFox/odradek`)

Extracted from `odradek-game-ds2` (`20,106` dumped DS2 RTTI types; full camera subset staged in
`third_party/ds2-decima/odradek_ds2_camera_types.json`):

| Decima RTTI Type | Base / Size | Key stereo fields & byte offsets |
|---|---|---|
| `ViewFrustumInfo` | `0x60` (`96` B) | `WorldTransform` (`+0`, `64` B: `Position` double-vec + `Orientation` `RotMatrix`), `Near` (`+64`, `f32`), `Far` (`+68`, `f32`), `Top` (`+72`, `f32`), `Bottom` (`+76`, `f32`), `Left` (`+80`, `f32`), `Right` (`+84`, `f32`), `ProjectionMode` (`+88`, `EProjectionMode`) |
| `CameraState` | inherits `ViewFrustumInfo` (`+0`) | `BaseFrustum` (`+96`), `WorldToCamera` (`+208`, `Mat34`/`WorldTransform`), `CameraToProjected` (`+272`, `Mat44`), `ProjectedToCamera` (`+336`, `Mat44`), `WorldToProjected` (`+416`, `Mat44`) |
| `CameraEntity` | inherits `Entity` (`+0`) | `Orientation` (`+232`, `WorldTransform`), `FOV` (`+980`, `f32`), `NearPlane` (`+1084`, `f32`), `FarPlane` (`+1088`, `f32`) |
| `DSCameraParameter` | inherits `RTTIRefObject` (`+0`) | `Type` (`+40`, `Around == 12`), `BaseOffset` (`+48`), `Distance` (`+152`, `CameraParmFloat`, `.Val` at `+16`), `Offset` (`+208`), `FOV` (`+240`), `CenterShift` (`+304`), `DistanceAtRotXMin` (`+416`), `DistanceAtRotXMax` (`+440`), `NearPlane` (`+1232`) |
| `EAAMode` | enum (`u8`/`u32`) | `0 = None`, `1 = FXAA`, `2 = SMAA_1X`, `3 = CustomJitter`, `4 = TAA`, `5 = PICO`, `6 = INTEL_TAA`, `7 = NX UPSCALER`, `8 = NX UPSCALER NATIVE` |

## Wiring plan for `D2` (`#445`) and `D3` (`#446`)

1. **Rust proxy scaffold (`D2`, `#445`):** Clone `games/alan-wake-2/proxy` into a DS2 `version.dll`
   proxy crate, drop in `third_party/ds2-decima/decima_rtti_sys.rs` + `pe_pattern_scan.rs` from
   `cauldronloader/cauldron` (note Cauldron's own `cauldron_game_detection` stops at `ds.exe` DSDC
   and does not detect `DS2.exe`, so our proxy owns `DS2.exe` initialization directly), and hook the
   `CameraState` / `ViewFrustumInfo` update to log live `Position`, `FOV`, `Near`/`Far`, and
   `CameraToProjected` matrices during gameplay and cutscenes.
2. **Stereo render & `3840x1080` Full SBS (`D3`, `#446`):** Offset `CameraState.WorldTransform` by
   `+/- IPD / 2` along the camera right basis vector and apply asymmetric `Left`/`Right` tangents
   (`+80`, `+84`) or `CenterShift` (`+304`) before `CameraToProjected` (`+272`) and
   `WorldToProjected` (`+416`) are consumed, outputting left (`0..1920`) and right (`1920..3840`)
   into the `3840x1080` DX12 swapchain per `third_party/threshold-sbs/` (ruling 64; alternate-eye
   fallback at 30+ real FPS/eye only if two-pass submission hits Decima job barriers under ruling 44).
