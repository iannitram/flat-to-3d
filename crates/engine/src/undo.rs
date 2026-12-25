//! Unified atomic per-game change journal (`flat3d-journal 1`) and reversible flat restoration
//! (`#435`, ruling 75, `SPEC.md` M40).
//!
//! # Architectural Purpose
//! Everything a stereo route or store integration changes for a game—files created or backed up
//! and replaced, directories created, INI keys patched in place via [`crate::ini_patch`], Steam
//! launch options wrapped with `flat3d-run`, and the active route's settings and launch
//! environment—is recorded in **one** atomic per-game [`Journal`] under `<data_dir>/undo/`:
//! - **Steam titles**: `<data_dir>/undo/<appid>.txt` (`key\tsteam:<appid>`).
//! - **Epic titles**: `<data_dir>/undo/epic-<app_name>.txt` (keyed by [`StoreKey::Epic`]).
//!
//! Having a single authoritative journal per game retires both the legacy `flat3d-undo 1` format
//! (explicitly rejected by [`Journal::from_text`]), the separate `<data_dir>/env/<appid>.env`
//! sidecar cache, and standalone `<data_dir>/launch-options/<appid>.json` files:
//! 1. **Journal-Only Reuse ([`Journal::reusable_env`])**: `"already applied?"` is answered solely
//!    from the journal by matching [`AppliedRoute::route`] and [`AppliedRoute::settings`] and
//!    verifying that every created file, replaced backup, and patched INI file still exists on
//!    disk.
//! 2. **Strict Reverse-Order Restoration ([`undo_actions`], [`undo_route_changes`], [`undo_game_keyed`])**:
//!    Mutations are appended to [`Journal::entries`] in chronological execution order and reversed
//!    in strict reverse order (`entries.iter().rev()`). Recording missing directory ancestors
//!    outermost-to-innermost in [`Journal::create_dir_all`] before creating files inside them
//!    guarantees that reverse iteration removes child files and patched INIs first and prunes
//!    created directories deepest-first when empty.
//! 3. **Flat-Launch Restoration (`SPEC.md` M40)**: When [`crate::wrapper::run_with_glasses`] plans
//!    a flat launch after a 3D session, [`undo_route_changes`] reverses all filesystem and INI
//!    mutations while preserving any [`JournalEntry::LaunchOptions`] entry so `flat3d-inject
//!    uninstall` can still strip `flat3d-run` from Steam's `localconfig.vdf` later.
//!
//! # On-Disk `flat3d-journal 1` Wire Format
//! Plain UTF-8, newline-delimited, tab-separated rows with `\`, `\n`, `\r`, and `\t` escaped via
//! [`escape`]:
//! ```text
//! flat3d-journal 1
//! key\tsteam:2651280
//! route\tgeo11
//! setting\tgeo11-exe\tGame.exe
//! set\tWINEDLLOVERRIDES\td3d11,nvapi64=n,b
//! launch-options\t-novid\t~/.local/bin/flat3d-run %command% -novid
//! created-dir\t/path/to/game/ShaderFixes
//! created-file\t/path/to/game/ShaderFixes/fix.txt
//! replaced-file\t/path/to/game/d3d11.dll\t/path/to/game/d3d11.dll.flat3d-backup
//! ini-edit\t/path/to/game/Engine.ini\tSystemSettings\tr.MotionBlur\t1\t1\t0\t0\t1\t4
//! ```

use crate::api::{ApiError, UndoResult};
use crate::ini_patch::{self, IniEdit, IniFiles, PatchEntry, PatchRecord};
use crate::injectors::RouteEnv;
use crate::recipes::{RouteSettings, StoreKey};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Versioned header line required at line 1 of every serialized [`Journal`] file.
pub const JOURNAL_HEADER: &str = "flat3d-journal 1";

/// Active stereo-route metadata and launch environment persisted inside a [`Journal`].
///
/// Storing the route ID, validated [`RouteSettings`], and computed [`RouteEnv`] inside the journal
/// allows [`Journal::reusable_env`] to answer `"already applied?"` from `<data_dir>/undo/*.txt`
/// alone with zero sidecar `.env` files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedRoute {
    /// Canonical lowercase route identifier (such as `"uevr"`, `"geo11"`, or `"aw2"`).
    pub route: String,
    /// Route-specific recipe settings active when the route was staged.
    pub settings: RouteSettings,
    /// Launch-time environment additions (`set`) and removals (`unset`) produced by the route.
    pub env: RouteEnv,
}

/// One chronological, reversible mutation recorded inside a [`Journal`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JournalEntry {
    /// Regular file newly created on disk during route or store staging.
    CreatedFile(PathBuf),
    /// Pre-existing file backed up to `backup` before being overwritten or moved aside at `path`.
    ReplacedFile {
        /// Original target path in the game folder, Proton prefix, or launcher config.
        path: PathBuf,
        /// Sibling or shared backup file holding the exact pre-3D bytes of `path`.
        backup: PathBuf,
    },
    /// Directory level newly created during staging, recorded outermost-to-innermost as created so
    /// reverse iteration removes deepest directories first when empty.
    CreatedDir(PathBuf),
    /// Reversible key-level INI edits applied to `path` via [`crate::ini_patch`].
    IniPatch {
        /// Filesystem path of the patched INI configuration file.
        path: PathBuf,
        /// First-touch recovery metadata for every `(section, key)` modified or inserted in `path`.
        patch: PatchRecord,
    },
    /// Steam launch-option wrap audit (`before` and `applied`) recorded by `launch add`.
    LaunchOptions {
        /// Original Steam launch-options string prior to adding `flat3d-run`.
        before: String,
        /// Wrapped Steam launch-options string produced when `flat3d-run` was added.
        applied: String,
    },
}

