//! Pure set-diffing and eligibility logic for Steam's `"3D Ready"` library collection.
//!
//! # Architectural Role & Steam Integration
//! In SteamOS Game Mode, Decky's TypeScript front-end can read and mutate Steam library
//! collections through `SteamClient` / `collectionStore`, whereas the Rust engine owns catalog
//! discovery and recipe readiness status. To keep TypeScript thin and deterministic:
//! 1. Decky passes the current app IDs in Steam's `"3D Ready"` collection to
//!    `flat3d-inject collection --current 2651280,502500 --json`.
//! 2. [`three_d_ready_appids`] selects installed games with a validated recipe whose status is
//!    `"works-now"`.
//! 3. [`collection_diff`] computes the minimal sorted `add` and `remove` sets serialized in
//!    [`crate::api::CollectionPlan`], which Decky applies to `collectionStore` only when non-empty.
//!
//! Desktop Mode (`crates/app`) calls these functions directly in Rust to show `"3D Ready"` counts.

use std::collections::BTreeSet;

use crate::api::Game;

/// Canonical display title (`"3D Ready"`) of the managed Steam library collection.
pub const COLLECTION_NAME: &str = "3D Ready";

/// Minimal delta (`add` and `remove` sets) transforming a caller's `current` Steam collection
/// snapshot into the engine's `wanted` `"3D Ready"` set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionDiff {
    /// Qualifying Steam `appid`s absent from `current`, sorted ascending and deduplicated.
    pub add: Vec<u32>,
    /// Stale Steam `appid`s present in `current` that are no longer in `wanted`, sorted ascending
    /// and deduplicated.
    pub remove: Vec<u32>,
}

/// Computes the sorted, deduplicated list of Steam `appid`s eligible for the `"3D Ready"`
/// collection.
///
/// A game qualifies iff `g.has_recipe` is `true` and `g.status == "works-now"`, ensuring
/// `"build"`, `"likely"`, `"not-safe"`, `"wont-work"`, and `"untested"` titles never clutter the
/// user's `"3D Ready"` shelf in Game Mode.
pub fn three_d_ready_appids(games: &[Game]) -> Vec<u32> {
    let set: BTreeSet<u32> = games
        .iter()
        .filter(|g| g.status == "works-now" && g.has_recipe)
        .map(|g| g.appid)
        .collect();
    set.into_iter().collect()
}

/// Computes the symmetric difference `(wanted \ current, current \ wanted)` between two `appid`
/// slices.
///
/// Both `current` and `wanted` may arrive unsorted or contain duplicates; collecting through
/// [`BTreeSet`] normalizes both `add` and `remove` into strictly ascending, duplicate-free vectors.
pub fn collection_diff(current: &[u32], wanted: &[u32]) -> CollectionDiff {
    let have: BTreeSet<u32> = current.iter().copied().collect();
    let want: BTreeSet<u32> = wanted.iter().copied().collect();
    CollectionDiff {
        add: want.difference(&have).copied().collect(),
        remove: have.difference(&want).copied().collect(),
    }
}
