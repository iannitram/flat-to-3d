# Death Stranding 2 (`steam:3280350`, Decima, DX12) — Pattern-Scanned `version.dll` Proxy (`#444`, `#445`, `#448`)

Self-contained C++20 Windows x64 `version.dll` stereo proxy for *DEATH STRANDING 2: ON THE BEACH*
(`DS2.exe`, Decima Engine, Direct3D 12 under `vkd3d-proton`), cross-compiled on Linux via
`cmake/clang-cl-xwin.cmake` (`clang-cl` + `lld-link` + `xwin`) and staged into the game folder by
`crates/engine/src/injectors/decima.rs` (`route: decima`, `#448`).

Peer provenance and upstream license audits (`GPL-3.0` and `MIT`) live under
[../../third_party/ds2-decima/README.md](../../third_party/ds2-decima/README.md) and
[../../third_party/threshold-sbs/README.md](../../third_party/threshold-sbs/README.md); the
Ruling-52 hook-point map lives in
[../../docs/hooks/3280350-death-stranding-2.md](../../docs/hooks/3280350-death-stranding-2.md) and
the offline gate note lives in
[../../docs/notes/research/games/3280350-death-stranding-2.md](../../docs/notes/research/games/3280350-death-stranding-2.md).

## Execution & Ruling-52 Safety Gates (`M36`, `M37`, rulings 7, 52, 71)

1. **Offline gate first (`D1`, `#443`):** Run
   [../../sessions/ds2-d1-offline.toml](../../sessions/ds2-d1-offline.toml) on the Strix Halo
   SteamOS computer to confirm unmodded offline gameplay (`flat3d-run` off, network off, no PSN
   sign-in block) and record the installed `DS2.exe` SHA-256 before loading `version.dll`.
2. **Zero hardcoded RVAs (Ruling 52):** Neither `include/ds2sbs/*.hpp` nor `src/*.cpp` contains any
   hardcoded image-base address or fixed RVA jump (enforced in CI by
   `tools/re/test_ds2_decima.py`). At runtime, `ds2sbs::pattern::FindUniqueInSpan` scans
   `DS2.exe`'s `.text` section in full and requires **exact uniqueness (`count == 1`)** for both
   `StreamingManager::StreamingManager` and the `gStreamingManager` RIP-relative store before
   installing any hook. If a game update changes a signature (`count == 0` or `count > 1`), the
   proxy logs a `ruling-52:` diagnostic line to `flat3d-ds2.log`, patches **zero** bytes, and lets
   `DS2.exe` play unmodified flat.
3. **Crash-reporter & loader-lock isolation:** `DllMain` checks `GetModuleFileNameW(nullptr)` for
   `DS2.exe` (ignoring crash-reporter child executables in the game directory). Code hooks and
   patches are written only in `DllMain` of a static load (`lpReserved != NULL`: `DS2.exe`
   imports `version.dll`, so this runs before the exe's entry point and before any game thread
   exists); a dynamic (late) load installs nothing. Log lines from `DllMain` go into a fixed buffer
   and are written later. Loading `<SystemDirectory>\version.dll`, reading the ini and the DXGI
   hooks wait for the first post-attach `version.dll` export call, outside the loader lock.

## Module Layout

| File | Role |
|---|---|
| `CMakeLists.txt` | C++20 CMake build producing `version.dll` via `cmake/clang-cl-xwin.cmake` (`kernel32`, `user32`, `dxgi`, `d3d12`) |
| `version.def` | All 17 `version.dll` export ordinals (`@1`..`@17`) |
| `include/ds2sbs/pattern_scan.hpp` | IDA-style (`?` and `??`) PE `.text` section scanner enforcing `count == 1` before RIP-relative target resolution |
| `include/ds2sbs/decima_types.hpp` | `static_assert`-verified C++20 Decima math, `ViewFrustumInfo` (`0x60` B), `CameraState` (`+0x60`, `+0xd0`, `+0x110`, `+0x150`, `+0x1a0`), `CameraEntity`, `DSCameraParameter`, RTTI, and `IStreamingSystem` (`+0x578`) layouts matching `odradek_ds2_camera_types.json` |
| `include/ds2sbs/stereo_camera.hpp` | Lateral `±0.5 * ipd_m` shift along `WorldTransform.Orientation.Col0` (camera right vector), asymmetric frustum convergence shear (`Left`/`Right` `+0x50`/`+0x54` and `CameraToProjected.m[2][0]`), per-eye `prev_world_to_projected[2]` history cache, and `F8`/`F9` state machine |
| `src/proxy_version.cpp` | Loader-lock-safe 17-export `version.dll` forwarder, `DS2.exe` process filter, `flat3d-decima.ini` reader, and `flat3d-ds2.log` logger |
| `src/camera_hook.cpp` | Pattern-scanned `StreamingManager` hook and `IStreamingSystem` (`+0x578`) RTTI listener tracking `DSCameraParameter` (`Around == 12`) and `CameraEntity` objects |
| `include/ds2sbs/two_views.hpp` | Two-real-views site table (44 patterns, each `count == 1`, with checked old and new bytes), view-record layout, side-by-side rect split, and per-eye frustum offset |
| `src/two_views.cpp` | Two real views in one frame (`#446`): finds and checks every site before writing anything, hooks the RenderSystem source-set consumer, and passes a two-record set with a per-eye camera in each half |
| `src/sbs_present.cpp` | DXGI factory / `IDXGISwapChain::Present` wrapper, `3840x1080` `[0..1920)` / `[1920..3840)` Full-SBS viewport geometry, `vsync=0` override, and `VK_F8` / `VK_F9` polling |

