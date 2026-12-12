//! Rootless user-space installation and clean uninstallation under `~/.local/` (`flat3d-inject
//! install` / `uninstall`).
//!
//! # Architectural Role & Security Containment
//! Post-X1 Flat-to-3D needs no root privileges, no `udev` rules, no `systemd` daemon unit, and no
//! Vulkan layer registration. Installation places everything strictly inside two user-owned roots
//! under `$HOME`:
//! - `~/.local/bin/`: `flat3d-inject` and `flat3d-run` (`0o755`).
//! - `~/.local/share/flat3d/`: `recipes/*.recipe` (`0o644`), `displays/*.display` (`0o644`),
//!   `systems/*.system` (`0o644`), and an additive manifest `installed.txt` tracking every
//!   installed file path.
//!
//! Planning (`install_plan`, `uninstall_plan`) is separated from side effects (`execute`,
//! `execute_uninstall`) so tests can inspect exact path mappings purely and verify root-containment
//! (`inside_roots`) against accidental or tampered paths escaping `~/.local/{bin,share/flat3d}/`.
//! During `uninstall`, `remove_recorded_launch_options` scans `<data_dir>/undo/<appid>.txt` change
//! journals carrying [`crate::undo::JournalEntry::LaunchOptions`] and walks every Steam user's
//! `userdata/*/config/localconfig.vdf` to splice out recorded `flat3d-run` launch options so games
//! continue launching cleanly in Steam after Flat-to-3D is removed.

/// Remediation hint attached when a caller passes an [`InstallPlan`] with paths outside
/// `~/.local/{bin,share/flat3d}/`.
const FIX_PLAN: &str = "build the plan with install::install_plan(home, src_dir)";

/// Remediation hint attached when `flat3d-inject` or `flat3d-run` is missing from `src_dir`.
const FIX_MISSING_BINARY: &str =
    "run flat3d-inject install from the release folder that holds flat3d-inject and flat3d-run";

/// Remediation hint attached when `uninstall` encounters an unremovable file or unreadable directory.
const FIX_UNINSTALL: &str = "remove that file by hand, then re-run flat3d-inject uninstall";

/// Remediation hint attached when `install` encounters a filesystem permission or write error.
const IO_INSTALL: &str = "make that folder writable, then re-run flat3d-inject install";

/// Formats the target user-space executable directory `<home>/.local/bin`.
pub fn bin_dir(home: &str) -> String {
    format!("{home}/.local/bin")
}

/// Pure specification of directories, binary file copies, data directory trees, and manifest path
/// to materialize during `flat3d-inject install`.
#[derive(Debug, Clone)]
pub struct InstallPlan {
    /// `(source_file, destination_file)` pairs for user-space executables (`0o755`).
    pub copies: Vec<(String, String)>,
    /// Target `$HOME` directory string anchoring root-containment checks in [`execute`].
    pub home: String,
    /// Directories to `create_dir_all` before copying files.
    pub dirs: Vec<String>,
    /// `(source_dir, destination_dir)` pairs for shipped data folders (`recipes/`, `displays/`,
    /// `systems/`).
    pub trees: Vec<(String, String)>,
    /// Path to `~/.local/share/flat3d/installed.txt` recording every written file for `uninstall`.
    pub manifest: String,
}

/// Constructs the canonical user-space [`InstallPlan`] copying binaries and data folders from
/// `src_dir` into `home` (`~/.local/bin` and `~/.local/share/flat3d`).
pub fn install_plan(home: &str, src_dir: &str) -> InstallPlan {
    let bin_dir = bin_dir(home);
    let copies = vec![
        (
            format!("{src_dir}/flat3d-inject"),
            format!("{bin_dir}/flat3d-inject"),
        ),
        (
            format!("{src_dir}/flat3d-run"),
            format!("{bin_dir}/flat3d-run"),
        ),
    ];
    InstallPlan {
        copies,
        home: home.to_string(),
        dirs: vec![
            bin_dir,
            format!("{home}/.local/share/flat3d/recipes"),
            format!("{home}/.local/share/flat3d/displays"),
            format!("{home}/.local/share/flat3d/systems"),
        ],
        trees: vec![
            (
                format!("{src_dir}/recipes"),
                format!("{home}/.local/share/flat3d/recipes"),
            ),
            (
                format!("{src_dir}/displays"),
                format!("{home}/.local/share/flat3d/displays"),
            ),
            (
                format!("{src_dir}/systems"),
                format!("{home}/.local/share/flat3d/systems"),
            ),
        ],
        manifest: format!("{home}/.local/share/flat3d/installed.txt"),
    }
}

