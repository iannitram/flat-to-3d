//! CLI `rows`, `launch`, `collection`, and `logs` view command tests (`#432`, `#433`).

#[path = "support/scenes.rs"]
mod scenes;

use flat3d_inject::{
    cli::{self, AnyCommand, Ctx, ViewCommand},
    switches::{write_settings, Settings},
    testing::FakeRunner,
};
use serde_json::json;

fn words(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| (*s).to_string()).collect()
}

fn view(args: &[&str]) -> ViewCommand {
    match cli::parse_any(&words(args)).unwrap().command {
        AnyCommand::View(command) => command,
        other => panic!("expected view command, got {other:?}"),
    }
}

#[test]
fn parses_all_view_forms_and_json_positions() {
    assert_eq!(
        view(&["rows"]),
        ViewCommand::Rows {
            filter: "all".into()
        }
    );
    assert_eq!(
        view(&["rows", "--filter", "works-now"]),
        ViewCommand::Rows {
            filter: "works-now".into()
        }
    );
    assert_eq!(
        view(&["launch", "add", "--json", "--options", "%command% -dx11"]),
        ViewCommand::Launch {
            add: true,
            options: "%command% -dx11".into(),
            appid: None,
        }
    );
    assert_eq!(
        view(&["launch", "add", "--appid", "42", "--options", "%command%"]),
        ViewCommand::Launch {
            add: true,
            options: "%command%".into(),
            appid: Some(42),
        }
    );
    assert_eq!(
        view(&["collection", "--current", "1,2"]),
        ViewCommand::Collection {
            current: Some(vec![1, 2])
        }
    );
    assert_eq!(view(&["logs"]), ViewCommand::Logs { limit: 500 });
    assert_eq!(
        view(&["logs", "--limit", "3"]),
        ViewCommand::Logs { limit: 3 }
    );
}

#[test]
fn bad_view_args_are_usage_errors() {
    for args in [
        vec!["rows", "--filter"],
        vec!["launch"],
        vec!["launch", "add"],
        vec!["launch", "add", "--options"],
        vec!["launch", "frob", "--options", "x"],
        vec!["collection", "--current", "a"],
        vec!["logs", "--limit", "0"],
    ] {
        let error = cli::parse_any(&words(&args)).unwrap_err();
        assert_eq!(error.code, "usage", "argv: {args:?}");
    }
}

#[test]
fn view_commands_return_expected_values() {
    let paths = scenes::no_steam("commands");
    let mut runner = FakeRunner::new();
    let mut ctx = Ctx {
        paths: &paths,
        runner: &mut runner,
        json: true,
    };
    let launch = cli::view::run(
        &ViewCommand::Launch {
            add: true,
            options: String::new(),
            appid: Some(7),
        },
        &mut ctx,
    )
    .unwrap();
    assert_eq!(
        launch["options"],
        format!("{} %command%", paths.wrapper_bin().display())
    );
    let plan = cli::view::run(
        &ViewCommand::Collection {
            current: Some(vec![1, 2]),
        },
        &mut ctx,
    )
    .unwrap();
    assert_eq!(plan["remove"], json!([1, 2]));
    std::fs::create_dir_all(&paths.log_dir).unwrap();
    std::fs::write(paths.run_log(), "1 a\n2 b\n3 c\n4 d\n").unwrap();
    assert_eq!(
        cli::view::run(&ViewCommand::Logs { limit: 2 }, &mut ctx).unwrap(),
        json!({"lines":["4 run: d","3 run: c"],"text":"4 run: d\n3 run: c"})
    );
}

#[test]
fn collection_and_rows_honor_per_game_switch_via_launch_decision() {
    let paths = scenes::two_libs_new_vdf("view-decision");
    scenes::write_recipe(
        &paths,
        "100-beta.recipe",
        "name: Beta Game\nstereo-status: works-now\nroute: uevr\nstereo-route: uevr\nstereo-engine: UE4\nstereo-api: dx12\nstereo-mod: none\nstereo-free: yes\nstereo-safe: yes\nstereo-checked: 2026-12-11\n",
    );
    let mut runner = FakeRunner::new();
    let mut ctx = Ctx {
        paths: &paths,
        runner: &mut runner,
        json: true,
    };

    let plan_on = cli::view::run(&ViewCommand::Collection { current: None }, &mut ctx).unwrap();
    assert_eq!(plan_on["wanted"], json!([100]));

    let mut s = Settings::default();
    s.set_game(100, false);
    write_settings(&paths.settings(), &s).unwrap();

    let plan_off = cli::view::run(
        &ViewCommand::Collection {
            current: Some(vec![100]),
        },
        &mut ctx,
    )
    .unwrap();
    assert_eq!(plan_off["wanted"], json!([]));
    assert_eq!(plan_off["remove"], json!([100]));

    let rows = cli::view::run(
        &ViewCommand::Rows {
            filter: "all".into(),
        },
        &mut ctx,
    )
    .unwrap();
    assert_eq!(rows[0]["appid"], json!(100));
    assert_eq!(rows[0]["flat_reason"], json!("3D switch is off"));
    assert_eq!(rows[1]["appid"], json!(200));
    assert_eq!(rows[1]["flat_reason"], json!("No recipe yet"));
}
