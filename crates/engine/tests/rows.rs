//! Shared UI `game_rows` presentation tests (`#432`, `#433`, `#434`).

use flat3d_inject::api::{Game, GlassesState};
use flat3d_inject::recipes::{Recipe, StoreKey};
use flat3d_inject::rows::game_rows;
use flat3d_inject::switches::Settings;
use std::collections::{BTreeMap, BTreeSet};

fn g(appid: u32, name: &str, status: &str, has_recipe: bool) -> Game {
    Game {
        appid,
        store_key: format!("steam:{appid}"),
        name: name.into(),
        install_dir: format!("/g/{appid}"),
        status: status.into(),
        has_recipe,
    }
}

fn r(
    appid: u32,
    name: &str,
    status: &str,
    route_id: Option<&str>,
    safe: &str,
) -> (StoreKey, Recipe) {
    (
        StoreKey::Steam(appid),
        Recipe {
            appid,
            name: name.into(),
            status: status.into(),
            route_id: route_id.map(str::to_string),
            route: "descriptive route".into(),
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

fn games() -> Vec<Game> {
    vec![
        g(3, "Untested One", "untested", false),
        g(2, "Control", "likely", true),
        g(1, "ACE COMBAT 7", "works-now", true),
    ]
}

fn recipes() -> BTreeMap<StoreKey, Recipe> {
    BTreeMap::from([
        r(1, "ACE COMBAT 7", "works-now", Some("uevr"), "yes"),
        r(2, "Control", "likely", Some("geo11"), "yes"),
    ])
}

fn settings(off: &[u32]) -> Settings {
    Settings {
        off: BTreeSet::from_iter(off.iter().copied()),
        ..Default::default()
    }
}

#[test]
fn rows_are_sorted_with_label_and_colour() {
    let got = game_rows(
        &games(),
        &recipes(),
        "all",
        &settings(&[]),
        GlassesState::ThreeD,
    );
    assert_eq!(
        got.iter().map(|r| r.appid).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    assert_eq!(
        got.iter()
            .map(|r| r.status_label.as_str())
            .collect::<Vec<_>>(),
        vec!["Works now", "Likely", "Untested"]
    );
    assert_eq!(
        got.iter().map(|r| r.has_recipe).collect::<Vec<_>>(),
        vec![true, true, false]
    );
}

#[test]
fn only_a_works_now_game_with_a_recipe_a_switch_and_glasses_in_3d_plays_in_3d() {
    let got = game_rows(
        &games(),
        &recipes(),
        "all",
        &settings(&[]),
        GlassesState::ThreeD,
    );
    assert_eq!(
        got.iter().map(|r| r.plays_3d).collect::<Vec<_>>(),
        vec![true, false, false]
    );
    assert_eq!(got[0].flat_reason, None);
    assert_eq!(got[1].flat_reason, Some("Status is Likely".into()));
    assert_eq!(got[2].flat_reason, Some("No recipe yet".into()));
}

#[test]
fn switch_off_and_glasses_states_report_unified_reasons() {
    let got = game_rows(
        &games(),
        &recipes(),
        "all",
        &settings(&[1]),
        GlassesState::ThreeD,
    );
    assert_eq!(got[0].flat_reason, Some("3D switch is off".into()));

    let got = game_rows(
        &games(),
        &recipes(),
        "all",
        &settings(&[]),
        GlassesState::NotConnected,
    );
    assert_eq!(got[0].flat_reason, Some("Glasses are not connected".into()));

    let got = game_rows(
        &games(),
        &recipes(),
        "all",
        &settings(&[]),
        GlassesState::Normal,
    );
    assert_eq!(
        got[0].flat_reason,
        Some("Glasses are in normal mode (switch to 3D mode)".into())
    );
    // Static recipe blockers still show even when glasses are unplugged.
    assert_eq!(got[1].flat_reason, Some("Status is Likely".into()));
    assert_eq!(got[2].flat_reason, Some("No recipe yet".into()));
}
