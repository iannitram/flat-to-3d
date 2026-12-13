//! Shipped `recipes/*.recipe` validation gate verifying schema, `route:` registration, route
//! settings, and `packaging/pins` availability on `works-now` recipes (`#433`, `#434`, `#437`).

use flat3d_inject::injectors::fetch::{self, FetchError, Pin};
use flat3d_inject::injectors::{check_injectable, find_route};
use flat3d_inject::recipes::{
    check_route_settings, find_recipe, load_recipes_keyed, route_settings, RouteSettings, STORES,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn pin_refs(route_id: Option<&str>, settings: &RouteSettings) -> Vec<String> {
    route_id
        .and_then(find_route)
        .map(|handler| handler.pins_to_fetch(settings))
        .unwrap_or_default()
}

fn missing_pins(refs: &[String], pins: &BTreeMap<String, Pin>) -> Vec<String> {
    refs.iter()
        .filter(|key| matches!(fetch::pin_in(pins, key), Err(FetchError::UnknownKey(_))))
        .cloned()
        .collect()
}

fn pin_settings(route_id: Option<&str>, settings: &RouteSettings) -> Vec<(&'static str, String)> {
    let refs = pin_refs(route_id, settings);
    refs.into_iter()
        .map(|pin| {
            let setting = match route_id {
                Some("uevr") if settings.get("uevr-profile").is_some_and(|key| key == &pin) => {
                    "uevr-profile"
                }
                Some("geo11") if settings.get("geo11-fix").is_some_and(|key| key == &pin) => {
                    "geo11-fix"
                }
                _ => "route",
            };
            (setting, pin)
        })
        .collect()
}

#[test]
fn every_repo_recipe_loads() {
    if let Err(error) = load_recipes_keyed(&root().join("recipes")) {
        panic!("recipes/*.recipe: {error}; fix the named recipe");
    }
}

#[test]
fn file_names_are_appid_or_store_slug() {
    let dir = root().join("recipes");
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "recipe") {
            let file = path.file_name().unwrap().to_string_lossy();
            let stem = file.strip_suffix(".recipe").unwrap_or("");
            let valid = stem.split_once('-').is_some_and(|(prefix, slug)| {
                let valid_prefix = !prefix.is_empty()
                    && (prefix.bytes().all(|byte| byte.is_ascii_digit())
                        || STORES.contains(&prefix));
                valid_prefix
                    && !slug.is_empty()
                    && slug.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
                    })
            });
            assert!(
                valid,
                "recipes/{file}: name must be <appid-or-store>-<slug>.recipe (slug is a-z, 0-9, -); rename it"
            );
        }
    }
}

#[test]
fn works_now_recipes_are_injectable() {
    let dir = root().join("recipes");
    let loaded = load_recipes_keyed(&dir)
        .unwrap_or_else(|error| panic!("recipes/*.recipe: {error}; fix the named recipe"));
    let pins = fetch::parse_pins(fetch::PINS);
    for (key, recipe) in loaded
        .iter()
        .filter(|(_, recipe)| recipe.status == "works-now")
    {
        let (path, text) = find_recipe(std::slice::from_ref(&dir), key)
            .unwrap()
            .unwrap_or_else(|| panic!("recipes/{key}: source file missing; restore recipe"));
        let file = path.file_name().unwrap().to_string_lossy();
        if let Err(error) = check_injectable(recipe) {
            panic!("recipes/{file}: {error}; fix stereo status, safety or route");
        }
        let settings = route_settings(&text);
        let route_id = recipe.route_id.as_deref();
        if let Err(error) = check_route_settings(route_id, &settings) {
            panic!("recipes/{file}: {error}; fix the route settings");
        }

        let refs = pin_refs(route_id, &settings);
        let missing = missing_pins(&refs, &pins);
        let settings_with_pins = pin_settings(route_id, &settings);
        if let Some(pin_key) = missing.first() {
            let setting = settings_with_pins
                .iter()
                .find(|(_, pin)| pin == pin_key)
                .map_or("route", |(setting, _)| *setting);
            panic!("recipes/{file}: {setting} names pin {pin_key}, which packaging/pins does not hold as a fetch:auto key; fix the key or add the pin (WP-02)");
        }
        for (setting, pin_key) in settings_with_pins {
            match fetch::pin_in(&pins, &pin_key) {
                Ok(_) => {}
                Err(FetchError::TbdAtPin(_)) => panic!(
                    "recipes/{file}: {setting} pin {pin_key} is TBD-at-pin; run packaging/pin.sh {pin_key}"
                ),
                Err(error) => {
                    panic!("recipes/{file}: {setting} pin {pin_key} is unusable ({error}); fix the pin")
                }
            }
        }
    }
}
