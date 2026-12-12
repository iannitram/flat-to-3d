//! Community UEVR profile archive normalization and `config.txt` key merging.
//!
//! # Architectural Role
//! Many Unreal Engine 4/5 recipes specify `uevr-profile: <pin-key>` to pull in a community-authored
//! UEVR profile bundle containing camera offsets, CVars, UObjectHook attachments
//! (`uobjecthook/*.json`), Lua scripts (`scripts/*.lua`), and a baseline `config.txt`. Once
//! [`crate::injectors::fetch`] unpacks that pin into `<cache_dir>/<pin-key>/<version>/`, this module:
//! 1. **Normalizes Archive Layout ([`read`])**: Walks the unpacked folder while ignoring the
//!    `.flat3d-fetch` receipt, rejects empty folders or double-wrapped `.zip`-inside-`.zip`
//!    mistakes, strips a single wrapping top-level directory when every archive entry sits beneath
//!    one common root folder, splits Windows backslash-delimited zip entry names
//!    (`uobjecthook\1_props.json`) into clean sub-paths while rejecting `.` / `..` traversal
//!    components, and separates the root `config.txt` (case-insensitively) from companion files.
//! 2. **Merges Engine Stereo Keys ([`merge_config`])**: Preserves all author-tuned settings,
//!    comments, key ordering, and line-ending convention (`\r\n` vs `\n`) from the profile's
//!    `config.txt` while overriding stereo rendering and runtime keys (`VR_RenderingMethod`,
//!    `VR_SyncedSequentialMethod`, `VR_2DScreenMode`, `VR_NativeStereoFix`,
//!    `Frontend_RequestedRuntime=openxr_loader.dll`) in place so the profile drives our Full-SBS
//!    Xreal One Pro OpenXR backend reliably.
//!
//! # Third-Party Attribution & License Notice
//! Third-party notice: the layout rules (one wrapping top folder is stripped, a zip that holds
//! only another zip is not a profile we can read without unpacking it again, names spelled with
//! backslashes are folders) and the copy-with-backup-then-roll-back import are ported from Kaon,
//! https://github.com/LorenDB/kaon, `src/mods/UevrProfiles.cpp` at commit
//! fa4e22a7217d9b3450d42c50b04677d3e424d1e7 (rollback from commit
//! 6061a807f2679fd59c689cc5244c8e00152089f8). Kaon is copyright its authors and licensed under
//! the GNU General Public License version 3; this file is under the same license as the rest of
//! this repository (GPL-3.0-only, see LICENSE).

use crate::injectors::fetch;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Canonical top-level profile configuration filename read by UEVR inside
/// `UnrealVRMod/<exe_stem>/`.
pub const CONFIG_FILE: &str = "config.txt";

/// Mapping for a single non-`config.txt` companion file inside an unpacked UEVR profile archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileFile {
    /// Absolute source path inside the verified fetch cache directory.
    pub src: PathBuf,
    /// Normalized relative destination path beneath `UnrealVRMod/<exe_stem>/` (after stripping any
    /// single wrapping top directory and splitting Windows `\` path separators).
    pub rel: PathBuf,
}

/// Validated contents of a fetched UEVR community profile ready to stage into a Proton prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// Every companion file except the top-level `config.txt` (e.g., `cameras.txt`,
    /// `uobjecthook/*.json`, `scripts/*.lua`), sorted deterministically by `rel`.
    pub files: Vec<ProfileFile>,
    /// Decoded UTF-8 (lossy) text of the profile's top-level `config.txt` prior to stereo key
    /// merging.
    pub config: String,
}

/// Inspect and normalize an unpacked UEVR profile pin directory `fetched`.
///
/// Strips [`fetch::MARKER`], refuses empty archives and unextracted inner `.zip` archives, peels
/// off a single common top-level directory if all entries live inside one folder, extracts the
/// top-level `config.txt` (matched case-insensitively), and returns sorted [`ProfileFile`] mappings
/// for all remaining files.
///
/// # Errors
/// Returns a human-readable error string (wrapped as `"refused: ..."` by `uevr::apply_with_profile`)
/// if `fetched` cannot be read, is empty, holds only a nested `.zip`, contains unsafe path segments
/// (`.`, `..`, empty), or lacks a top-level `config.txt`.
pub fn read(fetched: &Path) -> Result<Profile, String> {
    let mut found = Vec::new();
    walk(fetched, &mut Vec::new(), &mut found)?;
    found.retain(|(_, parts)| parts.as_slice() != [fetch::MARKER]);
    if found.is_empty() {
        return Err(format!("the profile in {} is empty", fetched.display()));
    }
    if let [(_, parts)] = found.as_slice() {
        if parts.len() == 1 && ends_with_ignore_case(&parts[0], ".zip") {
            return Err(format!(
                "the profile in {} is a zip inside a zip ({}); unpack it and pin the inner zip",
                fetched.display(),
                parts[0]
            ));
        }
    }
    let tops: BTreeSet<&str> = found
        .iter()
        .map(|(_, parts)| {
            if parts.len() > 1 {
                parts[0].as_str()
            } else {
                ""
            }
        })
        .collect();
    let strip = tops.len() == 1 && !tops.contains("");
    let mut config = None;
    let mut files = Vec::new();
    for (src, parts) in found {
        let parts = if strip { &parts[1..] } else { &parts[..] };
        if parts.len() == 1 && parts[0].eq_ignore_ascii_case(CONFIG_FILE) {
            let text = fs::read(&src).map_err(|e| format!("cannot read {}: {e}", src.display()))?;
            config = Some(String::from_utf8_lossy(&text).into_owned());
            continue;
        }
        files.push(ProfileFile {
            src,
            rel: parts.iter().collect(),
        });
    }
    files.sort_by(|a, b| a.rel.cmp(&b.rel));
    let config = config.ok_or_else(|| {
        format!(
            "the profile in {} has no config.txt, so it is not a UEVR profile",
            fetched.display()
        )
    })?;
    Ok(Profile { files, config })
}

