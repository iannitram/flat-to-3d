//! Store-keyed stereo `.recipe` parser, value validator, unified recipe finder, and route-settings
//! loader.
//!
//! # Architectural Role
//! Each supported or evaluated game is described by a flat, human-auditable `key: value` data file
//! shipped under `recipes/` (installed to `~/.local/share/flat3d/recipes/` and optionally shadowed
//! by `$FLAT3D_SRC_DIR/recipes/`). Both user faces and the launch pipeline rely on this module:
//! - **Catalog & UI faces**: [`crate::catalog::catalog`] resolves and parses matched `.recipe`
//!   files via [`find_recipe`] so Desktop Mode (`crates/app`) and Game Mode (`decky/` via `list`,
//!   `rows`, and `collection`) display verified status badges, graphics APIs, anti-cheat safety,
//!   and `"3D Ready"` eligibility.
//! - **Launch wrapper (`flat3d-run`) & route handlers (`injectors/`)**: read both core [`Recipe`]
//!   metadata (selecting the route strictly by the exact optional `route:` id, `#433` / ruling 74)
//!   and per-route key/value tuning ([`route_settings`] / [`check_route_settings`]) delegated
//!   through [`crate::injectors::RouteHandler`].
//!
//! # On-Disk `.recipe` File Grammar & Filename Conventions
//! - **Filenames**:
//!   - Steam titles: `<appid>-<slug>.recipe` (for example `2651280-spider-man-2.recipe`), or an
//!     exact `<appid>.recipe` override when searched via [`find_recipe`].
//!   - Other stores: `<store>-<slug>.recipe` (for example `epic-alan-wake-2.recipe`), which **must**
//!     also include an explicit `store-key: <store>:<id>` line inside the file.
//! - **Syntax**: UTF-8 lines; blank lines and `#` comment lines are ignored; every active line has
//!   the shape `key: value` (split on the *first* `:` so URLs like `https://...` in `stereo-mod`
//!   survive intact). Optional outer double quotes `"..."` around values are stripped once.
//! - **Required core keys ([`KEYS`])**: `name`, `stereo-status`, `stereo-route` (descriptive text
//!   only; never read to select a route), `stereo-engine`, `stereo-api`, `stereo-mod`,
//!   `stereo-free`, `stereo-safe`, and `stereo-checked` (`YYYY-MM-DD`).
//! - **Optional exact route key (`route`)**: names the registered [`crate::injectors::RouteHandler`]
//!   id (`uevr`, `geo11`, `aw2`, etc.); absent (`route_id: None`) when a game has no built route
//!   yet, and validated at load time by [`check_recipe`].
//! - **Optional route-specific keys**: extracted by [`route_settings`] (with plain `exe:`
//!   normalized to [`EPIC_EXE_KEY`]) and validated against each route's
//!   [`crate::injectors::RouteHandler::allowed_keys`] and
//!   [`crate::injectors::RouteHandler::check_settings`].

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Ordered map of route-specific tuning parameters (`uevr-*`, `geo11-*`, `exe`, etc.) extracted
/// from a `.recipe` file by [`route_settings`].
pub type RouteSettings = BTreeMap<String, String>;

/// Allowed route-setting keys for Unreal Engine VR (`route: uevr`) recipes; `"uevr-exe"` (index 0)
/// is mandatory whenever the UEVR route is active.
pub const UEVR_KEYS: [&str; 6] = [
    "uevr-exe",
    "uevr-rendering",
    "uevr-2d-screen",
    "uevr-native-stereo-fix",
    "uevr-delay",
    "uevr-profile",
];

/// Allowed route-setting keys for DirectX 11 Geo-11 (`route: geo11`) recipes; `"geo11-fix"` and
/// `"geo11-exe"` (indices `0..2`) are mandatory whenever the Geo-11 route is active.
pub const GEO11_KEYS: [&str; 7] = [
    "geo11-fix",
    "geo11-exe",
    "geo11-layout",
    "geo11-separation",
    "geo11-convergence",
    "geo11-d3dx",
    "geo11-remove-first",
];

/// Optional core recipe keys describing the per-game live depth slider range (`SPEC.md` M41,
/// ruling 79): the slider's lowest value, its highest value, and the depth used before the owner
/// moves the slider. A depth of `0` is flat.
pub const DEPTH_KEYS: [&str; 3] = ["depth-min", "depth-max", "depth-default"];

