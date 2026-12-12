//! Pure planning and transactional application of the Geo-11 Direct3D 11 stereo route
//! (`route: geo11`).
//!
//! # Architectural Purpose
//! Direct3D 11 games running under Proton on Linux/SteamOS achieve native geometric stereoscopic
//! 3D on the Xreal One Pro's `3840x1080` Full-SBS display through **Geo-11** (a modern 64-bit
//! 3DMigoto/NVAPI geometric stereo driver). Unlike UEVR's runtime process attach, Geo-11 loads as
//! a local Direct3D proxy DLL placed alongside the game's `.exe` (`geo11-exe`) and activated via
//! Wine's `WINEDLLOVERRIDES`.
//!
//! # Two-Layer Overlay Staging & INI Configuration
//! [`plan_files_in`] computes a pure, deterministic `Vec<FileStep>` before [`apply_in`] touches the
//! game folder:
//! 1. **Pre-Clean (`geo11-remove-first`)**: Optional `;`-separated relative paths under the `.exe`
//!    directory that conflict with Geo-11 are scheduled as [`FileStep::Remove`] (moved to
//!    `.flat3d-backup` during `apply_in` so `undo` restores them identically).
//! 2. **Community Fix Layer (`geo11-fix`)**: When a recipe names a HelixVision / 3DMigoto community
//!    shader fix pin, its unpacked directory (located by shallowest `d3dx.ini` or `d3d11.dll` up to
//!    depth 3) contributes `ShaderFixes/`, custom `.ini` configs, and helper DLLs (such as
//!    `dxgi.dll`), while filtering out root clutter (`uninstall*.bat`, `readme*`, `*.url`,
//!    `.flat3d-fetch`).
//! 3. **Core Geo-11 `x64` Overlay (`geo11`)**: Unless the fix already ships its own `d3dxdm.ini`
//!    (meaning it already bundles Geo-11 direct mode), overlays `d3d11.dll`, `nvapi64.dll`, and
//!    `d3dxdm.ini` (plus `d3dx.ini` when the fix omits one) from `<cache_dir>/geo11/<version>/.../x64/`.
//!    Case-insensitive filename collisions between the fix (typically older 3DMigoto DLLs) and the
//!    Geo-11 `x64` overlay resolve in favor of the Geo-11 overlay.
//! 4. **Linux Case-Insensitive Path Matching ([`existing_case_path`])**: Windows archives often
//!    spell `ShaderFixes/` differently from pre-existing folders on a case-sensitive Linux `ext4` /
//!    `btrfs` partition (e.g., `shaderfixes/`). Every destination path resolves existing ASCII-case
//!    variants on disk so files merge cleanly instead of creating split sibling directories.
//! 5. **Direct-Mode SBS & `d3dx.ini` Patching ([`d3dx_patch`], [`patch_d3dxdm`])**:
//!    - Root `d3dxdm.ini` is patched as a [`FileStep::Write`] with `direct_mode=sbs` (matching
//!      Xreal One Pro `3840x1080` Full-SBS by default, configurable via `geo11-layout`),
//!      `dm_separation` (`0..=100`, default `40`), and `dm_convergence` (`> 0.0`, default `2.0`).
//!    - Root `d3dx.ini` is patched in place with `[Stereo] force_stereo=2` plus any `;`-delimited
//!      `Key=Value` overrides from `geo11-d3dx`, preserving CRLF/LF endings and spacing.
//! 6. **`WINEDLLOVERRIDES` Selection**: Emits `WINEDLLOVERRIDES="d3d11,nvapi64=n,b"`, automatically
//!    expanding to `"d3d11,nvapi64,dxgi=n,b"` whenever any staged step writes `dxgi.dll` into the
//!    executable's folder.
//!
//! # Transactional Execution & Rollback ([`apply_in`])
//! Refuses (`refused:`) if `.flat3d-applied` or any `.flat3d-backup` file already exists in the
//! executable directory or at any planned destination path. Creates `.flat3d-applied`, backs up
//! removed/overwritten files via `.flat3d-backup.partial` -> `.flat3d-backup`, records newly made
//! subdirectories via [`crate::undo::create_dir_all_recorded`], and calls
//! [`crate::undo::rollback`] to leave zero trace if any file operation fails.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

/// Stereoscopic frame-packing layout written to `direct_mode` in Geo-11's `d3dxdm.ini`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// Side-by-Side left-eye-first (`direct_mode=sbs`); standard mode for Xreal One Pro `3840x1080`
    /// Full-SBS 3D hardware mode.
    Sbs,
    /// Top-and-Bottom (`direct_mode=tab`).
    Tab,
    /// Reversed Side-by-Side right-eye-first (`direct_mode=sbs_reversed`).
    SbsRev,
    /// Reversed Top-and-Bottom (`direct_mode=tab_reversed`).
    TabRev,
}

