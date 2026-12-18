//! Tests for exact route lookup (`find_route`) and `check_injectable` refusals (`#41`, `#298`,
//! `#433`, `#434`, `#441`, `#448`, rulings 74 & 77).

use flat3d_inject::injectors::{check_injectable, find_route, ROUTES};
use flat3d_inject::recipes::Recipe;

fn recipe(route_id: Option<&str>, stereo_route: &str, status: &str, safe: &str) -> Recipe {
    Recipe {
        appid: 2651280,
        name: "Marvel's Spider-Man 2".into(),
        status: status.into(),
        route_id: route_id.map(str::to_string),
        route: stereo_route.into(),
        engine: "custom".into(),
        api: "dx12".into(),
        mod_url: "none".into(),
        free: "yes".into(),
        safe: safe.into(),
        checked: "2026-10-31".into(),
        depth: Default::default(),
    }
}

#[test]
fn registered_routes_resolve_by_exact_id_only() {
    assert_eq!(
        ROUTES.iter().map(|r| r.id()).collect::<Vec<_>>(),
        vec![
            "uevr",
            "geo11",
            "aw2",
            "sm2vr-sbs",
            "decima",
            "glacier",
            "ac7-sbs",
            "mafia",
            "alters",
        ]
    );
    for id in [
        "uevr",
        "geo11",
        "aw2",
        "sm2vr-sbs",
        "decima",
        "glacier",
        "ac7-sbs",
        "mafia",
        "alters",
    ] {
        assert_eq!(find_route(id).map(|r| r.id()), Some(id));
    }
    for bad in [
        "UEVR",
        "uevr + vrto3d",
        "geo-11",
        "Geo-11 + game fix",
        "Alan Wake 2 stereo proxy",
        "sm2vr",
        "build: fork of sm2vr, full sbs 3840x1080",
        "Decima",
        "build: decima camera hook, full sbs 3840x1080",
        "Glacier",
        "build: glacier dummy vr device stereo3d, full sbs 3840x1080",
        "ac7",
        "build: ue4 stereorenderingdevice hook, full sbs 3840x1080",
        "build: port spidy stereo screen",
        "port",
        "none",
        "",
    ] {
        assert!(find_route(bad).is_none(), "unexpected match for {bad:?}");
    }
}

#[test]
fn a_safe_works_now_recipe_with_an_exact_route_is_injectable() {
    for id in [
        "uevr",
        "geo11",
        "aw2",
        "sm2vr-sbs",
        "decima",
        "glacier",
        "ac7-sbs",
        "mafia",
        "alters",
    ] {
        assert_eq!(
            check_injectable(&recipe(Some(id), "any description", "works-now", "yes")),
            Ok(()),
            "expected route {id:?} to be injectable"
        );
    }
}

#[test]
fn stereo_route_never_chooses_a_route_when_route_id_is_missing() {
    for desc in [
        "uevr",
        "geo-11",
        "aw2",
        "sm2vr-sbs",
        "decima",
        "glacier",
        "ac7-sbs",
        "mafia",
        "alters",
        "build: port spidy stereo screen",
        "none",
    ] {
        let r = recipe(None, desc, "works-now", "yes");
        assert_eq!(
            check_injectable(&r),
            Err("Marvel's Spider-Man 2 has no stereo route (route is \"none\")".to_string()),
            "stereo-route {desc:?} must not activate 3D"
        );
    }
}

#[test]
fn an_unsafe_recipe_is_refused_with_this_message() {
    let r = recipe(Some("uevr"), "uevr", "works-now", "no");
    assert_eq!(
        check_injectable(&r),
        Err("Marvel's Spider-Man 2 is not safe to inject (stereo-safe is \"no\")".to_string())
    );
}

#[test]
fn a_recipe_that_is_not_works_now_is_refused_with_this_message() {
    let r = recipe(Some("uevr"), "uevr", "likely", "yes");
    assert_eq!(
        check_injectable(&r),
        Err("Marvel's Spider-Man 2 is not works-now (stereo-status is \"likely\")".to_string())
    );
}

#[test]
fn an_unknown_route_id_is_refused_naming_that_id() {
    let r = recipe(Some("bogus"), "uevr", "works-now", "yes");
    assert_eq!(
        check_injectable(&r),
        Err("Marvel's Spider-Man 2 has no stereo route (route is \"bogus\")".to_string())
    );
}

#[test]
fn unsafe_is_reported_before_status_and_status_before_route() {
    let both = recipe(None, "none", "build", "no");
    assert!(check_injectable(&both).unwrap_err().contains("not safe"));
    let status_and_route = recipe(None, "none", "build", "yes");
    assert!(check_injectable(&status_and_route)
        .unwrap_err()
        .contains("not works-now"));
}