/// Unified per-game change journal persisted atomically at `<data_dir>/undo/<appid>.txt` (Steam)
/// or `<data_dir>/undo/epic-<app_name>.txt` (Epic).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Journal {
    /// Store-qualified game identifier ([`StoreKey`]).
    pub key: StoreKey,
    /// Optional metadata describing the currently staged stereo route and its launch environment.
    pub applied: Option<AppliedRoute>,
    /// Chronological sequence of reversible mutations, undone in strict `entries.iter().rev()` order.
    pub entries: Vec<JournalEntry>,
}

/// One discrete reversal operation computed purely from a [`Journal`] by [`undo_actions`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoAction {
    /// Delete a file that was newly created during staging.
    RemoveFile(PathBuf),
    /// Copy `backup` back over `path` and unlink `backup`.
    RestoreFile {
        /// Path holding the saved pre-3D file bytes.
        backup: PathBuf,
        /// Target path to restore.
        path: PathBuf,
    },
    /// Remove a directory created during staging if it is currently empty.
    RemoveDir(PathBuf),
    /// Revert patched INI keys/sections in `path` via [`crate::ini_patch::restore`], deleting
    /// `path` if it did not exist prior to patching and becomes empty.
    RestoreIni {
        /// Target INI file path on disk.
        path: PathBuf,
        /// Recorded [`PatchRecord`] for `path`.
        patch: PatchRecord,
    },
    /// Advisory marker carrying the pre-wrap Steam `before` launch options string.
    SetLaunchOptions(String),
}

/// Escape `\`, `\n`, `\r`, and `\t` as `\\`, `\n`, `\r`, and `\t` so arbitrary paths, INI values,
/// and launch strings serialize cleanly inside single-line tab-delimited journal records.
pub(crate) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

