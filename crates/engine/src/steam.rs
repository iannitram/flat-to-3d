//! Valve KeyValues (VDF/ACF) parser, multi-library Steam game discovery, Proton `compatdata`
//! locator, and byte-preserving `localconfig.vdf` launch-option splicer.
//!
//! # Architectural Role
//! Steam stores its library topology, installed application manifests, and per-user launch options
//! in Valve's text KeyValues format across several files under `~/.local/share/Steam`
//! ([`DEFAULT_STEAM_ROOT`]):
//! - **`steamapps/libraryfolders.vdf`**: enumerates all mounted Steam library roots (internal NVMe
//!   SSD, removable microSD cards under `/run/media/...`, and external USB drives) in both modern
//!   post-2021 block syntax (`"0" { "path" "..." }`) and legacy pre-2021 flat syntax
//!   (`"1" "/path"`).
//! - **`<library>/steamapps/appmanifest_<appid>.acf`**: per-game installation state; bit 4
//!   (`FULLY_INSTALLED`, `StateFlags & 4 != 0`) distinguishes playable installs from queued or
//!   partial downloads.
//! - **`<library>/steamapps/compatdata/<appid>/`**: per-game Proton Wine prefix located by
//!   [`compatdata`] for routes like UEVR that stage files inside the game's Windows user profile.
//! - **`userdata/<steam3_id>/config/localconfig.vdf`**: per-user settings tree holding each app's
//!   `"LaunchOptions"` string. During `flat3d-inject uninstall`, [`remove_recorded_wrapper`] uses
//!   byte-span tokenizing (`launch_options_span`) to splice *only* the `LaunchOptions` value slice
//!   in place—leaving every surrounding byte, comment, formatting tab, and unrelated VDF escape in
//!   Steam's multi-megabyte `localconfig.vdf` completely untouched.
//!
//! # Consumers
//! - [`crate::catalog::catalog`] calls [`installed_games`] to feed Desktop Mode (`crates/app`),
//!   Game Mode (`decky/`), `list`, `rows`, and `collection`.
//! - [`crate::injectors`] and [`crate::wrapper`] call [`installed_games`], [`library_of`], and
//!   [`compatdata`] to locate game binaries and Proton prefixes.
//! - [`crate::install::execute_uninstall`] calls [`remove_recorded_wrapper`] to restore clean
//!   Steam launch options on uninstall.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

/// Default Steam installation directory on Linux/SteamOS, relative to `$HOME`
/// (`~/.local/share/Steam`).
pub const DEFAULT_STEAM_ROOT: &str = ".local/share/Steam";

/// Steam `AppState` `StateFlags` bitmask (`0x4`) indicating that the application payload is fully
/// installed on disk rather than merely scheduled, downloading, or awaiting initial depot staging.
const FULLY_INSTALLED: u32 = 4;

/// Discovered Steam application with `StateFlags & 4 != 0` and a traversal-safe `installdir`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
    /// Numeric Steam application ID parsed from `"appid"` inside `appmanifest_<appid>.acf`.
    pub appid: u32,
    /// Display title parsed from `"name"` inside `appmanifest_<appid>.acf`.
    pub name: String,
    /// Resolved path `<library>/steamapps/common/<installdir>` (verified to stay strictly one
    /// directory level below `common/`).
    pub install_dir: PathBuf,
}

/// Discovers every fully installed Steam game across `steam_root` and all valid library mounts
/// listed in `<steam_root>/steamapps/libraryfolders.vdf`.
///
/// # Deduplication, Ordering, & Error Semantics
/// - **Missing Steam install**: if `libraryfolders.vdf` does not exist (`ErrorKind::NotFound`),
///   returns `Ok(Vec::new())` so fresh hosts without Steam degrade cleanly.
/// - **Corrupt `libraryfolders.vdf`**: if the file exists but fails UTF-8 decoding or VDF parsing,
///   returns `Err(ErrorKind::InvalidData)` rather than silently hiding external libraries behind a
///   partial list.
/// - **Root library always scanned first**: pre-2021 `libraryfolders.vdf` files omitted library `0`
///   (`steam_root` itself) and listed only secondary folders `1..N`, so `steam_root` is always
///   prepended ahead of `library_paths`.
/// - **Stale-copy tie-breaking**: when the same `appid` has manifests in two libraries (for example
///   an uncleaned manifest after moving a game to an SD card), `sort_by_key(|g| !g.install_dir.is_dir())`
///   is stable, so an entry whose `steamapps/common/<dir>` directory actually exists on disk wins
///   over a ghost manifest, and earlier libraries win ties when both exist.
/// - **Final order**: case-insensitive Unicode lowercase title, breaking identical-title ties by
///   ascending numeric `appid`.
pub fn installed_games(steam_root: &Path) -> io::Result<Vec<Game>> {
    let vdf = steam_root.join("steamapps").join("libraryfolders.vdf");
    let text = match fs::read_to_string(&vdf) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let top = parse(&text).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "malformed libraryfolders.vdf")
    })?;
    // The root is always read: older files may list only the extra libraries.
    let libraries = std::iter::once(steam_root.to_path_buf()).chain(library_paths(&top));
    let mut games: Vec<Game> = libraries
        .flat_map(|library| installed_in(&library))
        .collect();
    // A game two folders hold is listed once: its first copy whose install folder exists, else its
    // first copy. The sort is stable, so the earlier folder wins among copies that are alike.
    games.sort_by_key(|game| !game.install_dir.is_dir());
    let mut seen = HashSet::new();
    games.retain(|game| seen.insert(game.appid));
    games.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.appid.cmp(&b.appid))
    });
    Ok(games)
}

/// Extracts the owning Steam library root `<library>` from a game whose `install_dir` has the
/// canonical `<library>/steamapps/common/<folder>` structure, or `None` if `install_dir` does not
/// sit under `steamapps/common/`.
pub fn library_of(game: &Game) -> Option<PathBuf> {
    let install_dir = &game.install_dir;
    install_dir.file_name()?;
    let common = install_dir.parent()?;
    if common.file_name()? != OsStr::new("common") {
        return None;
    }
    let steamapps = common.parent()?;
    if steamapps.file_name()? != OsStr::new("steamapps") {
        return None;
    }
    steamapps.parent().map(Path::to_path_buf)
}

