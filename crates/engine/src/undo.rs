//! Durable undo journaling (`flat3d-undo 1`) and reversible flat restoration (`undo`).
//!
//! # Architectural Purpose
//! Every stereo route that writes DLLs, profiles, markers, or JSON/Python settings into a user's
//! game installation or Proton prefix records an [`UndoRecord`] persisted under `<data_dir>/undo/`.
//! That journal guarantees that turning 3D off or running `flat3d-inject undo <target>` restores the
//! game folder and prefix to its exact pre-injection flat state—even across reboots, recipe updates,
//! or interrupted sessions.
//!
//! # On-Disk `flat3d-undo 1` Journal Format
//! - **Steam records**: `<data_dir>/undo/<appid>.txt` (identified by `appid\t<u32>`).
//! - **Epic records**: `<data_dir>/undo/epic-<app_name>.txt` (identified by `store-key\tepic:<name>`).
//!
//! Every field value is escaped via [`escape`] (`\\`, `\n`, `\t`) so arbitrary POSIX/Windows paths
//! and launch option strings occupy exactly one tab-delimited line:
//! ```text
//! flat3d-undo 1
//! appid\t2651280
//! launch-options\t-novid %command%
//! created\t/path/to/game/.flat3d-applied
//! created\t/path/to/game/d3d11.dll
//! replaced\t/path/to/game/d3dx.ini\t/path/to/game/d3dx.ini.flat3d-backup
//! created-dir\t/path/to/compatdata/2651280/pfx/.../UnrealVRMod
//! created-dir\t/path/to/compatdata/2651280/pfx/.../UnrealVRMod/Game-Win64-Shipping
//! ```
//!
//! # Step-by-Step Restoration Lifecycle ([`undo_actions`] & [`undo_game_keyed`])
//! 1. **Single-Recovery-Point Protection ([`save_record_keyed`])**: Refuses (`refused`) to overwrite
//!    an existing undo record so a second injection can never replace the true flat baseline with an
//!    already-injected backup.
//! 2. **Reverse File Removal (`UndoAction::RemoveFile`)**: Iterates `record.created` in **reverse**
//!    creation order, deleting every file we added. Missing files (`ErrorKind::NotFound`) are
//!    treated as idempotent success (`"already gone ..."`).
//! 3. **Reverse Backup Restoration (`UndoAction::RestoreFile`)**: Iterates `record.replaced` in
//!    **reverse** order, copying `backup` back over `path` before unlinking `backup` (copy-then-unlink
//!    ensures `backup` survives if copying fails mid-way so a retry can finish the restore).
//! 4. **Deepest-First Empty Directory Pruning (`UndoAction::RemoveDir`)**: Sorts `record.created_dirs`
//!    by path component depth descending (breaking ties in reverse creation order via
//!    [`deepest_first`]) and calls `fs::remove_dir` on each. Non-empty directories (e.g., where the
//!    game or UEVR later wrote user logs or saves) are preserved safely (`"kept <dir> (not empty)"`
//!    and excluded from the numeric mutation count).
//! 5. **Commit-Last Record Deletion**: The `<data_dir>/undo/*.txt` file is unlinked **only after**
//!    every file and directory step succeeds, making `undo` crash-safe and retryable.
//! 6. **Launch Option Separation**: Although [`undo_actions`] ends with
//!    [`UndoAction::SetLaunchOptions`], [`undo_game_keyed`] intentionally leaves Steam
//!    `localconfig.vdf` launch option edits to the Decky plugin / `launch remove` workflow so only
//!    the `flat3d-run` token is stripped without clobbering user flags added after 3D setup.

use crate::api::{ApiError, UndoResult};
use crate::recipes::StoreKey;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Pairing of an original game/prefix file overwritten by an injector and its saved flat backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replaced {
    /// Destination path in the game folder or Proton prefix that the injector overwrote or moved.
    pub path: PathBuf,
    /// Sibling or shared backup path holding the exact pre-injection bytes of `path`.
    pub backup: PathBuf,
}

