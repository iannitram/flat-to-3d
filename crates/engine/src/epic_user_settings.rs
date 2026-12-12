//! Epic Games Launcher Proton hook: marked per-game blocks in `user_settings.py` with
//! reference-counted shared origin backups.
//!
//! # Architectural Purpose
//! Unlike Steam—which lets `flat3d-run %command%` wrap each game's launch environment individually—
//! games launched from inside the Epic Games Launcher running under Proton inherit the launcher's
//! Proton session and lack per-title launch options. Proton provides one Python configuration hook
//! evaluated whenever Proton starts a command: `$HOME/.config/epic-proton/user_settings.py`.
//!
//! This module splices a self-contained, marker-delimited Python snippet into `user_settings.py` for
//! each enabled Epic title (`epic:<app_name>`). At Proton startup, the snippet checks whether the
//! game's target `.exe` basename is present in `sys.argv` (normalizing Windows `\` separators and
//! lowercasing) and, only when matched, populates Proton's `user_settings` dictionary with the 3D
//! launch environment (`STEAM_COMPAT_LAUNCHER_SERVICE`, etc.), merging `:`-delimited paths into
//! `PRESSURE_VESSEL_FILESYSTEMS_RW` without clobbering paths set earlier by the user or launcher.
//!
//! # Marked Block Format in `$HOME/.config/epic-proton/user_settings.py`
//! ```text
//! # >>> flat-to-3d epic:AlanWake2 >>>
//! import os as _f3d_os
//! import sys as _f3d_sys
//! if any(_f3d_os.path.basename(a.replace('\\', '/')).lower() == 'alanwake2.exe' for a in _f3d_sys.argv):
//!     user_settings['STEAM_COMPAT_LAUNCHER_SERVICE'] = 'proton'
//! # <<< flat-to-3d epic:AlanWake2 <<<
//! ```
//!
//! # Reference-Counted Shared Origin Backup Design
//! Because multiple Epic titles (`epic:AppA`, `epic:AppB`, ...) share the single
//! `user_settings.py` file, storing a point-in-time snapshot per game would corrupt `AppB` if
//! `AppA` were undone later. Instead, every Epic game's change [`Journal`]
//! (`<data_dir>/undo/epic-<app_name>.txt`) records the **shared pre-3D origin** of
//! `user_settings.py`:
//! - **Pre-existing file**: The first enabled Epic game saves the untouched bytes once to
//!   `<data_dir>/undo/user_settings.py.flat3d-epic.bak` and records a
//!   [`JournalEntry::ReplacedFile`] pointing to that shared backup.
//! - **Newly created file**: If `user_settings.py` did not exist, the first game initializes it from
//!   [`CREATED_TEXT`] and records [`JournalEntry::CreatedDir`] for any newly made parent folders
//!   (`~/.config/epic-proton`) followed by [`JournalEntry::CreatedFile`] for `user_settings.py`.
//! - **Subsequent peer games ([`peer_records`])**: Copy that exact origin metadata from an
//!   existing peer journal so every active Epic journal agrees on how `user_settings.py` began.
//! - **Selective vs. Final Undo ([`undo`] & [`put_back_original`])**:
//!   - While other `flat-to-3d` blocks remain in `user_settings.py`, [`undo`] splices out *only*
//!     `epic:<app_name>`'s block and deletes `epic-<app_name>.txt`, keeping the shared backup and
//!     directories alive for remaining peers.
//!   - When the **last** `flat-to-3d` block is removed and no peer journals remain,
//!     [`put_back_original`] checks whether the remaining bytes equal the original pre-3D file
//!     (accounting for the trailing `\n` added if the original lacked one): if unedited outside our
//!     blocks, it restores the exact original bytes (or unlinks the [`CREATED_TEXT`] file and prunes
//!     empty created directories) and deletes the shared `.bak`; if the user manually edited
//!     `user_settings.py` outside our blocks in the meantime, those user edits are preserved!

use crate::api::{ApiError, UndoResult};
use crate::injectors::RouteEnv;
use crate::paths::EnginePaths;
use crate::recipes::StoreKey;
use crate::undo::{Journal, JournalEntry};
use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Common prefix opening every `flat-to-3d` per-app block marker line in `user_settings.py`.
const BEGIN_PREFIX: &str = "# >>> flat-to-3d epic:";

