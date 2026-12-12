//! Shipped OS and hardware platform profiles (`systems/*.system`) and host environment matcher
//! (`flat3d-inject doctor`).
//!
//! # Architectural Role
//! Different Linux handhelds and SteamOS releases exhibit known compositor, Mesa/RADV, or display
//! connector quirks (for example AMD Strix Halo APU characteristics on SteamOS `gamescope` vs KDE
//! `plasma`). Rather than hardcoding hardware quirks in Rust, the repository ships declarative
//! `systems/<id>.system` files (installed to `~/.local/share/flat3d/systems/` and optionally
//! shadowed by `$FLAT3D_SRC_DIR/systems/`).
//!
//! During `flat3d-inject doctor` (and Desktop Mode's **Setup** health screen):
//! 1. [`detect`] reads `/etc/os-release` (or `$FLAT3D_OS_RELEASE` in tests) for `ID` and
//!    `VERSION_ID` and probes the GPU renderer name via [`crate::exec::CommandRunner`] (`lspci`,
//!    `glxinfo`, or `vulkaninfo`).
//! 2. [`find_system`] loads and validates `*.system` files across [`crate::paths::EnginePaths::system_dirs`]
//!    and returns the first profile for which [`matches()`] succeeds.
//! 3. `doctor` appends advisory [`crate::api::DoctorCheck`] lines (`ok: true`) naming the matched
//!    platform and each [`KnownProblem`]—so open driver/OS caveats inform the user with workarounds
//!    without turning a properly configured machine's health report red (`ok: false`).
//!
//! # On-Disk `.system` Grammar
//! Uses the same `key: value` line syntax as `.recipe` files (`#` comments, optional surrounding
//! `"..."` quotes):
//! - Required single-valued keys: `name`, `match-os`, `desktop-session`, `game-session`,
//!   `steam-install`.
//! - Optional match keys: `match-version` (`>=3.0`, `3.0..3.7`, etc.) and `match-gpu` (`|`-separated
//!   GPU family substrings such as `Strix Halo | Radeon 8060S`).
//! - Repeatable `tool:` lines naming expected host utilities.
//! - Repeatable `known-problem: <id>` blocks followed by `problem-summary:`,
//!   `problem-workaround:`, and `problem-status:` (`open` or `worked-around`).

use crate::exec::CommandRunner;
use crate::fsx;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// File extension (`"system"`) identifying platform profile files inside `systems/`.
pub const EXTENSION: &str = "system";

/// Default host OS identification file (`"/etc/os-release"`) read when `$FLAT3D_OS_RELEASE` is not
/// set in the environment.
pub const OS_RELEASE: &str = "/etc/os-release";

/// Exhaustive allowlist of `problem-status` values inside a `known-problem` block.
pub const PROBLEM_STATUSES: [&str; 2] = ["open", "worked-around"];

/// Recognized top-level keys (excluding `known-problem` and [`PROBLEM_KEYS`]) permitted in a
/// `.system` file; all except `"tool"` may appear at most once.
pub const KEYS: [&str; 8] = [
    "name",
    "match-os",
    "match-version",
    "match-gpu",
    "desktop-session",
    "game-session",
    "steam-install",
    "tool",
];

/// Mandatory sub-keys required inside every `known-problem: <id>` block.
pub const PROBLEM_KEYS: [&str; 3] = ["problem-summary", "problem-workaround", "problem-status"];

/// Advisory OS/driver/compositor issue documented inside a [`SystemProfile`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownProblem {
    /// Kebab-case identifier (`[a-z0-9-]+`) used to form `doctor` check names
    /// (`"known-problem:<id>"`).
    pub id: String,
    /// Concise plain-language description of the symptom (`problem-summary:`).
    pub summary: String,
    /// Actionable mitigation or `"none yet"` when awaiting an upstream fix (`problem-workaround:`).
    pub workaround: String,
    /// Lifecycle state from [`PROBLEM_STATUSES`] (`"open"` or `"worked-around"`).
    pub status: String,
}

