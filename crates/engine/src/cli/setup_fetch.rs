//! Handler for `flat3d-inject setup fetch <key>`: pre-fetches and SHA-256-verifies pinned third-party
//! stereo payloads into `~/.cache/flat3d/`.
//!
//! # Architectural Role
//! Routes such as `uevr` and `geo11` depend on external release archives pinned by exact URL,
//! version, and SHA-256 digest in `packaging/pins` (compiled into [`crate::injectors::fetch::PINS`]).
//! Both Desktop Mode's **Setup** screen (calling [`setup_fetch`] directly in Rust) and CLI/Decky
//! workflows (`setup fetch <key> [--json]`) use this entry point to download, verify, and unpack
//! artifacts ahead of game launch so launching a game offline or on metered handheld Wi-Fi hits
//! the warm cache immediately.

use crate::{
    api::{ApiError, SetupReport},
    exec::CommandRunner,
    paths::EnginePaths,
};

/// Resolves `key` in `packaging/pins`, downloads and SHA-256-verifies the artifact into
/// `p.cache_dir` if not already cached, and returns a [`SetupReport`] distinguishing `"cached"`
/// hits from freshly `"fetched"` downloads.
///
/// # Errors
/// - `"not-found"` if `key` is absent from `packaging/pins`.
/// - `"refused"` if `key`'s SHA-256 digest in `packaging/pins` is still `TBD` or mismatches the
///   downloaded bytes.
/// - `"command-failed"` or `"io"` if `curl`, archive extraction, or cache directory writes fail.
pub fn setup_fetch(
    key: &str,
    p: &EnginePaths,
    r: &mut dyn CommandRunner,
) -> Result<SetupReport, ApiError> {
    let pin = crate::injectors::fetch::pin(key).map_err(ApiError::from)?;
    let cached = crate::injectors::fetch::is_fetched(&pin, p);
    let dir = crate::injectors::fetch::fetch(&pin, p, r).map_err(ApiError::from)?;
    let dir = dir.display().to_string();
    Ok(SetupReport {
        steps: vec![format!(
            "{} {}",
            if cached { "cached" } else { "fetched" },
            dir
        )],
        summary: format!("{} {} is ready in {}", key, pin.version, dir),
    })
}