/// Complete, serializable journal of filesystem mutations performed when staging a game for 3D,
/// persisted at `<data_dir>/undo/<appid>.txt` (Steam) or `<data_dir>/undo/epic-<app_name>.txt` (Epic).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoRecord {
    /// Steam application ID (`> 0` for Steam titles, or `0` when representing an Epic title whose
    /// `epic:<app_name>` identifier is carried in `launch_options_before`).
    pub appid: u32,
    /// Original Steam launch options captured prior to injection (or `"epic:<app_name>"` for Epic
    /// store records).
    pub launch_options_before: String,
    /// Regular files newly created by the injector, in chronological creation order.
    pub created: Vec<PathBuf>,
    /// Pre-existing files backed up and replaced by the injector, in chronological order.
    pub replaced: Vec<Replaced>,
    /// Directory levels newly created during staging, recorded shallowest-first (owner ruling
    /// 2026-11-12, DECISIONS ruling 54) and pruned deepest-first when empty upon undo.
    pub created_dirs: Vec<PathBuf>,
}

/// One discrete, ordered step in the reversal plan computed by [`undo_actions`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoAction {
    /// Delete a file that was newly created during route staging.
    RemoveFile(PathBuf),
    /// Restore an overwritten or moved file from its `backup` copy and remove `backup`.
    RestoreFile {
        /// Path holding the saved pre-injection file bytes.
        backup: PathBuf,
        /// Target path to restore.
        path: PathBuf,
    },
    /// Remove a directory created during staging, succeeding silently if already gone or non-empty.
    RemoveDir(PathBuf),
    /// Advisory marker carrying the pre-injection `launch_options_before` string for callers that
    /// also manage launcher options.
    SetLaunchOptions(String),
}

/// Order `dirs` deepest-first by path component count so child folders are removed before their
/// parents; ties at equal depth are broken in reverse recording order (last-created first).
fn deepest_first(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = dirs.iter().rev().cloned().collect();
    out.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    out
}

/// Create `dir` and any missing parents, like `fs::create_dir_all`, and record in
/// `record.created_dirs` each level this call made, shallowest first. A level counts as made
/// when it did not exist before the call and is a folder after it, even if the call failed
/// part way, so a rollback or undo still finds it.
pub fn create_dir_all_recorded(dir: &Path, record: &mut UndoRecord) -> io::Result<()> {
    let missing: Vec<PathBuf> = dir
        .ancestors()
        .take_while(|a| !a.as_os_str().is_empty() && fs::symlink_metadata(a).is_err())
        .map(Path::to_path_buf)
        .collect();
    let result = fs::create_dir_all(dir);
    for level in missing.into_iter().rev() {
        if level.is_dir() {
            record.created_dirs.push(level);
        }
    }
    result
}

/// Remove the folders an apply made, deepest first, leaving any that are not empty. For an
/// injector's own rollback, where errors are ignored.
pub(crate) fn remove_created_dirs(record: &UndoRecord) {
    for dir in deepest_first(&record.created_dirs) {
        let _ = fs::remove_dir(dir);
    }
}

/// Remove the folders an apply made, deepest first, keeping any that are not empty; one
/// `restored` line per folder removed or kept.
pub(crate) fn remove_created_dirs_reported(record: &UndoRecord) -> io::Result<Vec<String>> {
    deepest_first(&record.created_dirs)
        .into_iter()
        .map(|dir| remove_dir_step(&dir))
        .collect()
}

/// Attempt `fs::remove_dir(dir)` for one recorded directory, translating `Ok`, `NotFound`, and
/// `DirectoryNotEmpty` into human-readable `UndoResult::restored` audit lines while propagating
/// genuine permission or I/O failures.
fn remove_dir_step(dir: &Path) -> Result<String, io::Error> {
    match fs::remove_dir(dir) {
        Ok(()) => Ok(format!("removed folder {}", dir.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            Ok(format!("already gone {}", dir.display()))
        }
        Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => {
            Ok(format!("kept {} (not empty)", dir.display()))
        }
        Err(e) => Err(e),
    }
}

/// Compute the deterministic sequence of [`UndoAction`]s required to revert `record` without
/// performing any filesystem I/O:
/// 1. `RemoveFile` for `record.created` in reverse order,
/// 2. `RestoreFile` for `record.replaced` in reverse order,
/// 3. `RemoveDir` for `record.created_dirs` ordered [`deepest_first`],
/// 4. `SetLaunchOptions` carrying `record.launch_options_before`.
pub fn undo_actions(record: &UndoRecord) -> Vec<UndoAction> {
    let mut actions = Vec::with_capacity(
        record.created.len() + record.replaced.len() + record.created_dirs.len() + 1,
    );
    actions.extend(
        record
            .created
            .iter()
            .rev()
            .cloned()
            .map(UndoAction::RemoveFile),
    );
    actions.extend(
        record
            .replaced
            .iter()
            .rev()
            .map(|replaced| UndoAction::RestoreFile {
                backup: replaced.backup.clone(),
                path: replaced.path.clone(),
            }),
    );
    actions.extend(
        deepest_first(&record.created_dirs)
            .into_iter()
            .map(UndoAction::RemoveDir),
    );
    actions.push(UndoAction::SetLaunchOptions(
        record.launch_options_before.clone(),
    ));
    actions
}

/// Escape `\`, `\n`, and `\t` as `\\`, `\n`, and `\t` so arbitrary string fields serialize cleanly
/// inside tab-separated, newline-delimited journal files (`flat3d-undo 1`, `flat3d-env 1`,
/// `flat3d-ini-patch 1`).
pub(crate) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

/// Reverse [`escape`]: `\n` and `\t` decode to newline and tab, and `\<other>` decodes to `<other>`.
pub(crate) fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(match next {
                    'n' => '\n',
                    't' => '\t',
                    other => other,
                });
            }
        } else {
            out.push(c);
        }
    }
    out
}

