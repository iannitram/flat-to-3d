//! Steam launch-option composition, stripping, and change-journal persistence
//! (`flat3d-run %command%`, `#435`, ruling 75).
//!
//! # Architectural Role & Dual-Face Usage
//! Steam runs a game through Flat-to-3D only when `flat3d-run` (or `~/.local/bin/flat3d-run`)
//! wraps `%command%` in that game's Steam Launch Options:
//! - **Game Mode (`decky/`)**: Decky reads the game's current launch string from Steam, calls
//!   `flat3d-inject launch add --appid <id> --options "<str>" --json` (or `launch remove`), and
//!   passes the returned [`crate::api::LaunchText::options`] to
//!   `SteamClient.Apps.SetAppLaunchOptions`.
//! - **Desktop Mode (`crates/app`) & CLI**: format copy-pasteable or recorded launch-option strings
//!   directly in Rust and record [`crate::undo::JournalEntry::LaunchOptions`] inside the game's
//!   unified change journal at `<data_dir>/undo/<appid>.txt` via [`save_record`].
//! - **Uninstall (`install::execute_uninstall`)**: inspects `<data_dir>/undo/<appid>.txt` journals
//!   and calls [`crate::steam::remove_recorded_wrapper`] with [`LaunchRecord`] to splice
//!   `flat3d-run` cleanly out of every Steam user's `localconfig.vdf` without disturbing edits the
//!   user made after enabling 3D.
//!
//! # Wrapper Placement Grammar
//! Steam executes launch options starting with `%command%` by inserting the game executable in
//! place of `%command%`. Leading `KEY=VALUE` environment assignments *must* stay ahead of the
//! outermost wrapper executable so POSIX shells apply them to the command environment rather than
//! treating `flat3d-run` as the command and `KEY=VALUE` as an argument to `flat3d-run`:
//! - `""` -> `"flat3d-run %command%"`
//! - `"-skipintro"` -> `"flat3d-run %command% -skipintro"`
//! - `"MANGOHUD=1 gamemoderun %command% -dx12"` ->
//!   `"MANGOHUD=1 flat3d-run gamemoderun %command% -dx12"`

/// Canonical executable basename of the Steam launch wrapper (`"flat3d-run"`).
pub const WRAPPER: &str = "flat3d-run";

/// In-memory view of a game's wrapped Steam launch options passed to
/// [`crate::steam::remove_recorded_wrapper`] during `uninstall`.
///
/// Capturing both `before` (the exact pre-wrap string) and `applied` (the exact string we returned)
/// allows [`crate::steam::remove_recorded_wrapper`] during `uninstall` to tell whether the user
/// subsequently edited their launch options in Steam:
/// - If `localconfig.vdf` still equals `applied`, `before` can be restored verbatim.
/// - If the user added new flags after `applied`, only our `flat3d-run` token (and synthetic
///   `%command%` if `before` had none) is spliced out, preserving the user's later edits.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LaunchRecord {
    /// Schema version of this record (defaults to [`LAUNCH_RECORD_VERSION`] when absent).
    #[serde(default = "default_launch_record_version")]
    pub version: u32,
    /// Original launch-options string before `flat3d-run` was added.
    pub before: String,
    /// Transformed launch-options string produced when `flat3d-run` was added.
    pub applied: String,
}

/// Current schema version (`1`) populated on [`LaunchRecord`].
pub const LAUNCH_RECORD_VERSION: u32 = 1;

/// Serde default hook supplying [`LAUNCH_RECORD_VERSION`] for records lacking an explicit
/// `"version"` field.
fn default_launch_record_version() -> u32 {
    LAUNCH_RECORD_VERSION
}

/// Return the unified change-journal path `<data_dir>/undo/<appid>.txt` where `appid`'s launch
/// options and route mutations are persisted together.
pub fn record_path(data_dir: &std::path::Path, appid: u32) -> std::path::PathBuf {
    crate::undo::record_path(data_dir, appid)
}

/// Load or create `appid`'s [`crate::undo::Journal`] at `<data_dir>/undo/<appid>.txt`, update its
/// [`crate::undo::JournalEntry::LaunchOptions`] to `(before, applied)` while preserving any staged
/// route entries, and save the journal atomically.
pub fn save_record(
    data_dir: &std::path::Path,
    appid: u32,
    before: &str,
    applied: &str,
) -> Result<(), crate::api::ApiError> {
    let key = crate::recipes::StoreKey::Steam(appid);
    let path = crate::undo::record_path_keyed(data_dir, &key);
    let mut journal = if path.exists() {
        crate::undo::read_journal_keyed(data_dir, &key)?
    } else {
        crate::undo::Journal::steam(appid)
    };
    journal.set_launch_options(before, applied);
    crate::undo::write_journal(data_dir, &journal).map(|_| ())
}

