//! Table-driven and cross-caller contract tests for `launch_decision` (`#432`, `#433`, `#434`).

use flat3d_inject::api::{Game, GlassesState};
use flat3d_inject::collection::three_d_ready_appids;
use flat3d_inject::injectors::{check_injectable, RouteEnv};
use flat3d_inject::launch_decision::{decide, FlatReason, LaunchDecision, DECISION_FLAT_CODES};
use flat3d_inject::recipes::{Recipe, StoreKey};
use flat3d_inject::rows::{flat_reason, game_rows};
use flat3d_inject::runs::RunMode;
use flat3d_inject::switches::Settings;
use flat3d_inject::wrapper::{plan, prepare_with_route, record_text, FLAT_REASONS};
use std::collections::{BTreeMap, BTreeSet};

/// Helper constructing a synthetic [`Recipe`] for decision-table cases.
fn mk_recipe(
    appid: u32,
    name: &str,
    route_id: Option<&str>,
    stereo_route: &str,
    status: &str,
    safe: &str,
) -> Recipe {
    Recipe {
        appid,
        name: name.into(),
        status: status.into(),
        route_id: route_id.map(str::to_string),
        route: stereo_route.into(),
        engine: "UE5".into(),
        api: "dx12".into(),
        mod_url: "none".into(),
        free: "yes".into(),
        safe: safe.into(),
        checked: "2026-12-11".into(),
        depth: Default::default(),
    }
}

/// Helper constructing a synthetic [`Game`] matching `recipe` (or untested without a recipe).
fn mk_game(appid: u32, name: &str, recipe: Option<&Recipe>) -> Game {
    Game {
        appid,
        store_key: format!("steam:{appid}"),
        name: name.into(),
        install_dir: format!("/games/{appid}"),
        status: recipe.map_or_else(|| "untested".into(), |r| r.status.clone()),
        has_recipe: recipe.is_some(),
    }
}

#[test]
fn glasses_state_wire_tokens_and_predicates() {
    for (state, token, is_3d) in [
        (GlassesState::NotConnected, "not-connected", false),
        (GlassesState::Normal, "normal", false),
        (GlassesState::ThreeD, "3d", true),
    ] {
        assert_eq!(state.as_str(), token);
        assert_eq!(state.is_3d(), is_3d);
        let json = serde_json::to_string(&state).unwrap();
        assert_eq!(json, format!("\"{token}\""));
        let round: GlassesState = serde_json::from_str(&json).unwrap();
        assert_eq!(round, state);
    }
}