/// Per-game live depth slider bounds parsed from the optional `depth-min` / `depth-max` /
/// `depth-default` core keys.
///
/// `depth` values are plain integers; `0` renders the centre view in both halves (flat). The
/// shipped recipes set explicit bounds, while a recipe that omits them falls back to
/// [`DepthRange::default`] so older recipes keep loading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DepthRange {
    /// Lowest slider value (`depth-min`); `0` by default.
    pub min: u32,
    /// Highest slider value (`depth-max`); `100` by default.
    pub max: u32,
    /// Depth used before the owner moves the slider (`depth-default`); `depth-min` by default.
    pub default: u32,
}

impl Default for DepthRange {
    /// A `0..=100` range with a flat (`0`) default, matching the shipped `0`-is-flat slider.
    fn default() -> Self {
        Self {
            min: 0,
            max: 100,
            default: 0,
        }
    }
}

/// Synthetic [`RouteSettings`] key under which a recipe's plain `exe:` line is stored.
///
/// Store recipes (especially Epic Games titles) declare their target Windows executable with
/// `exe: <Binary.exe>` regardless of which stereo route they use. Mapping `exe` to `"epic-exe"`
/// keeps it accessible in [`RouteSettings`] while allowing [`check_route_settings`] to strip and
/// ignore it during per-route key validation.
pub const EPIC_EXE_KEY: &str = "epic-exe";

/// Extracts non-core `key: value` route settings (including `exe:` -> [`EPIC_EXE_KEY`]) from raw
/// `.recipe` text.
///
/// Ignores blank lines, `#` comments, malformed lines lacking `:`, the nine core metadata [`KEYS`],
/// the optional `route` identifier key, and `store-key`. Retaining every other key (rather than
/// filtering by hardcoded prefixes) lets each [`crate::injectors::RouteHandler`] own its own
/// `allowed_keys` schema and ensures unknown or misspelled keys are rejected by
/// [`check_route_settings`]. Strips a single pair of surrounding double quotes from values if
/// present.
pub fn route_settings(text: &str) -> RouteSettings {
    let mut result = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, raw_value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        if KEYS.contains(&key) || DEPTH_KEYS.contains(&key) || key == "route" || key == "store-key"
        {
            continue;
        }
        // A store recipe names its game's exe in a plain `exe:` line (the Epic hook reads it).
        let key = if key == "exe" { EPIC_EXE_KEY } else { key };
        let value = raw_value.trim();
        let value = if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
            &value[1..value.len() - 1]
        } else {
            value
        };
        result.insert(key.to_string(), value.to_string());
    }
    result
}

/// Validates extracted [`RouteSettings`] against the recipe's optional `route` identifier
/// (`route_id`) using the built-in [`crate::injectors::ROUTES`] registry.
///
/// # Validation Rules & Edge Cases
/// - Strips [`EPIC_EXE_KEY`] (`exe:`) up front because executable hints are store metadata rather
///   than route-specific knobs.
/// - When `route_id` is `None`, accepts empty settings and rejects any route-specific keys so typos
///   on routeless recipes never go unnoticed silently.
/// - When `route_id` is `Some(id)`, resolves the matching [`crate::injectors::RouteHandler`],
///   verifies every setting key belongs to `handler.allowed_keys()`, and delegates value and
///   required-key validation to `handler.check_settings(settings)`.
pub fn check_route_settings(
    route_id: Option<&str>,
    settings: &RouteSettings,
) -> Result<(), String> {
    check_route_settings_in(crate::injectors::ROUTES, route_id, settings)
}

/// Like [`check_route_settings`], but resolves `route_id` against a caller-supplied `routes` slice
/// so tests can validate custom [`crate::injectors::RouteHandler`] implementations without editing
/// `injectors.rs` (`#434`).
pub fn check_route_settings_in(
    routes: &[&dyn crate::injectors::RouteHandler],
    route_id: Option<&str>,
    settings: &RouteSettings,
) -> Result<(), String> {
    let mut settings = settings.clone();
    settings.remove(EPIC_EXE_KEY);
    let settings = &settings;
    let Some(id) = route_id else {
        return if settings.is_empty() {
            Ok(())
        } else {
            Err("route does not accept route settings".into())
        };
    };
    let Some(handler) = crate::injectors::find_route_in(routes, id) else {
        return Err(format!("unknown route `{id}`"));
    };
    let allowed = handler.allowed_keys();
    if allowed.is_empty() && !settings.is_empty() {
        return Err("route does not accept route settings".into());
    }
    for key in settings.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("key `{key}` is not allowed for this route"));
        }
    }
    handler.check_settings(settings)
}