/// Reverse [`escape`]: `\n`, `\r`, and `\t` decode to newline, carriage return, and tab, while
/// `\<other>` decodes to `<other>`.
pub(crate) fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(match next {
                    'n' => '\n',
                    'r' => '\r',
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

/// Encode a boolean as `"1"` or `"0"` for `ini-edit` column serialization.
fn flag(value: bool) -> &'static str {
    if value {
        "1"
    } else {
        "0"
    }
}

/// Decode a `"1"` or `"0"` flag column from an `ini-edit` line.
fn parse_flag(value: &str) -> Result<bool, String> {
    match value {
        "1" => Ok(true),
        "0" => Ok(false),
        _ => Err("bad ini-edit flag".to_string()),
    }
}

impl Journal {
    /// Construct an empty [`Journal`] for `key` with no applied route and zero entries.
    pub fn new(key: StoreKey) -> Self {
        Self {
            key,
            applied: None,
            entries: Vec::new(),
        }
    }

    /// Construct an empty [`Journal`] for a Steam title (`StoreKey::Steam(appid)`).
    pub fn steam(appid: u32) -> Self {
        Self::new(StoreKey::Steam(appid))
    }

    /// Construct an empty [`Journal`] for an Epic Games Store title (`StoreKey::Epic(app_name)`).
    pub fn epic(app_name: &str) -> Self {
        Self::new(StoreKey::Epic(app_name.to_string()))
    }

    /// Return a clone of this journal's [`StoreKey`].
    pub fn key(&self) -> StoreKey {
        self.key.clone()
    }

    /// Return the numeric Steam `appid` when `self.key` is [`StoreKey::Steam`], or `0` for other
    /// stores.
    pub fn appid(&self) -> u32 {
        match &self.key {
            StoreKey::Steam(appid) => *appid,
            StoreKey::Epic(_) | StoreKey::Native(_) => 0,
        }
    }

    /// Record the active stereo route ID, recipe settings, and launch environment on this journal.
    pub fn set_applied_route(
        &mut self,
        route: impl Into<String>,
        settings: RouteSettings,
        env: RouteEnv,
    ) {
        self.applied = Some(AppliedRoute {
            route: route.into(),
            settings,
            env,
        });
    }

    /// Replace any prior [`JournalEntry::LaunchOptions`] in `self.entries` and append the latest
    /// `(before, applied)` pair at the end of `self.entries`.
    pub fn set_launch_options(&mut self, before: impl Into<String>, applied: impl Into<String>) {
        self.entries
            .retain(|entry| !matches!(entry, JournalEntry::LaunchOptions { .. }));
        self.entries.push(JournalEntry::LaunchOptions {
            before: before.into(),
            applied: applied.into(),
        });
    }

    /// Return `(before, applied)` from this journal's [`JournalEntry::LaunchOptions`], if present.
    pub fn launch_options(&self) -> Option<(&str, &str)> {
        self.entries.iter().rev().find_map(|entry| match entry {
            JournalEntry::LaunchOptions { before, applied } => {
                Some((before.as_str(), applied.as_str()))
            }
            _ => None,
        })
    }

    /// Return the recorded `before` launch options string, or `""` when no `LaunchOptions` entry
    /// is present.
    pub fn launch_options_before(&self) -> &str {
        self.launch_options()
            .map(|(before, _)| before)
            .unwrap_or("")
    }

    /// Return `true` when this journal carries staged route metadata (`self.applied.is_some()`) or
    /// any filesystem/INI mutation entry (anything other than [`JournalEntry::LaunchOptions`]).
    pub fn has_route_changes(&self) -> bool {
        self.applied.is_some()
            || self
                .entries
                .iter()
                .any(|entry| !matches!(entry, JournalEntry::LaunchOptions { .. }))
    }

    /// Collect all [`JournalEntry::CreatedFile`] paths in chronological order.
    pub fn created_files(&self) -> Vec<PathBuf> {
        self.entries
            .iter()
            .filter_map(|entry| match entry {
                JournalEntry::CreatedFile(path) => Some(path.clone()),
                _ => None,
            })
            .collect()
    }

    /// Collect all [`JournalEntry::ReplacedFile`] `(path, backup)` pairs in chronological order.
    pub fn replaced_files(&self) -> Vec<(PathBuf, PathBuf)> {
        self.entries
            .iter()
            .filter_map(|entry| match entry {
                JournalEntry::ReplacedFile { path, backup } => Some((path.clone(), backup.clone())),
                _ => None,
            })
            .collect()
    }

    /// Collect all [`JournalEntry::CreatedDir`] paths in chronological (outermost-first) order.
    pub fn created_dirs(&self) -> Vec<PathBuf> {
        self.entries
            .iter()
            .filter_map(|entry| match entry {
                JournalEntry::CreatedDir(dir) => Some(dir.clone()),
                _ => None,
            })
            .collect()
    }

    /// Append a [`JournalEntry::CreatedFile`] entry for `path`.
    pub fn record_created_file(&mut self, path: PathBuf) {
        self.entries.push(JournalEntry::CreatedFile(path));
    }

    /// Append a [`JournalEntry::ReplacedFile`] entry pairing `path` with `backup`.
    pub fn record_replaced_file(&mut self, path: PathBuf, backup: PathBuf) {
        self.entries
            .push(JournalEntry::ReplacedFile { path, backup });
    }

    /// Append a [`JournalEntry::CreatedDir`] entry for `dir` if not already recorded.
    pub fn record_created_dir(&mut self, dir: PathBuf) {
        let candidate = JournalEntry::CreatedDir(dir);
        if !self.entries.contains(&candidate) {
            self.entries.push(candidate);
        }
    }

    /// Create `dir` and all missing ancestor levels outermost-to-innermost, recording a
    /// [`JournalEntry::CreatedDir`] for every level this call actually created—even if creation
    /// fails partway down—so [`rollback`] or [`undo_game_keyed`] removes them deepest-first.
    pub fn create_dir_all(&mut self, dir: &Path) -> io::Result<()> {
        if dir.as_os_str().is_empty() {
            return Ok(());
        }
        let missing: Vec<PathBuf> = dir
            .ancestors()
            .take_while(|a| !a.as_os_str().is_empty() && fs::symlink_metadata(a).is_err())
            .map(Path::to_path_buf)
            .collect();
        let result = fs::create_dir_all(dir);
        for level in missing.into_iter().rev() {
            if level.is_dir() {
                self.record_created_dir(level);
            }
        }
        result
    }

    /// Write `bytes` atomically to `path`, creating missing parent directories via
    /// [`Self::create_dir_all`] and recording the mutation in `self.entries`:
    /// - If `path` already exists, backs it up atomically via `<backup_path>.partial` ->
    ///   `backup_path` before writing `bytes` and records [`JournalEntry::ReplacedFile`].
    /// - If `path` did not exist, writes `bytes` atomically and records
    ///   [`JournalEntry::CreatedFile`].
    ///
    /// Rejects directory targets and pre-existing `backup_path` files so an orphaned backup can
    /// never be silently overwritten.
    pub fn write_file(&mut self, path: &Path, bytes: &[u8], backup_path: &Path) -> io::Result<()> {
        if path.is_dir() {
            return Err(io::Error::other(format!(
                "{} is a directory",
                path.display()
            )));
        }
        if backup_path.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("backup already exists: {}", backup_path.display()),
            ));
        }
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            self.create_dir_all(parent)?;
        }
        if path.exists() {
            if let Some(bp) = backup_path.parent().filter(|p| !p.as_os_str().is_empty()) {
                fs::create_dir_all(bp)?;
            }
            let partial = PathBuf::from(format!("{}.partial", backup_path.to_string_lossy()));
            if let Err(e) = fs::copy(path, &partial).and_then(|_| fs::rename(&partial, backup_path))
            {
                let _ = fs::remove_file(&partial);
                return Err(e);
            }
            if let Err(e) = crate::fsx::write_atomic(path, bytes) {
                let _ = fs::rename(backup_path, path);
                return Err(e);
            }
            self.record_replaced_file(path.to_path_buf(), backup_path.to_path_buf());
        } else {
            crate::fsx::write_atomic(path, bytes)?;
            self.record_created_file(path.to_path_buf());
        }
        Ok(())
    }

    /// Copy `src` to `target` via a `<target>.flat3d-new` staging file, creating missing parent
    /// directories via [`Self::create_dir_all`] and recording [`JournalEntry::ReplacedFile`] (with
    /// a two-step `<backup_path>.partial` -> `backup_path` backup when `target` pre-existed) or
    /// [`JournalEntry::CreatedFile`].
    pub fn copy_file(&mut self, src: &Path, target: &Path, backup_path: &Path) -> io::Result<()> {
        if target.is_dir() {
            return Err(io::Error::other(format!(
                "{} is a directory",
                target.display()
            )));
        }
        if backup_path.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("backup already exists: {}", backup_path.display()),
            ));
        }
        if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
            self.create_dir_all(parent)?;
        }
        let staging = PathBuf::from(format!("{}.flat3d-new", target.to_string_lossy()));
        if let Err(e) = fs::copy(src, &staging) {
            let _ = fs::remove_file(&staging);
            return Err(e);
        }
        if target.exists() {
            if let Some(bp) = backup_path.parent().filter(|p| !p.as_os_str().is_empty()) {
                if let Err(e) = fs::create_dir_all(bp) {
                    let _ = fs::remove_file(&staging);
                    return Err(e);
                }
            }
            let partial = PathBuf::from(format!("{}.partial", backup_path.to_string_lossy()));
            if let Err(e) =
                fs::copy(target, &partial).and_then(|_| fs::rename(&partial, backup_path))
            {
                let _ = fs::remove_file(&partial);
                let _ = fs::remove_file(&staging);
                return Err(e);
            }
            if let Err(e) = fs::rename(&staging, target) {
                let _ = fs::remove_file(&staging);
                let _ = fs::remove_file(backup_path);
                return Err(e);
            }
            self.record_replaced_file(target.to_path_buf(), backup_path.to_path_buf());
        } else {
            if let Err(e) = fs::rename(&staging, target) {
                let _ = fs::remove_file(&staging);
                return Err(e);
            }
            self.record_created_file(target.to_path_buf());
        }
        Ok(())
    }

    /// Apply `(section, key, value)` INI edits to `path` via [`crate::ini_patch::apply_over`],
    /// creating missing parent directories via [`Self::create_dir_all`], writing the updated INI
    /// file atomically via [`crate::fsx::write_atomic`], and merging first-touch recovery metadata
    /// into this journal's [`JournalEntry::IniPatch`] for `path`.
    ///
    /// Because [`crate::ini_patch`] records per-key first-touch provenance rather than replacing
    /// the whole file from a static snapshot, undoing the journal restores our patched keys,
    /// line endings, and missing-file state byte-for-byte while preserving unrelated INI keys the
    /// game modified during play.
    pub fn patch_ini(&mut self, path: &Path, edits: &[(&str, &str, &str)]) -> io::Result<()> {
        if edits.is_empty() {
            return Ok(());
        }
        let current = crate::fsx::read_opt(path)?;
        let file_key = path.to_string_lossy().into_owned();
        let ini_edits: Vec<IniEdit> = edits
            .iter()
            .map(|(section, key, value)| IniEdit {
                file: file_key.clone(),
                section: (*section).to_string(),
                key: (*key).to_string(),
                value: (*value).to_string(),
            })
            .collect();
        let existing_patch = self
            .entries
            .iter()
            .find_map(|entry| match entry {
                JournalEntry::IniPatch { path: p, patch } if p == path => {
                    Some(normalize_patch_file(patch, &file_key))
                }
                _ => None,
            })
            .unwrap_or_default();
        let files = IniFiles::from([(file_key.clone(), current)]);
        let (updated_files, merged_patch) =
            ini_patch::apply_over(&existing_patch, &ini_edits, &files);
        let new_text = updated_files
            .get(&file_key)
            .and_then(|opt| opt.as_deref())
            .unwrap_or("");
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            self.create_dir_all(parent)?;
        }
        crate::fsx::write_atomic(path, new_text.as_bytes())?;
        if let Some(JournalEntry::IniPatch { patch, .. }) = self
            .entries
            .iter_mut()
            .find(|e| matches!(e, JournalEntry::IniPatch { path: p, .. } if p == path))
        {
            *patch = merged_patch;
        } else {
            self.entries.push(JournalEntry::IniPatch {
                path: path.to_path_buf(),
                patch: merged_patch,
            });
        }
        Ok(())
    }

    /// Answer `"already applied?"` from this journal alone (`#435`, ruling 75).
    ///
    /// Returns `Some(RouteEnv)` if and only if:
    /// 1. `self.applied` is `Some(applied)` matching `route_id` and `settings`, and
    /// 2. Every recorded mutation in `self.entries` is still intact on disk:
    ///    - [`JournalEntry::CreatedFile`]: file exists,
    ///    - [`JournalEntry::ReplacedFile`]: `backup` exists and `path` exists (unless `path` was
    ///      intentionally moved aside without replacement by `geo11-remove-first`),
    ///    - [`JournalEntry::IniPatch`]: patched INI `path` exists.
    pub fn reusable_env(&self, route_id: &str, settings: &RouteSettings) -> Option<RouteEnv> {
        let applied = self.applied.as_ref()?;
        if applied.route != route_id || &applied.settings != settings || !self.has_route_changes() {
            return None;
        }
        let removed_first: Vec<&str> = settings
            .get("geo11-remove-first")
            .map(|val| val.split(';').filter(|s| !s.is_empty()).collect())
            .unwrap_or_default();
        let files_intact = self.entries.iter().all(|entry| match entry {
            JournalEntry::CreatedFile(path) => path.exists(),
            JournalEntry::ReplacedFile { path, backup } => {
                let moved_aside = removed_first
                    .iter()
                    .any(|rel| path.ends_with(Path::new(rel)));
                backup.exists() && (path.exists() || moved_aside)
            }
            JournalEntry::IniPatch { path, .. } => path.exists(),
            JournalEntry::CreatedDir(_) | JournalEntry::LaunchOptions { .. } => true,
        });
        files_intact.then(|| applied.env.clone())
    }

    /// Serialize this [`Journal`] into the `flat3d-journal 1` tab-escaped wire format.
    pub fn to_text(&self) -> String {
        let mut text = String::new();
        text.push_str(JOURNAL_HEADER);
        text.push('\n');
        text.push_str(&format!("key\t{}\n", escape(&self.key.to_string())));
        if let Some(applied) = &self.applied {
            text.push_str(&format!("route\t{}\n", escape(&applied.route)));
            for (k, v) in &applied.settings {
                text.push_str(&format!("setting\t{}\t{}\n", escape(k), escape(v)));
            }
            for (k, v) in &applied.env.env {
                text.push_str(&format!("set\t{}\t{}\n", escape(k), escape(v)));
            }
            for k in &applied.env.unset {
                text.push_str(&format!("unset\t{}\n", escape(k)));
            }
            for a in &applied.env.args {
                text.push_str(&format!("arg\t{}\n", escape(a)));
            }
        }
        for entry in &self.entries {
            match entry {
                JournalEntry::CreatedFile(path) => {
                    text.push_str(&format!(
                        "created-file\t{}\n",
                        escape(&path.to_string_lossy())
                    ));
                }
                JournalEntry::ReplacedFile { path, backup } => {
                    text.push_str(&format!(
                        "replaced-file\t{}\t{}\n",
                        escape(&path.to_string_lossy()),
                        escape(&backup.to_string_lossy())
                    ));
                }
                JournalEntry::CreatedDir(dir) => {
                    text.push_str(&format!(
                        "created-dir\t{}\n",
                        escape(&dir.to_string_lossy())
                    ));
                }
                JournalEntry::IniPatch { path, patch } => {
                    let escaped_path = escape(&path.to_string_lossy());
                    for e in &patch.edits {
                        text.push_str(&format!(
                            "ini-edit\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                            escaped_path,
                            escape(&e.section),
                            escape(&e.key),
                            flag(e.file_existed),
                            flag(e.section_existed),
                            flag(e.inserted),
                            flag(e.eol_added),
                            flag(e.before.is_some()),
                            escape(e.before.as_deref().unwrap_or(""))
                        ));
                    }
                }
                JournalEntry::LaunchOptions { before, applied } => {
                    text.push_str(&format!(
                        "launch-options\t{}\t{}\n",
                        escape(before),
                        escape(applied)
                    ));
                }
            }
        }
        text
    }

    /// Parse a `flat3d-journal 1` text payload back into a [`Journal`].
    ///
    /// Explicitly rejects legacy `flat3d-undo 1` records and any other unrecognized header with
    /// `Err("not a change journal".into())` (ruling 75: *"old records are not read"*).
    pub fn from_text(text: &str) -> Result<Journal, String> {
        let mut lines = text.split('\n');
        if lines.next() != Some(JOURNAL_HEADER) {
            return Err("not a change journal".to_string());
        }

        let mut key: Option<StoreKey> = None;
        let mut route: Option<String> = None;
        let mut settings = RouteSettings::new();
        let mut env = RouteEnv::default();
        let mut has_route_fields = false;
        let mut entries: Vec<JournalEntry> = Vec::new();

        for line in lines {
            if line.is_empty() {
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            match fields.as_slice() {
                ["key", raw_key] => {
                    if key.is_some() {
                        return Err("duplicate key line".to_string());
                    }
                    let parsed: StoreKey = unescape(raw_key)
                        .parse()
                        .map_err(|_| "bad store key".to_string())?;
                    key = Some(parsed);
                }
                ["key", ..] => return Err("bad key line".to_string()),
                ["route", raw_route] => {
                    if route.is_some() {
                        return Err("duplicate route line".to_string());
                    }
                    let parsed = unescape(raw_route);
                    if parsed.is_empty() {
                        return Err("bad route line".to_string());
                    }
                    route = Some(parsed);
                }
                ["route", ..] => return Err("bad route line".to_string()),
                ["setting", k, v] => {
                    has_route_fields = true;
                    settings.insert(unescape(k), unescape(v));
                }
                ["setting", ..] => return Err("bad setting line".to_string()),
                ["set", k, v] => {
                    has_route_fields = true;
                    env.env.push((unescape(k), unescape(v)));
                }
                ["set", ..] => return Err("bad set line".to_string()),
                ["unset", k] => {
                    has_route_fields = true;
                    env.unset.push(unescape(k));
                }
                ["unset", ..] => return Err("bad unset line".to_string()),
                ["arg", a] => {
                    has_route_fields = true;
                    env.args.push(unescape(a));
                }
                ["arg", ..] => return Err("bad arg line".to_string()),
                ["created-file", p] if !p.is_empty() => {
                    entries.push(JournalEntry::CreatedFile(PathBuf::from(unescape(p))));
                }
                ["created-file", ..] => return Err("bad created-file line".to_string()),
                ["replaced-file", p, b] if !p.is_empty() && !b.is_empty() => {
                    entries.push(JournalEntry::ReplacedFile {
                        path: PathBuf::from(unescape(p)),
                        backup: PathBuf::from(unescape(b)),
                    });
                }
                ["replaced-file", ..] => return Err("bad replaced-file line".to_string()),
                ["created-dir", d] if !d.is_empty() => {
                    entries.push(JournalEntry::CreatedDir(PathBuf::from(unescape(d))));
                }
                ["created-dir", ..] => return Err("bad created-dir line".to_string()),
                ["ini-edit", raw_path, raw_section, raw_key, f_existed, s_existed, inserted, eol_added, has_before, raw_before]
                    if !raw_path.is_empty() =>
                {
                    let file = unescape(raw_path);
                    let path = PathBuf::from(&file);
                    let has_b = parse_flag(has_before)?;
                    let entry = PatchEntry {
                        file,
                        section: unescape(raw_section),
                        key: unescape(raw_key),
                        before: if has_b {
                            Some(unescape(raw_before))
                        } else {
                            None
                        },
                        file_existed: parse_flag(f_existed)?,
                        section_existed: parse_flag(s_existed)?,
                        inserted: parse_flag(inserted)?,
                        eol_added: parse_flag(eol_added)?,
                    };
                    match entries.last_mut() {
                        Some(JournalEntry::IniPatch {
                            path: prev_path,
                            patch,
                        }) if *prev_path == path => {
                            patch.edits.push(entry);
                        }
                        _ => entries.push(JournalEntry::IniPatch {
                            path,
                            patch: PatchRecord { edits: vec![entry] },
                        }),
                    }
                }
                ["ini-edit", ..] => return Err("bad ini-edit line".to_string()),
                ["launch-options", raw_before, raw_applied] => {
                    entries.push(JournalEntry::LaunchOptions {
                        before: unescape(raw_before),
                        applied: unescape(raw_applied),
                    });
                }
                ["launch-options", ..] => return Err("bad launch-options line".to_string()),
                [other, ..] => return Err(format!("unknown line: {other}")),
                [] => {}
            }
        }

        let key = key.ok_or_else(|| "missing key".to_string())?;
        if has_route_fields && route.is_none() {
            return Err("missing route line".to_string());
        }
        let applied = route.map(|route| AppliedRoute {
            route,
            settings,
            env,
        });

        Ok(Journal {
            key,
            applied,
            entries,
        })
    }
}