/// Common suffix closing every `flat-to-3d` begin marker line after the `<app_name>` token.
const BEGIN_SUFFIX: &str = " >>>";

/// Minimal valid Python skeleton written when `user_settings.py` did not exist prior to enabling 3D.
pub const CREATED_TEXT: &str = "# Written by flat-to-3d.\nuser_settings = {}\n";

/// Environment variable whose `:`-separated container mount paths must be appended to existing
/// `user_settings` / `os.environ` values at launch time rather than overwriting them.
const FS_RW: &str = "PRESSURE_VESSEL_FILESYSTEMS_RW";

/// Return `$HOME/.config/epic-proton/user_settings.py` where the Epic launcher's Proton reads
/// user configuration overrides.
pub fn user_settings_path(home: &Path) -> PathBuf {
    home.join(".config/epic-proton/user_settings.py")
}

/// Return `<data_dir>/undo/user_settings.py.flat3d-epic.bak`, the single shared backup holding the
/// pre-3D bytes of `user_settings.py` referenced by every active Epic `user_settings.py` journal.
pub fn shared_backup_path(data: &Path) -> PathBuf {
    data.join("undo").join("user_settings.py.flat3d-epic.bak")
}

/// Format the opening comment delimiter `# >>> flat-to-3d epic:<app_name> >>>`.
pub fn begin_marker(app_name: &str) -> String {
    format!("{BEGIN_PREFIX}{app_name}{BEGIN_SUFFIX}")
}

/// Format the closing comment delimiter `# <<< flat-to-3d epic:{app_name} <<<`.
pub fn end_marker(app_name: &str) -> String {
    format!("# <<< flat-to-3d epic:{app_name} <<<")
}

/// Outcome reported by [`apply`] after inspecting and updating `user_settings.py`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    /// A new block was appended or an outdated block for `app_name` was replaced in place.
    Added,
    /// An identical block for `app_name` is already present in `user_settings.py` and backed by a
    /// valid change journal for `epic:<app_name>`.
    AlreadyThere,
}

/// Validate that `app_name` is non-empty and consists strictly of `[A-Za-z0-9_-]`.
///
/// Prevents marker injection (`>>>`), path traversal in `epic-<app_name>.txt`, and malformed
/// `StoreKey::Epic` identifiers; returns `ApiError` (`"refused"`) otherwise.
pub fn check_app_name(app_name: &str) -> Result<(), ApiError> {
    let ok = !app_name.is_empty()
        && app_name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    if ok {
        Ok(())
    } else {
        Err(ApiError::new(
            "refused",
            &format!("bad Epic app name: {app_name:?}"),
        ))
    }
}

/// Validate that `exe` is a plain executable filename (not starting with `.`, containing only ASCII
/// alphanumerics, `.`, `_`, `-`, or `' '`).
///
/// Rejects path separators, quotes, backslashes, and control characters so `exe` can never escape
/// basename matching or inject arbitrary Python syntax into `user_settings.py`.
pub fn check_exe(exe: &str) -> Result<(), ApiError> {
    let plain = !exe.is_empty()
        && !exe.starts_with('.')
        && exe
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' '));
    if plain {
        Ok(())
    } else {
        Err(ApiError::new(
            "refused",
            &format!("bad Epic game exe name: {exe:?}"),
        ))
    }
}

/// Build the complete 3D [`RouteEnv`] for an Epic launch by delegating to
/// [`crate::wrapper::exec_spec_with`] with [`crate::wrapper::Plan::ThreeD`], guaranteeing that Epic
/// `user_settings.py` blocks and Steam `flat3d-run` launches derive identical baseline Proton flags.
pub fn three_d_env(route_id: &str, injector: &RouteEnv) -> RouteEnv {
    let spec = crate::wrapper::exec_spec_with(
        &crate::wrapper::Plan::ThreeD {
            route: route_id.to_string(),
        },
        &[],
        injector,
    );
    RouteEnv {
        env: spec.env,
        unset: spec.unset,
    }
}