impl KnownProblem {
    /// Returns `true` when `self.status == "open"` (not yet mitigated by an automatic workaround).
    pub fn is_open(&self) -> bool {
        self.status == "open"
    }
}

/// Validated platform profile loaded from a `systems/<id>.system` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemProfile {
    /// Kebab-case profile identifier derived from the `<id>.system` file stem by [`load_systems`]
    /// (empty prior to directory loading in standalone [`parse_system`] calls).
    pub id: String,
    /// Human-readable platform display name (`name:`, e.g. `"SteamOS on Strix Halo"`).
    pub name: String,
    /// Expected `/etc/os-release` `ID` matched case-insensitively (`match-os:`, e.g. `"steamos"`).
    pub os_id: String,
    /// Optional OS version constraint (`match-version:`, e.g. `">=3.5"` or `"3.0..3.7"`).
    pub version_range: Option<String>,
    /// Optional `|`-separated GPU family substrings (`match-gpu:`); when non-empty, at least one
    /// normalized substring must appear in the host's detected GPU name.
    pub gpu_families: Vec<String>,
    /// Expected Desktop Mode compositor/session (`desktop-session:`, e.g. `"plasma"`).
    pub desktop_session: String,
    /// Expected Game Mode compositor/session (`game-session:`, e.g. `"gamescope"`).
    pub game_session: String,
    /// Expected Steam packaging layout (`steam-install:`, e.g. `"preinstalled"`).
    pub steam_install: String,
    /// Ordered list of host tools declared via `tool:` lines.
    pub tools: Vec<String>,
    /// Ordered list of advisory `known-problem` blocks declared in the profile.
    pub problems: Vec<KnownProblem>,
}

/// Host OS and GPU identity facts gathered by [`detect`] (or constructed directly as test fixtures)
/// and evaluated purely by [`matches()`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemFacts {
    /// Lowercased `ID` from `/etc/os-release` (empty string when `os-release` is missing or lacks
    /// `ID=`).
    pub os_id: String,
    /// Optional `VERSION_ID` from `/etc/os-release`.
    pub os_version: Option<String>,
    /// Optional GPU model string reported by `lspci -nn`, `glxinfo -B`, or `vulkaninfo --summary`.
    pub gpu: Option<String>,
}

/// Structured syntax, schema, filename, or I/O error raised when parsing or loading `.system`
/// files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemError {
    /// Non-empty, non-comment line missing a `:` separator (`line` is 1-based).
    BadLine { line: usize, text: String },
    /// Single-valued key repeated within the profile or within the same `known-problem` block.
    DuplicateKey { key: String, line: usize },
    /// Key not in [`KEYS`], `"known-problem"`, or [`PROBLEM_KEYS`].
    UnknownKey { key: String, line: usize },
    /// Required top-level key omitted from the profile.
    MissingKey(String),
    /// A `known-problem` block ended without specifying a non-empty `problem-summary`,
    /// `problem-workaround`, or `problem-status`.
    MissingProblemField { id: String, key: String },
    /// Two `known-problem` blocks in the same profile shared the same `id`.
    DuplicateProblem(String),
    /// Key carried an empty or syntactically invalid value (such as a malformed `match-version` or
    /// orphaned `problem-*` line outside any `known-problem` block).
    BadValue { key: String, value: String },
    /// Filename did not match `<kebab-id>.system`.
    BadFileName(String),
    /// Directory or file read error naming the offending path.
    Io { path: String, message: String },
    /// Per-file [`SystemError`] annotated with the `.system` basename (`file`).
    InFile {
        file: String,
        error: Box<SystemError>,
    },
}