use crate::injectors::uevr::MARKER_FILE;
use crate::injectors::{fetch, ApplyContext, RouteEnv, RouteHandler};
use crate::recipes::{self, RouteSettings, GEO11_KEYS};
use crate::undo::{Replaced, UndoRecord};

/// [`RouteHandler`] implementation for Direct3D 11 Geo-11 (`route: geo11`, `#434`).
pub struct Geo11Route;

/// Single static [`RouteHandler`] value exported by the Geo-11 route module (`#434`).
pub static ROUTE: Geo11Route = Geo11Route;

impl RouteHandler for Geo11Route {
    /// Returns `"geo11"`, matched against `route: geo11` in `.recipe` files.
    fn id(&self) -> &'static str {
        "geo11"
    }

    /// Returns [`GEO11_KEYS`] (`geo11-fix` and `geo11-exe` required, plus five optional keys).
    fn allowed_keys(&self) -> &'static [&'static str] {
        &GEO11_KEYS
    }

    /// Validates `geo11-*` domain constraints and ensures `"geo11-fix"` and `"geo11-exe"` are
    /// present.
    fn check_settings(&self, settings: &RouteSettings) -> Result<(), String> {
        if settings.is_empty() {
            return Err("route settings are missing required keys".into());
        }
        for (key, value) in settings {
            let valid = match key.as_str() {
                "geo11-exe" => !value.trim().is_empty(),
                "geo11-fix" => recipes::is_pin_key(value),
                "geo11-layout" => matches!(
                    value.as_str(),
                    "sbs" | "tab" | "sbs_reversed" | "tab_reversed"
                ),
                "geo11-separation" => value.parse::<u32>().is_ok_and(|n| n <= 100),
                "geo11-convergence" => value.parse::<f32>().is_ok_and(|n| n.is_finite() && n > 0.0),
                "geo11-d3dx" => recipes::valid_pairs(value),
                "geo11-remove-first" => recipes::valid_relative_paths(value),
                _ => false,
            };
            if !valid {
                return Err(format!("bad value for `{key}`: `{value}`"));
            }
        }
        for required in &GEO11_KEYS[0..2] {
            if !settings.contains_key(*required) {
                return Err(format!("missing required key `{required}`"));
            }
        }
        Ok(())
    }

    /// Returns `["geo11"]` plus the optional `geo11-fix` pin key when configured.
    fn pins_to_fetch(&self, settings: &RouteSettings) -> Vec<String> {
        let mut keys = vec!["geo11".to_string()];
        keys.extend(settings.get("geo11-fix").cloned());
        keys
    }

    /// Stages the Geo-11 overlay and shader fixes into the game folder and produces the
    /// `WINEDLLOVERRIDES` [`RouteEnv`].
    fn apply(&self, ctx: &ApplyContext<'_>) -> Result<(UndoRecord, RouteEnv), String> {
        let (applied, env) = apply_in(
            &ctx.paths.cache(),
            &ctx.game.install_dir,
            ctx.game.appid,
            ctx.settings,
            ctx.pins,
        )?;
        Ok((applied.record, env))
    }
}

/// Validated stereo parameters and `d3dx.ini` key overrides derived from a recipe's `geo11-*` lines.
#[derive(Debug, Clone, PartialEq)]
pub struct Geo11Settings {
    /// Output stereo packing mode (`sbs` by default).
    pub layout: Layout,
    /// Interaxial eye separation percentage (`0..=100`, default `40`) written to `dm_separation`.
    pub separation: u32,
    /// Zero-parallax convergence plane distance (`> 0.0`, default `2.0`) written to `dm_convergence`.
    pub convergence: f32,
    /// Ordered `(key, value)` edits applied to `d3dx.ini`, seeded with `("force_stereo", "2")` so
    /// Geo-11 enables stereo rendering without requiring an NVIDIA 3D Vision USB emitter.
    pub d3dx: Vec<(String, String)>,
}

impl Default for Geo11Settings {
    /// Default Full-SBS Geo-11 tuning (`layout: Sbs`, `separation: 40`, `convergence: 2.0`,
    /// `force_stereo=2`).
    fn default() -> Self {
        Self {
            layout: Layout::Sbs,
            separation: 40,
            convergence: 2.0,
            d3dx: vec![("force_stereo".into(), "2".into())],
        }
    }
}