/// Recursively walk `dir` in sorted entry order, collecting `(absolute_path, logical_components)`
/// for every leaf file.
///
/// Windows zip tools occasionally write entry names with literal backslashes (e.g.,
/// `uobjecthook\1_props.json`), which unpack on Linux as a single filename containing `\`. Splitting
/// each OS filename on `\` converts those into real directory components in `prefix`, while
/// rejecting empty segments, `.`, and `..` so no file can escape `UnrealVRMod/<exe_stem>/`.
fn walk(
    dir: &Path,
    prefix: &mut Vec<String>,
    out: &mut Vec<(PathBuf, Vec<String>)>,
) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    let mut entries: Vec<_> = entries
        .map(|entry| entry.map(|e| e.path()))
        .collect::<Result<_, _>>()
        .map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    entries.sort();
    for path in entries {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // A zip made on Windows may keep `uobjecthook\1_props.json` as one literal name.
        let parts: Vec<String> = name.split('\\').map(str::to_owned).collect();
        if parts
            .iter()
            .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return Err(format!("the profile has a bad file name: {name}"));
        }
        let depth = prefix.len();
        prefix.extend(parts);
        if path.is_dir() {
            walk(&path, prefix, out)?;
        } else {
            out.push((path, prefix.clone()));
        }
        prefix.truncate(depth);
    }
    Ok(())
}

/// Case-insensitive ASCII suffix check safe on arbitrary UTF-8 strings (avoids panicking on
/// multi-byte character boundaries via `str::get`).
fn ends_with_ignore_case(name: &str, suffix: &str) -> bool {
    name.len() >= suffix.len()
        && name
            .get(name.len() - suffix.len()..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
}

/// Extract the trimmed key before `'='` on a `Key=Value` UEVR `config.txt` line, returning `None`
/// for blank lines, comments without `'='`, or lines with an empty left-hand side.
fn key_of(line: &str) -> Option<&str> {
    let (key, _) = line.split_once('=')?;
    let key = key.trim();
    (!key.is_empty()).then_some(key)
}

/// Merge engine-required `Key=Value` lines (`ours`) into a community profile's `config.txt` (`base`).
///
/// - Detects whether `base` uses `\r\n` (CRLF) or `\n` (LF) and preserves that newline convention
///   throughout the merged output (defaulting to `\n` when `base` has no `\r\n`).
/// - Replaces the **first** occurrence of any matching key in `base` in place with our `Key=Value`
///   line and drops any duplicate occurrences of that same key later in `base`.
/// - Appends any remaining keys from `ours` that were absent in `base` at the end of the file,
///   always terminating with a trailing newline.
pub fn merge_config(base: &str, ours: &str) -> String {
    let newline = if base.contains("\r\n") { "\r\n" } else { "\n" };
    let ours: Vec<(&str, &str)> = ours
        .lines()
        .filter_map(|line| key_of(line).map(|key| (key, line)))
        .collect();
    let mut used = BTreeSet::new();
    let mut out: Vec<&str> = Vec::new();
    for line in base.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        match key_of(line).and_then(|key| ours.iter().find(|(k, _)| *k == key)) {
            Some((key, mine)) => {
                if used.insert(*key) {
                    out.push(mine);
                }
            }
            None => out.push(line),
        }
    }
    for (key, mine) in &ours {
        if used.insert(*key) {
            out.push(mine);
        }
    }
    let mut text = out.join(newline);
    text.push_str(newline);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_replaces_our_keys_in_place_and_keeps_the_rest() {
        let base = "VR_RenderingMethod=2\r\nFrontend_RequestedRuntime=openvr_api.dll\r\nVR_RenderingMethod=1\r\nUI_Distance=2.0\r\n";
        let ours = "VR_RenderingMethod=0\nVR_2DScreenMode=true\nFrontend_RequestedRuntime=openxr_loader.dll\n";
        assert_eq!(
            merge_config(base, ours),
            "VR_RenderingMethod=0\r\nFrontend_RequestedRuntime=openxr_loader.dll\r\nUI_Distance=2.0\r\nVR_2DScreenMode=true\r\n"
        );
    }

    #[test]
    fn merge_into_an_empty_profile_is_our_text() {
        assert_eq!(merge_config("", "A=1\nB=2\n"), "A=1\nB=2\n");
        assert_eq!(merge_config("# note\nA = 9", "A=1\n"), "# note\nA=1\n");
    }
}