impl UndoRecord {
    /// The store key for this record: `StoreKey::Steam(appid)` when `appid != 0`, or
    /// `StoreKey::Epic(app_name)` when the record carries an epic key (its `store-key` line is
    /// kept in `launch_options_before` as `epic:<app name>`). Never guessed from file names.
    pub fn key(&self) -> StoreKey {
        if self.appid != 0 {
            StoreKey::Steam(self.appid)
        } else if let Some(name) = self.launch_options_before.strip_prefix("epic:") {
            StoreKey::Epic(name.to_string())
        } else {
            StoreKey::Steam(self.appid)
        }
    }

    /// Serialize this [`UndoRecord`] into the `flat3d-undo 1` tab-escaped wire format.
    pub fn to_text(&self) -> String {
        let mut text = String::new();
        text.push_str("flat3d-undo 1\n");
        let key = self.key();
        match &key {
            StoreKey::Epic(name) => {
                text.push_str(&format!("store-key\tepic:{name}\n"));
            }
            StoreKey::Steam(appid) => {
                text.push_str(&format!("appid\t{appid}\n"));
            }
        }
        text.push_str(&format!(
            "launch-options\t{}\n",
            escape(&self.launch_options_before)
        ));
        for path in &self.created {
            text.push_str(&format!("created\t{}\n", escape(&path.to_string_lossy())));
        }
        for r in &self.replaced {
            text.push_str(&format!(
                "replaced\t{}\t{}\n",
                escape(&r.path.to_string_lossy()),
                escape(&r.backup.to_string_lossy())
            ));
        }
        for dir in &self.created_dirs {
            text.push_str(&format!(
                "created-dir\t{}\n",
                escape(&dir.to_string_lossy())
            ));
        }
        text
    }

    /// Parse a `flat3d-undo 1` text payload back into an [`UndoRecord`], validating the version
    /// header, store key / `appid`, mandatory `launch-options` field, and every action tag.
    pub fn from_text(text: &str) -> Result<UndoRecord, String> {
        let mut lines = text.split('\n');
        if lines.next() != Some("flat3d-undo 1") {
            return Err("not an undo record".to_string());
        }

        let mut appid = None;
        let mut store_key = None;
        let mut launch_options = None;
        let mut created = Vec::new();
        let mut replaced = Vec::new();
        let mut created_dirs = Vec::new();
        for line in lines {
            if line.is_empty() {
                continue;
            }
            let mut fields = line.split('\t');
            let word = fields.next().unwrap_or("");
            match word {
                "store-key" => {
                    let val = fields.next().unwrap_or("");
                    let parsed: StoreKey = val.parse().map_err(|_| "bad store key".to_string())?;
                    store_key = Some(parsed);
                }
                "appid" => {
                    let value = fields.next().unwrap_or("");
                    appid = Some(value.parse::<u32>().map_err(|_| "bad appid".to_string())?);
                }
                "launch-options" => {
                    launch_options = Some(unescape(fields.next().unwrap_or("")));
                }
                "created" => {
                    created.push(PathBuf::from(unescape(fields.next().unwrap_or(""))));
                }
                "replaced" => {
                    let (Some(path), Some(backup)) = (fields.next(), fields.next()) else {
                        return Err("bad replaced line".to_string());
                    };
                    replaced.push(Replaced {
                        path: PathBuf::from(unescape(path)),
                        backup: PathBuf::from(unescape(backup)),
                    });
                }
                "created-dir" => {
                    created_dirs.push(PathBuf::from(unescape(fields.next().unwrap_or(""))));
                }
                other => return Err(format!("unknown line: {}", other)),
            }
        }

        let (appid, launch_options_before) = match (appid, store_key) {
            (Some(id), _) => (id, launch_options),
            (None, Some(StoreKey::Steam(id))) => (id, launch_options),
            (None, Some(StoreKey::Epic(name))) => {
                let opts = match launch_options {
                    Some(ref o) if o.starts_with("epic:") => o.clone(),
                    _ => format!("epic:{name}"),
                };
                (0, Some(opts))
            }
            (None, None) => return Err("missing appid".to_string()),
        };
        let launch_options =
            launch_options_before.ok_or_else(|| "missing launch-options".to_string())?;

        Ok(UndoRecord {
            appid,
            launch_options_before: launch_options,
            created,
            replaced,
            created_dirs,
        })
    }
}