/// Locates the existing Proton prefix folder `<library>/steamapps/compatdata/<appid>` for `game`.
///
/// # Search Order Rationale
/// Steam normally places `compatdata/<appid>` in the same library as the game, but when a game is
/// installed on a removable microSD card or moved across drives, Steam often keeps `compatdata` on
/// the internal SSD (`steam_root`) or in another configured library. [`compatdata`] probes:
/// 1. `library_of(game)` (the game's own library) first,
/// 2. `steam_root` (`~/.local/share/Steam`) second,
/// 3. any remaining libraries in `libraryfolders.vdf` in file order.
///
/// Returns the first directory that exists on disk, or `None` if Proton has never initialized a
/// prefix for `game` yet.
pub fn compatdata(steam_root: &Path, game: &Game) -> Option<PathBuf> {
    let vdf = steam_root.join("steamapps").join("libraryfolders.vdf");
    let libraries = fs::read_to_string(vdf)
        .ok()
        .and_then(|text| parse(&text))
        .map(|top| library_paths(&top))
        .unwrap_or_default();

    let own_library = library_of(game);
    let mut candidates = Vec::new();
    if let Some(library) = &own_library {
        candidates.push(library.clone());
    }
    candidates.push(steam_root.to_path_buf());
    candidates.extend(
        libraries
            .into_iter()
            .filter(|library| Some(library) != own_library.as_ref() && library != steam_root),
    );

    candidates.into_iter().find_map(|library| {
        let compatdata = library
            .join("steamapps")
            .join("compatdata")
            .join(game.appid.to_string());
        compatdata.is_dir().then_some(compatdata)
    })
}

/// Extracts absolute library directory paths from a parsed `libraryfolders.vdf` syntax tree in file
/// order.
///
/// Supports both modern Steam block entries (`"1" { "path" "/run/media/..." }`) and pre-2021
/// numeric string entries (`"1" "/run/media/..."`, ignoring non-numeric metadata keys like
/// `"TimeNextStatsReport"` or `"contentstatsid"`). Drops empty or relative paths because resolving
/// a relative path against the process working directory could misidentify random folders as Steam
/// libraries.
fn library_paths(top: &[Pair]) -> Vec<PathBuf> {
    let Some(folders) = block(top, "libraryfolders") else {
        return Vec::new();
    };
    folders
        .iter()
        .filter_map(|(key, value)| match value {
            Value::Block(library) => field(library, "path").map(PathBuf::from),
            // Steam before 2021 wrote each library as `"<number>" "<path>"`.
            Value::Text(path) if key.parse::<u32>().is_ok() => Some(PathBuf::from(path)),
            Value::Text(_) => None,
        })
        .filter(|path| path.is_absolute())
        .collect()
}

/// Scans `<library>/steamapps/` for `appmanifest_*.acf` files and parses all valid, fully installed
/// [`Game`] records, silently skipping missing/unmounted libraries or corrupt individual manifests.
fn installed_in(library: &Path) -> Vec<Game> {
    let Ok(entries) = fs::read_dir(library.join("steamapps")) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| is_manifest(&entry.file_name()))
        .filter_map(|entry| game_from_manifest(&fs::read_to_string(entry.path()).ok()?, library))
        .collect()
}

/// Returns `true` iff `file_name` is valid UTF-8 matching Steam's `"appmanifest_*.acf"` naming
/// pattern (ignoring `.tmp` downloads, backup files, or non-ACF files).
fn is_manifest(file_name: &OsStr) -> bool {
    file_name
        .to_str()
        .is_some_and(|name| name.starts_with("appmanifest_") && name.ends_with(".acf"))
}

/// Parses a single `appmanifest_<appid>.acf` file into a [`Game`] rooted under `library`.
///
/// Returns `None` if the VDF syntax is malformed, lacks `"AppState"`, does not have
/// `StateFlags & FULLY_INSTALLED != 0`, lacks valid `"appid"` or `"name"` fields, or specifies an
/// `"installdir"` rejected by [`is_folder_name`].
fn game_from_manifest(text: &str, library: &Path) -> Option<Game> {
    let top = parse(text)?;
    let app = block(&top, "AppState")?;
    let flags: u32 = field(app, "StateFlags")?.parse().ok()?;
    if flags & FULLY_INSTALLED == 0 {
        return None;
    }
    let installdir = field(app, "installdir").filter(|dir| is_folder_name(dir))?;
    Some(Game {
        appid: field(app, "appid")?.parse().ok()?,
        name: field(app, "name")?.to_string(),
        install_dir: library.join("steamapps").join("common").join(installdir),
    })
}

/// Validates that `name` is strictly a single `Component::Normal` directory basename so joining it
/// onto `steamapps/common/` can never escape `common/`.
///
/// # Path-Traversal & Platform Edge Cases
/// - Rejects `""`, `"."`, `".."`, `"Game/Sub"`, and absolute paths like `"/etc"` (note that
///   `Path::join("/etc")` in Rust replaces the entire base path!).
/// - On Windows test hosts (`cfg!(windows)`), Win32 path canonicalization silently strips trailing
///   dots and spaces (turning `"..."` into `common` itself and `"Game 50."` into `"Game 50"`), so
///   names ending in `'.'` or `' '` are rejected on Windows while permitted on Linux ext4/btrfs.
fn is_folder_name(name: &str) -> bool {
    if cfg!(windows) && (name.ends_with('.') || name.ends_with(' ')) {
        return false;
    }
    let mut parts = Path::new(name).components();
    matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    )
}

/// AST node in a parsed Valve KeyValues (VDF/ACF) document: either a leaf string or an ordered
/// nested `{ ... }` block of key/value pairs.
#[derive(Debug, PartialEq)]
enum Value {
    /// Unescaped string literal from `"key" "value"`.
    Text(String),
    /// Nested list of `(key, Value)` pairs inside `{ ... }`.
    Block(Vec<Pair>),
}

/// Single `(key, Value)` entry inside a VDF block; stored as a `Vec<Pair>` rather than a map so
/// duplicate keys preserve Steam's first-match precedence and original order.
type Pair = (String, Value);

/// Lexical token produced by [`tokenize`] while scanning a VDF/ACF document.
enum Token {
    /// Quoted string token with `\\` and `\"` escapes resolved.
    Text(String),
    /// Opening brace `{` starting a nested [`Value::Block`].
    Open,
    /// Closing brace `}` ending a nested [`Value::Block`].
    Close,
}

/// Looks up the first [`Value::Text`] entry under `key` in `pairs`, matching `key`
/// case-insensitively (`eq_ignore_ascii_case`, matching Valve's KeyValues lookup rules where
/// `"StateFlags"` and `"stateflags"` are equivalent).
fn field<'a>(pairs: &'a [Pair], key: &str) -> Option<&'a str> {
    pairs.iter().find_map(|(k, value)| match value {
        Value::Text(text) if k.eq_ignore_ascii_case(key) => Some(text.as_str()),
        _ => None,
    })
}

