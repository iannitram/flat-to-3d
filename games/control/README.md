# Control (`steam:870780`, Northlight, DX12) — `Quiver`-Free `threshold` `version.dll` Harness (`#451`)

Self-contained C++20 Windows x64 `version.dll` stereo evaluation harness for *Control Ultimate
Edition* (`Control_DX12.exe`, Remedy Northlight Engine, Direct3D 12 under `vkd3d-proton`),
cross-compiled on Linux via `cmake/clang-cl-xwin.cmake` (`tools/build-win.sh --control`, ruling 21)
for head-to-head on-device comparison ([../../sessions/g1b-control-threshold.toml](../../sessions/g1b-control-threshold.toml))
against the `SPEC M21` / `M22` Direct3D 11 Geo-11 baseline ([../../sessions/g1-geo11.toml](../../sessions/g1-geo11.toml)).

## License & Provenance (`GPL-3.0-only` + `MIT`)

- **Repository (`iannitram/flat-to-3d`):** `GPL-3.0-only`.
- **DX12 Full-SBS stereo architecture (`third_party/threshold-sbs/`):** Derived from
  `AndrewGaspar/threshold` @ `4eb9c5b022dad251869c64a4b90aef1ba4e1ebac` under the **MIT License**
  (`Copyright (c) 2026 Andrew Gaspar`; full license text in
  [../../third_party/threshold-sbs/LICENSE](../../third_party/threshold-sbs/LICENSE)).
- **Hook-point verification & peer evaluation:** [../../docs/hooks/870780-control.md](../../docs/hooks/870780-control.md)
  (`GR` `#287`, Ruling 52) and section 8 of
  [../../docs/notes/research/games/870780-control.md](../../docs/notes/research/games/870780-control.md) (`#451`).

## Why `version.dll` Replaces Upstream `Quiver`

Upstream `threshold` injected its stereo module into `Control_DX12.exe` through an unpublished
external injector (`Quiver`). Static import verification on Steam build `21225456` (`v0.0.518.2177`,
`GR` `#287` row H10) confirmed that Northlight's DX12 binaries (`Control_DX12.exe`,
`d3d_rmdwin10_f.dll`, `app_rmdwin10_f.dll`) import `d3d12.dll`, `dxgi.dll` (`CreateDXGIFactory1`),
and Windows' `version.dll`. Staging this `version.dll` proxy beside `Control_DX12.exe` with
`WINEDLLOVERRIDES="version=n,b"` loads the stereo harness directly under Proton with zero external
injector and zero VR runtime dependencies (rulings 64, 70):

1. **Process filter & loader-lock safety (`src/proxy_version.cpp`):** `DllMain` checks
   `GetModuleFileNameW(nullptr)` for `Control_DX12.exe` (ignoring `Control.exe` and
   `Control_DX11.exe`) and defers `GetSystemDirectoryW` + `\version.dll` resolution and hook
   installation until the first post-attach `version.dll` export call outside the NT PEB loader lock.
2. **`3840x1080` borderless window & `1920x1080` aspect spoof (`src/window_spoof.cpp`):** Keeps the
   DX12 swapchain at `3840x1080` borderless for Xreal One Pro Full-SBS 3D mode (rulings 56, 57, 67)
   while reporting `1920x1080` single-eye client geometry to Northlight (preventing `32:9` HUD
   stretch and exclusive-fullscreen stalls under `vkd3d-proton`) and remapping absolute mouse X
   coordinates via `x mod 1920` (`third_party/threshold-sbs/window.cpp`).
3. **D3D12 command-list `[0..1920)` / `[1920..3840)` composition & `+1920 px` HUD replay
   (`src/d3d12_sbs.cpp`):** Hooks `IDXGISwapChain::Present` [8] and `ID3D12GraphicsCommandList`
   vtable slots `DrawInstanced` [12], `DrawIndexedInstanced` [13], `RSSetViewports` [21], and
   `RSSetScissorRects` [22] (`third_party/threshold-sbs/gpu.cpp`), halving/placing eye viewports and
   replaying CoherentUIGT 2D UI draws shifted right by `+1920 px` (`~0 px` disparity).
4. **Per-eye temporal history slot swapping (`src/eyestate_mux.cpp`):** Isolates Northlight's six
   temporal history domains (`history_mask = 63`), holds Cleanup-pass object motion vectors on the
   left eye (`tile_hold = 2`), multiplexes dual NGX DLSS handles when available, and shares DXR
   TLAS/BLAS acceleration structures across eyes (`as_once = 16`,
   `third_party/threshold-sbs/eyestate.cpp`), guarded by PE `TimeDateStamp` and byte-signature
   checks (Ruling 52).

## Cross-Compiling & Installing on Linux (`tools/build-win.sh --control`)

Build to `dist/games/control/version.dll` and install into
`${XDG_DATA_HOME:-$HOME/.local/share}/flat3d/bin/control-sbs/version.dll`:

```bash
tools/build-win.sh --control --install
```

Preview the exact CMake / Ninja / install commands without invoking a compiler:

```bash
tools/build-win.sh --control --install --dry-run
```

## `flat3d-control.ini` Configuration & `VK_F8` Hotkey

Optional tuning file read from the `Control_DX12.exe` directory at startup:

```ini
[control]
stereo_enabled=1
ipd_mm=64.0
convergence_m=2.0
sbs_width=3840
sbs_height=1080
eye_width=1920
eye_height=1080
hud_dup_offset_px=1920
history_mask=63
tile_hold=2
dlss_per_eye=1
as_once=16
vsync=0
```

| Hotkey | Action (`flat3d-control-threshold.log` records every transition and frame summary) |
|---|---|
| `F8` (`VK_F8`) | Toggles live between `stereo-sbs (3840x1080)` and `flat-passthrough` |
