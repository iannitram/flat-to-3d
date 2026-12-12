//! Shared UI presentation logic (`collection`, `logs`, `rows`) consumed identically by both user
//! faces.
//!
//! # Architectural Rule (Thin Faces, One Engine)
//! Neither user interface—Desktop Mode (`crates/app`, native `iced` GUI linking `flat3d_inject`
//! directly) nor Game Mode (`decky/`, TypeScript QAM panel invoking `flat3d-inject <view-cmd>
//! --json`)—is permitted to duplicate domain presentation rules such as `"3D Ready"` collection
//! membership, `run.log` tailing and error-line highlighting, or per-game `plays_3d` /
//! `flat_reason` derivation. All three shared view projections live under `face/` and are
//! re-exported at the crate root (`flat3d_inject::{collection, logs, rows}`).

pub mod collection;
pub mod logs;
pub mod rows;