/// Looks up the first [`Value::Block`] slice under `key` in `pairs`, matching `key`
/// case-insensitively (`eq_ignore_ascii_case`, e.g. `"libraryfolders"` vs `"LibraryFolders"`).
fn block<'a>(pairs: &'a [Pair], key: &str) -> Option<&'a [Pair]> {
    pairs.iter().find_map(|(k, value)| match value {
        Value::Block(pairs) if k.eq_ignore_ascii_case(key) => Some(pairs.as_slice()),
        _ => None,
    })
}

/// Splices our recorded `flat3d-run` wrapper out of `appid`'s `"LaunchOptions"` entry inside a
/// Steam `localconfig.vdf` document without reformatting or re-serializing the rest of the file.
///
/// # Raw-Span Splicing Strategy & User-Edit Preservation
/// Re-serializing `localconfig.vdf` from an AST would destroy comments, normalize indentation, and
/// risk altering backslash escapes across thousands of unrelated Steam settings. Instead:
/// 1. `launch_options_span` validates the whole VDF file and locates the exact byte range
///    (`span`) inside the quotes of `appid`'s `"LaunchOptions"` value, returning `Ok(None)` if
///    `appid` has no `"LaunchOptions"` key.
/// 2. If the decoded `options` string still matches `record.applied` verbatim (the user never
///    edited launch options after `flat3d-run` was added), `splice_out_wrapper` tries cutting out
///    just our wrapper tokens from the raw bytes so existing escape sequences stay untouched; if
///    whitespace normalization made the spliced string differ from `record.before`, `encode_vdf_value`
///    encodes `record.before` matching the line's existing backslash style (`raw.contains("\\\\")`).
/// 3. If the user *did* edit `"LaunchOptions"` after `flat3d-run` was added (`options != record.applied`),
///    only our `flat3d-run` wrapper words (and synthetic `%command%` when `record.before` had none)
///    are spliced out, preserving every flag or wrapper the user added later.
/// 4. Returns `Ok(None)` when no byte change is needed (`value == raw`), avoiding unnecessary disk
///    writes to `localconfig.vdf`.
pub fn remove_recorded_wrapper(
    text: &str,
    appid: u32,
    record: &crate::launch_options::LaunchRecord,
) -> Result<Option<String>, String> {
    let Some((options, span)) = launch_options_span(text, appid)? else {
        return Ok(None);
    };
    let raw = &text[span.clone()];
    let spliced = splice_out_wrapper(raw, record);
    let value = if options == record.applied {
        // The line is exactly what we wrote. Cutting our words out of the raw bytes keeps every
        // escape as the user wrote it; when that does not read back as the recorded original
        // (we also normalised the spacing), encode the original in the line's own escape style.
        match spliced {
            Some(value) if decode_vdf_value(&value) == record.before => value,
            _ => encode_vdf_value(&record.before, raw.contains("\\\\")),
        }
    } else {
        // The line was edited after we wrote it: remove only our wrapper words.
        match spliced {
            Some(value) => value,
            None => return Ok(None),
        }
    };
    if value == raw {
        return Ok(None);
    }
    let mut output = String::with_capacity(text.len());
    output.push_str(&text[..span.start]);
    output.push_str(&value);
    output.push_str(&text[span.end..]);
    Ok(Some(output))
}

/// Excises all `flat3d-run` wrapper spans (plus one adjacent space/tab delimiter per removed word,
/// and any synthetic leading `%command%` added when `record.before` lacked one) from the raw VDF
/// value slice `raw`, preserving every other byte verbatim.
fn splice_out_wrapper(raw: &str, record: &crate::launch_options::LaunchRecord) -> Option<String> {
    let removals = raw_wrapper_spans(raw);
    if removals.is_empty() {
        return None;
    }
    let mut value = String::with_capacity(raw.len());
    let mut cursor = 0;
    for removal in removals {
        value.push_str(&raw[cursor..removal.start]);
        cursor = removal.end;
        let rest = &raw[cursor..];
        let gap = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        if gap > 0 {
            cursor += 1;
        } else if value.ends_with([' ', '\t']) {
            value.pop();
        }
    }
    value.push_str(&raw[cursor..]);
    // A line with no `%command%` got one put after the wrapper; take it back off when the
    // original had none of its own and the line still starts with it.
    let had_command = record
        .before
        .split_whitespace()
        .any(|word| word == "%command%");
    if !had_command {
        if let Some(after) = value.strip_prefix("%command%") {
            if after.is_empty() || after.starts_with([' ', '\t']) {
                value = after.strip_prefix([' ', '\t']).unwrap_or(after).to_string();
            }
        }
    }
    Some(value)
}

/// Decodes the interior of a VDF quoted string using Valve's exact two-escape rule: `\\` -> `\`
/// and `\"` -> `"`, while leaving lone backslashes before any other character (e.g. `C:\Games`)
/// literal.
fn decode_vdf_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('\\', Some('\\' | '"')) => out.extend(chars.next()),
            _ => out.push(c),
        }
    }
    out
}

/// Encodes `value` for placement inside VDF double quotes so [`decode_vdf_value`] round-trips it
/// losslessly.
///
/// - When `double_all` is `true` (Steam's canonical style when `\\` was detected in the original
///   value), every `\` becomes `\\`.
/// - When `double_all` is `false` (hand-edited Windows paths like `C:\foo`), only backslashes that
///   would otherwise escape a following `\`, `"`, or the closing quote at end-of-string are
///   doubled, keeping `C:\foo` readable.
fn encode_vdf_value(value: &str, double_all: bool) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' if double_all => out.push_str("\\\\"),
            '\\' => match chars.peek() {
                None | Some('\\') | Some('"') => out.push_str("\\\\"),
                Some(_) => out.push('\\'),
            },
            c => out.push(c),
        }
    }
    out
}

/// Locates byte ranges of all `flat3d-run` (or `.../flat3d-run`) tokens appearing before
/// `%command%` inside a raw VDF launch-options slice.
///
/// Because [`crate::launch_options::add_wrapper_at`] rejects paths containing spaces, quotes, or
/// backslashes, wrapper tokens never contain VDF escape sequences and can be scanned directly over
/// `char_indices()`.
fn raw_wrapper_spans(value: &str) -> Vec<std::ops::Range<usize>> {
    let mut spans = Vec::new();
    let mut start = None;
    let mut words = Vec::new();
    for (at, c) in value.char_indices() {
        if c.is_whitespace() {
            if let Some(from) = start.take() {
                words.push((from..at, &value[from..at]));
            }
        } else if start.is_none() {
            start = Some(at);
        }
    }
    if let Some(from) = start {
        words.push((from..value.len(), &value[from..]));
    }
    for (span, word) in words {
        if word == "%command%" {
            break;
        }
        if word.rsplit('/').next() == Some(crate::launch_options::WRAPPER) {
            spans.push(span);
        }
    }
    spans
}

