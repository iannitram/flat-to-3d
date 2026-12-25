//! Tests for the `"3D Ready"` set (`three_d_ready_appids`) and collection diff (`#432`, `#433`,
//! `#434`, M30).

use flat3d_inject::api::Game;
use flat3d_inject::collection::{
    collection_diff, three_d_ready_appids, CollectionDiff, COLLECTION_NAME,
};
use flat3d_inject::recipes::{Recipe, StoreKey};
use flat3d_inject::switches::Settings;
use std::collections::{BTreeMap, BTreeSet};

fn g(appid: u32, status: &str, has_recipe: bool) -> Game {
    Game {
        appid,
        store_key: format!("steam:{appid}"),
        name: format!("G{appid}"),
        install_dir: format!("/g/{appid}"),
        status: status.into(),
        has_recipe,
    }
}

fn r(appid: u32, status: &str, route_id: Option<&str>, safe: &str) -> (StoreKey, Recipe) {
    (
        StoreKey::Steam(appid),
        Recipe {
            appid,
            name: format!("G{appid}"),
            status: status.into(),
            route_id: route_id.map(str::to_string),
            route: "uevr".into(),
            engine: "custom".into(),
            api: "dx12".into(),
            mod_url: "none".into(),
            free: "yes".into(),
            safe: safe.into(),
            checked: "2026-12-11".into(),
            depth: Default::default(),
        },
    )
}

fn settings(off: &[u32]) -> Settings {
    Settings {
        off: BTreeSet::from_iter(off.iter().copied()),
        ..Default::default()
    }
}

fn d(add: &[u32], remove: &[u32]) -> CollectionDiff {
    CollectionDiff {
        add: add.to_vec(),
        remove: remove.to_vec(),
    }
}

#[test]
fn only_injectable_works_now_games_with_switch_on_count_sorted() {
    let games = vec![
        g(30, "works-now", true),
        g(10, "works-now", true),
        g(20, "likely", true),
        g(40, "untested", false),
        g(50, "not-safe", true),
        g(60, "build", true),
        g(70, "works-now", false),
        g(80, "works-now", true), // unsafe
        g(90, "works-now", true), // no route (even though stereo-route is "uevr")
    ];
    let recipes = BTreeMap::from([
        r(30, "works-now", Some("geo11"), "yes"),
        r(10, "works-now", Some("uevr"), "yes"),
        r(20, "likely", Some("uevr"), "yes"),
        r(50, "not-safe", Some("uevr"), "no"),
        r(60, "build", None, "yes"),
        r(80, "works-now", Some("uevr"), "no"),
        r(90, "works-now", None, "yes"),
    ]);
    assert_eq!(
        three_d_ready_appids(&games, &recipes, &settings(&[])),
        vec![10, 30]
    );
    // Turning game 10's 3D switch off drops it from "3D Ready".
    assert_eq!(
        three_d_ready_appids(&games, &recipes, &settings(&[10])),
        vec![30]
    );
    assert!(three_d_ready_appids(&games, &recipes, &settings(&[10, 30])).is_empty());
}

#[test]
fn no_repeats_and_an_empty_list() {
    let recipes = BTreeMap::from([r(5, "works-now", Some("uevr"), "yes")]);
    assert_eq!(
        three_d_ready_appids(
            &[g(5, "works-now", true), g(5, "works-now", true)],
            &recipes,
            &settings(&[])
        ),
        vec![5]
    );
    assert!(three_d_ready_appids(&[], &recipes, &settings(&[])).is_empty());
}

#[test]
fn the_diff_adds_what_is_missing_and_removes_what_no_longer_belongs() {
    assert_eq!(collection_diff(&[1, 2, 3], &[3, 4, 2, 5]), d(&[4, 5], &[1]));
}

#[test]
fn the_diff_is_empty_when_they_match_in_any_order() {
    assert_eq!(collection_diff(&[2, 1], &[1, 2]), d(&[], &[]));
}

#[test]
fn the_diff_from_or_to_an_empty_collection() {
    assert_eq!(collection_diff(&[], &[9, 3, 9]), d(&[3, 9], &[]));
    assert_eq!(collection_diff(&[7, 7, 1], &[]), d(&[], &[1, 7]));
}

#[test]
fn the_name() {
    assert_eq!(COLLECTION_NAME, "3D Ready");
}