/// Normalize every [`PatchEntry::file`] inside `patch` to `file_key` so [`ini_patch::apply_over`]
/// and [`ini_patch::restore`] always key [`IniFiles`] consistently even if a caller constructed a
/// [`PatchRecord`] with a logical basename.
fn normalize_patch_file(patch: &PatchRecord, file_key: &str) -> PatchRecord {
    PatchRecord {
        edits: patch
            .edits
            .iter()
            .map(|entry| {
                let mut cloned = entry.clone();
                cloned.file = file_key.to_string();
                cloned
            })
            .collect(),
    }
}

/// Convenience wrapper around [`Journal::create_dir_all`] matching the free-function call shape.
pub fn create_dir_all_recorded(dir: &Path, journal: &mut Journal) -> io::Result<()> {
    journal.create_dir_all(dir)
}

/// Remove recorded [`JournalEntry::CreatedDir`] directories in reverse (deepest-first) order,
/// ignoring non-empty or missing directories (used by partial-failure rollbacks such as
/// [`crate::epic_user_settings::apply`]).
pub(crate) fn remove_created_dirs(journal: &Journal) {
    for entry in journal.entries.iter().rev() {
        if let JournalEntry::CreatedDir(dir) = entry {
            let _ = fs::remove_dir(dir);
        }
    }
}

