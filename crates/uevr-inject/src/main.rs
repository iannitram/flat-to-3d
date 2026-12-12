//! Binary entry point for `flat3d-uevr-inject` (`flat3d-uevr-inject.exe` on Windows).
//!
//! # Execution Lifecycle
//!
//! 1. Collects raw command-line arguments after `argv[0]` and validates them through
//!    [`flat3d_uevr_inject::args::parse`]. Any syntax or path error prints a frozen
//!    `flat3d-uevr-inject: error[usage] ...` diagnostic to `stderr` and exits with
//!    [`args::EXIT_USAGE`] (`2`).
//! 2. On Windows (`#[cfg(windows)]`, i.e. when cross-compiled to `x86_64-pc-windows-msvc`
//!    and launched inside Proton via `PROTON_REMOTE_DEBUG_CMD`), delegates to
//!    `flat3d_uevr_inject::win::run` to wait for the game process, delay for engine startup,
//!    and inject each requested DLL in order.
//! 3. On non-Windows hosts (`#[cfg(not(windows))]`), compiles cleanly so workspace-wide
//!    Linux `cargo clippy` / `cargo test` builds succeed, but refuses execution at runtime
//!    with [`args::EXIT_NOT_WINDOWS`] (`3`) and a hint pointing to `PROTON_REMOTE_DEBUG_CMD`.

use flat3d_uevr_inject::args;

fn main() -> std::process::ExitCode {
    let parsed = match args::parse(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("{}", args::error_line("usage", &error, args::USAGE));
            return std::process::ExitCode::from(args::EXIT_USAGE);
        }
    };

    #[cfg(windows)]
    {
        flat3d_uevr_inject::win::run(&parsed)
    }

    #[cfg(not(windows))]
    {
        let _ = parsed;
        eprintln!(
            "{}",
            args::error_line(
                "not-windows",
                "Windows only",
                "let Proton start it through PROTON_REMOTE_DEBUG_CMD (WP-14 debug_cmd)",
            )
        );
        std::process::ExitCode::from(args::EXIT_NOT_WINDOWS)
    }
}
