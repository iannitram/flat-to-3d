# DEATH STRANDING 2: ON THE BEACH (`steam:3280350`): Decima PC research & offline gate (`D1`, `#443`)

> **Ruling 78 (2026-12-15): alternate-eye rendering is never used.** Every AER route, fallback or open question about AER below is history, not an option.

Research date: `2026-12-13`. Render machine: the Strix Halo SteamOS computer (`AMD` integrated graphics, Proton). Display: Xreal One Pro glasses in `3840x1080` @ `60.00 Hz` Full-SBS 3D mode (`1920x1080` per eye, rulings 56, 57, 66, 67).

This note prepares `D1` (`#443`, [SPEC.md](../../../../SPEC.md) M36, ruling 7) and feeds the Ruling-52 hook-point map in [docs/hooks/3280350-death-stranding-2.md](../../../hooks/3280350-death-stranding-2.md) (`DR`, `#444`) and the custom Windows x64 proxy route in [recipes/3280350-death-stranding-2.recipe](../../../../recipes/3280350-death-stranding-2.recipe) (`D2` `#445`, `D6` `#448`).

Per Ruling 52 ([DECISIONS.md](../../DECISIONS.md)), because `DS2.exe` resides on the owner's Strix Halo SteamOS machine and not in the Linux CI build environment, no binary SHA-256, file byte count, or executable RVA is invented here. Every fact below is marked **peer-verified** (extracted directly from license-audited `GPL-3.0` / `MIT` peer code staged in `third_party/`), **repo-verified** (inspected in this repository), or **pending-device** (to be filled by running [sessions/ds2-d1-offline.toml](../../../../sessions/ds2-d1-offline.toml) on Strix Halo before `D2` loads any DLL into `DS2.exe`).

## 1. Identity & Decima PC runtime architecture

| Item | Value | Provenance |
|---|---|---|
| Store key & Steam appid | `steam:3280350` (`DEATH STRANDING 2: ON THE BEACH`) | repo-verified ([recipes/3280350-death-stranding-2.recipe](../../../../recipes/3280350-death-stranding-2.recipe)) |
| Engine | Decima Engine (Kojima Productions / Guerrilla C++ RTTI architecture) | peer-verified ([third_party/ds2-decima/README.md](../../../../third_party/ds2-decima/README.md)) |
| Primary executable | `DS2.exe` (64-bit Windows PE32+, x86_64; peer reference build `1.10.89.0`) | peer-verified (`ahvonenj/ds2-arachnophobia-mod`) |
| Installed `DS2.exe` SHA-256 & byte size | `pending owner run on Strix Halo` (`tools/re/exe_id.py`) | pending-device (`D1` `#443`) |
| Installed Steam build ID | `pending owner run on Strix Halo` (`appmanifest_3280350.acf`) | pending-device (`D1` `#443`) |
| Graphics API | Direct3D 12 only (`d3d12.dll` / `dxgi.dll` under `vkd3d-proton`) + DirectStorage (`dstorage.dll`) | peer-verified (`ds2-arachnophobia-mod` DirectStorage queue hook); live Proton log confirmation pending `D1` |
| Proxy DLL load vector | `version.dll` in `<game_dir>/version.dll` with `WINEDLLOVERRIDES="version=n,b"` | peer-verified (`ds2-arachnophobia-mod` & `games/alan-wake-2/proxy/`) |
| Child-process loader hazard | Crash-reporter helper processes in the game directory also load `version.dll` | peer-verified (`ds2_camera_hooks.cpp` `DllMain` checks `GetModuleFileNameW(nullptr)` == `DS2.exe`) |
| PlayStation PC SDK & social strand | Single-player story with asynchronous "Social Strand" network structures and optional PlayStation PC overlay | ruling 7 offline gate pending `D1` (`sessions/ds2-d1-offline.toml`) |
| Anti-cheat / EXE packer | None observed in peer `1.10.89.0` builds (plain `.text` code section, intact Decima RTTI descriptors) | peer-verified (`ShadelessFox/odradek`, `ahvonenj/ds2-arachnophobia-mod`, `cauldronloader/cauldron`) |

### Key architectural details from open-source Decima peers

1. **Direct3D 12 + DirectStorage (`dstorage.dll`) pipeline:**
   Decima on PC targets Direct3D 12 exclusively (ruling out DX11-only Geo-11) and streams compressed `.core` object groups off NVMe storage through Microsoft DirectStorage (`IDStorageFactory` -> `IDStorageQueue::EnqueueRequest`). Under SteamOS Proton, Direct3D 12 translates to Vulkan through `vkd3d-proton`.
