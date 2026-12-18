//! Integration tests for `injectors::ensure_applied`, `.env` round-tripping, and custom
//! [`RouteHandler`] extensibility without editing `injectors.rs` (`#434`, ruling 77).

use flat3d_inject::api::GlassesState;
use flat3d_inject::testing::FakeRunner;
use flat3d_inject::{
    injectors::{self, ApplyContext, RouteEnv, RouteHandler},
    launch_decision::{decide_with_routes, LaunchDecision},
    paths::EnginePaths,
    recipes::{
        check_recipe_with_routes, check_route_settings_in, parse_recipe, route_settings, Recipe,
        RouteSettings,
    },
    steam::Game,
    undo::{self, Journal},
};
use std::{collections::BTreeMap, fs, path::PathBuf};

#[path = "support/uevr_home.rs"]
mod uevr_home;

fn recipe(route_id: Option<&str>) -> Recipe {
    Recipe {
        appid: 2075800,
        name: "Game".into(),
        status: "works-now".into(),
        route_id: route_id.map(str::to_string),
        route: "descriptive text only".into(),
        engine: "custom".into(),
        api: "unknown".into(),
        mod_url: "none".into(),
        free: "yes".into(),
        safe: "yes".into(),
        checked: "2026-11-11".into(),
        depth: Default::default(),
    }
}

fn ready(case: &str) -> (PathBuf, EnginePaths, Game) {
    let (root, p, game) = uevr_home::uevr_ready(case);
    let pin = flat3d_inject::injectors::fetch::pin("uevr").unwrap();
    let dir = flat3d_inject::injectors::fetch::cache_dir(&pin, &p);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join(flat3d_inject::injectors::fetch::MARKER),
        format!("{}\n", pin.sha256),
    )
    .unwrap();
    (root, p, game)
}

#[test]
fn reuse_is_identical_and_does_not_call_runner() {
    let (_root, p, game) = ready("ensure-reuse");
    let rec = recipe(Some("uevr"));
    let settings = BTreeMap::from([("uevr-exe".into(), "Game".into())]);
    let mut runner = FakeRunner::new();
    let first = injectors::ensure_applied(&game, &rec, &settings, &p, &mut runner).unwrap();
    let ran = runner.ran.clone();
    let second = injectors::ensure_applied(&game, &rec, &settings, &p, &mut runner).unwrap();
    assert_eq!(first, second);
    assert_eq!(runner.ran, ran);
}

#[test]
fn settings_change_undoes_then_reapplies_and_updates_env() {
    let (_root, p, game) = ready("ensure-stale");
    let rec = recipe(Some("uevr"));
    let old = BTreeMap::from([("uevr-exe".into(), "Game".into())]);
    let mut runner = FakeRunner::new();
    let before = injectors::ensure_applied(&game, &rec, &old, &p, &mut runner).unwrap();
    let new = BTreeMap::from([
        ("uevr-exe".into(), "Game".into()),
        ("uevr-delay".into(), "20".into()),
    ]);
    let after = injectors::ensure_applied(&game, &rec, &new, &p, &mut runner).unwrap();
    assert_ne!(before, after);
    assert!(after
        .env
        .iter()
        .any(|(k, v)| k == "PROTON_REMOTE_DEBUG_CMD" && v.contains("--delay 20")));
    assert!(runner.ran.is_empty());
    let path = undo::record_path(&p.data, game.appid);
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("setting\tuevr-delay\t20\n"));
    let journal = Journal::from_text(&text).unwrap();
    assert_eq!(journal.applied.unwrap().settings, new);
    assert!(!p.data.join("env").exists());
}

#[test]
fn aw2_route_on_steam_is_tagged_not_built_and_errors_are_codes() {
    let (_root, p, game) = ready("ensure-aw2-steam");
    let mut runner = FakeRunner::new();
    let err = injectors::ensure_applied(
        &game,
        &recipe(Some("aw2")),
        &RouteSettings::new(),
        &p,
        &mut runner,
    )
    .unwrap_err();
    assert!(err.starts_with("not-built: "), "{err}");
    assert!(flat3d_inject::api::ERROR_CODES
        .iter()
        .any(|c| err.starts_with(&format!("{c}: "))));
}

#[test]
fn journal_applied_route_round_trips_escaped_fields() {
    let settings = BTreeMap::from([("uevr-exe".into(), "tab\tline\nslash\\".into())]);
    let env = RouteEnv {
        env: vec![("K\t".into(), "V\n\\".into())],
        unset: vec!["U".into()],
        args: Vec::new(),
    };
    let mut journal = Journal::steam(42);
    journal.set_applied_route("uevr", settings.clone(), env.clone());
    let parsed = Journal::from_text(&journal.to_text()).unwrap();
    let applied = parsed.applied.unwrap();
    assert_eq!(
        (applied.route.as_str(), applied.settings, applied.env),
        ("uevr", settings, env)
    );
}

fn assert_coded(err: &str) {
    assert!(
        flat3d_inject::api::ERROR_CODES
            .iter()
            .any(|c| err.starts_with(&format!("{c}: "))),
        "{err}"
    );
}