/// Checks that `value` is a valid `packaging/pins` artifact identifier (non-empty lowercase ASCII
/// letters, digits, and `'-'` hyphens only).
pub(crate) fn is_pin_key(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Validates a semicolon-delimited list of `key=value` INI override pairs for `geo11-d3dx`,
/// requiring non-empty keys and values with no unescaped secondary `'='` inside values.
pub(crate) fn valid_pairs(value: &str) -> bool {
    !value.is_empty()
        && value.split(';').all(|pair| {
            pair.split_once('=')
                .is_some_and(|(key, val)| !key.is_empty() && !val.is_empty() && !val.contains('='))
        })
}

/// Validates a semicolon-delimited list of relative cleanup paths for `geo11-remove-first`.
///
/// Rejects empty entries, absolute paths (`/etc/...`), current-dir (`.`), and parent-traversal
/// (`..`) components so a recipe can never instruct the Geo-11 installer to delete files outside
/// the game's directory tree.
pub(crate) fn valid_relative_paths(value: &str) -> bool {
    !value.is_empty()
        && value.split(';').all(|entry| {
            let path = Path::new(entry);
            !entry.is_empty()
                && !path.is_absolute()
                && path
                    .components()
                    .all(|component| matches!(component, std::path::Component::Normal(_)))
        })
}

/// Exhaustive allowlist of `stereo-status` readiness values permitted in `.recipe` files.
pub const STATUSES: [&str; 6] = [
    "works-now",
    "likely",
    "build",
    "not-safe",
    "wont-work",
    "untested",
];

/// Exhaustive allowlist of `stereo-api` graphics backend values permitted in `.recipe` files.
pub const APIS: [&str; 6] = ["dx9", "dx11", "dx12", "vulkan", "opengl", "unknown"];

/// Exhaustive allowlist of `stereo-free` cost classifications permitted in `.recipe` files.
pub const FREES: [&str; 3] = ["yes", "no", "unclear"];

/// Exhaustive allowlist of `stereo-safe` anti-cheat safety classifications permitted in `.recipe`
/// files.
pub const SAFES: [&str; 2] = ["yes", "no"];

/// Known digital store prefixes accepted in `<store>-<slug>.recipe` filenames and `store-key:`
/// identifiers.
pub const STORES: [&str; 3] = ["steam", "epic", "native"];

/// Mandatory core keys every `.recipe` file must provide, ordered in the deterministic sequence
/// [`parse_recipe_keyed`] reports missing keys.
pub const KEYS: [&str; 9] = [
    "name",
    "stereo-status",
    "stereo-route",
    "stereo-engine",
    "stereo-api",
    "stereo-mod",
    "stereo-free",
    "stereo-safe",
    "stereo-checked",
];

/// Store-qualified game identifier (`steam:<appid>` or `epic:<AppName>`) used as the primary key
/// across multi-store recipe maps and catalog tie-breakers.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StoreKey {
    /// Valve Steam application identified by its unsigned 32-bit `appid` (`steam:2651280`).
    Steam(u32),
    /// Epic Games Store title identified by its non-empty trimmed application ID/slug
    /// (`epic:AlanWake2`).
    Epic(String),
    /// Native Linux/emulator port identified by its non-empty trimmed slug (`native:acnh-universal`).
    Native(String),
}

impl std::fmt::Display for StoreKey {
    /// Formats the key in canonical `<store>:<id>` wire syntax (`steam:<appid>`, `epic:<name>`,
    /// or `native:<id>`).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreKey::Steam(appid) => write!(f, "steam:{appid}"),
            StoreKey::Epic(name) => write!(f, "epic:{name}"),
            StoreKey::Native(id) => write!(f, "native:{id}"),
        }
    }
}

impl std::str::FromStr for StoreKey {
    type Err = RecipeError;