impl std::fmt::Display for SystemError {
    /// Formats human-readable diagnostics for `doctor` checks and repository lint tests.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SystemError::BadLine { line, text } => {
                write!(f, "line {line}: not `key: value`: {text}")
            }
            SystemError::DuplicateKey { key, line } => {
                write!(f, "line {line}: duplicate key `{key}`")
            }
            SystemError::UnknownKey { key, line } => write!(f, "line {line}: unknown key `{key}`"),
            SystemError::MissingKey(key) => write!(f, "missing key `{key}`"),
            SystemError::MissingProblemField { id, key } => {
                write!(f, "known problem `{id}`: missing `{key}`")
            }
            SystemError::DuplicateProblem(id) => write!(f, "known problem `{id}` given twice"),
            SystemError::BadValue { key, value } => write!(f, "bad value for `{key}`: `{value}`"),
            SystemError::BadFileName(name) => write!(f, "bad file name: {name}"),
            SystemError::Io { path, message } => write!(f, "{path}: {message}"),
            SystemError::InFile { file, error } => write!(f, "{file}: {error}"),
        }
    }
}

impl std::error::Error for SystemError {}

/// Trims surrounding whitespace and strips at most one outer pair of ASCII double quotes `"..."`
/// (shared across `.system` values and `/etc/os-release` `KEY="VALUE"` assignments).
fn unquote(value: &str) -> &str {
    let value = value.trim();
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        &value[1..value.len() - 1]
    } else {
        value
    }
}

/// Checks whether `text` is a valid kebab-case identifier (non-empty `[a-z0-9-]+`), used for
/// `<id>.system` file stems and `known-problem: <id>` slugs.
fn is_id(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Removes and returns a mandatory key from `values`, mapping absence to
/// [`SystemError::MissingKey`].
fn take(values: &mut BTreeMap<String, String>, key: &str) -> Result<String, SystemError> {
    values
        .remove(key)
        .ok_or_else(|| SystemError::MissingKey(key.to_string()))
}

/// Validates an `/etc/os-release` `ID` token (`[a-z0-9_.-]+`, per the freedesktop `os-release(5)`
/// specification).
fn is_os_id(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.')
        })
}

