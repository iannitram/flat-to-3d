# Plan: Marvel's Spider-Man 2 in true 3840x1080 Full-SBS 3D (`#441`, `#442`)

**Goal.** Play Marvel's Spider-Man 2 (`steam:2651280`) in true same-frame stereoscopic 3D on the **Xreal One Pro** glasses (`3840x1080` @ 60.00 Hz Full SBS, `1920x1080` per eye) with a controller on SteamOS under Proton (SPEC M2, M7, M8, M12; rulings 56, 57, 64, 66, 67, 68, 69, 70). Both eyes render inside the game's own Direct3D 12 frame (`x = [0..1920)` left eye, `x = [1920..3840)` right eye) with Coherent Gameface HUD and menus pinned at screen depth (`~0 px` disparity). There is **no Quest 2, no OpenXR swapchain, no SteamVR runtime, and no head-tracked camera rotation**.

The Remastered engine mechanics reference is [spidy-core-map.md](spidy-core-map.md), and the verified Spider-Man 2 RVA and signature table is [address-map.md](address-map.md).

## Target executable identity

Every RVA and masked byte pattern in [address-map.md](address-map.md) and `games/spiderman2/` targets this pinned Windows x64 executable:

| Field | Value |
|---|---|
| Executable | `Spider-Man2.exe` (Steam appid `2651280`, store key `steam:2651280`) |
| File version | `2.810.0.0` |
| Steam build id | `24651585` |
| SHA-256 | `c9b912eff96facb746a705ac8b0b83c29faa7bbe53d984a0c5eb45efd0b738c9` |
| PE timestamp / `SizeOfImage` | `1786356053` / `218533888` (`0xd068000` mapped image span per [address-map.md](address-map.md)) |
| Engine & graphics API | Insomniac Engine (Nixxes PC layer), Direct3D 12 (`vkd3d-proton`), Coherent Gameface UI (`cohtml.WindowsDesktop.dll`) |
| Anti-cheat / packer safety | Single-player, no anti-cheat, no packer, no `.bind` wrapper (ruling 7, SPEC M2); offline play verified without PSN sign-in |

## Upstream comparison (`SM2VR` vs `HEROVR` v0.0.83) and fork decision (`#441`)

Before selecting the stereo core for `games/spiderman2/`, we compared the two GPL-3.0 `IlyaMez/SpidyVR` ports targeting `Spider-Man2.exe` `2.810.0.0`:
- **`howesjamie5-code/SM2VR`** (`v0.0.2`, commit `f5f99d102224ce16fe8d6cd281f20b3aed3a965d`, GPL-3.0, 537 files; `docs/LINUX.md` inherited from `SpidyVR` with no Proton claim for Spider-Man 2; OpenXR swapchain output only).
- **`lecutis7of9/HEROVR`** (`v0.0.83`, commit `5d0fc4f78cc604095073ad359789a22977a298e9`, GPL-3.0; active 6DoF VR gameplay port; OpenXR swapchain output only).