#[test]
fn every_other_error_starts_with_a_code_and_writes_nothing() {
    let (root, p, game) = ready("ensure-errors");
    let settings = BTreeMap::from([("uevr-exe".into(), "Game".into())]);
    let mut runner = FakeRunner::new();

    let err =
        injectors::ensure_applied(&game, &recipe(None), &settings, &p, &mut runner).unwrap_err();
    assert!(err.starts_with("refused: "), "{err}");
    assert_coded(&err);

    let unknown = BTreeMap::from([
        ("uevr-exe".into(), "Game".into()),
        ("uevr-profile".into(), "no-such-pin".into()),
    ]);
    let err = injectors::ensure_applied(&game, &recipe(Some("uevr")), &unknown, &p, &mut runner)
        .unwrap_err();
    assert!(
        err.starts_with("not-found: ") && err.contains("no-such-pin"),
        "{err}"
    );
    assert!(runner.ran.is_empty());
    assert!(!root.join("lib/steamapps/compatdata").exists());
    assert!(!undo::record_path(&p.data, game.appid).exists());
    assert!(!p.data.join("env").exists());

    let (root, p, game) = uevr_home::uevr_unfetched("ensure-curl-fails");
    let mut runner = FakeRunner::new().fail(&["curl"], "fixture failure");
    let err = injectors::ensure_applied(&game, &recipe(Some("uevr")), &settings, &p, &mut runner)
        .unwrap_err();
    assert!(err.starts_with("command-failed: "), "{err}");
    assert!(!root.join("lib/steamapps/compatdata").exists());
    assert!(!undo::record_path(&p.data, game.appid).exists());
}

#[test]
fn geo11_route_fetches_its_pins_then_applies_or_refuses_cleanly() {
    let (_root, p, game) = uevr_home::home("ensure-geo11");
    fs::write(game.install_dir.join("Game.exe"), "exe").unwrap();
    let settings = BTreeMap::from([("geo11-exe".into(), "Game.exe".into())]);
    let rec = recipe(Some("geo11"));
    let mut runner = FakeRunner::new();
    // Every path below the game folder with its bytes (None for a directory), so a refusal
    // or an undo that leaves any file, folder or changed byte behind fails the comparison.
    let game_files = || {
        let mut out = Vec::new();
        let mut dirs = vec![game.install_dir.clone()];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                let rel = path.strip_prefix(&game.install_dir).unwrap().to_path_buf();
                if path.is_dir() {
                    dirs.push(path);
                    out.push((rel, None));
                } else {
                    out.push((rel, Some(fs::read(&path).unwrap())));
                }
            }
        }
        out.sort();
        out
    };
    let before = game_files();

    match flat3d_inject::injectors::fetch::pin("geo11") {
        // Until the owner pins Geo-11 (Q0) the route refuses before any fetch or write,
        // naming the command that fixes it.
        Err(_) => {
            let err =
                injectors::ensure_applied(&game, &rec, &settings, &p, &mut runner).unwrap_err();
            assert!(err.starts_with("refused: "), "{err}");
            assert!(err.contains("packaging/pin.sh geo11"), "{err}");
            assert_coded(&err);
            assert!(runner.ran.is_empty());
            assert_eq!(game_files(), before);
            assert!(!undo::record_path(&p.data, game.appid).exists());
            assert!(!p.data.join("env").exists());
            assert!(!p.cache().join("geo11").exists());
        }
        // Once pinned: a seeded cache needs no commands, the overlay lands next to the exe,
        // and the env file, record and environment describe the Geo-11 setup.
        Ok(pin) => {
            let dir = flat3d_inject::injectors::fetch::cache_dir(&pin, &p);
            fs::create_dir_all(dir.join("x64")).unwrap();
            for dll in ["d3d11.dll", "nvapi64.dll"] {
                fs::write(dir.join("x64").join(dll), dll).unwrap();
            }
            fs::write(
                dir.join(flat3d_inject::injectors::fetch::MARKER),
                format!("{}\n", pin.sha256),
            )
            .unwrap();
            let env = injectors::ensure_applied(&game, &rec, &settings, &p, &mut runner).unwrap();
            assert!(runner.ran.is_empty());
            assert!(env.env.iter().any(|(k, _)| k == "WINEDLLOVERRIDES"));
            assert!(game.install_dir.join("d3d11.dll").is_file());
            let text = fs::read_to_string(undo::record_path(&p.data, game.appid)).unwrap();
            assert!(text.contains("\nroute\tgeo11\n"));
            assert!(!p.data.join("env").exists());
            let again = injectors::ensure_applied(&game, &rec, &settings, &p, &mut runner).unwrap();
            assert_eq!(again, env);
            undo::undo_game(&p.data, game.appid).unwrap();
            assert_eq!(game_files(), before);
        }
    }
}

/// Synthetic route handler proving a brand-new route plugs into recipe validation, settings
/// validation, `decide`, `ensure_applied`, idempotent reuse, and `undo` without editing
/// `injectors.rs` (`#434`, ruling 77).
struct FakeRoute;

