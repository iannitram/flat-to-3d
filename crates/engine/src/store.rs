//! Unified [`StoreKey`]-keyed installed-game model ([`InstalledGame`]) and per-store adapter
//! trait ([`Store`], `#437`, rulings 55, 76 & 77).
//!
//! # Architectural Role
//! Every game store supported by Flat-to-3D plugs into discovery, recipe lookup, route staging,
//! and launch-wrapper management through one [`Store`] trait and one [`InstalledGame`] record keyed
//! by [`crate::recipes::StoreKey`]:
//! - **[`SteamStore`] ([`crate::steam::STEAM_STORE`])**: scans `libraryfolders.vdf` and
//!   `appmanifest_*.acf` manifests across internal and removable Steam libraries, and splices or
//!   removes `flat3d-run` inside per-user `localconfig.vdf` launch options.
//! - **[`EpicStore`] ([`crate::epic_user_settings::EPIC_STORE`])**: owns the Epic Games Store
//!   Proton `user_settings.py` hook and reports roadmap-tagged [`crate::NotBuilt`] diagnostics for
//!   SteamOS launcher discovery and wrapper management until `#450` (`WP-31`) lands.
//! - **Custom & Future Stores**: tests and future store integrations pass `&[&dyn Store]` slices
//!   directly into [`crate::catalog::catalog_with_stores`] without editing any caller or forging
//!   synthetic `appid == 0` Steam records.

use crate::api::ApiError;
use crate::paths::EnginePaths;
use crate::recipes::StoreKey;
use std::path::PathBuf;

pub use crate::epic_user_settings::{EpicStore, EPIC_STORE};
pub use crate::steam::{SteamStore, STEAM_STORE};

/// Built-in digital store adapters queried by [`crate::catalog::catalog`].
pub const STORES: &[&dyn Store] = &[&STEAM_STORE, &EPIC_STORE, &NATIVE_STORE];

/// Store adapter for standalone native/emulator titles installed under `$HOME/Applications/`.
pub struct NativeStore;

/// Singleton [`NativeStore`] adapter registered in [`STORES`].
pub const NATIVE_STORE: NativeStore = NativeStore;

impl Store for NativeStore {
    fn id(&self) -> &'static str {
        "native"
    }

    fn installed_games(&self, paths: &EnginePaths) -> Result<Vec<InstalledGame>, ApiError> {
        let dir = paths.home.join("Applications").join("ACNH-Universal");
        if dir.join("acnh").is_file() {
            return Ok(vec![InstalledGame {
                key: StoreKey::Native("acnh-universal".to_string()),
                name: "Animal Crossing: New Horizons".to_string(),
                install_dir: dir,
            }]);
        }
        Ok(Vec::new())
    }

    fn add_wrapper(&self, _paths: &EnginePaths, _key: &StoreKey) -> Result<(), ApiError> {
        Err(ApiError::new(
            "not-built",
            "native apps launch through their own launcher",
        ))
    }

    fn remove_wrapper(&self, _paths: &EnginePaths, _key: &StoreKey) -> Result<(), ApiError> {
        Err(ApiError::new(
            "not-built",
            "native apps launch through their own launcher",
        ))
    }
}

/// Store-neutral installed game discovered on disk by a [`Store`] adapter (`#437`).
///
/// Replaces synthetic `appid: 0` Steam structs so every installed title carries its true
/// [`StoreKey`] alongside its display title and installation folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledGame {
    /// Canonical store-qualified identifier (such as [`StoreKey::Steam`] or [`StoreKey::Epic`]).
    pub key: StoreKey,
    /// Human-readable display title reported by the store manifest.
    pub name: String,
    /// Filesystem directory holding the installed game payload.
    pub install_dir: PathBuf,
}

impl InstalledGame {
    /// Constructs an [`InstalledGame`] for a Steam application ID.
    pub fn steam(appid: u32, name: impl Into<String>, install_dir: impl Into<PathBuf>) -> Self {
        Self {
            key: StoreKey::Steam(appid),
            name: name.into(),
            install_dir: install_dir.into(),
        }
    }

    /// Returns the numeric Steam `appid` when `self.key` is [`StoreKey::Steam`], or `None` for
    /// non-Steam stores.
    pub fn steam_appid(&self) -> Option<u32> {
        match &self.key {
            StoreKey::Steam(appid) => Some(*appid),
            _ => None,
        }
    }

    /// Projects this record into a [`crate::steam::Game`] when `self.key` is [`StoreKey::Steam`],
    /// returning `None` for non-Steam stores (never fabricating a Steam game with `appid: 0`).
    pub fn as_steam_game(&self) -> Option<crate::steam::Game> {
        self.steam_appid().map(|appid| crate::steam::Game {
            appid,
            name: self.name.clone(),
            install_dir: self.install_dir.clone(),
        })
    }
}

impl From<&InstalledGame> for InstalledGame {
    /// Clones a borrowed [`InstalledGame`] so generic `impl Into<InstalledGame>` entry points
    /// accept `&InstalledGame` seamlessly.
    fn from(game: &InstalledGame) -> Self {
        game.clone()
    }
}

impl From<crate::steam::Game> for InstalledGame {
    /// Converts a discovered [`crate::steam::Game`] into a [`StoreKey::Steam`]-keyed
    /// [`InstalledGame`].
    fn from(game: crate::steam::Game) -> Self {
        Self::steam(game.appid, game.name, game.install_dir)
    }
}

impl From<&crate::steam::Game> for InstalledGame {
    /// Clones a borrowed [`crate::steam::Game`] into a [`StoreKey::Steam`]-keyed
    /// [`InstalledGame`].
    fn from(game: &crate::steam::Game) -> Self {
        Self::steam(game.appid, game.name.clone(), game.install_dir.clone())
    }
}

/// Per-store adapter interface owning game discovery and launch-wrapper management (`#437`,
/// rulings 55, 76 & 77).
pub trait Store: Sync {
    /// Lowercase store identifier matching [`crate::recipes::STORES`] (for example `"steam"`).
    fn id(&self) -> &'static str;

    /// Scans `paths` and returns every fully installed game belonging to this store.
    fn installed_games(&self, paths: &EnginePaths) -> Result<Vec<InstalledGame>, ApiError>;

    /// Attaches the `flat3d-run` launch wrapper to `key` in this store's launcher configuration
    /// and records reversible recovery metadata in `<data_dir>/undo/`.
    fn add_wrapper(&self, paths: &EnginePaths, key: &StoreKey) -> Result<(), ApiError>;

    /// Removes the `flat3d-run` launch wrapper from `key` in this store's launcher configuration.
    fn remove_wrapper(&self, paths: &EnginePaths, key: &StoreKey) -> Result<(), ApiError>;
}
