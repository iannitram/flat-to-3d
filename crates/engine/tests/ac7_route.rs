//! ACE COMBAT 7: SKIES UNKNOWN (`ac7-sbs` route, `#41`, `#47`, `SPEC.md` M20 & M40)
//! fake-game-folder staging, change-journal idempotency, CLI catalog listing, and `ac7-*`
//! settings validation tests.

use flat3d_inject::api::Response;
use flat3d_inject::cli::{self, Ctx};
use flat3d_inject::injectors::{self, ac7, find_route, RouteHandler};
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::recipes::{
    check_recipe, check_route_settings, find_recipe, load_recipes, parse_recipe, route_settings,
    Recipe, RouteSettings, StoreKey,
};
use flat3d_inject::steam::Game;
use flat3d_inject::testing::FakeRunner;
use flat3d_inject::undo::{self, Journal, JOURNAL_HEADER};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const AC7_APPID: u32 = 502500;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn temp_root(label: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("flat3d-ac7-{}-{label}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn setup_scene(label: &str, install_proxy: bool) -> (PathBuf, EnginePaths, Game) {
    let root = temp_root(label);
    let home = root.join("home");
    let runtime = root.join("runtime");
    let drm_dir = root.join("drm");
    let steamapps = home.join(".local/share/Steam/steamapps");
    let game_dir = steamapps.join("common/ACE COMBAT 7");
    fs::create_dir_all(&game_dir).unwrap();
    fs::create_dir_all(&runtime).unwrap();
    fs::create_dir_all(&drm_dir).unwrap();
    fs::write(game_dir.join("Ace7Game.exe"), b"MZ-fake-ace7game-exe").unwrap();
    fs::write(game_dir.join("steam_api64.dll"), b"MZ-steamworks").unwrap();

    fs::write(
        steamapps.join("libraryfolders.vdf"),
        format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t\t\"apps\"\n\t\t{{\n\t\t\t\"{AC7_APPID}\t\t\"1000\"\n\t\t}}\n\t}}\n}}\n"
                .replace("{AC7_APPID}\t\t", "{AC7_APPID}\"\t\t"),
            home.join(".local/share/Steam").display(),
            AC7_APPID = AC7_APPID
        ),
    )
    .unwrap();
    fs::write(
        steamapps.join(format!("appmanifest_{AC7_APPID}.acf")),
        format!(
            "\"AppState\"\n{{\n\t\"appid\"\t\t\"{AC7_APPID}\"\n\t\"Universe\"\t\t\"1\"\n\t\"name\"\t\t\"ACE COMBAT 7: SKIES UNKNOWN\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"ACE COMBAT 7\"\n}}\n"
        ),
    )
    .unwrap();

    let env = BTreeMap::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        (
            "XDG_RUNTIME_DIR".to_string(),
            runtime.to_string_lossy().into_owned(),
        ),
        (
            "FLAT3D_SRC_DIR".to_string(),
            repo_root().to_string_lossy().into_owned(),
        ),
        (
            "FLAT3D_DRM_DIR".to_string(),
            drm_dir.to_string_lossy().into_owned(),
        ),
    ]);
    let paths = EnginePaths::from_env(&env, 1000).unwrap();
    fs::create_dir_all(&paths.data).unwrap();
    fs::create_dir_all(&paths.config).unwrap();
    fs::create_dir_all(&paths.state_dir).unwrap();

    if install_proxy {
        let proxy_bin = paths.data.join(ac7::DLL_REL_PATH);
        fs::create_dir_all(proxy_bin.parent().unwrap()).unwrap();
        fs::write(&proxy_bin, b"MZ-ac7-sbs-stereo-proxy-dll").unwrap();
    }

    let game = Game {
        appid: AC7_APPID,
        name: "ACE COMBAT 7: SKIES UNKNOWN".into(),
        install_dir: game_dir,
    };
    (root, paths, game)
}