/// Quote `value` as a single-quoted Python string literal with `\` and `'` escaped.
fn py_str(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// Render the complete `# >>> ... >>>` / `# <<< ... <<<` marked Python block for `(app_name, exe, env)`.
///
/// Imports `os` and `sys` under private `_f3d_*` aliases so user namespace symbols in
/// `user_settings.py` are not polluted, guards mutations behind a case-insensitive `sys.argv`
/// basename match on `exe`, merges `PRESSURE_VESSEL_FILESYSTEMS_RW` entries without duplicates, and
/// emits `    pass` when `env.env` is empty so the `if` body stays syntactically valid Python.
pub fn block(app_name: &str, exe: &str, env: &RouteEnv) -> String {
    let mut text = format!("{}\n", begin_marker(app_name));
    text.push_str("import os as _f3d_os\nimport sys as _f3d_sys\n");
    text.push_str(&format!(
        "if any(_f3d_os.path.basename(a.replace('\\\\', '/')).lower() == {} for a in _f3d_sys.argv):\n",
        py_str(&exe.to_lowercase())
    ));
    for (key, value) in &env.env {
        if key == FS_RW {
            text.push_str(&format!(
                "    _f3d_rw = user_settings.get({k}) or _f3d_os.environ.get({k}, '')\n",
                k = py_str(key)
            ));
            text.push_str(&format!(
                "    for _f3d_dir in {}.split(':'):\n",
                py_str(value)
            ));
            text.push_str("        if _f3d_dir and _f3d_dir not in _f3d_rw.split(':'):\n");
            text.push_str(
                "            _f3d_rw = _f3d_rw + ':' + _f3d_dir if _f3d_rw else _f3d_dir\n",
            );
            text.push_str(&format!("    user_settings[{}] = _f3d_rw\n", py_str(key)));
        } else {
            text.push_str(&format!(
                "    user_settings[{}] = {}\n",
                py_str(key),
                py_str(value)
            ));
        }
    }
    if env.env.is_empty() {
        text.push_str("    pass\n");
    }
    text.push_str(&format!("{}\n", end_marker(app_name)));
    text
}

/// Construct an [`io::ErrorKind::InvalidData`] error prefixed with `path`.
fn invalid(path: &Path, message: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{}: {message}", path.display()),
    )
}

/// Strip trailing `\n` and `\r` characters from a line slice for exact marker comparison across LF
/// and CRLF files.
fn line_text(line: &str) -> &str {
    line.trim_end_matches(['\n', '\r'])
}

/// Locate the exact byte range `start..end` of `app_name`'s marked block in `text` (including both
/// marker lines and the closing line's trailing newline).
///
/// Rejects corrupted marker structures—duplicate begin markers or an unclosed begin marker—with
/// [`io::ErrorKind::InvalidData`] so [`splice`] and [`remove_block`] never slice across unrelated
/// user Python code.
fn block_span(path: &Path, text: &str, app_name: &str) -> io::Result<Option<Range<usize>>> {
    let (begin, end) = (begin_marker(app_name), end_marker(app_name));
    let mut found = None;
    let mut start = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let here = offset;
        offset += line.len();
        let bare = line_text(line);
        match start {
            None if bare == begin => {
                if found.is_some() {
                    return Err(invalid(path, "our begin marker appears more than once"));
                }
                start = Some(here);
            }
            Some(_) if bare == begin => {
                return Err(invalid(path, "our begin marker appears more than once"));
            }
            Some(s) if bare == end => {
                found = Some(s..offset);
                start = None;
            }
            _ => {}
        }
    }
    if start.is_some() {
        return Err(invalid(path, "our begin marker has no end marker"));
    }
    Ok(found)
}

/// Extract the `app_name` of every `# >>> flat-to-3d epic:<app_name> >>>` marker in `text`, in
/// order of appearance.
pub fn block_names(text: &str) -> Vec<String> {
    text.split_inclusive('\n')
        .filter_map(|line| {
            line_text(line)
                .strip_prefix(BEGIN_PREFIX)?
                .strip_suffix(BEGIN_SUFFIX)
                .map(str::to_string)
        })
        .collect()
}

/// Replace `app_name`'s marked block in `original` in place with `new_block`, or append `new_block`
/// at EOF (inserting a separating `\n` first if `original` is non-empty and lacks a final newline).
/// Every byte outside `app_name`'s block is preserved verbatim.
pub fn splice(path: &Path, original: &str, app_name: &str, new_block: &str) -> io::Result<String> {
    match block_span(path, original, app_name)? {
        Some(span) => Ok(format!(
            "{}{new_block}{}",
            &original[..span.start],
            &original[span.end..]
        )),
        None => {
            let mut text = original.to_string();
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(new_block);
            Ok(text)
        }
    }
}