/// Where one game's undo record lives for the given store key:
/// Steam records live at `<data_dir>/undo/<appid>.txt`;
/// Epic records live at `<data_dir>/undo/epic-<app_name>.txt`.
pub fn record_path_keyed(data_dir: &Path, key: &StoreKey) -> PathBuf {
    match key {
        StoreKey::Steam(appid) => data_dir.join("undo").join(format!("{appid}.txt")),
        StoreKey::Epic(app_name) => data_dir.join("undo").join(format!("epic-{app_name}.txt")),
    }
}

/// Where one Steam game's undo record lives: `<data_dir>/undo/<appid>.txt`.
pub fn record_path(data_dir: &Path, appid: u32) -> PathBuf {
    record_path_keyed(data_dir, &StoreKey::Steam(appid))
}

/// The engine's data directory: `$XDG_DATA_HOME/flat3d`, or `~/.local/share/flat3d` when
/// `XDG_DATA_HOME` is unset or empty.
pub fn data_dir(xdg_data_home: Option<&str>, home: &str) -> PathBuf {
    match xdg_data_home.filter(|s| !s.is_empty()) {
        Some(xdg) => PathBuf::from(xdg).join("flat3d"),
        None => PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("flat3d"),
    }
}

/// Build a structured `"io"` [`ApiError`] formatted as `"<what> <path>: <error>"`.
fn io_error(what: &str, path: &Path, e: &io::Error) -> ApiError {
    ApiError::new("io", &format!("{} {}: {}", what, path.display(), e))
}

/// Render a [`StoreKey`] as its CLI-facing target argument (`"<appid>"` or `"epic:<app_name>"`).
fn key_label(key: &StoreKey) -> String {
    match key {
        StoreKey::Steam(appid) => appid.to_string(),
        StoreKey::Epic(name) => format!("epic:{name}"),
    }
}

/// Persist an undo record atomically for the given store key, refusing (`refused`) to overwrite an
/// existing recovery point so the original flat baseline can never be lost.
pub fn save_record_keyed(
    data_dir: &Path,
    key: &StoreKey,
    rec: &UndoRecord,
) -> Result<PathBuf, ApiError> {
    let path = record_path_keyed(data_dir, key);
    fs::create_dir_all(path.parent().expect("record path has parent"))
        .map_err(|e| io_error("cannot create", path.parent().unwrap(), &e))?;
    if path.exists() {
        let label = key_label(key);
        return Err(ApiError::new(
            "refused",
            &format!(
                "an undo record for {label} already exists; run flat3d-inject undo {label} first"
            ),
        ));
    }
    crate::fsx::write_atomic(&path, rec.to_text().as_bytes())
        .map_err(|e| io_error("cannot write", &path, &e))?;
    Ok(path)
}

/// Persist `rec` atomically under `rec.key()`, refusing (`refused`) if a recovery point already
/// exists for that game.
pub fn save_record(data_dir: &Path, rec: &UndoRecord) -> Result<PathBuf, ApiError> {
    save_record_keyed(data_dir, &rec.key(), rec)
}

