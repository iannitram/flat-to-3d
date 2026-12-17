//! 007 First Light (`glacier` route, `#298`, `SPEC.md` M31 & M40) fake `Retail/` game-folder
//! staging, unified change-journal reuse, byte-for-byte undo restoration, CLI catalog listing,
//! and `glacier-*` setting validation tests.

use flat3d_inject::api::Response;
use flat3d_inject::cli::{self, Ctx};
use flat3d_inject::injectors::{self, find_route, glacier, RouteHandler};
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

const BOND_APPID: u32 = 3768760;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn temp_root(label: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("flat3d-glacier-{}-{label}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn setup_scene(label: &str, install_plugin: bool) -> (PathBuf, EnginePaths, Game) {
    let root = temp_root(label);
    let home = root.join("home");
    let runtime = root.join("runtime");
    let drm_dir = root.join("drm");
    let steamapps = home.join(".local/share/Steam/steamapps");
    let game_dir = steamapps.join("common/007 First Light");
    let retail_dir = game_dir.join("Retail");
    fs::create_dir_all(&retail_dir).unwrap();
    fs::create_dir_all(&runtime).unwrap();
    fs::create_dir_all(&drm_dir).unwrap();
    fs::write(retail_dir.join("007FirstLight.exe"), b"MZ-fake-007-exe").unwrap();
    fs::write(retail_dir.join("thumbs.dat"), b"xtea-encrypted-config").unwrap();

    fs::write(
        steamapps.join("libraryfolders.vdf"),
        format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t\t\"apps\"\n\t\t{{\n\t\t\t\"{BOND_APPID}\"\t\t\"1000\"\n\t\t}}\n\t}}\n}}\n",
            home.join(".local/share/Steam").display()
        ),
    )
    .unwrap();
    fs::write(
        steamapps.join(format!("appmanifest_{BOND_APPID}.acf")),
        format!(
            "\"AppState\"\n{{\n\t\"appid\"\t\t\"{BOND_APPID}\"\n\t\"Universe\"\t\t\"1\"\n\t\"name\"\t\t\"007 First Light\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"007 First Light\"\n}}\n"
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

    if install_plugin {
        let plugin_bin = paths.data.join(glacier::PLUGIN_REL_PATH);
        fs::create_dir_all(plugin_bin.parent().unwrap()).unwrap();
        fs::write(&plugin_bin, b"MZ-glacier-dinput8-stereo-plugin").unwrap();
    }

    let game = Game {
        appid: BOND_APPID,
        name: "007 First Light".into(),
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

fn bond_works_now_recipe_and_settings() -> (Recipe, RouteSettings) {
    let (_, text) = find_recipe(&[repo_root().join("recipes")], &StoreKey::Steam(BOND_APPID))
        .unwrap()
        .expect("shipped 3768760-007-first-light.recipe");
    let mut rec = parse_recipe(BOND_APPID, &text).unwrap();
    check_recipe(&rec).unwrap();
    assert_eq!(rec.route_id.as_deref(), Some("glacier"));
    assert_eq!(rec.status, "build");
    let settings = route_settings(&text);
    check_route_settings(rec.route_id.as_deref(), &settings).unwrap();
    rec.status = "works-now".into();
    (rec, settings)
}

#[test]
fn cli_list_and_rows_show_007_first_light_with_its_glacier_recipe() {
    let (_root, paths, _game) = setup_scene("cli-list", true);

    let shipped = load_recipes(&repo_root().join("recipes")).unwrap();
    let bond = shipped.get(&BOND_APPID).expect("3768760 recipe loaded");
    assert_eq!(bond.name, "007 First Light");
    assert_eq!(bond.status, "build");
    assert_eq!(bond.route_id.as_deref(), Some("glacier"));
    assert_eq!(bond.engine, "glacier");
    assert_eq!(bond.api, "dx12");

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
    assert_eq!(arr[0]["appid"], BOND_APPID);
    assert_eq!(arr[0]["store_key"], "steam:3768760");
    assert_eq!(arr[0]["name"], "007 First Light");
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
    assert_eq!(rows_arr[0]["appid"], BOND_APPID);
    assert_eq!(rows_arr[0]["name"], "007 First Light");
    assert_eq!(rows_arr[0]["status"], "build");
    assert_eq!(rows_arr[0]["plays_3d"], false);
}

#[test]
fn glacier_ensure_applied_and_undo_restore_fake_retail_folder_byte_for_byte() {
    // Case A: clean `Retail/` folder with no prior `dinput8.dll`.
    let (_root, paths, game) = setup_scene("roundtrip-clean", true);
    let before = tree(&game.install_dir);
    let (rec, settings) = bond_works_now_recipe_and_settings();
    let mut runner = FakeRunner::new();

    let env = injectors::ensure_applied(&game, &rec, &settings, &paths, &mut runner).unwrap();
    assert_eq!(
        env.env,
        vec![("WINEDLLOVERRIDES".to_string(), "dinput8=n,b".to_string())]
    );
    assert!(env.unset.is_empty());
    assert!(runner.ran.is_empty());

    let retail = game.install_dir.join("Retail");
    assert_eq!(
        fs::read(retail.join("dinput8.dll")).unwrap(),
        b"MZ-glacier-dinput8-stereo-plugin"
    );
    assert!(retail.join(".flat3d-glacier").is_file());
    let ini = fs::read_to_string(retail.join("flat3d-glacier.ini")).unwrap();
    for expected in [
        "ipd_mm=64.0",
        "checked_build=27382578",
        "offline=1",
        "sbs_width=3840",
        "sbs_height=1080",
        "eye_width=1920",
        "eye_height=1080",
    ] {
        assert!(ini.contains(expected), "missing {expected} in:\n{ini}");
    }

    undo::undo_game(&paths.data, BOND_APPID).unwrap();
    assert_eq!(tree(&game.install_dir), before);
    assert!(!undo::record_path(&paths.data, BOND_APPID).exists());

    // Case B: pre-existing `Retail/dinput8.dll` and `Retail/flat3d-glacier.ini` backed up & restored.
    let (_root, paths, game) = setup_scene("roundtrip-replace", true);
    let retail = game.install_dir.join("Retail");
    fs::write(retail.join("dinput8.dll"), b"MZ-preexisting-zkntsdk-dll").unwrap();
    fs::write(retail.join("flat3d-glacier.ini"), b"# user custom ini\n").unwrap();
    let before_replace = tree(&game.install_dir);

    injectors::ensure_applied(&game, &rec, &settings, &paths, &mut runner).unwrap();
    assert_eq!(
        fs::read(retail.join("dinput8.dll")).unwrap(),
        b"MZ-glacier-dinput8-stereo-plugin"
    );
    assert!(retail.join("dinput8.dll.flat3d-backup").is_file());
    assert!(retail.join("flat3d-glacier.ini.flat3d-backup").is_file());

    undo::undo_game(&paths.data, BOND_APPID).unwrap();
    assert_eq!(tree(&game.install_dir), before_replace);

    // Case C: newly created nested `glacier-exe-dir` (`bin/Retail`) recorded via `create_dir_all`
    // and removed deepest-first on `undo_game`.
    let (_root, paths, game) = setup_scene("roundtrip-created-dir", true);
    let before_nested = tree(&game.install_dir);
    let custom_dir_settings = BTreeMap::from([
        ("glacier-exe-dir".to_string(), "bin/Retail".to_string()),
        ("glacier-ipd-mm".to_string(), "63.5".to_string()),
        ("glacier-offline".to_string(), "no".to_string()),
    ]);
    injectors::ensure_applied(&game, &rec, &custom_dir_settings, &paths, &mut runner).unwrap();
    assert!(game.install_dir.join("bin/Retail/dinput8.dll").is_file());
    let custom_ini =
        fs::read_to_string(game.install_dir.join("bin/Retail/flat3d-glacier.ini")).unwrap();
    assert!(custom_ini.contains("ipd_mm=63.5"), "{custom_ini}");
    assert!(custom_ini.contains("offline=0"), "{custom_ini}");
    assert!(!custom_ini.contains("checked_build="), "{custom_ini}");

    let journal = Journal::from_text(
        &fs::read_to_string(undo::record_path(&paths.data, BOND_APPID)).unwrap(),
    )
    .unwrap();
    assert_eq!(journal.created_dirs().len(), 2);

    undo::undo_game(&paths.data, BOND_APPID).unwrap();
    assert_eq!(tree(&game.install_dir), before_nested);
}

#[test]
fn glacier_repeat_ensure_applied_is_idempotent_and_restages_on_setting_change() {
    let (_root, paths, game) = setup_scene("idempotent-and-restage", true);
    let retail = game.install_dir.join("Retail");
    fs::write(retail.join("dinput8.dll"), b"MZ-original-dinput8-mod").unwrap();
    let before = tree(&game.install_dir);
    let (rec, initial) = bond_works_now_recipe_and_settings();
    let mut runner = FakeRunner::new();

    let first_env = injectors::ensure_applied(&game, &rec, &initial, &paths, &mut runner).unwrap();
    let journal_path = undo::record_path(&paths.data, BOND_APPID);
    let first_journal_bytes = fs::read(&journal_path).unwrap();
    let first_journal_text = String::from_utf8(first_journal_bytes.clone()).unwrap();
    assert!(first_journal_text.starts_with(JOURNAL_HEADER));
    let first_tree = tree(&game.install_dir);

    // Repeat call with identical settings reuses `flat3d-journal 1` with zero disk churn.
    let second_env = injectors::ensure_applied(&game, &rec, &initial, &paths, &mut runner).unwrap();
    assert_eq!(second_env, first_env);
    assert_eq!(fs::read(&journal_path).unwrap(), first_journal_bytes);
    assert_eq!(tree(&game.install_dir), first_tree);
    let parsed_first = Journal::from_text(&first_journal_text).unwrap();
    assert_eq!(parsed_first.replaced_files().len(), 1);

    // Changing `glacier-ipd-mm` and `glacier-offline` rolls back first, re-stages cleanly, and
    // preserves the original `Retail/dinput8.dll` backup so undo restores byte-for-byte.
    let updated = BTreeMap::from([
        ("glacier-exe-dir".to_string(), "Retail".to_string()),
        ("glacier-ipd-mm".to_string(), "67.0".to_string()),
        ("glacier-checked-build".to_string(), "26430236".to_string()),
        ("glacier-offline".to_string(), "no".to_string()),
    ]);
    let updated_env =
        injectors::ensure_applied(&game, &rec, &updated, &paths, &mut runner).unwrap();
    assert_eq!(updated_env, first_env);
    let updated_ini = fs::read_to_string(retail.join("flat3d-glacier.ini")).unwrap();
    assert!(updated_ini.contains("ipd_mm=67.0"), "{updated_ini}");
    assert!(updated_ini.contains("offline=0"), "{updated_ini}");

    let updated_journal = Journal::from_text(&fs::read_to_string(&journal_path).unwrap()).unwrap();
    assert_eq!(updated_journal.applied.as_ref().unwrap().settings, updated);
    assert_eq!(updated_journal.replaced_files().len(), 1);

    undo::undo_game(&paths.data, BOND_APPID).unwrap();
    assert_eq!(tree(&game.install_dir), before);
}

#[test]
fn glacier_missing_plugin_dll_or_orphaned_backup_fails_without_touching_game_folder() {
    let (_root, paths, game) = setup_scene("missing-plugin", false);
    let before = tree(&game.install_dir);
    let (rec, settings) = bond_works_now_recipe_and_settings();
    let mut runner = FakeRunner::new();

    let err = injectors::ensure_applied(&game, &rec, &settings, &paths, &mut runner).unwrap_err();
    assert_eq!(
        err,
        "not-found: 007 First Light Glacier plugin DLL is not installed; run tools/build-win.sh --007 --install"
    );
    assert_eq!(tree(&game.install_dir), before);
    assert!(!undo::record_path(&paths.data, BOND_APPID).exists());

    // Orphaned `.flat3d-backup` without `.flat3d-glacier` refuses cleanly.
    let (_root, paths, game) = setup_scene("orphan-backup", true);
    fs::write(
        game.install_dir.join("Retail/dinput8.dll.flat3d-backup"),
        b"orphan",
    )
    .unwrap();
    let before_orphan = tree(&game.install_dir);
    let err = injectors::ensure_applied(&game, &rec, &settings, &paths, &mut runner).unwrap_err();
    assert!(err.starts_with("refused: "), "{err}");
    assert_eq!(tree(&game.install_dir), before_orphan);
    assert!(!undo::record_path(&paths.data, BOND_APPID).exists());
}

#[test]
fn glacier_route_settings_validate_paths_ranges_flags_and_unknown_keys() {
    assert_eq!(glacier::ROUTE.id(), "glacier");
    assert_eq!(find_route("glacier").map(|r| r.id()), Some("glacier"));
    assert!(glacier::ROUTE
        .pins_to_fetch(&RouteSettings::new())
        .is_empty());

    // Empty settings use defaults (`Retail`, `64.0`, `None`, `offline = yes`).
    assert_eq!(
        check_route_settings(Some("glacier"), &RouteSettings::new()),
        Ok(())
    );

    let valid = route_settings(
        "glacier-exe-dir: Retail\nglacier-ipd-mm: 40.0\nglacier-checked-build: 26430236\nglacier-offline: yes\n",
    );
    assert_eq!(check_route_settings(Some("glacier"), &valid), Ok(()));

    let valid_nested = route_settings(
        "glacier-exe-dir: bin/Retail\nglacier-ipd-mm: 85.0\nglacier-checked-build: 1\nglacier-offline: no\n",
    );
    assert_eq!(check_route_settings(Some("glacier"), &valid_nested), Ok(()));

    for (bad_key, bad_val) in [
        ("glacier-exe-dir", ""),
        ("glacier-exe-dir", "/Retail"),
        ("glacier-exe-dir", "../Retail"),
        ("glacier-exe-dir", "Retail/../bin"),
        ("glacier-exe-dir", "."),
        ("glacier-exe-dir", "Retail/"),
        ("glacier-exe-dir", "Retail\\sub"),
        ("glacier-exe-dir", "C:Retail"),
        ("glacier-ipd-mm", "39.9"),
        ("glacier-ipd-mm", "85.1"),
        ("glacier-ipd-mm", "NaN"),
        ("glacier-ipd-mm", "inf"),
        ("glacier-ipd-mm", "wide"),
        ("glacier-checked-build", ""),
        ("glacier-checked-build", "26430236-beta"),
        ("glacier-checked-build", "abc"),
        ("glacier-offline", "true"),
        ("glacier-offline", "1"),
        ("glacier-offline", "YES"),
        ("glacier-offline", ""),
        ("glacier-unknown", "1"),
        ("decima-ipd-mm", "64.0"),
    ] {
        let map = BTreeMap::from([(bad_key.to_string(), bad_val.to_string())]);
        assert!(
            check_route_settings(Some("glacier"), &map).is_err(),
            "expected error for {bad_key}={bad_val:?}"
        );
    }
}