    /// Parses a `<store>:<id>` string into a [`StoreKey`].
    ///
    /// # Validation & Errors
    /// - Missing `:` or an empty store prefix returns [`RecipeError::BadStoreKey`].
    /// - `"steam:<id>"` requires `<id>` to parse cleanly as a base-10 `u32` (else
    ///   [`RecipeError::BadStoreKey`]).
    /// - `"epic:<id>"` trims ASCII whitespace around `<id>` and rejects empty or multi-line values
    ///   (else [`RecipeError::BadStoreKey`]).
    /// - Any prefix outside [`STORES`] returns [`RecipeError::UnknownStore`].
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let Some((prefix, id)) = s.split_once(':') else {
            return Err(RecipeError::BadStoreKey(s.to_string()));
        };
        if prefix.is_empty() {
            return Err(RecipeError::BadStoreKey(s.to_string()));
        }
        match prefix {
            "steam" => {
                let appid = id
                    .parse::<u32>()
                    .map_err(|_| RecipeError::BadStoreKey(s.to_string()))?;
                Ok(StoreKey::Steam(appid))
            }
            "epic" => {
                let id = id.trim();
                if id.is_empty() || id.contains('\n') || id.contains('\r') {
                    return Err(RecipeError::BadStoreKey(s.to_string()));
                }
                Ok(StoreKey::Epic(id.to_string()))
            }
            "native" => {
                let id = id.trim();
                if id.is_empty() || id.contains('\n') || id.contains('\r') {
                    return Err(RecipeError::BadStoreKey(s.to_string()));
                }
                Ok(StoreKey::Native(id.to_string()))
            }
            _ => Err(RecipeError::UnknownStore(s.to_string())),
        }
    }
}

/// Validated or freshly parsed core stereo metadata from a single `.recipe` file.
///
/// Projected into [`crate::api::Recipe`] for UI faces and JSON responses, and inspected directly by
/// [`crate::catalog`], [`crate::wrapper`], [`crate::launch_decision`], and [`crate::injectors`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipe {
    /// Steam application ID (`0` for non-Steam store recipes such as [`StoreKey::Epic`], whose
    /// identity is tracked by [`StoreKey`] in [`load_recipes_keyed`]; omitting a `StoreKey` field
    /// here preserves struct-literal compatibility with locked contract tests).
    pub appid: u32,
    /// Human-readable game title (`name:`).
    pub name: String,
    /// Readiness status tier (`stereo-status:`, validated against [`STATUSES`]).
    pub status: String,
    /// Optional exact engine route identifier (`route:`, e.g. `"uevr"`, `"geo11"`, or `"aw2"`;
    /// `None` when omitted, `#433` / ruling 74).
    pub route_id: Option<String>,
    /// Human-readable stereo route description (`stereo-route:`, e.g. `"geo-11"` or
    /// `"build: fork of sm2vr, full sbs 3840x1080"`). Never read to choose a route.
    pub route: String,
    /// Game engine family (`stereo-engine:`, free text such as `"Decima"` or `"Unreal Engine 4"`).
    pub engine: String,
    /// Graphics API (`stereo-api:`, validated against [`APIS`]).
    pub api: String,
    /// Reference mod URL or `"none"` (`stereo-mod:`).
    pub mod_url: String,
    /// Whether the stereo mod/hook is free (`stereo-free:`, validated against [`FREES`]).
    pub free: String,
    /// Anti-cheat safety flag (`stereo-safe:`, validated against [`SAFES`]).
    pub safe: String,
    /// Last verification date in `YYYY-MM-DD` format (`stereo-checked:`).
    pub checked: String,
    /// Live depth slider bounds from the optional `depth-min` / `depth-max` / `depth-default`
    /// core keys (`SPEC.md` M41, ruling 79); [`DepthRange::default`] when omitted.
    pub depth: DepthRange,
}

