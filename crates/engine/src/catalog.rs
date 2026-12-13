//! Joins installed store games discovered across [`crate::store::Store`] adapters with their
//! stereo `.recipe` metadata (`#437`, rulings 55, 76 & 77).
//!
//! # Data Flow & Multi-Store Search Precedence
//! [`catalog`] and [`catalog_with_stores`] bridge [`crate::store::Store::installed_games`] and
//! [`crate::recipes::find_recipe`]:
//! 1. Queries each registered [`crate::store::Store`] adapter for installed [`InstalledGame`]
//!    records. Store adapters whose discovery is not yet implemented (`err.code == "not-built"`,
//!    such as [`crate::store::EpicStore`] prior to `#450`) are skipped cleanly so active stores
//!    continue listing uninterrupted, whereas real I/O or corrupt-manifest errors abort immediately.
//! 2. Sorts all discovered [`InstalledGame`] entries deterministically by case-insensitive Unicode
//!    title, breaking ties by [`recipes::StoreKey`].
//! 3. For each installed game, calls the single [`recipes::find_recipe`] lookup by `&game.key`
//!    across [`EnginePaths::recipe_dirs`] (`$FLAT3D_SRC_DIR/recipes` first when set, followed by
//!    `~/.local/share/flat3d/recipes`), parses and validates matched `.recipe` files, and produces
//!    [`Catalog`] carrying [`InstalledGame`] records, keyed [`recipes::Recipe`] entries, and joined
//!    [`api::Game`] DTOs (with `store_key`).

use crate::{
    api,
    paths::EnginePaths,
    recipes,
    store::{InstalledGame, Store, STORES},
};
use std::collections::BTreeMap;

/// Complete snapshot of installed store games, their validated stereo recipes, and the joined API
/// game records.
pub struct Catalog {
    /// Store-neutral installed games sorted by `(name.to_lowercase(), key)`.
    pub installed: Vec<InstalledGame>,
    /// Validated recipes keyed by [`recipes::StoreKey`] for installed games that have a matching
    /// `.recipe` file.
    pub recipes: BTreeMap<recipes::StoreKey, recipes::Recipe>,
    /// Installed games joined with recipe readiness status (`"untested"` when no recipe exists).
    pub games: Vec<api::Game>,
}

/// Discovers installed games across all built-in [`crate::store::STORES`] and loads their matching
/// `.recipe` files across [`EnginePaths::recipe_dirs`].
pub fn catalog(paths: &EnginePaths) -> Result<Catalog, api::ApiError> {
    catalog_with_stores(paths, STORES)
}

/// Discovers installed games across a caller-supplied `stores` slice and joins them with validated
/// `.recipe` files from [`EnginePaths::recipe_dirs`] (`#437`).
///
/// Unbuilt store adapters returning `ApiError` with code `"not-built"` are ignored during catalog
/// scanning so unimplemented roadmap stores do not block `list`, `rows`, or `collection`, while
/// enabling tests and future store adapters to plug into catalog discovery without editing callers.
pub fn catalog_with_stores(
    paths: &EnginePaths,
    stores: &[&dyn Store],
) -> Result<Catalog, api::ApiError> {
    let mut installed = Vec::new();
    for store in stores {
        match store.installed_games(paths) {
            Ok(games) => installed.extend(games),
            Err(err) if err.code == "not-built" => {}
            Err(err) => return Err(err),
        }
    }
    installed.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.key.cmp(&b.key))
    });

    let mut found = BTreeMap::new();
    for game in &installed {
        let Some((path, text)) = recipes::find_recipe(&paths.recipe_dirs, &game.key)
            .map_err(|error| api::ApiError::new("io", &error))?
        else {
            continue;
        };
        let recipe = recipes::parse_recipe_keyed(game.key.clone(), &text)
            .and_then(|recipe| {
                recipes::check_recipe(&recipe)?;
                Ok(recipe)
            })
            .map_err(|error| {
                api::ApiError::new("bad-recipe", &format!("{}: {error}", path.display()))
            })?;
        found.insert(game.key.clone(), recipe);
    }
    let games = join(&installed, &found);
    Ok(Catalog {
        installed,
        recipes: found,
        games,
    })
}

/// Joins installed [`InstalledGame`] records with validated [`recipes::Recipe`] entries while
/// preserving the input slice's order.
///
/// Games without a matching [`recipes::StoreKey`] entry receive `status: "untested"` and
/// `has_recipe: false`, ensuring every installed title appears in `list` and UI library views
/// alongside its canonical `store_key`.
pub fn join(
    games: &[InstalledGame],
    recipes: &BTreeMap<recipes::StoreKey, recipes::Recipe>,
) -> Vec<api::Game> {
    games
        .iter()
        .map(|game| {
            let recipe = recipes.get(&game.key);
            api::Game {
                appid: game.steam_appid().unwrap_or(0),
                store_key: game.key.to_string(),
                name: game.name.clone(),
                install_dir: game.install_dir.display().to_string(),
                status: recipe.map_or_else(|| "untested".to_string(), |r| r.status.clone()),
                has_recipe: recipe.is_some(),
            }
        })
        .collect()
}
