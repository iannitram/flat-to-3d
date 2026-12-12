//! Handler for `flat3d-inject undo <appid>`: reverses every recorded stereo-route change for a
//! game byte-for-byte.
//!
//! # Architectural Role
//! Invoked from the terminal, by Decky's "Restore game files" action (`flat3d-inject undo <appid>
//! --json`), and mirrored by Desktop Mode's **Undo** button (which calls [`crate::undo::undo_game`]
//! directly in Rust). Reads `~/.local/share/flat3d/undo/<appid>.txt` inside `ctx.paths.data` and
//! deletes created hook/proxy files, restores backed-up originals, reverts patched INI keys, and
//! removes empty created directories deepest-first, returning an [`crate::api::UndoResult`]. If no
//! undo record exists for `appid`, succeeds idempotently with an empty `restored` list.

use super::{Command, Ctx};
use crate::api::ApiError;

/// Extracts `appid` from [`Command::Undo`], executes [`crate::undo::undo_game`] against
/// `ctx.paths.data`, and serializes the [`crate::api::UndoResult`] for [`super::render`].
pub fn run(cmd: &Command, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let Command::Undo { appid } = cmd else {
        return Err(ApiError::new("usage", "undo requires an appid"));
    };
    let result = crate::undo::undo_game(&ctx.paths.data, *appid)?;
    serde_json::to_value(result).map_err(|e| ApiError::new("command-failed", &e.to_string()))
}