/// Structured syntax, schema, filename, or filesystem error raised while parsing or loading
/// `.recipe` files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecipeError {
    /// Non-empty, non-comment line missing a `:` separator (`line` is 1-based).
    BadLine { line: usize, text: String },
    /// Core key (or `route` / `store-key`) specified more than once (`line` is the 1-based duplicate line).
    DuplicateKey { key: String, line: usize },
    /// Mandatory key from [`KEYS`] (or `store-key` on non-Steam files) omitted from the file.
    MissingKey(String),
    /// Value outside the allowed domain for `key` (including an unknown `route:` id or mismatched `store-key`).
    BadValue { key: String, value: String },
    /// `.recipe` filename missing the required `<prefix>-<slug>.recipe` structure or numeric Steam
    /// appid.
    BadFileName(String),
    /// Two `.recipe` files in the same directory resolved to the same Steam `appid` (`first` and
    /// `second` are sorted filenames).
    DuplicateAppid {
        appid: u32,
        first: String,
        second: String,
    },
    /// Two `.recipe` files in the same directory resolved to the same non-Steam [`StoreKey`].
    DuplicateStoreKey {
        key: String,
        first: String,
        second: String,
    },
    /// Unrecognised store prefix (not in [`STORES`]) in a filename or `store-key:` value.
    UnknownStore(String),
    /// Malformed `store-key` lacking `:`, carrying a non-`u32` Steam appid, or having an empty ID.
    BadStoreKey(String),
    /// Filesystem read error on a recipe folder or file, naming the path.
    Io { path: String, message: String },
    /// Wraps a per-file [`RecipeError`] with the offending `.recipe` basename (`file`).
    InFile {
        file: String,
        error: Box<RecipeError>,
    },
}

impl std::fmt::Display for RecipeError {
    /// Formats human-readable diagnostics surfaced inside `ApiError("bad-recipe", ...)` and CLI
    /// stderr messages.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RecipeError::BadLine { line, text } => {
                write!(f, "line {line}: not `key: value`: {text}")
            }
            RecipeError::DuplicateKey { key, line } => {
                write!(f, "line {line}: duplicate key `{key}`")
            }
            RecipeError::MissingKey(key) => write!(f, "missing key `{key}`"),
            RecipeError::BadValue { key, value } => write!(f, "bad value for `{key}`: `{value}`"),
            RecipeError::BadFileName(name) => write!(f, "bad file name: {name}"),
            RecipeError::DuplicateAppid {
                appid,
                first,
                second,
            } => write!(f, "appid {appid} in both {first} and {second}"),
            RecipeError::DuplicateStoreKey { key, first, second } => {
                write!(f, "store key {key} in both {first} and {second}")
            }
            RecipeError::UnknownStore(key) => {
                let prefix = key.split_once(':').map_or(key.as_str(), |(p, _)| p);
                write!(
                    f,
                    "unknown store \"{prefix}\" in store key \"{key}\"; known stores: {}",
                    STORES.join(", ")
                )
            }
            RecipeError::BadStoreKey(key) => write!(f, "bad store key: {key}"),
            RecipeError::Io { path, message } => write!(f, "{path}: {message}"),
            RecipeError::InFile { file, error } => write!(f, "{file}: {error}"),
        }
    }
}

impl std::error::Error for RecipeError {}

/// Convenience wrapper around [`parse_recipe_keyed`] for a Steam `appid` (`StoreKey::Steam(appid)`).
///
/// Checks syntax, duplicate core/`route` keys, and presence of all nine [`KEYS`]; call
/// [`check_recipe`] afterwards to validate allowed value domains and `route:` registration.
pub fn parse_recipe(appid: u32, text: &str) -> Result<Recipe, RecipeError> {
    parse_recipe_keyed(StoreKey::Steam(appid), text)
}