#[test]
fn decision_table_covers_all_flat_and_3d_cases() {
    let uevr_ok = mk_recipe(10, "Ace Combat 7", Some("uevr"), "UEVR", "works-now", "yes");
    let geo11_ok = mk_recipe(20, "Control", Some("geo11"), "geo-11", "works-now", "yes");
    let aw2_ok = mk_recipe(
        30,
        "Alan Wake 2",
        Some("aw2"),
        "aw2 stereo proxy",
        "works-now",
        "yes",
    );
    let unsafe_rec = mk_recipe(
        50,
        "Online Shooter",
        Some("uevr"),
        "uevr",
        "works-now",
        "no",
    );
    let build_rec = mk_recipe(
        60,
        "DEATH STRANDING 2",
        None,
        "build: decima hook",
        "build",
        "yes",
    );
    let likely_rec = mk_recipe(70, "Likely Game", Some("geo11"), "geo-11", "likely", "yes");
    // Even if `stereo-route` says `"uevr"`, missing `route:` (`route_id: None`) is never 3D.
    let no_route_rec = mk_recipe(80, "Routeless Game", None, "uevr", "works-now", "yes");
    let unknown_route_rec = mk_recipe(
        81,
        "Unknown Route",
        Some("reshade"),
        "uevr",
        "works-now",
        "yes",
    );

    struct Case<'a> {
        label: &'static str,
        glasses: GlassesState,
        switch_on: bool,
        recipe: Option<&'a Recipe>,
        expected: LaunchDecision,
        expected_code: Option<&'static str>,
        expected_ui: Option<&'static str>,
    }

    let cases = [
        // 1. Glasses not connected
        Case {
            label: "glasses-not-connected",
            glasses: GlassesState::NotConnected,
            switch_on: true,
            recipe: Some(&uevr_ok),
            expected: LaunchDecision::Flat {
                reason: FlatReason::GlassesNotConnected,
            },
            expected_code: Some("glasses-not-connected"),
            expected_ui: Some("Glasses are not connected"),
        },
        // 2. Glasses in normal 2D mode
        Case {
            label: "glasses-normal-mode",
            glasses: GlassesState::Normal,
            switch_on: true,
            recipe: Some(&uevr_ok),
            expected: LaunchDecision::Flat {
                reason: FlatReason::GlassesNormalMode,
            },
            expected_code: Some("glasses-normal-mode"),
            expected_ui: Some("Glasses are in normal mode (switch to 3D mode)"),
        },
        // 3. Glasses in 3D mode, per-game 3D switch off
        Case {
            label: "glasses-3d-switch-off",
            glasses: GlassesState::ThreeD,
            switch_on: false,
            recipe: Some(&uevr_ok),
            expected: LaunchDecision::Flat {
                reason: FlatReason::SwitchOff,
            },
            expected_code: Some("game-switch-off"),
            expected_ui: Some("3D switch is off"),
        },
        // 4. No recipe (even if glasses unplugged and switch off, static blocker wins)
        Case {
            label: "no-recipe",
            glasses: GlassesState::NotConnected,
            switch_on: false,
            recipe: None,
            expected: LaunchDecision::Flat {
                reason: FlatReason::NoRecipe,
            },
            expected_code: Some("no-recipe"),
            expected_ui: Some("No recipe yet"),
        },
        // 5a. Unsafe recipe (checked before status, route, switch, and glasses)
        Case {
            label: "recipe-not-safe",
            glasses: GlassesState::NotConnected,
            switch_on: false,
            recipe: Some(&unsafe_rec),
            expected: LaunchDecision::Flat {
                reason: FlatReason::NotSafe { safe: "no".into() },
            },
            expected_code: Some("not-safe"),
            expected_ui: Some("Not safe to inject"),
        },
        // 5b. Recipe not works-now (build)
        Case {
            label: "recipe-status-build",
            glasses: GlassesState::NotConnected,
            switch_on: false,
            recipe: Some(&build_rec),
            expected: LaunchDecision::Flat {
                reason: FlatReason::NotWorksNow {
                    status: "build".into(),
                },
            },
            expected_code: Some("not-works-now"),
            expected_ui: Some("Status is In-progress"),
        },
        // 5c. Recipe not works-now (likely)
        Case {
            label: "recipe-status-likely",
            glasses: GlassesState::ThreeD,
            switch_on: true,
            recipe: Some(&likely_rec),
            expected: LaunchDecision::Flat {
                reason: FlatReason::NotWorksNow {
                    status: "likely".into(),
                },
            },
            expected_code: Some("not-works-now"),
            expected_ui: Some("Status is Likely"),
        },
        // 6a. Missing route key (stereo-route ignored)
        Case {
            label: "recipe-route-none",
            glasses: GlassesState::ThreeD,
            switch_on: true,
            recipe: Some(&no_route_rec),
            expected: LaunchDecision::Flat {
                reason: FlatReason::NoRoute {
                    route: "none".into(),
                },
            },
            expected_code: Some("no-route"),
            expected_ui: Some("No stereo route"),
        },
        // 6b. Unknown route id
        Case {
            label: "recipe-route-unknown",
            glasses: GlassesState::NotConnected,
            switch_on: false,
            recipe: Some(&unknown_route_rec),
            expected: LaunchDecision::Flat {
                reason: FlatReason::NoRoute {
                    route: "reshade".into(),
                },
            },
            expected_code: Some("no-route"),
            expected_ui: Some("No stereo route"),
        },
        // 7a. ThreeD with route "uevr"
        Case {
            label: "3d-uevr",
            glasses: GlassesState::ThreeD,
            switch_on: true,
            recipe: Some(&uevr_ok),
            expected: LaunchDecision::ThreeD {
                route: "uevr".into(),
            },
            expected_code: None,
            expected_ui: None,
        },
        // 7b. ThreeD with route "geo11"
        Case {
            label: "3d-geo11",
            glasses: GlassesState::ThreeD,
            switch_on: true,
            recipe: Some(&geo11_ok),
            expected: LaunchDecision::ThreeD {
                route: "geo11".into(),
            },
            expected_code: None,
            expected_ui: None,
        },
        // 7c. ThreeD with route "aw2"
        Case {
            label: "3d-aw2",
            glasses: GlassesState::ThreeD,
            switch_on: true,
            recipe: Some(&aw2_ok),
            expected: LaunchDecision::ThreeD {
                route: "aw2".into(),
            },
            expected_code: None,
            expected_ui: None,
        },
    ];

    for case in cases {
        let got = decide(case.glasses, case.switch_on, case.recipe);
        assert_eq!(got, case.expected, "case {}", case.label);
        assert_eq!(
            plan(case.glasses, case.switch_on, case.recipe),
            case.expected,
            "wrapper::plan mismatch on {}",
            case.label
        );
        assert_eq!(
            flat_reason(case.glasses, case.switch_on, case.recipe).as_deref(),
            case.expected_ui,
            "rows::flat_reason mismatch on {}",
            case.label
        );

        match &got {
            LaunchDecision::Flat { reason } => {
                assert_eq!(Some(reason.code()), case.expected_code, "{}", case.label);
                assert_eq!(
                    Some(reason.ui_reason().as_str()),
                    case.expected_ui,
                    "{}",
                    case.label
                );
                assert_eq!(
                    FlatReason::code_from_ui_reason(&reason.ui_reason()),
                    Some(reason.code()),
                    "round-trip code_from_ui_reason failed on {}",
                    case.label
                );
                assert!(DECISION_FLAT_CODES.contains(&reason.code()));
                assert!(FLAT_REASONS.contains(&reason.code()));
            }
            LaunchDecision::ThreeD { .. } => {
                assert!(case.expected_code.is_none());
                assert!(case.expected_ui.is_none());
                assert_eq!(check_injectable(case.recipe.unwrap()), Ok(()));
            }
        }
    }
}