/// Parses a `.system` file's `key: value` lines and stateful `known-problem` blocks into a
/// [`SystemProfile`].
///
/// Structural rules (unknown keys, duplicate single-valued keys, orphaned `problem-*` lines outside
/// a `known-problem` block, duplicate problem IDs, and missing problem fields) are enforced during
/// parsing; call [`check_system`] next to validate value domains (`match-os`, `match-version`,
/// `problem-status`, non-empty strings).
pub fn parse_system(text: &str) -> Result<SystemProfile, SystemError> {
    let mut values: BTreeMap<String, String> = BTreeMap::new();
    let mut tools: Vec<String> = Vec::new();
    let mut problems: Vec<KnownProblem> = Vec::new();
    let mut current: Option<KnownProblem> = None;

    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((raw_key, raw_value)) = trimmed.split_once(':') else {
            return Err(SystemError::BadLine {
                line,
                text: trimmed.to_string(),
            });
        };
        let key = raw_key.trim();
        let value = unquote(raw_value).to_string();
        match key {
            "known-problem" => {
                if let Some(problem) = current.take() {
                    problems.push(problem);
                }
                if !is_id(&value) {
                    return Err(SystemError::BadValue {
                        key: "known-problem".to_string(),
                        value,
                    });
                }
                if problems.iter().any(|problem| problem.id == value) {
                    return Err(SystemError::DuplicateProblem(value));
                }
                current = Some(KnownProblem {
                    id: value,
                    summary: String::new(),
                    workaround: String::new(),
                    status: String::new(),
                });
            }
            "problem-summary" | "problem-workaround" | "problem-status" => {
                let Some(problem) = current.as_mut() else {
                    return Err(SystemError::BadValue {
                        key: key.to_string(),
                        value: "(not inside a known-problem block)".to_string(),
                    });
                };
                let slot = match key {
                    "problem-summary" => &mut problem.summary,
                    "problem-workaround" => &mut problem.workaround,
                    _ => &mut problem.status,
                };
                if !slot.is_empty() {
                    return Err(SystemError::DuplicateKey {
                        key: key.to_string(),
                        line,
                    });
                }
                *slot = value;
            }
            "tool" => tools.push(value),
            _ if KEYS.contains(&key) => {
                if values.insert(key.to_string(), value).is_some() {
                    return Err(SystemError::DuplicateKey {
                        key: key.to_string(),
                        line,
                    });
                }
            }
            _ => {
                return Err(SystemError::UnknownKey {
                    key: key.to_string(),
                    line,
                });
            }
        }
    }
    if let Some(problem) = current.take() {
        problems.push(problem);
    }

    let profile = SystemProfile {
        id: String::new(),
        name: take(&mut values, "name")?,
        os_id: take(&mut values, "match-os")?,
        version_range: values.remove("match-version").filter(|v| !v.is_empty()),
        gpu_families: values
            .remove("match-gpu")
            .map(|text| {
                text.split('|')
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        desktop_session: take(&mut values, "desktop-session")?,
        game_session: take(&mut values, "game-session")?,
        steam_install: take(&mut values, "steam-install")?,
        tools,
        problems,
    };
    for problem in &profile.problems {
        for (key, value) in [
            ("problem-summary", &problem.summary),
            ("problem-workaround", &problem.workaround),
            ("problem-status", &problem.status),
        ] {
            if value.trim().is_empty() {
                return Err(SystemError::MissingProblemField {
                    id: problem.id.clone(),
                    key: key.to_string(),
                });
            }
        }
    }
    Ok(profile)
}

/// Validates domain constraints on a parsed [`SystemProfile`] (non-empty strings, `os-release` ID
/// syntax, `match-version` range grammar, unique `known-problem` IDs, and allowed
/// [`PROBLEM_STATUSES`]).
pub fn check_system(profile: &SystemProfile) -> Result<(), SystemError> {
    let bad = |key: &str, value: &str| SystemError::BadValue {
        key: key.to_string(),
        value: value.to_string(),
    };
    for (key, value) in [
        ("name", &profile.name),
        ("desktop-session", &profile.desktop_session),
        ("game-session", &profile.game_session),
        ("steam-install", &profile.steam_install),
    ] {
        if value.trim().is_empty() {
            return Err(bad(key, value));
        }
    }
    if !is_os_id(&profile.os_id) {
        return Err(bad("match-os", &profile.os_id));
    }
    if let Some(range) = &profile.version_range {
        if !valid_version_range(range) {
            return Err(bad("match-version", range));
        }
    }
    for family in &profile.gpu_families {
        if family.trim().is_empty() {
            return Err(bad("match-gpu", family));
        }
    }
    for tool in &profile.tools {
        if tool.trim().is_empty() {
            return Err(bad("tool", tool));
        }
    }
    let mut seen: Vec<&str> = Vec::new();
    for problem in &profile.problems {
        if seen.contains(&problem.id.as_str()) {
            return Err(SystemError::DuplicateProblem(problem.id.clone()));
        }
        seen.push(&problem.id);
        if !PROBLEM_STATUSES.contains(&problem.status.as_str()) {
            return Err(bad("problem-status", &problem.status));
        }
    }
    Ok(())
}

/// Loads, parses, and validates every `<id>.system` file in `folder`, returning profiles keyed in
/// sorted `BTreeMap` order by `<id>`.
///
/// Non-`.system` files (such as `systems/README.md`) are ignored; per-file syntax or validation
/// errors are wrapped in [`SystemError::InFile`] naming the offending filename.
pub fn load_systems(folder: &Path) -> Result<BTreeMap<String, SystemProfile>, SystemError> {
    let entries = std::fs::read_dir(folder).map_err(|e| SystemError::Io {
        path: folder.display().to_string(),
        message: e.to_string(),
    })?;
    let mut names: Vec<String> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| SystemError::Io {
            path: folder.display().to_string(),
            message: e.to_string(),
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".system") {
            names.push(name);
        }
    }
    names.sort();
    let mut profiles = BTreeMap::new();
    for name in names {
        let stem = name
            .strip_suffix(".system")
            .ok_or_else(|| SystemError::BadFileName(name.clone()))?;
        if !is_id(stem) {
            return Err(SystemError::BadFileName(name));
        }
        let path = folder.join(&name);
        let text = std::fs::read_to_string(&path).map_err(|e| SystemError::Io {
            path: path.display().to_string(),
            message: e.to_string(),
        })?;
        let in_file = |error: SystemError| SystemError::InFile {
            file: name.clone(),
            error: Box::new(error),
        };
        let mut profile = parse_system(&text).map_err(in_file)?;
        check_system(&profile).map_err(in_file)?;
        profile.id = stem.to_string();
        profiles.insert(stem.to_string(), profile);
    }
    Ok(profiles)
}

