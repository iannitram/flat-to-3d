//! Centralized subprocess-execution trait seam for the engine (`crates/engine/tests/architecture.rs`).
//!
//! # Architectural Invariant
//! To keep unit and integration tests deterministic, hermetic, and fast—without requiring live
//! network downloads (`curl`), archive tools (`7z`, `unzip`, `tar`), or GPU utilities (`lspci`) on
//! CI runners—the architecture scanner test (`only_exec_spawns_outside_tagged_architecture_allowlist`)
//! forbids direct process spawning anywhere in `crates/engine/src/` outside this module (and
//! explicitly tagged `exec`-replacement binaries like `flat3d-run`).
//!
//! All engine modules that invoke external programs (such as `injectors/fetch.rs`, `systems.rs`,
//! and `install.rs`) accept `&mut dyn CommandRunner`:
//! - Production callers pass [`SystemRunner`].
//! - Tests pass [`crate::testing::FakeRunner`] to record invocations and return scripted outputs.

/// Captured exit status and UTF-8-decoded standard streams from one completed child process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    /// `true` iff the child process exited normally with status code `0`.
    pub success: bool,
    /// Lossily UTF-8-converted standard output captured from the child process.
    pub stdout: String,
    /// Lossily UTF-8-converted standard error captured from the child process, or a synthetic
    /// spawn error message (`"<program>: <os_error>"` / `"empty command"`) if launching failed.
    pub stderr: String,
}

/// Synchronous subprocess-execution abstraction used across the engine so external tool calls can
/// be faked in tests without touching the host OS.
pub trait CommandRunner {
    /// Executes `command` (`command[0]` as program, `command[1..]` as literal arguments without a
    /// shell), waits for completion, and returns its captured [`CommandOutput`].
    fn run(&mut self, command: &[String]) -> CommandOutput;
}

/// Production [`CommandRunner`] that spawns real OS child processes and waits for them to exit.
pub struct SystemRunner;

impl CommandRunner for SystemRunner {
    /// Spawns `command[0]` with arguments `command[1..]`, capturing stdout and stderr in memory.
    ///
    /// # Edge Cases
    /// - An empty `command` slice returns `success: false` and `stderr: "empty command"` rather
    ///   than panicking.
    /// - OS spawn failures (for example `ENOENT` when a tool like `7z` or `lspci` is not installed)
    ///   are converted into `CommandOutput { success: false, stderr: "<program>: <error>", .. }`
    ///   so callers can handle missing binaries uniformly alongside non-zero exit codes.
    /// - Non-UTF-8 bytes in child output are replaced lossily (`U+FFFD`) so binary noise on stderr
    ///   never aborts diagnostics.
    fn run(&mut self, command: &[String]) -> CommandOutput {
        let Some((program, args)) = command.split_first() else {
            return CommandOutput {
                success: false,
                stdout: String::new(),
                stderr: "empty command".into(),
            };
        };
        match std::process::Command::new(program).args(args).output() {
            Ok(output) => CommandOutput {
                success: output.status.success(),
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            },
            Err(error) => CommandOutput {
                success: false,
                stdout: String::new(),
                stderr: format!("{program}: {error}"),
            },
        }
    }
}