#[test]
fn wrapper_rows_inject_and_collection_all_agree_on_unified_decision() {
    let r_on = mk_recipe(100, "Ready On", Some("uevr"), "uevr", "works-now", "yes");
    let r_off = mk_recipe(
        101,
        "Ready Switch Off",
        Some("geo11"),
        "geo-11",
        "works-now",
        "yes",
    );
    let r_unsafe = mk_recipe(
        102,
        "Unsafe Game",
        Some("uevr"),
        "uevr",
        "works-now",
        "offline",
    );
    let r_build = mk_recipe(103, "Build Game", None, "build: port", "build", "yes");
    let r_noroute = mk_recipe(104, "No Route Game", None, "uevr", "works-now", "yes");

    let recipes = BTreeMap::from([
        (StoreKey::Steam(100), r_on.clone()),
        (StoreKey::Steam(101), r_off.clone()),
        (StoreKey::Steam(102), r_unsafe.clone()),
        (StoreKey::Steam(103), r_build.clone()),
        (StoreKey::Steam(104), r_noroute.clone()),
    ]);
    let games = vec![
        mk_game(100, "Ready On", Some(&r_on)),
        mk_game(101, "Ready Switch Off", Some(&r_off)),
        mk_game(102, "Unsafe Game", Some(&r_unsafe)),
        mk_game(103, "Build Game", Some(&r_build)),
        mk_game(104, "No Route Game", Some(&r_noroute)),
        mk_game(105, "No Recipe Game", None),
    ];
    let settings = Settings {
        off: BTreeSet::from([101]),
        ..Default::default()
    };

    // 1. Collection holds ONLY appid 100 (works-now, safe, valid route, AND switch on).
    assert_eq!(three_d_ready_appids(&games, &recipes, &settings), vec![100]);

    // 2. In 3D glasses mode, rows::game_rows marks ONLY appid 100 as plays_3d.
    let rows_3d = game_rows(&games, &recipes, "all", &settings, GlassesState::ThreeD);
    let by_id: BTreeMap<u32, _> = rows_3d.into_iter().map(|r| (r.appid, r)).collect();
    assert!(by_id[&100].plays_3d);
    assert_eq!(by_id[&100].flat_reason, None);
    assert_eq!(by_id[&101].flat_reason.as_deref(), Some("3D switch is off"));
    assert_eq!(
        by_id[&102].flat_reason.as_deref(),
        Some("Not safe to inject")
    );
    assert_eq!(
        by_id[&103].flat_reason.as_deref(),
        Some("Status is In-progress")
    );
    assert_eq!(by_id[&104].flat_reason.as_deref(), Some("No stereo route"));
    assert_eq!(by_id[&105].flat_reason.as_deref(), Some("No recipe yet"));

    // 3. In Normal glasses mode, appid 100 explains normal mode while static/switch reasons stay steady.
    let rows_normal = game_rows(&games, &recipes, "all", &settings, GlassesState::Normal);
    let by_id_normal: BTreeMap<u32, _> = rows_normal.into_iter().map(|r| (r.appid, r)).collect();
    assert_eq!(
        by_id_normal[&100].flat_reason.as_deref(),
        Some("Glasses are in normal mode (switch to 3D mode)")
    );
    assert_eq!(
        by_id_normal[&101].flat_reason.as_deref(),
        Some("3D switch is off")
    );
    assert_eq!(
        by_id_normal[&103].flat_reason.as_deref(),
        Some("Status is In-progress")
    );
    assert_eq!(
        by_id_normal[&105].flat_reason.as_deref(),
        Some("No recipe yet")
    );

    // 4. wrapper::prepare_with_route produces matching flat reason codes and notes.
    let argv = vec!["game.exe".to_string()];
    let mut noop_route = |_: u32, _: &Recipe| Ok(RouteEnv::default());
    for (appid, glasses, want_mode, want_reason) in [
        (100u32, GlassesState::ThreeD, RunMode::ThreeD, None),
        (
            100,
            GlassesState::NotConnected,
            RunMode::Flat,
            Some("glasses-not-connected"),
        ),
        (
            100,
            GlassesState::Normal,
            RunMode::Flat,
            Some("glasses-normal-mode"),
        ),
        (
            101,
            GlassesState::ThreeD,
            RunMode::Flat,
            Some("game-switch-off"),
        ),
        (102, GlassesState::ThreeD, RunMode::Flat, Some("not-safe")),
        (
            103,
            GlassesState::ThreeD,
            RunMode::Flat,
            Some("not-works-now"),
        ),
        (104, GlassesState::ThreeD, RunMode::Flat, Some("no-route")),
        (105, GlassesState::ThreeD, RunMode::Flat, Some("no-recipe")),
    ] {
        let env = BTreeMap::from([
            ("HOME".into(), "/tmp/h".into()),
            ("SteamAppId".into(), appid.to_string()),
        ]);
        let launch = prepare_with_route(
            &argv,
            &env,
            glasses,
            Ok(&settings),
            Ok(recipes.get(&StoreKey::Steam(appid))),
            &mut noop_route,
            500,
        );
        assert_eq!(launch.record.mode, want_mode, "appid={appid} {glasses:?}");
        let text = record_text(&launch);
        if let Some(code) = want_reason {
            assert!(
                text.contains(&format!("reason\t{code}\n")),
                "expected reason {code} in:\n{text}"
            );
        } else {
            assert!(
                !text.contains("\nreason\t"),
                "unexpected reason in:\n{text}"
            );
        }
    }
}

