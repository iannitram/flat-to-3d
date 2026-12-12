//! Pure, byte-exact reversible INI configuration patcher (`flat3d-ini-patch 1`).
//!
//! # Architectural Purpose
//! Stereoscopic routes frequently need to adjust specific `[Section] Key=Value` settings inside a
//! game's own user configuration files (such as `Engine.ini`, `GameUserSettings.ini`, or renderer
//! configs inside a Proton prefix) to force borderless `3840x1080` Full-SBS resolution, disable
//! incompatible upscalers/motion blur, or unlock FOV.
//!
//! Replacing an entire game INI file from a static backup on `undo` would wipe out unrelated
//! changes the player made while playing in 3D (audio levels, keybindings, subtitle toggles, save
//! slots). Instead, this module operates as a pure `text in -> text out` key-level transformation
//! engine that:
//! 1. **Preserves Every Untouched Byte**: Keeps comments (`;`, `#`), blank lines, original section
//!    and key casing, leading whitespace, spacing around `=`, per-line `\r\n` (CRLF) vs `\n` (LF)
//!    endings, trailing spaces inside pre-existing values, and even the **absence of a final
//!    trailing newline** when an untouched file is restored.
//! 2. **Survives In-Game Rewrites ([`restore`])**: If the game modifies other keys during play,
//!    [`restore`] leaves those new values intact. If the game rewrites one of our *patched* keys
//!    (even changing its section or key casing), [`restore`] still puts back the recorded
//!    pre-3D value (or deletes keys/sections/files that did not exist before 3D was enabled).
//! 3. **Supports Stacked Re-Application ([`apply_over`])**: Applying updated stereo edits over an
//!    existing [`PatchRecord`] updates the INI text while preserving each `(file, section, key)`'s
//!    *first* [`PatchEntry`] so `restore` always returns to the original pre-3D baseline.
//!
//! # Byte-Exact Final-Newline Restoration (`eol_added`)
//! When an original INI file ends without a trailing newline (e.g., `"[S]\nA=1"`), appending a new
//! key or section requires adding `\n` (or `\r\n`) to `A=1` first. [`PatchEntry::eol_added`] records
//! that synthetic newline, and during [`restore`]—after inserted keys and empty created sections
//! are removed in reverse order—if the line that originally preceded the insertion is once again
//! the last line of the file (i.e., the game did not append its own lines after ours), its
//! synthetic line ending is cleared so the restored string is byte-for-byte identical to the input.
//!
//! # On-Disk `flat3d-ini-patch 1` Format
//! Each [`PatchEntry`] serializes as one tab-delimited `edit` row using `1`/`0` boolean flags and
//! [`crate::undo::escape`] string escaping:
//! ```text
//! flat3d-ini-patch 1
//! edit\t<file>\t<section>\t<key>\t<file_existed>\t<section_existed>\t<inserted>\t<eol_added>\t<has_before>\t<before>
//! ```

use crate::undo::{escape, unescape};
use std::collections::BTreeMap;

/// Versioned header line identifying a serialized [`PatchRecord`] file.
const HEADER: &str = "flat3d-ini-patch 1";

/// Windows CRLF line ending (`\r\n`), preserved when detected and used as the default for newly
/// created INI files under Proton/Windows prefixes.
const CRLF: &str = "\r\n";

/// Unix LF line ending (`\n`), preserved whenever the first terminated line of an existing INI file
/// uses LF.
const LF: &str = "\n";

/// In-memory virtual filesystem map from logical INI filename to its text contents (`Some(text)`
/// when present on disk, or `None` when the file does not exist).
pub type IniFiles = BTreeMap<String, Option<String>>;

/// Declarative request to set `key = value` inside `[section]` of `file`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IniEdit {
    /// Target INI filename key inside [`IniFiles`].
    pub file: String,
    /// Target INI section name (matched case-insensitively without surrounding `[` / `]`).
    pub section: String,
    /// Target INI key name (matched case-insensitively).
    pub key: String,
    /// Desired string value to assign after `=`.
    pub value: String,
}

/// Recovery metadata captured the *first* time a `(file, section, key)` tuple is touched by
/// [`apply`] or [`apply_over`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchEntry {
    /// Logical filename in [`IniFiles`].
    pub file: String,
    /// Section name as requested by the initial [`IniEdit`].
    pub section: String,
    /// Key name as requested by the initial [`IniEdit`].
    pub key: String,
    /// Original value text (preserving any trailing whitespace) before our first edit, or `None`
    /// when `key` was absent from `section`.
    pub before: Option<String>,
    /// `true` if `file` existed (`Some(_)`) in [`IniFiles`] prior to our first edit; `false` allows
    /// [`restore`] to delete `file` (`None`) once all lines have been removed.
    pub file_existed: bool,
    /// `true` if `[section]` already existed in `file` before our first edit; `false` allows
    /// [`restore`] to remove `[section]` if it becomes empty after removing inserted keys.
    pub section_existed: bool,
    /// `true` when our first edit inserted a brand-new `key=value` line rather than updating an
    /// existing key in place.
    pub inserted: bool,
    /// `true` when inserting this key or section forced adding a line ending to a previously
    /// unterminated final line of `file`.
    pub eol_added: bool,
}