/// Best-effort rollback sweep executing every file and directory action in [`undo_actions`]`(rec)`
/// without stopping on errors and without deleting any on-disk undo journal file.
///
/// Used by [`crate::injectors::ensure_applied_in`] when saving `<appid>.txt` or `<appid>.env` fails
/// after route files were already staged, ensuring as much of the game folder as possible returns to
/// flat immediately while collecting a diagnostic line per step.
pub fn put_back(rec: &UndoRecord) -> Vec<String> {
    let mut restored = Vec::new();
    for action in undo_actions(rec) {
        match action {
            UndoAction::RemoveFile(file) => match fs::remove_file(&file) {
                Ok(()) => restored.push(format!("removed {}", file.display())),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    restored.push(format!("already gone {}", file.display()))
                }
                Err(e) => restored.push(format!("failed to remove {}: {}", file.display(), e)),
            },
            UndoAction::RestoreFile { backup, path } => match fs::copy(&backup, &path) {
                Ok(_) => match fs::remove_file(&backup) {
                    Ok(()) => restored.push(format!(
                        "restored {} from {}",
                        path.display(),
                        backup.display()
                    )),
                    Err(e) => {
                        restored.push(format!("failed to remove {}: {}", backup.display(), e))
                    }
                },
                Err(e) if e.kind() == io::ErrorKind::NotFound && !backup.exists() => {
                    restored.push(format!("already restored {}", path.display()))
                }
                Err(e) => restored.push(format!(
                    "failed to restore {} from {}: {}",
                    path.display(),
                    backup.display(),
                    e
                )),
            },
            UndoAction::RemoveDir(dir) => match remove_dir_step(&dir) {
                Ok(line) => restored.push(line),
                Err(e) => restored.push(format!("failed to remove {}: {}", dir.display(), e)),
            },
            UndoAction::SetLaunchOptions(_) => {}
        }
    }
    restored
}

/// Shared best-effort rollback helper used by route `apply` transactions (`#434`).
///
/// Reverses every file creation, backup replacement, and newly created empty directory recorded in
/// `record` via [`put_back`] and [`remove_created_dirs`], discarding step logs and leaving any
/// on-disk undo journals untouched so every route module shares one rollback implementation.
pub fn rollback(record: &UndoRecord) {
    let _ = put_back(record);
    remove_created_dirs(record);
}

/// Read and validate one game's undo journal for `key`.
///
/// # Errors
/// Returns [`ApiError`] with code:
/// - `"not-found"` when no journal exists at [`record_path_keyed`],
/// - `"io"` on filesystem read failure,
/// - `"command-failed"` when the file fails `flat3d-undo 1` parsing or its internal key does not
///   match `key` (protecting against cross-copied or misnamed journal files).
pub fn read_record_keyed(data_dir: &Path, key: &StoreKey) -> Result<UndoRecord, ApiError> {
    let path = record_path_keyed(data_dir, key);
    let label = key_label(key);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(ApiError::new(
                "not-found",
                &format!("no undo record for {label}"),
            ));
        }
        Err(e) => return Err(io_error("cannot read", &path, &e)),
    };
    let record = UndoRecord::from_text(&text)
        .map_err(|m| ApiError::new("command-failed", &format!("undo record for {label}: {m}")))?;
    if &record.key() != key {
        return Err(ApiError::new(
            "command-failed",
            &format!("undo record is for {}, not {label}", record.key()),
        ));
    }
    Ok(record)
}

