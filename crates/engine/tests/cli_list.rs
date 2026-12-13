//! List and status commands, Steam library path helpers, and read-only behavior.

#[path = "support/scenes.rs"]
mod scenes;

use flat3d_inject::api::{ApiError, Response};
use flat3d_inject::cli::{self, Command, Ctx, SideEffect};
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::steam;
use flat3d_inject::testing::FakeRunner;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const GOOD_RECIPE: &str = "\
name: Beta Game\n\
stereo-status: works-now\n\
stereo-route: build: test route\n\
stereo-engine: custom\n\
stereo-api: dx12\n\
stereo-mod: none\n\
stereo-free: yes\n\
stereo-safe: yes\n\
stereo-checked: 2026-10-31\n";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn decode_hex_file(path: &Path) -> Vec<u8> {
    let hex: String = fs::read_to_string(path)
        .unwrap()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

fn run_ctx(ctx: &mut Ctx<'_>, command: Command) -> Result<serde_json::Value, ApiError> {
    let args = vec![command.name().to_string(), "--json".to_string()];
    let out = cli::execute_with(&args, ctx);
    let resp: Response<serde_json::Value> = serde_json::from_str(out.stdout.trim()).unwrap();
    if resp.ok {
        Ok(resp.data.unwrap())
    } else {
        Err(resp.error.unwrap())
    }
}

fn run(paths: &EnginePaths, command: Command) -> Result<serde_json::Value, ApiError> {
    let mut runner = FakeRunner::new();
    let mut ctx = Ctx {
        paths,
        runner: &mut runner,
        json: true,
    };
    run_ctx(&mut ctx, command)
}

#[test]
fn no_steam_gives_an_empty_list() {
    let paths = scenes::no_steam("list-empty");
    assert_eq!(run(&paths, Command::List).unwrap(), serde_json::json!([]));
}

#[test]
fn two_libraries_join_recipe_status_in_name_order_for_both_vdf_forms() {
    for (case, build) in [
        (
            "list-new-vdf",
            scenes::two_libs_new_vdf as fn(&str) -> EnginePaths,
        ),
        (
            "list-old-vdf",
            scenes::two_libs_old_vdf as fn(&str) -> EnginePaths,
        ),
    ] {
        let paths = build(case);
        scenes::write_recipe(&paths, "100-beta.recipe", GOOD_RECIPE);
        let actual = run(&paths, Command::List).unwrap();
        let games = actual.as_array().unwrap();
        assert_eq!(games.len(), 2);
        assert_eq!(games[0]["name"], "alpha game");
        assert_eq!(games[0]["status"], "untested");
        assert_eq!(games[0]["has_recipe"], false);
        assert_eq!(games[1]["name"], "Beta Game");
        assert_eq!(games[1]["status"], "works-now");
        assert_eq!(games[1]["has_recipe"], true);
    }
}

#[test]
fn a_legacy_appid_recipe_is_found_and_joined() {
    let paths = scenes::two_libs_new_vdf("list-legacy-recipe");
    scenes::write_recipe(&paths, "100.recipe", GOOD_RECIPE);
    let games = run(&paths, Command::List).unwrap();
    assert_eq!(games[1]["appid"], 100);
    assert_eq!(games[1]["status"], "works-now");
}

#[test]
fn a_malformed_recipe_is_a_bad_recipe_naming_its_file() {
    let paths = scenes::two_libs_new_vdf("list-bad-recipe");
    scenes::write_recipe(
        &paths,
        "100.recipe",
        &GOOD_RECIPE.replace("works-now", "maybe"),
    );
    let error = run(&paths, Command::List).unwrap_err();
    assert_eq!(error.code, "bad-recipe");
    assert!(error.message.contains("100.recipe"), "{}", error.message);
}

#[test]
fn library_of_and_compatdata_follow_the_expected_search_order() {
    let paths = scenes::two_libs_new_vdf("steam-compatdata");
    let steam_root = paths.home.join(steam::DEFAULT_STEAM_ROOT);
    let games = steam::installed_games(&steam_root).unwrap();
    let game = games.iter().find(|game| game.appid == 200).unwrap();
    let lib2 = game.install_dir.ancestors().nth(3).unwrap().to_path_buf();
    assert_eq!(steam::library_of(game), Some(lib2.clone()));

    let own = lib2.join("steamapps/compatdata/200");
    let root = steam_root.join("steamapps/compatdata/200");
    fs::create_dir_all(&own).unwrap();
    fs::create_dir_all(&root).unwrap();
    assert_eq!(steam::compatdata(&steam_root, game), Some(own.clone()));
    fs::remove_dir_all(&own).unwrap();
    assert_eq!(steam::compatdata(&steam_root, game), Some(root.clone()));
    fs::remove_dir_all(&root).unwrap();
    assert_eq!(steam::compatdata(&steam_root, game), None);
}

#[test]
fn status_reports_all_three_glasses_states_and_malformed_display_error() {
    let root = repo_root();
    let evidence = root.join("docs/notes/evidence/2026-12-06-glasses");
    let display_text = fs::read_to_string(root.join("displays/xreal-one-pro.display")).unwrap();

    let paths = scenes::no_steam("status-glasses");
    let displays = &paths.display_dirs[0];
    fs::create_dir_all(displays).unwrap();
    fs::write(displays.join("xreal-one-pro.display"), &display_text).unwrap();

    // 1. Not connected (missing DRM dir).
    let status = run(&paths, Command::Status).unwrap();
    assert_eq!(status["glasses"], "not-connected");

    // 2. Normal 2D mode from captured hardware evidence.
    let dp1 = paths.drm_dir.join("card0-DP-1");
    fs::create_dir_all(&dp1).unwrap();
    fs::write(dp1.join("status"), "connected\n").unwrap();
    fs::write(
        dp1.join("edid"),
        decode_hex_file(&evidence.join("normal-mode.edid.hex")),
    )
    .unwrap();
    fs::copy(evidence.join("normal-mode.modes.txt"), dp1.join("modes")).unwrap();
    let status = run(&paths, Command::Status).unwrap();
    assert_eq!(status["glasses"], "normal");
    assert!(status["message"].as_str().unwrap().contains("1920x1080"));

    // 3. Full-SBS 3D mode from captured hardware evidence.
    fs::write(
        dp1.join("edid"),
        decode_hex_file(&evidence.join("3d-mode.edid.hex")),
    )
    .unwrap();
    fs::copy(evidence.join("3d-mode.modes.txt"), dp1.join("modes")).unwrap();
    let status = run(&paths, Command::Status).unwrap();
    assert_eq!(status["glasses"], "3d");
    assert!(status["message"].as_str().unwrap().contains("3840x1080"));

    // 4. Malformed .display file returns ApiError("io", ...) naming the file.
    fs::write(displays.join("broken.display"), "name: Broken\n").unwrap();
    let err = run(&paths, Command::Status).unwrap_err();
    assert_eq!(err.code, "io");
    assert!(
        err.message.contains("broken.display"),
        "expected filename in {}",
        err.message
    );
}

#[test]
fn the_binary_prints_one_parseable_list_and_status_json_envelope() {
    let root = repo_root();
    let evidence = root.join("docs/notes/evidence/2026-12-06-glasses");
    let paths = scenes::no_steam("binary-list-json");
    let runtime = paths.state_dir.parent().unwrap();

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_flat3d-inject"))
        .args(["list", "--json"])
        .env_clear()
        .env("HOME", &paths.home)
        .env("XDG_RUNTIME_DIR", runtime)
        .env("FLAT3D_DRM_DIR", &paths.drm_dir)
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<_> = stdout.lines().collect();
    assert_eq!(lines.len(), 1);
    let response: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(response["ok"], true);
    assert_eq!(response["command"], "list");

    let dp1 = paths.drm_dir.join("card0-DP-1");
    fs::create_dir_all(&dp1).unwrap();
    fs::write(dp1.join("status"), "connected\n").unwrap();
    fs::write(
        dp1.join("edid"),
        decode_hex_file(&evidence.join("3d-mode.edid.hex")),
    )
    .unwrap();
    fs::copy(evidence.join("3d-mode.modes.txt"), dp1.join("modes")).unwrap();

    let status_out = std::process::Command::new(env!("CARGO_BIN_EXE_flat3d-inject"))
        .args(["status", "--json"])
        .env_clear()
        .env("HOME", &paths.home)
        .env("XDG_RUNTIME_DIR", runtime)
        .env("FLAT3D_SRC_DIR", &root)
        .env("FLAT3D_DRM_DIR", &paths.drm_dir)
        .output()
        .unwrap();
    assert!(status_out.status.success());
    let status_stdout = String::from_utf8(status_out.stdout).unwrap();
    let status_lines: Vec<_> = status_stdout.lines().collect();
    assert_eq!(status_lines.len(), 1);
    let status_resp: serde_json::Value = serde_json::from_str(status_lines[0]).unwrap();
    assert_eq!(status_resp["ok"], true);
    assert_eq!(status_resp["command"], "status");
    assert_eq!(status_resp["data"]["glasses"], "3d");
}

fn tree_bytes(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn visit(root: &Path, dir: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(root, &path, files);
            } else {
                files.insert(
                    path.strip_prefix(root).unwrap().to_path_buf(),
                    fs::read(path).unwrap(),
                );
            }
        }
    }
    let mut files = BTreeMap::new();
    if root.exists() {
        visit(root, root, &mut files);
    }
    files
}

#[test]
fn list_and_status_are_read_only_and_the_registry_says_read_only() {
    let paths = scenes::two_libs_new_vdf("effects-read-only");
    scenes::write_recipe(&paths, "100.recipe", GOOD_RECIPE);
    let before_home = tree_bytes(&paths.home);
    let runtime = paths.state_dir.parent().unwrap();
    let before_runtime = tree_bytes(runtime);

    let mut runner = FakeRunner::new();
    let mut ctx = Ctx {
        paths: &paths,
        runner: &mut runner,
        json: true,
    };
    run_ctx(&mut ctx, Command::List).unwrap();
    run_ctx(&mut ctx, Command::Status).unwrap();
    assert!(runner.ran.is_empty());
    assert_eq!(tree_bytes(&paths.home), before_home);
    assert_eq!(tree_bytes(runtime), before_runtime);

    for name in ["list", "status"] {
        let row = cli::COMMANDS.iter().find(|row| row.id == name).unwrap();
        assert_eq!(row.effects, &[SideEffect::ReadOnly]);
    }
}