/// Validates a full `localconfig.vdf` document and locates `(decoded_value, interior_byte_range)`
/// for `<appid>`'s `"LaunchOptions"` string inside any `"apps"` (or `"Apps"`) block.
///
/// `interior_byte_range` spans the exact bytes *between* (excluding) the opening and closing `"`
/// delimiters of `"LaunchOptions"` so [`remove_recorded_wrapper`] can splice replacement text in
/// place. Returns `Err("malformed localconfig.vdf")` if `text` fails [`parse`] (including nesting
/// past [`MAX_DEPTH`] or unbalanced braces).
fn launch_options_span(
    text: &str,
    appid: u32,
) -> Result<Option<(String, std::ops::Range<usize>)>, String> {
    /// Byte-spanned VDF token tracking both unescaped string text and its interior byte range in
    /// the original source buffer.
    #[derive(Debug)]
    enum SpanToken {
        /// Quoted string with decoded value and `start..end` byte offsets inside the surrounding
        /// double quotes.
        Text(String, std::ops::Range<usize>),
        /// `{` block-open delimiter.
        Open,
        /// `}` block-close delimiter.
        Close,
    }
    /// Tokenizes VDF `text` identically to [`tokenize`] (skipping UTF-8 BOM `\u{feff}` and `//`
    /// line comments, unescaping `\\` and `\"`) while recording exact byte spans for string values.
    fn tokenize_spanned(text: &str) -> Option<Vec<SpanToken>> {
        let mut tokens = Vec::new();
        let mut chars = text.char_indices().peekable();
        while let Some((_, c)) = chars.peek().copied() {
            match c {
                c if c.is_whitespace() || c == '\u{feff}' => {
                    chars.next();
                }
                '/' => {
                    chars.next();
                    if chars.next().map(|(_, c)| c) != Some('/') {
                        return None;
                    }
                    for (_, c) in chars.by_ref() {
                        if c == '\n' {
                            break;
                        }
                    }
                }
                '{' => {
                    chars.next();
                    tokens.push(SpanToken::Open);
                }
                '}' => {
                    chars.next();
                    tokens.push(SpanToken::Close);
                }
                '"' => {
                    let (quote_at, _) = chars.next()?;
                    let mut value = String::new();
                    let end = loop {
                        let (at, c) = chars.next()?;
                        match c {
                            '"' => break at,
                            '\\' => match chars.peek().copied() {
                                Some((_, next @ ('\\' | '"'))) => {
                                    chars.next();
                                    value.push(next);
                                }
                                _ => value.push('\\'),
                            },
                            c => value.push(c),
                        }
                    };
                    let start = quote_at + 1;
                    tokens.push(SpanToken::Text(value, start..end));
                }
                _ => return None,
            }
        }
        Some(tokens)
    }
    /// Finds the token index of the matching [`SpanToken::Close`] balancing the [`SpanToken::Open`]
    /// at `open`.
    fn block_end(tokens: &[SpanToken], open: usize) -> Option<usize> {
        let mut depth = 0usize;
        for (index, token) in tokens.iter().enumerate().skip(open) {
            match token {
                SpanToken::Open => depth += 1,
                SpanToken::Close => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(index);
                    }
                }
                SpanToken::Text(_, _) => {}
            }
        }
        None
    }
    /// Searches direct children of an `"apps"` block (`tokens[start..end]`) for `<appid>` and
    /// returns the decoded text and byte span of its `"LaunchOptions"` field if present.
    fn options_in_app(
        tokens: &[SpanToken],
        start: usize,
        end: usize,
        appid: &str,
    ) -> Option<(String, std::ops::Range<usize>)> {
        let mut pos = start;
        while pos < end {
            let SpanToken::Text(key, _) = tokens.get(pos)? else {
                return None;
            };
            pos += 1;
            match tokens.get(pos)? {
                SpanToken::Text(_, _) => pos += 1,
                SpanToken::Open => {
                    let close = block_end(tokens, pos)?;
                    if key == appid {
                        let mut field = pos + 1;
                        while field < close {
                            let SpanToken::Text(name, _) = tokens.get(field)? else {
                                return None;
                            };
                            field += 1;
                            match tokens.get(field)? {
                                SpanToken::Text(value, span)
                                    if name.eq_ignore_ascii_case("LaunchOptions") =>
                                {
                                    return Some((value.clone(), span.clone()));
                                }
                                SpanToken::Text(_, _) => field += 1,
                                SpanToken::Open => field = block_end(tokens, field)? + 1,
                                SpanToken::Close => return None,
                            }
                        }
                        return None;
                    }
                    pos = close + 1;
                }
                SpanToken::Close => return None,
            }
        }
        None
    }
    /// Recursively walks VDF blocks in `tokens[start..end]` looking for `"apps"` (case-insensitive,
    /// typically under `UserLocalConfigStore -> Software -> Valve -> Steam -> apps`) that holds a
    /// `"LaunchOptions"` entry for `appid`.
    fn find_apps(
        tokens: &[SpanToken],
        start: usize,
        end: usize,
        appid: &str,
    ) -> Option<(String, std::ops::Range<usize>)> {
        let mut pos = start;
        while pos < end {
            let SpanToken::Text(key, _) = tokens.get(pos)? else {
                return None;
            };
            pos += 1;
            match tokens.get(pos)? {
                SpanToken::Text(_, _) => pos += 1,
                SpanToken::Open => {
                    let close = block_end(tokens, pos)?;
                    let found = if key.eq_ignore_ascii_case("apps") {
                        options_in_app(tokens, pos + 1, close, appid)
                    } else {
                        None
                    };
                    if found.is_some() {
                        return found;
                    }
                    if let Some(found) = find_apps(tokens, pos + 1, close, appid) {
                        return Some(found);
                    }
                    pos = close + 1;
                }
                SpanToken::Close => return None,
            }
        }
        None
    }

    if parse(text).is_none() {
        return Err("malformed localconfig.vdf".to_string());
    }
    let tokens = tokenize_spanned(text).ok_or_else(|| "malformed localconfig.vdf".to_string())?;
    Ok(find_apps(&tokens, 0, tokens.len(), &appid.to_string()))
}