/// Return `text` with `app_name`'s marked block excised, keeping every byte before and after the
/// block verbatim (or returning `text` unchanged if no block for `app_name` is present).
pub fn remove_block(path: &Path, text: &str, app_name: &str) -> io::Result<String> {
    Ok(match block_span(path, text, app_name)? {
        Some(span) => format!("{}{}", &text[..span.start], &text[span.end..]),
        None => text.to_string(),
    })
}

/// Convert an [`io::Error`] into a `"command-failed"` [`ApiError`].
fn io_error(error: io::Error) -> ApiError {
    ApiError::new("command-failed", &error.to_string())
}

/// Read `file` as raw bytes and validated UTF-8 text, returning `Ok(None)` when `file` does not
/// exist or `Err` (`"command-failed"`) on I/O failure or non-UTF-8 contents.
fn read_file(file: &Path) -> Result<Option<(Vec<u8>, String)>, ApiError> {
    match fs::read(file) {
        Ok(bytes) => {
            let text = String::from_utf8(bytes.clone())
                .map_err(|_| io_error(invalid(file, "not UTF-8 text")))?;
            Ok(Some((bytes, text)))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_error(e)),
    }
}

/// Check whether `journal` tracks `user_settings.py` (`file` appears in a `ReplacedFile` or
/// `CreatedFile` entry), distinguishing it from journals for other Epic mechanisms.
fn is_ours(journal: &Journal, file: &Path) -> bool {
    journal.entries.iter().any(|entry| match entry {
        JournalEntry::ReplacedFile { path, .. } => path == file,
        JournalEntry::CreatedFile(path) => path == file,
        _ => false,
    })
}

/// Load every other Epic game's `epic-*.txt` change journal that also manages `user_settings.py`
/// (`file`), excluding `except`, sorted by `app_name`.
///
/// Used both during [`apply`] (to inherit shared origin metadata when another Epic game already
/// initialized or backed up `user_settings.py`) and during [`undo`] (to verify no peer journals
/// still reference the shared backup or created folders before cleaning them up).
fn peer_records(
    paths: &EnginePaths,
    file: &Path,
    except: &str,
) -> Result<Vec<(String, Journal)>, ApiError> {
    let dir = paths.data.join("undo");
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_error(e)),
    };
    let mut peers = Vec::new();
    for entry in entries {
        let path = entry.map_err(io_error)?.path();
        let Some(app) = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix("epic-"))
            .and_then(|name| name.strip_suffix(".txt"))
            .map(str::to_string)
        else {
            continue;
        };
        let key = StoreKey::Epic(app.clone());
        if app == except || crate::undo::record_path_keyed(&paths.data, &key) != path {
            continue;
        }
        let journal = crate::undo::read_journal_keyed(&paths.data, &key)?;
        if journal.key == key && is_ours(&journal, file) {
            peers.push((app, journal));
        }
    }
    peers.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(peers)
}