/// Searches `dirs` in priority order (`$FLAT3D_SRC_DIR/systems`, then `~/.local/share/flat3d/systems`)
/// and returns the first [`SystemProfile`] matching `facts`, or `Ok(None)` on unrecognised hardware.
///
/// Non-existent directories are skipped cleanly (`!dir.exists()`), whereas malformed `.system`
/// files inside an existing directory return `Err` immediately so broken shipped profiles are
/// caught by `doctor` and CI.
pub fn find_system(
    dirs: &[PathBuf],
    facts: &SystemFacts,
) -> Result<Option<SystemProfile>, SystemError> {
    for dir in dirs {
        let profiles = match load_systems(dir) {
            Ok(profiles) => profiles,
            Err(SystemError::Io { .. }) if !dir.exists() => continue,
            Err(error) => return Err(error),
        };
        for profile in profiles.into_values() {
            if matches(&profile, facts) {
                return Ok(Some(profile));
            }
        }
    }
    Ok(None)
}

/// Pure predicate testing whether `facts` satisfy `profile`'s `match-os`, optional `match-version`,
/// and optional `match-gpu` rules.
///
/// - Requires a non-empty `facts.os_id` matching `profile.os_id` case-insensitively.
/// - If `profile.version_range` is `Some`, requires `facts.os_version` to be present and satisfy
///   [`version_in_range`].
/// - If `profile.gpu_families` is non-empty, requires `facts.gpu` to be present and contain at
///   least one family name after punctuation/case normalization (`normalise_gpu`).
pub fn matches(profile: &SystemProfile, facts: &SystemFacts) -> bool {
    if facts.os_id.trim().is_empty() {
        return false;
    }
    if !profile.os_id.eq_ignore_ascii_case(facts.os_id.trim()) {
        return false;
    }
    if let Some(range) = &profile.version_range {
        let Some(version) = &facts.os_version else {
            return false;
        };
        if !version_in_range(version, range) {
            return false;
        }
    }
    if !profile.gpu_families.is_empty() {
        let Some(gpu) = &facts.gpu else {
            return false;
        };
        let gpu = normalise_gpu(gpu);
        if !profile
            .gpu_families
            .iter()
            .any(|family| gpu.contains(&normalise_gpu(family)))
        {
            return false;
        }
    }
    true
}

