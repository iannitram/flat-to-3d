# Dimensions

Play installed single-player PC games in **true stereoscopic 3D** — two real camera views rendered in the same frame — packed side by side (`3840x1080` Full-SBS, `1920x1080` per eye at 60 Hz) onto **Xreal One Pro** glasses under **SteamOS and Proton**, with a controller in hand.

## Current state

- **SteamOS platform, Dimensions desktop app, and Game Mode plugin are live:** A stateless Rust engine (`flat3d-inject` and `flat3d-run`), an `iced` Desktop Mode companion app (**Dimensions**, binary `flat3d-app`, packaged as `Dimensions-x86_64.AppImage`), and a SteamOS Game Mode **Decky Loader** Quick Access Menu plugin (**Dimensions**) are built and running on hardware.
- **Unified 2D/3D controls & universal `F8` sync (M41, rulings 79, 80):** Both **Dimensions** and the Decky QAM panel drive one per-game `3D` switch and a live 3DS-style stereo `Depth` slider (`0..100`), synced two-way while a game is running with the universal **`F8`** `3D <-> 2D` hotkey (debug/probe keys on `F9`), plus automatic Xreal USB 2D/3D display-mode switching on Desktop launch and exit.
- **Game catalog expanding:** Two titles are verified end-to-end (`works-now`), six more have in-progress stereo routes ready for on-device testing and polish, and the next wave of Unreal Engine 4/5 and custom-engine titles is queued up.

## Goals and ground rules

- **True stereo only (ruling 78):** Every game renders two real camera views in the same frame at `1920x1080` per eye and `>= 30` real frames per second (ruling 66), with 2x frame generation and upscalers allowed on top to fill the 60 Hz display. Alternate-eye rendering (AER) and fake single-view depth shaders are never used.
- **Invisible inside Steam (M40):** Set the glasses to Full-SBS 3D mode and press **Play** in Steam as usual — the game launches in 3D. Unplug the glasses or leave them in normal `1920x1080` 2D mode and press the exact same **Play** button — the game launches flat and automatically restores any pre-3D files or settings.
- **Seated gamepad play, zero VR runtime (rulings 57, 61, 64, 70):** Standard controller through Steam Input, **no head-steered game camera**, no SteamVR or OpenXR runtime, no background daemon, no capture/viewer process, and no root or udev modifications.
- **Readable HUD and menus in both eyes:** Crosshairs, subtitles, HUD widgets, maps, and pause menus are isolated from `32:9` stretching and composited into both `1920x1080` eye halves at screen depth (`~0 px` disparity).
- **Free, open-source, and offline-safe:** GPL-3.0 tools cross-compiled on Linux (`clang-cl` + `lld-link` + `xwin`), targeting offline single-player games you own with no anti-cheat conflicts.

See [SPEC.md](SPEC.md), [docs/ROADMAP.md](docs/ROADMAP.md), [docs/notes/DECISIONS.md](docs/notes/DECISIONS.md), and [GLOSSARY.md](GLOSSARY.md) for full design rulings.

## How it works

1. **Stateless display detection (`crates/engine/`, `displays/`):** At launch (and live in the UI), the engine inspects Linux DRM connectors and EDID blocks (M35) to determine whether the Xreal One Pro glasses are disconnected, in normal `1920x1080` 2D mode, or in `3840x1080 @ 60 Hz` Full-SBS 3D mode.
2. **Declarative recipes and per-engine stereo routes (`recipes/`, `games/`):** Each game has a versioned `.recipe` file naming its store key, stereo route, and depth range. Routes hook the cleanest true-stereo seam each engine offers:
   - **Engine camera and render-loop hooks** (Insomniac Engine, Remedy Northlight, Decima) that submit two off-screen or dual-viewport eye passes per frame with independent per-eye temporal history and composite them into the game's own `3840x1080` D3D12 backbuffer prior to `Present`.
   - **Dormant engine stereo unlocking** (IO Interactive Glacier's built-in `stereo3d` VR-device seam; Unreal Engine 5's `-emulatestereo` paired with a custom `dxgi.dll` proxy supplying live game camera FOV, symmetric IPD, off-axis convergence, and D3D12 dual-viewport per-eye HUD replay).
   - **DirectX 11 stereo drivers / native ports** (Geo-11 / 3Dmigoto under Proton; native Vulkan Full-SBS).
   - Where an open-source VR mod exists (such as `SM2VR` / `SpidyVR`), only its stereo eye-rendering hooks are used; OpenXR swapchains, SteamVR dependencies, and head-tracked camera rotation are stripped out.
