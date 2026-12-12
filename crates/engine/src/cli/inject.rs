//! Handler for the manual stereo-route staging command (`flat3d-inject inject <appid>`).
//!
//! # Architectural Role
//! During normal Steam gameplay, `flat3d-run %command%` applies stereo routes automatically at
//! launch via [`crate::injectors::ensure_applied`]. This CLI subcommand exposes
//! [`crate::injectors::inject`] directly so developers, on-device verification sessions
//! (`tools/session/session.py`), and integration tests can stage a game's stereo hook DLLs, UEVR
//! Proton prefix files, Geo-11 `d3dx.ini` patches, or proxy shims on demand—recording every edit in
//! `~/.local/share/flat3d/undo/<appid>.txt`—and inspect the resulting [`crate::api::InjectResult`]
//! without launching the game executable.

use super::{Command, Ctx};
use crate::api::ApiError;

/// Extracts `appid` from [`Command::Inject`], runs [`crate::injectors::inject`] using `ctx.paths`
/// and `ctx.runner`, and serializes the resulting [`crate::api::InjectResult`] for
/// [`super::render`].
///
/// Propagates structured [`ApiError`]s from [`crate::injectors::inject`] (such as `"not-found"`
/// for an uninstalled `appid`, `"bad-recipe"` for invalid route settings, `"refused"` when a game
/// is not injectable, or `"io"` / `"command-failed"` when staging fails).
pub fn run(cmd: &Command, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let Command::Inject { appid } = cmd else {
        return Err(ApiError::new("usage", "inject requires an appid"));
    };
    let result = crate::injectors::inject(ctx.paths, *appid, ctx.runner)?;
    serde_json::to_value(result).map_err(|e| ApiError::new("io", &e.to_string()))
}