#[test]
fn wrapper_io_fallback_reasons_map_to_canonical_codes() {
    let argv = vec!["game.exe".to_string()];
    let rec = mk_recipe(42, "Ready", Some("uevr"), "uevr", "works-now", "yes");
    let settings = Settings::default();
    let mut ok_route = |_: u32, _: &Recipe| Ok(RouteEnv::default());

    // Missing SteamAppId
    let missing_appid = prepare_with_route(
        &argv,
        &BTreeMap::from([("HOME".into(), "/tmp/h".into())]),
        GlassesState::ThreeD,
        Ok(&settings),
        Ok(Some(&rec)),
        &mut ok_route,
        1,
    );
    assert!(record_text(&missing_appid).contains("reason\tmissing-appid\n"));

    let valid_env = BTreeMap::from([
        ("HOME".into(), "/tmp/h".into()),
        ("SteamAppId".into(), "42".into()),
    ]);

    // Settings read error
    let settings_err = prepare_with_route(
        &argv,
        &valid_env,
        GlassesState::ThreeD,
        Err("permission denied".into()),
        Ok(Some(&rec)),
        &mut ok_route,
        2,
    );
    assert!(record_text(&settings_err).contains("reason\tsettings-error\n"));

    // Recipe parse/check error
    let recipe_err = prepare_with_route(
        &argv,
        &valid_env,
        GlassesState::ThreeD,
        Ok(&settings),
        Err("invalid status".into()),
        &mut ok_route,
        3,
    );
    assert!(record_text(&recipe_err).contains("reason\trecipe-error\n"));

    // Route application error & missing HOME
    let mut failing_route =
        |_: u32, _: &Recipe| -> Result<RouteEnv, String> { Err("pin missing".into()) };
    let route_err = prepare_with_route(
        &argv,
        &valid_env,
        GlassesState::ThreeD,
        Ok(&settings),
        Ok(Some(&rec)),
        &mut failing_route,
        4,
    );
    assert!(record_text(&route_err).contains("reason\troute-error\n"));

    let no_home_err = prepare_with_route(
        &argv,
        &BTreeMap::from([("SteamAppId".into(), "42".into())]),
        GlassesState::ThreeD,
        Ok(&settings),
        Ok(Some(&rec)),
        &mut ok_route,
        5,
    );
    assert!(record_text(&no_home_err).contains("reason\troute-error\n"));
}

