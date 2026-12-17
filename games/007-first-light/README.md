# 007 First Light — Glacier `stereo3d` & `3840x1080` Full-SBS Plugin (`Retail/dinput8.dll`)

Standalone C++20 Windows x64 `dinput8.dll` proxy plugin for **007 First Light** (`steam:3768760`, IO Interactive Glacier Engine, Direct3D 12 under Proton / `vkd3d-proton`), built for the Xreal One Pro `3840x1080` Full-SBS display (`1920x1080` per eye; [SPEC.md](../../SPEC.md) M31 and M40; issues `#291`, `#294`, `#295`, `#296`, `#298`, `#505`; rulings 7, 21, 44, 52, 56, 57, 64, 66, 67, 70, 74, 75, 77).

## Licence & Open-Source Provenance

- **Project licence:** `GPL-3.0-only`
- **Glacier `Retail/dinput8.dll` pattern-hook architecture:** Modeled on [`OrfeasZ/ZKntSDK`](https://github.com/OrfeasZ/ZKntSDK) (`GPL-3.0-or-later`) and [`OrfeasZ/ZHMModSDK`](https://github.com/OrfeasZ/ZHMModSDK) (`GPL-3.0`), using `ZString` / `GetApplicationOptionBool` / `ZRenderDevice::Present` / `SRenderCameraData` shapes without external OpenXR, OpenVR, or SteamVR dependencies (ruling 70).
- **Direct3D 12 `3840x1080` Full-SBS swapchain composition & borderless `1920x1080` aspect spoofing:** Derived from [`AndrewGaspar/threshold`](https://github.com/AndrewGaspar/threshold) (`MIT`, [third_party/threshold-sbs/README.md](../../third_party/threshold-sbs/README.md)).

## Architecture

1. **Zero-Loader-Lock `dinput8.dll` Forwarding (`src/proxy_dinput8.cpp`, `#291` F2):**
   - Exports `DirectInput8Create`, `DllCanUnloadNow`, `DllGetClassObject`, `DllRegisterServer`, and `DllUnregisterServer` (`dinput8.def`).
   - `DllMain` performs zero `LoadLibraryW` calls under the Windows loader lock; it filters strictly for `007FirstLight.exe` (ignoring helper processes in `Retail/`) and resolves `<SystemDirectory>\dinput8.dll` lazily via `InitOnceExecuteOnce` + `GetSystemDirectoryW` on the first post-attach call.
2. **Ruling 52 Signature Verification (`include/glaciersbs/glacier_hooks.hpp`, `FR` `#288`):**
   - Every RVA, vtable slot offset, and struct offset in active code matches one of the 17 `verified` rows in [docs/hooks/3768760-007-first-light.md](../../docs/hooks/3768760-007-first-light.md) on `007FirstLight.exe` v`1.4.0.0` (Steam build `27297822`, `66,098,568` bytes, SHA-256 `1adc050b41b46e4c8ec7d31d1e48876b03d171853d1b52a77d14bede61a23f25`). Zero `lead` rows appear in active code.
   - At runtime, each `HookSpec` checks the expected byte signature at its verified RVA first and falls back to a full `.text` masked byte-pattern scan requiring a unique match (`count == 1`). If any signature fails verification, the plugin logs a refusal to `Retail/flat3d-glacier.log` and leaves `007FirstLight.exe` running flat.
3. **`ZRenderVRDeviceDummy` `stereo3d` Activation, Identity Pose & Offline Guard (`src/dummy_vr_probe.cpp`, `#294` F3 & `#296` F5):**
   - Hooks `ZRenderDevice::Present` (`0xd3d0e0`), whose argument is the render device that the owner holds at `+0x17ca8`. Captures the `ZRenderVRDeviceDummy*` from its own vtable calls (slots 13, 14 and 61 of the `.rdata` vtable `0x2e79748`; these slot patches go in last and are restored on rollback and on unload), logs its initial state, writes `ipd_mm * 0.001f` (metres) to `+0x10` and `+0x14`, keeps HMD-present `+0x780 = 1` and view count `+0x1e0 = 2`, calls vtable slot 12 `SetMode(dummy, 1 /* stereo3d */, 0)` and slot 44 `Activate(dummy)`, and verifies `+0x2ae == 1`. Every 300 frames it logs the VR render gate fields (read only; see #294).
   - Locks virtual HMD orientation to identity and suppresses `VRDummyKBMMouseActivateRotation` via `GetApplicationOptionBool` (`0x3ca90`) so Bond's camera and aiming reticle remain 100% gamepad-driven (ruling 67).
   - Counts per-frame `SRenderCameraData` (`0xfac130`) eye invocations (`eye 0` and `eye 1`) and supports live `VK_F8` toggling (`stereo3d` <-> `cinema`/flat via slot 45 `Deactivate`).
   - When `offline = 1`, hooks WinSock `connect` and `WSAConnect` in `007FirstLight.exe`'s IAT to refuse non-loopback outbound sockets with `WSAECONNREFUSED`, reproducing `#290`'s verified `"Continue in offline mode"` flow while preserving `127.0.0.0/8` and `::1` loopback IPC.
4. **Loader-Side DXGI Swapchain & `3840x1080` Full-SBS Compositor (`src/sbs_present.cpp`, `#295` F4):**
   - Hooks `dxgi.dll` `CreateDXGIFactory` and `CreateDXGIFactory1` (both PE64 IAT and `IDXGIFactory2` COM vtable slots `CreateSwapChain` [10] and `CreateSwapChainForHwnd` [15] — zero executable RVA, matching Row 15).
   - Intercepts `IDXGISwapChain::Present`, composites `1920x1080` left/right eye surfaces into `x = [0..1920)` and `x = [1920..3840)` of the `3840x1080` D3D12 backbuffer when Glacier's mirror draws a single eye, and subclasses the game `HWND` for `1920x1080` client-rect aspect spoofing.
5. **Per-game `flat3d-live 1` Control Record (`src/live_control.cpp`, `#505`, SPEC M41, ruling 79):**
   - At plugin start, reads the record's Wine `Z:` path from `FLAT3D_LIVE_CONTROL` and the game's saved depth from `FLAT3D_LIVE_DEPTH` (both passed by `flat3d-run`, `crates/engine/src/wrapper.rs`) and applies the saved depth, so the game's last depth survives a relaunch.
   - The present loop polls the record at most once every 750 ms with a fixed stack buffer (no allocation on the draw path). A newer `seq` applies the depth slider to eye separation (`ipd_mm * depth / 100`, `0` is flat), the `stereo-3d` switch (`0` gives zero separation so both halves show the centre view), and the `sbs` switch.
   - `sbs=0` cannot be honoured live on the fixed `3840x1080` Glacier swapchain, so it keeps SBS and logs once that SBS off requires a restart (`M40`); the faces show that notice.
   - The parser (`include/glaciersbs/live_control.hpp`) is pure C++20 and host-tested in `tools/re/test_007_live_control.py`.

## Verified Hook Summary (`docs/hooks/3768760-007-first-light.md`)

| FR Row | Target | RVA / Offset | Verification |
|---|---|---|---|
| 1 | `ZRenderVRDeviceDummy` vtable | `0x2e79748` (`.rdata`) | Unique `.text` store pattern (`count == 1`) + RTTI |
| 2 | `ZRenderVRDeviceDummy::Activate` | `0xf123d0` (slot 44, `+0x160`) | RVA signature + `.text` scan (`count == 1`) |
| 3 | `ZRenderVRDeviceDummy::Deactivate` | `0xf12480` (slot 45, `+0x168`) | RVA signature + `.text` scan (`count == 1`) |
| 4 | `SetMode` / `GetMode` / `GetViewCount` | `0xf11090` (slot 12, `+0x60`), `0xf111b0` (slot 13), `0xf111c0` (slot 14, `+0x1e0`) | RVA signature + `.text` scan (`count == 1`) |
| 5 | Mode field (`0 = cinema`, `1 = stereo3d`) | `dummy + 0x298` (`uint32_t`) | Verified via slot 13 getter & log formatter |
| 6 | IPD fields (metres, default `0.0640f`) | `dummy + 0x10`, `dummy + 0x14` (`float`), getter `0xef99f0` (slot 7) | RVA signature + `.text` scan (`count == 1`) |
| 7 & 8 | HMD-present gate & active flag | `dummy + 0x780` (slot 61 `0xf119d0`), `dummy + 0x2ae` (`uint8_t`) | RVA signature + `.text` scan (`count == 1`) |
| 9 & 10 | Render-device dummy pointer & creator | owner `+0x17cc8`, getter `0xe9eca0`, creator `0xe9cd80` (pattern site `0xe9de6b`) | RVA signature + `.text` scan (`count == 1`) |
| 13 | `GetApplicationOptionBool` | `0x3ca90` | RVA signature + `.text` scan (`count == 1`) |
| 14 | `ZRenderDevice::Present` | `0xd3d0e0` | RVA signature + `.text` scan (`count == 1`) |
| 15 | DXGI swapchain `Present` | `dxgi.dll` `CreateDXGIFactory` / `CreateDXGIFactory1` | Import-table / COM vtable hook (zero exe RVA) |
| 16 | `SRenderCameraData` receiver | `0xfac130` | RVA signature + `.text` scan (`count == 1`) |

## Configuration (`Retail/flat3d-glacier.ini`)

Generated automatically by `flat3d-inject` (`route: glacier`, `crates/engine/src/injectors/glacier.rs`):

```ini
# Generated by flat3d-inject (route: glacier)
[glacier]
ipd_mm=64.0
checked_build=27297822
offline=1
sbs_width=3840
sbs_height=1080
eye_width=1920
eye_height=1080
```

| Key | Default | Description |
|---|---|---|
| `ipd_mm` | `64.0` | Interpupillary distance in millimetres (`40.0`–`85.0`), written in metres to `+0x10` and `+0x14` |
| `checked_build` | `27297822` | Expected Steam build ID recorded from `recipes/3768760-007-first-light.recipe` |
| `offline` | `1` | `1` / `yes` blocks non-loopback WinSock `connect` / `WSAConnect` calls (`#290` offline mode); `0` / `no` leaves sockets untouched |
| `sbs_width` / `sbs_height` | `3840` / `1080` | Full-SBS swapchain dimensions on Xreal One Pro 3D mode |
| `eye_width` / `eye_height` | `1920` / `1080` | Single-eye render target and spoofed client-rect dimensions |

## Cross-Building on Linux

Inside `$FLAT3D_BUILD_BOX` (with `clang-cl`, `lld-link`, `cmake`, `ninja`, and the `xwin` Windows SDK splat):

```bash
tools/build-win.sh --007 --install
```

This builds `dinput8.dll` via [cmake/clang-cl-xwin.cmake](../../cmake/clang-cl-xwin.cmake) into `$CARGO_TARGET_DIR/007-cmake/dinput8.dll`, copies it to `dist/games/007-first-light/dinput8.dll`, verifies its `MZ` PE header and SHA-256 digest, and installs it to `${XDG_DATA_HOME:-$HOME/.local/share}/flat3d/bin/glacier/dinput8.dll`.