/// Ordered journal of [`PatchEntry`] records sufficient to reverse a batch of INI edits via
/// [`restore`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PatchRecord {
    /// Chronological list of first-touch recovery entries (deduplicated by `(file, section, key)`).
    pub edits: Vec<PatchEntry>,
}

impl PatchRecord {
    /// Serialize this [`PatchRecord`] into the `flat3d-ini-patch 1` tab-escaped wire format.
    pub fn to_text(&self) -> String {
        let mut text = String::new();
        text.push_str(HEADER);
        text.push('\n');
        for e in &self.edits {
            text.push_str(&format!(
                "edit\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                escape(&e.file),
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
        text
    }

    /// Parse a `flat3d-ini-patch 1` text payload back into a [`PatchRecord`].
    ///
    /// # Errors
    /// Returns a descriptive `Err(String)` if the version header is missing, an unrecognized tag
    /// line appears, required tab columns are truncated, or any boolean flag is neither `"1"` nor
    /// `"0"`.
    pub fn from_text(text: &str) -> Result<PatchRecord, String> {
        let mut lines = text.split('\n');
        if lines.next() != Some(HEADER) {
            return Err("not an ini patch record".to_string());
        }

        let mut edits = Vec::new();
        for line in lines {
            if line.is_empty() {
                continue;
            }
            let mut fields = line.split('\t');
            if fields.next() != Some("edit") {
                return Err(format!("unknown line: {line}"));
            }
            let file = unescape(fields.next().ok_or("bad edit line")?);
            let section = unescape(fields.next().ok_or("bad edit line")?);
            let key = unescape(fields.next().ok_or("bad edit line")?);
            let file_existed = parse_flag(fields.next())?;
            let section_existed = parse_flag(fields.next())?;
            let inserted = parse_flag(fields.next())?;
            let eol_added = parse_flag(fields.next())?;
            let has_before = parse_flag(fields.next())?;
            let before = if has_before {
                Some(unescape(fields.next().unwrap_or("")))
            } else {
                None
            };
            edits.push(PatchEntry {
                file,
                section,
                key,
                before,
                file_existed,
                section_existed,
                inserted,
                eol_added,
            });
        }

        Ok(PatchRecord { edits })
    }
}

/// Encode a boolean as `"1"` or `"0"` for compact `flat3d-ini-patch 1` column serialization.
fn flag(value: bool) -> &'static str {
    if value {
        "1"
    } else {
        "0"
    }
}

/// Decode a `"1"` / `"0"` flag column from a `flat3d-ini-patch 1` row.
fn parse_flag(value: Option<&str>) -> Result<bool, String> {
    match value {
        Some("1") => Ok(true),
        Some("0") => Ok(false),
        _ => Err("bad flag".to_string()),
    }
}

/// Apply `edits` against a clean baseline `files` map, returning the updated [`IniFiles`] and a
/// fresh [`PatchRecord`] capturing how to restore every modified or created file.
pub fn apply(edits: &[IniEdit], files: &IniFiles) -> (IniFiles, PatchRecord) {
    apply_over(&PatchRecord::default(), edits, files)
}

/// Apply `edits` on top of `files` while extending an existing [`PatchRecord`].
///
/// Groups edits by filename, detects each existing file's native line ending (`\r\n` vs `\n`,
/// defaulting new files to `\r\n`), applies each edit in order, and appends a [`PatchEntry`] to the
/// merged record **only** when `(file, section, key)` is not already recorded in `record` (matched
/// via [`same_setting`]).
pub fn apply_over(
    record: &PatchRecord,
    edits: &[IniEdit],
    files: &IniFiles,
) -> (IniFiles, PatchRecord) {
    let mut out = files.clone();
    let mut merged = record.edits.clone();

    let mut groups: BTreeMap<&str, Vec<&IniEdit>> = BTreeMap::new();
    for edit in edits {
        groups.entry(edit.file.as_str()).or_default().push(edit);
    }

    for (file, group) in groups {
        let current = out.get(file).cloned().flatten();
        let mut lines = current.as_deref().map(parse_lines).unwrap_or_default();
        let eol = if current.is_some() {
            file_eol(&lines)
        } else {
            CRLF
        };

        for edit in group {
            let before = earlier_value(&lines, &edit.section, &edit.key);
            let applied = apply_edit(&mut lines, edit, eol);
            if !merged.iter().any(|e| same_setting(e, edit)) {
                merged.push(PatchEntry {
                    file: edit.file.clone(),
                    section: edit.section.clone(),
                    key: edit.key.clone(),
                    before,
                    file_existed: current.is_some(),
                    section_existed: applied.section_existed,
                    inserted: applied.inserted,
                    eol_added: applied.eol_added,
                });
            }
        }

        out.insert(file.to_string(), Some(render_lines(&lines)));
    }

    (out, PatchRecord { edits: merged })
}

/// Revert every key, section, and file recorded in `record` inside `files`, preserving any
/// unrelated keys or sections added or modified by the game since `apply` ran.
///
/// Restoration executes three reverse-order passes per file:
/// 1. **Value Restoration**: Keys that had `before: Some(val)` are restored to `val` (re-creating
///    the key/section/file if the game deleted it).
/// 2. **Inserted-Key Removal**: Keys with `before: None` are deleted, tracking the preceding line
///    whenever `entry.eol_added` was set.
/// 3. **Empty Created-Section Pruning**: Sections with `section_existed == false` that now contain
///    only whitespace lines are drained, again tracking `eol_added`.
///
/// Finally, strips any synthetic trailing newline if the original unterminated final line is back
/// at EOF, and maps `file` back to `None` if `!first.file_existed && lines.is_empty()`.
pub fn restore(record: &PatchRecord, files: &IniFiles) -> IniFiles {
    let mut out = files.clone();

    let mut groups: BTreeMap<&str, Vec<&PatchEntry>> = BTreeMap::new();
    for entry in &record.edits {
        groups.entry(entry.file.as_str()).or_default().push(entry);
    }

    for (file, entries) in groups {
        let current = out.get(file).cloned().flatten();
        let Some(first) = entries.first() else {
            continue;
        };
        let needs_value = entries.iter().any(|e| e.before.is_some());
        if current.is_none() && !needs_value {
            continue;
        }

        let mut lines = current.as_deref().map(parse_lines).unwrap_or_default();
        let eol = if current.is_some() {
            file_eol(&lines)
        } else {
            CRLF
        };

        let mut original_last: Option<String> = None;
        for entry in entries.iter().rev() {
            if let Some(value) = &entry.before {
                restore_key(&mut lines, entry, value, eol);
            }
        }

        for entry in entries.iter().rev() {
            if entry.before.is_none() {
                let previous = remove_key(&mut lines, entry);
                if entry.eol_added {
                    original_last = previous;
                }
            }
        }

        for entry in entries.iter().rev() {
            if !entry.section_existed && section_is_empty(&lines, &entry.section) {
                let previous = remove_section(&mut lines, entry);
                if entry.eol_added {
                    original_last = previous;
                }
            }
        }

        if let (Some(original), Some(last)) = (original_last, lines.last_mut()) {
            if last.text == original {
                last.ending.clear();
            }
        }

        let restored = if !first.file_existed && lines.is_empty() {
            None
        } else {
            Some(render_lines(&lines))
        };
        out.insert(file.to_string(), restored);
    }

    out
}

/// Check whether `entry` and `edit` target the same file (exact match) and the same INI section and
/// key (ASCII case-insensitive).
fn same_setting(entry: &PatchEntry, edit: &IniEdit) -> bool {
    entry.file == edit.file
        && entry.section.eq_ignore_ascii_case(&edit.section)
        && entry.key.eq_ignore_ascii_case(&edit.key)
}

/// Internal outcome flags returned by [`apply_edit`] for recording a first-touch [`PatchEntry`].
struct Applied {
    /// Whether `[edit.section]` was already present in `lines`.
    section_existed: bool,
    /// Whether `key=value` was inserted as a new line rather than updating an existing key.
    inserted: bool,
    /// Whether appending at EOF required adding a line terminator to the previous last line.
    eol_added: bool,
}

/// Mutate `lines` to satisfy `edit`, returning [`Applied`] provenance flags.
///
/// - If `[edit.section]` is absent, appends `[section]` and `key=value` at EOF.
/// - If `edit.key` already exists inside `[edit.section]`, updates its value in place via
///   [`replace_value`] (preserving key spelling and `=` spacing).
/// - Otherwise inserts `key=value` at the end of `[edit.section]` (right before the next section
///   header or EOF).
fn apply_edit(lines: &mut Vec<IniLine>, edit: &IniEdit, eol: &str) -> Applied {
    let Some(section) = find_section(lines, &edit.section) else {
        let eol_added = append_line(lines, format!("[{}]", edit.section), eol);
        append_line(lines, format!("{}={}", edit.key, edit.value), eol);
        return Applied {
            section_existed: false,
            inserted: true,
            eol_added,
        };
    };

    let end = section_end(lines, section);
    if let Some(key) = find_key(lines, section + 1, end, &edit.key) {
        replace_value(&mut lines[key], &edit.value);
        return Applied {
            section_existed: true,
            inserted: false,
            eol_added: false,
        };
    }

    let eol_added = insert_line(lines, end, format!("{}={}", edit.key, edit.value), eol);
    Applied {
        section_existed: true,
        inserted: true,
        eol_added,
    }
}

/// Restore `entry.key` inside `[entry.section]` back to its pre-3D `value`, re-inserting the key
/// or appending `[entry.section]` if the game removed it during gameplay.
fn restore_key(lines: &mut Vec<IniLine>, entry: &PatchEntry, value: &str, eol: &str) {
    let Some(section) = find_section(lines, &entry.section) else {
        append_line(lines, format!("[{}]", entry.section), eol);
        append_line(lines, format!("{}={}", entry.key, value), eol);
        return;
    };

    let end = section_end(lines, section);
    if let Some(key) = find_key(lines, section + 1, end, &entry.key) {
        replace_value(&mut lines[key], value);
    } else {
        insert_line(lines, end, format!("{}={}", entry.key, value), eol);
    }
}

/// Delete an inserted key (`entry.before == None`) from `[entry.section]`, returning the text of
/// the immediately preceding line so [`restore`] can undo `eol_added` when appropriate.
fn remove_key(lines: &mut Vec<IniLine>, entry: &PatchEntry) -> Option<String> {
    let section = find_section(lines, &entry.section)?;
    let end = section_end(lines, section);
    let key = find_key(lines, section + 1, end, &entry.key)?;
    let previous = key.checked_sub(1).map(|i| lines[i].text.clone());
    remove_line(lines, key);
    previous
}

/// Return `true` when `[name]` exists and contains only empty or whitespace-only lines up to the
/// next section header (meaning no game-added keys or comments remain inside it).
fn section_is_empty(lines: &[IniLine], name: &str) -> bool {
    let Some(section) = find_section(lines, name) else {
        return false;
    };
    let end = section_end(lines, section);
    lines[section + 1..end]
        .iter()
        .all(|line| trimmed(&line.text).is_empty())
}

/// Remove `[entry.section]` and its body (`section..end`), returning the text of the line right
/// before `[entry.section]` for `eol_added` trailing-newline recovery.
fn remove_section(lines: &mut Vec<IniLine>, entry: &PatchEntry) -> Option<String> {
    let section = find_section(lines, &entry.section)?;
    let end = section_end(lines, section);
    let previous = section.checked_sub(1).map(|i| lines[i].text.clone());
    lines.drain(section..end);
    previous
}

/// Lossless representation of a single line in an INI file separating body text from its exact
/// original line terminator (`"\r\n"`, `"\n"`, or `""` at an unterminated EOF).
#[derive(Debug, Clone, PartialEq, Eq)]
struct IniLine {
    /// Line characters excluding the trailing `\r\n` or `\n` line break.
    text: String,
    /// Exact line break (`"\r\n"`, `"\n"`, or `""`) originally following `text`.
    ending: String,
}

/// Split `text` into [`IniLine`] items while preserving every line's exact `\r\n`, `\n`, or empty
/// EOF terminator.
fn parse_lines(text: &str) -> Vec<IniLine> {
    text.split_inclusive('\n')
        .map(|part| {
            if let Some(body) = part.strip_suffix("\r\n") {
                IniLine {
                    text: body.to_string(),
                    ending: CRLF.to_string(),
                }
            } else if let Some(body) = part.strip_suffix('\n') {
                IniLine {
                    text: body.to_string(),
                    ending: LF.to_string(),
                }
            } else {
                IniLine {
                    text: part.to_string(),
                    ending: String::new(),
                }
            }
        })
        .collect()
}

/// Concatenate `lines` back into a single string without normalizing or altering any line endings.
fn render_lines(lines: &[IniLine]) -> String {
    let mut text = String::new();
    for line in lines {
        text.push_str(&line.text);
        text.push_str(&line.ending);
    }
    text
}

/// Detect the dominant line ending (`\r\n` or `\n`) of `lines` from its first terminated line,
/// defaulting to [`CRLF`] when no line has an ending yet.
fn file_eol(lines: &[IniLine]) -> &'static str {
    for line in lines {
        if line.ending == CRLF {
            return CRLF;
        }
        if line.ending == LF {
            return LF;
        }
    }
    CRLF
}

/// Strip leading spaces and horizontal tabs (`' '` and `'\t'`) without touching trailing `\r`.
fn trimmed(text: &str) -> &str {
    text.trim_start_matches([' ', '\t'])
}

/// Parse an INI `[Section]` header line, returning the trimmed section name inside `[...]` or
/// `None` if `text` is not a section header.
fn section_name(text: &str) -> Option<&str> {
    let text = trimmed(text);
    let rest = text.strip_prefix('[')?;
    let end = rest.find(']')?;
    Some(rest[..end].trim())
}

/// Parse an active INI `Key = Value` line (ignoring blank lines, `;` / `#` comments, and `[Section]`
/// headers), returning `(trimmed_key, byte_index_right_after_equals)`.
fn key_value(text: &str) -> Option<(&str, usize)> {
    let trimmed = trimmed(text);
    if trimmed.is_empty()
        || trimmed.starts_with(';')
        || trimmed.starts_with('#')
        || trimmed.starts_with('[')
    {
        return None;
    }
    let equals = text.find('=')?;
    let key = text[..equals].trim();
    if key.is_empty() {
        return None;
    }
    Some((key, equals + 1))
}

/// Return the line index of the first `[name]` section header (matched ASCII case-insensitively).
fn find_section(lines: &[IniLine], name: &str) -> Option<usize> {
    lines.iter().position(|line| {
        section_name(&line.text).is_some_and(|found| found.eq_ignore_ascii_case(name))
    })
}

/// Return the exclusive end line index of the section starting at `section` (either the index of
/// the next `[...]` header or `lines.len()`).
fn section_end(lines: &[IniLine], section: usize) -> usize {
    (section + 1..lines.len())
        .find(|&i| section_name(&lines[i].text).is_some())
        .unwrap_or(lines.len())
}

/// Search `lines[start..end]` for the first active `key = ...` assignment matching `key`
/// case-insensitively.
fn find_key(lines: &[IniLine], start: usize, end: usize, key: &str) -> Option<usize> {
    (start..end).find(|&i| {
        key_value(&lines[i].text).is_some_and(|(found, _)| found.eq_ignore_ascii_case(key))
    })
}

/// Extract the pre-edit value of `key` inside `[section]` (stripping leading spaces/tabs after `=`
/// while keeping any trailing whitespace intact so [`restore`] reproduces it byte-for-byte).
fn earlier_value(lines: &[IniLine], section: &str, key: &str) -> Option<String> {
    let section = find_section(lines, section)?;
    let end = section_end(lines, section);
    let line = find_key(lines, section + 1, end, key)?;
    let (_, value_start) = key_value(&lines[line].text)?;
    Some(
        lines[line].text[value_start..]
            .trim_start_matches([' ', '\t'])
            .to_string(),
    )
}

/// Replace the value portion of `line` with `value` while preserving the original key casing,
/// leading indentation, `=` character, and any spaces/tabs immediately following `=`.
fn replace_value(line: &mut IniLine, value: &str) {
    let Some((_, value_start)) = key_value(&line.text) else {
        return;
    };
    let after = &line.text[value_start..];
    let spacing = after.len() - after.trim_start_matches([' ', '\t']).len();
    line.text.truncate(value_start + spacing);
    line.text.push_str(value);
}

/// Append a new `IniLine` terminated by `eol` to `lines`, adding `eol` to the previous final line
/// first if it had an empty `ending` (and returning `true` when that synthetic EOL was added).
fn append_line(lines: &mut Vec<IniLine>, text: String, eol: &str) -> bool {
    let mut eol_added = false;
    if let Some(last) = lines.last_mut() {
        if last.ending.is_empty() {
            last.ending.push_str(eol);
            eol_added = true;
        }
    }
    lines.push(IniLine {
        text,
        ending: eol.to_string(),
    });
    eol_added
}

/// Insert a new `IniLine` at index `at` (delegating to [`append_line`] when `at == lines.len()` so
/// unterminated EOF lines still record `eol_added = true`).
fn insert_line(lines: &mut Vec<IniLine>, at: usize, text: String, eol: &str) -> bool {
    if at == lines.len() {
        return append_line(lines, text, eol);
    }
    lines.insert(
        at,
        IniLine {
            text,
            ending: eol.to_string(),
        },
    );
    false
}

/// Remove the [`IniLine`] at index `at`.
fn remove_line(lines: &mut Vec<IniLine>, at: usize) {
    lines.remove(at);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(pairs: &[(&str, Option<&str>)]) -> IniFiles {
        pairs
            .iter()
            .map(|(name, text)| ((*name).to_string(), text.map(str::to_string)))
            .collect()
    }

    fn edit(file: &str, section: &str, key: &str, value: &str) -> IniEdit {
        IniEdit {
            file: file.to_string(),
            section: section.to_string(),
            key: key.to_string(),
            value: value.to_string(),
        }
    }

    #[test]
    fn patch_changes_only_the_value_and_keeps_the_key_spelling() {
        let input = files(&[(
            "game.ini",
            Some("[Display]\r\nResolution = 1920x1080\r\n; keep me\r\nSound=on\r\n"),
        )]);
        let (out, record) = apply(
            &[edit("game.ini", "display", "RESOLUTION", "2560x1440")],
            &input,
        );
        assert_eq!(
            out["game.ini"].as_deref(),
            Some("[Display]\r\nResolution = 2560x1440\r\n; keep me\r\nSound=on\r\n")
        );
        assert_eq!(record.edits.len(), 1);
        assert_eq!(record.edits[0].before.as_deref(), Some("1920x1080"));
        assert!(record.edits[0].file_existed);
        assert!(record.edits[0].section_existed);
    }

    #[test]
    fn restore_puts_the_key_back() {
        let input = files(&[("game.ini", Some("[Display]\nResolution=1920x1080\n"))]);
        let (patched, record) = apply(
            &[edit("game.ini", "Display", "Resolution", "2560x1440")],
            &input,
        );
        assert_eq!(restore(&record, &patched), input);
    }

    #[test]
    fn round_trip_is_byte_identical() {
        let input = files(&[
            (
                "a.ini",
                Some("; header\r\n[One]\r\nA=1\r\n\r\n[Two]\r\nB=2"),
            ),
            ("b.ini", Some("[X]\nY=keep\n")),
        ]);
        let edits = [
            edit("a.ini", "one", "a", "changed"),
            edit("a.ini", "three", "c", "3"),
            edit("b.ini", "x", "z", "new"),
        ];
        let (patched, record) = apply(&edits, &input);
        assert_eq!(restore(&record, &patched), input);
    }

    #[test]
    fn a_non_patched_key_changed_by_the_game_survives() {
        let input = files(&[("game.ini", Some("[S]\nPatch=old\nGame=before\n"))]);
        let (mut patched, record) = apply(&[edit("game.ini", "S", "Patch", "new")], &input);
        patched.insert(
            "game.ini".to_string(),
            Some("[S]\nPatch=new\nGame=after\n".to_string()),
        );
        let restored = restore(&record, &patched);
        assert_eq!(
            restored["game.ini"].as_deref(),
            Some("[S]\nPatch=old\nGame=after\n")
        );
    }

    #[test]
    fn a_patched_key_rewritten_by_the_game_still_restores() {
        let input = files(&[("game.ini", Some("[S]\nPatch=old\n"))]);
        let (mut patched, record) = apply(&[edit("game.ini", "S", "Patch", "new")], &input);
        patched.insert(
            "game.ini".to_string(),
            Some("[s]\nPATCH=the game wrote this\n".to_string()),
        );
        let restored = restore(&record, &patched);
        assert_eq!(restored["game.ini"].as_deref(), Some("[s]\nPATCH=old\n"));
    }

    #[test]
    fn a_missing_file_is_created_with_crlf_and_removed_again() {
        let empty = files(&[]);
        let (patched, record) = apply(&[edit("new.ini", "Section", "Key", "Value")], &empty);
        assert_eq!(
            patched["new.ini"].as_deref(),
            Some("[Section]\r\nKey=Value\r\n")
        );
        assert!(!record.edits[0].file_existed);
        assert!(!record.edits[0].section_existed);
        let restored = restore(&record, &patched);
        assert_eq!(restored.get("new.ini"), Some(&None));
    }

    #[test]
    fn a_missing_section_is_added_and_removed_again() {
        let input = files(&[("game.ini", Some("[A]\r\nX=1\r\n"))]);
        let (patched, record) = apply(&[edit("game.ini", "B", "Y", "2")], &input);
        assert_eq!(
            patched["game.ini"].as_deref(),
            Some("[A]\r\nX=1\r\n[B]\r\nY=2\r\n")
        );
        assert!(!record.edits[0].section_existed);
        assert_eq!(restore(&record, &patched), input);
    }

    #[test]
    fn crlf_and_lf_are_each_kept() {
        for ending in ["\r\n", "\n"] {
            let before = format!("[S]{ending}A=1{ending}");
            let input = files(&[("game.ini", Some(before.as_str()))]);
            let (patched, record) = apply(&[edit("game.ini", "S", "B", "2")], &input);
            assert_eq!(
                patched["game.ini"].as_deref(),
                Some(format!("[S]{ending}A=1{ending}B=2{ending}").as_str())
            );
            assert_eq!(restore(&record, &patched), input);
        }
    }

    #[test]
    fn restore_keeps_trailing_whitespace_in_an_earlier_value() {
        let input = files(&[("game.ini", Some("[S]\nK=old  \nZ=1\n"))]);
        let (patched, record) = apply(&[edit("game.ini", "S", "K", "n")], &input);
        assert_eq!(patched["game.ini"].as_deref(), Some("[S]\nK=n\nZ=1\n"));
        assert_eq!(record.edits[0].before.as_deref(), Some("old  "));
        assert_eq!(
            PatchRecord::from_text(&record.to_text()),
            Ok(record.clone())
        );
        assert_eq!(restore(&record, &patched), input);
    }

    #[test]
    fn restore_of_two_new_keys_keeps_a_file_without_a_final_newline() {
        let input = files(&[("game.ini", Some("[S]\nA=1"))]);
        let edits = [
            edit("game.ini", "S", "K", "n"),
            edit("game.ini", "S", "L", "n"),
        ];
        let (patched, record) = apply(&edits, &input);
        assert_eq!(patched["game.ini"].as_deref(), Some("[S]\nA=1\nK=n\nL=n\n"));
        assert_eq!(restore(&record, &patched), input);
    }

    #[test]
    fn restore_of_three_new_keys_keeps_a_file_without_a_final_newline() {
        let input = files(&[("game.ini", Some("[S]\nA=1"))]);
        let edits = [
            edit("game.ini", "S", "K", "n"),
            edit("game.ini", "S", "L", "n"),
            edit("game.ini", "S", "M", "n"),
        ];
        let (patched, record) = apply(&edits, &input);
        assert_eq!(
            patched["game.ini"].as_deref(),
            Some("[S]\nA=1\nK=n\nL=n\nM=n\n")
        );
        assert_eq!(restore(&record, &patched), input);
    }

    #[test]
    fn restore_of_two_new_keys_with_crlf_keeps_a_file_without_a_final_newline() {
        let input = files(&[("game.ini", Some("[S]\r\nA=1"))]);
        let edits = [
            edit("game.ini", "S", "K", "n"),
            edit("game.ini", "S", "L", "n"),
        ];
        let (patched, record) = apply(&edits, &input);
        assert_eq!(
            patched["game.ini"].as_deref(),
            Some("[S]\r\nA=1\r\nK=n\r\nL=n\r\n")
        );
        assert_eq!(restore(&record, &patched), input);
    }

    #[test]
    fn restore_of_a_new_section_at_the_end_keeps_a_file_without_a_final_newline() {
        let input = files(&[("game.ini", Some("[S]\nA=1"))]);
        let edits = [
            edit("game.ini", "T", "K", "n"),
            edit("game.ini", "T", "L", "n"),
            edit("game.ini", "T", "M", "n"),
        ];
        let (patched, record) = apply(&edits, &input);
        assert_eq!(
            patched["game.ini"].as_deref(),
            Some("[S]\nA=1\n[T]\nK=n\nL=n\nM=n\n")
        );
        assert_eq!(restore(&record, &patched), input);
    }

    #[test]
    fn restore_of_two_new_sections_at_the_end_keeps_a_file_without_a_final_newline() {
        let input = files(&[("game.ini", Some("[S]\nA=1"))]);
        let edits = [
            edit("game.ini", "T", "K", "n"),
            edit("game.ini", "U", "M", "n"),
        ];
        let (patched, record) = apply(&edits, &input);
        assert_eq!(
            patched["game.ini"].as_deref(),
            Some("[S]\nA=1\n[T]\nK=n\n[U]\nM=n\n")
        );
        assert_eq!(restore(&record, &patched), input);
    }

    #[test]
    fn restore_of_a_new_section_after_new_keys_keeps_a_file_without_a_final_newline() {
        let input = files(&[("game.ini", Some("[S]\nA=1"))]);
        let edits = [
            edit("game.ini", "S", "K", "n"),
            edit("game.ini", "T", "K", "n"),
        ];
        let (patched, record) = apply(&edits, &input);
        assert_eq!(
            patched["game.ini"].as_deref(),
            Some("[S]\nA=1\nK=n\n[T]\nK=n\n")
        );
        assert_eq!(restore(&record, &patched), input);
    }

    #[test]
    fn restore_of_a_new_section_after_new_keys_with_crlf_keeps_a_file_without_a_final_newline() {
        let input = files(&[("game.ini", Some("[S]\r\nA=1"))]);
        let edits = [
            edit("game.ini", "S", "K", "n"),
            edit("game.ini", "T", "K", "n"),
        ];
        let (patched, record) = apply(&edits, &input);
        assert_eq!(
            patched["game.ini"].as_deref(),
            Some("[S]\r\nA=1\r\nK=n\r\n[T]\r\nK=n\r\n")
        );
        assert_eq!(restore(&record, &patched), input);
    }

    #[test]
    fn restore_of_a_new_section_after_new_keys_with_the_edit_order_reversed() {
        let input = files(&[("game.ini", Some("[S]\nA=1"))]);
        let edits = [
            edit("game.ini", "T", "K", "n"),
            edit("game.ini", "S", "K", "n"),
        ];
        let (patched, record) = apply(&edits, &input);
        assert_eq!(
            patched["game.ini"].as_deref(),
            Some("[S]\nA=1\nK=n\n[T]\nK=n\n")
        );
        assert_eq!(restore(&record, &patched), input);
    }

    #[test]
    fn restore_keeps_a_game_appended_line_and_its_ending() {
        let input = files(&[("game.ini", Some("[S]\nA=1"))]);
        let edits = [
            edit("game.ini", "S", "K", "n"),
            edit("game.ini", "S", "L", "n"),
        ];
        let (mut patched, record) = apply(&edits, &input);
        patched.insert(
            "game.ini".to_string(),
            Some("[S]\nA=1\nK=n\nL=n\nG=1\n".to_string()),
        );
        let restored = restore(&record, &patched);
        assert_eq!(restored["game.ini"].as_deref(), Some("[S]\nA=1\nG=1\n"));
    }

    #[test]
    fn a_record_round_trips_a_value_ending_in_a_carriage_return() {
        let input = files(&[("game.ini", Some("[S]\nK=a\r\r\n"))]);
        let (patched, record) = apply(&[edit("game.ini", "S", "K", "n")], &input);
        assert_eq!(record.edits[0].before.as_deref(), Some("a\r"));
        let round_tripped = PatchRecord::from_text(&record.to_text()).unwrap();
        assert_eq!(round_tripped, record);
        assert_eq!(restore(&round_tripped, &patched), input);
    }

    #[test]
    fn applying_twice_keeps_the_first_earlier_value() {
        let input = files(&[("game.ini", Some("[S]\nKey=original\n"))]);
        let edits = [edit("game.ini", "S", "Key", "first")];
        let (once, record) = apply(&edits, &input);
        let edits = [edit("game.ini", "S", "Key", "second")];
        let (twice, record) = apply_over(&record, &edits, &once);
        assert_eq!(twice["game.ini"].as_deref(), Some("[S]\nKey=second\n"));
        assert_eq!(record.edits.len(), 1);
        assert_eq!(record.edits[0].before.as_deref(), Some("original"));
        assert_eq!(restore(&record, &twice), input);
    }

    #[test]
    fn a_patched_file_missing_at_restore_is_recreated_only_for_earlier_values() {
        let input = files(&[("game.ini", Some("[S]\nKey=original\n"))]);
        let (patched, record) = apply(&[edit("game.ini", "S", "Key", "new")], &input);
        let gone = files(&[("game.ini", None)]);
        assert_eq!(
            restore(&record, &gone)["game.ini"].as_deref(),
            Some("[S]\r\nKey=original\r\n")
        );
        assert_eq!(
            restore(&record, &patched)["game.ini"].as_deref(),
            Some("[S]\nKey=original\n")
        );

        let input = files(&[("game.ini", Some("[S]\nOther=keep\n"))]);
        let (patched, record) = apply(&[edit("game.ini", "S", "Added", "new")], &input);
        let gone = files(&[("game.ini", None)]);
        assert_eq!(restore(&record, &gone)["game.ini"].as_deref(), None);
        assert_eq!(
            restore(&record, &patched)["game.ini"].as_deref(),
            Some("[S]\nOther=keep\n")
        );

        let created = files(&[]);
        let (created_patched, created_record) =
            apply(&[edit("new.ini", "S", "Key", "new")], &created);
        let gone = files(&[("new.ini", None)]);
        assert_eq!(restore(&created_record, &gone)["new.ini"].as_deref(), None);
        assert_eq!(
            restore(&created_record, &created_patched)["new.ini"].as_deref(),
            None
        );
    }

    #[test]
    fn restore_of_a_value_and_a_new_key_keeps_a_file_without_a_final_newline() {
        for ending in ["\n", "\r\n"] {
            let before = format!("[A]{ending}k=1");
            let input = files(&[("game.ini", Some(before.as_str()))]);
            let edits = [
                edit("game.ini", "A", "k", "9"),
                edit("game.ini", "A", "z", "9"),
            ];
            let (patched, record) = apply(&edits, &input);
            assert_eq!(
                patched["game.ini"].as_deref(),
                Some(format!("[A]{ending}k=9{ending}z=9{ending}").as_str())
            );
            assert_eq!(restore(&record, &patched), input);
        }
    }

    #[test]
    fn restore_of_a_new_key_and_a_value_keeps_a_file_without_a_final_newline() {
        for ending in ["\n", "\r\n"] {
            let before = format!("[A]{ending}k=1");
            let input = files(&[("game.ini", Some(before.as_str()))]);
            let edits = [
                edit("game.ini", "A", "z", "9"),
                edit("game.ini", "A", "k", "9"),
            ];
            let (patched, record) = apply(&edits, &input);
            assert_eq!(
                patched["game.ini"].as_deref(),
                Some(format!("[A]{ending}k=9{ending}z=9{ending}").as_str())
            );
            assert_eq!(restore(&record, &patched), input);
        }
    }

    #[test]
    fn restore_of_a_value_and_a_new_key_in_a_later_section_is_byte_identical() {
        let input = files(&[(
            "game.ini",
            Some("\r\n[Display]\r\n  B = 1 \r\n[video]\r\nb=2\r\n  A = 7 "),
        )]);
        let edits = [
            edit("game.ini", "VIDEO", "a", "9"),
            edit("game.ini", "VIDEO", "new", "9"),
        ];
        let (patched, record) = apply(&edits, &input);
        assert_eq!(
            patched["game.ini"].as_deref(),
            Some("\r\n[Display]\r\n  B = 1 \r\n[video]\r\nb=2\r\n  A = 9\r\nnew=9\r\n")
        );
        assert_eq!(restore(&record, &patched), input);
    }

    #[test]
    fn a_record_round_trips_through_its_text() {
        let input = files(&[("game.ini", Some("[S]\nKey=a\tb\n"))]);
        let (_, record) = apply(
            &[
                edit("game.ini", "S", "Key", "new"),
                edit("new.ini", "T", "Other", "x"),
            ],
            &input,
        );
        assert_eq!(PatchRecord::from_text(&record.to_text()), Ok(record));
    }
}