impl RouteHandler for FakeRoute {
    fn id(&self) -> &'static str {
        "fake-sbs"
    }

    fn allowed_keys(&self) -> &'static [&'static str] {
        &["fake-dll", "fake-pin"]
    }

    fn check_settings(&self, settings: &RouteSettings) -> Result<(), String> {
        let Some(dll) = settings.get("fake-dll") else {
            return Err("missing required key `fake-dll`".into());
        };
        if !dll.ends_with(".dll") {
            return Err(format!("bad value for `fake-dll`: `{dll}`"));
        }
        Ok(())
    }

    fn pins_to_fetch(&self, settings: &RouteSettings) -> Vec<String> {
        settings.get("fake-pin").cloned().into_iter().collect()
    }

    fn apply(&self, ctx: &ApplyContext<'_>) -> Result<(Journal, RouteEnv), String> {
        let dll = ctx.settings["fake-dll"].as_str();
        let target = ctx.game.install_dir.join(dll);
        let marker = ctx.game.install_dir.join(".flat3d-fake");
        fs::write(&target, b"fake-sbs-hook").map_err(|e| format!("io: {e}"))?;
        fs::write(&marker, b"1").map_err(|e| format!("io: {e}"))?;
        let mut journal = Journal::new(ctx.game.key.clone());
        journal.record_created_file(target);
        journal.record_created_file(marker);
        let stem = dll.trim_end_matches(".dll");
        let env = RouteEnv {
            env: vec![("WINEDLLOVERRIDES".into(), format!("{stem}=n,b"))],
            unset: Vec::new(),
            args: Vec::new(),
        };
        Ok((journal, env))
    }
}

#[test]
fn fake_route_plugs_in_end_to_end_without_editing_injectors_rs() {
    static FAKE: FakeRoute = FakeRoute;
    let custom_routes: &[&dyn RouteHandler] = &[&FAKE];

    let raw = "\
name: Custom Stereo Port
stereo-status: works-now
route: fake-sbs
stereo-route: custom side-by-side hook
stereo-engine: custom
stereo-api: dx12
stereo-mod: none
stereo-free: yes
stereo-safe: yes
stereo-checked: 2026-12-12
fake-dll: dxgi.dll
fake-pin: fake-bundle
";
    let parsed = parse_recipe(909, raw).unwrap();
    assert_eq!(parsed.route_id.as_deref(), Some("fake-sbs"));
    assert_eq!(check_recipe_with_routes(&parsed, custom_routes), Ok(()));

    let settings = route_settings(raw);
    assert_eq!(
        check_route_settings_in(custom_routes, parsed.route_id.as_deref(), &settings),
        Ok(())
    );
    let mut bad_settings = settings.clone();
    bad_settings.insert("fake-unknown".into(), "x".into());
    assert!(
        check_route_settings_in(custom_routes, parsed.route_id.as_deref(), &bad_settings).is_err()
    );

    assert_eq!(
        decide_with_routes(custom_routes, GlassesState::ThreeD, true, Some(&parsed)),
        LaunchDecision::ThreeD {
            route: "fake-sbs".into(),
        }
    );

    let (_root, p, mut game) = uevr_home::home("fake-route-e2e");
    game.appid = 909;
    let pins = flat3d_inject::injectors::fetch::parse_pins(
        "\
fake-bundle.fetch: auto
fake-bundle.version: v1
fake-bundle.url: https://example.invalid/fake.zip
fake-bundle.size: 4
fake-bundle.sha256: 3333333333333333333333333333333333333333333333333333333333333333
fake-bundle.license: GPL-3.0
",
    );
    let pin_dir = flat3d_inject::injectors::fetch::cache_dir(&pins["fake-bundle"], &p);
    fs::create_dir_all(&pin_dir).unwrap();
    fs::write(
        pin_dir.join(flat3d_inject::injectors::fetch::MARKER),
        format!("{}\n", pins["fake-bundle"].sha256),
    )
    .unwrap();

    let mut runner = FakeRunner::new();
    let env = injectors::ensure_applied_with_routes(
        custom_routes,
        &game,
        &parsed,
        &settings,
        &p,
        &mut runner,
        &pins,
    )
    .unwrap();
    assert_eq!(
        env.env,
        vec![("WINEDLLOVERRIDES".to_string(), "dxgi=n,b".to_string())]
    );
    assert!(game.install_dir.join("dxgi.dll").is_file());
    assert!(runner.ran.is_empty());

    // Idempotent reuse through the custom route registry.
    let reused = injectors::ensure_applied_with_routes(
        custom_routes,
        &game,
        &parsed,
        &settings,
        &p,
        &mut runner,
        &pins,
    )
    .unwrap();
    assert_eq!(reused, env);

    // Undo via the RouteHandler default implementation removes all staged files cleanly.
    FAKE.undo(&p.data, game.appid).unwrap();
    assert!(!game.install_dir.join("dxgi.dll").exists());
    assert!(!game.install_dir.join(".flat3d-fake").exists());
}
