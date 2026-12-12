//! Bounded tail reader, active run-record merger, and error-line classifier for the **Logs** view
//! in Desktop Mode (`iced`) and Game Mode (`decky`).
//!
//! # Architectural Role & On-Disk Sources
//! Both UI faces expose a diagnostic **Logs** panel (`flat3d-inject logs [--limit <n>] --json` for
//! Decky, or direct calls to [`read_logs`] and [`is_error_line`] in `crates/app`). [`read_logs`]
//! merges two live filesystem sources in reverse-chronological order (newest first):
//! 1. **Persistent wrapper log (`~/.local/state/flat3d/run.log`)**: timestamped lines written by
//!    [`crate::wrapper`] (`<unix_ts> <message>`). To keep memory and latency bounded even after
//!    months of play sessions, [`read_logs`] seeks to at most the last `TAIL_BYTES` (64 KiB) of
//!    `run.log` and drops any partial leading line cut in half by the seek offset.
//! 2. **Ephemeral session records (`$XDG_RUNTIME_DIR/flat3d/runs/run-<pid>.txt`)**: parsed via
//!    [`crate::runs::parse_run_record`] and stamped with each file's filesystem `mtime` so
//!    currently active `3d` or `flat` sessions appear interleaved with `run.log` breadcrumbs.

use crate::paths::EnginePaths;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::time::UNIX_EPOCH;

/// Default maximum number of newest log lines (`500`) returned when `--limit` is omitted from
/// `flat3d-inject logs` or UI log views.
pub const DEFAULT_LOG_LINES: usize = 500;

/// Maximum trailing byte window (`64 KiB`) read from `run.log` so log polling in Desktop Mode or
/// Decky never slurps multi-megabyte log files into RAM.
const TAIL_BYTES: u64 = 64 * 1024;

/// Case-insensitive substring markers that classify a log line as an error/failure row for red UI
/// highlighting in [`is_error_line`].
const ERROR_WORDS: [&str; 6] = [
    "error",
    "failed",
    "could not",
    "refused",
    "not found",
    "exec:",
];

/// Pure helper splitting raw log `text` into up to `max` non-blank lines ordered newest-first.
///
/// Strips trailing `'\r'` (CRLF tolerance), filters out whitespace-only lines, reverses line
/// order so the most recent event sits at index `0`, and truncates to `max`.
pub fn log_lines(text: &str, max: usize) -> Vec<String> {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .filter(|line| !line.trim().is_empty())
        .rev()
        .take(max)
        .map(str::to_string)
        .collect()
}

/// Joins visible `lines` with `'\n'` so Desktop Mode's "Copy logs" button and
/// [`crate::api::LogLines::text`] share identical clipboard formatting.
pub fn log_copy_text(lines: &[String]) -> String {
    lines.join("\n")
}

/// Reads the trailing `TAIL_BYTES` of `~/.local/state/flat3d/run.log` together with valid
/// `run-<pid>.txt` records under `<state_dir>/runs/`, returning up to `max` merged lines sorted
/// newest-first.
///
/// # Edge Cases & Ordering Guarantees
/// - **Partial first line after seek**: when `run.log` exceeds `TAIL_BYTES`, seeking to
///   `len - TAIL_BYTES` usually lands mid-line (or even mid-UTF-8 codepoint); draining through the
///   first `b'\n'` guarantees only complete lines are decoded (`from_utf8_lossy`).
/// - **Continuation lines without timestamps**: lines in `run.log` lacking a leading `<u64> `
///   epoch prefix inherit `previous_ts` (starting at `0`) so multi-line error messages stay
///   grouped with their parent timestamp.
/// - **Stable reverse sort**: entries are keyed by `(timestamp_secs, monotonic_seq)` and sorted
///   descending on both fields (`b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1))`), ensuring lines logged
///   within the same second appear newest-first.
/// - **Missing files**: if `run.log` or `<state_dir>/runs/` does not exist yet on a fresh install,
///   returns an empty `Vec` rather than an error.
pub fn read_logs(p: &EnginePaths, max: usize) -> Vec<String> {
    let mut entries: Vec<(u64, usize, String)> = Vec::new();
    let mut seq = 0usize;

    for (path, tag) in [(p.run_log(), "run")] {
        let Ok(mut file) = File::open(path) else {
            continue;
        };
        let Ok(metadata) = file.metadata() else {
            continue;
        };
        let len = metadata.len();
        if len > TAIL_BYTES && file.seek(SeekFrom::Start(len - TAIL_BYTES)).is_err() {
            continue;
        }
        let mut bytes = Vec::new();
        if file.read_to_end(&mut bytes).is_err() {
            continue;
        }
        if len > TAIL_BYTES {
            if let Some(newline) = bytes.iter().position(|byte| *byte == b'\n') {
                bytes.drain(..=newline);
            } else {
                bytes.clear();
            }
        }

        let text = String::from_utf8_lossy(&bytes);
        let mut previous_ts = 0u64;
        for line in text
            .split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line))
            .filter(|line| !line.trim().is_empty())
        {
            let (ts, rest) = match line
                .split_once(' ')
                .and_then(|(token, rest)| Some((token.parse::<u32>().ok().map(u64::from).or_else(|| token.parse::<u64>().ok())?, rest)))
            {
                Some((ts, rest)) => {
                    previous_ts = ts;
                    (ts, rest)
                }
                None => (previous_ts, line),
            };
            entries.push((ts, seq, format!("{ts} {tag}: {rest}")));
            seq += 1;
        }
    }

    let runs_dir = crate::state::runs_dir(&p.state_dir.to_string_lossy());
    if let Ok(records) = fs::read_dir(runs_dir) {
        for entry in records.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with("run-") || !name.ends_with(".txt") {
                continue;
            }
            let path = entry.path();
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let Some(record) = crate::runs::parse_run_record(&text) else {
                continue;
            };
            let Ok(modified) = entry.metadata().and_then(|meta| meta.modified()) else {
                continue;
            };
            let Ok(age) = modified.duration_since(UNIX_EPOCH) else {
                continue;
            };
            let mode = match record.mode {
                crate::runs::RunMode::ThreeD => "3d",
                crate::runs::RunMode::Flat => "flat",
            };
            entries.push((
                age.as_secs(),
                seq,
                format!(
                    "{} record: appid={} pid={} mode={mode}",
                    age.as_secs(),
                    record.appid,
                    record.pid
                ),
            ));
            seq += 1;
        }
    }

    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    entries
        .into_iter()
        .take(max)
        .map(|(_, _, line)| line)
        .collect()
}

/// Returns `true` if `line` (matched case-insensitively) contains any failure keyword in
/// `ERROR_WORDS` (`"error"`, `"failed"`, `"could not"`, `"refused"`, `"not found"`, `"exec:"`).
///
/// Used by Desktop Mode (`crates/app`) and Decky to highlight error diagnostics consistently
/// without duplicating regex heuristics in UI code.
pub fn is_error_line(line: &str) -> bool {
    let line = line.to_lowercase();
    ERROR_WORDS.iter().any(|word| line.contains(word))
}