/// Parses a single `.recipe` file's `key: value` text into a [`Recipe`] associated with `key`.
pub fn parse_recipe_keyed(key: StoreKey, text: &str) -> Result<Recipe, RecipeError> {
    let mut values: BTreeMap<&str, String> = BTreeMap::new();
    let mut route_id: Option<String> = None;
    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((raw_key, raw_value)) = trimmed.split_once(':') else {
            return Err(RecipeError::BadLine {
                line,
                text: trimmed.to_string(),
            });
        };
        let key_name = raw_key.trim();
        let unquote = |raw_val: &str| -> String {
            let mut value = raw_val.trim();
            if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
                value = &value[1..value.len() - 1];
            }
            value.to_string()
        };
        if key_name == "route" {
            if route_id.is_some() {
                return Err(RecipeError::DuplicateKey {
                    key: "route".to_string(),
                    line,
                });
            }
            route_id = Some(unquote(raw_value));
            continue;
        }
        if !KEYS.contains(&key_name) && !DEPTH_KEYS.contains(&key_name) {
            continue;
        }
        if values.contains_key(key_name) {
            return Err(RecipeError::DuplicateKey {
                key: key_name.to_string(),
                line,
            });
        }
        values.insert(key_name, unquote(raw_value));
    }
    let min = take_depth(&mut values, "depth-min", 0)?;
    let max = take_depth(&mut values, "depth-max", 100)?;
    let default = take_depth(&mut values, "depth-default", min)?;
    let depth = DepthRange { min, max, default };
    let mut take = |k: &'static str| {
        values
            .remove(k)
            .ok_or_else(|| RecipeError::MissingKey(k.to_string()))
    };
    let appid = match &key {
        StoreKey::Steam(id) => *id,
        _ => 0,
    };
    Ok(Recipe {
        appid,
        name: take("name")?,
        status: take("stereo-status")?,
        route_id,
        route: take("stereo-route")?,
        engine: take("stereo-engine")?,
        api: take("stereo-api")?,
        mod_url: take("stereo-mod")?,
        free: take("stereo-free")?,
        safe: take("stereo-safe")?,
        checked: take("stereo-checked")?,
        depth,
    })
}

/// Removes and parses one optional depth key from `values`, returning `fallback` when absent and
/// [`RecipeError::BadValue`] when present but not a whole number.
fn take_depth(
    values: &mut BTreeMap<&str, String>,
    key: &'static str,
    fallback: u32,
) -> Result<u32, RecipeError> {
    match values.remove(key) {
        None => Ok(fallback),
        Some(value) => value
            .trim()
            .parse::<u32>()
            .map_err(|_| RecipeError::BadValue {
                key: key.to_string(),
                value,
            }),
    }
}

/// Validates the constrained fields of a parsed [`Recipe`] (`stereo-status`, `stereo-api`,
/// `stereo-free`, `stereo-safe`, `stereo-checked`, and optional `route`) against
/// [`crate::injectors::ROUTES`], returning the first [`RecipeError::BadValue`] encountered.
pub fn check_recipe(recipe: &Recipe) -> Result<(), RecipeError> {
    check_recipe_with_routes(recipe, crate::injectors::ROUTES)
}

/// Like [`check_recipe`], but validates `recipe.route_id` against a caller-supplied `routes` slice
/// so tests can validate synthetic [`crate::injectors::RouteHandler`] implementations without
/// editing `injectors.rs`.
pub fn check_recipe_with_routes(
    recipe: &Recipe,
    routes: &[&dyn crate::injectors::RouteHandler],
) -> Result<(), RecipeError> {
    let bad = |key: &str, value: &str| RecipeError::BadValue {
        key: key.to_string(),
        value: value.to_string(),
    };
    if !STATUSES.contains(&recipe.status.as_str()) {
        return Err(bad("stereo-status", &recipe.status));
    }
    if !APIS.contains(&recipe.api.as_str()) {
        return Err(bad("stereo-api", &recipe.api));
    }
    if !FREES.contains(&recipe.free.as_str()) {
        return Err(bad("stereo-free", &recipe.free));
    }
    if !SAFES.contains(&recipe.safe.as_str()) {
        return Err(bad("stereo-safe", &recipe.safe));
    }
    if !is_date_shape(&recipe.checked) {
        return Err(bad("stereo-checked", &recipe.checked));
    }
    if recipe.depth.min > recipe.depth.max {
        return Err(bad("depth-max", &recipe.depth.max.to_string()));
    }
    if recipe.depth.default < recipe.depth.min || recipe.depth.default > recipe.depth.max {
        return Err(bad("depth-default", &recipe.depth.default.to_string()));
    }
    if let Some(id) = &recipe.route_id {
        if crate::injectors::find_route_in(routes, id).is_none() {
            return Err(bad("route", id));
        }
    }
    Ok(())
}

