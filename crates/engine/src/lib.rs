//! Core library crate (`flat3d_inject`) for the Linux/SteamOS + Xreal One Pro Full-SBS 3D engine.
//!
//! # Architectural Role
//! `flat3d_inject` is the single Rust domain engine behind the entire Flat-to-3D stack. Neither
//! user interface implements store discovery, stereo recipe validation, launch-option splicing,
//! route patching, or status colouring on its own:
//! - **Desktop Mode (`crates/app`, native `iced` GUI)** links this library crate directly by path
//!   and calls Rust functions and data structures in-process without spawning CLI subprocesses.
//! - **Game Mode (`decky/`, Decky Loader Quick Access Menu plugin)** invokes the companion
//!   `flat3d-inject <command> --json` CLI binary via a thin Python subprocess shim (`decky/main.py`)
//!   and consumes single-line JSON [`api::Response`] envelopes serialized from [`api`].
//! - **Steam Launch Wrapper (`flat3d-run %command%`)** links this crate to evaluate per-game
//!   switches and recipes at game launch, idempotently apply or undo in-process `3840x1080`
//!   Full-SBS stereo hooks inside Proton/game directories, record active session metadata under
//!   `$XDG_RUNTIME_DIR/flat3d/runs/`, and `exec` the game process directly without a background
//!   daemon, root privileges, OpenXR viewer sidecar, or SteamVR runtime.
//!
//! # Module Layout
//! - **Contract & Presentation**: [`api`] (shared serde types and error catalog), [`status`]
//!   (readiness tiers, hex colours, sorting), and [`face`] ([`collection`], [`logs`], [`rows`]).
//! - **Discovery & Profiles**: [`store`] (`InstalledGame` and `Store` adapter seam), [`steam`]
//!   (modular VDF/ACF library discovery, `compatdata`, `localconfig.vdf` splicing, and
//!   `SteamStore`), [`epic_user_settings`] (`EpicStore` and Proton `user_settings.py` hook),
//!   [`recipes`] (store-keyed `.recipe` parser, validator, and unified finder), [`catalog`]
//!   (installed store games joined with recipes), [`glasses`] (stateless `/sys/class/drm` +
//!   `.display` glasses detector), [`xreal_host`] (Xreal One Pro host control model), and
//!   [`systems`] (OS/GPU profile matching for `doctor`).
//! - **Launch & Persistence**: [`launch_decision`] (single 3D-or-flat policy and `FlatReason`
//!   wording), [`wrapper`] (`flat3d-run` execution pipeline), [`injectors`] (stereo route handlers
//!   and SHA-256-pinned downloads), [`undo`] and [`ini_patch`] (reversible game-tree edits),
//!   [`launch_options`] (`flat3d-run %command%` composition), [`switches`]
//!   (`~/.config/flat3d/settings`), [`live_control`] (per-game live depth / `stereo_3d` / `sbs`
//!   record, `SPEC.md` M41), [`presets`] (per-game stereo presets), [`install`] (`~/.local/`
//!   user-space installer), [`runs`], and [`state`].
//! - **Infrastructure & CLI**: [`paths`] (`EnginePaths` XDG resolution), [`fsx`] (atomic file
//!   writes), [`exec`] (process-runner trait seam), [`sys`] (UID and epoch helpers), [`cli`]
//!   (argument parser and command handlers), and [`testing`] (scripted runner double for tests).

pub mod api;
pub mod catalog;
pub mod cli;
pub mod epic_user_settings;
pub mod exec;
pub mod face;
pub mod fsx;
pub mod glasses;
pub mod ini_patch;
pub mod injectors;
pub mod install;
pub mod launch_decision;
pub mod launch_options;
pub mod live_control;
pub mod paths;
pub mod presets;
pub mod recipes;
pub mod runs;
pub mod state;
pub mod status;
pub mod steam;
pub mod stereo_xray;
pub mod store;
pub mod switches;
pub mod sys;
pub mod systems;
#[doc(hidden)]
pub mod testing;
pub mod undo;
pub mod wrapper;
pub mod xreal_host;

pub use face::{collection, logs, rows};

use std::fmt;

/// Sentinel error returned by unimplemented roadmap stubs so callers, CLI exit-code mappers,
/// and architecture contract tests can distinguish planned work packages from runtime failures.
///
/// Converting `NotBuilt` into [`api::ApiError`] yields error code `"not-built"` (CLI exit code `2`,
/// non-retryable). Architecture scanner tests verify that every `NotBuilt` payload cites a valid
/// `(WP-XX)` work-package identifier from `docs/ROADMAP.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotBuilt(pub &'static str);

impl fmt::Display for NotBuilt {
    /// Formats the stub description with the canonical `"not built yet: <detail>"` prefix
    /// expected by [`api::ApiError`] and human-readable CLI diagnostics.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not built yet: {}", self.0)
    }
}

impl std::error::Error for NotBuilt {}
