//! Integration tests for Mafia: The Old Country (`route: mafia`, `#500`, `#522`).

use flat3d_inject::injectors::mafia::{self, MafiaSettings, DEFAULT_EXE_DIR, PLUGIN_REL_PATH};
use flat3d_inject::injectors::{ensure_applied, find_route, RouteHandler};
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::recipes::{check_route_settings, load_recipes_keyed, RouteSettings, StoreKey};
use flat3d_inject::store::InstalledGame;
use flat3d_inject::testing::FakeRunner;
use flat3d_inject::undo::undo_game;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("flat3d-mafia-{label}-{nanos}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn mafia_recipe_loads_as_works_now_with_mafia_route() {
    let repo_recipes = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../recipes");
    let loaded = load_recipes_keyed(&repo_recipes).unwrap();
    let rec = loaded
        .get(&StoreKey::Steam(1941540))
        .expect("Mafia: The Old Country recipe must exist");
    assert_eq!(rec.name, "Mafia: The Old Country");
    assert_eq!(rec.status, "works-now");
    assert_eq!(rec.route_id.as_deref(), Some("mafia"));
    assert_eq!(rec.engine, "unreal");
    assert_eq!(rec.api, "dx12");
    assert_eq!(rec.safe, "yes");
}

#[test]
fn mafia_route_validates_settings_and_rejects_bad_values() {
    assert_eq!(mafia::ROUTE.id(), "mafia");
    assert_eq!(find_route("mafia").map(|r| r.id()), Some("mafia"));
    assert_eq!(
        check_route_settings(Some("mafia"), &RouteSettings::new()),
        Ok(())
    );

    let valid: RouteSettings = BTreeMap::from([
        ("mafia-exe-dir".into(), DEFAULT_EXE_DIR.into()),
        ("mafia-ipd-mm".into(), "64.0".into()),
        ("mafia-fov-deg".into(), "0.0".into()),
        ("mafia-convergence-m".into(), "2.0".into()),
        ("mafia-init-delay-ms".into(), "20000".into()),
        ("mafia-hud-sbs".into(), "yes".into()),
    ]);
    assert_eq!(check_route_settings(Some("mafia"), &valid), Ok(()));

    for (k, v) in [
        ("mafia-exe-dir", "../escape"),
        ("mafia-exe-dir", "/abs/path"),
        ("mafia-ipd-mm", "10.0"),
        ("mafia-ipd-mm", "250.0"),
        ("mafia-fov-deg", "15.0"),
        ("mafia-convergence-m", "0.1"),
        ("mafia-init-delay-ms", "500"),
        ("mafia-hud-sbs", "maybe"),
        ("unknown-key", "1"),
    ] {
        let bad = BTreeMap::from([(k.to_string(), v.to_string())]);
        assert!(
            check_route_settings(Some("mafia"), &bad).is_err(),
            "expected {k}={v} to fail validation"
        );
    }
}

#[test]
fn mafia_route_stages_reuses_and_undoes_byte_for_byte() {
    let root = temp_dir("apply-undo");
    let home = root.join("home");
    let runtime = root.join("runtime");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&runtime).unwrap();
    let env_map = BTreeMap::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        (
            "XDG_RUNTIME_DIR".to_string(),
            runtime.to_string_lossy().into_owned(),
        ),
    ]);
    let paths = EnginePaths::from_env(&env_map, 1000).unwrap();

    let game_dir = root.join("game");
    let exe_dir = game_dir.join(DEFAULT_EXE_DIR);
    fs::create_dir_all(&exe_dir).unwrap();

    let dll_src = paths.data.join(PLUGIN_REL_PATH);
    fs::create_dir_all(dll_src.parent().unwrap()).unwrap();
    fs::write(&dll_src, b"MZ-fake-mafia-dxgi").unwrap();

    let repo_recipes = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../recipes");
    let loaded = load_recipes_keyed(&repo_recipes).unwrap();
    let recipe = loaded.get(&StoreKey::Steam(1941540)).unwrap();
    let settings = RouteSettings::new();
    let game = InstalledGame::steam(1941540, "Mafia: The Old Country", game_dir.clone());
    let mut runner = FakeRunner::default();

    let env1 = ensure_applied(game.clone(), recipe, &settings, &paths, &mut runner).unwrap();
    assert_eq!(
        env1.env,
        vec![("WINEDLLOVERRIDES".to_string(), "dxgi=n,b".to_string())]
    );
    assert_eq!(
        fs::read(exe_dir.join("dxgi.dll")).unwrap(),
        b"MZ-fake-mafia-dxgi"
    );
    let ini = fs::read_to_string(exe_dir.join("flat3d-mafia.ini")).unwrap();
    assert!(ini.contains("enabled=1\n"));
    assert!(ini.contains("init_delay_ms=20000\n"));
    assert!(ini.contains("hud_sbs=1\n"));
    assert!(exe_dir.join(".flat3d-mafia").is_file());

    // Idempotent second apply reuses journal cleanly.
    let env2 = ensure_applied(game, recipe, &settings, &paths, &mut runner).unwrap();
    assert_eq!(env2, env1);

    // Undo restores clean game folder.
    let undone = undo_game(&paths.data, 1941540).unwrap();
    assert!(!undone.restored.is_empty());
    assert!(!exe_dir.join("dxgi.dll").exists());
    assert!(!exe_dir.join("flat3d-mafia.ini").exists());
    assert!(!exe_dir.join(".flat3d-mafia").exists());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn mafia_settings_to_ini_formats_cleanly() {
    let text = MafiaSettings::default().to_ini_text();
    assert!(text.contains("ipd_mm=64.0\n"));
    assert!(text.contains("fov_deg=0.0\n"));
    assert!(text.contains("convergence_m=2.0\n"));
    assert!(text.contains("init_delay_ms=20000\n"));
    assert!(text.contains("hud_sbs=1\n"));
}