/// Remove recorded [`JournalEntry::CreatedDir`] directories in reverse (deepest-first) order,
/// returning one human-readable `UndoResult::restored` audit line per directory.
pub(crate) fn remove_created_dirs_reported(journal: &Journal) -> io::Result<Vec<String>> {
    journal
        .entries
        .iter()
        .rev()
        .filter_map(|entry| match entry {
            JournalEntry::CreatedDir(dir) => Some(remove_dir_step(dir)),
            _ => None,
        })
        .collect()
}

/// Attempt `fs::remove_dir(dir)` for one recorded directory, translating `Ok`, `NotFound`, and
/// `DirectoryNotEmpty` into human-readable `UndoResult::restored` audit lines while propagating
/// unexpected OS permission or I/O errors.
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

/// Execute a single [`UndoAction::RestoreIni`] on disk, returning its `UndoResult::restored`
/// audit line.
fn restore_ini_step(path: &Path, patch: &PatchRecord) -> io::Result<String> {
    let current = crate::fsx::read_opt(path)?;
    let file_key = path.to_string_lossy().into_owned();
    let normalized = normalize_patch_file(patch, &file_key);
    let files = IniFiles::from([(file_key.clone(), current)]);
    let restored = ini_patch::restore(&normalized, &files);
    match restored.get(&file_key).and_then(|opt| opt.as_deref()) {
        Some(text) => {
            crate::fsx::write_atomic(path, text.as_bytes())?;
            Ok(format!("restored ini {}", path.display()))
        }
        None => match fs::remove_file(path) {
            Ok(()) => Ok(format!("removed {}", path.display())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                Ok(format!("already gone {}", path.display()))
            }
            Err(e) => Err(e),
        },
    }
}

