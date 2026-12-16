//! Death Stranding 2 (`decima` route, `#448`, `SPEC.md` M38) fake-game-folder staging, change
//! journal idempotency, CLI catalog listing, and `decima-*` settings validation tests.

use flat3d_inject::api::Response;
use flat3d_inject::cli::{self, Ctx};
use flat3d_inject::injectors::{self, decima, find_route, RouteHandler};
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

const DS2_APPID: u32 = 3280350;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn temp_root(label: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("flat3d-decima-{}-{label}", std::process::id()));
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
    let game_dir = steamapps.join("common/DEATH STRANDING 2 ON THE BEACH");
    fs::create_dir_all(&game_dir).unwrap();
    fs::create_dir_all(&runtime).unwrap();
    fs::create_dir_all(&drm_dir).unwrap();
    fs::write(game_dir.join("DS2.exe"), b"MZ-fake-ds2-exe").unwrap();
    fs::write(game_dir.join("dstorage.dll"), b"MZ-directstorage").unwrap();

    fs::write(
        steamapps.join("libraryfolders.vdf"),
        format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t\t\"apps\"\n\t\t{{\n\t\t\t\"{DS2_APPID}\"\t\t\"1000\"\n\t\t}}\n\t}}\n}}\n",
            home.join(".local/share/Steam").display()
        ),
    )
    .unwrap();
    fs::write(
        steamapps.join(format!("appmanifest_{DS2_APPID}.acf")),
        format!(
            "\"AppState\"\n{{\n\t\"appid\"\t\t\"{DS2_APPID}\"\n\t\"Universe\"\t\t\"1\"\n\t\"name\"\t\t\"DEATH STRANDING 2: ON THE BEACH\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"DEATH STRANDING 2 ON THE BEACH\"\n}}\n"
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
        let proxy_bin = paths.data.join(decima::PROXY_REL_PATH);
        fs::create_dir_all(proxy_bin.parent().unwrap()).unwrap();
        fs::write(&proxy_bin, b"MZ-decima-stereo-proxy-dll").unwrap();
    }

    let game = Game {
        appid: DS2_APPID,
        name: "DEATH STRANDING 2: ON THE BEACH".into(),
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

fn ds2_works_now_recipe() -> Recipe {
    let (_, text) = find_recipe(&[repo_root().join("recipes")], &StoreKey::Steam(DS2_APPID))
        .unwrap()
        .expect("shipped 3280350-death-stranding-2.recipe");
    let mut rec = parse_recipe(DS2_APPID, &text).unwrap();
    check_recipe(&rec).unwrap();
    assert_eq!(rec.route_id.as_deref(), Some("decima"));
    assert_eq!(rec.status, "build");
    rec.status = "works-now".into();
    rec
}

#[test]
fn cli_list_and_rows_show_death_stranding_2_with_its_decima_recipe() {
    let (_root, paths, _game) = setup_scene("cli-list", true);

    // Verify shipped recipe keeps `stereo-status: build` until D5 (#449) passes, while wiring `route: decima`.
    let shipped = load_recipes(&repo_root().join("recipes")).unwrap();
    let ds2 = shipped.get(&DS2_APPID).expect("3280350 recipe loaded");
    assert_eq!(ds2.name, "DEATH STRANDING 2: ON THE BEACH");
    assert_eq!(ds2.status, "build");
    assert_eq!(ds2.route_id.as_deref(), Some("decima"));
    assert_eq!(ds2.engine, "decima");
    assert_eq!(ds2.api, "dx12");

    let mut runner = FakeRunner::new();
    let mut ctx = Ctx {
        paths: &paths,
        runner: &mut runner,
        json: true,
    };

    // `flat3d-inject list --json`
    let list_out = cli::execute_with(&["list".into(), "--json".into()], &mut ctx);
    assert_eq!(list_out.code, 0, "{}", list_out.stderr);
    let list_resp: Response<serde_json::Value> =
        serde_json::from_str(list_out.stdout.trim()).unwrap();
    assert!(list_resp.ok);
    let games = list_resp.data.unwrap();
    let arr = games.as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["appid"], DS2_APPID);
    assert_eq!(arr[0]["store_key"], "steam:3280350");
    assert_eq!(arr[0]["name"], "DEATH STRANDING 2: ON THE BEACH");
    assert_eq!(arr[0]["status"], "build");
    assert_eq!(arr[0]["has_recipe"], true);

    // `flat3d-inject rows --filter all --json`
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
    let rows = rows_resp.data.unwrap();
    let rows_arr = rows.as_array().unwrap();
    assert_eq!(rows_arr.len(), 1);
    assert_eq!(rows_arr[0]["appid"], DS2_APPID);
    assert_eq!(rows_arr[0]["name"], "DEATH STRANDING 2: ON THE BEACH");
    assert_eq!(rows_arr[0]["status"], "build");
    assert_eq!(rows_arr[0]["plays_3d"], false);
}

#[test]
fn decima_ensure_applied_and_undo_restore_fake_game_folder_byte_for_byte() {
    // Case A: clean `DS2.exe` folder with no prior `version.dll`.
    let (_root, paths, game) = setup_scene("roundtrip-clean", true);
    let before = tree(&game.install_dir);
    let rec = ds2_works_now_recipe();
    let settings = RouteSettings::new();
    let mut runner = FakeRunner::new();

    let env = injectors::ensure_applied(&game, &rec, &settings, &paths, &mut runner).unwrap();
    assert_eq!(
        env.env,
        vec![("WINEDLLOVERRIDES".to_string(), "version=n,b".to_string())]
    );
    assert!(env.unset.is_empty());
    assert!(runner.ran.is_empty());
    assert_eq!(
        fs::read(game.install_dir.join("version.dll")).unwrap(),
        b"MZ-decima-stereo-proxy-dll"
    );
    assert!(game.install_dir.join(".flat3d-decima").is_file());
    let ini = fs::read_to_string(game.install_dir.join("flat3d-decima.ini")).unwrap();
    for expected in [
        "ipd_mm=64.0",
        "convergence_m=3.0",
        "stereo_mode=dual",
        "sbs_width=3840",
        "sbs_height=1080",
        "eye_width=1920",
        "eye_height=1080",
        "motion_blur=0",
        "chromatic_aberration=0",
        "vsync=0",
    ] {
        assert!(ini.contains(expected), "missing {expected} in:\n{ini}");
    }

    undo::undo_game(&paths.data, DS2_APPID).unwrap();
    assert_eq!(tree(&game.install_dir), before);
    assert!(!undo::record_path(&paths.data, DS2_APPID).exists());

    // Case B: pre-existing `version.dll` (and pre-existing `flat3d-decima.ini`) in the game folder.
    let (_root, paths, game) = setup_scene("roundtrip-replace", true);
    fs::write(
        game.install_dir.join("version.dll"),
        b"MZ-preexisting-mod-loader",
    )
    .unwrap();
    fs::write(
        game.install_dir.join("flat3d-decima.ini"),
        b"# user custom baseline\n",
    )
    .unwrap();
    let before_with_existing = tree(&game.install_dir);

    injectors::ensure_applied(&game, &rec, &settings, &paths, &mut runner).unwrap();
    assert_eq!(
        fs::read(game.install_dir.join("version.dll")).unwrap(),
        b"MZ-decima-stereo-proxy-dll"
    );
    assert!(game.install_dir.join("version.dll.flat3d-backup").is_file());
    assert!(game
        .install_dir
        .join("flat3d-decima.ini.flat3d-backup")
        .is_file());

    undo::undo_game(&paths.data, DS2_APPID).unwrap();
    assert_eq!(tree(&game.install_dir), before_with_existing);
}

#[test]
fn decima_repeat_ensure_applied_is_idempotent_and_restages_on_setting_change() {
    let (_root, paths, game) = setup_scene("idempotent-and-restage", true);
    fs::write(
        game.install_dir.join("version.dll"),
        b"MZ-original-version-dll",
    )
    .unwrap();
    let before = tree(&game.install_dir);
    let rec = ds2_works_now_recipe();
    let initial = BTreeMap::from([
        ("decima-ipd-mm".to_string(), "64.0".to_string()),
        ("decima-stereo-mode".to_string(), "dual".to_string()),
    ]);
    let mut runner = FakeRunner::new();

    let first_env = injectors::ensure_applied(&game, &rec, &initial, &paths, &mut runner).unwrap();
    let journal_path = undo::record_path(&paths.data, DS2_APPID);
    let first_journal_bytes = fs::read(&journal_path).unwrap();
    let first_journal_text = String::from_utf8(first_journal_bytes.clone()).unwrap();
    assert!(first_journal_text.starts_with(JOURNAL_HEADER));
    let first_tree = tree(&game.install_dir);

    // Repeat apply with identical settings reuses `flat3d-journal 1` without duplicating backups.
    let second_env = injectors::ensure_applied(&game, &rec, &initial, &paths, &mut runner).unwrap();
    assert_eq!(second_env, first_env);
    assert_eq!(fs::read(&journal_path).unwrap(), first_journal_bytes);
    assert_eq!(tree(&game.install_dir), first_tree);
    let parsed_first = Journal::from_text(&first_journal_text).unwrap();
    assert_eq!(parsed_first.replaced_files().len(), 1);

    // Changing `decima-ipd-mm` and `decima-convergence-m` rolls back first, re-stages cleanly, and
    // preserves the original `MZ-original-version-dll` backup so undo still restores byte-for-byte.
    let updated = BTreeMap::from([
        ("decima-ipd-mm".to_string(), "66.5".to_string()),
        ("decima-convergence-m".to_string(), "4.5".to_string()),
        ("decima-stereo-mode".to_string(), "dual".to_string()),
    ]);
    let updated_env =
        injectors::ensure_applied(&game, &rec, &updated, &paths, &mut runner).unwrap();
    assert_eq!(updated_env, first_env);
    let updated_ini = fs::read_to_string(game.install_dir.join("flat3d-decima.ini")).unwrap();
    assert!(updated_ini.contains("ipd_mm=66.5"), "{updated_ini}");
    assert!(updated_ini.contains("convergence_m=4.5"), "{updated_ini}");
    assert!(updated_ini.contains("stereo_mode=dual"), "{updated_ini}");

    let updated_journal = Journal::from_text(&fs::read_to_string(&journal_path).unwrap()).unwrap();
    assert_eq!(updated_journal.applied.as_ref().unwrap().settings, updated);
    assert_eq!(updated_journal.replaced_files().len(), 1);

    undo::undo_game(&paths.data, DS2_APPID).unwrap();
    assert_eq!(tree(&game.install_dir), before);
}

#[test]
fn decima_missing_proxy_dll_or_orphaned_backup_fails_without_touching_game_folder() {
    // Missing `<data_dir>/bin/decima/version.dll` returns `not-found: ` and writes nothing.
    let (_root, paths, game) = setup_scene("missing-proxy", false);
    let before = tree(&game.install_dir);
    let rec = ds2_works_now_recipe();
    let mut runner = FakeRunner::new();

    let err = injectors::ensure_applied(&game, &rec, &RouteSettings::new(), &paths, &mut runner)
        .unwrap_err();
    assert!(err.starts_with("not-found: "), "{err}");
    assert!(err.contains("tools/build-win.sh --ds2 --install"), "{err}");
    assert_eq!(tree(&game.install_dir), before);
    assert!(!undo::record_path(&paths.data, DS2_APPID).exists());

    // Orphaned `.flat3d-backup` without `.flat3d-decima` refuses cleanly.
    let (_root, paths, game) = setup_scene("orphan-backup", true);
    fs::write(
        game.install_dir.join("version.dll.flat3d-backup"),
        b"orphan",
    )
    .unwrap();
    let before_orphan = tree(&game.install_dir);
    let err = injectors::ensure_applied(&game, &rec, &RouteSettings::new(), &paths, &mut runner)
        .unwrap_err();
    assert!(err.starts_with("refused: "), "{err}");
    assert_eq!(tree(&game.install_dir), before_orphan);
    assert!(!undo::record_path(&paths.data, DS2_APPID).exists());
}

#[test]
fn decima_route_settings_validate_ranges_modes_and_unknown_keys() {
    assert_eq!(decima::ROUTE.id(), "decima");
    assert_eq!(find_route("decima").map(|r| r.id()), Some("decima"));
    assert!(decima::ROUTE
        .pins_to_fetch(&RouteSettings::new())
        .is_empty());

    // Empty settings use defaults (64.0 mm, 3.0 m, dual).
    assert_eq!(
        check_route_settings(Some("decima"), &RouteSettings::new()),
        Ok(())
    );

    // Boundary and typical valid values pass.
    let valid = route_settings(
        "decima-ipd-mm: 40.0\ndecima-convergence-m: 25.0\ndecima-stereo-mode: dual\n",
    );
    assert_eq!(check_route_settings(Some("decima"), &valid), Ok(()));
    let valid_upper = route_settings(
        "decima-ipd-mm: 85.0\ndecima-convergence-m: 0.5\ndecima-stereo-mode: dual\n",
    );
    assert_eq!(check_route_settings(Some("decima"), &valid_upper), Ok(()));

    // Out-of-range, non-numeric, NaN, bad mode, and unknown keys fail.
    for (bad_key, bad_val) in [
        ("decima-ipd-mm", "39.9"),
        ("decima-ipd-mm", "85.1"),
        ("decima-ipd-mm", "NaN"),
        ("decima-ipd-mm", "wide"),
        ("decima-convergence-m", "0.49"),
        ("decima-convergence-m", "25.1"),
        ("decima-convergence-m", "inf"),
        ("decima-stereo-mode", "aer"),
        ("decima-stereo-mode", "sbs"),
        ("decima-stereo-mode", "DUAL"),
        ("decima-stereo-mode", ""),
        ("decima-unknown", "1"),
        ("uevr-exe", "DS2.exe"),
    ] {
        let map = BTreeMap::from([(bad_key.to_string(), bad_val.to_string())]);
        assert!(
            check_route_settings(Some("decima"), &map).is_err(),
            "expected error for {bad_key}={bad_val:?}"
        );
    }

    // Alternate-eye rendering is retired (ruling 78): `aer` is refused with a message that says so.
    let aer = BTreeMap::from([("decima-stereo-mode".to_string(), "aer".to_string())]);
    let err = check_route_settings(Some("decima"), &aer).unwrap_err();
    assert!(err.contains("ruling 78"), "{err}");
}
