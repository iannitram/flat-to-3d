//! Joins installed Steam games discovered on disk with their stereo `.recipe` metadata.
//!
//! # Data Flow & Search Precedence
//! [`catalog`] bridges [`crate::steam::installed_games`] and [`crate::recipes`]:
//! 1. Scans `~/.local/share/Steam/steamapps/libraryfolders.vdf` (and every mounted Steam library
//!    folder, including microSD and external drives) for fully installed Steam titles.
//! 2. For each installed game, searches [`EnginePaths::recipe_dirs`] in priority order:
//!    `$FLAT3D_SRC_DIR/recipes` first when set (development/checkout override), followed by
//!    `~/.local/share/flat3d/recipes` (installed user-space data).
//! 3. Within each directory, [`find_recipe`] prefers an exact `<appid>.recipe` filename over
//!    slugged `<appid>-<slug>.recipe` files (such as `2651280-spider-man-2.recipe`), breaking
//!    multiple slugged matches lexicographically so recipe resolution is deterministic across
//!    filesystems whose `readdir` order varies (ext4/btrfs/tmpfs).
//! 4. Parses and validates matched recipes, then produces [`Catalog`] containing the raw
//!    [`steam::Game`] list, the keyed [`recipes::Recipe`] map, and the joined [`api::Game`] slice
//!    consumed by Desktop Mode (`crates/app`), Game Mode (`decky/`), `list`, `rows`, and
//!    `collection`.

use crate::{api, paths::EnginePaths, recipes, steam};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

/// Complete snapshot of installed Steam games, their validated stereo recipes, and the joined
/// API game records.
pub struct Catalog {
    /// Raw installed Steam games sorted by `(appid)` as returned by [`steam::installed_games`].
    pub installed: Vec<steam::Game>,
    /// Validated recipes keyed by [`recipes::StoreKey`] (`steam:<appid>`) for installed games
    /// that have a matching `.recipe` file.
    pub recipes: BTreeMap<recipes::StoreKey, recipes::Recipe>,
    /// Installed games joined with recipe readiness status (`"untested"` when no recipe exists).
    pub games: Vec<api::Game>,
}

/// Discovers installed Steam games and loads their matching `.recipe` files across
/// [`EnginePaths::recipe_dirs`].
///
/// # Why Missing Recipe Directories Are Ignored
/// Before `flat3d-inject install` has been run on a fresh SteamOS system, `~/.local/share/flat3d/recipes`
/// may not exist yet. [`find_recipe`] skips `ErrorKind::NotFound` directories cleanly so `list`
/// and `rows` still report installed Steam titles (marked `"untested"`) instead of failing.
///
/// # Errors
/// - Returns [`api::ApiError`] with code `"io"` if Steam's `libraryfolders.vdf` or an existing
///   recipe directory/file cannot be read (for example missing `libraryfolders.vdf` or permission
///   denial).
/// - Returns [`api::ApiError`] with code `"bad-recipe"` (naming the offending `.recipe` path) if
///   a matched recipe fails [`recipes::parse_recipe`] or [`recipes::check_recipe`].
pub fn catalog(paths: &EnginePaths) -> Result<Catalog, api::ApiError> {
    let steam_root = paths.home.join(steam::DEFAULT_STEAM_ROOT);
    let installed = steam::installed_games(&steam_root).map_err(|error| {
        let vdf = steam_root.join("steamapps").join("libraryfolders.vdf");
        api::ApiError::new("io", &format!("{}: {error}", vdf.display()))
    })?;

    let mut found = BTreeMap::new();
    for game in &installed {
        let Some((path, text)) = find_recipe(&paths.recipe_dirs, game.appid)
            .map_err(|error| api::ApiError::new("io", &error))?
        else {
            continue;
        };
        let recipe = recipes::parse_recipe(game.appid, &text)
            .and_then(|recipe| {
                recipes::check_recipe(&recipe)?;
                Ok(recipe)
            })
            .map_err(|error| {
                api::ApiError::new("bad-recipe", &format!("{}: {error}", path.display()))
            })?;
        found.insert(recipes::StoreKey::Steam(game.appid), recipe);
    }
    let games = join(&installed, &found);
    Ok(Catalog {
        installed,
        recipes: found,
        games,
    })
}

/// Joins installed [`steam::Game`] records with validated [`recipes::Recipe`] entries while
/// preserving the input slice's order.
///
/// Games without a matching [`recipes::StoreKey::Steam`] entry receive `status: "untested"` and
/// `has_recipe: false`, ensuring every installed title appears in `list` and UI library views
/// without special-casing `Option` downstream.
pub fn join(
    games: &[steam::Game],
    recipes: &BTreeMap<recipes::StoreKey, recipes::Recipe>,
) -> Vec<api::Game> {
    games
        .iter()
        .map(|game| {
            let recipe = recipes.get(&recipes::StoreKey::Steam(game.appid));
            api::Game {
                appid: game.appid,
                name: game.name.clone(),
                install_dir: game.install_dir.display().to_string(),
                status: recipe.map_or_else(|| "untested".to_string(), |r| r.status.clone()),
                has_recipe: recipe.is_some(),
            }
        })
        .collect()
}

/// Searches `dirs` in order for a `.recipe` file belonging to `appid`, returning its path and
/// UTF-8 contents if found.
///
/// # Resolution Order & Edge Cases
/// Within each directory in `dirs`:
/// 1. If `<dir>` does not exist (`ErrorKind::NotFound`), advances to the next directory. Any other
///    directory I/O error (such as `PermissionDenied`) aborts immediately with `Err`.
/// 2. Checks for an exact `<appid>.recipe` regular file first.
/// 3. Otherwise collects all regular files matching `<appid>-*.recipe`, sorts their filenames
///    lexicographically (avoiding nondeterministic `read_dir` ordering), and picks the first one.
/// 4. Returns right away from the first directory in `dirs` that yields a match, allowing
///    `$FLAT3D_SRC_DIR/recipes` to shadow `~/.local/share/flat3d/recipes`.
pub fn find_recipe(dirs: &[PathBuf], appid: u32) -> Result<Option<(PathBuf, String)>, String> {
    let exact_name = format!("{appid}.recipe");
    let prefix = format!("{appid}-");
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
            if name.starts_with(&prefix) && name.ends_with(".recipe") && entry.path().is_file() {
                names.push(name);
            }
        }
        names.sort();
        let exact = dir.join(&exact_name);
        let found = if exact.is_file() {
            Some(exact)
        } else {
            names.first().map(|name| dir.join(name))
        };
        if let Some(path) = found {
            let text = fs::read_to_string(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            return Ok(Some((path, text)));
        }
    }
    Ok(None)
}
