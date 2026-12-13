//! Integration tests for the `store` adapter seam (`#437`, rulings 55, 76 & 77):
//! - A mock second `Store` adapter plugs into `catalog_with_stores`, unified `StoreKey` recipe
//!   lookup, `game_rows`, `three_d_ready_appids`, and wrapper attach/remove without editing any
//!   caller.
//! - `SteamStore` scans installed Steam titles and attaches/removes `flat3d-run` in
//!   `localconfig.vdf` with reversible change-journal records.
//! - `EpicStore` returns roadmap-tagged `not-built` errors (`WP-31`) and is skipped cleanly during
//!   default `catalog()` scanning.

#[path = "support/scenes.rs"]
mod scenes;

use flat3d_inject::api::{ApiError, GlassesState};
use flat3d_inject::catalog::{catalog, catalog_with_stores};
use flat3d_inject::collection::three_d_ready_appids;
use flat3d_inject::launch_options;
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::recipes::StoreKey;
use flat3d_inject::rows::game_rows;
use flat3d_inject::steam::launch_options_in_localconfig;
use flat3d_inject::store::{InstalledGame, Store, EPIC_STORE, STEAM_STORE};
use flat3d_inject::switches::Settings;
use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

const STEAM_RECIPE: &str = "\
name: Beta Game
stereo-status: works-now
route: uevr
stereo-route: uevr full sbs
stereo-engine: UE5
stereo-api: dx12
stereo-mod: none
stereo-free: yes
stereo-safe: yes
stereo-checked: 2026-12-12
uevr-exe: BetaGame.exe
";

const EPIC_RECIPE: &str = "\
name: Alan Wake 2
stereo-status: works-now
route: aw2
stereo-route: northlight stereo hook
stereo-engine: northlight
stereo-api: dx12
stereo-mod: none
stereo-free: yes
stereo-safe: yes
stereo-checked: 2026-12-12
store-key: epic:AlanWake2
exe: AlanWake2.exe
";

/// Mock second store adapter proving a non-Steam `Store` plugs into discovery, `StoreKey` recipe
/// joining, UI rows, and wrapper management without modifying any caller (`#437`).
struct FakeSecondStore {
    games: Vec<InstalledGame>,
    wrapped: Mutex<RefCell<Vec<StoreKey>>>,
}

impl FakeSecondStore {
    fn new(games: Vec<InstalledGame>) -> Self {
        Self {
            games,
            wrapped: Mutex::new(RefCell::new(Vec::new())),
        }
    }

    fn wrapped_keys(&self) -> Vec<StoreKey> {
        self.wrapped.lock().unwrap().borrow().clone()
    }
}

impl Store for FakeSecondStore {
    fn id(&self) -> &'static str {
        "epic"
    }

    fn installed_games(&self, _paths: &EnginePaths) -> Result<Vec<InstalledGame>, ApiError> {
        Ok(self.games.clone())
    }

    fn add_wrapper(&self, _paths: &EnginePaths, key: &StoreKey) -> Result<(), ApiError> {
        let guard = self.wrapped.lock().unwrap();
        let mut list = guard.borrow_mut();
        if !list.contains(key) {
            list.push(key.clone());
        }
        Ok(())
    }

    fn remove_wrapper(&self, _paths: &EnginePaths, key: &StoreKey) -> Result<(), ApiError> {
        let guard = self.wrapped.lock().unwrap();
        guard.borrow_mut().retain(|existing| existing != key);
        Ok(())
    }
}