/// Checks whether `text` matches the 10-byte ISO date pattern `YYYY-MM-DD` (ASCII digits with
/// `'-'` at byte indices `4` and `7`).
fn is_date_shape(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

/// Scans raw `.recipe` text for an optional `store-key:` declaration, stripping outer double quotes
/// and rejecting duplicate `store-key:` lines with [`RecipeError::DuplicateKey`].
pub(crate) fn extract_store_key(text: &str) -> Result<Option<String>, RecipeError> {
    let mut found: Option<(String, usize)> = None;
    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((raw_key, raw_value)) = trimmed.split_once(':') else {
            continue;
        };
        if raw_key.trim() == "store-key" {
            if found.is_some() {
                return Err(RecipeError::DuplicateKey {
                    key: "store-key".to_string(),
                    line,
                });
            }
            let mut value = raw_value.trim();
            if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
                value = &value[1..value.len() - 1];
            }
            found = Some((value.to_string(), line));
        }
    }
    Ok(found.map(|(v, _)| v))
}

/// Unified [`StoreKey`]-based recipe lookup across `dirs` in priority order (`#437`).
///
/// # Resolution Order & Edge Cases
/// Within each directory in `dirs`:
/// 1. Missing directories (`ErrorKind::NotFound`) are skipped; any other directory I/O error
///    (such as `PermissionDenied`) aborts immediately with `Err`.
/// 2. For [`StoreKey::Steam`]:
///    - Prefers an exact `<appid>.recipe` regular file first.
///    - Otherwise selects the lexicographically first regular file matching `<appid>-*.recipe`.
///    - Falls back to scanning remaining `.recipe` files in sorted filename order for an explicit
///      `store-key:` line parsing to `key`.
/// 3. For non-Steam keys (such as [`StoreKey::Epic`]):
///    - Scans regular `.recipe` files in sorted filename order and selects the first file whose
///      explicit `store-key:` line parses to `key`.
/// 4. Returns `(path, text)` immediately from the first directory in `dirs` yielding a match, so
///    `$FLAT3D_SRC_DIR/recipes` shadows `~/.local/share/flat3d/recipes`.
pub fn find_recipe(dirs: &[PathBuf], key: &StoreKey) -> Result<Option<(PathBuf, String)>, String> {
    for dir in dirs {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("{}: {error}", dir.display())),
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| format!("{}: {error}", dir.display()))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".recipe") && entry.path().is_file() {
                names.push(name);
            }
        }
        names.sort();

        if let StoreKey::Steam(appid) = key {
            let exact_name = format!("{appid}.recipe");
            let prefix = format!("{appid}-");
            let found = if names.binary_search(&exact_name).is_ok() {
                Some(dir.join(&exact_name))
            } else {
                names
                    .iter()
                    .find(|name| name.starts_with(&prefix))
                    .map(|name| dir.join(name))
            };
            if let Some(path) = found {
                let text = fs::read_to_string(&path)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                return Ok(Some((path, text)));
            }
        }

        for name in names {
            let path = dir.join(name);
            let text = fs::read_to_string(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            let raw =
                extract_store_key(&text).map_err(|error| format!("{}: {error}", path.display()))?;
            if raw.and_then(|raw| raw.parse::<StoreKey>().ok()).as_ref() == Some(key) {
                return Ok(Some((path, text)));
            }
        }
    }
    Ok(None)
}

