//! Pure path-formatting helpers for the ephemeral per-user runtime state tree.
//!
//! # Directory Layout & SteamOS Behaviour
//! On SteamOS (both KDE Desktop Mode and `gamescope` Game Mode), `pam_systemd` sets
//! `XDG_RUNTIME_DIR=/run/user/<uid>` on a per-user `tmpfs` mount that vanishes automatically on
//! reboot or full session logout. [`state_dir`] places active launch tracking under
//! `$XDG_RUNTIME_DIR/flat3d` (with [`runs_dir`] and [`run_record_path`] locating
//! `runs/run-<pid>.txt` files read and written via [`crate::runs`]).
//!
//! In minimal containers, headless SSH shells, or CI runners where `XDG_RUNTIME_DIR` is unset or
//! empty, [`state_dir`] falls back deterministically to `/tmp/flat3d-<uid>` scoped by effective
//! UID so multi-user hosts never collide on `/tmp` permissions.

/// Computes the root runtime state directory from an optional `XDG_RUNTIME_DIR` value and Unix
/// `uid`.
///
/// Strips at most one trailing `'/'` from `runtime_dir` (preventing double slashes like
/// `/run/user/1000//flat3d`) and treats empty strings (`Some("")`) identically to `None`, falling
/// back to `/tmp/flat3d-<uid>`.
pub fn state_dir(runtime_dir: Option<&str>, uid: u32) -> String {
    let dir = runtime_dir
        .map(|d| d.strip_suffix('/').unwrap_or(d))
        .filter(|d| !d.is_empty());
    match dir {
        Some(d) => format!("{}/flat3d", d),
        None => format!("/tmp/flat3d-{}", uid),
    }
}

/// Formats the `<state_dir>/runs` subdirectory path holding active [`crate::runs::RunRecord`]
/// files.
pub fn runs_dir(dir: &str) -> String {
    format!("{}/runs", dir)
}

/// Formats the `<state_dir>/runs/run-<pid>.txt` file path for a specific launched process `pid`.
pub fn run_record_path(dir: &str, pid: u32) -> String {
    format!("{}/runs/run-{}.txt", dir, pid)
}
