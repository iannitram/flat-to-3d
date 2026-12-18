//! Launch wrapper `prepare_with_route` and `run_with_glasses` tests (`#432`, `#433`, `#434`).

use flat3d_inject::api::GlassesState;
use flat3d_inject::injectors::RouteEnv;
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::recipes::{parse_recipe, Recipe};
use flat3d_inject::runs::{parse_run_record, RunMode};
use flat3d_inject::state;
use flat3d_inject::switches::Settings;
use flat3d_inject::testing::FakeRunner;
use flat3d_inject::wrapper::{
    exec_spec_with, prepare_with_route, record_text, run_with_glasses, FlatReason, Plan,
};
use std::collections::BTreeMap;
use std::path::Path;

const RECIPE: &str = "name: Test game\nstereo-status: works-now\nroute: uevr\nstereo-route: UEVR\nstereo-engine: UE4\nstereo-api: dx11\nstereo-mod: none\nstereo-free: yes\nstereo-safe: yes\nstereo-checked: 2026-11-01\n";

fn s(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| word.to_string()).collect()
}

fn recipe() -> Recipe {
    parse_recipe(42, RECIPE).unwrap()
}

#[test]
fn prepare_with_route_merges_winedlloverrides_and_sets_proton_service() {
    let argv = s(&["proton", "waitforexitandrun", "game.exe"]);
    let env = BTreeMap::from([
        ("HOME".into(), "/h".into()),
        ("SteamAppId".into(), "42".into()),
        ("WINEDLLOVERRIDES".into(), "dinput8,dxgi=n,b".into()),
    ]);
    let settings = Settings::default();
    let rec = recipe();
    let mut route = |_id: u32, _r: &Recipe| -> Result<RouteEnv, String> {
        Ok(RouteEnv {
            env: vec![("WINEDLLOVERRIDES".into(), "dxgi=b".into())],
            unset: vec!["XR_RUNTIME_JSON".into()],
            args: Vec::new(),
        })
    };
    let launch = prepare_with_route(
        &argv,
        &env,
        GlassesState::ThreeD,
        Ok(&settings),
        Ok(Some(&rec)),
        &mut route,
        99,
    );
    assert_eq!(launch.record.mode, RunMode::ThreeD);
    assert_eq!(launch.message, "3d: uevr");
    assert!(launch
        .command
        .env
        .contains(&("WINEDLLOVERRIDES".into(), "dinput8=n,b;dxgi=b".into())));
    assert_eq!(launch.command.unset, ["XR_RUNTIME_JSON"]);
}

#[test]
fn flat_launch_leaves_argv_and_env_untouched_and_writes_reason() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("wrapper-route-flat");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home")).unwrap();
    std::fs::create_dir_all(root.join("run")).unwrap();
    let env = BTreeMap::from([
        (
            "HOME".into(),
            root.join("home").to_string_lossy().into_owned(),
        ),
        (
            "XDG_RUNTIME_DIR".into(),
            root.join("run").to_string_lossy().into_owned(),
        ),
        ("SteamAppId".into(), "42".into()),
    ]);
    let mut paths = EnginePaths::from_env(&env, 1000).unwrap();
    paths.recipe_dirs = vec![root.join("recipes")];
    std::fs::create_dir_all(&paths.recipe_dirs[0]).unwrap();
    std::fs::write(paths.recipe_dirs[0].join("42-test.recipe"), RECIPE).unwrap();

    let argv = s(&["game.exe", "-novid"]);
    for (glasses, reason, code) in [
        (
            GlassesState::NotConnected,
            FlatReason::GlassesNotConnected,
            "glasses-not-connected",
        ),
        (
            GlassesState::Normal,
            FlatReason::GlassesNormalMode,
            "glasses-normal-mode",
        ),
    ] {
        let (launch, res) = run_with_glasses(
            &argv,
            &env,
            &paths,
            glasses,
            77,
            1000,
            &mut FakeRunner::new(),
            |planned| {
                assert_eq!(
                    planned.command,
                    exec_spec_with(
                        &Plan::Flat {
                            reason: reason.clone(),
                        },
                        &argv,
                        &RouteEnv::default()
                    )
                );
                Ok(0)
            },
        );
        assert_eq!(res.unwrap(), 0);
        let rec_file = std::fs::read_to_string(state::run_record_path(
            &paths.state_dir.to_string_lossy(),
            77,
        ))
        .unwrap();
        assert_eq!(parse_run_record(&rec_file).unwrap().mode, RunMode::Flat);
        assert!(record_text(&launch).contains(&format!("reason\t{code}\n")));
    }
}

#[test]
fn steam_game_id_without_steam_app_id_falls_back_to_missing_appid_flat_launch() {
    let argv = s(&["proton", "waitforexitandrun", "EpicGamesLauncher.exe"]);
    let env = BTreeMap::from([
        ("HOME".into(), "/h".into()),
        ("SteamGameId".into(), "42".into()),
    ]);
    let settings = Settings::default();
    let rec = recipe();
    let mut route = |_id: u32, _r: &Recipe| -> Result<RouteEnv, String> {
        panic!("route must not run when SteamAppId is missing");
    };
    let launch = prepare_with_route(
        &argv,
        &env,
        GlassesState::ThreeD,
        Ok(&settings),
        Ok(Some(&rec)),
        &mut route,
        99,
    );
    assert_eq!(launch.record.mode, RunMode::Flat);
    assert_eq!(launch.record.appid, 0);
    assert!(record_text(&launch).contains("reason\tmissing-appid\n"));
}