2. **Executable-folder `version.dll` vector and crash-reporter filtering:**
   `DS2.exe` imports Windows' `version.dll` at process startup. Placing a transparent 17-export `version.dll` proxy beside `DS2.exe` and launching with `WINEDLLOVERRIDES="version=n,b"` maps the proxy before `StreamingManager` initializes, without modifying any game archive or executable file on disk. Because auxiliary executables in the game folder (such as the crash reporter) also import `version.dll`, `DllMain` must inspect the basename of `GetModuleFileNameW(nullptr)` and immediately return `TRUE` without opening log files or scanning `.text` whenever the host process is not `DS2.exe`.
3. **Loader-lock safety:**
   `DllMain` must never call `LoadLibraryW` while holding the NT PEB loader lock. Forwarding to `<SystemDirectory>\version.dll` resolves lazily via `GetSystemDirectoryW` + `LoadLibraryW` on the first `GetFileVersionInfo*` / `VerQueryValue*` call, and pattern scanning / hook installation runs lazily after loader initialization.
4. **Decima RTTI & `StreamingManager` object lifecycle (`ShadelessFox/odradek`, `cauldronloader/cauldron`, `ahvonenj/ds2-arachnophobia-mod`):**
   Unlike Unreal Engine (eliminating UEVR) or RTTI-stripped Nixxes ports, Decima maintains its own runtime reflection system (`DecimaRTTI`, `DecimaRTTICompound` with explicit field offsets, `RTTIObject` / `RTTIRefObject`). Note that upstream `cauldronloader/cauldron` only detects `ds.exe` (*Death Stranding Director's Cut*) and does not detect `DS2.exe`, so `games/death-stranding-2/` owns `DS2.exe` initialization directly. Hooking `StreamingManager::StreamingManager` (or reading an already-initialized `gStreamingManager` singleton) exposes `IStreamingSystem*` at `StreamingManager + 0x578`; registering an `IStreamingSystem::Events` listener delivers live `(RTTIRefObject*, const RTTI*)` callbacks for streamed `DSCameraParameter` (`Around == 12` gameplay follow cameras) and `CameraEntity` objects.
5. **Runtime camera & frustum representation (`ViewFrustumInfo` / `CameraState`):**
   From the `20,106` Decima RTTI types extracted by `odradek-game-ds2` ([third_party/ds2-decima/odradek_ds2_camera_types.json](../../../../third_party/ds2-decima/odradek_ds2_camera_types.json)):
   - `ViewFrustumInfo` (`0x60` bytes) stores a 64-bit `WorldPosition` (`3 x double` at `+0x00`) + `RotMatrix` (`Orientation` at `+0x18`, where `Col0` at `+0x18` is the camera right basis vector), plane distances `Near` (`+0x40`) and `Far` (`+0x44`), frustum bounds `Top` (`+0x48`), `Bottom` (`+0x4c`), `Left` (`+0x50`), `Right` (`+0x54`), and `ProjectionMode` (`+0x58`).
   - `CameraState` inherits `ViewFrustumInfo` at `+0x00` and appends `BaseFrustum` (`+0x60`), `WorldToCamera` (`+0xd0`), `CameraToProjected` (`+0x110`, `Mat44`), `ProjectedToCamera` (`+0x150`, `Mat44`), and `WorldToProjected` (`+0x1a0`, `Mat44`).

## 2. Offline & PlayStation PC SDK safety policy (`M36`, ruling 7)

Ruling 7 and `SPEC.md` M36 establish a strict hard gate before `D2` (`#445`) injects `version.dll` into `DS2.exe`:

1. **Unmodded network-off gameplay gate:** With `recipes/3280350-death-stranding-2.recipe` at `stereo-status: build` (so `flat3d-run` executes flat and stages zero files) and SteamOS Wi-Fi / Ethernet disabled, `DS2.exe` must launch from Steam into active single-player gameplay without requiring an interactive PlayStation Network (PSN) sign-in or hitting an online-only entitlement block.
2. **Asynchronous Social Strand features stay offline in 3D:** Like the first *Death Stranding*, DS2 synchronizes shared player structures, signs, and cargo asynchronously over HTTP/HTTPS when online. Even without kernel anti-cheat, modifying camera matrices or DX12 swapchain presentation while connected to live strand servers is barred by ruling 7 ("Offline and single-player only"). All 3D sessions run in offline mode.
3. **PlayStation PC SDK overlay (`PsPcSdk`):** As observed on other PlayStation PC titles on SteamOS (such as *Marvel's Spider-Man 2* in `2651280-spider-man-2.md`, where `scePsPcInitialize` fails benignly under Proton without blocking gameplay), `D1` records whether DS2 ships `PsPcSdk*` DLLs beside `DS2.exe` and confirms that offline startup neither opens a blocking overlay window nor interferes with `WINEDLLOVERRIDES="version=n,b"`.

## 3. Recommended Full-SBS `3840x1080` graphics baseline (`rulings 44, 56, 57, 66, 71`)

To meet the ruling 66 picture bar (`1920x1080` per eye inside one `3840x1080` @ `60.00 Hz` borderless frame at `>= 30` real fps, or `>= 30` real fps per eye = `60` real fps total under ruling 44 alternate-eye fallback) without monocular shader divergence: *(Ruling 78: two real views only; the per-eye AER option is retired.)*

| Setting | Baseline value for Xreal One Pro 3D mode | Stereo rationale |
|---|---|---|
| Display & window mode | Xreal One Pro in **3D mode** (`3840x1080` @ `60.00 Hz`), in-game **Borderless Windowed** at `3840x1080` (aspect spoofed to `1920x1080` per eye per `threshold-sbs/window.h`) | Prevents exclusive-fullscreen DXGI mode-switch stalls under `vkd3d-proton` and prevents `32:9` HUD stretch |
| VSync (`vsync=0`) | **Off** | Prevents half-rate `30 Hz` swapchain lock during dual-view submission (AER retired, ruling 78) |
| Anti-aliasing / upscaler (`EAAMode`) | Spatial AA (`1 = FXAA` or `2 = SMAA_1X`) for `D2` initial bring-up; `4 = TAA` / `5 = PICO` / FSR dynamic upscaling enabled in `D3` once per-eye `prevViewProj` history slots are swapped | Decima's `EAAMode` enum (`0..8`) feeds temporal reprojection from `WorldToProjected` history; sharing one history buffer across left/right eyes causes ghosting unless isolated per eye |
| Frame generation | **Off** during `30+` real-fps measurement (ruling 66) | Ruling 66 allows frame generation only on top of `>= 30` real fps and never counts interpolated frames toward the bar |
| Motion blur (`motion_blur=0`) | **Off** (`0`) | Screen-space velocity blur smears across the `x = 1920` stereo seam and produces rivalrous per-eye streaks |
| Chromatic aberration (`chromatic_aberration=0`) | **Off** (`0`) | Radial screen-space RGB fringe centers on the monocular screen center rather than each eye's `1920x1080` optical axis |

## 4. On-Device D1 Verification Checklist (`needs-owner-device`, `sessions/ds2-d1-offline.toml`)

Run `python3 tools/session/session.py run sessions/ds2-d1-offline.toml` on the Strix Halo SteamOS machine and replace each `pending owner run on Strix Halo` entry below with the measured output before running `sessions/ds2-d2-shift.toml`:

| D1 Check Item | Method / Command on Strix Halo | Current Status / Recorded Value |
|---|---|---|
| Installed `DS2.exe` path & PE version | `python3 tools/re/exe_id.py "<Steam library>/steamapps/common/.../DS2.exe"` | `pending owner run on Strix Halo` |
| Installed `DS2.exe` SHA-256 & byte size | `sha256sum "<DS2.exe>"` and `stat -c '%s' "<DS2.exe>"` | `pending owner run on Strix Halo` |
| Steam `buildid` & `AutoUpdateBehavior` | Inspect `steamapps/appmanifest_3280350.acf` | `pending owner run on Strix Halo` |
| Peer `.text` signature pre-check (`count == 1`) | `python3 third_party/ds2-decima/check_patterns.py "<DS2.exe>"` | `pending owner run on Strix Halo` |
| Unmodded offline gameplay (`flat3d-run` off, network off) | Launch from Steam with Wi-Fi off; reach active playable Sam gameplay | `pending owner run on Strix Halo` |
| Direct3D 12 / `vkd3d-proton` & `dstorage.dll` confirmation | Proton log / MangoHud API readout (`DX12` -> `vkd3d-proton`) | `pending owner run on Strix Halo` |
| PlayStation PC SDK overlay & PSN prompt behavior offline | Record whether any PSN modal appears or fails benignly offline | `pending owner run on Strix Halo` |