/// Pure specification of binaries, manifest, and change-journal directory to clean up during
/// `flat3d-inject uninstall`.
#[derive(Debug, Clone)]
pub struct UninstallPlan {
    /// Core binary paths (`~/.local/bin/{flat3d-inject,flat3d-run}`) always removed even if
    /// `installed.txt` was deleted manually.
    pub removes: Vec<String>,
    /// Target `$HOME` directory string anchoring root-containment and Steam `userdata/` lookup.
    pub home: String,
    /// Path to `~/.local/share/flat3d/installed.txt` listing all data files written by `install`.
    pub manifest: String,
    /// Directory (`~/.local/share/flat3d/undo`) holding per-game [`crate::undo::Journal`] files
    /// whose recorded `LaunchOptions` entries are spliced out of Steam's `localconfig.vdf`.
    pub launch_records: String,
}

/// Constructs the canonical user-space [`UninstallPlan`] rooted at `home`.
pub fn uninstall_plan(home: &str) -> UninstallPlan {
    let bin_dir = bin_dir(home);
    UninstallPlan {
        removes: vec![
            format!("{bin_dir}/flat3d-inject"),
            format!("{bin_dir}/flat3d-run"),
        ],
        home: home.to_string(),
        manifest: format!("{home}/.local/share/flat3d/installed.txt"),
        launch_records: format!("{home}/.local/share/flat3d/undo"),
    }
}

/// Executes an [`InstallPlan`] on disk, atomically staging executables (`0o755`) and data files
/// (`0o644`) and recording all written paths in `plan.manifest`.
///
/// # Safety & Partial-Failure Recovery
/// - Validates every destination file, tree, manifest, and directory against `inside_roots`
///   before touching disk, returning `ApiError("refused", ...)` if any path escapes
///   `~/.local/bin/` or `~/.local/share/flat3d/` or contains `..`.
/// - Pre-checks that every binary in `plan.copies` exists as a regular file before creating
///   directories, returning `ApiError("io", ...)` with `FIX_MISSING_BINARY` otherwise.
/// - Filters `recipes/` to `.recipe` files, `displays/` to `.display` files, and `systems/` to
///   `.system` files so `README.md` or editor swap files in a source checkout are never copied
///   into `~/.local/share/flat3d/`.
/// - If an error occurs midway after some files were already copied, flushes those partial paths
///   into `installed.txt` best-effort before returning `Err` so a subsequent `uninstall` can still
///   clean everything up cleanly.
pub fn execute(
    plan: &InstallPlan,
    _r: &mut dyn crate::exec::CommandRunner,
) -> Result<crate::api::InstallReport, crate::api::ApiError> {
    use std::{fs, path::Path};
    let roots = install_roots(&plan.home);
    let destinations = plan
        .copies
        .iter()
        .map(|(_, d)| d)
        .chain(plan.trees.iter().map(|(_, d)| d))
        .chain(std::iter::once(&plan.manifest));
    for path in destinations {
        if !inside_roots(path, &roots) {
            return Err(crate::api::ApiError::new(
                "refused",
                &format!("{path} is outside the install folders; fix: {FIX_PLAN}"),
            ));
        }
    }
    for path in &plan.dirs {
        let probe = if path.ends_with('/') {
            path.clone()
        } else {
            format!("{path}/")
        };
        if !inside_roots(&probe, &roots) {
            return Err(crate::api::ApiError::new(
                "refused",
                &format!("{path} is outside the install folders; fix: {FIX_PLAN}"),
            ));
        }
    }
    for (src, _) in &plan.copies {
        if !Path::new(src).is_file() {
            return Err(crate::api::ApiError::new(
                "io",
                &format!("missing {src}; fix: {FIX_MISSING_BINARY}"),
            ));
        }
    }
    let mut written = Vec::new();
    let operation: Result<(), crate::api::ApiError> = (|| {
        for dir in &plan.dirs {
            fs::create_dir_all(dir).map_err(|e| io_error(dir, &e, IO_INSTALL))?;
        }
        for (src, dst) in &plan.copies {
            copy_chmod(src, dst, 0o755)?;
            written.push(dst.clone());
        }
        for (src, dst) in &plan.trees {
            if !Path::new(src).is_dir() {
                continue;
            }
            let data_extension = if Path::new(src).ends_with("recipes") {
                Some("recipe")
            } else if Path::new(src).ends_with("displays") {
                Some("display")
            } else if Path::new(src).ends_with("systems") {
                Some("system")
            } else {
                None
            };
            fs::create_dir_all(dst).map_err(|e| io_error(dst, &e, IO_INSTALL))?;
            let entries = fs::read_dir(src).map_err(|e| io_error(src, &e, IO_INSTALL))?;
            for entry in entries {
                let entry = entry.map_err(|e| io_error(src, &e, IO_INSTALL))?;
                if !entry
                    .file_type()
                    .map_err(|e| io_error(&entry.path().display().to_string(), &e, IO_INSTALL))?
                    .is_file()
                {
                    continue;
                }
                if data_extension.is_some_and(|extension| {
                    entry.path().extension().is_none_or(|e| e != extension)
                }) {
                    continue;
                }
                let dest = format!("{dst}/{}", entry.file_name().to_string_lossy());
                let mode = if data_extension.is_some() {
                    0o644
                } else {
                    0o755
                };
                copy_chmod(&entry.path().display().to_string(), &dest, mode)?;
                written.push(dest);
            }
        }
        Ok(())
    })();
    if let Err(error) = operation {
        if !written.is_empty() {
            let _ = write_manifest(&plan.manifest, &written);
        }
        return Err(error);
    }
    write_manifest(&plan.manifest, &written)?;
    written.push(plan.manifest.clone());
    Ok(crate::api::InstallReport {
        written,
        ran: Vec::new(),
        summary: String::new(),
    })
}