/// Loads, parses, and validates every `*.recipe` file in `folder`, returning a [`BTreeMap`] keyed
/// by [`StoreKey`].
pub fn load_recipes_keyed(folder: &Path) -> Result<BTreeMap<StoreKey, Recipe>, RecipeError> {
    let entries = fs::read_dir(folder).map_err(|e| RecipeError::Io {
        path: folder.display().to_string(),
        message: e.to_string(),
    })?;
    let mut names: Vec<String> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| RecipeError::Io {
            path: folder.display().to_string(),
            message: e.to_string(),
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".recipe") {
            names.push(name);
        }
    }
    names.sort();
    let mut recipes: BTreeMap<StoreKey, Recipe> = BTreeMap::new();
    let mut files: BTreeMap<StoreKey, String> = BTreeMap::new();
    for name in names {
        let Some(stem) = name.strip_suffix(".recipe") else {
            return Err(RecipeError::BadFileName(name));
        };
        let Some((prefix, slug)) = stem.split_once('-') else {
            return Err(RecipeError::BadFileName(name));
        };
        if prefix.is_empty() || slug.is_empty() {
            return Err(RecipeError::BadFileName(name));
        }
        let is_steam_file = prefix.bytes().all(|b| b.is_ascii_digit());
        let steam_appid = if is_steam_file {
            Some(
                prefix
                    .parse::<u32>()
                    .map_err(|_| RecipeError::BadFileName(name.clone()))?,
            )
        } else {
            if !STORES.contains(&prefix) {
                return Err(RecipeError::InFile {
                    file: name.clone(),
                    error: Box::new(RecipeError::UnknownStore(prefix.to_string())),
                });
            }
            None
        };
        let path = folder.join(&name);
        let text = fs::read_to_string(&path).map_err(|e| RecipeError::Io {
            path: path.display().to_string(),
            message: e.to_string(),
        })?;
        let in_file = |error: RecipeError| RecipeError::InFile {
            file: name.clone(),
            error: Box::new(error),
        };
        let raw_store_key = extract_store_key(&text).map_err(in_file)?;
        let store_key = if let Some(appid) = steam_appid {
            if let Some(raw) = raw_store_key {
                let parsed: Result<StoreKey, _> = raw.parse();
                if parsed != Ok(StoreKey::Steam(appid)) {
                    return Err(in_file(RecipeError::BadValue {
                        key: "store-key".to_string(),
                        value: raw,
                    }));
                }
                StoreKey::Steam(appid)
            } else {
                StoreKey::Steam(appid)
            }
        } else {
            let raw = raw_store_key
                .ok_or_else(|| in_file(RecipeError::MissingKey("store-key".to_string())))?;
            let parsed: StoreKey = raw.parse().map_err(in_file)?;
            let store_name = match &parsed {
                StoreKey::Steam(_) => "steam",
                StoreKey::Epic(_) => "epic",
                StoreKey::Native(_) => "native",
            };
            if store_name != prefix {
                return Err(in_file(RecipeError::BadValue {
                    key: "store-key".to_string(),
                    value: raw,
                }));
            }
            parsed
        };
        let recipe = parse_recipe_keyed(store_key.clone(), &text).map_err(in_file)?;
        check_recipe(&recipe).map_err(in_file)?;
        if let Some(first) = files.get(&store_key) {
            if let StoreKey::Steam(appid) = store_key {
                return Err(RecipeError::DuplicateAppid {
                    appid,
                    first: first.clone(),
                    second: name,
                });
            } else {
                return Err(RecipeError::DuplicateStoreKey {
                    key: store_key.to_string(),
                    first: first.clone(),
                    second: name,
                });
            }
        }
        files.insert(store_key.clone(), name.clone());
        recipes.insert(store_key, recipe);
    }
    Ok(recipes)
}

/// Steam-scoped view over [`load_recipes_keyed`], returning validated Steam recipes keyed by `u32`
/// `appid`.
pub fn load_recipes(folder: &Path) -> Result<BTreeMap<u32, Recipe>, RecipeError> {
    let keyed = load_recipes_keyed(folder).map_err(|e| match e {
        RecipeError::InFile { file, error }
            if matches!(&*error, RecipeError::UnknownStore(p)
                if file.split_once('-').is_some_and(|(f, _)| f == p.as_str())) =>
        {
            RecipeError::BadFileName(file)
        }
        other => other,
    })?;
    let mut steam_recipes = BTreeMap::new();
    for (key, recipe) in keyed {
        if let StoreKey::Steam(appid) = key {
            steam_recipes.insert(appid, recipe);
        }
    }
    Ok(steam_recipes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_include_works_now() {
        assert!(STATUSES.contains(&"works-now"));
    }

    #[test]
    fn an_unreadable_recipe_file_is_an_io_error_naming_the_path() {
        let dir =
            std::env::temp_dir().join(format!("flat3d-recipes-unreadable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("100-unreadable.recipe")).unwrap();
        match load_recipes(&dir) {
            Err(RecipeError::Io { path, .. }) => {
                assert!(path.contains("100-unreadable.recipe"), "{path}");
            }
            other => panic!("expected Io, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_name_without_a_dash_is_a_bad_file_name() {
        let dir =
            std::env::temp_dir().join(format!("flat3d-recipes-nodash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("12345.recipe"), "name: Test\n").unwrap();
        assert_eq!(
            load_recipes(&dir),
            Err(RecipeError::BadFileName("12345.recipe".into()))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