fn tree(root: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    fn visit(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, Option<Vec<u8>>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let rel = path.strip_prefix(root).unwrap().to_path_buf();
            if path.is_dir() {
                out.push((rel, None));
                visit(root, &path, out);
            } else {
                out.push((rel, Some(fs::read(&path).unwrap())));
            }
        }
    }
    let mut out = Vec::new();
    visit(root, root, &mut out);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn ac7_works_now_recipe_and_settings() -> (Recipe, RouteSettings) {
    let (_, text) = find_recipe(&[repo_root().join("recipes")], &StoreKey::Steam(AC7_APPID))
        .unwrap()
        .expect("shipped 502500-ace-combat-7.recipe");
    let mut rec = parse_recipe(AC7_APPID, &text).unwrap();
    check_recipe(&rec).unwrap();
    let settings = route_settings(&text);
    check_route_settings(rec.route_id.as_deref(), &settings).unwrap();
    assert_eq!(rec.route_id.as_deref(), Some("ac7-sbs"));
    assert_eq!(rec.status, "build");
    assert_eq!(
        settings.get("ac7-world-scale").map(String::as_str),
        Some("4.0")
    );
    rec.status = "works-now".into();
    (rec, settings)
}

#[test]
fn cli_list_and_rows_show_ace_combat_7_with_its_ac7_sbs_build_recipe() {
    let (_root, paths, _game) = setup_scene("cli-list", true);

    let shipped = load_recipes(&repo_root().join("recipes")).unwrap();
    let ac7_rec = shipped.get(&AC7_APPID).expect("502500 recipe loaded");
    assert_eq!(ac7_rec.name, "ACE COMBAT 7: SKIES UNKNOWN");
    assert_eq!(ac7_rec.status, "build");
    assert_eq!(ac7_rec.route_id.as_deref(), Some("ac7-sbs"));
    assert_eq!(
        ac7_rec.route,
        "build: ue4 stereorenderingdevice hook, full sbs 3840x1080"
    );
    assert_eq!(ac7_rec.engine, "unreal-4");
    assert_eq!(ac7_rec.api, "dx11");
    assert_eq!(ac7_rec.mod_url, "none");
    assert_eq!(ac7_rec.free, "yes");
    assert_eq!(ac7_rec.safe, "yes");
    assert_eq!(ac7_rec.checked, "2026-12-13");

    let mut runner = FakeRunner::new();
    let mut ctx = Ctx {
        paths: &paths,
        runner: &mut runner,
        json: true,
    };

    let list_out = cli::execute_with(&["list".into(), "--json".into()], &mut ctx);
    assert_eq!(list_out.code, 0, "{}", list_out.stderr);
    let list_resp: Response<serde_json::Value> =
        serde_json::from_str(list_out.stdout.trim()).unwrap();
    assert!(list_resp.ok);
    let arr = list_resp.data.unwrap();
    let arr = arr.as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["appid"], AC7_APPID);
    assert_eq!(arr[0]["store_key"], "steam:502500");
    assert_eq!(arr[0]["name"], "ACE COMBAT 7: SKIES UNKNOWN");
    assert_eq!(arr[0]["status"], "build");
    assert_eq!(arr[0]["has_recipe"], true);

    let rows_out = cli::execute_with(
        &[
            "rows".into(),
            "--filter".into(),
            "all".into(),
            "--json".into(),
        ],
        &mut ctx,
    );
    assert_eq!(rows_out.code, 0, "{}", rows_out.stderr);
    let rows_resp: Response<serde_json::Value> =
        serde_json::from_str(rows_out.stdout.trim()).unwrap();
    assert!(rows_resp.ok);
    let rows_arr = rows_resp.data.unwrap();
    let rows_arr = rows_arr.as_array().unwrap();
    assert_eq!(rows_arr.len(), 1);
    assert_eq!(rows_arr[0]["appid"], AC7_APPID);
    assert_eq!(rows_arr[0]["status"], "build");
    assert_eq!(rows_arr[0]["plays_3d"], false);
}