## Cross-Compiling & Installing on Linux (`tools/build-win.sh --ds2`)

Build and install into `${XDG_DATA_HOME:-$HOME/.local/share}/flat3d/bin/decima/version.dll` (and
`dist/games/death-stranding-2/version.dll`):

```bash
tools/build-win.sh --ds2 --install
```

Preview the exact CMake / Ninja / install commands without running a compiler:

```bash
tools/build-win.sh --ds2 --install --dry-run
```

Or invoke CMake directly inside `$FLAT3D_BUILD_BOX`:

```bash
cmake -S games/death-stranding-2 -B "$HOME/.cache/flat-to-3d/build-ds2" -G Ninja \
  -DCMAKE_TOOLCHAIN_FILE="$PWD/cmake/clang-cl-xwin.cmake" \
  -DCMAKE_BUILD_TYPE=Release
cmake --build "$HOME/.cache/flat-to-3d/build-ds2"
```

## `flat3d-decima.ini` Configuration & `D2` Hotkeys

`crates/engine/src/injectors/decima.rs` writes `flat3d-decima.ini` beside `DS2.exe` from the
recipe's optional `decima-ipd-mm` (`40.0..=85.0`, default `64.0`), `decima-convergence-m`
(`0.5..=25.0`, default `3.0`), and `decima-stereo-mode` (`dual`; the old `aer` value is retired by ruling 78 and must not be used; rulings
44 & 71) settings:

```ini
[decima]
ipd_mm=64.0
convergence_m=3.0
stereo_mode=dual
ds2_aa_off=1
sbs_width=3840
sbs_height=1080
eye_width=1920
eye_height=1080
motion_blur=0
chromatic_aberration=0
vsync=0
```

`stereo_mode=dual` turns on two real views (`stereo_mode=flat` leaves the game alone);
While two views are on, anti-aliasing and dynamic resolution are off: each frame the hook writes the
RenderSystem's AA mode (`+0x90 = 0`), DRS switch (`+0x9c8 = 0`) and DRS scale (`+0x5d4 = 1.0`), and
puts the user's values back when two views turn off. `ds2_aa_off=0` is overridden (the log says
so): both eyes would share one temporal history until each gets its own.

## Two Real Views (`#446`, ruling 78)

With `stereo_mode=dual`, the game itself renders both eyes side by side in one frame: after 300
single-view frames the DLL hands the RenderSystem a view set of two records, each with half of the
screen rect and its own eye camera (moved `-IPD/2` / `+IPD/2` along the camera's right vector,
off-axis frustum for `convergence_m`). Patches make view 1 get the same lighting, fog, grading and
post-processing as view 0. `Present` passes the game's frame through unchanged.

The hook and the 40 patches are written at process start (static load, before any game thread),
whatever the ini says: the hook passes the game's view set through unchanged until the ini is read
and whenever `stereo_mode` is not `dual` or F9 is flat, and every patch is neutral with one view
(each only changes what happens when a view's index differs from the main-view index, and with one
view both are 0; the hook map lists the comparison for each). The writes are one transaction: a
failed write rolls back the earlier ones and the pages' original protection, and anything that
could not be put back is logged by site name or page. Every site is in
`include/ds2sbs/two_views.hpp` and in the hook map's "Two real views" section; if any one does not
match exactly once in `.text` or its bytes differ, the DLL logs which, changes nothing, and the game
runs flat (ruling 52).

**Still owed:** the HUD. The game draws it once over the full side-by-side frame, so it spans both
eyes; splitting it per eye is not done.

**Live, 2026-12-15 (round-4 and round-5 builds):** installed at process start (44 sites, 40 patches), two
views on with anti-aliasing and dynamic resolution off, both eyes rendered; `F9` switched to flat
(the full single view on screen, the user's AA values back) and back to two views (after the
300-frame warm-up), both working. If two views cannot be built for a frame, the hook does the same
cleanup as `F9` to flat. Nothing is written unless every required site (two-view and
StreamingManager) is found first, and stereo never activates unless every write succeeded.

| Hotkey | Action (`flat3d-ds2.log` records every transition) |
|---|---|
| `F8` (`VK_F8`) | Toggles between `stereo-sbs (3840x1080)` (`dual`, two views) and `flat (center)` (syncing live back to `flat3d-live 1`, ruling 80) |
| `F9` (`VK_F9`) | Cycles single-view `D2` (`#445`) camera verification shifts: `left (-0.5*IPD)` -> `flat (center)` -> `right (+0.5*IPD)` ([../../sessions/ds2-d2-shift.toml](../../sessions/ds2-d2-shift.toml)) |