#[test]
fn second_store_adapter_plugs_into_catalog_recipes_rows_and_wrappers_without_caller_edits() {
    let paths = scenes::two_libs_new_vdf("store-seam-two-stores");
    scenes::write_recipe(&paths, "100-beta.recipe", STEAM_RECIPE);
    scenes::write_recipe(&paths, "epic-alan-wake-2.recipe", EPIC_RECIPE);

    let aw2_dir = paths.home.join("EpicGames/AlanWake2");
    let unmapped_dir = paths.home.join("EpicGames/Control2");
    let second_store = FakeSecondStore::new(vec![
        InstalledGame {
            key: StoreKey::Epic("AlanWake2".into()),
            name: "Alan Wake 2".into(),
            install_dir: aw2_dir.clone(),
        },
        InstalledGame {
            key: StoreKey::Epic("Control2".into()),
            name: "Control 2".into(),
            install_dir: unmapped_dir.clone(),
        },
    ]);

    let stores: &[&dyn Store] = &[&STEAM_STORE, &second_store];
    let cat = catalog_with_stores(&paths, stores).unwrap();

    // All 4 titles across both stores appear sorted by case-insensitive title:
    // "Alan Wake 2" (epic:AlanWake2), "alpha game" (steam:200), "Beta Game" (steam:100),
    // "Control 2" (epic:Control2).
    assert_eq!(cat.games.len(), 4);
    assert_eq!(
        cat.games
            .iter()
            .map(|g| (
                g.store_key.as_str(),
                g.appid,
                g.status.as_str(),
                g.has_recipe
            ))
            .collect::<Vec<_>>(),
        vec![
            ("epic:AlanWake2", 0, "works-now", true),
            ("steam:200", 200, "untested", false),
            ("steam:100", 100, "works-now", true),
            ("epic:Control2", 0, "untested", false),
        ]
    );
    assert_eq!(cat.games[0].key(), StoreKey::Epic("AlanWake2".into()));
    assert_eq!(cat.games[2].key(), StoreKey::Steam(100));

    // Both UI presentation functions consume the multi-store catalog without edits:
    // - `game_rows` resolves both `epic:AlanWake2` and `steam:100` as `plays_3d: true`.
    // - `three_d_ready_appids` emits only Steam appids (`[100]`), never pushing `0` for non-Steam.
    let settings = Settings::default();
    let rows = game_rows(
        &cat.games,
        &cat.recipes,
        "all",
        &settings,
        GlassesState::ThreeD,
    );
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].name, "Alan Wake 2");
    assert!(rows[0].plays_3d);
    assert_eq!(rows[1].name, "Beta Game");
    assert!(rows[1].plays_3d);
    assert_eq!(
        three_d_ready_appids(&cat.games, &cat.recipes, &settings),
        vec![100]
    );

    // Wrapper attach & remove work polymorphically through `&dyn Store`.
    let aw2_key = StoreKey::Epic("AlanWake2".into());
    stores[1].add_wrapper(&paths, &aw2_key).unwrap();
    assert_eq!(second_store.wrapped_keys(), vec![aw2_key.clone()]);
    stores[1].remove_wrapper(&paths, &aw2_key).unwrap();
    assert!(second_store.wrapped_keys().is_empty());
}

#[test]
fn steam_store_attaches_and_removes_wrapper_in_localconfig_and_cleans_journal() {
    let paths = scenes::no_steam("steam-store-wrapper");
    let localconfig = paths
        .home
        .join(".local/share/Steam/userdata/1/config/localconfig.vdf");
    fs::create_dir_all(localconfig.parent().unwrap()).unwrap();
    let initial = "// user comment preserved\n\"UserLocalConfigStore\"\n{\n\t\"Software\"\n\t{\n\t\t\"Valve\"\n\t\t{\n\t\t\t\"Steam\"\n\t\t\t{\n\t\t\t\t\"apps\"\n\t\t\t\t{\n\t\t\t\t\t\"2651280\"\n\t\t\t\t\t{\n\t\t\t\t\t\t\"LaunchOptions\"\t\t\"MANGOHUD=1 %command% -nolauncher\"\n\t\t\t\t\t}\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n}\n";
    fs::write(&localconfig, initial).unwrap();

    let key = StoreKey::Steam(2651280);
    STEAM_STORE.add_wrapper(&paths, &key).unwrap();

    let after_add = fs::read_to_string(&localconfig).unwrap();
    let expected_applied = format!(
        "MANGOHUD=1 {} %command% -nolauncher",
        paths.wrapper_bin().display()
    );
    assert_eq!(
        launch_options_in_localconfig(&after_add, 2651280).unwrap(),
        Some(expected_applied.clone())
    );
    assert!(after_add.starts_with("// user comment preserved\n"));

    let saved = launch_options::read_record(&paths.data, 2651280)
        .unwrap()
        .unwrap();
    assert_eq!(saved.before, "MANGOHUD=1 %command% -nolauncher");
    assert_eq!(saved.applied, expected_applied);

    STEAM_STORE.remove_wrapper(&paths, &key).unwrap();
    assert_eq!(fs::read_to_string(&localconfig).unwrap(), initial);
    assert!(!launch_options::record_path(&paths.data, 2651280).exists());
}

#[test]
fn epic_store_returns_tagged_not_built_and_default_catalog_skips_it_cleanly() {
    let paths = scenes::two_libs_new_vdf("epic-store-not-built");
    let epic_key = StoreKey::Epic("AlanWake2".into());

    for err in [
        EPIC_STORE.installed_games(&paths).unwrap_err(),
        EPIC_STORE.add_wrapper(&paths, &epic_key).unwrap_err(),
        EPIC_STORE.remove_wrapper(&paths, &epic_key).unwrap_err(),
    ] {
        assert_eq!(err.code, "not-built");
        assert!(err.message.contains("(WP-31)"), "{}", err.message);
    }

    // Default `catalog(&paths)` queries `store::STORES` (Steam + Epic) and ignores Epic's
    // `not-built` sentinel while still returning Steam's installed games.
    let cat = catalog(&paths).unwrap();
    assert_eq!(cat.games.len(), 2);
    assert_eq!(cat.games[0].store_key, "steam:200");
    assert_eq!(cat.games[1].store_key, "steam:100");
    assert!(cat
        .installed
        .iter()
        .all(|g| g.install_dir != PathBuf::new()));
}
