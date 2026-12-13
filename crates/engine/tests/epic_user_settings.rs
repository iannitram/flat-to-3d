//! Proton `user_settings.py` marker-block splice and undo for Epic store games (`#437`).

use flat3d_inject::epic_user_settings::{
    apply, begin_marker, end_marker, shared_backup_path, three_d_env, undo, user_settings_path,
    Applied,
};
use flat3d_inject::injectors::{ensure_applied_in, RouteEnv};
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::recipes::{self, StoreKey};
use flat3d_inject::store::InstalledGame;
use flat3d_inject::testing::FakeRunner;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

const APP: &str = "dc9d2e595d0e4650b35d659f90d41059";
const OTHER_APP: &str = "0123456789abcdef0123456789abcdef";
const EXISTING: &str = "user_settings = {'WINEDEBUG': '-all'}\n";

fn fresh(name: &str) -> EnginePaths {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("epic-us-{name}"));
    let _ = fs::remove_dir_all(&dir);
    let home = dir.join("home");
    let rt = dir.join("runtime");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&rt).unwrap();
    let env = BTreeMap::from([
        ("HOME".into(), home.to_string_lossy().into()),
        ("XDG_RUNTIME_DIR".into(), rt.to_string_lossy().into()),
    ]);
    EnginePaths::from_env(&env, 1000).unwrap()
}

fn recipe_text(app: &str) -> String {
    format!(
        "name: Alan Wake 2\nstereo-status: works-now\nroute: aw2\nstereo-route: aw2 view hook\n\
         stereo-engine: northlight\nstereo-api: dx12\nstereo-mod: none\nstereo-free: yes\n\
         stereo-safe: yes\nstereo-checked: 2026-11-17\nstore-key: epic:{app}\nexe: AlanWake2.exe\n"
    )
}

#[test]
fn apply_and_undo_restore_existing_user_settings_byte_for_byte() {
    let paths = fresh("roundtrip");
    let file = user_settings_path(&paths.home);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, EXISTING).unwrap();

    let text = recipe_text(APP);
    let recipe = recipes::parse_recipe_keyed(StoreKey::Epic(APP.into()), &text).unwrap();
    let settings = recipes::route_settings(&text);
    let game = InstalledGame {
        key: StoreKey::Epic(APP.into()),
        name: "Alan Wake 2".into(),
        install_dir: PathBuf::new(),
    };
    ensure_applied_in(
        &game,
        &recipe,
        &settings,
        &paths,
        &mut FakeRunner::new(),
        &BTreeMap::new(),
    )
    .unwrap();
    let content = fs::read_to_string(&file).unwrap();
    assert!(content.contains(&begin_marker(APP)));
    assert!(content.contains(&end_marker(APP)));
    assert!(shared_backup_path(&paths.data).exists());

    undo(&paths, APP).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), EXISTING);
    assert!(!shared_backup_path(&paths.data).exists());
}

#[test]
fn two_epic_blocks_share_one_origin_until_both_are_undone() {
    let paths = fresh("two-blocks");
    let env = three_d_env("aw2", &RouteEnv::default());
    assert_eq!(
        apply(&paths, APP, "AlanWake2.exe", &env).unwrap(),
        Applied::Added
    );
    assert_eq!(
        apply(&paths, APP, "AlanWake2.exe", &env).unwrap(),
        Applied::AlreadyThere
    );
    assert_eq!(
        apply(&paths, OTHER_APP, "Other.exe", &env).unwrap(),
        Applied::Added
    );
    undo(&paths, APP).unwrap();
    assert!(user_settings_path(&paths.home).exists());
    undo(&paths, OTHER_APP).unwrap();
    assert!(!user_settings_path(&paths.home).exists());
}