/// Restore a game (Steam `appid` or `epic:<app_name>`) to flat from its on-disk undo journal and
/// delete the journal file only after every step succeeds.
///
/// Unlike [`put_back`], this fails fast with `"io"` if any file removal, backup copy, backup
/// deletion, or directory removal encounters an unexpected OS error—keeping the journal file on
/// disk so the user can fix permissions/mounts and re-run `undo` safely.
pub fn undo_game_keyed(data_dir: &Path, key: &StoreKey) -> Result<UndoResult, ApiError> {
    let path = record_path_keyed(data_dir, key);
    let record = read_record_keyed(data_dir, key)?;

    let mut restored = Vec::new();
    for action in undo_actions(&record) {
        match action {
            UndoAction::RemoveFile(file) => match fs::remove_file(&file) {
                Ok(()) => restored.push(format!("removed {}", file.display())),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    restored.push(format!("already gone {}", file.display()))
                }
                Err(e) => return Err(io_error("cannot remove", &file, &e)),
            },
            UndoAction::RestoreFile { backup, path } => match fs::copy(&backup, &path) {
                Ok(_) => {
                    fs::remove_file(&backup).map_err(|e| io_error("cannot remove", &backup, &e))?;
                    restored.push(format!(
                        "restored {} from {}",
                        path.display(),
                        backup.display()
                    ));
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound && !backup.exists() => {
                    restored.push(format!("already restored {}", path.display()))
                }
                Err(e) => return Err(io_error("cannot restore", &path, &e)),
            },
            UndoAction::RemoveDir(dir) => restored
                .push(remove_dir_step(&dir).map_err(|e| io_error("cannot remove", &dir, &e))?),
            UndoAction::SetLaunchOptions(_) => {}
        }
    }

    fs::remove_file(&path).map_err(|e| io_error("cannot remove", &path, &e))?;
    // A folder kept because it is not empty is named in `restored` but is not a change.
    let changes = restored.iter().filter(|l| !l.starts_with("kept ")).count();
    let (appid, summary) = match key {
        StoreKey::Steam(appid) => (
            *appid,
            format!(
                "{} change(s) put back for {}; the launch option is left to the Decky plugin",
                changes, appid
            ),
        ),
        StoreKey::Epic(name) => (0, format!("{} change(s) put back for epic:{name}", changes)),
    };
    Ok(UndoResult {
        appid,
        restored,
        summary,
    })
}