impl Geo11Settings {
    /// Parse and validate all `geo11-*` tuning keys from a recipe's [`RouteSettings`].
    ///
    /// Starts from [`Geo11Settings::default`] and folds in `geo11-layout`, `geo11-separation`,
    /// `geo11-convergence`, `geo11-d3dx` (`;`-separated `k=v` pairs forbidding embedded `=`, `\r`,
    /// or `\n`), and pre-validates `geo11-remove-first` relative paths.
    ///
    /// # Errors
    /// Returns `"bad-recipe: ..."` on out-of-range numbers, unknown layouts, malformed `geo11-d3dx`
    /// pairs, or path-escaping `geo11-remove-first` entries.
    pub fn from_route(m: &RouteSettings) -> Result<Self, String> {
        let mut s = Self::default();
        for (key, value) in m {
            if !GEO11_KEYS.contains(&key.as_str()) {
                continue;
            }
            match key.as_str() {
                "geo11-layout" => {
                    s.layout = match value.as_str() {
                        "sbs" => Layout::Sbs,
                        "tab" => Layout::Tab,
                        "sbs_reversed" => Layout::SbsRev,
                        "tab_reversed" => Layout::TabRev,
                        _ => return Err(bad_recipe(format!("invalid geo11-layout: {value}; expected sbs, tab, sbs_reversed or tab_reversed"))),
                    };
                }
                "geo11-separation" => {
                    s.separation =
                        value
                            .parse::<u32>()
                            .ok()
                            .filter(|n| *n <= 100)
                            .ok_or_else(|| {
                                bad_recipe(format!(
                                    "invalid geo11-separation: {value}; expected 0..=100"
                                ))
                            })?;
                }
                "geo11-convergence" => {
                    s.convergence = value.parse::<f32>().ok().filter(|n| n.is_finite() && *n > 0.0)
                        .ok_or_else(|| bad_recipe(format!("invalid geo11-convergence: {value}; expected a number greater than 0")))?;
                }
                "geo11-d3dx" => {
                    for part in value.split(';') {
                        let Some((k, v)) = part.split_once('=') else {
                            return Err(bad_recipe(format!("invalid geo11-d3dx pair: {part}")));
                        };
                        // Same rule as Geo11Route::check_settings, plus no line breaks,
                        // which would inject extra lines into d3dx.ini.
                        let (k, v) = (k.trim(), v.trim());
                        if k.is_empty()
                            || v.is_empty()
                            || v.contains('=')
                            || part.contains(['\r', '\n'])
                        {
                            return Err(bad_recipe(format!("invalid geo11-d3dx pair: {part}")));
                        }
                        s.d3dx.push((k.to_owned(), v.to_owned()));
                    }
                }
                "geo11-remove-first" => {
                    for item in value.split(';') {
                        if !is_inside_relative(item) {
                            return Err(bad_recipe(format!(
                                "invalid geo11-remove-first path: {item}"
                            )));
                        }
                    }
                }
                // geo11-exe and geo11-fix are consumed by plan_files.
                "geo11-exe" | "geo11-fix" => {}
                _ => {}
            }
        }
        Ok(s)
    }
}

/// A relative path made only of normal components (no `..`, `.`, root or drive prefix),
/// the rule `Geo11Route::check_settings` uses for `geo11-remove-first`.
fn is_inside_relative(item: &str) -> bool {
    let p = Path::new(item);
    !item.is_empty()
        && !p.is_absolute()
        && !item.starts_with(['/', '\\'])
        && item.as_bytes().get(1) != Some(&b':')
        && p.components().all(|c| matches!(c, Component::Normal(_)))
}

/// True for a real directory; a symlink to a directory is not walked (no loops).
fn is_real_dir(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

/// Map a [`Layout`] variant to the exact `direct_mode=` token consumed by Geo-11's `d3dxdm.ini`.
pub fn direct_mode(l: Layout) -> &'static str {
    match l {
        Layout::Sbs => "sbs",
        Layout::Tab => "tab",
        Layout::SbsRev => "sbs_reversed",
        Layout::TabRev => "tab_reversed",
    }
}

/// Render a standalone minimal `d3dxdm.ini` payload (`direct_mode`, `dm_separation`,
/// `dm_convergence`), formatting whole-number convergence values with one decimal place (e.g., `2.0`).
pub fn d3dxdm_text(s: &Geo11Settings) -> String {
    let convergence = if s.convergence.fract() == 0.0 {
        format!("{:.1}", s.convergence)
    } else {
        s.convergence.to_string()
    };
    format!(
        "direct_mode={}\ndm_separation={}\ndm_convergence={}\n",
        direct_mode(s.layout),
        s.separation,
        convergence
    )
}

