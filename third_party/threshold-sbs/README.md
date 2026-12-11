# Threshold DX12 `3840x1080` Full SBS Composition & Per-Eye History (`#451`)

License-verified (`MIT`) DirectX 12 same-frame side-by-side stereo composition, HUD draw
duplication, borderless `3840x1080` window aspect spoofing, and per-eye TAA / DLSS / ray-tracing
history isolation imported from `AndrewGaspar/threshold` @
`4eb9c5b022dad251869c64a4b90aef1ba4e1ebac` (credit: `Andrew Gaspar`).

## Imported files

| File | Upstream path | Purpose |
|---|---|---|
| `LICENSE` | `LICENSE` | Upstream MIT license notice (`Copyright (c) 2026 Andrew Gaspar`) |
| `stereo.h` | `src/features/stereo/stereo.h` | Top-level stereo module lifecycle interface |
| `gpu.h` / `gpu.cpp` | `src/features/stereo/gpu.h`, `gpu.cpp` | D3D12 command-list / swapchain hooks (`Present`, `RSSetViewports` [21], `RSSetScissorRects` [22], `DrawInstanced` [12], `DrawIndexedInstanced` [13]), `3840x1080` left/right half composition, and `+1920 px` Coherent UI / 2D HUD draw replay with world-marker depth probing |
| `eyestate.h` / `eyestate.cpp` | `src/features/stereo/eyestate.h`, `eyestate.cpp` | Per-eye temporal history buffer swapping (`history_mask = 63`, `tile_hold = 2`), dual NGX DLSS handle multiplexing, and shared DXR TLAS/BLAS acceleration-structure reuse (`as_once = 16`) across eyes |
| `window.h` / `window.cpp` | `src/features/stereo/window.h`, `window.cpp` | Win32 HWND / monitor rect hooks that keep the DX12 swapchain at `3840x1080` borderless while reporting `1920x1080` single-eye client geometry to the game engine (preventing `32:9` UI stretch and exclusive-fullscreen DXGI stalls under Proton / `vkd3d-proton`) and remapping mouse X via `x mod 1920` |

## How Flat to 3D tracks wire this (`#451`, `S3`, `D3`, `F4`, `W4`)

1. **Spider-Man 2 `S3` (`#442`):** Pair `third_party/sm2vr/`'s two native offscreen `1920x1080` eye
   `ID3D12Resource*` textures with `gpu.cpp`'s `Present` side-by-side blit into a `3840x1080`
   swapchain and `window.cpp`'s `1920x1080` aspect-spoofed borderless window.
2. **Death Stranding 2 `D3`/`D4` (`#446`/`#447`), 007 First Light `F4` (`#295`), and Alan Wake 2
   `W4` (`#300`):** Reuse `gpu.cpp`'s command-list viewport/scissor halving (`0..1920` left,
   `1920..3840` right) + HUD draw duplication and `eyestate.cpp`'s per-eye temporal history swap so
   TAA / DLSS / PICO upscalers never ghost across left and right eyes.
3. **Control DX12 vs Geo-11 (`#451`):** `threshold` proves Control runs in true same-frame DX12
   stereo at `3840x1080` under Proton without Geo-11/DX11 fallback; note its external injector
   (`Quiver`) is not published upstream, so adopting it for Control would load it via our own proxy
   DLL (`version.dll` / `dxgi.dll`) and verify on the Xreal One Pro hardware.