| Dimension | `howesjamie5-code/SM2VR` (`v0.0.2`, `f5f99d10`) | `lecutis7of9/HEROVR` (`v0.0.83`, `5d0fc4f7`) | `flat-to-3d` choice (`sm2vr-sbs`) |
|---|---|---|---|
| **1. Stereo camera & off-screen view core** | Derives from `SpidyVR` (`ViewSettings` `0x38` B, `ViewContextManager` `0xc2ca220`, `Create` `0x2c9c590`, 12-arg `Lens` `0x2c75560`, 3-arg `SetPose` `0x2c76310`, `Submit` `0x2c95200`, `renderOffscreen` `0x2d01600` at `0x2afb395`). Cleanly isolates fixed-screen converged third-person stereo (`native_eyes::stereoEyes` / `placeEyes()`, `±0.5 * separation` lateral shift + `∓apart.shift` frustum convergence at `2.5 m`) from 6DoF VR rig code. | Shares the same `SpidyVR` off-screen view and lens primitives, but intertwines 6DoF motion-controller web-swinging, body IK, wrist HUD, and suit-swap gameplay systems throughout its main loop. | Fork **`SM2VR`**'s isolated fixed-screen stereo view lifecycle and frustum placement; drop all 6DoF VR rig and controller code. |
| **2. License hygiene** | Pure `GPL-3.0` source tree with explicit `THIRD_PARTY_NOTICES.md` covering upstream dependencies. | Code headers are `GPL-3.0`, but the repository bundles `Models/` and `CapSuit/` 3D assets under Sketchfab `CC BY-NC` terms (incompatible with `GPL-3.0-only`). | Use **`SM2VR`** as the fork base; import **only** license-clean `GPL-3.0` C++ headers from `HEROVR` and exclude all `CC BY-NC` assets. |
| **3. Per-eye AA & post-process fixes** | Documents off-screen target masks (`kind = 2`), where native `TemporalAa` (`0x2c2dc60`) is skipped by default, leaving raw edges if unmitigated. | Solves `kind = 2` off-screen shimmering via a zero-RVA D3D12 16-step Halton(2,3) mod-side TAA accumulator (`eye_taa.hpp`, 88% history blend with 3x3 neighborhood clamp) and per-eye mono bloom/lens-flare suppression (`view_gates.hpp`). | Layer **`HEROVR` v0.0.83**'s zero-RVA `eye_taa.hpp` and descriptor field-gate offsets from `view_gates.hpp` onto the `SM2VR` core ([sm2-clean-eyes.md](../notes/sm2-clean-eyes.md)). |
| **4. Output & Proton presentation** | Submits eye textures exclusively to `OpenXR-SDK` projection/quad swapchains; `docs/LINUX.md` is unverified on Spider-Man 2 under Proton. | Submits eye textures exclusively to `OpenXR-SDK` swapchains for 6DoF headsets. | Strip `OpenXR-SDK`, SteamVR, and head tracking completely (rulings 64, 69, 70); composite into `3840x1080` DX12 `Present` using **`AndrewGaspar/threshold`** (`4eb9c5b0`, MIT) Full-SBS & `1920x1080` window aspect spoofing. |

**Architectural decision (`#441`, `#442`).** We fork **`howesjamie5-code/SM2VR` (`f5f99d10`)** as the stereo off-screen view and D3D12 eye-capture foundation because its fixed-screen third-person stereo path (`desired.enabled == 3` in `placeEyes()`) is already cleanly separated from 6DoF VR gameplay and its tree has clean `GPL-3.0` provenance. On top of that base, we layer **`lecutis7of9/HEROVR` v0.0.83 (`5d0fc4f7`)**'s license-clean, zero-RVA Halton(2,3) temporal accumulation (`eye_taa.hpp`) and per-eye bloom/flare descriptor gates (`view_gates.hpp`) while excluding all `Models/` and `CapSuit/` `CC BY-NC` assets and 6DoF systems. Finally, we strip `OpenXR-SDK` and head tracking completely and pair the two `1920x1080` off-screen eye textures with **`AndrewGaspar/threshold` (`4eb9c5b0`, MIT)**'s Direct3D 12 `IDXGISwapChain::Present` `[0..1920)` / `[1920..3840)` Full-SBS backbuffer compositor and `1920x1080` borderless client-rect aspect spoof.

## How `sm2vr-sbs` (`games/spiderman2/`) works on Xreal One Pro