/// Set one INI key in-place while preserving the input's newline convention and separator.
///
/// Search & insertion fallback chain when `key` is not already active in `text`:
/// 1. If an active uncommented `key = ...` line exists (case-insensitively), updates its value in
///    place while keeping its leading indentation, original key casing, and spacing around `=`.
/// 2. Else if a `;key=...` commented template line exists, inserts `key=value` on the line right
///    below it (common in 3DMigoto `d3dx.ini` files).
/// 3. Else if `section` is `Some(sec)`, inserts `key=value` right after `[sec]` (creating `[sec]`
///    at the end of the file if missing).
/// 4. Else if `append` is `true`, appends `key=value` at EOF; otherwise fails with `"bad-recipe: ..."`.
fn set_ini(
    text: &str,
    file: &str,
    key: &str,
    value: &str,
    section: Option<&str>,
    append: bool,
) -> Result<String, String> {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let had_final_newline = text.ends_with('\n');
    let mut lines: Vec<String> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned())
        .collect();
    if had_final_newline && lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let key_eq = |line: &str| {
        let trimmed = line.trim_start();
        if trimmed.starts_with(';') || trimmed.starts_with('#') {
            return false;
        }
        let Some((k, _)) = trimmed.split_once('=') else {
            return false;
        };
        k.trim().eq_ignore_ascii_case(key)
    };
    if let Some(i) = lines.iter().position(|line| key_eq(line)) {
        let line = &lines[i];
        let start = line.len() - line.trim_start().len();
        let trimmed = &line[start..];
        let equal = trimmed.find('=').expect("matched key has equals");
        let left = &trimmed[..equal];
        let sep_start = left.trim_end().len();
        let sep_end = trimmed[equal + 1..].len() - trimmed[equal + 1..].trim_start().len();
        let sep = &trimmed[sep_start..equal + 1 + sep_end];
        lines[i] = format!("{}{}{}{}", &line[..start], left.trim_end(), sep, value);
    } else {
        let commented = lines.iter().position(|line| {
            let t = line.trim_start();
            t.strip_prefix(';')
                .and_then(|s| s.split_once('='))
                .is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(key))
        });
        if let Some(i) = commented {
            lines.insert(i + 1, format!("{key}={value}"));
        } else if let Some(section) = section {
            if let Some(i) = lines
                .iter()
                .position(|line| line.trim().eq_ignore_ascii_case(&format!("[{section}]")))
            {
                lines.insert(i + 1, format!("{key}={value}"));
            } else {
                if !lines.is_empty() && !lines.last().is_some_and(String::is_empty) {
                    lines.push(String::new());
                }
                lines.push(format!("[{section}]"));
                lines.push(format!("{key}={value}"));
            }
        } else if append {
            lines.push(format!("{key}={value}"));
        } else {
            return Err(bad_recipe(format!("{file} has no {key} line")));
        }
    }
    let mut out = lines.join(newline);
    if had_final_newline {
        out.push_str(newline);
    }
    Ok(out)
}

/// Apply all `s.d3dx` key-value overrides onto a base `d3dx.ini` text.
///
/// Automatically targets `[Stereo]` for `force_stereo` and `[Device]` for `get_resolution_from` if
/// neither an active nor `;`-commented line exists; requires any other `geo11-d3dx` key to match an
/// active or `;`-commented key already present in `d3dx.ini` (`append = false`) so typos in recipes
/// fail loudly with `"bad-recipe: d3dx.ini has no <key> line"`.
pub fn d3dx_patch(ini: &str, s: &Geo11Settings) -> Result<String, String> {
    let mut out = ini.to_owned();
    for (key, value) in &s.d3dx {
        let section = match key.to_ascii_lowercase().as_str() {
            "force_stereo" => Some("Stereo"),
            "get_resolution_from" => Some("Device"),
            _ => None,
        };
        out = set_ini(&out, "d3dx.ini", key, value, section, false)?;
    }
    Ok(out)
}

/// Patch Geo-11's `d3dxdm.ini` text with `direct_mode`, `dm_separation`, and `dm_convergence` from
/// `s`, appending any key missing from the upstream template (`append = true`).
fn patch_d3dxdm(ini: &str, s: &Geo11Settings) -> Result<String, String> {
    let mut out = ini.to_owned();
    for (key, value) in [
        ("direct_mode", direct_mode(s.layout).to_owned()),
        ("dm_separation", s.separation.to_string()),
        (
            "dm_convergence",
            if s.convergence.fract() == 0.0 {
                format!("{:.1}", s.convergence)
            } else {
                s.convergence.to_string()
            },
        ),
    ] {
        out = set_ini(&out, "d3dxdm.ini", key, &value, None, true)?;
    }
    Ok(out)
}

/// One planned filesystem mutation produced by [`plan_files_in`] and executed by [`apply_in`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileStep {
    /// Move a conflicting pre-existing file out of the way (to `<path>.flat3d-backup`) prior to
    /// staging Geo-11 files (`geo11-remove-first`).
    Remove(PathBuf),
    /// Copy an unmodified binary or shader file from the unpacked cache (`from`) into the game
    /// folder (`to`).
    Copy {
        /// Source file path in `<cache_dir>`.
        from: PathBuf,
        /// Case-resolved destination path under the game executable's folder.
        to: PathBuf,
    },
    /// Write patched configuration text (`d3dx.ini` or `d3dxdm.ini`) to `to`.
    Write {
        /// Case-resolved destination INI path at the executable root.
        to: PathBuf,
        /// Patched INI contents preserving original newline style.
        text: String,
    },
}

/// Prefix `message` with `"bad-recipe: "`.
fn bad_recipe(message: impl AsRef<str>) -> String {
    format!("bad-recipe: {}", message.as_ref())
}

/// Prefix `message` with `"not-found: "`.
fn not_found(message: impl AsRef<str>) -> String {
    format!("not-found: {}", message.as_ref())
}

