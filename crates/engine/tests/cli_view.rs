#[path = "support/scenes.rs"]
mod scenes;

use flat3d_inject::{
    cli::{self, AnyCommand, Ctx, ViewCommand},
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
