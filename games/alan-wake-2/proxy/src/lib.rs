//! Northlight Direct3D 12 `version.dll` stereo proxy for Alan Wake 2 (`#293`, `#299`, `#300`,
//! `#301`; SPEC M32; rulings 44, 52, 64, 66, 67, 78).
//!
//! # Architectural Overview
//!
//! Alan Wake 2 (`AlanWake2.exe`, Remedy's Northlight engine, Direct3D 12 only) has no free
//! off-the-shelf stereo injector: Geo-11 is Direct3D 11-only, UEVR is Unreal-only, and Northlight
//! compiles zero native VR or multiview code. Flat to 3D's 1.0 route for Alan Wake 2 (`route: aw2`
//! in `crates/engine/src/injectors/aw2.rs`) stages this crate (`flat3d-aw2-proxy`, compiled to
//! `version.dll` via `tools/build-win.sh --aw2`) beside `AlanWake2.exe` inside the Proton game
//! folder:
//!
//! 1. **W2 (`#293`) — Loader-lock-safe `version.dll` proxy (`win_proxy`, Windows only)**:
//!    Forwards all 17 Windows `version.dll` exports (`@1`..`@17` in `version.def`) lazily to
//!    `<SystemDirectory>\version.dll`, logs attachment to `flat3d-aw2-proxy.log`, and defers hook
//!    installation past `DllMain`'s PEB loader lock via `InitOnceExecuteOnce`.
//! 2. **Ruling 52 — SHA-256 & byte-signature gate ([`patterns`])**:
//!    Verifies `AlanWake2.exe` matches Epic `1.2.11` (`61,416,960` bytes, SHA-256
//!    `09135f128c07cfa4598b22dd4754a98b2c1f4ff816bfcb1e336ecfb4462b4163`) and every one of the 12
//!    `verified` hook RVAs (plus Present call-site and active command-list helpers) in
//!    `docs/hooks/epic-alan-wake-2.md` carries its exact machine-code signature before patching a
//!    single byte. Any build mismatch refuses cleanly to flat.
//! 3. **W3 (`#299`) — `rend::View` double & float stereo camera shift ([`view_stereo`])**:
//!    Offsets `view_to_world` (`+0x70`) laterally along its Row 0 right vector by
//!    `eye_sign * 0.5 * ipd_m`, updates `view_point` (`+0xb8`), inverts `4x3` into `world_to_view`
//!    (`+0x10`), applies converged horizontal frustum shear to `view_to_clip` (`+0xd0`) so screen
//!    disparity vanishes at `z = convergence_m`, inverts `4x4` into `clip_to_view` (`+0x150`), and
//!    refreshes all verified float shader copies (`+0x4b0`..`+0x7c0`). Runtime hotkeys `VK_F8`
//!    cycles single-eye diagnostics (`LeftOnly`, `Flat`, `RightOnly`) and `VK_F9` toggles
//!    [`config::ShiftMode::TwoView`] <-> `Flat`.
//! 4. **W4 (`#300`) — Same-frame two-real-views Full-SBS renderer ([`win_proxy`], `sbs_d3d12`)**:
//!    Never uses alternate-eye rendering (ruling 78). On a `3840x1080` Full-SBS swapchain,
//!    `detour_render_world` renders both real views (`Eye::Left` then `Eye::Right`) in the same
//!    frame at `1920x1080` eye output (configurable `render_scale`, default `2/3` = `1280x720`
//!    FSR Quality to clear `>= 30 real fps`, ruling 66), shifting `frame_params` directly per eye
//!    and signaling Northlight's FSR3/TAA-only reset flag (`0x3b6f3cb`, rather than the global
//!    camera-cut flag `0x38a4962` which also resets volumetric fog froxels into static) so shared
//!    upscaler history never bleeds across eyes. `Eye::Left` is captured on Northlight's active
//!    `ID3D12GraphicsCommandList` (`0x11c3d80`/`0x11c3e70`), `endOfFrame` copies `Eye::Right` into
//!    `[1920..3840)`, and `sbs_d3d12` blits `Eye::Left` into `[0..1920)` at `Present` with exact
//!    sRGB OETF matching.
//! 5. **W5 (`#301`) — Screen-depth HUD, Coherent UI, Mind Place & video isolation**:
//!    Hooks `CoherentSystem::createView` (`0x24c5170`) and `CoherentSystem::resizeView`
//!    (`0x24c4da9`) to clamp `32:9` (`3840x1080`) display/view widths to `16:9` (`1920x1080`) per
//!    eye, and hooks `rend::RendererInterface::renderHUD` (`0x223aa00`) to duplicate crisp,
//!    unclipped `1920x1080` HUD, menus, and Bink video onto both eyes at `0 px` disparity.
//!
//! The [`config`], [`patterns`], and [`view_stereo`] modules are pure safe/portable Rust compiled
//! and unit-tested on Linux during `cargo test --locked --workspace` as well as on
//! `x86_64-pc-windows-msvc`.

pub mod config;
pub mod patterns;
pub mod view_stereo;

#[cfg(windows)]
mod sbs_d3d12;
#[cfg(windows)]
mod win_proxy;