/// Read all entries in `dir` sorted lexicographically by [`PathBuf`] for deterministic planning.
fn sorted_entries(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut entries = fs::read_dir(dir)?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<Vec<_>, _>>()?;
    entries.sort();
    Ok(entries)
}

/// Return `true` when `s` is a valid non-`TBD` single folder name segment suitable for looking up
/// `<cache_dir>/<key>/<version>/`.
fn is_plain_folder_name(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with("TBD")
        && s != "."
        && s != ".."
        && !s.contains(['/', '\\', ':', '\0'])
}

/// Look up `key`'s pinned version folder name in `pins`, returning `None` if unknown or unpinned.
fn known_pin_version(
    pins: &std::collections::BTreeMap<String, fetch::Pin>,
    key: &str,
) -> Option<String> {
    let pin = pins.get(key)?;
    if is_plain_folder_name(&pin.version) {
        Some(pin.version.clone())
    } else {
        None
    }
}

/// Return `true` for top-level children of `<cache_dir>/<key>/` that must be skipped when searching
/// directly under `<key>/` (hidden files like `.fetch.lock`, `.tmp` staging directories, and
/// sibling version subdirectories containing their own `.flat3d-fetch` receipt).
fn should_skip_root_child(path: &Path) -> bool {
    let Some(name) = path.file_name() else {
        return false;
    };
    let lower = name.to_string_lossy().to_ascii_lowercase();
    if lower.starts_with('.') || lower.ends_with(".tmp") {
        return true;
    }
    if is_real_dir(path) && path.join(fetch::MARKER).is_file() {
        return true;
    }
    false
}

/// Resolve the cache directory to search for `key`: prefers `<cache_dir>/<key>/<pin.version>/`
/// (with `filter_root_children = false`) when that directory exists on disk, falling back to
/// `<cache_dir>/<key>/` (with `filter_root_children = true`) for manually unpacked fixtures.
fn cache_search_scope(
    cache_dir: &Path,
    key: &str,
    pins: &std::collections::BTreeMap<String, fetch::Pin>,
) -> (PathBuf, bool) {
    let key_dir = cache_dir.join(key);
    if let Some(v) = known_pin_version(pins, key) {
        let version_dir = key_dir.join(v);
        if is_real_dir(&version_dir) {
            return (version_dir, false);
        }
    }
    (key_dir, true)
}

/// Return the shallowest directory matching `name`, with sorted path order breaking ties.
fn find_dir(
    root: &Path,
    max_depth: usize,
    name: &str,
    filter_root_children: bool,
) -> io::Result<Option<PathBuf>> {
    if !root.is_dir() {
        return Ok(None);
    }
    let mut level = vec![root.to_path_buf()];
    for depth in 0..=max_depth {
        level.sort();
        if let Some(found) = level.iter().find(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))
        }) {
            return Ok(Some(found.clone()));
        }
        if depth == max_depth {
            break;
        }
        let mut next = Vec::new();
        for dir in level {
            for path in sorted_entries(&dir)? {
                if filter_root_children && dir == root && should_skip_root_child(&path) {
                    continue;
                }
                if is_real_dir(&path) {
                    next.push(path);
                }
            }
        }
        level = next;
    }
    Ok(None)
}

/// Breadth-first search up to `max_depth` below `root` for the shallowest directory containing a
/// regular file named `name` (case-insensitively), breaking ties lexicographically.
fn find_file_parent(
    root: &Path,
    max_depth: usize,
    name: &str,
    filter_root_children: bool,
) -> io::Result<Option<PathBuf>> {
    if !root.is_dir() {
        return Ok(None);
    }
    let mut level = vec![root.to_path_buf()];
    for depth in 0..=max_depth {
        level.sort();
        for dir in &level {
            if sorted_entries(dir)?.iter().any(|p| {
                if filter_root_children && dir == root && should_skip_root_child(p) {
                    return false;
                }
                p.is_file()
                    && p.file_name()
                        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))
            }) {
                return Ok(Some(dir.clone()));
            }
        }
        if depth == max_depth {
            break;
        }
        let mut next = Vec::new();
        for dir in level {
            for path in sorted_entries(&dir)? {
                if filter_root_children && dir == root && should_skip_root_child(&path) {
                    continue;
                }
                if is_real_dir(&path) {
                    next.push(path);
                }
            }
        }
        level = next;
    }
    Ok(None)
}

