//! Steam `%command%` launch wrapper binary (`flat3d-run`).
//!
//! # Architectural Role
//! Steam invokes a configured game launch option of the form `flat3d-run %command%`, passing the
//! Proton/reaper executable and all game arguments as `argv[1..]`, along with Steam's per-app
//! launch environment (`SteamAppId`, `SteamGameId`, `STEAM_COMPAT_DATA_PATH`, `WINEDLLOVERRIDES`,
//! etc.).
//!
//! This binary is the thin OS-facing shell around [`flat3d_inject::wrapper`]:
//! 1. **Lossless Argument Preservation**: Raw `OsString` arguments from `std::env::args_os()` are
//!    retained verbatim for the final OS `exec` call so non-UTF-8 filesystem bytes are never
//!    corrupted, while lossy UTF-8 copies are handed to [`run_with`] for diagnostics and logging.
//! 2. **Never-Break-Flat-Launch Guarantee**: If [`EnginePaths::from_env`] cannot resolve user
//!    directories (for example, when `HOME` is unset or empty), `flat3d-run` logs a one-line
//!    warning to `stderr` and immediately executes the original game command with an empty
//!    [`ExecSpec`] delta so the game still starts normally in 2D flat mode.
//! 3. **In-Place PID Replacement**: On Unix/SteamOS, [`exec`] replaces the `flat3d-run` process
//!    image in place (`execvp` semantics). Consequently, the PID recorded in
//!    `<state_dir>/runs/<pid>` before handoff becomes the exact PID of the launched Steam/Proton
//!    child process tree.

use flat3d_inject::paths::EnginePaths;
use flat3d_inject::wrapper::{run_with, ExecSpec};
use flat3d_inject::{exec::SystemRunner, sys};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::process::Command;

/// Execute the target game command `argv` with environment mutations from `spec`.
///
/// Splits `argv` into the executable (`argv[0]`) and trailing arguments (`argv[1..]`), overlays
/// every `(key, value)` pair in `spec.env` onto the inherited process environment, and removes
/// every variable listed in `spec.unset`.
///
/// # Why In-Place Exec on Unix
/// On Unix platforms (`#[cfg(unix)]`), this calls `CommandExt::exec()` to replace the current
/// process image without forking. That keeps the OS PID identical to `std::process::id()` recorded
/// in the run record file and avoids leaving a wrapper parent process alive for the duration of
/// the game session. On Unix, `exec` only returns an `Err` if replacing the process image fails;
/// on non-Unix targets it spawns and waits for the child exit code.
///
/// # Errors
/// Returns [`io::ErrorKind::InvalidInput`] (`"no game command"`) when `argv` is empty, or the
/// underlying OS error if the target program cannot be executed.
fn exec(argv: &[OsString], spec: &ExecSpec) -> io::Result<i32> {
    let Some((program, rest)) = argv.split_first() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "no game command",
        ));
    };
    let mut command = Command::new(program);
    command.args(rest).envs(spec.env.iter().cloned());
    for key in &spec.unset {
        command.env_remove(key);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec())
    }
    #[cfg(not(unix))]
    {
        command.status().map(|status| status.code().unwrap_or(1))
    }
}

/// Entry point for the `flat3d-run` Steam launch wrapper.
///
/// Collects raw CLI arguments after `argv[0]`, snapshots valid UTF-8 environment variables into a
/// deterministic [`BTreeMap`], resolves XDG/engine directories via [`EnginePaths::from_env`], and
/// delegates the 3D-vs-flat decision, stereo route staging, and run-record journaling to
/// [`run_with`]. If path resolution fails before `run_with` can run, falls back directly to an
/// unmodified flat [`exec`] so a misconfigured environment never prevents a game from launching.
fn main() {
    let argv: Vec<OsString> = std::env::args_os().skip(1).collect();
    let env: BTreeMap<_, _> = std::env::vars_os()
        .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    let result = match EnginePaths::from_env(&env, sys::current_uid()) {
        Ok(paths) => {
            let now = sys::unix_now();
            let mut runner = SystemRunner;
            let lossy: Vec<String> = argv
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            let (_, result) = run_with(
                &lossy,
                &env,
                &paths,
                std::process::id(),
                now,
                &mut runner,
                |planned| exec(&argv, &planned.command),
            );
            result
        }
        Err(error) => {
            eprintln!("flat3d-run: paths: {}: {}", error.code, error.message);
            let flat = ExecSpec {
                argv: Vec::new(),
                env: Vec::new(),
                unset: Vec::new(),
            };
            exec(&argv, &flat)
        }
    };
    match result {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("flat3d-run: {error}");
            std::process::exit(1);
        }
    }
}