1. **Early proxy attach (`version.dll`).** The engine route (`route: sm2vr-sbs` in `crates/engine/src/injectors/sm2vr.rs`, ruling 74) stages our cross-compiled `version.dll` and `sm2vr-sbs.ini` next to `Spider-Man2.exe`, recorded in the unified change journal (ruling 75, ruling 77), and sets `WINEDLLOVERRIDES="version=n,b"` while unsetting `XR_RUNTIME_JSON`. All 17 `version.dll` exports forward lazily to `<SystemDirectory>\version.dll` outside the PEB loader lock.
2. **Early `< 3 s` render memory ring enlargement.** Attaching at process startup intercepts `RenderAlloc ring create` (`0x2c6c110`) before main scene allocation, enlarging the engine's 512 MB per-frame render command ring to 1024 MB so main + left + right views never overflow `frame allocate` (`0x2c6bc90`).
3. **Strict Ruling 52 RVA & masked-signature gate.** Every RVA compiled into `games/spiderman2/` must carry `status = "verified"` in `games/spiderman2/map.toml` (never `lead` or `pending`). At startup, `addresses.hpp` verifies the live bytes at `base + rva` against the masked signature from `map.toml`, falls back to a unique `.text` masked byte-pattern scan across a small game patch, and refuses cleanly into `flat3d-sm2vr.log` (leaving the game running flat without crashing) if any required signature does not match.
4. **Two `1920x1080` off-screen eye views with converged fixed-screen frustums.** Inside `view maintenance` (`0x2c9c780`), the rig allocates two `1920x1080` off-screen `ViewContext` instances (`kind = 2`, `0x38`-byte `ViewSettings`) through `create offscreen view` (`0x2c9c590`) on `ViewContextManager` (`0xc2ca220`, slots `0xc2ca250`). Every frame inside `offscreen render setup` (`0x2d01600`, called from `frame function` `0x2afa730` at `0x2afb395`), `placeEyes()` reads the game camera descriptor, keeps **identity head rotation** (no head tracking, rulings 69 and 70), shifts left/right camera positions laterally by `±0.5 * ipd_m` (`64.0 mm` default), shifts horizontal frustum tangents asymmetrically by `±(0.5 * ipd_m) / convergence_m` (`2.50 m` default) plus 16-step Halton(2,3) sub-pixel jitter, zeroes mono lens-flare/bloom fields, and submits each eye via 12-arg `Lens` (`0x2c75560`), 3-arg `SetPose` (`0x2c76310`), and `view descriptor submit` (`0x2c95200`).
5. **DirectX 12 `3840x1080` Full-SBS composition & `1920x1080` window aspect spoof.** Inside `IDXGISwapChain::Present`, the compositor blends per-eye Halton temporal history (88% history weight with neighborhood clamp) and blits the left `1920x1080` eye into `x = [0..1920)` and the right `1920x1080` eye into `x = [1920..3840)` of the `3840x1080` swapchain backbuffer. Borderless window subclassing reports `1920x1080` (`16:9`) client dimensions to the engine so Coherent Gameface UI never stretches to `32:9` and stays pinned at screen depth (`~0 px` disparity).

## Steps (`S1` -> `S5`)

Each step ends in a deterministic check on Linux or on the handheld + Xreal One Pro glasses.

### Step S1: Offline baseline & executable pin
Confirm `Spider-Man2.exe` (`2.810.0.0`, Steam build `24651585`, SHA-256 `c9b912eff96facb746a705ac8b0b83c29faa7bbe53d984a0c5eb45efd0b738c9`) reaches gameplay offline under Proton without requiring PlayStation PC SDK sign-in (`sessions/sm2-offline.toml`).

### Step S2r: Hook-point research ([address-map.md](address-map.md), ruling 52)
Verify every Spider-Man 2 hook, call, and global on the installed binary with `tools/xmatch/probe.py`, RTTI walks, and headless Ghidra (`tools/ghidra/DecompileAt.java`). Peer addresses from `SpidyVR`, `SM2VR`, and `HEROVR` remain a cross-check column only, never the source of a row.
- **Gate:** Every RVA compiled into `games/spiderman2/` has `status = "verified"` in `games/spiderman2/map.toml` (enforced in CI by `tools/re/test_sm2_sbs.py`).

### Step S2 (`#441`): OpenXR-free `SM2VR` fork, build driver & `sm2vr-sbs` route seam
- Build `games/spiderman2/` (`version.dll`) with C++20, `cmake/clang-cl-xwin.cmake`, and `tools/build-spidy.sh` inside `$FLAT3D_BUILD_BOX` ([workbench.md](../workbench.md)) with zero `OpenXR-SDK` or SteamVR imports (`tools/build-spidy.sh --verify-pe`).
- Wire `crates/engine/src/injectors/sm2vr.rs` (`route: sm2vr-sbs`) into `ROUTES` with reversible `undo::Journal` staging (`version.dll`, `sm2vr-sbs.ini`, `.flat3d-sm2vr-sbs`), keeping `recipes/2651280-spider-man-2.recipe` at `stereo-status: build` until S5 passes on hardware.
- **Test (`sessions/sm2-s2-proton.toml`):** `version.dll` imports zero OpenXR/OpenVR symbols, loads under Proton without crashing, enlarges `RenderAlloc`, and logs `[flat3d-sm2] frame=<N> left_eye=rendered right_eye=rendered` every frame.