/// Every regular file below `root`. With `filter_root_children`, the direct children of
/// `root` that `should_skip_root_child` names (staging and other-version folders) are left
/// out, the same rule the search uses.
fn regular_files(root: &Path, filter_root_children: bool) -> io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let entries = sorted_entries(&dir)?;
        for path in entries.into_iter().rev() {
            if filter_root_children && dir == root && should_skip_root_child(&path) {
                continue;
            }
            if is_real_dir(&path) {
                dirs.push(path);
            } else if path.is_file() {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Return `true` for top-level community-fix documentation, uninstaller scripts, web shortcuts, and
/// fetch markers that should never be copied into a game's executable directory.
fn root_ignored(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("uninstall") && n.ends_with(".bat")
        || n.starts_with("readme")
        || n.ends_with(".url")
        || n == ".flat3d-fetch"
}

/// `base/rel`, with each component that already exists under another ASCII case (for
/// example `shaderfixes/` for `ShaderFixes/`) spelled the way it is on disk. An exact
/// match wins over a case-insensitive one; sorted order breaks ties.
fn existing_case_path(base: &Path, rel: &Path) -> PathBuf {
    let mut out = base.to_path_buf();
    let mut on_disk = true;
    for comp in rel.components() {
        let name = comp.as_os_str();
        if on_disk && !out.join(name).exists() {
            let found = sorted_entries(&out).ok().and_then(|entries| {
                entries.into_iter().find(|p| {
                    p.file_name().is_some_and(|n| {
                        n.to_string_lossy()
                            .eq_ignore_ascii_case(&name.to_string_lossy())
                    })
                })
            });
            match found {
                Some(found) => {
                    out = found;
                    continue;
                }
                None => on_disk = false,
            }
        }
        out.push(name);
    }
    out
}

/// Plan the ordered [`FileStep`] list for staging Geo-11 into `game_dir` using the compiled-in
/// [`fetch::PINS`] manifest. Makes zero modifications to `game_dir`.
pub fn plan_files(
    cache_dir: &Path,
    game_dir: &Path,
    m: &RouteSettings,
) -> Result<Vec<FileStep>, String> {
    plan_files_in(cache_dir, game_dir, m, &fetch::parse_pins(fetch::PINS))
}

/// Pure planning engine behind [`plan_files`], parameterized by an explicit `pins` table.
///
/// Validates `Geo11Settings` and `geo11-exe`, locates the unpacked `geo11-fix` (if configured) and
/// core `geo11` `x64/` directory inside `cache_dir`, merges their files with case-insensitive
/// overlay precedence, patches root `d3dx.ini` and `d3dxdm.ini` in memory, and returns steps sorted
/// deterministically: all [`FileStep::Remove`]s first, followed by [`FileStep::Copy`]s, followed by
/// [`FileStep::Write`]s.
///
/// # Errors
/// Returns `"bad-recipe: ..."`, `"not-found: ..."`, or `"io: ..."` if settings are invalid, the
/// target executable or fetched pins are missing, or `d3dx.ini` lacks a requested key.
pub fn plan_files_in(
    cache_dir: &Path,
    game_dir: &Path,
    m: &RouteSettings,
    pins: &std::collections::BTreeMap<String, fetch::Pin>,
) -> Result<Vec<FileStep>, String> {
    let settings = Geo11Settings::from_route(m)?;
    let exe = m
        .get("geo11-exe")
        .ok_or_else(|| bad_recipe("geo11-exe is missing"))?;
    if !is_inside_relative(exe) {
        return Err(bad_recipe(format!(
            "geo11-exe must be a relative path inside the game folder: {exe}"
        )));
    }
    let exe_path = game_dir.join(exe);
    if !exe_path.is_file() {
        return Err(not_found(format!(
            "Geo-11 executable not found at {}",
            exe_path.display()
        )));
    }
    let game_root = exe_path.parent().unwrap_or(game_dir);
    let remove_paths = m
        .get("geo11-remove-first")
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    let mut steps = Vec::new();
    for rel in remove_paths.split(';').filter(|s| !s.is_empty()) {
        let found = existing_case_path(game_root, Path::new(rel));
        if fs::symlink_metadata(&found).is_ok() {
            steps.push(FileStep::Remove(found));
        }
    }

    let fix_name = m.get("geo11-fix");
    let mut fix_filter = false;
    let fix_root = if let Some(name) = fix_name {
        if !recipes::is_pin_key(name) {
            return Err(bad_recipe(format!(
                "geo11-fix must be a pin key ([a-z0-9-]+): {name}"
            )));
        }
        let (search_root, filter) = cache_search_scope(cache_dir, name, pins);
        if !search_root.is_dir() {
            return Err(not_found(format!(
                "{name} is not fetched; run flat3d-inject setup fetch {name}"
            )));
        }
        let found = find_file_parent(&search_root, 3, "d3dx.ini", filter)
            .map_err(|e| io_error("search", &search_root, &e))?
            .or(find_file_parent(&search_root, 3, "d3d11.dll", filter)
                .map_err(|e| io_error("search", &search_root, &e))?);
        if found.is_none() {
            return Err(not_found(format!(
                "{name} is not fetched; run flat3d-inject setup fetch {name}"
            )));
        }
        // When the fix sits directly in the key folder, the copy walk below starts there
        // and must skip the same staging and other-version folders the search skipped.
        fix_filter = filter && found.as_deref() == Some(search_root.as_path());
        found
    } else {
        None
    };

    let fix_has_dm = fix_root
        .as_ref()
        .is_some_and(|r| r.join("d3dxdm.ini").is_file());
    let overlay = if fix_has_dm {
        None
    } else {
        let (search_root, filter) = cache_search_scope(cache_dir, "geo11", pins);
        let found = find_dir(&search_root, 3, "x64", filter)
            .map_err(|e| io_error("search", &search_root, &e))?;
        if found.is_none() {
            return Err(not_found(
                "geo11 is not fetched; run flat3d-inject setup fetch geo11",
            ));
        }
        found
    };

    let mut copies = Vec::<(PathBuf, PathBuf, bool)>::new();
    if let Some(root) = &fix_root {
        for from in regular_files(root, fix_filter).map_err(|e| io_error("search", root, &e))? {
            let rel = from.strip_prefix(root).expect("walked below root");
            if rel.components().count() == 1
                && from
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(root_ignored)
            {
                continue;
            }
            copies.push((from.clone(), rel.to_path_buf(), false));
        }
    }
    if let Some(root) = &overlay {
        for name in ["d3d11.dll", "nvapi64.dll", "d3dxdm.ini"] {
            let from = root.join(name);
            if from.is_file() {
                copies.push((from, PathBuf::from(name), true));
            }
        }
        if fix_root
            .as_ref()
            .is_none_or(|r| !r.join("d3dx.ini").is_file())
        {
            let from = root.join("d3dx.ini");
            if from.is_file() {
                copies.push((from, PathBuf::from("d3dx.ini"), true));
            }
        }
    }

    // Resolve case-insensitive collisions; overlay entries replace fix entries.
    copies.sort_by(|a, b| a.1.cmp(&b.1));
    let mut resolved = Vec::<(PathBuf, PathBuf, bool)>::new();
    for item in copies {
        if let Some(pos) = resolved.iter().position(|old| {
            old.1
                .to_string_lossy()
                .eq_ignore_ascii_case(&item.1.to_string_lossy())
        }) {
            if item.2 {
                resolved[pos] = item;
            }
        } else {
            resolved.push(item);
        }
    }
    for (from, to, _) in resolved {
        let to = existing_case_path(game_root, &to);
        let lower = to
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let at_root = to.parent() == Some(game_root);
        if at_root && lower == "d3dx.ini" {
            let text = fs::read_to_string(&from)
                .map_err(|e| format!("{}: cannot read {}: {e}", "io", from.display()))?;
            steps.push(FileStep::Write {
                to,
                text: d3dx_patch(&text, &settings)?,
            });
        } else if at_root && lower == "d3dxdm.ini" {
            let text = fs::read_to_string(&from)
                .map_err(|e| format!("io: cannot read {}: {e}", from.display()))?;
            steps.push(FileStep::Write {
                to,
                text: patch_d3dxdm(&text, &settings)?,
            });
        } else {
            steps.push(FileStep::Copy { from, to });
        }
    }
    let split = steps
        .iter()
        .position(|s| !matches!(s, FileStep::Remove(_)))
        .unwrap_or(steps.len());
    let (removes, rest) = steps.split_at_mut(split);
    removes.sort_by_key(|s| match s {
        FileStep::Remove(p) => p.clone(),
        _ => unreachable!(),
    });
    // Copies sorted by destination, then Writes sorted by destination.
    rest.sort_by_key(|s| match s {
        FileStep::Copy { to, .. } => (false, to.clone()),
        FileStep::Write { to, .. } => (true, to.clone()),
        _ => unreachable!(),
    });
    Ok(steps)
}

/// Format a filesystem [`io::Error`] with the `"io: cannot <action> <path>: <e>"` coded prefix.
fn io_error(action: &str, path: &Path, e: &io::Error) -> String {
    format!("io: cannot {action} {}: {e}", path.display())
}

/// Plan and transactionally stage the Geo-11 route into `game_dir` using the compiled-in
/// [`fetch::PINS`] table, returning the undo record wrapped in [`Applied`] and the `WINEDLLOVERRIDES`
/// [`RouteEnv`].
pub fn apply(
    cache_dir: &Path,
    game_dir: &Path,
    appid: u32,
    m: &RouteSettings,
) -> Result<(Applied, RouteEnv), String> {
    apply_in(
        cache_dir,
        game_dir,
        appid,
        m,
        &fetch::parse_pins(fetch::PINS),
    )
}

/// Execute [`plan_files_in`] transactionally on `game_dir` against the supplied `pins` table.
///
/// Refuses (`"refused: ..."`) when `.flat3d-applied` or any `.flat3d-backup` file is already present
/// in the executable directory or alongside any planned target file. Backs up replaced files via a
/// `.flat3d-backup.partial` temporary copy before renaming to `.flat3d-backup`, rolls back every
/// mutation via [`crate::undo::rollback`] if any step fails, and returns `WINEDLLOVERRIDES` set to
/// `"d3d11,nvapi64,dxgi=n,b"` (if `dxgi.dll` was staged at the executable root) or
/// `"d3d11,nvapi64=n,b"`.
pub fn apply_in(
    cache_dir: &Path,
    game_dir: &Path,
    appid: u32,
    m: &RouteSettings,
    pins: &std::collections::BTreeMap<String, fetch::Pin>,
) -> Result<(Applied, RouteEnv), String> {
    let steps = plan_files_in(cache_dir, game_dir, m, pins)?;
    let exe = m.get("geo11-exe").expect("plan_files checked exe");
    let e = game_dir
        .join(exe)
        .parent()
        .unwrap_or(game_dir)
        .to_path_buf();
    let marker = e.join(MARKER_FILE);
    // A backup left in a subfolder would be overwritten by this apply's backup of the same
    // file, so it counts as "already set up" just like one in E.
    let stale_backup = steps.iter().any(|step| {
        let (FileStep::Remove(to) | FileStep::Copy { to, .. } | FileStep::Write { to, .. }) = step;
        Path::new(&format!("{}.flat3d-backup", to.to_string_lossy())).exists()
    });
    if stale_backup
        || marker.exists()
        || fs::read_dir(&e)
            .map_err(|err| io_error("read", &e, &err))?
            .filter_map(Result::ok)
            .any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .ends_with(".flat3d-backup")
            })
    {
        return Err(format!(
            "refused: Geo-11 is already set up in {}; undo it first: flat3d-inject undo {appid}",
            e.display()
        ));
    }
    let mut record = UndoRecord {
        appid,
        launch_options_before: String::new(),
        created: Vec::new(),
        replaced: Vec::new(),
        created_dirs: Vec::new(),
    };
    let result = (|| {
        fs::write(&marker, "").map_err(|err| io_error("write", &marker, &err))?;
        record.created.push(marker.clone());
        for step in &steps {
            match step {
                FileStep::Remove(path) => {
                    if fs::symlink_metadata(path).is_ok() {
                        let backup =
                            PathBuf::from(format!("{}.flat3d-backup", path.to_string_lossy()));
                        fs::rename(path, &backup).map_err(|err| io_error("back up", path, &err))?;
                        record.replaced.push(Replaced {
                            path: path.clone(),
                            backup,
                        });
                    }
                }
                FileStep::Copy { from, to } => {
                    if let Some(parent) = to.parent() {
                        crate::undo::create_dir_all_recorded(parent, &mut record)
                            .map_err(|err| io_error("create", parent, &err))?;
                    }
                    if to.exists() {
                        let backup =
                            PathBuf::from(format!("{}.flat3d-backup", to.to_string_lossy()));
                        let partial =
                            PathBuf::from(format!("{}.partial", backup.to_string_lossy()));
                        if let Err(err) =
                            fs::copy(to, &partial).and_then(|_| fs::rename(&partial, &backup))
                        {
                            let _ = fs::remove_file(&partial);
                            return Err(io_error("back up", to, &err));
                        }
                        record.replaced.push(Replaced {
                            path: to.clone(),
                            backup,
                        });
                    } else {
                        record.created.push(to.clone());
                    }
                    fs::copy(from, to)
                        .map(|_| ())
                        .map_err(|err| io_error("write", to, &err))?;
                }
                FileStep::Write { to, text } => {
                    if let Some(parent) = to.parent() {
                        crate::undo::create_dir_all_recorded(parent, &mut record)
                            .map_err(|err| io_error("create", parent, &err))?;
                    }
                    if to.exists() {
                        let backup =
                            PathBuf::from(format!("{}.flat3d-backup", to.to_string_lossy()));
                        let partial =
                            PathBuf::from(format!("{}.partial", backup.to_string_lossy()));
                        if let Err(err) =
                            fs::copy(to, &partial).and_then(|_| fs::rename(&partial, &backup))
                        {
                            let _ = fs::remove_file(&partial);
                            return Err(io_error("back up", to, &err));
                        }
                        record.replaced.push(Replaced {
                            path: to.clone(),
                            backup,
                        });
                    } else {
                        record.created.push(to.clone());
                    }
                    fs::write(to, text).map_err(|err| io_error("write", to, &err))?;
                }
            }
        }
        Ok::<(), String>(())
    })();
    if let Err(err) = result {
        crate::undo::rollback(&record);
        return Err(err);
    }
    let _ = Geo11Settings::from_route(m)?;
    let env_value = if steps.iter().any(|s| match s {
        FileStep::Copy { to, .. } | FileStep::Write { to, .. } => {
            to.parent() == Some(e.as_path())
                && to
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("dxgi.dll"))
        }
        _ => false,
    }) {
        "d3d11,nvapi64,dxgi=n,b"
    } else {
        "d3d11,nvapi64=n,b"
    };
    Ok((
        Applied { record },
        RouteEnv {
            env: vec![("WINEDLLOVERRIDES".into(), env_value.into())],
            unset: Vec::new(),
        },
    ))
}

/// Completed Geo-11 staging artifact holding the reversible [`UndoRecord`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    /// Ordered journal of all created files, `.flat3d-backup` replacements, and newly created
    /// directories inside the game install tree.
    pub record: UndoRecord,
}