/// Executes an [`UninstallPlan`], restoring recorded Steam `localconfig.vdf` launch options,
/// deleting all installed binaries and manifest-listed files inside `~/.local/`, and pruning empty
/// directories deepest-first.
///
/// # Containment & Idempotency
/// - Any tampered line inside `installed.txt` pointing outside `install_roots` is skipped and
///   noted as `"refused <path>"` in [`crate::api::InstallReport::summary`] rather than unlinked.
/// - Missing files (`ErrorKind::NotFound`) are ignored so running `uninstall` twice succeeds.
/// - Uses non-recursive `fs::remove_dir` on `created_dirs` in deepest-first order so shared user
///   directories like `~/.local/bin` or `~/.local/share` are removed *only* when completely empty
///   and never touch unrelated user programs or data.
pub fn execute_uninstall(
    plan: &UninstallPlan,
    _r: &mut dyn crate::exec::CommandRunner,
) -> Result<crate::api::InstallReport, crate::api::ApiError> {
    use std::{fs, io::ErrorKind};
    let roots = install_roots(&plan.home);
    let mut written = Vec::new();
    let mut notes = Vec::new();
    remove_recorded_launch_options(plan)?;
    let mut paths = plan.removes.clone();
    if let Ok(contents) = fs::read_to_string(&plan.manifest) {
        paths.extend(contents.lines().map(str::to_string));
    }
    paths.push(plan.manifest.clone());
    for path in paths {
        if !inside_roots(&path, &roots) {
            notes.push(format!("refused {path}"));
            continue;
        }
        match fs::remove_file(&path) {
            Ok(()) => written.push(path),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => {
                return Err(crate::api::ApiError::new(
                    "io",
                    &format!("{path}: {e}; fix: {FIX_UNINSTALL}"),
                ));
            }
        }
    }
    for dir in created_dirs(&plan.home) {
        let _ = fs::remove_dir(&dir);
    }
    Ok(crate::api::InstallReport {
        written,
        ran: Vec::new(),
        summary: notes.join("; "),
    })
}