/// Write our marked 3D environment block for `epic:<app_name>` into `user_settings.py` and persist
/// its reference-counted change [`Journal`].
///
/// - Validates `app_name`, `exe`, and ensures `env.unset` is empty (Proton's `user_settings` dict
///   can only set variables, not unset inherited ones).
/// - If `epic-<app_name>.txt` already exists for `user_settings.py`, either returns
///   [`Applied::AlreadyThere`] when the on-disk block matches byte-for-byte or atomically splices
///   the updated block in place.
/// - Refuses (`"refused"`) orphan blocks that lack a change journal so unrecorded states are never
///   silently adopted.
/// - Records the shared origin (inheriting from [`peer_records`], writing
///   [`shared_backup_path`], or recording `CreatedDir` + `CreatedFile`), saves `epic-<app_name>.txt`
///   *before* mutating `user_settings.py`, and rolls back new backups/folders/journals on failure.
pub fn apply(
    paths: &EnginePaths,
    app_name: &str,
    exe: &str,
    env: &RouteEnv,
) -> Result<Applied, ApiError> {
    check_app_name(app_name)?;
    check_exe(exe)?;
    if !env.unset.is_empty() {
        return Err(ApiError::new(
            "not-built",
            "this route unsets variables, which user_settings.py cannot do (WP-31)",
        ));
    }
    let file = user_settings_path(&paths.home);
    let existing = read_file(&file)?;
    let base = match &existing {
        Some((_, text)) => text.clone(),
        None => CREATED_TEXT.to_string(),
    };
    let new_block = block(app_name, exe, env);
    let span = block_span(&file, &base, app_name).map_err(io_error)?;
    let key = StoreKey::Epic(app_name.to_string());
    let record_path = crate::undo::record_path_keyed(&paths.data, &key);

    if record_path.exists() {
        let own = crate::undo::read_journal_keyed(&paths.data, &key)?;
        if !is_ours(&own, &file) {
            return Err(ApiError::new(
                "refused",
                &format!(
                    "a change journal for epic:{app_name} already exists for another change; \
                     undo it first"
                ),
            ));
        }
        if existing.is_some() && span.as_ref().is_some_and(|s| base[s.clone()] == new_block) {
            return Ok(Applied::AlreadyThere);
        }
        let updated = splice(&file, &base, app_name, &new_block).map_err(io_error)?;
        crate::fsx::write_atomic(&file, updated.as_bytes()).map_err(io_error)?;
        return Ok(Applied::Added);
    }

    if span.is_some() {
        return Err(ApiError::new(
            "refused",
            &format!(
                "{} already holds a flat-to-3d block for epic:{app_name} with no change journal; \
                 delete the lines from `{}` to `{}`, then turn 3D on again",
                file.display(),
                begin_marker(app_name),
                end_marker(app_name)
            ),
        ));
    }
    let peers = peer_records(paths, &file, app_name)?;
    let others = block_names(&base);
    let mut journal = Journal::epic(app_name);
    let mut backup_made = None;
    if let Some((_, peer)) = peers.first() {
        if existing.is_none() {
            return Err(ApiError::new(
                "refused",
                &format!(
                    "{} is gone but change journals for it remain (epic:{}); undo those first",
                    file.display(),
                    peers
                        .iter()
                        .map(|(app, _)| app.as_str())
                        .collect::<Vec<_>>()
                        .join(", epic:")
                ),
            ));
        }
        // Every journal for the file names the same origin; copy it in chronological order.
        journal.entries = peer
            .entries
            .iter()
            .filter(|entry| match entry {
                JournalEntry::ReplacedFile { path, .. } => path == &file,
                JournalEntry::CreatedFile(path) => path == &file,
                JournalEntry::CreatedDir(_) => true,
                _ => false,
            })
            .cloned()
            .collect();
    } else if !others.is_empty() {
        return Err(ApiError::new(
            "refused",
            &format!(
                "{} holds flat-to-3d blocks with no change journal (epic:{}); delete them first",
                file.display(),
                others.join(", epic:")
            ),
        ));
    } else {
        match &existing {
            Some((bytes, _)) => {
                let backup = shared_backup_path(&paths.data);
                crate::fsx::write_atomic(&backup, bytes).map_err(io_error)?;
                journal.record_replaced_file(file.clone(), backup.clone());
                backup_made = Some(backup);
            }
            None => {
                if let Some(parent) = file.parent() {
                    journal.create_dir_all(parent).map_err(io_error)?;
                }
                journal.record_created_file(file.clone());
            }
        }
    }
    // Rollback removes only what this call made; copied peer folders are not ours to remove.
    let rollback = |journal: &Journal| {
        if let Some(backup) = &backup_made {
            let _ = fs::remove_file(backup);
        }
        if peers.is_empty() {
            crate::undo::remove_created_dirs(journal);
        }
    };
    if let Err(e) = crate::undo::save_record_keyed(&paths.data, &key, &journal) {
        rollback(&journal);
        return Err(e);
    }
    let updated = splice(&file, &base, app_name, &new_block).map_err(io_error)?;
    if let Err(e) = crate::fsx::write_atomic(&file, updated.as_bytes()) {
        let _ = fs::remove_file(&record_path);
        rollback(&journal);
        return Err(io_error(e));
    }
    Ok(Applied::Added)
}

