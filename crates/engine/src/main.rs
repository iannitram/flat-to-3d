//! Binary entry point for the `flat3d-inject` command-line executable.
//!
//! # Architectural Role
//! `flat3d-inject` is the CLI face and JSON RPC backend of the engine:
//! - **Human & CI shell usage**: operators and verification scripts run commands such as
//!   `flat3d-inject list`, `flat3d-inject doctor`, `flat3d-inject inject <appid>`, or
//!   `flat3d-inject undo <appid>` in a terminal and inspect human-readable output and POSIX exit
//!   codes (`0` for success, `1` for operational or doctor failures, `2` for usage/stub errors).
//! - **Game Mode (`decky/`)**: Decky's Python backend (`decky/main.py`) spawns
//!   `flat3d-inject <command> --json` as an async subprocess and parses the single-line JSON
//!   [`flat3d_inject::api::Response`] printed on stdout.
//! - **Desktop Mode (`crates/app`)**: does *not* invoke this binary; it links the
//!   [`flat3d_inject`] library crate directly.
//!
//! All argument collection, environment snapshotting, command dispatch, output formatting, and
//! exit-code calculation live inside [`flat3d_inject::cli::run`] so integration tests can drive
//! the entire CLI surface in-process without spawning child processes.

/// Collects command-line arguments after `argv[0]`, delegates execution and stdout/stderr
/// rendering to [`flat3d_inject::cli::run`], and terminates the process with the returned status
/// code.
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(flat3d_inject::cli::run(&args));
}