/// Compute the deterministic sequence of [`UndoAction`]s required to reverse `journal` in strict
/// reverse chronological order (`journal.entries.iter().rev()`) without performing disk I/O.
pub fn undo_actions(journal: &Journal) -> Vec<UndoAction> {
    journal
        .entries
        .iter()
        .rev()
        .map(|entry| match entry {
            JournalEntry::CreatedFile(path) => UndoAction::RemoveFile(path.clone()),
            JournalEntry::ReplacedFile { path, backup } => UndoAction::RestoreFile {
                backup: backup.clone(),
                path: path.clone(),
            },
            JournalEntry::CreatedDir(dir) => UndoAction::RemoveDir(dir.clone()),
            JournalEntry::IniPatch { path, patch } => UndoAction::RestoreIni {
                path: path.clone(),
                patch: patch.clone(),
            },
            JournalEntry::LaunchOptions { before, .. } => {
                UndoAction::SetLaunchOptions(before.clone())
            }
        })
        .collect()
}

/// Compute the filesystem path of one game's change journal for `key`:
/// - Steam: `<data_dir>/undo/<appid>.txt`
/// - Epic: `<data_dir>/undo/epic-<app_name>.txt`
pub fn record_path_keyed(data_dir: &Path, key: &StoreKey) -> PathBuf {
    match key {
        StoreKey::Steam(appid) => data_dir.join("undo").join(format!("{appid}.txt")),
        StoreKey::Epic(app_name) => data_dir.join("undo").join(format!("epic-{app_name}.txt")),
        StoreKey::Native(id) => data_dir.join("undo").join(format!("native-{id}.txt")),
    }
}

/// Compute the filesystem path of one Steam game's change journal: `<data_dir>/undo/<appid>.txt`.
pub fn record_path(data_dir: &Path, appid: u32) -> PathBuf {
    record_path_keyed(data_dir, &StoreKey::Steam(appid))
}

/// Resolve the engine's persistent data directory: `$XDG_DATA_HOME/flat3d` when `XDG_DATA_HOME` is
/// non-empty, else `<home>/.local/share/flat3d`.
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

/// Render a [`StoreKey`] as its CLI-facing target label (`"<appid>"` for Steam, or the
/// [`StoreKey`]'s `Display` representation for other stores).
fn key_label(key: &StoreKey) -> String {
    match key {
        StoreKey::Steam(appid) => appid.to_string(),
        other => other.to_string(),
    }
}

/// Remove `<data_dir>/undo` if it is now completely empty, ignoring `DirectoryNotEmpty` or
/// `NotFound`.
fn prune_empty_undo_dir(journal_path: &Path) {
    if let Some(undo_dir) = journal_path.parent() {
        let _ = fs::remove_dir(undo_dir);
    }
}

