//! Placeholder module seam for custom per-game native stereo ports (`Route::Port`, WP-27).
//!
//! # Architectural Purpose
//! While [`super::uevr`] covers Unreal Engine 4/5 titles and [`super::geo11`] covers Direct3D 11
//! titles via generic engine-wide wrappers, major proprietary Direct3D 12 engines require bespoke
//! per-game or per-engine stereo screen ports—such as *Marvel's Spider-Man 2* (porting SM2VR /
//! SpidyVR's stereo screen camera & dual-eye composition directly to Full-SBS `3840x1080` without
//! an OpenXR HMD compositor) and Decima-engine titles (*Death Stranding Director's Cut*, *Horizon*).
//!
//! # Route Integration Seam
//! 1. **Recipe Classification**: Any recipe whose `stereo-route` begins with `"build"` (for example,
//!    `stereo-route: build: port spidy stereo screen`) is classified by [`super::route_of`] as
//!    [`super::Route::Port`].
//! 2. **Route Settings Quarantine**: [`crate::recipes::check_route_settings`] reserves `port-*`
//!    recipe keys and rejects unknown port keys until WP-27 defines the concrete per-port schema.
//! 3. **Current Staging Gate**: Both [`super::ensure_applied_in`] and [`super::epic_injector_env`]
//!    short-circuit [`super::Route::Port`] with the roadmap-tracked stub diagnostic (`WP-27`), so
//!    `flat3d-run` cleanly falls back to a flat launch (`FlatReason::NotInjectable`) and
//!    `flat3d-inject inject` surfaces a structured status code until WP-27 populates this module
//!    with transactional DLL/shader staging and [`crate::undo::UndoRecord`] journaling.

// WP-27 fills this module.
