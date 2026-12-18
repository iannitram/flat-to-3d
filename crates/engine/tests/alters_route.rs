//! Integration tests for The Alters (`route: alters`, `#490`, `#498`, `#520`).

use flat3d_inject::injectors::alters::{self, AltersSettings, DEFAULT_EXE_DIR, PLUGIN_REL_PATH};
use flat3d_inject::injectors::{ensure_applied, find_route, RouteHandler};
use flat3d_inject::launch_decision::FlatReason;
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::recipes::{check_route_settings, load_recipes_keyed, RouteSettings, StoreKey};
use flat3d_inject::store::InstalledGame;
use flat3d_inject::testing::FakeRunner;
use flat3d_inject::undo::undo_game;
use flat3d_inject::wrapper::{exec_spec_with, Plan};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("flat3d-alters-{label}-{nanos}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn alters_recipe_loads_as_works_now_with_alters_route() {
    let repo_recipes = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../recipes");
    let loaded = load_recipes_keyed(&repo_recipes).unwrap();
    let rec = loaded
        .get(&StoreKey::Steam(1601570))
        .expect("The Alters recipe must exist");
    assert_eq!(rec.name, "The Alters");
    assert_eq!(rec.status, "works-now");
    assert_eq!(rec.route_id.as_deref(), Some("alters"));
    assert_eq!(rec.engine, "unreal");
    assert_eq!(rec.api, "dx12");
    assert_eq!(rec.safe, "yes");
}

#[test]
fn alters_route_validates_settings_and_rejects_bad_values() {
    assert_eq!(alters::ROUTE.id(), "alters");
    assert_eq!(find_route("alters").map(|r| r.id()), Some("alters"));
    assert_eq!(
        check_route_settings(Some("alters"), &RouteSettings::new()),
        Ok(())
    );

    let valid: RouteSettings = BTreeMap::from([
        ("alters-exe-dir".into(), DEFAULT_EXE_DIR.into()),
        ("alters-ipd-mm".into(), "64.0".into()),
        ("alters-convergence-m".into(), "3.0".into()),
        ("alters-fov-from-game".into(), "yes".into()),
        ("alters-hud-sbs".into(), "yes".into()),
    ]);
    assert_eq!(check_route_settings(Some("alters"), &valid), Ok(()));

    for (k, v) in [
        ("alters-exe-dir", "../escape"),
        ("alters-ipd-mm", "10.0"),
        ("alters-convergence-m", "0.1"),
        ("alters-fov-from-game", "maybe"),
        ("alters-hud-sbs", "2"),
        ("unknown-key", "1"),
    ] {
        let bad = BTreeMap::from([(k.to_string(), v.to_string())]);
        assert!(
            check_route_settings(Some("alters"), &bad).is_err(),
            "expected {k}={v} to fail validation"
        );
    }
}

#[test]
fn alters_route_stages_appends_emulatestereo_args_and_undoes() {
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
    fs::write(&dll_src, b"MZ-fake-alters-dxgi").unwrap();

    let repo_recipes = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../recipes");
    let loaded = load_recipes_keyed(&repo_recipes).unwrap();
    let recipe = loaded.get(&StoreKey::Steam(1601570)).unwrap();
    let settings = RouteSettings::new();
    let game = InstalledGame::steam(1601570, "The Alters", game_dir.clone());
    let mut runner = FakeRunner::default();

    let env1 = ensure_applied(game.clone(), recipe, &settings, &paths, &mut runner).unwrap();
    assert_eq!(
        env1.env,
        vec![("WINEDLLOVERRIDES".to_string(), "dxgi=n,b".to_string())]
    );
    assert_eq!(
        env1.args,
        vec![
            "-emulatestereo".to_string(),
            "-windowed".to_string(),
            "-ResX=3840".to_string(),
            "-ResY=1080".to_string(),
        ]
    );
    assert_eq!(
        fs::read(exe_dir.join("dxgi.dll")).unwrap(),
        b"MZ-fake-alters-dxgi"
    );
    let ini = fs::read_to_string(exe_dir.join("flat3d-alters.ini")).unwrap();
    assert!(ini.contains("[alters]\n"));
    assert!(ini.contains("hud_sbs=1\n"));
    assert!(exe_dir.join(".flat3d-alters").is_file());

    // Idempotent second apply preserves args through journal roundtrip.
    let env2 = ensure_applied(game, recipe, &settings, &paths, &mut runner).unwrap();
    assert_eq!(env2, env1);

    // exec_spec_with appends -emulatestereo args on 3D launches, not on flat launches.
    let base_argv = vec!["proton".to_string(), "TheAlters.exe".to_string()];
    let spec_3d = exec_spec_with(
        &Plan::ThreeD {
            route: "alters".into(),
        },
        &base_argv,
        &env2,
    );
    assert!(spec_3d.argv.contains(&"-emulatestereo".to_string()));
    assert!(spec_3d.argv.contains(&"-ResX=3840".to_string()));

    let spec_flat = exec_spec_with(
        &Plan::Flat {
            reason: FlatReason::GlassesNormalMode,
        },
        &base_argv,
        &env2,
    );
    assert_eq!(spec_flat.argv, base_argv);

    let undone = undo_game(&paths.data, 1601570).unwrap();
    assert!(!undone.restored.is_empty());
    assert!(!exe_dir.join("dxgi.dll").exists());
    assert!(!exe_dir.join("flat3d-alters.ini").exists());
    assert!(!exe_dir.join(".flat3d-alters").exists());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn alters_settings_to_ini_formats_cleanly() {
    let text = AltersSettings::default().to_ini_text();
    assert!(text.contains("[alters]\n"));
    assert!(text.contains("ipd_mm=64.0\n"));
    assert!(text.contains("convergence_m=3.0\n"));
    assert!(text.contains("fov_from_game=1\n"));
    assert!(text.contains("hud_sbs=1\n"));
}