/// Atomically write `journal` to [`record_path_keyed`]`(data_dir, &journal.key)` (overwriting any
/// prior file at that path after atomic temp-file fsync + rename).
///
/// Used by [`crate::injectors::ensure_applied_in`] (after [`undo_route_changes`] has cleaned any
/// stale route mutations), [`crate::launch_options::save_record`], and [`undo_route_changes`].
pub fn write_journal(data_dir: &Path, journal: &Journal) -> Result<PathBuf, ApiError> {
    let path = record_path_keyed(data_dir, &journal.key);
    let parent = path.parent().expect("journal path has parent");
    fs::create_dir_all(parent).map_err(|e| io_error("cannot create", parent, &e))?;
    crate::fsx::write_atomic(&path, journal.to_text().as_bytes())
        .map_err(|e| io_error("cannot write", &path, &e))?;
    Ok(path)
}

/// Persist `journal` atomically for `key`, refusing (`"refused"`) if a journal file already exists
/// at that path so single-recovery-point callers cannot clobber an existing flat baseline.
pub fn save_record_keyed(
    data_dir: &Path,
    key: &StoreKey,
    journal: &Journal,
) -> Result<PathBuf, ApiError> {
    let path = record_path_keyed(data_dir, key);
    let parent = path.parent().expect("journal path has parent");
    fs::create_dir_all(parent).map_err(|e| io_error("cannot create", parent, &e))?;
    if path.exists() {
        let label = key_label(key);
        return Err(ApiError::new(
            "refused",
            &format!(
                "a change journal for {label} already exists; run flat3d-inject undo {label} first"
            ),
        ));
    }
    crate::fsx::write_atomic(&path, journal.to_text().as_bytes())
        .map_err(|e| io_error("cannot write", &path, &e))?;
    Ok(path)
}

/// Persist `journal` atomically under `journal.key`, refusing (`"refused"`) if a journal file
/// already exists for that game.
pub fn save_record(data_dir: &Path, journal: &Journal) -> Result<PathBuf, ApiError> {
    save_record_keyed(data_dir, &journal.key, journal)
}

/// Read and validate one game's [`Journal`] for `key` from `<data_dir>/undo/`.
///
/// # Errors
/// Returns [`ApiError`] with code:
/// - `"not-found"` when no journal file exists at [`record_path_keyed`],
/// - `"io"` on filesystem read failure,
/// - `"command-failed"` when the file fails `flat3d-journal 1` parsing (including rejected legacy
///   `flat3d-undo 1` files) or its internal `key` line disagrees with `key`.
pub fn read_journal_keyed(data_dir: &Path, key: &StoreKey) -> Result<Journal, ApiError> {
    let path = record_path_keyed(data_dir, key);
    let label = key_label(key);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(ApiError::new(
                "not-found",
                &format!("no change journal for {label}"),
            ));
        }
        Err(e) => return Err(io_error("cannot read", &path, &e)),
    };
    let journal = Journal::from_text(&text).map_err(|m| {
        ApiError::new(
            "command-failed",
            &format!("change journal for {label}: {m}"),
        )
    })?;
    if &journal.key != key {
        return Err(ApiError::new(
            "command-failed",
            &format!("change journal is for {}, not {label}", journal.key),
        ));
    }
    Ok(journal)
}

/// Read and validate one Steam game's [`Journal`] (`<data_dir>/undo/<appid>.txt`).
pub fn read_journal(data_dir: &Path, appid: u32) -> Result<Journal, ApiError> {
    read_journal_keyed(data_dir, &StoreKey::Steam(appid))
}

/// Best-effort rollback of all filesystem and INI mutations recorded in `journal` in reverse order,
/// ignoring individual step errors and leaving on-disk journal files untouched.
pub fn rollback(journal: &Journal) {
    let _ = put_back(journal);
}