/// Put a Steam game back to flat from its undo record (`undo <appid>`).
///
/// Runs the file steps of [`undo_actions`] on disk: created files are removed, replaced files
/// get their backups copied back, then the folders the apply made are removed deepest first;
/// one that is not empty is kept and named in `restored` ("kept <dir> (not empty)"). The
/// launch option step is not run here: the Decky plugin removes only our wrapper word from the
/// line (code map). The record is deleted only after every file step has worked, so a failed
/// undo can be run again; a file already gone or a backup already restored counts as done.
pub fn undo_game(data_dir: &Path, appid: u32) -> Result<UndoResult, ApiError> {
    undo_game_keyed(data_dir, &StoreKey::Steam(appid))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh folder under the system temp dir for one test; the name keeps tests apart.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("flat3d-undo-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A fake game folder after an inject: one file created, one replaced with a backup, and
    /// the undo record that says so.
    fn injected(root: &Path, appid: u32) -> PathBuf {
        let game = root.join("game");
        fs::create_dir_all(&game).unwrap();
        let data = root.join("data");
        fs::create_dir_all(data.join("undo")).unwrap();
        fs::write(game.join("a.dll"), "injected").unwrap();
        fs::write(game.join("b.ini"), "stereo").unwrap();
        fs::write(game.join("b.ini.bak"), "original").unwrap();
        let record = UndoRecord {
            appid,
            launch_options_before: "-novid".to_string(),
            created: vec![game.join("a.dll")],
            replaced: vec![Replaced {
                path: game.join("b.ini"),
                backup: game.join("b.ini.bak"),
            }],
            created_dirs: vec![],
        };
        fs::write(record_path(&data, appid), record.to_text()).unwrap();
        data
    }

    #[test]
    fn undo_puts_the_files_back_and_deletes_the_record() {
        let root = scratch("clean");
        let data = injected(&root, 2651280);
        let game = root.join("game");

        let got = undo_game(&data, 2651280).unwrap();

        assert_eq!(got.appid, 2651280);
        assert_eq!(got.restored.len(), 2);
        assert!(got.restored[0].starts_with("removed "));
        assert!(got.restored[1].starts_with("restored "));
        assert!(got.summary.contains("2 change(s)"));
        assert!(!game.join("a.dll").exists());
        assert_eq!(fs::read_to_string(game.join("b.ini")).unwrap(), "original");
        assert!(!game.join("b.ini.bak").exists());
        assert!(!record_path(&data, 2651280).exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_second_undo_has_no_record() {
        let root = scratch("second");
        let data = injected(&root, 7);
        undo_game(&data, 7).unwrap();
        let err = undo_game(&data, 7).unwrap_err();
        assert_eq!(err.code, "not-found");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_already_gone_counts_as_done() {
        let root = scratch("gone");
        let data = injected(&root, 8);
        fs::remove_file(root.join("game").join("a.dll")).unwrap();
        let got = undo_game(&data, 8).unwrap();
        assert!(got.restored[0].starts_with("already gone "));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_record_for_another_game_is_refused() {
        let root = scratch("other");
        let data = injected(&root, 9);
        fs::copy(record_path(&data, 9), record_path(&data, 10)).unwrap();
        let err = undo_game(&data, 10).unwrap_err();
        assert_eq!(err.code, "command-failed");
        assert!(record_path(&data, 10).exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_record_is_not_found() {
        let root = scratch("missing");
        let err = undo_game(&root, 3).unwrap_err();
        assert_eq!(err.code, "not-found");
        assert_eq!(err.message, "no undo record for 3");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn save_record_writes_once_then_refuses() {
        let root = scratch("save");
        let data = root.join("data");
        let rec = UndoRecord {
            appid: 11,
            launch_options_before: String::new(),
            created: vec![root.join("x")],
            replaced: vec![],
            created_dirs: vec![],
        };
        let path = save_record(&data, &rec).unwrap();
        assert_eq!(path, record_path(&data, 11));
        assert_eq!(
            UndoRecord::from_text(&fs::read_to_string(&path).unwrap()),
            Ok(rec.clone())
        );
        let err = save_record(&data, &rec).unwrap_err();
        assert_eq!(err.code, "refused");
        assert!(err.message.contains("flat3d-inject undo 11"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn put_back_runs_every_step_and_keeps_the_record() {
        let root = scratch("put-back");
        let data = injected(&root, 12);
        let game = root.join("game");
        let mut rec =
            UndoRecord::from_text(&fs::read_to_string(record_path(&data, 12)).unwrap()).unwrap();
        // A created path that cannot be removed as a file must not stop the later steps.
        fs::create_dir_all(game.join("dir.dll")).unwrap();
        rec.created.insert(0, game.join("dir.dll"));
        let lines = put_back(&rec);
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("removed "), "{lines:?}");
        assert!(lines[1].starts_with("failed "), "{lines:?}");
        assert!(lines[2].starts_with("restored "), "{lines:?}");
        assert!(!game.join("a.dll").exists());
        assert_eq!(fs::read_to_string(game.join("b.ini")).unwrap(), "original");
        assert!(!game.join("b.ini.bak").exists());
        assert!(record_path(&data, 12).exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn data_dir_uses_xdg_then_home() {
        assert_eq!(data_dir(Some("/x"), "/h"), PathBuf::from("/x/flat3d"));
        assert_eq!(
            data_dir(Some(""), "/h"),
            PathBuf::from("/h/.local/share/flat3d")
        );
        assert_eq!(
            data_dir(None, "/h"),
            PathBuf::from("/h/.local/share/flat3d")
        );
    }

    #[test]
    fn epic_record_round_trips_saves_and_undoes() {
        let root = scratch("epic-undo");
        let game = root.join("game");
        fs::create_dir_all(&game).unwrap();
        let data = root.join("data");
        fs::create_dir_all(data.join("undo")).unwrap();
        let config = game.join("AlanWake2.json");
        let backup = data.join("undo").join("epic-AlanWake2.backup.json");
        fs::write(&config, "{\"wrapper\": true}").unwrap();
        fs::write(&backup, "{\"wrapper\": false}").unwrap();

        let rec = UndoRecord {
            appid: 0,
            launch_options_before: "epic:AlanWake2".to_string(),
            created: vec![],
            replaced: vec![Replaced {
                path: config.clone(),
                backup: backup.clone(),
            }],
            created_dirs: vec![],
        };
        let key = StoreKey::Epic("AlanWake2".to_string());
        let path = save_record_keyed(&data, &key, &rec).unwrap();
        assert_eq!(path, record_path_keyed(&data, &key));

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("store-key\tepic:AlanWake2\n"));
        let parsed = UndoRecord::from_text(&text).unwrap();
        assert_eq!(parsed.key(), key);

        let got = undo_game_keyed(&data, &key).unwrap();
        assert_eq!(got.appid, 0);
        assert_eq!(got.restored.len(), 1);
        assert!(got.restored[0].starts_with("restored "));
        assert_eq!(fs::read_to_string(&config).unwrap(), "{\"wrapper\": false}");
        assert!(!backup.exists());
        assert!(!path.exists());
        let _ = fs::remove_dir_all(&root);
    }
}