/// Iterates over Steam `<appid>.txt` change journals in `plan.launch_records` (`<data_dir>/undo`)
/// and splices `flat3d-run` out of every Steam user profile's
/// `~/.local/share/Steam/userdata/<id>/config/localconfig.vdf`.
///
/// # Why Corrupt, Future-Version, or Active-Route Journals Are Preserved
/// - If a `<appid>.txt` journal is unreadable, uses an unrecognized format version, fails
///   `flat3d-journal 1` parsing, or one of the Steam `localconfig.vdf` files could not be parsed
///   or atomically written (`all_done == false`), a warning is printed to stderr and that journal
///   file is kept untouched on disk so the user never loses the original launch-line audit trail.
/// - Once `flat3d-run` is removed across all readable `localconfig.vdf` files, the
///   [`crate::undo::JournalEntry::LaunchOptions`] entry is removed from the journal: if no route
///   changes remain (`!journal.has_route_changes()`), `<appid>.txt` is deleted; otherwise the
///   journal is atomically re-saved so staged game files remain undoable.
/// - Prunes `plan.launch_records` (`<data_dir>/undo`) when empty after cleanup.
fn remove_recorded_launch_options(plan: &UninstallPlan) -> Result<(), crate::api::ApiError> {
    use std::{fs, io::ErrorKind, path::Path};
    let records = Path::new(&plan.launch_records);
    let entries = match fs::read_dir(records) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_error(&plan.launch_records, &error, FIX_UNINSTALL)),
    };
    let steam = Path::new(&plan.home).join(crate::steam::DEFAULT_STEAM_ROOT);
    let userdata = match fs::read_dir(steam.join("userdata")) {
        Ok(entries) => entries.filter_map(Result::ok).collect::<Vec<_>>(),
        Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            return Err(io_error(
                &steam.display().to_string(),
                &error,
                FIX_UNINSTALL,
            ));
        }
    };
    for entry in entries {
        let entry = entry.map_err(|error| io_error(&plan.launch_records, &error, FIX_UNINSTALL))?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("txt") {
            continue;
        }
        let Some(appid) = path
            .file_stem()
            .and_then(|value| value.to_str())
            .and_then(|value| value.parse::<u32>().ok())
        else {
            continue;
        };
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("warning: keeping unreadable change journal for {appid}: {error}");
                continue;
            }
        };
        let mut journal = match crate::undo::Journal::from_text(&text) {
            Ok(journal) if journal.key == crate::recipes::StoreKey::Steam(appid) => journal,
            Ok(journal) => {
                eprintln!(
                    "warning: keeping mismatched change journal for {appid}: key is {}",
                    journal.key
                );
                continue;
            }
            Err(error) => {
                eprintln!("warning: keeping corrupt change journal for {appid}: {error}");
                continue;
            }
        };
        let Some((before, applied)) = journal.launch_options() else {
            continue;
        };
        let record = crate::launch_options::LaunchRecord {
            version: crate::launch_options::LAUNCH_RECORD_VERSION,
            before: before.to_string(),
            applied: applied.to_string(),
        };
        let mut all_done = true;
        for user in &userdata {
            let config = user.path().join("config/localconfig.vdf");
            let current = match fs::read_to_string(&config) {
                Ok(text) => text,
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => {
                    eprintln!("warning: could not read {}: {error}", config.display());
                    all_done = false;
                    continue;
                }
            };
            match crate::steam::remove_recorded_wrapper(&current, appid, &record) {
                Ok(Some(updated)) => {
                    if let Err(error) = crate::fsx::write_atomic(&config, updated.as_bytes()) {
                        eprintln!("warning: could not write {}: {error}", config.display());
                        all_done = false;
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    eprintln!("warning: could not restore {}: {error}", config.display());
                    all_done = false;
                }
            }
        }
        if all_done {
            journal
                .entries
                .retain(|item| !matches!(item, crate::undo::JournalEntry::LaunchOptions { .. }));
            if journal.has_route_changes() {
                crate::fsx::write_atomic(&path, journal.to_text().as_bytes()).map_err(|error| {
                    io_error(&path.display().to_string(), &error, FIX_UNINSTALL)
                })?;
            } else {
                fs::remove_file(&path).map_err(|error| {
                    io_error(&path.display().to_string(), &error, FIX_UNINSTALL)
                })?;
            }
        }
    }
    let _ = fs::remove_dir(records);
    Ok(())
}