#[test]
fn ac7_ensure_applied_and_undo_restore_fake_game_folder_byte_for_byte() {
    // Case A: clean `Ace7Game.exe` folder with no pre-existing `version.dll`.
    let (_root, paths, game) = setup_scene("roundtrip-clean", true);
    let before = tree(&game.install_dir);
    let (rec, settings) = ac7_works_now_recipe_and_settings();
    let mut runner = FakeRunner::new();

    let env = injectors::ensure_applied(&game, &rec, &settings, &paths, &mut runner).unwrap();
    assert_eq!(
        env.env,
        vec![("WINEDLLOVERRIDES".to_string(), "version=n,b".to_string())]
    );
    assert_eq!(env.unset, vec!["XR_RUNTIME_JSON".to_string()]);
    assert!(runner.ran.is_empty());
    assert_eq!(
        fs::read(game.install_dir.join("version.dll")).unwrap(),
        b"MZ-ac7-sbs-stereo-proxy-dll"
    );
    assert!(game.install_dir.join(".flat3d-ac7").is_file());
    let ini = fs::read_to_string(game.install_dir.join("flat3d-ac7.ini")).unwrap();
    for expected in [
        "ipd_mm=64.0",
        "convergence_m=10.0",
        "world_scale=4.0",
        "fov_deg=90.0",
        "sbs_width=3840",
        "sbs_height=1080",
        "eye_width=1920",
        "eye_height=1080",
    ] {
        assert!(ini.contains(expected), "missing {expected} in:\n{ini}");
    }

    undo::undo_game(&paths.data, AC7_APPID).unwrap();
    assert_eq!(tree(&game.install_dir), before);
    assert!(!undo::record_path(&paths.data, AC7_APPID).exists());

    // Case B: pre-existing `version.dll` and `flat3d-ac7.ini` preserved and restored on undo.
    let (_root, paths, game) = setup_scene("roundtrip-replace", true);
    fs::write(
        game.install_dir.join("version.dll"),
        b"MZ-preexisting-version-dll",
    )
    .unwrap();
    fs::write(
        game.install_dir.join("flat3d-ac7.ini"),
        b"# preexisting custom ini\n",
    )
    .unwrap();
    let before_with_existing = tree(&game.install_dir);

    injectors::ensure_applied(&game, &rec, &settings, &paths, &mut runner).unwrap();
    assert_eq!(
        fs::read(game.install_dir.join("version.dll")).unwrap(),
        b"MZ-ac7-sbs-stereo-proxy-dll"
    );
    assert!(game.install_dir.join("version.dll.flat3d-backup").is_file());
    assert!(game
        .install_dir
        .join("flat3d-ac7.ini.flat3d-backup")
        .is_file());

    undo::undo_game(&paths.data, AC7_APPID).unwrap();
    assert_eq!(tree(&game.install_dir), before_with_existing);
}

#[test]
fn ac7_repeat_ensure_applied_is_idempotent_and_restages_on_setting_change() {
    let (_root, paths, game) = setup_scene("idempotent-and-restage", true);
    fs::write(
        game.install_dir.join("version.dll"),
        b"MZ-original-version-dll",
    )
    .unwrap();
    let before = tree(&game.install_dir);
    let (rec, initial) = ac7_works_now_recipe_and_settings();
    let mut runner = FakeRunner::new();

    let first_env = injectors::ensure_applied(&game, &rec, &initial, &paths, &mut runner).unwrap();
    let journal_path = undo::record_path(&paths.data, AC7_APPID);
    let first_journal_bytes = fs::read(&journal_path).unwrap();
    let first_journal_text = String::from_utf8(first_journal_bytes.clone()).unwrap();
    assert!(first_journal_text.starts_with(JOURNAL_HEADER));
    let first_tree = tree(&game.install_dir);

    // Identical settings reuse `flat3d-journal 1` without touching backups.
    let second_env = injectors::ensure_applied(&game, &rec, &initial, &paths, &mut runner).unwrap();
    assert_eq!(second_env, first_env);
    assert_eq!(fs::read(&journal_path).unwrap(), first_journal_bytes);
    assert_eq!(tree(&game.install_dir), first_tree);

    // Changing tuning rolls back and re-stages cleanly while keeping original backup intact.
    let updated = BTreeMap::from([
        ("ac7-ipd-mm".to_string(), "65.5".to_string()),
        ("ac7-convergence-m".to_string(), "25.0".to_string()),
        ("ac7-world-scale".to_string(), "8.0".to_string()),
        ("ac7-fov-deg".to_string(), "95.0".to_string()),
    ]);
    let updated_env =
        injectors::ensure_applied(&game, &rec, &updated, &paths, &mut runner).unwrap();
    assert_eq!(updated_env, first_env);
    let updated_ini = fs::read_to_string(game.install_dir.join("flat3d-ac7.ini")).unwrap();
    assert!(updated_ini.contains("ipd_mm=65.5"), "{updated_ini}");
    assert!(updated_ini.contains("convergence_m=25.0"), "{updated_ini}");
    assert!(updated_ini.contains("world_scale=8.0"), "{updated_ini}");
    assert!(updated_ini.contains("fov_deg=95.0"), "{updated_ini}");

    let updated_journal = Journal::from_text(&fs::read_to_string(&journal_path).unwrap()).unwrap();
    assert_eq!(updated_journal.applied.as_ref().unwrap().settings, updated);
    assert_eq!(updated_journal.replaced_files().len(), 1);

    undo::undo_game(&paths.data, AC7_APPID).unwrap();
    assert_eq!(tree(&game.install_dir), before);
}