/// Best-effort reversal sweep executing every non-`LaunchOptions` action in [`undo_actions`]
/// without stopping on errors and without deleting any on-disk journal file, returning one
/// diagnostic line per step.
pub fn put_back(journal: &Journal) -> Vec<String> {
    let mut restored = Vec::new();
    for action in undo_actions(journal) {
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
            UndoAction::RestoreIni { path, patch } => match restore_ini_step(&path, &patch) {
                Ok(line) => restored.push(line),
                Err(e) => restored.push(format!("failed to restore ini {}: {}", path.display(), e)),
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

/// Fail-fast execution of all non-`LaunchOptions` actions in [`undo_actions`]`(journal)`.
fn execute_filesystem_undo(journal: &Journal) -> Result<Vec<String>, ApiError> {
    let mut restored = Vec::new();
    for action in undo_actions(journal) {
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
            UndoAction::RestoreIni { path, patch } => {
                let line = restore_ini_step(&path, &patch)
                    .map_err(|e| io_error("cannot restore ini", &path, &e))?;
                restored.push(line);
            }
            UndoAction::RemoveDir(dir) => restored
                .push(remove_dir_step(&dir).map_err(|e| io_error("cannot remove", &dir, &e))?),
            UndoAction::SetLaunchOptions(_) => {}
        }
    }
    Ok(restored)
}

/// Reverse only the staged 3D route's filesystem and INI mutations for `key` while keeping any
/// recorded [`JournalEntry::LaunchOptions`] intact (`SPEC.md` M40 flat-launch transition and
/// stale-route re-staging).
///
/// - Returns `Ok(false)` immediately when no journal file exists or when the journal holds only
///   [`JournalEntry::LaunchOptions`] with no route mutations.
/// - Otherwise reverses all files, backups, INI patches, and empty created directories in reverse
///   order, clears `journal.applied`, and either atomically re-saves the journal containing only
///   [`JournalEntry::LaunchOptions`] or deletes the journal file (pruning `<data_dir>/undo` if now
///   empty), returning `Ok(true)`.
pub fn undo_route_changes(data_dir: &Path, key: &StoreKey) -> Result<bool, ApiError> {
    let path = record_path_keyed(data_dir, key);
    if !path.exists() {
        return Ok(false);
    }
    let mut journal = read_journal_keyed(data_dir, key)?;
    if !journal.has_route_changes() {
        return Ok(false);
    }
    execute_filesystem_undo(&journal)?;
    journal.applied = None;
    journal
        .entries
        .retain(|entry| matches!(entry, JournalEntry::LaunchOptions { .. }));
    if journal.entries.is_empty() {
        fs::remove_file(&path).map_err(|e| io_error("cannot remove", &path, &e))?;
        prune_empty_undo_dir(&path);
    } else {
        write_journal(data_dir, &journal)?;
    }
    Ok(true)
}

/// Restore a game identified by [`StoreKey`] completely to flat from its on-disk
/// [`Journal`] and delete the journal file once every reversal step succeeds.
pub fn undo_game_keyed(data_dir: &Path, key: &StoreKey) -> Result<UndoResult, ApiError> {
    let path = record_path_keyed(data_dir, key);
    let journal = read_journal_keyed(data_dir, key)?;
    let restored = execute_filesystem_undo(&journal)?;

    fs::remove_file(&path).map_err(|e| io_error("cannot remove", &path, &e))?;
    prune_empty_undo_dir(&path);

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
        other => (0, format!("{changes} change(s) put back for {other}")),
    };
    Ok(UndoResult {
        appid,
        restored,
        summary,
    })
}

/// Restore a Steam game (`appid`) completely to flat from `<data_dir>/undo/<appid>.txt`.
pub fn undo_game(data_dir: &Path, appid: u32) -> Result<UndoResult, ApiError> {
    undo_game_keyed(data_dir, &StoreKey::Steam(appid))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Create an isolated scratch directory under the system temp directory for a single unit test.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("flat3d-undo-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Populate a fake game directory and write a matching [`Journal`] with one created file, one
    /// replaced file, and recorded launch options.
    fn injected(root: &Path, appid: u32) -> PathBuf {
        let game = root.join("game");
        fs::create_dir_all(&game).unwrap();
        let data = root.join("data");
        fs::create_dir_all(data.join("undo")).unwrap();
        fs::write(game.join("a.dll"), "injected").unwrap();
        fs::write(game.join("b.ini"), "stereo").unwrap();
        fs::write(game.join("b.ini.bak"), "original").unwrap();
        let mut journal = Journal::steam(appid);
        journal.set_launch_options("-novid", "flat3d-run %command% -novid");
        journal.record_replaced_file(game.join("b.ini"), game.join("b.ini.bak"));
        journal.record_created_file(game.join("a.dll"));
        fs::write(record_path(&data, appid), journal.to_text()).unwrap();
        data
    }

    #[test]
    fn undo_puts_the_files_back_and_deletes_the_journal() {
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
        assert!(!data.join("undo").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_flat3d_undo_format_is_explicitly_rejected() {
        let legacy = "flat3d-undo 1\nappid\t2651280\nlaunch-options\t-novid\ncreated\t/g/a.dll\n";
        assert_eq!(
            Journal::from_text(legacy),
            Err("not a change journal".to_string())
        );
    }

    #[test]
    fn a_second_undo_has_no_journal() {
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
    fn a_journal_for_another_game_is_refused() {
        let root = scratch("other");
        let data = injected(&root, 9);
        fs::copy(record_path(&data, 9), record_path(&data, 10)).unwrap();
        let err = undo_game(&data, 10).unwrap_err();
        assert_eq!(err.code, "command-failed");
        assert!(record_path(&data, 10).exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_journal_is_not_found() {
        let root = scratch("missing");
        let err = undo_game(&root, 3).unwrap_err();
        assert_eq!(err.code, "not-found");
        assert_eq!(err.message, "no change journal for 3");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn save_record_writes_once_then_refuses() {
        let root = scratch("save");
        let data = root.join("data");
        let mut journal = Journal::steam(11);
        journal.record_created_file(root.join("x"));
        let path = save_record(&data, &journal).unwrap();
        assert_eq!(path, record_path(&data, 11));
        assert_eq!(
            Journal::from_text(&fs::read_to_string(&path).unwrap()),
            Ok(journal.clone())
        );
        let err = save_record(&data, &journal).unwrap_err();
        assert_eq!(err.code, "refused");
        assert!(err.message.contains("flat3d-inject undo 11"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn put_back_runs_every_step_and_keeps_the_journal() {
        let root = scratch("put-back");
        let data = injected(&root, 12);
        let game = root.join("game");
        let mut journal =
            Journal::from_text(&fs::read_to_string(record_path(&data, 12)).unwrap()).unwrap();
        // A created path that cannot be removed as a file must not stop the later steps.
        fs::create_dir_all(game.join("dir.dll")).unwrap();
        journal
            .entries
            .insert(2, JournalEntry::CreatedFile(game.join("dir.dll")));
        let lines = put_back(&journal);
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
    fn epic_journal_round_trips_saves_and_undoes() {
        let root = scratch("epic-undo");
        let game = root.join("game");
        fs::create_dir_all(&game).unwrap();
        let data = root.join("data");
        fs::create_dir_all(data.join("undo")).unwrap();
        let config = game.join("AlanWake2.json");
        let backup = data.join("undo").join("epic-AlanWake2.backup.json");
        fs::write(&config, "{\"wrapper\": true}").unwrap();
        fs::write(&backup, "{\"wrapper\": false}").unwrap();

        let mut journal = Journal::epic("AlanWake2");
        journal.record_replaced_file(config.clone(), backup.clone());
        let key = StoreKey::Epic("AlanWake2".to_string());
        let path = save_record_keyed(&data, &key, &journal).unwrap();
        assert_eq!(path, record_path_keyed(&data, &key));

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(&format!("key\t{key}\n")));
        let parsed = Journal::from_text(&text).unwrap();
        assert_eq!(parsed.key, key);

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
