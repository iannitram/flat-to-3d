//! Deterministic, zero-subprocess [`CommandRunner`] test double (`FakeRunner`) shared across unit
//! and integration tests (`#[doc(hidden)]`).
//!
//! # Architectural Role
//! Because `crates/engine/tests/architecture.rs` routes all child-process execution through
//! [`crate::exec::CommandRunner`], integration tests in `crates/engine/tests/` import
//! [`FakeRunner`] to simulate external tools (`curl`, `sha256sum`, `7z`, `unzip`, `lspci`, etc.)
//! without network access or host binaries. Every call to [`CommandRunner::run`] appends the full
//! `argv` vector to [`FakeRunner::ran`] for post-assertion and pops the first queued `Reply`
//! whose prefix matches `argv`.

use crate::exec::{CommandOutput, CommandRunner};
use std::collections::VecDeque;

/// One scripted subprocess response queued inside [`FakeRunner`], matched when an incoming `argv`
/// begins with `prefix`.
struct Reply {
    /// Leading arguments (e.g. `["lspci", "-nn"]` or `["curl"]`) required for this reply to match.
    prefix: Vec<String>,
    /// Canned [`CommandOutput`] returned once when matched.
    output: CommandOutput,
}

/// Recording [`CommandRunner`] double with FIFO prefix-matched scripted responses.
///
/// Unmatched commands default to an empty `success: true` [`CommandOutput`] so tests only need to
/// script the specific subprocesses whose stdout, stderr, or failure status they care about while
/// still capturing every executed command in [`Self::ran`].
pub struct FakeRunner {
    /// Chronological log of every `argv` slice passed to [`CommandRunner::run`].
    pub ran: Vec<Vec<String>>,
    /// Queue of unused scripted replies consumed in FIFO order per matching prefix.
    replies: VecDeque<Reply>,
}

impl FakeRunner {
    /// Creates an empty [`FakeRunner`] with no recorded invocations and no scripted replies.
    pub fn new() -> Self {
        Self {
            ran: Vec::new(),
            replies: VecDeque::new(),
        }
    }

    /// Builder method that queues a raw [`CommandOutput`] for the next command starting with
    /// `prefix`.
    pub fn reply(mut self, prefix: &[&str], out: CommandOutput) -> Self {
        self.replies.push_back(Reply {
            prefix: prefix.iter().map(|part| (*part).to_string()).collect(),
            output: out,
        });
        self
    }

    /// Builder shorthand that queues a successful (`success: true`) reply emitting `stdout` for
    /// the next command starting with `prefix`.
    pub fn ok(self, prefix: &[&str], stdout: &str) -> Self {
        self.reply(
            prefix,
            CommandOutput {
                success: true,
                stdout: stdout.to_string(),
                stderr: String::new(),
            },
        )
    }

    /// Builder shorthand that queues a failing (`success: false`) reply emitting `stderr` for the
    /// next command starting with `prefix`.
    pub fn fail(self, prefix: &[&str], stderr: &str) -> Self {
        self.reply(
            prefix,
            CommandOutput {
                success: false,
                stdout: String::new(),
                stderr: stderr.to_string(),
            },
        )
    }

    /// Finds and removes the earliest queued `Reply` whose `prefix` is a slice prefix of `argv`,
    /// or synthesizes an empty `success: true` output if no queued reply matches.
    ///
    /// Consuming matched entries (`remove(index)`) lets a test queue sequential outcomes for
    /// repeated calls to the same program (for example a first failed probe followed by a retry
    /// that succeeds).
    fn take(&mut self, argv: &[String]) -> CommandOutput {
        if let Some(index) = self
            .replies
            .iter()
            .position(|reply| argv.starts_with(reply.prefix.as_slice()))
        {
            self.replies
                .remove(index)
                .expect("matched reply exists")
                .output
        } else {
            CommandOutput {
                success: true,
                stdout: String::new(),
                stderr: String::new(),
            }
        }
    }
}

impl Default for FakeRunner {
    /// Delegates to [`FakeRunner::new`].
    fn default() -> Self {
        Self::new()
    }
}

impl CommandRunner for FakeRunner {
    /// Records `argv` in [`Self::ran`] and returns the next matching scripted [`CommandOutput`].
    fn run(&mut self, argv: &[String]) -> CommandOutput {
        self.ran.push(argv.to_vec());
        self.take(argv)
    }
}
