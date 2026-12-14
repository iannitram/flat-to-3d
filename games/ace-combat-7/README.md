# ACE COMBAT 7: SKIES UNKNOWN — Clean-Room UE 4.18 `IStereoRendering` Plugin (`route: ac7-sbs`)

Clean-room GPL-3.0-only Windows x64 `version.dll` proxy for *ACE COMBAT 7: SKIES UNKNOWN* (`steam:502500`, `Ace7Game.exe` v2.2.1.16, Steam build `9855922`, Unreal Engine 4.18, Direct3D 11; SPEC M20, issues `#286`, `#41`, `#47`).

## Architecture

Static binary analysis in [`docs/hooks/502500-ace-combat-7.md`](../../docs/hooks/502500-ace-combat-7.md) (`AR`, `#286`) established that `Ace7Game.exe` omits Unreal 4's `FFakeStereoRendering` / `-emulatestereo` device, while retaining native two-pass `IStereoRendering` calls through `UEngine::StereoRenderingDevice` (`TSharedPtr<IStereoRendering>` at `GEngine + 0xAC8`).

1. **Loader-lock-safe `version.dll` forwarder (`src/proxy_version.cpp`):** Loaded via `WINEDLLOVERRIDES="version=n,b"` alongside `Ace7Game.exe` with `XR_RUNTIME_JSON` unset. `DllMain` checks `GetModuleFileNameW(nullptr)` for `Ace7Game.exe` (ignoring helper subprocesses) and performs zero `LoadLibraryW` or `.text` touches under the loader lock. System `version.dll` resolution, `flat3d-ac7.ini` parsing, and watcher thread creation run once via `InitOnceExecuteOnce` on the first forwarded `version.dll` export call.
2. **SteamStub 3.1 post-unpack Ruling 52 pattern gate (`include/ac7sbs/ac7_addresses.hpp`, `src/stereo_device.cpp`):** `Ace7Game.exe`'s `.text` section is encrypted on disk by SteamStub 3.1. The background watcher thread polls `.text` every 50 ms until unpacked, requires exact unique (`count == 1`) `.text` matches for `GEngine + 0xAC8` (`0x118f45c`) and the three stereo vtable call sites (`0x183c2a1`, `0x183c495`, `0x183ca58`), resolves `GEngine` dynamically via RIP-relative displacement, waits for `*GEngine != nullptr` and `*(GEngine + 0xAC8) == nullptr`, and atomically installs a 24-slot `IStereoRendering` device plus an immortal `FReferenceControllerBase` into `GEngine + 0xAC8`. If any signature fails, the game runs flat with zero memory writes.
3. **Direct `3840x1080` Full-SBS in UE 4.18 (`include/ac7sbs/ue4_stereo_math.hpp`):**
   - **Slot 0 (`+0x00`, `IsStereoEnabled`), Slot 1 (`+0x08`, `IsStereoEnabledOnNextFrame`), Slot 2 (`+0x10`, `EnableStereo`):** Report and toggle stereo state.
   - **Slot 3 (`+0x18`, `AdjustViewRect`):** Splits a `3840x1080` borderless window into `[X=0, SizeX=1920, SizeY=1080]` (`eSSP_LEFT_EYE == 1`) and `[X=1920, SizeX=1920, SizeY=1080]` (`eSSP_RIGHT_EYE == 2`).
   - **Slot 5 (`+0x28`, `CalculateStereoViewOffset`):** Computes UE 4.18's exact local camera right unit vector `EAxis::Y` from `FRotator(Pitch, Yaw, Roll)` and shifts `ViewLocation` laterally by `±0.5 * ipd_m * WorldToMeters * world_scale` without touching `ViewRotation` (identity head pose / decoupled pitch off, ruling 67).
   - **Slot 7 (`+0x38`, `GetStereoProjectionMatrix`):** Builds UE 4.18's reversed-Z (`NearZ` at `M[3][2]`, `M[2][2] == 0.0f`, infinite far `0.0`) `16:9` projection matrix with asymmetric horizontal convergence shear `M[2][0] = ∓frustum_shift`.
   - **Slot 13 (`+0x68`, `GetRenderTargetManager`) & Slot 14 (`+0x70`, `GetStereoLayers`):** Return `nullptr` so both eye passes render directly into the game's DX11 backbuffer.

## Ruling 52 & Ruling 70 Compliance

- **Ruling 52:** Every RVA, struct offset, and masked byte pattern in `include/ac7sbs/ac7_addresses.hpp` is mechanically checked by `tools/re/test_ac7_sbs.py` against `verified` rows in [`docs/hooks/502500-ace-combat-7.md`](../../docs/hooks/502500-ace-combat-7.md). Zero `lead` RVAs or hardcoded `0x140...` image-base addresses exist in source.
- **Rulings 8, 16, 64, 70:** Clean-room GPL-3.0-only code with zero OpenXR, OpenVR, SteamVR, `praydog/UEVR`, or `oneup03/UU3D` code, headers, or runtime dependencies (`PEERS.md`).

## Cross-Compilation & Installation (`tools/build-win.sh`)

Inside `$FLAT3D_BUILD_BOX` (after `tools/build-win.sh --fetch-sdk` has populated `$XWIN`):

```bash
tools/build-win.sh --ac7 --install
```

- Cross-compiles `games/ace-combat-7/` with `clang-cl` + `lld-link` via [`cmake/clang-cl-xwin.cmake`](../../cmake/clang-cl-xwin.cmake) into `$CARGO_TARGET_DIR/ac7-cmake`.
- Copies and verifies `dist/games/ace-combat-7/version.dll` (`MZ` header + SHA-256).
- With `--install`, installs `${XDG_DATA_HOME:-$HOME/.local/share}/flat3d/bin/ac7-sbs/version.dll` for `crates/engine/src/injectors/ac7.rs` (`route: ac7-sbs`).

## Configuration (`flat3d-ac7.ini`), Hotkeys & Diagnostics

`flat3d-inject` stages `flat3d-ac7.ini` next to `Ace7Game.exe`:

```ini
[ac7]
ipd_mm=64.0
convergence_m=10.0
world_scale=4.0
fov_deg=90.0
sbs_width=3840
sbs_height=1080
eye_width=1920
eye_height=1080
```

- **`F8` (`VK_F8`):** Toggles stereo (`3840x1080` Full-SBS) vs flat single-pass rendering in-flight.
- **`F9` (`VK_F9`):** Cycles `world_scale` through `1.0x -> 2.0x -> 4.0x -> 8.0x -> 1.0x` to tune flight-distance stereo relief.
- **`flat3d-ac7.log`:** Written beside `Ace7Game.exe`, recording SteamStub unpack timing, unique Ruling 52 match RVAs, `GEngine + 0xAC8` installation, hotkey changes, and paired left/right eye pass counts.
