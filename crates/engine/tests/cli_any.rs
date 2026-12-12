use flat3d_inject::cli::{parse_any, AnyCommand, SetupCommand, ViewCommand, COMMANDS};

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn parses_separator_and_json_only_before_it() {
    let parsed = parse_any(&args(&["run", "5", "--", "a", "--json"])).unwrap();
    assert!(!parsed.json);
    let AnyCommand::System(flat3d_inject::cli::system::SystemCommand::Run { argv, .. }) =
        parsed.command
    else {
        panic!("expected run")
    };
    assert_eq!(argv, ["a", "--json"]);
    let parsed = parse_any(&args(&["rows", "--json"])).unwrap();
    assert!(parsed.json);
    assert_eq!(
        parsed.command,
        AnyCommand::View(ViewCommand::Rows {
            filter: "all".into()
        })
    );
}

#[test]
fn view_logs_and_setup_usage_are_stable() {
    assert_eq!(
        parse_any(&args(&["logs"])).unwrap().command,
        AnyCommand::View(ViewCommand::Logs {
            limit: flat3d_inject::logs::DEFAULT_LOG_LINES
        })
    );
    assert_eq!(
        parse_any(&args(&["setup", "unknown"])).unwrap_err().code,
        "usage"
    );
    let err = parse_any(&args(&["fly"])).unwrap_err();
    assert_eq!(err.code, "usage");
    assert_eq!(err.message, flat3d_inject::cli::USAGE);
    assert_eq!(
        parse_any(&args(&["setup", "fetch", "uevr"]))
            .unwrap()
            .command,
        AnyCommand::Setup(SetupCommand::Fetch { key: "uevr".into() })
    );
}

fn sample(id: &str) -> Vec<String> {
    let mut words: Vec<String> = id.split_whitespace().map(str::to_owned).collect();
    if id == "inject" || id == "undo" || id == "switch get" || id == "switch set" {
        words.push("5".into());
    }
    if id == "switch set" {
        words.push("on".into());
    }
    if id == "run" {
        words.extend(["5".into(), "--".into(), "true".into()]);
    }
    if id == "rows" {
        words.extend(["--filter".into(), "all".into()]);
    }
    if id == "launch" {
        words.extend(["add".into(), "--options".into(), "%command%".into()]);
    }
    if id == "collection" {
        words.extend(["--current".into(), "5".into()]);
    }
    if id == "logs" {
        words.extend(["--limit".into(), "10".into()]);
    }
    if id == "setup fetch" {
        words.push("uevr".into());
    }
    words
}

#[test]
fn command_registry_entries_parse_and_keep_their_typed_id() {
    for row in COMMANDS {
        let parsed = parse_any(&sample(row.id)).unwrap_or_else(|e| panic!("{}: {e:?}", row.id));
        assert_eq!(parsed.command.id(), row.id);
    }
}

#[test]
fn every_any_command_variant_has_exactly_one_registry_row() {
    use flat3d_inject::cli::system::SystemCommand;
    use flat3d_inject::cli::{Command, DoctorCommand};
    let variants = vec![
        AnyCommand::Engine(Command::List),
        AnyCommand::Engine(Command::Inject { appid: 1 }),
        AnyCommand::Engine(Command::Status),
        AnyCommand::Engine(Command::Undo { appid: 1 }),
        AnyCommand::System(SystemCommand::Install),
        AnyCommand::System(SystemCommand::Uninstall),
        AnyCommand::System(SystemCommand::SwitchGet { appid: 1 }),
        AnyCommand::System(SystemCommand::SwitchSet { appid: 1, on: true }),
        AnyCommand::System(SystemCommand::Run {
            appid: 1,
            argv: vec![],
        }),
        AnyCommand::View(ViewCommand::Rows {
            filter: "all".into(),
        }),
        AnyCommand::View(ViewCommand::Launch {
            add: true,
            options: String::new(),
            appid: None,
        }),
        AnyCommand::View(ViewCommand::Collection { current: None }),
        AnyCommand::View(ViewCommand::Logs { limit: 1 }),
        AnyCommand::Setup(SetupCommand::Fetch { key: "k".into() }),
        AnyCommand::Doctor(DoctorCommand::Run),
    ];
    for v in &variants {
        let rows = COMMANDS.iter().filter(|r| r.id == v.id()).count();
        assert_eq!(rows, 1, "{} has {rows} registry rows", v.id());
    }
    assert_eq!(variants.len(), COMMANDS.len(), "a row has no variant");
}