/// Recursion guard capping nested `{ ... }` block depth (`64` levels) so crafted or corrupted VDF
/// files return `None` cleanly instead of exhausting the call stack (real Steam files nest 3–6
/// levels deep).
const MAX_DEPTH: usize = 64;

/// Parses a complete Valve KeyValues (VDF/ACF) text document into top-level `(key, Value)` pairs,
/// returning `None` on any lexical error, unbalanced brace, missing value, or depth > [`MAX_DEPTH`].
fn parse(text: &str) -> Option<Vec<Pair>> {
    let tokens = tokenize(text)?;
    let mut pos = 0;
    parse_pairs(&tokens, &mut pos, true, 0)
}

/// Recursive-descent KeyValues block parser reading `(key, Value)` pairs from `tokens[*pos..]`.
///
/// - When `top_level == true`, runs until end-of-input and rejects stray [`Token::Close`] braces.
/// - When `top_level == false`, consumes up to the matching [`Token::Close`] and rejects premature
///   EOF or nesting deeper than [`MAX_DEPTH`].
fn parse_pairs(
    tokens: &[Token],
    pos: &mut usize,
    top_level: bool,
    depth: usize,
) -> Option<Vec<Pair>> {
    let mut pairs = Vec::new();
    loop {
        let key = match tokens.get(*pos) {
            None => return top_level.then_some(pairs),
            Some(Token::Close) => {
                *pos += 1;
                return (!top_level).then_some(pairs);
            }
            Some(Token::Open) => return None,
            Some(Token::Text(key)) => key.clone(),
        };
        *pos += 1;
        let value = match tokens.get(*pos)? {
            Token::Text(text) => {
                *pos += 1;
                Value::Text(text.clone())
            }
            Token::Open => {
                *pos += 1;
                if depth >= MAX_DEPTH {
                    return None;
                }
                Value::Block(parse_pairs(tokens, pos, false, depth + 1)?)
            }
            Token::Close => return None,
        };
        pairs.push((key, value));
    }
}

