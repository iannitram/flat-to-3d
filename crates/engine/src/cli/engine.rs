//! Read-only `Engine`-group command handlers: `flat3d-inject list` and `flat3d-inject status`.
//!
//! # Architectural Role
//! - **`list`**: discovers installed Steam games across all configured Steam library mounts and
//!   joins them with validated `recipes/*.recipe` files via [`crate::catalog::catalog`], returning
//!   a JSON array of [`crate::api::Game`] records consumed by CLI users and Decky (`--json`).
//!   (Desktop Mode calls [`crate::catalog::catalog`] directly in Rust.)
//! - **`status`**: reports live Xreal One Pro USB-C DisplayPort Alt Mode state as a
//!   [`crate::api::StatusReport`] (`"not-connected"`, `"normal"` `1920x1080`, or `"3d"` `3840x1080`
//!   Full SBS).

use super::{Command, Ctx};
use crate::{
    api::{ApiError, StatusReport},
    catalog,
    paths::EnginePaths,
    NotBuilt,
};

/// Dispatches [`Command::List`] and [`Command::Status`] for `super::dispatch`, returning the
/// serialized JSON value for [`super::render`].
///
/// Mutating `Engine`-group commands (`Inject` and `Undo`) are routed to [`super::inject::run`] and
/// [`super::undo::run`] instead; reaching any other variant here returns a roadmap `NotBuilt`
/// error.
pub fn run(cmd: &Command, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let value = match cmd {
        Command::List => serde_json::to_value(list(ctx.paths)?),
        Command::Status => serde_json::to_value(status()),
        _ => return Err(NotBuilt("cli::engine::run (WP-01)").into()),
    };
    value.map_err(|error| ApiError::new("command-failed", &error.to_string()))
}

/// Loads the joined Steam + recipe catalog for `paths` and returns its [`crate::api::Game`] list.
fn list(paths: &EnginePaths) -> Result<Vec<crate::api::Game>, ApiError> {
    Ok(catalog::catalog(paths)?.games)
}

/// Builds the current [`StatusReport`] for Xreal One Pro glasses state (placeholder until `X2`
/// `#431` wires stateless `/sys/class/drm` connector probing).
fn status() -> StatusReport {
    StatusReport {
        glasses: "not-connected".into(),
        message: "Glasses state detection lands in X2 (#431).".into(),
    }
}
