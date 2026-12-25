//! Marvel's Spider-Man 2 (`sm2vr-sbs`) `version.dll` + `sm2vr-sbs.ini` staging, journaled undo,
//! idempotent `ensure_applied` reuse, setting validation, and missing-DLL refusal tests (`#441`).

use flat3d_inject::injectors::{
    check_injectable, ensure_applied_in, find_route, sm2vr, RouteEnv, RouteHandler,
};
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::recipes::{
    check_route_settings, load_recipes, route_settings, Recipe, RouteSettings,
};
use flat3d_inject::store::InstalledGame;
use flat3d_inject::testing::FakeRunner;
use flat3d_inject::undo;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const APPID: u32 = 2651280;

fn temp_root(label: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("flat3d-sm2vr-{}-{label}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn setup(label: &str, install_dll: bool) -> (PathBuf, PathBuf, EnginePaths, PathBuf) {
    let root = temp_root(label);
    let game_dir = root.join("steamapps/common/Marvel's Spider-Man 2");
    fs::create_dir_all(&game_dir).unwrap();
    fs::write(game_dir.join("Spider-Man2.exe"), b"spider-man2 exe").unwrap();

    let env = BTreeMap::from([
        ("HOME".to_string(), root.to_string_lossy().into_owned()),
        (
            "XDG_RUNTIME_DIR".to_string(),
            root.join("run").to_string_lossy().into_owned(),
        ),
    ]);
    let paths = EnginePaths::from_env(&env, 1000).unwrap();
    let dll_source = paths.data.join(sm2vr::DLL_REL_PATH);
    if install_dll {
        fs::create_dir_all(dll_source.parent().unwrap()).unwrap();
        fs::write(&dll_source, b"MZ-sm2vr-sbs-version-dll").unwrap();
    }
    (root, game_dir, paths, dll_source)
}

fn sm2_works_now_recipe() -> Recipe {
    Recipe {
        appid: APPID,
        name: "Marvel's Spider-Man 2".into(),
        status: "works-now".into(),
        route_id: Some("sm2vr-sbs".into()),
        route: "build: fork of sm2vr, full sbs 3840x1080".into(),
        engine: "custom".into(),
        api: "dx12".into(),
        mod_url: "https://github.com/howesjamie5-code/SM2VR".into(),
        free: "yes".into(),
        safe: "yes".into(),
        checked: "2026-12-13".into(),
        depth: Default::default(),
    }
}

fn tree(root: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    fn visit(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, Option<Vec<u8>>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                out.push((path.strip_prefix(root).unwrap().to_path_buf(), None));
                visit(root, &path, out);
            } else {
                out.push((
                    path.strip_prefix(root).unwrap().to_path_buf(),
                    Some(fs::read(&path).unwrap()),
                ));
            }
        }
    }
    let mut out = Vec::new();
    visit(root, root, &mut out);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn sm2vr_sbs_route_is_registered_and_validates_optional_tuning_keys() {
    assert_eq!(sm2vr::ROUTE.id(), "sm2vr-sbs");
    assert_eq!(
        sm2vr::ROUTE.allowed_keys(),
        &["sm2-ipd-mm", "sm2-convergence-m"]
    );
    assert!(sm2vr::ROUTE.pins_to_fetch(&RouteSettings::new()).is_empty());
    assert_eq!(find_route("sm2vr-sbs").map(|r| r.id()), Some("sm2vr-sbs"));

    // Empty settings use defaults (64.0 mm, 2.50 m).
    assert!(check_route_settings(Some("sm2vr-sbs"), &RouteSettings::new()).is_ok());

    let valid = route_settings("sm2-ipd-mm: 66.5\nsm2-convergence-m: 3.25\n");
    assert!(check_route_settings(Some("sm2vr-sbs"), &valid).is_ok());

    for bad in [
        "sm2-ipd-mm: 39.9",
        "sm2-ipd-mm: 85.1",
        "sm2-ipd-mm: NaN",
        "sm2-ipd-mm: wide",
        "sm2-convergence-m: 0.4",
        "sm2-convergence-m: 20.1",
        "sm2-convergence-m: inf",
        "sm2-unknown: 1",
    ] {
        let settings = route_settings(bad);
        assert!(
            check_route_settings(Some("sm2vr-sbs"), &settings).is_err(),
            "expected error for {bad:?}"
        );
    }
}

#[test]
fn sm2vr_apply_and_undo_restore_clean_game_folder_byte_for_byte() {
    let (_root, game_dir, paths, dll_source) = setup("roundtrip", true);
    let before = tree(&game_dir);

    let (journal, env) =
        sm2vr::apply_in(APPID, &game_dir, &dll_source, &RouteSettings::new()).unwrap();
    undo::save_record(&paths.data, &journal).unwrap();

    assert_eq!(
        env,
        RouteEnv {
            env: vec![("WINEDLLOVERRIDES".into(), "version=n,b".into())],
            unset: vec!["XR_RUNTIME_JSON".into()],
            args: Vec::new(),
        }
    );
    assert_eq!(
        fs::read(game_dir.join("version.dll")).unwrap(),
        b"MZ-sm2vr-sbs-version-dll"
    );
    let ini = fs::read_to_string(game_dir.join("sm2vr-sbs.ini")).unwrap();
    assert!(ini.contains("ipd_mm = 64.0"), "{ini}");
    assert!(ini.contains("convergence_m = 2.50"), "{ini}");
    assert!(ini.contains("sbs_width = 3840"), "{ini}");
    assert!(ini.contains("sbs_height = 1080"), "{ini}");
    assert!(ini.contains("eye_width = 1920"), "{ini}");
    assert!(ini.contains("eye_height = 1080"), "{ini}");
    assert!(ini.contains("ray_tracing_eyes = false"), "{ini}");
    assert!(ini.contains("rest_main_view = true"), "{ini}");
    assert!(ini.contains("compositor_fxaa = false"), "{ini}");
    assert!(ini.contains("cap_sbs_swapchain = false"), "{ini}");
    assert!(game_dir.join(".flat3d-sm2vr-sbs").is_file());

    undo::undo_game(&paths.data, APPID).unwrap();
    assert_eq!(tree(&game_dir), before);
}

