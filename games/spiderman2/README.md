# Marvel's Spider-Man 2 (`steam:2651280`) — `sm2vr-sbs` (`version.dll`)

In-process Windows x64 Direct3D 12 `3840x1080` Full-SBS stereo module for **Marvel's Spider-Man 2** (`Spider-Man2.exe` v`2.810.0.0`, Steam build `24651585`, SHA-256 `c9b912eff96facb746a705ac8b0b83c29faa7bbe53d984a0c5eb45efd0b738c9`), built for the **Xreal One Pro** glasses under Proton (SPEC M2, M7, M8, M12; rulings 52, 56, 57, 64, 66, 67, 69, 70, 74, 75, 77).

## Provenance & License (`GPL-3.0-only`)

- **`howesjamie5-code/SM2VR`** (`f5f99d102224ce16fe8d6cd281f20b3aed3a965d`, GPL-3.0) and **`IlyaMez/SpidyVR`** (GPL-3.0 by Ilya Mezerowsky): off-screen `ViewContextManager` eye lifecycle (`ViewSettings` `0x38` bytes), fixed-screen converged stereo camera placement (`placeEyes`), and D3D12 eye resource unwrapping.
- **`lecutis7of9/HEROVR`** (`5d0fc4f78cc604095073ad359789a22977a298e9`, v0.0.83, GPL-3.0 by `lecutis7of9` / Agent Mulder): license-clean, zero-RVA 16-step Halton(2,3) temporal anti-aliasing math (`eye_taa.hpp`) and per-eye mono bloom/lens-flare field suppression (`view_gates.hpp`). No `CC BY-NC` 3D assets or 6DoF VR systems are imported.
- **`AndrewGaspar/threshold`** (`4eb9c5b022dad251869c64a4b90aef1ba4e1ebac`, MIT by Andrew Gaspar): Direct3D 12 `IDXGISwapChain::Present` `[0..1920)` / `[1920..3840)` side-by-side backbuffer composition and `1920x1080` client-rect borderless window aspect spoofing.

See [../../docs/spiderman2/plan.md](../../docs/spiderman2/plan.md) and [../../PEERS.md](../../PEERS.md) for the full `SM2VR` vs `HEROVR` comparison.

## Architecture

1. **`src/proxy_version.cpp`**: Loader-lock-safe `version.dll` proxy lazily forwarding all 17 exports to `<SystemDirectory>\version.dll`, activating only inside `Spider-Man2.exe` (ignoring crash reporters and helper executables), guarding Steam initialization, and attaching within `< 3 s` of process start so `RenderAlloc` (`0x2c6c110`) enlarges from `512 MB` to `1024 MB`.
2. **`include/sm2sbs/addresses.hpp`**: Strict Ruling 52 RVA & masked byte-signature table derived exclusively from `status = "verified"` entries in `games/spiderman2/map.toml` ([../../docs/spiderman2/address-map.md](../../docs/spiderman2/address-map.md)). If runtime byte verification and `.text` pattern-scan fallback fail to find a unique match, `sm2vr-sbs` logs a refusal to `flat3d-sm2vr.log` and leaves the game running flat without crashing.
3. **`include/sm2sbs/stereo_math.hpp` & `src/stereo_rig.cpp`**: Fixed-screen converged third-person stereo rig with **identity head rotation** (no head tracking, rulings 69 & 70), creating two `1920x1080` off-screen `ViewContext` slots (`kind = 2`) via `create offscreen view` (`0x2c9c590`) on `ViewContextManager` (`0xc2ca220`), applying `±0.5 * ipd_m` lateral shift and asymmetric frustum convergence via 12-arg `Lens` (`0x2c75560`), `pose setter` (`0x2c76310`), and `view descriptor submit` (`0x2c95200`), and writing `[flat3d-sm2] frame=<N> left_eye=rendered right_eye=rendered ...` diagnostics.
4. **`src/sbs_compositor.cpp`**: Direct3D 12 `IDXGISwapChain::Present` & command-queue compositor packing left (`x = [0..1920)`) and right (`x = [1920..3840)`) `1920x1080` eye textures (with optional 16-step Halton temporal accumulation) into the `3840x1080` swapchain backbuffer while reporting `1920x1080` client geometry to the game window so Coherent Gameface HUD overlays stay sharp at screen depth (`~0 px` disparity).

## Cross-Compiling on Linux

Run inside the Linux build container (`$FLAT3D_BUILD_BOX`, see [../../docs/workbench.md](../../docs/workbench.md)) with `clang-cl`, `lld-link`, and `xwin`:

```bash
# Configure, build, verify zero VR runtime imports, and install to ~/.local/share/flat3d/bin/sm2vr-sbs/version.dll
tools/build-spidy.sh --install

# Inspect an existing PE binary's import directory offline
tools/build-spidy.sh --verify-pe dist/games/spiderman2/version.dll
```

No network fetches are performed during the build. If `$FLAT3D_MINHOOK_DIR` points to a local MinHook source tree, `CMakeLists.txt` links it automatically; otherwise the built-in standalone x64 trampoline and vtable detour engine (`src/detour.cpp`) compiles out of the box.

## Configuration (`sm2vr-sbs.ini`)

Staged next to `Spider-Man2.exe` by `crates/engine/src/injectors/sm2vr.rs` (`route: sm2vr-sbs`):

```ini
[stereo]
ipd_mm = 64.0
convergence_m = 2.5
sbs_width = 3840
sbs_height = 1080
eye_width = 1920
eye_height = 1080
ray_tracing_eyes = false
```