/// Lowercases `text`, replaces `_`, `-`, and `/` separators with spaces, and collapses runs of
/// whitespace so `"Radeon-8060S"` and `"Radeon 8050S/8060S"` normalize consistently for substring
/// matching.
fn normalise_gpu(text: &str) -> String {
    text.to_ascii_lowercase()
        .replace(['_', '-', '/'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Evaluates whether dotted numeric `version` satisfies `range`.
///
/// # Supported Range Forms & Prefix-Truncation Semantics
/// - Inclusive double-dot intervals: `a..b`, `a..`, or `..b`.
/// - Comparison operators: `>=x`, `<=x`, `>x`, `<x`, `=x`, or bare `x` (treated as `=x`).
/// - Upper bounds (`..b`, `<=x`, and `=x`) compare via `cmp_truncated` to the granularity of the
///   bound so patch releases like `"3.7.13"` still count as inside `"3.0..3.7"` or `"=3.7"`.
pub fn version_in_range(version: &str, range: &str) -> bool {
    let Some(current) = parse_version(version) else {
        return false;
    };
    let range = range.trim();
    if let Some((lower, upper)) = range.split_once("..") {
        let above = lower.trim().is_empty()
            || parse_version(lower.trim())
                .is_some_and(|value| cmp_versions(&current, &value) != Ordering::Less);
        let below = upper.trim().is_empty()
            || parse_version(upper.trim())
                .is_some_and(|value| cmp_truncated(&current, &value) != Ordering::Greater);
        return above && below;
    }
    let (operator, rest) = [
        (">=", true),
        ("<=", true),
        (">", false),
        ("<", false),
        ("=", false),
    ]
    .into_iter()
    .find_map(|(operator, longest)| {
        range
            .strip_prefix(operator)
            .filter(|rest| !longest || !rest.is_empty())
            .map(|rest| (operator, rest))
    })
    .unwrap_or(("=", range));
    let Some(target) = parse_version(rest.trim()) else {
        return false;
    };
    let order = cmp_versions(&current, &target);
    let bounded = cmp_truncated(&current, &target);
    match operator {
        ">=" => order != Ordering::Less,
        ">" => order == Ordering::Greater,
        "<=" => bounded != Ordering::Greater,
        "<" => order == Ordering::Less,
        _ => bounded == Ordering::Equal,
    }
}

/// Checks whether `range` is a syntactically valid `match-version` expression accepted by
/// [`version_in_range`] (rejecting bare `".."` with both bounds empty or non-numeric targets).
pub fn valid_version_range(range: &str) -> bool {
    let range = range.trim();
    if let Some((lower, upper)) = range.split_once("..") {
        return (!lower.trim().is_empty() || !upper.trim().is_empty())
            && (lower.trim().is_empty() || parse_version(lower.trim()).is_some())
            && (upper.trim().is_empty() || parse_version(upper.trim()).is_some());
    }
    for operator in [">=", "<=", ">", "<", "="] {
        if let Some(rest) = range.strip_prefix(operator) {
            return parse_version(rest.trim()).is_some();
        }
    }
    parse_version(range).is_some()
}

/// Parses a dotted version string (such as `"3.6.19"` or `"3.7-rc1"`) into numeric `u32`
/// components, stripping non-digit suffixes on each segment while requiring every dot-separated
/// segment to start with at least one ASCII digit.
fn parse_version(text: &str) -> Option<Vec<u32>> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    for part in text.split('.') {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() {
            return None;
        }
        parts.push(digits.parse().ok()?);
    }
    Some(parts)
}

/// Compares `version` against `bound` using at most `bound.len()` leading components so `"3.7.13"`
/// compares `Ordering::Equal` against `"3.7"` for `=`, `<=`, and inclusive `a..b` upper bounds.
fn cmp_truncated(version: &[u32], bound: &[u32]) -> Ordering {
    let version = &version[..version.len().min(bound.len())];
    cmp_versions(version, bound)
}

/// Lexicographically compares two parsed version vectors, padding shorter vectors with trailing
/// `0` components (`3.7` == `3.7.0`).
fn cmp_versions(left: &[u32], right: &[u32]) -> Ordering {
    let len = left.len().max(right.len());
    for index in 0..len {
        let a = left.get(index).copied().unwrap_or(0);
        let b = right.get(index).copied().unwrap_or(0);
        match a.cmp(&b) {
            Ordering::Equal => continue,
            other => return other,
        }
    }
    Ordering::Equal
}

/// Gathers [`SystemFacts`] from the host by reading `os_release` via [`fsx::read_opt`] and probing
/// GPU identity through `runner`.
///
/// Missing `os_release` files or missing GPU utilities degrade gracefully to empty/`None` fields
/// rather than failing `doctor`.
pub fn detect(os_release: &Path, runner: &mut dyn CommandRunner) -> SystemFacts {
    let text = fsx::read_opt(os_release).ok().flatten();
    let (os_id, os_version) = text.as_deref().map(parse_os_release).unwrap_or_default();
    SystemFacts {
        os_id,
        os_version,
        gpu: detect_gpu(runner),
    }
}

/// Extracts `(lowercased_id, optional_version_id)` from `os-release(5)` text (`ID=...` and
/// `VERSION_ID=...`, stripping optional double quotes and ignoring `#` comments).
pub fn parse_os_release(text: &str) -> (String, Option<String>) {
    let mut id = String::new();
    let mut version = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = unquote(value).to_string();
        match key.trim() {
            "ID" => id = value.to_ascii_lowercase(),
            "VERSION_ID" => version = Some(value),
            _ => {}
        }
    }
    (id, version.filter(|value| !value.is_empty()))
}

/// Probes `lspci -nn`, `glxinfo -B`, and `vulkaninfo --summary` in order via `runner`, returning
/// the first non-empty GPU device name parsed by [`parse_gpu_name`].
///
/// Trying `lspci -nn` first avoids requiring an active X11/Wayland display server when `doctor`
/// runs over SSH, while `glxinfo` and `vulkaninfo` provide fallbacks in containers without `pciutils`.
fn detect_gpu(runner: &mut dyn CommandRunner) -> Option<String> {
    let commands: [&[&str]; 3] = [
        &["lspci", "-nn"],
        &["glxinfo", "-B"],
        &["vulkaninfo", "--summary"],
    ];
    for command in commands {
        let argv: Vec<String> = command.iter().map(|part| (*part).to_string()).collect();
        let output = runner.run(&argv);
        if output.success {
            if let Some(name) = parse_gpu_name(&output.stdout) {
                return Some(name);
            }
        }
    }
    None
}

/// Extracts a GPU marketing/controller name from the stdout of `glxinfo -B` (`Device: ...`),
/// `vulkaninfo --summary` (`deviceName = ...`), or `lspci -nn` (`VGA compatible controller` /
/// `3D controller` lines).
pub fn parse_gpu_name(text: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Device:") {
            let rest = rest.trim();
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
        }
        if let Some(index) = line.find("deviceName") {
            if let Some((_, value)) = line[index..].split_once('=') {
                let value = value.trim().trim_matches('"').trim();
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
        let lower = line.to_ascii_lowercase();
        if lower.contains("vga compatible controller") || lower.contains("3d controller") {
            let rest = line.rsplit_once("]: ").map_or(line, |(_, rest)| rest);
            let rest = rest.trim();
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a baseline SteamOS Strix Halo [`SystemProfile`] fixture with an optional
    /// `version_range` for unit tests.
    fn profile(match_version: Option<&str>) -> SystemProfile {
        SystemProfile {
            id: "test".into(),
            name: "Test".into(),
            os_id: "steamos".into(),
            version_range: match_version.map(str::to_string),
            gpu_families: vec!["Strix Halo".into()],
            desktop_session: "plasma".into(),
            game_session: "gamescope".into(),
            steam_install: "preinstalled".into(),
            tools: vec!["gamescope".into()],
            problems: Vec::new(),
        }
    }

    #[test]
    fn a_version_range_matches_inclusively() {
        assert!(version_in_range("3.6", ">=3.0"));
        assert!(version_in_range("3.6.19", "3.0..3.7"));
        assert!(version_in_range("3.7", "3.0..3.7"));
        assert!(!version_in_range("3.8", "3.0..3.7"));
        assert!(version_in_range("3.6", "3.0.."));
        assert!(!valid_version_range("nonsense"));
    }

    #[test]
    fn the_gpu_family_matches_a_detected_name() {
        let facts = SystemFacts {
            os_id: "steamos".into(),
            os_version: Some("3.6".into()),
            gpu: Some("AMD Radeon 8060S Graphics".into()),
        };
        let mut profile = profile(None);
        profile.gpu_families = vec!["Strix Halo".into(), "Radeon 8060S".into()];
        assert!(matches(&profile, &facts));
    }

    #[test]
    fn os_release_and_lspci_fixtures_are_read() {
        assert_eq!(
            parse_os_release("ID=steamos\nVERSION_ID=3.6\n"),
            ("steamos".into(), Some("3.6".into()))
        );
        assert_eq!(
            parse_gpu_name(
                "03:00.0 VGA compatible controller [0300]: Advanced Micro Devices, Inc. [AMD/ATI] Strix Halo [Radeon 8050S/8060S] (rev c1)\n"
            )
            .as_deref(),
            Some("Advanced Micro Devices, Inc. [AMD/ATI] Strix Halo [Radeon 8050S/8060S] (rev c1)")
        );
    }
}
