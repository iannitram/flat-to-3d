//! Per-route `.recipe` setting extraction and `RouteHandler` validation tests (`#433`, `#434`).

use flat3d_inject::recipes::{check_route_settings, route_settings, RouteSettings, EPIC_EXE_KEY};

fn one(key: &str, value: &str) -> RouteSettings {
    [(key.to_string(), value.to_string())].into_iter().collect()
}

#[test]
fn uevr_value_rules_accept_valid_values_and_refuse_bad_values() {
    for (key, good, bad) in [
        ("uevr-exe", "Game.exe", "   "),
        ("uevr-rendering", "native", "fast"),
        ("uevr-2d-screen", "yes", "true"),
        ("uevr-native-stereo-fix", "no", "maybe"),
        ("uevr-delay", "120", "121"),
        ("uevr-profile", "ac7-profile", "Bad_Key"),
    ] {
        let mut valid = one("uevr-exe", "Game.exe");
        valid.insert(key.into(), good.into());
        assert!(check_route_settings(Some("uevr"), &valid).is_ok(), "{key}");
        let mut invalid = one("uevr-exe", "Game.exe");
        invalid.insert(key.into(), bad.into());
        assert!(
            check_route_settings(Some("uevr"), &invalid).is_err(),
            "{key}"
        );
    }
    assert!(check_route_settings(Some("uevr"), &RouteSettings::new()).is_err());
}

#[test]
fn geo11_value_rules_accept_valid_values_and_refuse_bad_values() {
    for (key, good, bad) in [
        ("geo11-fix", "geo11", "Geo11"),
        ("geo11-exe", "Game.exe", ""),
        ("geo11-layout", "sbs_reversed", "reverse"),
        ("geo11-separation", "100", "101"),
        ("geo11-convergence", "0.25", "0"),
        ("geo11-d3dx", "d3d11.dll=geo11.dll", "broken"),
        (
            "geo11-remove-first",
            "dxgi.dll;bin/d3d11.dll",
            "../outside.dll",
        ),
    ] {
        let mut valid = one("geo11-fix", "geo11");
        valid.insert("geo11-exe".into(), "Game.exe".into());
        valid.insert(key.into(), good.into());
        assert!(check_route_settings(Some("geo11"), &valid).is_ok(), "{key}");
        let mut invalid = one("geo11-fix", "geo11");
        invalid.insert("geo11-exe".into(), "Game.exe".into());
        invalid.insert(key.into(), bad.into());
        assert!(
            check_route_settings(Some("geo11"), &invalid).is_err(),
            "{key}"
        );
    }
    assert!(check_route_settings(Some("geo11"), &one("geo11-fix", "geo11")).is_err());
}

#[test]
fn unknown_keys_unknown_routes_and_routeless_settings_are_refused() {
    let mut unknown = one("uevr-exe", "Game.exe");
    unknown.insert("uevr-x".into(), "x".into());
    assert!(check_route_settings(Some("uevr"), &unknown).is_err());

    let mut typo = one("uevr-exe", "Game.exe");
    typo.insert("stray-typo".into(), "1".into());
    assert!(check_route_settings(Some("uevr"), &typo).is_err());

    assert!(check_route_settings(None, &RouteSettings::new()).is_ok());
    assert!(check_route_settings(None, &one("stray-key", "x")).is_err());
    assert!(check_route_settings(Some("aw2"), &RouteSettings::new()).is_ok());
    assert!(check_route_settings(Some("aw2"), &one("aw2-extra", "x")).is_err());
    assert!(check_route_settings(Some("bogus"), &RouteSettings::new()).is_err());
}

#[test]
fn route_settings_drops_core_keys_route_store_key_and_comments_and_strips_quotes() {
    let settings = route_settings(
        "# comment\nname: Game\nroute: uevr\nstore-key: steam:42\nstereo-route: uevr\n\
         exe: \"Game.exe\"\nuevr-exe: \"Game.exe\"\nuevr-profile: \"profile-one\"\n",
    );
    assert_eq!(settings.len(), 3);
    assert_eq!(settings[EPIC_EXE_KEY], "Game.exe");
    assert_eq!(settings["uevr-exe"], "Game.exe");
    assert_eq!(settings["uevr-profile"], "profile-one");
    assert!(!settings.contains_key("name"));
    assert!(!settings.contains_key("route"));
    assert!(!settings.contains_key("store-key"));
    assert!(check_route_settings(Some("uevr"), &settings).is_ok());
}