### Step S3 (`#442`): `3840x1080` Full-SBS backbuffer composition on Xreal One Pro
- Verify `sbs_compositor.cpp` packs left (`0..1920`) and right (`1920..3840`) `1920x1080` eye textures into the game's `3840x1080` DX12 swapchain backbuffer in borderless windowed mode (`-nolauncher -noStreamline`) with `1920x1080` client-rect aspect spoofing.
- **Test:** On the Xreal One Pro switched to 3D mode (`3840x1080` @ 60.00 Hz, rulings 56, 57, 68), distant city geometry shows clean positive parallax while Coherent Gameface HUD text sits at `~0 px` screen disparity.

### Step S4 (`#23`): Clean eyes, HUD parity, and patch resilience
- Tune Halton(2,3) temporal accumulation (`eye_taa.hpp`), per-eye bloom/flare suppression (`view_gates.hpp`, [sm2-clean-eyes.md](../notes/sm2-clean-eyes.md)), ray-tracing-off eye flags, and `.text` masked byte-pattern fallback scanning.
- **Test:** `>= 30` real fps before frame generation (ruling 66), matching brightness across eyes, and clean flat fallback if signatures fail to match.

### Step S5 (`#29`): Full hardware soak & `works-now` promotion
- Run a complete handheld + Xreal One Pro session covering city swinging, combat, cutscenes, pause menus, and `flat3d-inject undo 2651280` / flat relaunch restoration.
- Flip `stereo-status: build` to `stereo-status: works-now` in `recipes/2651280-spider-man-2.recipe` (SPEC M7, M8, M12).

## Risks and fallbacks

| Risk | Impact | Mitigation / Fallback |
|---|---|---|
| Off-screen views (`kind = 2`) skip engine `TemporalAa` (`0x2c2dc60`) | Shimmering building edges in both eyes | Zero-RVA 16-step Halton(2,3) temporal history blend (`HEROVR` v0.0.83 `eye_taa.hpp`) |
| Three full views (main + 2 eyes) overflow 512 MB `RenderAlloc` ring | `Render Allocator Overflow` in `frame allocate` (`0x2c6bc90`) | Early `version.dll` attach enlarges `RenderAlloc ring create` (`0x2c6c110`) to 1024 MB within `< 3 s` of launch |
| Exclusive fullscreen at `3840x1080` stretches UI to `32:9` or stalls DXGI | Distorted HUD or black screen under `vkd3d-proton` | Borderless windowed `3840x1080` + `window.cpp`-style `1920x1080` `WM_SIZE` / client-rect spoof |
| Ray tracing tied to primary view acceleration state | Missing reflections or GPU hang on eye passes | `ray_tracing_eyes = false` in `sm2vr-sbs.ini` from the start |
| Game patch shifts `Spider-Man2.exe` RVAs | Fixed offsets would miss | Masked byte-pattern verification + `.text` pattern scan fallback; clean flat refusal on mismatch |

## Settled decisions

1. **Xreal One Pro Full-SBS output only (rulings 56, 57, 64, 67, 68, 69, 70):** No Quest 2, no OpenXR, no SteamVR, no viewer sidecar, and no head tracking.
2. **Fork provenance (ruling 50):** GPL-3.0 throughout, crediting Ilya Mezerowsky (`IlyaMez/SpidyVR`), `howesjamie5-code/SM2VR`, `lecutis7of9/HEROVR` (v0.0.83 clean headers only), and Andrew Gaspar (`AndrewGaspar/threshold`, MIT) in file headers and docs.
3. **Linux cross-build:** `games/spiderman2/` cross-compiles to `version.dll` inside `$FLAT3D_BUILD_BOX` using `clang-cl`, `lld-link`, and `xwin` via `cmake/clang-cl-xwin.cmake` and `tools/build-spidy.sh`.
4. **Verified RVAs only (ruling 52):** Active C++ code compiles only `status = "verified"` RVAs from `games/spiderman2/map.toml`, mechanically checked by `tools/re/test_sm2_sbs.py`.
5. **Exact route id & journaled staging (rulings 74, 75, 77):** `recipes/2651280-spider-man-2.recipe` declares `route: sm2vr-sbs` while remaining `stereo-status: build` until S5 hardware verification completes.