/// Undo an Epic game's change from its change [`Journal`]. For a `user_settings.py` journal only
/// this game's block is removed; when it was the last of our blocks, the file goes back to its
/// original bytes, or is deleted with the folders we made. A journal for another change (an
/// external launcher config) is undone the usual way via [`crate::undo::undo_game_keyed`].
pub fn undo(paths: &EnginePaths, app_name: &str) -> Result<UndoResult, ApiError> {
    check_app_name(app_name)?;
    let key = StoreKey::Epic(app_name.to_string());
    let journal = crate::undo::read_journal_keyed(&paths.data, &key)?;
    let file = user_settings_path(&paths.home);
    if !is_ours(&journal, &file) {
        return crate::undo::undo_game_keyed(&paths.data, &key);
    }
    let peers = peer_records(paths, &file, app_name)?;
    let mut restored = Vec::new();
    let mut last = true;
    match read_file(&file)? {
        None => restored.push(format!("already gone {}", file.display())),
        Some((_, text)) => {
            let left = remove_block(&file, &text, app_name).map_err(io_error)?;
            if left == text {
                restored.push(format!(
                    "already gone: the epic:{app_name} block in {}",
                    file.display()
                ));
            }
            if block_names(&left).is_empty() {
                restored.extend(put_back_original(&file, &journal, &left)?);
            } else {
                last = false;
                if left != text {
                    crate::fsx::write_atomic(&file, left.as_bytes()).map_err(io_error)?;
                    restored.push(format!(
                        "removed the epic:{app_name} block from {}",
                        file.display()
                    ));
                }
            }
        }
    }
    if last && peers.is_empty() {
        if !file.exists() {
            restored.extend(crate::undo::remove_created_dirs_reported(&journal).map_err(io_error)?);
        }
        for entry in &journal.entries {
            if let JournalEntry::ReplacedFile { path, backup } = entry {
                if path == &file {
                    match fs::remove_file(backup) {
                        Ok(()) => {}
                        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                        Err(e) => return Err(io_error(e)),
                    }
                }
            }
        }
    }
    let record_path = crate::undo::record_path_keyed(&paths.data, &key);
    fs::remove_file(&record_path).map_err(io_error)?;
    if let Some(undo_dir) = record_path.parent() {
        let _ = fs::remove_dir(undo_dir);
    }
    let changes = restored
        .iter()
        .filter(|l| !l.starts_with("kept ") && !l.starts_with("already "))
        .count();
    Ok(UndoResult {
        appid: 0,
        restored,
        summary: format!("{changes} change(s) put back for epic:{app_name}"),
    })
}

/// Finalize `user_settings.py` once the last `flat-to-3d` block has been stripped (`left`).
///
/// - If `user_settings.py` pre-existed (`JournalEntry::ReplacedFile`) and `left` equals the shared
///   backup bytes (or equals the backup bytes plus the single `\n` [`splice`] added when the
///   original lacked a final newline), atomically restores the exact original backup bytes.
/// - If `user_settings.py` was created by us and `left` equals [`CREATED_TEXT`], deletes `file`.
/// - Otherwise (the user edited `user_settings.py` outside our blocks after 3D was enabled),
///   atomically writes `left` so our block is gone while every user edit survives.
fn put_back_original(file: &Path, journal: &Journal, left: &str) -> Result<Vec<String>, ApiError> {
    let mut restored = Vec::new();
    let backup = journal.entries.iter().find_map(|entry| match entry {
        JournalEntry::ReplacedFile { path, backup } if path == file => Some(backup),
        _ => None,
    });
    if let Some(backup) = backup {
        let original = match fs::read(backup) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(io_error(e)),
        };
        // Our first block was appended after a newline we added when the file lacked one.
        let unedited = original.as_ref().filter(|original| {
            let mut joined = original.to_vec();
            joined.push(b'\n');
            left.as_bytes() == original.as_slice()
                || (!original.is_empty()
                    && !original.ends_with(b"\n")
                    && left.as_bytes() == joined.as_slice())
        });
        match unedited {
            Some(original) => {
                crate::fsx::write_atomic(file, original).map_err(io_error)?;
                restored.push(format!(
                    "restored {} from {}",
                    file.display(),
                    backup.display()
                ));
            }
            None => {
                crate::fsx::write_atomic(file, left.as_bytes()).map_err(io_error)?;
                restored.push(format!(
                    "removed our last block from {}; kept the rest (edited since 3D was turned on)",
                    file.display()
                ));
            }
        }
    } else if left == CREATED_TEXT {
        match fs::remove_file(file) {
            Ok(()) => restored.push(format!("removed {}", file.display())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                restored.push(format!("already gone {}", file.display()))
            }
            Err(e) => return Err(io_error(e)),
        }
    } else {
        crate::fsx::write_atomic(file, left.as_bytes()).map_err(io_error)?;
        restored.push(format!(
            "removed our last block from {}; kept the rest (edited since 3D was turned on)",
            file.display()
        ));
    }
    Ok(restored)
}
