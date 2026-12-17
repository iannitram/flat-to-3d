//! Locked tests for E1d (`api`'s data types), updated for `Game::store_key` in `#437`.

use flat3d_inject::api::{Game, InjectResult, Recipe, StatusReport};
use serde_json::{from_value, json, to_value};

fn sm2_recipe() -> flat3d_inject::recipes::Recipe {
    flat3d_inject::recipes::Recipe {
        appid: 2651280,
        name: "Marvel's Spider-Man 2".into(),
        status: "works-now".into(),
        route_id: None,
        route: "build: port spidy stereo screen".into(),
        engine: "custom".into(),
        api: "dx12".into(),
        mod_url: "https://github.com/IlyaMez/SpidyVR".into(),
        free: "yes".into(),
        safe: "yes".into(),
        checked: "2026-10-31".into(),
        depth: Default::default(),
    }
}

#[test]
fn a_game_has_these_keys() {
    let g = Game {
        appid: 2075800,
        store_key: "steam:2075800".into(),
        name: "STAR WARS Zero Company".into(),
        install_dir: "/opt/steam/steamapps/common/Zero Company".into(),
        status: "works-now".into(),
        has_recipe: true,
    };
    let v = json!({
        "appid": 2075800,
        "store_key": "steam:2075800",
        "name": "STAR WARS Zero Company",
        "install_dir": "/opt/steam/steamapps/common/Zero Company",
        "status": "works-now",
        "has_recipe": true
    });
    assert_eq!(to_value(&g).unwrap(), v);
    assert_eq!(from_value::<Game>(v).unwrap(), g);
}

#[test]
fn a_recipe_copies_every_field_and_has_these_keys() {
    let r = Recipe::from(&sm2_recipe());
    let v = json!({"appid": 2651280, "name": "Marvel's Spider-Man 2", "status": "works-now",
        "route": "build: port spidy stereo screen", "engine": "custom", "api": "dx12",
        "mod_url": "https://github.com/IlyaMez/SpidyVR", "free": "yes", "safe": "yes",
        "checked": "2026-10-31"});
    assert_eq!(to_value(&r).unwrap(), v);
    assert_eq!(from_value::<Recipe>(v).unwrap(), r);
}

#[test]
fn a_status_report_has_glasses_and_message() {
    let r = StatusReport {
        glasses: "3d".into(),
        message: "Glasses in 3D mode (3840x1080)".into(),
    };
    let v = json!({"glasses": "3d", "message": "Glasses in 3D mode (3840x1080)"});
    assert_eq!(to_value(&r).unwrap(), v);
    assert_eq!(from_value::<StatusReport>(v).unwrap(), r);
}

#[test]
fn an_inject_result_has_these_keys() {
    let r = InjectResult {
        appid: 2651280,
        route: "build: port spidy stereo screen".into(),
        launched: true,
        summary: "launch options set, game started".into(),
    };
    let v = json!({"appid": 2651280, "route": "build: port spidy stereo screen",
        "launched": true, "summary": "launch options set, game started"});
    assert_eq!(to_value(&r).unwrap(), v);
    assert_eq!(from_value::<InjectResult>(v).unwrap(), r);
}
