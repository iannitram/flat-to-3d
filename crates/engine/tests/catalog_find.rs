//! Unified `StoreKey`-based recipe lookup tests (`recipes::find_recipe`, `#437`).

use flat3d_inject::recipes::{find_recipe, StoreKey};
use std::path::PathBuf;

fn dir(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("flat3d-catalog-{name}-{}", std::process::id()))
}

#[test]
fn exact_then_sorted_dashed_then_first_directory_and_missing_dir_skip() {
    let root = dir("lookup");
    let _ = std::fs::remove_dir_all(&root);
    let first = root.join("first");
    let second = root.join("second");
    std::fs::create_dir_all(&first).unwrap();
    std::fs::create_dir_all(&second).unwrap();
    std::fs::write(first.join("7-z.recipe"), "z").unwrap();
    std::fs::write(first.join("7-a.recipe"), "a").unwrap();
    std::fs::write(first.join("7.recipe"), "exact").unwrap();
    std::fs::write(second.join("7.recipe"), "second").unwrap();
    let missing = root.join("missing");
    let key = StoreKey::Steam(7);
    let (path, text) = find_recipe(&[missing, first.clone(), second], &key)
        .unwrap()
        .unwrap();
    assert_eq!(path, first.join("7.recipe"));
    assert_eq!(text, "exact");
    std::fs::remove_file(path).unwrap();
    let (path, text) = find_recipe(std::slice::from_ref(&first), &key)
        .unwrap()
        .unwrap();
    assert_eq!(path, first.join("7-a.recipe"));
    assert_eq!(text, "a");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn non_steam_store_key_resolves_by_store_key_line_with_directory_shadowing() {
    let root = dir("epic-lookup");
    let _ = std::fs::remove_dir_all(&root);
    let first = root.join("first");
    let second = root.join("second");
    std::fs::create_dir_all(&first).unwrap();
    std::fs::create_dir_all(&second).unwrap();
    std::fs::write(
        first.join("epic-alan-wake-2.recipe"),
        "name: First\nstore-key: epic:AlanWake2\n",
    )
    .unwrap();
    std::fs::write(
        second.join("epic-alan-wake-2.recipe"),
        "name: Second\nstore-key: epic:AlanWake2\n",
    )
    .unwrap();

    let key = StoreKey::Epic("AlanWake2".into());
    let (path, text) = find_recipe(&[first.clone(), second.clone()], &key)
        .unwrap()
        .unwrap();
    assert_eq!(path, first.join("epic-alan-wake-2.recipe"));
    assert!(text.contains("name: First"));

    std::fs::remove_file(path).unwrap();
    let (path, text) = find_recipe(&[first, second.clone()], &key)
        .unwrap()
        .unwrap();
    assert_eq!(path, second.join("epic-alan-wake-2.recipe"));
    assert!(text.contains("name: Second"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn no_match_returns_none() {
    let root = dir("empty");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    assert_eq!(
        find_recipe(std::slice::from_ref(&root), &StoreKey::Steam(99)).unwrap(),
        None
    );
    assert_eq!(
        find_recipe(
            std::slice::from_ref(&root),
            &StoreKey::Epic("Missing".into())
        )
        .unwrap(),
        None
    );
    let _ = std::fs::remove_dir_all(root);
}