/// Read `appid`'s recorded [`LaunchRecord`] out of `<data_dir>/undo/<appid>.txt`, returning
/// `Ok(None)` when no journal exists or when the journal carries no `LaunchOptions` entry.
pub fn read_record(data_dir: &std::path::Path, appid: u32) -> Result<Option<LaunchRecord>, String> {
    let key = crate::recipes::StoreKey::Steam(appid);
    let path = crate::undo::record_path_keyed(data_dir, &key);
    let Some(text) = crate::fsx::read_opt(&path).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let journal = crate::undo::Journal::from_text(&text)?;
    if journal.key != key {
        return Err(format!(
            "change journal is for {}, not steam:{appid}",
            journal.key
        ));
    }
    Ok(journal
        .launch_options()
        .map(|(before, applied)| LaunchRecord {
            version: LAUNCH_RECORD_VERSION,
            before: before.to_string(),
            applied: applied.to_string(),
        }))
}

/// Steam's substitution token representing the game executable and default arguments.
const COMMAND: &str = "%command%";

/// Splits `options` into shell-like tokens on whitespace outside double quotes, with a fallback for
/// inline subshell `%command%` patterns.
///
/// # Edge-Case Rationale
/// - Quoted assignments like `PROTON_LOG_DIR="/tmp/my logs" %command%` stay intact as single tokens
///   so `flat3d-run` is never wedged inside a quoted string and interior spaces are preserved.
/// - However, if `%command%` appears *only* inside double quotes (for example
///   `sh -c "exec %command% -foo"`), `quote_split` hides `%command%` inside the quoted argument;
///   falling back to `split_whitespace()` keeps `%command%` visible as a standalone token rather
///   than prepending a second `%command%`.
fn words(options: &str) -> Vec<&str> {
    let quoted_split = quote_split(options);
    if !quoted_split.contains(&COMMAND) && options.contains(COMMAND) {
        return options.split_whitespace().collect();
    }
    quoted_split
}