3. **Launch wrapper and atomic change journal (`flat3d-run`):** Added once to a game's Steam launch options (`flat3d-run %command%`). On a 3D launch, `flat3d-run` stages the game's proxy DLL (`version.dll` or `dxgi.dll`) and configuration and logs every change to an atomic per-game journal so `flat3d-inject undo` or a subsequent flat launch restores the game folder byte-for-byte.
4. **Two faces, one engine (rulings 39, 40):** Both `flat3d-app` (Desktop Mode) and `decky/` (Game Mode QAM) get every label, status, and action from the Rust engine and write per-game `flat3d-live 1` control records polled at runtime with zero heap allocations.

## Game support

### Currently working (`works-now`)

| Game | Engine / API | Stereo route | Highlights |
|---|---|---|---|
| **Marvel's Spider-Man 2** | Insomniac Engine (DX12) | `sm2vr-sbs` (`version.dll` fork of SM2VR + HEROVR zero-RVA TAA + DX12 Full-SBS compositor) | Two real eye views/frame at 35–60 real fps, per-eye Halton(2,3) TAA, `16:9` aspect spoofing, Coherent Gameface HUD & full-screen menus in both eyes, live depth slider & two-way `F8` 2D/3D sync |
| **DEATH STRANDING 2: ON THE BEACH** | Decima (DX12) | `decima` (`version.dll` two-view render-loop hook + fixed DRS scale + D3D12 UI overlay pass) | Same-frame two-view `3840x1080` Full-SBS at 30+ real fps, per-eye screen-depth UI composite, SSR/SSAO/refraction dual-view fixes, live depth slider & two-way `F8` 2D/3D sync |

### In-progress (`build` — opt-in testable from Dimensions)

| Game | Engine / API | Current status & remaining polish |
|---|---|---|
| **007 First Light** | IO Interactive Glacier (DX12) | Native two-view `3840x1080` Full-SBS via dormant Glacier VR-device `stereo3d` proxy (`route: glacier`), `16:9` aspect spoofing, HUD in both eyes, live depth slider; ready for full mission sign-off |
| **The Alters** | Unreal Engine 5.5 (DX12) | Two real views/frame via UE5 `-emulatestereo` + custom `dxgi.dll` camera & D3D12 dual-viewport per-eye HUD proxy (`route: alters`); ready for full session verification |
| **Mafia: The Old Country** | Unreal Engine 5 (DX12) | Full-SBS UE5 stereo emulation (`route: mafia`) with live camera FOV, off-axis convergence, and D3D12 per-eye HUD replay; ready for full session verification |
| **Alan Wake 2** | Remedy Northlight (DX12) | Same-frame two-view `renderWorld` Full-SBS stereo running at 30+ real fps (FSR Quality) with per-eye temporal reset and dual-eye Coherent Gameface HUD + pause menu; finishing live-action Bink FMV verification, Epic SteamOS launcher discovery, and final chapter sign-off |
| **Control Ultimate Edition** | Remedy Northlight (DX11 / DX12) | Verified hook map complete; Quiver-free `threshold` DX12 Full-SBS `version.dll` proxy built alongside the DX11 Geo-11 route for head-to-head on-device A/B evaluation |
| **Animal Crossing: New Horizons** | Custom (`ACNH-Universal`, Vulkan) | Native two-view Vulkan Full-SBS (`video.stereo = sbs`) wired up; finishing remaining stereo render and UI polish |

### Future games

Planned next targets across Unreal Engine 4/5, custom Square Enix engines, and remaining roadmap routes:

- **Clair Obscur: Expedition 33** (Unreal Engine 5 / DX12 — candidate for the UE5 `-emulatestereo` + `dxgi.dll` camera & D3D12 per-eye HUD proxy architecture)
- **Final Fantasy VII Rebirth** (Unreal Engine 4 / DX12)
- **Crisis Core – Final Fantasy VII – Reunion** (Unreal Engine 4 / DX12)
- **Final Fantasy XVI** (Square Enix custom engine / DX12)
- **Final Fantasy XII: The Zodiac Age** (Square Enix custom engine / DX11)
- **ACE COMBAT 7: SKIES UNKNOWN** (Unreal Engine 4 / DX11 — static `Nimbus` + `IStereoRenderingDevice` binary hook map complete; awaiting library drive mount and flight verification)
- **Additional post-1.0 backlog:** *Planet of Lana*, *Forza Horizon 6*, *Uncharted: Legacy of Thieves Collection*

## Build and test

Cross-compilation and Rust builds run on Linux (directly on a development host or inside the distrobox build container on immutable SteamOS):

- `tools/check.sh`: full CI and pre-PR gate (`--only rust|py|decky`), including formatting, Clippy, Rust tests, Python tests, Decky rollup build, and documentation consistency checks.
- `cargo test --workspace --locked`: workspace Rust unit and integration test suite.
- `tools/build-spidy.sh --install`: cross-compiles Spider-Man 2's `version.dll` with `clang-cl`, `lld-link`, and `xwin` and verifies zero VR runtime imports.
- `tools/build-win.sh`: cross-compiles Windows x64 proxy DLLs and `flat3d-uevr-inject.exe` (`--aw2`, `--alters`, `--mafia`, `--control`, `--007`, etc.).
- `packaging/build-appimage.sh` and `packaging/build-decky.sh`: package `dist/Dimensions-x86_64.AppImage` (Desktop Mode) and `dist/flat-to-3d.zip` (**Dimensions** Game Mode Decky plugin).

## Repository layout

| Path | What |
|---|---|
| `crates/engine/` | Rust crate `flat3d-inject` (binaries `flat3d-inject` and `flat3d-run`): DRM/EDID glasses detection, recipes, routes, atomic journals, and live controls |
| `crates/app/` | `flat3d-app`: `iced` Desktop Mode companion app (Setup, Glasses, Games, Logs) |
| `crates/uevr-inject/` | `flat3d-uevr-inject.exe`: Windows injector helper run under Proton |
| `decky/` | SteamOS Game Mode Decky Loader QAM plugin |
| `games/` | Per-game C++ and Rust stereo proxy DLLs, camera/render hooks, and D3D12 Full-SBS compositors |
| `recipes/` | Declarative per-game stereo recipes and depth ranges |
| `displays/` | Display EDID and Full-SBS mode profiles (`xreal-one-pro.display`) |
| `systems/` | Host hardware and OS profiles (`steamos-strix-halo.system`) |
| `packaging/` | Reproducible AppImage and Decky plugin packaging scripts |
| `sessions/` | On-device verification session run sheets |
| `tools/` | `check.sh`, Windows cross-build scripts, PE verifiers, and research utilities |
| `docs/` | [Roadmap](docs/ROADMAP.md), [code map](docs/code-map.md), [decisions](docs/notes/DECISIONS.md), and verified [hook maps](docs/hooks/) |
| `cmake/` | `clang-cl` + `xwin` Windows x64 cross-compilation toolchain |
| `third_party/` | Pinned open-source upstream and peer components |

## Credits and license

Licensed under **GPL-3.0**.

- Spider-Man 2 stereo hooks build on [SM2VR](https://github.com/howesjamie5-code/SM2VR) and [SpidyVR](https://github.com/IlyaMez/SpidyVR) by Ilya Mezerowsky (GPL-3.0), zero-RVA TAA/view-gate headers from [HEROVR](https://github.com/lecutis7of9/HEROVR) (GPL-3.0), and D3D12 SBS composition patterns from [threshold](https://github.com/AndrewGaspar/threshold) by Andrew Gaspar (MIT).
- Xreal One Pro EDID and protocol helpers build on [glasses-keeper](https://github.com/Sparky-OS/glasses-keeper) (GPL-3.0), [xreal-deck](https://github.com/btolfa/xreal-deck) (MIT), and [unbound-protocol](https://github.com/MarkPronkin/unbound-protocol) (MIT).
- Game discovery and UI flow draw inspiration from [Rai Pal](https://github.com/Raicuparta/rai-pal) (GPL-3.0). Full peer and upstream attributions are maintained in [PEERS.md](PEERS.md).
