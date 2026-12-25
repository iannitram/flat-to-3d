#[path = "support/scenes.rs"]
mod scenes;

use flat3d_inject::cli::system::SystemCommand;
use flat3d_inject::cli::{
    dispatch, execute_with, parse_any, AnyCommand, Command, ControlCommand, Ctx, DoctorCommand,
    GlassesCommand, SetupCommand, SideEffect, SwitchCommand, ViewCommand, COMMANDS,
};
use flat3d_inject::injectors::fetch;
use flat3d_inject::recipes::StoreKey;
use flat3d_inject::testing::FakeRunner;
use serde_json::json;
use std::fs;
use std::path::Path;

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn parses_separator_and_json_only_before_it() {
    let parsed = parse_any(&args(&["run", "5", "--", "a", "--json"])).unwrap();
    assert!(!parsed.json);
    let AnyCommand::System(SystemCommand::Run { argv, .. }) = parsed.command else {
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
    if id == "control get" || id == "control set" {
        words.push("5".into());
    }
    if id == "control set" {
        words.extend(["--depth".into(), "50".into()]);
    }
    if id == "glasses mode" {
        words.push("3d".into());
    }
    if id == "run" {
        words.extend([
            "5".into(),
            "--".into(),
            "/nonexistent/flat3d-test-game".into(),
        ]);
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
    if id == "xray" {
        words.extend([
            "--appid".into(),
            "5".into(),
            "--ceiling-deg".into(),
            "1.0".into(),
        ]);
    }
    if id == "setup fetch" {
        words.push("uevr".into());
    }
    words
}

#[test]
fn command_registry_entries_parse_via_own_row_parser_orthogonally() {
    for (i, row) in COMMANDS.iter().enumerate() {
        let argv = sample(row.id);
        let via_row = (row.parse)(&argv)
            .unwrap_or_else(|| panic!("row {} parser returned None on its own sample", row.id))
            .unwrap_or_else(|e| panic!("row {} parser failed: {e}", row.id));
        assert_eq!(via_row.id(), row.id);

        let via_any = parse_any(&argv).unwrap_or_else(|e| panic!("{}: {e:?}", row.id));
        assert_eq!(via_any.command, via_row);

        for (j, other) in COMMANDS.iter().enumerate() {
            if i != j {
                assert!(
                    (other.parse)(&argv).is_none(),
                    "row {:?} unexpectedly claimed sample for {:?}",
                    other.id,
                    row.id
                );
            }
        }
    }
}

#[test]
fn every_commands_row_dispatches_through_its_own_row_handler() {
    let paths = scenes::no_steam("cli-row-handlers");
    // Seed cached uevr marker so `setup fetch uevr` succeeds offline without spawning curl.
    let pin = fetch::pin("uevr").unwrap();
    let pin_dir = fetch::cache_dir(&pin, &paths);
    fs::create_dir_all(&pin_dir).unwrap();
    fs::write(pin_dir.join(fetch::MARKER), format!("{}\n", pin.sha256)).unwrap();

    for row in COMMANDS {
        let argv = sample(row.id);
        let parsed = (row.parse)(&argv).unwrap().unwrap();
        let mut runner = FakeRunner::new();
        let mut ctx = Ctx {
            paths: &paths,
            runner: &mut runner,
            json: true,
        };
        let direct = (row.run)(&parsed, &mut ctx);
        let via_dispatch = dispatch(&parsed, &mut ctx);
        match row.id {
            "inject" | "undo" | "xray" => {
                assert_eq!(direct.unwrap_err().code, "not-found", "{}", row.id);
                assert_eq!(via_dispatch.unwrap_err().code, "not-found", "{}", row.id);
            }
            "glasses mode" => {
                assert_eq!(direct.unwrap_err().code, "refused", "{}", row.id);
                assert_eq!(via_dispatch.unwrap_err().code, "refused", "{}", row.id);
            }
            "install" => {
                // Test runner binary folder does not hold a release bundle, proving run_install ran.
                let err = direct.unwrap_err();
                assert_eq!(err.code, "io");
                assert!(err.message.contains("flat3d-inject"), "{}", err.message);
                assert_eq!(via_dispatch.unwrap_err().code, "io");
            }
            "run" => {
                // Nonexistent game binary path fails execvp cleanly with ENOENT -> command-failed.
                assert_eq!(direct.unwrap_err().code, "command-failed");
                assert_eq!(via_dispatch.unwrap_err().code, "command-failed");
            }
            _ => {
                assert!(direct.is_ok(), "{}: {direct:?}", row.id);
                assert!(via_dispatch.is_ok(), "{}: {via_dispatch:?}", row.id);
            }
        }
    }
}

#[test]
fn switch_commands_preserve_json_envelope_and_usage_errors() {
    let paths = scenes::no_steam("cli-switch-table");
    let mut runner = FakeRunner::new();
    let mut ctx = Ctx {
        paths: &paths,
        runner: &mut runner,
        json: true,
    };

    let get_default = execute_with(&args(&["switch", "get", "77", "--json"]), &mut ctx);
    assert_eq!(get_default.code, 0);
    let v: serde_json::Value = serde_json::from_str(get_default.stdout.trim()).unwrap();
    assert_eq!(
        v,
        json!({"ok": true, "command": "switch", "data": {"appid": 77, "on": true}})
    );

    let set_off = execute_with(&args(&["switch", "set", "77", "off", "--json"]), &mut ctx);
    assert_eq!(set_off.code, 0);
    let v: serde_json::Value = serde_json::from_str(set_off.stdout.trim()).unwrap();
    assert_eq!(
        v,
        json!({"ok": true, "command": "switch", "data": {"appid": 77, "on": false}})
    );

    let get_off = execute_with(&args(&["switch", "get", "77", "--json"]), &mut ctx);
    let v: serde_json::Value = serde_json::from_str(get_off.stdout.trim()).unwrap();
    assert_eq!(v["data"]["on"], json!(false));

    for (bad, expected) in [
        (
            &["switch", "get", "abc"][..],
            "usage: flat3d-inject switch get <appid>",
        ),
        (
            &["switch", "set", "5", "maybe"][..],
            "usage: flat3d-inject switch set <appid> on|off",
        ),
        (
            &["switch"][..],
            "usage: flat3d-inject switch get <appid> | switch set <appid> on|off",
        ),
        (
            &["run", "5", "game"][..],
            "usage: flat3d-inject run <appid> -- <command words...>",
        ),
    ] {
        let err = parse_any(&args(bad)).unwrap_err();
        assert_eq!(err.code, "usage", "{bad:?}");
        assert_eq!(err.message, expected, "{bad:?}");
    }
}

#[test]
fn every_any_command_variant_has_exactly_one_registry_row() {
    let variants = vec![
        AnyCommand::Engine(Command::List),
        AnyCommand::Engine(Command::Inject { appid: 1 }),
        AnyCommand::Engine(Command::Status),
        AnyCommand::Engine(Command::Undo { appid: 1 }),
        AnyCommand::System(SystemCommand::Install),
        AnyCommand::System(SystemCommand::Uninstall),
        AnyCommand::Switch(SwitchCommand::Get { appid: 1 }),
        AnyCommand::Switch(SwitchCommand::Set { appid: 1, on: true }),
        AnyCommand::Control(ControlCommand::Get {
            key: StoreKey::Steam(1),
        }),
        AnyCommand::Control(ControlCommand::Set {
            key: StoreKey::Steam(1),
            depth: Some(50),
            stereo_3d: None,
            sbs: None,
        }),
        AnyCommand::Glasses(GlassesCommand::Mode { stereo_3d: true }),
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
        AnyCommand::View(ViewCommand::Xray {
            path: None,
            appid: None,
            ceiling_millideg: None,
        }),
        AnyCommand::Setup(SetupCommand::Fetch { key: "k".into() }),
        AnyCommand::Doctor(DoctorCommand::Run),
    ];
    for v in &variants {
        let rows = COMMANDS.iter().filter(|r| r.id == v.id()).count();
        assert_eq!(rows, 1, "{} has {rows} registry rows", v.id());
    }
    assert_eq!(variants.len(), COMMANDS.len(), "a row has no variant");
}

#[test]
fn pass_through_cli_files_are_gone_and_face_owns_status_display_wording() {
    let cli_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/cli");
    for deleted in [
        "engine.rs",
        "inject.rs",
        "undo.rs",
        "setup_fetch.rs",
        "link.rs",
    ] {
        assert!(
            !cli_dir.join(deleted).exists(),
            "pass-through file src/cli/{deleted} must not exist"
        );
    }
    assert_eq!(flat3d_inject::face::status_label("works-now"), "Works now");
    assert_eq!(flat3d_inject::face::status_colour("works-now"), "#2e9e5b");
}

#[test]
fn code_map_commands_table_matches_cli_commands_registry() {
    let map_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/code-map.md");
    let text = fs::read_to_string(map_path).unwrap();
    let mut lines = text
        .lines()
        .skip_while(|line| !line.starts_with("## Commands"));
    assert!(lines.next().is_some(), "missing ## Commands heading");
    let mut table_rows = Vec::new();
    let mut in_table = false;
    for line in lines {
        if line.starts_with("## ") {
            break;
        }
        if line.starts_with("| `") {
            in_table = true;
            let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
            assert!(cells.len() >= 5, "malformed Commands row: {line}");
            let id = cells[0].trim_matches('`').to_string();
            let group = cells[1].to_string();
            let output = if cells[3] == "—" {
                String::new()
            } else {
                cells[3].trim_matches('`').to_string()
            };
            let effects: Vec<SideEffect> = cells[4]
                .split(',')
                .map(|token| match token.trim() {
                    "ReadOnly" => SideEffect::ReadOnly,
                    "Probes" => SideEffect::Probes,
                    "WritesFiles" => SideEffect::WritesFiles,
                    "RunsCommands" => SideEffect::RunsCommands,
                    other => panic!("unknown SideEffect {other:?} in docs/code-map.md"),
                })
                .collect();
            table_rows.push((id, group, output, effects));
        } else if in_table && !line.starts_with('|') {
            break;
        }
    }
    assert_eq!(table_rows.len(), COMMANDS.len());
    for (spec, (id, group, output, effects)) in COMMANDS.iter().zip(table_rows.iter()) {
        assert_eq!(spec.id, id);
        assert_eq!(spec.group, group, "group mismatch for {id}");
        assert_eq!(spec.output, output, "output mismatch for {id}");
        assert_eq!(
            spec.effects,
            effects.as_slice(),
            "effects mismatch for {id}"
        );
    }
}
