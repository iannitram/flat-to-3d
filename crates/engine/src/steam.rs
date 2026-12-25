//! Modular Steam library scanner, VDF codec, `localconfig.vdf` launch-option splicer, and
//! [`SteamStore`] adapter (`#436`, `#437`).
//!
//! # Submodule Responsibilities
//! - [`library`]: `libraryfolders.vdf` multi-drive enumeration, `appmanifest_*.acf` parsing,
//!   [`installed_games`], [`library_of`], and cross-library Proton [`compatdata`] resolution.
//! - [`vdf`]: Valve KeyValues lexer, bounded recursive-descent parser, byte-span scanner, and
//!   two-escape string encoder/decoder.
//! - [`localconfig`]: byte-preserving `userdata/*/config/localconfig.vdf` launch-option reading,
//!   `flat3d-run` insertion, and [`remove_recorded_wrapper`] uninstall splicing.
//! - [`SteamStore`]: [`crate::store::Store`] implementation bridging Steam discovery and
//!   `localconfig.vdf` launch-wrapper management into the store-neutral [`crate::store`] seam.

pub mod cef;
pub mod library;
pub mod localconfig;
pub mod screenshots;
pub mod vdf;

pub use library::{compatdata, installed_games, library_of, Game, DEFAULT_STEAM_ROOT};
pub use localconfig::{
    add_wrapper_to_localconfig, launch_options_in_localconfig, remove_recorded_wrapper,
};

use crate::api::ApiError;
use crate::launch_options::{self, LaunchRecord, LAUNCH_RECORD_VERSION};
use crate::paths::EnginePaths;
use crate::recipes::StoreKey;
use crate::store::{InstalledGame, Store};
use crate::undo::{self, JournalEntry};
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

/// [`Store`] adapter for Valve Steam on Linux/SteamOS (`#437`).
#[derive(Debug, Clone, Copy, Default)]
pub struct SteamStore;

/// Static [`SteamStore`] singleton registered in [`crate::store::STORES`].
pub static STEAM_STORE: SteamStore = SteamStore;

impl Store for SteamStore {
    /// Returns `"steam"`, matching [`crate::recipes::STORES`] and `steam:<appid>` store keys.
    fn id(&self) -> &'static str {
        "steam"
    }

    /// Scans `<HOME>/.local/share/Steam/steamapps/libraryfolders.vdf` and all mounted Steam
    /// libraries, projecting each [`Game`] into a [`StoreKey::Steam`]-keyed [`InstalledGame`].
    fn installed_games(&self, paths: &EnginePaths) -> Result<Vec<InstalledGame>, ApiError> {
        let steam_root = paths.home.join(DEFAULT_STEAM_ROOT);
        let games = installed_games(&steam_root).map_err(|error| {
            let vdf = steam_root.join("steamapps").join("libraryfolders.vdf");
            ApiError::new("io", &format!("{}: {error}", vdf.display()))
        })?;
        Ok(games.into_iter().map(InstalledGame::from).collect())
    }

    /// Attaches `<HOME>/.local/bin/flat3d-run` to `appid`'s `"LaunchOptions"` across every Steam
    /// user profile's `userdata/*/config/localconfig.vdf` and records `(before, applied)` in
    /// `<data_dir>/undo/<appid>.txt`.
    fn add_wrapper(&self, paths: &EnginePaths, key: &StoreKey) -> Result<(), ApiError> {
        let StoreKey::Steam(appid) = key else {
            return Err(ApiError::new(
                "refused",
                &format!("store key {key} is not a Steam appid"),
            ));
        };
        let configs = user_localconfigs(paths)?;
        if configs.is_empty() {
            return Err(ApiError::new(
                "not-found",
                "no Steam localconfig.vdf found under userdata/",
            ));
        }
        let wrapper = paths.wrapper_bin().to_string_lossy().into_owned();
        let mut recorded: Option<LaunchRecord> = None;
        for config in configs {
            let current = fs::read_to_string(&config)
                .map_err(|e| ApiError::new("io", &format!("{}: {e}", config.display())))?;
            let (updated, record) = add_wrapper_to_localconfig(&current, *appid, &wrapper)
                .map_err(|e| ApiError::new("io", &format!("{}: {e}", config.display())))?;
            if let Some(updated) = updated {
                if recorded.is_none() {
                    launch_options::save_record(
                        &paths.data,
                        *appid,
                        &record.before,
                        &record.applied,
                    )?;
                    recorded = Some(record);
                }
                crate::fsx::write_atomic(&config, updated.as_bytes())
                    .map_err(|e| ApiError::new("io", &format!("{}: {e}", config.display())))?;
            }
        }
        Ok(())
    }

    /// Removes `flat3d-run` from `appid`'s `"LaunchOptions"` across every Steam user profile's
    /// `userdata/*/config/localconfig.vdf` and clears any recorded `LaunchOptions` entry from
    /// `<data_dir>/undo/<appid>.txt`.
    fn remove_wrapper(&self, paths: &EnginePaths, key: &StoreKey) -> Result<(), ApiError> {
        let StoreKey::Steam(appid) = key else {
            return Err(ApiError::new(
                "refused",
                &format!("store key {key} is not a Steam appid"),
            ));
        };
        let record = launch_options::read_record(&paths.data, *appid)
            .map_err(|e| ApiError::new("command-failed", &e))?
            .unwrap_or(LaunchRecord {
                version: LAUNCH_RECORD_VERSION,
                before: String::new(),
                applied: String::new(),
            });
        for config in user_localconfigs(paths)? {
            let current = fs::read_to_string(&config)
                .map_err(|e| ApiError::new("io", &format!("{}: {e}", config.display())))?;
            if let Some(updated) = remove_recorded_wrapper(&current, *appid, &record)
                .map_err(|e| ApiError::new("io", &format!("{}: {e}", config.display())))?
            {
                crate::fsx::write_atomic(&config, updated.as_bytes())
                    .map_err(|e| ApiError::new("io", &format!("{}: {e}", config.display())))?;
            }
        }
        let journal_path = undo::record_path_keyed(&paths.data, key);
        if journal_path.exists() {
            let mut journal = undo::read_journal_keyed(&paths.data, key)?;
            journal
                .entries
                .retain(|entry| !matches!(entry, JournalEntry::LaunchOptions { .. }));
            if journal.has_route_changes() {
                undo::write_journal(&paths.data, &journal)?;
            } else {
                fs::remove_file(&journal_path).map_err(|e| {
                    ApiError::new("io", &format!("{}: {e}", journal_path.display()))
                })?;
                if let Some(undo_dir) = journal_path.parent() {
                    let _ = fs::remove_dir(undo_dir);
                }
            }
        }
        Ok(())
    }
}

/// Enumerates existing `<HOME>/.local/share/Steam/userdata/*/config/localconfig.vdf` files in
/// deterministic path order.
fn user_localconfigs(paths: &EnginePaths) -> Result<Vec<PathBuf>, ApiError> {
    let userdata = paths.home.join(DEFAULT_STEAM_ROOT).join("userdata");
    let entries = match fs::read_dir(&userdata) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(ApiError::new("io", &format!("{}: {e}", userdata.display()))),
    };
    let mut configs = Vec::new();
    for entry in entries {
        let entry =
            entry.map_err(|e| ApiError::new("io", &format!("{}: {e}", userdata.display())))?;
        let config = entry.path().join("config").join("localconfig.vdf");
        if config.is_file() {
            configs.push(config);
        }
    }
    configs.sort();
    Ok(configs)
}