/// Formats a filesystem `std::io::Error` into an `ApiError("io", "<path>: <error>; fix: <fix>")`.
fn io_error(path: &str, error: &std::io::Error, fix: &str) -> crate::api::ApiError {
    crate::api::ApiError::new("io", &format!("{path}: {error}; fix: {fix}"))
}

/// Returns the two trailing-slash-terminated prefixes (`<home>/.local/bin/` and
/// `<home>/.local/share/flat3d/`) inside which `install` and `uninstall` are permitted to write or
/// delete files.
fn install_roots(home: &str) -> Vec<String> {
    vec![
        format!("{home}/.local/bin/"),
        format!("{home}/.local/share/flat3d/"),
    ]
}

/// Returns directories created by `install` ordered deepest-first so non-recursive `fs::remove_dir`
/// during `uninstall` prunes empty directories cleanly up to `<home>/.local` without failing on
/// parents before children are removed.
fn created_dirs(home: &str) -> Vec<String> {
    [
        ".local/share/flat3d/recipes",
        ".local/share/flat3d/displays",
        ".local/share/flat3d/systems",
        ".local/share/flat3d/undo",
        ".local/share/flat3d",
        ".local/share",
        ".local/bin",
        ".local",
    ]
    .into_iter()
    .map(|entry| format!("{home}/{entry}"))
    .collect()
}

/// Verifies that `path` contains no `..` (`Component::ParentDir`) traversal segments and starts
/// with one of the allowed `roots` prefixes.
fn inside_roots(path: &str, roots: &[String]) -> bool {
    !std::path::Path::new(path)
        .components()
        .any(|c| c == std::path::Component::ParentDir)
        && roots.iter().any(|root| path.starts_with(root))
}

/// Merges newly written `files` into any existing entries in `installed.txt` (deduplicated while
/// preserving insertion order) and writes the newline-terminated manifest to `path`.
///
/// Merging rather than overwriting ensures re-running `install` from a partial directory never
/// forgets files written by an earlier install run before `uninstall` cleans them up.
fn write_manifest(path: &str, files: &[String]) -> Result<(), crate::api::ApiError> {
    let mut all: Vec<String> = Vec::new();
    if let Ok(existing) = std::fs::read_to_string(path) {
        all.extend(
            existing
                .lines()
                .filter(|l| !l.is_empty())
                .map(str::to_string),
        );
    }
    for file in files {
        if !all.contains(file) {
            all.push(file.clone());
        }
    }
    let body = if all.is_empty() {
        String::new()
    } else {
        format!("{}\n", all.join("\n"))
    };
    std::fs::write(path, body).map_err(|e| io_error(path, &e, IO_INSTALL))
}

/// Copies `src` to `dst` via a sibling `<dst>.tmp` staging file with Unix permissions `mode`, then
/// atomically renames `<dst>.tmp` over `dst` (avoiding `ETXTBSY` text-file-busy failures when
/// upgrading a running `flat3d-inject` binary in place).
fn copy_chmod(src: &str, dst: &str, mode: u32) -> Result<(), crate::api::ApiError> {
    place(dst, mode, |tmp| std::fs::copy(src, tmp).map(|_| ()))
}

/// Stages file content into `<dst>.tmp` via `fill`, applies Unix permissions `mode`, and renames
/// over `dst`, unlinking `<dst>.tmp` on any failure.
fn place(
    dst: &str,
    mode: u32,
    fill: impl FnOnce(&str) -> std::io::Result<()>,
) -> Result<(), crate::api::ApiError> {
    let tmp = format!("{dst}.tmp");
    let result = (|| {
        fill(&tmp).map_err(|e| io_error(dst, &e, IO_INSTALL))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))
                .map_err(|e| io_error(dst, &e, IO_INSTALL))?;
        }
        let _ = mode;
        std::fs::rename(&tmp, dst).map_err(|e| io_error(dst, &e, IO_INSTALL))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}
