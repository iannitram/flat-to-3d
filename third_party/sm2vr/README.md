# Spider-Man 2 Stereo Core (`SM2VR` + `HEROVR` v0.0.83) (`#441`, `#442`)

License-verified C++ D3D12 stereo camera, native offscreen view creation, and per-eye texture
capture reference files for **Marvel's Spider-Man 2** (`steam:2651280`, `Spider-Man2.exe` build
`2.810.0.0`, `SizeOfImage = 0x9016000`).

## Provenance

1. **`howesjamie5-code/SM2VR`** @ `f5f99d102224ce16fe8d6cd281f20b3aed3a965d` (`GPL-3.0`, credit:
   `howesjamie5-code`, ported from `IlyaMez/SpidyVR` by Ilya Mezerowsky):
   - `THIRD_PARTY_NOTICES.md`
   - `include/spidy/{math.hpp, eye_resolution.hpp, native_view.hpp, native_eye_frame.hpp, native_eye_gpu.hpp, copy_eye_texture.hpp, eye_pair_state.hpp, eye_job_table.hpp}`
   - `src/{render_probe.cpp, game_view.cpp, eye_capture.cpp}`
   - `src/stereo_core_excerpt.cpp` (lines `156-205`, `1834-2050`, `2228-2380`, `2827-3025` of
     `src/stereo_probe.cpp`: `ViewSettings` `0x38`-byte layout, converged fixed-screen stereo
     frustum placement `placeEyes()`, `maintain()` eye allocation and `ID3D12Resource*` unwrapping,
     and entry-byte verification signatures; OpenXR 6DoF controller/rig gameplay code omitted).
2. **`lecutis7of9/HEROVR`** @ `5d0fc4f78cc604095073ad359789a22977a298e9` (`GPL-3.0`, v`0.0.83`,
   credit: `lecutis7of9 (Agent Mulder)`, based on `IlyaMez/SpidyVR`):
   - `herovr_v0083/eye_taa.hpp` (16-step Halton(2,3) mod-side TAA + 88% temporal history blend with
     zero game RVAs)
   - `herovr_v0083/engine_taa.hpp` (documents Spider-Man 2 `TemporalAa` command `0xb1` at
     `0x2c2dc60` and `.rdata` buffer-kind mask `0x5d65408`)
   - `herovr_v0083/view_gates.hpp` (per-eye bloom/lens-flare zeroing and `IsActiveView` `0x2c991a0`
     impostor/LOD gate)
   - *Excluded from HEROVR:* `Models/` and `CapSuit/` 3D assets (Sketchfab CC BY-NC terms, incompatible
     with `GPL-3.0-only`) and OpenXR motion-controller / suit-swap features.

## `SM2VR` vs `HEROVR` v0.0.83 comparison & wiring guide for `S2` (`#441`) and `S3` (`#442`)

- **Shared Insomniac engine core (must still follow `games/spiderman2/map.toml` verification):**
  - `ViewSettings` is a `0x38`-byte struct (`width` at `+0x14`, `owner` at `+0x20`, `kind = 2` at
    `+0x2c`) passed to `Create` (`0x2c9c590`) on `ViewContextManager` (`0xc2ca220`), populating up to
    8 offscreen slots at `0xc2ca250`.
  - Eye frustum and pose updates call the 12-argument `Lens` constructor (`0x2c75560`), 3-argument
    `SetPose` (`0x2c76310`, trailing `0`), and `Submit` (`0x2c95200`), scheduled from
    `renderOffscreen` (`0x2d01600`, called at `0x2afb395`). Note `0x2c75560`, `0x2c76310`,
    `0x2c95200`, and `0x2afb395` match verified RVAs in `games/spiderman2/map.toml`.
  - Each eye's D3D12 color target is unwrapped from the `D3D11Texture2D` wrapper (`vtable 0x8324540`
    at `*(view + 0x1e28) + 0x40`) via `*(*(wrapper + 0x38) + 8)` (`SM2` shifts `+8` relative to
    Miles Morales' `+0`).
- **Fixed-screen third-person stereo math already exists in `SM2VR`:**
  - See `native_eye_frame.hpp` (`native_eyes::stereoEyes`) and `stereo_core_excerpt.cpp`
    (`desired.enabled == 3`): shifts left/right eye poses by `+/- separation / 2` along camera right
    and applies asymmetric horizontal frustum shift `-/+ apart.shift` in `Lens(...)` so the
    convergence plane sits cleanly at the screen distance on the Xreal One Pro.
- **Why `HEROVR` v0.0.83 headers are staged alongside `SM2VR`:**
  - Offscreen views (`kind = 2`, mask `0x3fcc8` at `.rdata + 0x5d65408`) skip native `TemporalAa`
    history allocation by default, causing raw shimmering edges. `herovr_v0083/eye_taa.hpp` provides
    a pure D3D12 compute/pixel 16-sample Halton(2,3) temporal accumulator with zero game RVA
    dependencies, while `view_gates.hpp` suppresses mono-camera bloom/flare ghosting in the two eyes.
- **Replacing OpenXR output with `3840x1080` Full SBS (`S3`, `#442`):**
  - Neither `SM2VR` nor `HEROVR` writes side-by-side frames to the game swapchain; both submit to
    OpenXR swapchains. For `S3`, drop `xr_session.hpp`/`xr_layers.hpp` completely and composite the
    captured left (`0..1920`) and right (`1920..3840`) `ID3D12Resource*` eye textures directly into
    the `3840x1080` swapchain backbuffer inside `IDXGISwapChain::Present` using the D3D12 viewport /
    HUD-duplication / borderless-window pattern in `../threshold-sbs/`.