#[test]
fn sm2vr_undo_restores_preexisting_version_dll_and_ini_backups() {
    let (_root, game_dir, paths, dll_source) = setup("preexisting", true);
    fs::write(game_dir.join("version.dll"), b"preexisting-mod-version-dll").unwrap();
    fs::write(game_dir.join("sm2vr-sbs.ini"), b"custom user file").unwrap();
    let before = tree(&game_dir);

    let (journal, _) =
        sm2vr::apply_in(APPID, &game_dir, &dll_source, &RouteSettings::new()).unwrap();
    undo::save_record(&paths.data, &journal).unwrap();

    assert_eq!(
        fs::read(game_dir.join("version.dll")).unwrap(),
        b"MZ-sm2vr-sbs-version-dll"
    );
    assert!(game_dir.join("version.dll.flat3d-backup").is_file());
    assert!(game_dir.join("sm2vr-sbs.ini.flat3d-backup").is_file());

    undo::undo_game(&paths.data, APPID).unwrap();
    assert_eq!(tree(&game_dir), before);
}

#[test]
fn sm2vr_missing_installed_dll_returns_not_found_without_touching_game_dir() {
    let (_root, game_dir, paths, _dll_source) = setup("missing-dll", false);
    let before = tree(&game_dir);
    let mut runner = FakeRunner::default();
    let game = InstalledGame::steam(APPID, "Marvel's Spider-Man 2", game_dir.clone());
    let err = ensure_applied_in(
        &game,
        &sm2_works_now_recipe(),
        &RouteSettings::new(),
        &paths,
        &mut runner,
        &BTreeMap::new(),
    )
    .unwrap_err();

    assert_eq!(
        err,
        "not-found: Spider-Man 2 stereo DLL is not installed; run tools/build-spidy.sh --install"
    );
    assert_eq!(tree(&game_dir), before);
    assert!(!undo::record_path(&paths.data, APPID).exists());
}

#[test]
fn sm2vr_refuses_orphaned_backup_without_marker() {
    for orphan in ["version.dll.flat3d-backup", "sm2vr-sbs.ini.flat3d-backup"] {
        let (_root, game_dir, _paths, dll_source) = setup(&format!("orphan-{orphan}"), true);
        fs::write(game_dir.join(orphan), b"orphan backup").unwrap();
        let before = tree(&game_dir);

        let err =
            sm2vr::apply_in(APPID, &game_dir, &dll_source, &RouteSettings::new()).unwrap_err();
        assert!(err.starts_with("refused: "), "{err}");
        assert_eq!(tree(&game_dir), before);
    }
}

#[test]
fn sm2vr_ensure_applied_reuses_journal_and_reapplies_when_settings_change() {
    let (_root, game_dir, paths, _dll_source) = setup("reuse-and-reapply", true);
    let mut runner = FakeRunner::default();
    let game = InstalledGame::steam(APPID, "Marvel's Spider-Man 2", game_dir.clone());
    let recipe = sm2_works_now_recipe();

    let first_settings = route_settings("sm2-ipd-mm: 63.5\nsm2-convergence-m: 2.5\n");
    let env1 = ensure_applied_in(
        &game,
        &recipe,
        &first_settings,
        &paths,
        &mut runner,
        &BTreeMap::new(),
    )
    .unwrap();
    assert_eq!(
        env1.env,
        vec![("WINEDLLOVERRIDES".to_string(), "version=n,b".to_string())]
    );
    assert_eq!(env1.unset, vec!["XR_RUNTIME_JSON".to_string()]);

    let journal_bytes_1 = fs::read(undo::record_path(&paths.data, APPID)).unwrap();
    let ini_1 = fs::read_to_string(game_dir.join("sm2vr-sbs.ini")).unwrap();
    assert!(ini_1.contains("ipd_mm = 63.5"), "{ini_1}");

    // Second call with identical settings reuses the journal without rewriting files.
    let env2 = ensure_applied_in(
        &game,
        &recipe,
        &first_settings,
        &paths,
        &mut runner,
        &BTreeMap::new(),
    )
    .unwrap();
    assert_eq!(env2, env1);
    assert_eq!(
        fs::read(undo::record_path(&paths.data, APPID)).unwrap(),
        journal_bytes_1
    );

    // Changing settings cleanly rolls back and re-stages the updated INI.
    let updated_settings = route_settings("sm2-ipd-mm: 67.0\nsm2-convergence-m: 4.0\n");
    ensure_applied_in(
        &game,
        &recipe,
        &updated_settings,
        &paths,
        &mut runner,
        &BTreeMap::new(),
    )
    .unwrap();
    let ini_2 = fs::read_to_string(game_dir.join("sm2vr-sbs.ini")).unwrap();
    assert!(ini_2.contains("ipd_mm = 67.0"), "{ini_2}");
    assert!(ini_2.contains("convergence_m = 4.00"), "{ini_2}");
}

#[test]
fn shipped_spider_man_2_recipe_names_sm2vr_sbs_and_is_works_now() {
    let recipes_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../recipes");
    let loaded = load_recipes(&recipes_dir).unwrap();
    let sm2 = &loaded[&APPID];
    assert_eq!(sm2.route_id.as_deref(), Some("sm2vr-sbs"));
    assert_eq!(sm2.status, "works-now");
    assert_eq!(check_injectable(sm2), Ok(()));
}
