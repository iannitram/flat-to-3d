//! Northlight Direct3D 12 `version.dll` stereo proxy for Alan Wake 2 (`#293`, `#299`, `#300`,
//! `#301`; SPEC M32; rulings 44, 52, 64, 66, 67).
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
//!    `09135f128c07cfa4598b22dd4754a98b2c1f4ff816bfcb1e336ecfb4462b4163`) and every one of the 8
//!    `verified` hook RVAs in `docs/hooks/epic-alan-wake-2.md` carries its exact machine-code
//!    prologue before patching a single byte. Any build mismatch refuses cleanly to flat.
//! 3. **W3 (`#299`) — `rend::View` double & float stereo camera shift ([`view_stereo`])**:
//!    Offsets `view_to_world` (`+0x70`) laterally along its Row 0 right vector by
//!    `eye_sign * 0.5 * ipd_m`, updates `view_point` (`+0xb8`), inverts `4x3` into `world_to_view`
//!    (`+0x10`), applies converged horizontal frustum shear to `view_to_clip` (`+0xd0`) so screen
//!    disparity vanishes at `z = convergence_m`, inverts `4x4` into `clip_to_view` (`+0x150`), and
//!    refreshes all verified float shader copies (`+0x4b0`..`+0x7c0`). Runtime hotkeys `VK_F8` and
//!    `VK_F9` cycle [`config::ShiftMode`] (`LeftOnly`, `Flat`, `RightOnly`, `AerSbs`).
//! 4. **W4 (`#300`) — Ruling-44 alternate-eye state machine & `3840x1080` Full SBS ([`view_stereo`])**:
//!    Alternates `even frame -> Left eye` (`x = [0..1920)`) and `odd frame -> Right eye`
//!    (`x = [1920..3840)`), maintaining two separate per-eye previous-frame `rend::View` snapshots
//!    so `renderWorldInternal(this, current_view, prev_view, light, capture)` receives the **same
//!    eye's** previous view in `r8` (eliminating left-to-right motion-vector smearing in Northlight
//!    TAA / FSR2), and retains both `1920x1080` halves across `d3d::DeviceUtil::present` below
//!    `sl.interposer.dll`.
//! 5. **W5 (`#301`) — Screen-depth HUD, Mind Place & live-action video ([`view_stereo`])**:
//!    Tracks an RAII thread-local `in_render_world_internal` scope flag so `rend::View` setter
//!    calls outside the 3D world render (Coherent Gameface UI, Mind Place case board, pause menus,
//!    and Bink 2 live-action video overlays) pass through unshifted at `~0 px` disparity.
//!
//! The [`config`], [`patterns`], and [`view_stereo`] modules are pure safe/portable Rust compiled
//! and unit-tested on Linux during `cargo test --locked --workspace` as well as on
//! `x86_64-pc-windows-msvc`.

pub mod config;
pub mod patterns;
pub mod view_stereo;

#[cfg(windows)]
mod win_proxy;
