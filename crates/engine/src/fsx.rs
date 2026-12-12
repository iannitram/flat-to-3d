//! Crash-safe atomic file replacement, line appending, and optional UTF-8 reading primitives.
//!
//! # Why This Module Exists
//! SteamOS handhelds frequently suspend, lose power, or have games closed abruptly from Steam's
//! overlay while `flat3d-run`, Desktop Mode (`iced`), or Game Mode (`decky`) may be updating
//! critical state files (`~/.config/flat3d/settings`, `~/.local/share/flat3d/undo/<appid>.txt`,
//! `localconfig.vdf`, `$XDG_RUNTIME_DIR/flat3d/runs/run-<pid>.txt`, or `installed.txt`).
//! Truncating a state file in place (`fs::write`) risks leaving a zero-byte or half-written record
//! on crash. [`write_atomic`] stages bytes in a unique sibling temporary file on the same
//! filesystem, flushes data with `sync_all`, and atomically renames over the destination.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// Process-wide monotonically increasing counter combined with `std::process::id()` so concurrent
/// threads calling [`write_atomic`] on the same target path never collide on temporary filenames.
static NEXT_TMP: AtomicU64 = AtomicU64::new(0);

/// Atomically writes `bytes` to `path` via a sibling `.tmp` file and POSIX `rename`.
///
/// # Crash-Safety & Concurrency Design
/// 1. Ensures non-empty parent directories exist via `fs::create_dir_all`.
/// 2. Builds a hidden sibling path `.<filename>.<pid>.<seq>.tmp` in the **same directory** as
///    `path` so `fs::rename` stays on the same mount point (avoiding `EXDEV` cross-device errors
///    between `/tmp` and `$HOME` or SD-card Steam libraries).
/// 3. Opens the temporary file with `create_new(true)` (`O_CREAT | O_EXCL`) to prevent symlink
///    clobbering or races, writes all bytes, and calls `file.sync_all()` (`fsync`) before closing.
/// 4. Atomically renames the temporary file over `path` (on Windows test hosts, unlinks an
///    existing destination first) and cleans up the orphaned `.tmp` file on any intermediate I/O
///    error.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = path.with_file_name(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        NEXT_TMP.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        #[cfg(windows)]
        if path.exists() {
            fs::remove_file(path)?;
        }
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Appends a single newline-terminated `line` to `path`, creating missing parent directories and
/// the file itself if needed.
///
/// Used primarily for `~/.local/state/flat3d/run.log` where `flat3d-run` appends timestamped
/// launch breadcrumbs with `O_APPEND` semantics without rewriting earlier log history.
pub fn append_line(path: &Path, line: &str) -> io::Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(file, "{line}")
}

/// Reads an optional UTF-8 text file, mapping `ErrorKind::NotFound` to `Ok(None)` while surfacing
/// real I/O or UTF-8 decoding errors (`PermissionDenied`, `InvalidData`, etc.) as `Err`.
pub fn read_opt(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}