#[test]
fn ac7_missing_proxy_dll_or_orphaned_backup_fails_without_touching_game_folder() {
    let (_root, paths, game) = setup_scene("missing-proxy", false);
    let before = tree(&game.install_dir);
    let (rec, settings) = ac7_works_now_recipe_and_settings();
    let mut runner = FakeRunner::new();

    let err = injectors::ensure_applied(&game, &rec, &settings, &paths, &mut runner).unwrap_err();
    assert_eq!(
        err,
        "not-found: ACE COMBAT 7 stereo DLL is not installed; run tools/build-win.sh --ac7 --install"
    );
    assert_eq!(tree(&game.install_dir), before);
    assert!(!undo::record_path(&paths.data, AC7_APPID).exists());

    let (_root, paths, game) = setup_scene("orphan-backup", true);
    fs::write(
        game.install_dir.join("version.dll.flat3d-backup"),
        b"orphan",
    )
    .unwrap();
    let before_orphan = tree(&game.install_dir);
    let err = injectors::ensure_applied(&game, &rec, &settings, &paths, &mut runner).unwrap_err();
    assert!(err.starts_with("refused: "), "{err}");
    assert_eq!(tree(&game.install_dir), before_orphan);
    assert!(!undo::record_path(&paths.data, AC7_APPID).exists());
}

#[test]
fn ac7_route_settings_validate_ranges_defaults_and_unknown_keys() {
    assert_eq!(ac7::ROUTE.id(), "ac7-sbs");
    assert_eq!(find_route("ac7-sbs").map(|r| r.id()), Some("ac7-sbs"));
    assert!(ac7::ROUTE.pins_to_fetch(&RouteSettings::new()).is_empty());

    assert_eq!(
        check_route_settings(Some("ac7-sbs"), &RouteSettings::new()),
        Ok(())
    );

    let lower = route_settings(
        "ac7-ipd-mm: 40.0\nac7-convergence-m: 1.0\nac7-world-scale: 0.5\nac7-fov-deg: 60.0\n",
    );
    assert_eq!(check_route_settings(Some("ac7-sbs"), &lower), Ok(()));

    let upper = route_settings(
        "ac7-ipd-mm: 85.0\nac7-convergence-m: 500.0\nac7-world-scale: 20.0\nac7-fov-deg: 120.0\n",
    );
    assert_eq!(check_route_settings(Some("ac7-sbs"), &upper), Ok(()));

    for (bad_key, bad_val) in [
        ("ac7-ipd-mm", "39.9"),
        ("ac7-ipd-mm", "85.1"),
        ("ac7-ipd-mm", "NaN"),
        ("ac7-convergence-m", "0.9"),
        ("ac7-convergence-m", "500.1"),
        ("ac7-convergence-m", "inf"),
        ("ac7-world-scale", "0.49"),
        ("ac7-world-scale", "20.1"),
        ("ac7-world-scale", "zero"),
        ("ac7-fov-deg", "59.9"),
        ("ac7-fov-deg", "120.1"),
        ("ac7-unknown", "1.0"),
        ("uevr-exe", "Ace7Game"),
    ] {
        let map = BTreeMap::from([(bad_key.to_string(), bad_val.to_string())]);
        assert!(
            check_route_settings(Some("ac7-sbs"), &map).is_err(),
            "expected error for {bad_key}={bad_val:?}"
        );
    }
}