#[test]
fn live_drm_sysfs_drives_rows_and_wrapper_run_with_end_to_end() {
    use flat3d_inject::cli::{self, Ctx, ViewCommand};
    use flat3d_inject::paths::EnginePaths;
    use flat3d_inject::testing::FakeRunner;
    use flat3d_inject::wrapper::run_with;
    use std::fs;
    use std::path::Path;

    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let evidence = repo.join("docs/notes/evidence/2026-12-06-glasses");
    let decode_hex = |name: &str| -> Vec<u8> {
        let hex: String = fs::read_to_string(evidence.join(name))
            .unwrap()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    };

    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("live-drm-launch-decision");
    let _ = fs::remove_dir_all(&root);
    let home = root.join("home");
    let rt = root.join("rt");
    let drm = root.join("drm");
    let steam = home.join(".local/share/Steam/steamapps");
    fs::create_dir_all(steam.join("common/Beta")).unwrap();
    fs::create_dir_all(&rt).unwrap();
    fs::create_dir_all(drm.join("card0-DP-1")).unwrap();
    fs::write(
        steam.join("libraryfolders.vdf"),
        format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
            home.join(".local/share/Steam").display()
        ),
    )
    .unwrap();
    fs::write(
        steam.join("appmanifest_100.acf"),
        r#""AppState"
{
	"appid"		"100"
	"name"		"Beta"
	"installdir"		"Beta"
	"StateFlags"		"4"
}
"#,
    )
    .unwrap();

    let env = BTreeMap::from([
        ("HOME".into(), home.to_string_lossy().into_owned()),
        ("XDG_RUNTIME_DIR".into(), rt.to_string_lossy().into_owned()),
        ("FLAT3D_DRM_DIR".into(), drm.to_string_lossy().into_owned()),
        ("FLAT3D_SRC_DIR".into(), repo.to_string_lossy().into_owned()),
        ("SteamAppId".into(), "100".into()),
    ]);
    let mut paths = EnginePaths::from_env(&env, 1000).unwrap();
    paths.recipe_dirs = vec![root.join("recipes")];
    fs::create_dir_all(&paths.recipe_dirs[0]).unwrap();
    fs::write(
        paths.recipe_dirs[0].join("100-beta.recipe"),
        "name: Beta\nstereo-status: works-now\nroute: aw2\nstereo-route: aw2 demo\nstereo-engine: Custom\nstereo-api: dx12\nstereo-mod: none\nstereo-free: yes\nstereo-safe: yes\nstereo-checked: 2026-12-11\n",
    )
    .unwrap();

    // 1. Disconnected connector -> rows says "Glasses are not connected", wrapper runs flat (`glasses-not-connected`).
    fs::write(drm.join("card0-DP-1/status"), "disconnected\n").unwrap();
    let mut runner = FakeRunner::new();
    let mut ctx = Ctx {
        paths: &paths,
        runner: &mut runner,
        json: true,
    };
    let rows_disc = cli::view::run(
        &ViewCommand::Rows {
            filter: "all".into(),
        },
        &mut ctx,
    )
    .unwrap();
    assert_eq!(rows_disc[0]["plays_3d"], serde_json::json!(false));
    assert_eq!(
        rows_disc[0]["flat_reason"],
        serde_json::json!("Glasses are not connected")
    );
    let (launch_disc, _) = run_with(
        &["game.exe".to_string()],
        &env,
        &paths,
        10,
        1000,
        &mut FakeRunner::new(),
        |_| Ok(()),
    );
    assert_eq!(launch_disc.record.mode, RunMode::Flat);
    assert!(record_text(&launch_disc).contains("reason\tglasses-not-connected\n"));

    // 2. X0 normal mode EDID -> rows says "Glasses are in normal mode (switch to 3D mode)", wrapper records `glasses-normal-mode`.
    fs::write(drm.join("card0-DP-1/status"), "connected\n").unwrap();
    fs::write(
        drm.join("card0-DP-1/edid"),
        decode_hex("normal-mode.edid.hex"),
    )
    .unwrap();
    fs::copy(
        evidence.join("normal-mode.modes.txt"),
        drm.join("card0-DP-1/modes"),
    )
    .unwrap();
    let rows_norm = cli::view::run(
        &ViewCommand::Rows {
            filter: "all".into(),
        },
        &mut ctx,
    )
    .unwrap();
    assert_eq!(rows_norm[0]["plays_3d"], serde_json::json!(false));
    assert_eq!(
        rows_norm[0]["flat_reason"],
        serde_json::json!("Glasses are in normal mode (switch to 3D mode)")
    );
    let (launch_norm, _) = run_with(
        &["game.exe".to_string()],
        &env,
        &paths,
        11,
        1001,
        &mut FakeRunner::new(),
        |_| Ok(()),
    );
    assert_eq!(launch_norm.record.mode, RunMode::Flat);
    assert!(record_text(&launch_norm).contains("reason\tglasses-normal-mode\n"));

    // 3. X0 Full-SBS 3D mode EDID -> rows sets `plays_3d: true`, `flat_reason: null`, and wrapper advances past glasses check into 3D route application!
    fs::write(drm.join("card0-DP-1/edid"), decode_hex("3d-mode.edid.hex")).unwrap();
    fs::copy(
        evidence.join("3d-mode.modes.txt"),
        drm.join("card0-DP-1/modes"),
    )
    .unwrap();
    let rows_3d = cli::view::run(
        &ViewCommand::Rows {
            filter: "all".into(),
        },
        &mut ctx,
    )
    .unwrap();
    assert_eq!(rows_3d[0]["plays_3d"], serde_json::json!(true));
    assert_eq!(rows_3d[0]["flat_reason"], serde_json::Value::Null);
    let (launch_3d, _) = run_with(
        &["game.exe".to_string()],
        &env,
        &paths,
        12,
        1002,
        &mut FakeRunner::new(),
        |_| Ok(()),
    );
    // `route: aw2` on a Steam title reaches `ensure_applied` (past all glasses/switch/recipe gates), where Aw2Route::apply returns `route-error` cleanly without blocking launch.
    assert!(record_text(&launch_3d).contains("reason\troute-error\n"));
}

#[test]
fn code_map_marks_launch_decision_rs_present() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/code-map.md");
    let text = std::fs::read_to_string(&path).unwrap();
    let row = text
        .lines()
        .find(|line| line.contains("`crates/engine/src/launch_decision.rs`"))
        .expect("launch_decision.rs row in docs/code-map.md");
    assert!(
        row.contains("| present |"),
        "expected launch_decision.rs row to be marked present, got: {row}"
    );
}