/// Tokenizes Valve KeyValues text into quoted [`Token::Text`] literals and `{` / `}` braces.
///
/// # Valve VDF Lexical Edge Cases
/// - **UTF-8 BOM (`\u{feff}`)**: Windows text editors frequently prepend a UTF-8 byte-order mark,
///   which `char::is_whitespace()` returns `false` for in Rust; explicitly skipping `'\u{feff}'`
///   prevents rejecting user-edited VDF files.
/// - **`//` comments**: skip through `'\n'` (or EOF), while a lone `'/'` is rejected as malformed.
/// - **Backslash quoting**: inside `"..."`, only `\\` and `\"` act as escape sequences; any other
///   `\x` (such as `\n` or `\t` in Windows path `"C:\new\tools"`) preserves the literal `'\\'` so
///   unquoted Windows paths survive intact.
fn tokenize(text: &str) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        match c {
            // Editors can leave a byte-order mark at the start; it is not whitespace.
            c if c.is_whitespace() || c == '\u{feff}' => {
                chars.next();
            }
            '/' => {
                chars.next();
                if chars.next() != Some('/') {
                    return None;
                }
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '{' => {
                chars.next();
                tokens.push(Token::Open);
            }
            '}' => {
                chars.next();
                tokens.push(Token::Close);
            }
            '"' => {
                chars.next();
                let mut text = String::new();
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.peek() {
                            Some('\\') => text.push(chars.next()?),
                            Some('"') => text.push(chars.next()?),
                            _ => text.push('\\'),
                        },
                        c => text.push(c),
                    }
                }
                tokens.push(Token::Text(text));
            }
            _ => return None,
        }
    }
    Some(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyvalues_keep_escaped_quotes_and_windows_paths() {
        let parsed = parse("\"a\" \"say \\\"hi\\\" C:\\Games\"\n\"b\" \"x\\\\y\"").unwrap();
        assert_eq!(
            parsed,
            vec![
                ("a".into(), Value::Text("say \"hi\" C:\\Games".into())),
                ("b".into(), Value::Text("x\\y".into())),
            ]
        );
    }

    #[test]
    fn an_unclosed_block_is_malformed() {
        assert!(parse("\"libraryfolders\" {\n\"0\" { \"path\" \"/x\"\n").is_none());
    }

    #[test]
    fn the_older_libraryfolders_layout_lists_paths_by_number() {
        let games = std::env::temp_dir().join("flat3d-steam-games");
        let text = format!(
            "\"LibraryFolders\"\n{{\n\t\"TimeNextStatsReport\"\t\t\"1\"\n\t\"1\"\t\t\"{}\"\n}}\n",
            games.display()
        );
        let top = parse(&text).unwrap();
        assert_eq!(library_paths(&top), vec![games]);
    }

    #[test]
    fn a_byte_order_mark_at_the_start_is_skipped() {
        let parsed = parse("\u{feff}\"a\" \"b\"").unwrap();
        assert_eq!(parsed, vec![("a".into(), Value::Text("b".into()))]);
    }

    #[test]
    fn an_empty_or_relative_library_path_is_dropped() {
        let top = parse(
            "\"libraryfolders\" { \"0\" { \"path\" \"\" } \"1\" { \"path\" \"games\" } \"2\" \"\" \"3\" \"games\" }",
        )
        .unwrap();
        assert_eq!(library_paths(&top), Vec::<PathBuf>::new());
    }

    #[test]
    fn blocks_nested_past_the_limit_are_malformed() {
        let nested = |depth: usize| format!("{}{}", "\"x\" {".repeat(depth), "}".repeat(depth));
        assert!(parse(&nested(MAX_DEPTH)).is_some());
        assert!(parse(&nested(MAX_DEPTH + 1)).is_none());
    }

    /// Creates a clean PID-scoped temporary directory for unit test isolation.
    fn fresh_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("flat3d-steam-unit-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Writes `text` to `<root>/steamapps/libraryfolders.vdf` for unit test fixtures.
    fn write_vdf(root: &Path, text: &str) {
        fs::create_dir_all(root.join("steamapps")).unwrap();
        fs::write(root.join("steamapps").join("libraryfolders.vdf"), text).unwrap();
    }

    /// Writes a minimal `StateFlags = 4` `appmanifest_<appid>.acf` fixture under `library`.
    fn add_manifest(library: &Path, appid: u32) {
        let apps = library.join("steamapps");
        fs::create_dir_all(&apps).unwrap();
        let text = format!(
            "\"AppState\"\n{{\n\t\"appid\"\t\t\"{appid}\"\n\t\"name\"\t\t\"Game {appid}\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"Game {appid}\"\n}}\n"
        );
        fs::write(apps.join(format!("appmanifest_{appid}.acf")), text).unwrap();
    }

    #[test]
    fn the_root_is_read_even_when_an_older_vdf_leaves_it_out() {
        let root = fresh_dir("root-left-out");
        let sd = fresh_dir("root-left-out-sd");
        write_vdf(
            &root,
            &format!(
                "\"LibraryFolders\"\n{{\n\t\"1\"\t\t\"{}\"\n}}\n",
                sd.display()
            ),
        );
        add_manifest(&root, 10);
        add_manifest(&sd, 20);
        let appids: Vec<u32> = installed_games(&root)
            .unwrap()
            .iter()
            .map(|game| game.appid)
            .collect();
        assert_eq!(appids, vec![10, 20]);
    }

    #[test]
    fn a_game_listed_by_two_folders_is_listed_once() {
        let root = fresh_dir("listed-twice");
        let sd = fresh_dir("listed-twice-sd");
        let (root_path, sd_path) = (root.display(), sd.display());
        write_vdf(
            &root,
            &format!(
                "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{root_path}\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{sd_path}\"\n\t}}\n}}\n"
            ),
        );
        add_manifest(&root, 30);
        add_manifest(&sd, 30);
        add_manifest(&sd, 31);
        fs::create_dir_all(root.join("steamapps/common/Game 30")).unwrap();
        fs::create_dir_all(sd.join("steamapps/common/Game 30")).unwrap();
        assert_eq!(
            installed_games(&root).unwrap(),
            vec![
                Game {
                    appid: 30,
                    name: "Game 30".into(),
                    install_dir: root.join("steamapps/common/Game 30")
                },
                Game {
                    appid: 31,
                    name: "Game 31".into(),
                    install_dir: sd.join("steamapps/common/Game 31")
                },
            ]
        );
    }

    #[test]
    fn a_stale_copy_does_not_hide_the_install_that_exists() {
        let root = fresh_dir("stale-root");
        let sd = fresh_dir("stale-sd");
        write_vdf(
            &root,
            &format!("\"libraryfolders\" {{ \"1\" \"{}\" }}\n", sd.display()),
        );
        add_manifest(&root, 40);
        add_manifest(&sd, 40);
        fs::create_dir_all(sd.join("steamapps/common/Game 40")).unwrap();
        assert_eq!(
            installed_games(&root).unwrap(),
            vec![Game {
                appid: 40,
                name: "Game 40".into(),
                install_dir: sd.join("steamapps/common/Game 40")
            }]
        );
    }

    #[test]
    fn an_installdir_that_leaves_steamapps_common_is_skipped() {
        let root = fresh_dir("escape");
        write_vdf(&root, "\"libraryfolders\" {}\n");
        let apps = root.join("steamapps");
        let installdirs = [
            (41, "../../escape"),
            (42, "/etc"),
            (43, "Game 43"),
            (44, ".."),
            (45, "."),
            (46, "/"),
            (47, ""),
            (48, "Game/../../escape"),
            (49, "..."),
            (50, "Game 50."),
            (51, "Game 51 "),
        ];
        for (appid, installdir) in installdirs {
            let text = format!(
                "\"AppState\"\n{{\n\t\"appid\"\t\t\"{appid}\"\n\t\"name\"\t\t\"Game {appid}\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"{installdir}\"\n}}\n"
            );
            fs::write(apps.join(format!("appmanifest_{appid}.acf")), text).unwrap();
        }
        let appids: Vec<u32> = installed_games(&root)
            .unwrap()
            .iter()
            .map(|game| game.appid)
            .collect();
        // Windows drops a trailing dot or space from a name, so 49, 50 and 51 are skipped there only.
        let expected = if cfg!(windows) {
            vec![43]
        } else {
            vec![43, 49, 50, 51]
        };
        assert_eq!(appids, expected);
    }

    #[test]
    fn a_non_numeric_key_with_an_absolute_path_is_not_a_library() {
        let root = fresh_dir("stats-key");
        let sd = fresh_dir("stats-key-sd");
        write_vdf(
            &root,
            &format!("\"libraryfolders\" {{ \"Foo\" \"{}\" }}\n", sd.display()),
        );
        add_manifest(&sd, 50);
        assert_eq!(installed_games(&root).unwrap(), vec![]);
    }

    #[test]
    fn among_extra_libraries_the_one_listed_first_wins() {
        let root = fresh_dir("extra-order");
        let first = fresh_dir("extra-order-first");
        let second = fresh_dir("extra-order-second");
        write_vdf(
            &root,
            &format!(
                "\"LibraryFolders\"\n{{\n\t\"1\"\t\t\"{}\"\n\t\"2\"\t\t\"{}\"\n}}\n",
                first.display(),
                second.display()
            ),
        );
        for library in [&first, &second] {
            add_manifest(library, 30);
            fs::create_dir_all(library.join("steamapps/common/Game 30")).unwrap();
        }
        assert_eq!(
            installed_games(&root).unwrap(),
            vec![Game {
                appid: 30,
                name: "Game 30".into(),
                install_dir: first.join("steamapps/common/Game 30")
            }]
        );
    }

    #[test]
    fn the_root_copy_wins_when_the_vdf_omits_the_root() {
        let root = fresh_dir("root-omitted");
        let sd = fresh_dir("root-omitted-sd");
        write_vdf(
            &root,
            &format!(
                "\"LibraryFolders\"\n{{\n\t\"1\"\t\t\"{}\"\n}}\n",
                sd.display()
            ),
        );
        add_manifest(&root, 30);
        add_manifest(&sd, 30);
        fs::create_dir_all(root.join("steamapps/common/Game 30")).unwrap();
        fs::create_dir_all(sd.join("steamapps/common/Game 30")).unwrap();
        assert_eq!(
            installed_games(&root).unwrap(),
            vec![Game {
                appid: 30,
                name: "Game 30".into(),
                install_dir: root.join("steamapps/common/Game 30")
            }]
        );
    }

    #[test]
    fn bit_4_decides_whether_a_game_is_listed() {
        let root = fresh_dir("bit-4");
        write_vdf(&root, "\"libraryfolders\" {}\n");
        let apps = root.join("steamapps");
        for (appid, flags) in [(60, 0), (61, 5), (62, 6), (63, 1030), (64, 16)] {
            let text = format!(
                "\"AppState\"\n{{\n\t\"appid\"\t\t\"{appid}\"\n\t\"name\"\t\t\"Game {appid}\"\n\t\"StateFlags\"\t\t\"{flags}\"\n\t\"installdir\"\t\t\"Game {appid}\"\n}}\n"
            );
            fs::write(apps.join(format!("appmanifest_{appid}.acf")), text).unwrap();
        }
        let appids: Vec<u32> = installed_games(&root)
            .unwrap()
            .iter()
            .map(|game| game.appid)
            .collect();
        assert_eq!(appids, vec![61, 62, 63]);
    }

    #[test]
    fn a_malformed_vdf_is_an_error_not_a_partial_list() {
        let root = fresh_dir("malformed-vdf");
        let sd = fresh_dir("malformed-vdf-sd");
        fs::create_dir_all(root.join("steamapps")).unwrap();
        // The outer block is never closed.
        let text = format!(
            "\"libraryfolders\"\n{{\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n",
            sd.display()
        );
        fs::write(root.join("steamapps").join("libraryfolders.vdf"), text).unwrap();
        add_manifest(&root, 10);
        add_manifest(&sd, 20);
        let err = installed_games(&root).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn a_stray_closing_brace_is_malformed() {
        assert!(parse("\"a\" \"b\" }").is_none());
    }

    /// Writes an `appmanifest_<appid>.acf` fixture with a custom game `name` for sorting tests.
    fn add_named_manifest(library: &Path, appid: u32, name: &str) {
        let apps = library.join("steamapps");
        fs::create_dir_all(&apps).unwrap();
        let text = format!(
            "\"AppState\"\n{{\n\t\"appid\"\t\t\"{appid}\"\n\t\"name\"\t\t\"{name}\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"{name} {appid}\"\n}}\n"
        );
        fs::write(apps.join(format!("appmanifest_{appid}.acf")), text).unwrap();
    }

    #[test]
    fn only_acf_files_are_manifests() {
        let root = fresh_dir("only-acf");
        write_vdf(&root, "\"libraryfolders\" {}\n");
        add_manifest(&root, 71);
        // A real manifest's text under a name Steam does not write, so it is not a manifest.
        let text = "\"AppState\"\n{\n\t\"appid\"\t\t\"70\"\n\t\"name\"\t\t\"Game 70\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"Game 70\"\n}\n";
        fs::write(root.join("steamapps").join("appmanifest_70.txt"), text).unwrap();
        assert_eq!(
            installed_games(&root).unwrap(),
            vec![Game {
                appid: 71,
                name: "Game 71".into(),
                install_dir: root.join("steamapps/common/Game 71")
            }]
        );
    }

    #[test]
    fn keys_match_without_regard_to_case() {
        let root = fresh_dir("key-case");
        write_vdf(&root, "\"libraryfolders\" {}\n");
        let text = "\"AppState\"\n{\n\t\"appid\"\t\t\"80\"\n\t\"name\"\t\t\"Game 80\"\n\t\"stateflags\"\t\t\"4\"\n\t\"installdir\"\t\t\"Game 80\"\n}\n";
        fs::write(root.join("steamapps").join("appmanifest_80.acf"), text).unwrap();
        assert_eq!(
            installed_games(&root).unwrap(),
            vec![Game {
                appid: 80,
                name: "Game 80".into(),
                install_dir: root.join("steamapps/common/Game 80")
            }]
        );
    }

    #[test]
    fn games_with_the_same_name_sort_by_appid() {
        let root = fresh_dir("same-name-order");
        let sd = fresh_dir("same-name-order-sd");
        write_vdf(
            &root,
            &format!(
                "\"libraryfolders\" {{\n\t\"1\"\t\t\"{}\"\n}}\n",
                sd.display()
            ),
        );
        add_named_manifest(&root, 10, "Twin");
        add_named_manifest(&sd, 9, "Twin");
        assert_eq!(
            installed_games(&root).unwrap(),
            vec![
                Game {
                    appid: 9,
                    name: "Twin".into(),
                    install_dir: sd.join("steamapps/common/Twin 9")
                },
                Game {
                    appid: 10,
                    name: "Twin".into(),
                    install_dir: root.join("steamapps/common/Twin 10")
                },
            ]
        );
    }

    #[test]
    fn two_games_with_the_same_name_are_both_listed() {
        let root = fresh_dir("same-name-twice");
        write_vdf(&root, "\"libraryfolders\" {}\n");
        add_named_manifest(&root, 70, "Twin");
        add_named_manifest(&root, 71, "Twin");
        assert_eq!(
            installed_games(&root).unwrap(),
            vec![
                Game {
                    appid: 70,
                    name: "Twin".into(),
                    install_dir: root.join("steamapps/common/Twin 70")
                },
                Game {
                    appid: 71,
                    name: "Twin".into(),
                    install_dir: root.join("steamapps/common/Twin 71")
                },
            ]
        );
    }

    #[test]
    fn a_manifest_without_an_installdir_is_left_out() {
        let root = fresh_dir("no-installdir");
        write_vdf(&root, "\"libraryfolders\" {}\n");
        let text = "\"AppState\"\n{\n\t\"appid\"\t\t\"90\"\n\t\"name\"\t\t\"Game 90\"\n\t\"StateFlags\"\t\t\"4\"\n}\n";
        fs::write(root.join("steamapps").join("appmanifest_90.acf"), text).unwrap();
        add_manifest(&root, 91);
        assert_eq!(
            installed_games(&root).unwrap(),
            vec![Game {
                appid: 91,
                name: "Game 91".into(),
                install_dir: root.join("steamapps/common/Game 91")
            }]
        );
    }

    #[test]
    fn an_installdir_is_one_folder_name() {
        let root = fresh_dir("one-folder-name");
        write_vdf(&root, "\"libraryfolders\" {}\n");
        fs::create_dir_all(
            root.join("steamapps")
                .join("common")
                .join("Game 93")
                .join("Sub"),
        )
        .unwrap();
        let text = "\"AppState\"\n{\n\t\"appid\"\t\t\"93\"\n\t\"name\"\t\t\"Game 93\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"Game 93/Sub\"\n}\n";
        fs::write(root.join("steamapps").join("appmanifest_93.acf"), text).unwrap();
        add_manifest(&root, 94);
        assert_eq!(
            installed_games(&root).unwrap(),
            vec![Game {
                appid: 94,
                name: "Game 94".into(),
                install_dir: root.join("steamapps/common/Game 94")
            }]
        );
    }

    #[test]
    fn a_legacy_key_must_be_a_library_number() {
        let root = fresh_dir("legacy-key-number");
        let sd = fresh_dir("legacy-key-number-sd");
        let text = format!(
            "\"LibraryFolders\"\n{{\n\t\"\"\t\t\"{0}\"\n\t\"99999999999\"\t\t\"{0}\"\n}}\n",
            sd.display()
        );
        write_vdf(&root, &text);
        add_manifest(&sd, 50);
        assert_eq!(installed_games(&root).unwrap(), vec![]);
    }

    #[test]
    fn only_files_named_appmanifest_are_manifests() {
        let root = fresh_dir("appmanifest-name");
        write_vdf(&root, "\"libraryfolders\" {}\n");
        add_manifest(&root, 72);
        // A complete manifest under another name is not one of Steam's manifests.
        let text = "\"AppState\"\n{\n\t\"appid\"\t\t\"73\"\n\t\"name\"\t\t\"Game 73\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"Game 73\"\n}\n";
        fs::write(root.join("steamapps").join("backup.acf"), text).unwrap();
        assert_eq!(
            installed_games(&root).unwrap(),
            vec![Game {
                appid: 72,
                name: "Game 72".into(),
                install_dir: root.join("steamapps/common/Game 72")
            }]
        );
    }

    #[test]
    fn a_file_at_the_install_path_is_not_an_install() {
        let root = fresh_dir("file-not-install");
        let sd = fresh_dir("file-not-install-sd");
        write_vdf(
            &root,
            &format!(
                "\"libraryfolders\" {{\n\t\"1\"\t\t\"{}\"\n}}\n",
                sd.display()
            ),
        );
        add_manifest(&root, 40);
        add_manifest(&sd, 40);
        fs::create_dir_all(root.join("steamapps").join("common")).unwrap();
        fs::write(
            root.join("steamapps").join("common").join("Game 40"),
            "not a folder",
        )
        .unwrap();
        fs::create_dir_all(sd.join("steamapps").join("common").join("Game 40")).unwrap();
        assert_eq!(
            installed_games(&root).unwrap(),
            vec![Game {
                appid: 40,
                name: "Game 40".into(),
                install_dir: sd.join("steamapps/common/Game 40")
            }]
        );
    }

    #[test]
    fn names_sort_by_unicode_lowercase() {
        let root = fresh_dir("unicode-sort");
        write_vdf(&root, "\"libraryfolders\" {}\n");
        add_named_manifest(&root, 1, "\u{c9}z");
        add_named_manifest(&root, 2, "\u{e9}a");
        assert_eq!(
            installed_games(&root).unwrap(),
            vec![
                Game {
                    appid: 2,
                    name: "\u{e9}a".into(),
                    install_dir: root.join("steamapps/common/\u{e9}a 2")
                },
                Game {
                    appid: 1,
                    name: "\u{c9}z".into(),
                    install_dir: root.join("steamapps/common/\u{c9}z 1")
                },
            ]
        );
    }

    #[test]
    fn a_single_backslash_stays_a_backslash() {
        assert_eq!(
            parse("\"path\" \"C:\\new\\tools\""),
            Some(vec![(
                "path".to_string(),
                Value::Text("C:\\new\\tools".to_string())
            )])
        );
    }

    #[test]
    fn a_comment_ends_at_the_line_end() {
        let pair = || vec![("a".to_string(), Value::Text("b".to_string()))];
        assert_eq!(parse("// note\n\"a\" \"b\"\n"), Some(pair()));
        assert_eq!(parse("// note\r\n\"a\" \"b\"\r\n"), Some(pair()));
    }

    #[test]
    fn a_lone_slash_is_malformed() {
        assert!(parse("\"a\" \"b\" / \"c\" \"d\"").is_none());
    }

    #[test]
    fn an_unterminated_string_is_malformed() {
        assert!(parse("\"a\" \"b").is_none());
    }

    #[test]
    fn a_key_without_a_value_is_malformed() {
        assert!(parse("\"block\" { \"1\" }").is_none());
    }

    #[test]
    fn the_first_of_two_names_wins() {
        let root = fresh_dir("first-name");
        write_vdf(&root, "\"libraryfolders\" {}\n");
        let text = "\"AppState\"\n{\n\t\"appid\"\t\t\"95\"\n\t\"name\"\t\t\"First\"\n\t\"name\"\t\t\"Second\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"Game 95\"\n}\n";
        fs::write(root.join("steamapps").join("appmanifest_95.acf"), text).unwrap();
        assert_eq!(
            installed_games(&root).unwrap(),
            vec![Game {
                appid: 95,
                name: "First".into(),
                install_dir: root.join("steamapps/common/Game 95")
            }]
        );
    }

    #[test]
    fn a_manifest_with_a_bad_appid_is_left_out() {
        let root = fresh_dir("bad-appid");
        write_vdf(&root, "\"libraryfolders\" {}\n");
        let text = "\"AppState\"\n{\n\t\"appid\"\t\t\"abc\"\n\t\"name\"\t\t\"Game 96\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"Game 96\"\n}\n";
        fs::write(root.join("steamapps").join("appmanifest_96.acf"), text).unwrap();
        add_manifest(&root, 61);
        assert_eq!(
            installed_games(&root).unwrap(),
            vec![Game {
                appid: 61,
                name: "Game 61".into(),
                install_dir: root.join("steamapps/common/Game 61")
            }]
        );
    }

    #[test]
    fn a_manifest_without_a_name_is_left_out() {
        let root = fresh_dir("no-name");
        write_vdf(&root, "\"libraryfolders\" {}\n");
        let text = "\"AppState\"\n{\n\t\"appid\"\t\t\"98\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"Game 98\"\n}\n";
        fs::write(root.join("steamapps").join("appmanifest_98.acf"), text).unwrap();
        add_manifest(&root, 97);
        assert_eq!(
            installed_games(&root).unwrap(),
            vec![Game {
                appid: 97,
                name: "Game 97".into(),
                install_dir: root.join("steamapps/common/Game 97")
            }]
        );
    }

    #[test]
    fn an_unreadable_vdf_is_an_error() {
        let root = fresh_dir("unreadable-vdf");
        fs::create_dir_all(root.join("steamapps")).unwrap();
        // Bytes that are not UTF-8: the file exists, so this is not "no libraries".
        fs::write(
            root.join("steamapps").join("libraryfolders.vdf"),
            [0xFFu8, 0xFE],
        )
        .unwrap();
        let err = installed_games(&root).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }
}