/// Splits `options` on unquoted Unicode whitespace while honoring `\"` escapes inside double
/// quotes.
///
/// If `options` contains an unclosed `"` at end-of-string (malformed user input), falls back to
/// `options.split_whitespace()` so an unmatched quote cannot swallow `%command%`.
fn quote_split(options: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = None;
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (i, c) in options.char_indices() {
        // Inside double quotes a backslash escapes the next character; inside single quotes
        // backslashes and double quotes are literal.
        if escaped {
            escaped = false;
        } else if c == '\\' && in_double {
            escaped = true;
        } else if c == '"' && !in_single {
            in_double = !in_double;
        } else if c == '\'' && !in_double {
            in_single = !in_single;
        }
        if c.is_whitespace() && !in_double && !in_single {
            if let Some(from) = start.take() {
                out.push(&options[from..i]);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if in_double || in_single {
        // An unclosed quote is broken input: split it as before rather than let it hide the command.
        return options.split_whitespace().collect();
    }
    if let Some(from) = start {
        out.push(&options[from..]);
    }
    out
}

/// Finds the insertion index for `flat3d-run` ahead of `%command%` (at `command`), starting after
/// the last unquoted command separator (`;`, `&&`, `||`, `|`) and skipping leading `KEY=VALUE`
/// (and `env KEY=VALUE`) tokens of `%command%`'s simple command.
fn wrapper_insert_index(words: &[&str], command: usize) -> usize {
    let seg_start = words[..command]
        .iter()
        .rposition(|w| matches!(*w, ";" | "&&" | "||" | "|") || w.ends_with(';'))
        .map_or(0, |idx| idx + 1);
    let mut pos = seg_start;
    while pos < command {
        if is_env_word(words[pos]) {
            pos += 1;
        } else if words[pos] == "env" && pos + 1 < command && is_env_word(words[pos + 1]) {
            pos += 1;
            while pos < command && is_env_word(words[pos]) {
                pos += 1;
            }
        } else {
            break;
        }
    }
    pos
}

/// Returns `true` if `word` is either bare `"flat3d-run"` or a slash-delimited path ending in
/// `"/flat3d-run"` (such as `"~/.local/bin/flat3d-run"`).
fn is_wrapper(word: &str) -> bool {
    word.rsplit('/').next() == Some(WRAPPER)
}

/// Returns `true` if `word` has POSIX shell environment-assignment syntax (`NAME=value`, where
/// `NAME` matches `[A-Za-z_][A-Za-z0-9_]*`).
///
/// Used by [`add_wrapper`] and [`add_wrapper_at`] to insert `flat3d-run` *after* leading env vars
/// (`DXVK_HUD=1 MANGOHUD=1 flat3d-run %command%`) rather than before them.
fn is_env_word(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Finds the index of the first standalone `"%command%"` token in `words`, if present.
fn command_index(words: &[&str]) -> Option<usize> {
    words.iter().position(|w| *w == COMMAND)
}

/// Returns `true` if `options` already invokes `flat3d-run` (by bare name or path) *before*
/// `%command%` (or anywhere in `options` if `%command%` is absent).
///
/// Tokens appearing *after* `%command%` are passed as arguments to the game executable itself, so
/// an occurrence of `"flat3d-run"` after `%command%` does not count as wrapping the launch.
pub fn has_wrapper(options: &str) -> bool {
    let words = words(options);
    let end = command_index(&words).unwrap_or(words.len());
    words[..end].iter().any(|w| is_wrapper(w))
}

/// Idempotently inserts bare [`WRAPPER`] (`"flat3d-run"`) into a Steam launch-options string.
///
/// - If [`has_wrapper`] is already `true`, returns `options` unchanged.
/// - If `options` contains no `%command%` (for example `""` or `"-windowed"`), prepends
///   `"flat3d-run %command%"` ahead of all existing game arguments.
/// - Otherwise inserts `"flat3d-run"` right after any leading `KEY=VALUE` assignments and ahead of
///   other wrappers (`gamemoderun`, `mangohud`) or `%command%`.
pub fn add_wrapper(options: &str) -> String {
    if has_wrapper(options) {
        return options.to_string();
    }
    let mut words = words(options);
    let Some(command) = command_index(&words) else {
        let mut out = vec![WRAPPER, COMMAND];
        out.append(&mut words);
        return out.join(" ");
    };
    let at = wrapper_insert_index(&words, command);
    words.insert(at, WRAPPER);
    words.join(" ")
}

/// Inserts or upgrades the wrapper path in `options` to `wrapper_abs` (typically
/// `<HOME>/.local/bin/flat3d-run` so Steam finds `flat3d-run` even when `~/.local/bin` is absent
/// from Steam's default `PATH`).
///
/// # Shell-Injection Guard & Upgrade Semantics
/// - Validates that `wrapper_abs` ends with `/flat3d-run` (or is `"flat3d-run"`), contains no
///   whitespace, backslashes, quotes, or shell metacharacters (`$`, `;`, `|`, `&`, backticks,
///   globs, etc.), and uses `~` at most as a leading `"~/"`. If `wrapper_abs` violates any safety
///   rule (for example a `$HOME` containing spaces), safely falls back to bare [`add_wrapper`] so
///   unquoted shell expansion can never split or inject tokens into Steam's `/bin/sh -c` launch.
/// - If `options` already contains one or more `flat3d-run` wrapper tokens before `%command%`,
///   replaces the first one in place with `wrapper_abs` and deduplicates any redundant wrapper
///   tokens before `%command%`.
pub fn add_wrapper_at(options: &str, wrapper_abs: &str) -> String {
    let tildes = wrapper_abs.matches('~').count();
    let tilde_ok = tildes == 0 || (tildes == 1 && wrapper_abs.starts_with("~/"));
    if wrapper_abs.chars().any(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '"' | '&'
                    | '\''
                    | '$'
                    | ';'
                    | '`'
                    | '('
                    | ')'
                    | '|'
                    | '<'
                    | '>'
                    | '*'
                    | '?'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '!'
                    | '#'
                    | '\\'
            )
    }) || !tilde_ok
        || wrapper_abs.rsplit('/').next() != Some(WRAPPER)
    {
        return add_wrapper(options);
    }
    let mut words = words(options);
    if has_wrapper(options) {
        let end = command_index(&words).unwrap_or(words.len());
        if let Some(first) = words[..end].iter().position(|word| is_wrapper(word)) {
            words[first] = wrapper_abs;
            return words
                .into_iter()
                .enumerate()
                .filter_map(|(index, word)| {
                    if index >= end || index == first {
                        Some(word)
                    } else if is_wrapper(word) {
                        None
                    } else {
                        Some(word)
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
        }
    }
    let Some(command) = command_index(&words) else {
        let mut out = vec![wrapper_abs, COMMAND];
        out.append(&mut words);
        return out.join(" ");
    };
    let at = wrapper_insert_index(&words, command);
    words.insert(at, wrapper_abs);
    words.join(" ")
}

/// Strips all `flat3d-run` wrapper tokens appearing before `%command%` while keeping other user
/// wrappers, environment variables, and game arguments intact.
///
/// - If [`has_wrapper`] is `false`, returns `options` verbatim (preserving original whitespace).
/// - If removing `flat3d-run` leaves `%command%` alone (`["%command%"]`), returns `""`.
/// - If removing `flat3d-run` leaves `%command%` at position `0` followed only by game flags
///   (`["%command%", "-dx12"]`), drops the now-redundant leading `%command%` to restore clean
///   flag-only options (`"-dx12"`).
pub fn remove_wrapper(options: &str) -> String {
    if !has_wrapper(options) {
        return options.to_string();
    }
    let words = words(options);
    let end = command_index(&words).unwrap_or(words.len());
    let kept: Vec<&str> = words
        .iter()
        .enumerate()
        .filter(|(i, w)| !(*i < end && is_wrapper(w)))
        .map(|(_, w)| *w)
        .collect();
    if kept.len() == 1 && kept[0] == COMMAND {
        return String::new();
    }
    if kept.len() > 1 && kept[0] == COMMAND {
        return kept[1..].join(" ");
    }
    kept.join(" ")
}
