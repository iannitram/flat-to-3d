//! Read-only `Engine`-group command handlers: `flat3d-inject list` and `flat3d-inject status`.
//!
//! # Architectural Role
//! - **`list`**: discovers installed Steam games across all configured Steam library mounts and
//!   joins them with validated `recipes/*.recipe` files via [`crate::catalog::catalog`], returning
//!   a JSON array of [`crate::api::Game`] records consumed by CLI users and Decky (`--json`).
//!   (Desktop Mode calls [`crate::catalog::catalog`] directly in Rust.)
//! - **`status`**: probes `/sys/class/drm` connectors statelessly against `displays/*.display` via
//!   [`crate::glasses::detect_in_paths`] and returns a [`crate::api::StatusReport`] carrying
//!   `glasses: "not-connected" | "normal" | "3d"`.

use super::{Command, Ctx};
use crate::{
    api::{ApiError, StatusReport},
    catalog, glasses,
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
        Command::Status => serde_json::to_value(status(ctx.paths)?),
        _ => return Err(NotBuilt("cli::engine::run (WP-01)").into()),
    };
    value.map_err(|error| ApiError::new("command-failed", &error.to_string()))
}

/// Loads the joined Steam + recipe catalog for `paths` and returns its [`crate::api::Game`] list.
fn list(paths: &EnginePaths) -> Result<Vec<crate::api::Game>, ApiError> {
    Ok(catalog::catalog(paths)?.games)
}

/// Probes DRM connector sysfs state against `.display` profiles in `paths` and returns the wire
/// [`StatusReport`], mapping malformed `.display` diagnostics to `ApiError("io", ...)` naming the
/// offending file.
fn status(paths: &EnginePaths) -> Result<StatusReport, ApiError> {
    let report =
        glasses::detect_in_paths(paths).map_err(|error| ApiError::new("io", &error.to_string()))?;
    Ok(report.to_status_report())
}
