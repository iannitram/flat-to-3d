use flat3d_app::{engine, games_page, setup_page, update, App, Effect, Message, Tab};
use flat3d_inject::api::{ApiError, DoctorCheck, DoctorReport};
use flat3d_inject::cli;
use serde_json::json;
use std::path::Path;

#[test]
fn selecting_games_loads_rows_and_logs_reload_on_tick() {
    let mut app = App::default();
    assert_eq!(
        update(&mut app, Message::Select(Tab::Games)),
        vec![Effect::LoadRows {
            filter: "all".into()
        }]
    );
    app.active = Tab::Logs;
    assert_eq!(update(&mut app, Message::Tick(4)), vec![Effect::LoadLogs]);
    assert_eq!(app.now, 4);
}

#[test]
fn games_undo_and_switch_route() {
    let mut app = App::default();
    assert_eq!(
        update(&mut app, Message::Games(games_page::Msg::UndoPressed(7))),
        vec![Effect::Undo(7)]
    );
    update(
        &mut app,
        Message::Games(games_page::Msg::Filter("works-now".into())),
    );
    assert_eq!(
        update(&mut app, Message::SwitchSaved(Ok(()))),
        vec![Effect::LoadRows {
            filter: "works-now".into()
        }]
    );
}

#[test]
fn setup_doctor_run_is_busy_and_stores_report() {
    let mut app = App::default();
    assert_eq!(
        update(
            &mut app,
            Message::Setup(setup_page::Msg::RunPressed(setup_page::SetupKind::Doctor))
        ),
        vec![Effect::RunSetup(setup_page::SetupKind::Doctor)]
    );
    assert!(update(
        &mut app,
        Message::Setup(setup_page::Msg::RunPressed(setup_page::SetupKind::Doctor))
    )
    .is_empty());
    let report = DoctorReport {
        ok: true,
        checks: vec![DoctorCheck {
            name: "steam".into(),
            ok: true,
            detail: "ok".into(),
            fix: String::new(),
        }],
    };
    assert!(update(
        &mut app,
        Message::Setup(setup_page::Msg::Done(Ok(report.clone())))
    )
    .is_empty());
    assert!(!app.setup.busy);
    assert_eq!(app.setup.report, Some(report));
}

#[test]
fn cli_path_envelope_and_effect_argv_match_cli() {
    let paths = [
        Path::new("/app/flat3d-inject"),
        Path::new("/src/bin/flat3d-inject"),
        Path::new("bin/flat3d-inject"),
    ];
    assert_eq!(
        engine::cli_path(Path::new("/app/flat3d-app"), Some("/src"), paths[2], &|p| p
            == paths[0]),
        Some(paths[0].into())
    );
    assert_eq!(
        engine::parse_envelope(r#"{"ok":true,"data":{"a":1}}"#).unwrap(),
        json!({"a":1})
    );
    assert_eq!(
        engine::parse_envelope(r#"{"ok":false,"error":{"code":"io","message":"boom"}}"#),
        Err(ApiError::new("io", "boom"))
    );

    let effects = vec![
        Effect::LoadLogs,
        Effect::Copy("x".into()),
        Effect::LoadRows {
            filter: "all".into(),
        },
        Effect::SetSwitch { appid: 7, on: true },
        Effect::Undo(7),
        Effect::RunSetup(setup_page::SetupKind::Doctor),
    ];
    for effect in effects {
        let Some(args) = engine::effect_args(&effect) else {
            assert!(matches!(effect, Effect::LoadLogs | Effect::Copy(_)));
            continue;
        };
        let mut parse_args = args.clone();
        parse_args.push("--json".into());
        let parsed = cli::parse_any(&parse_args).unwrap();
        assert!(cli::COMMANDS
            .iter()
            .any(|row| row.id == parsed.command.id()));
    }
}

#[test]
fn app_sources_keep_io_in_engine_only() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "rs")
            || path.file_name().is_some_and(|n| n == "engine.rs")
        {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        for forbidden in [
            "std::fs",
            "std::process",
            "std::net",
            "std::thread",
            "Command::new",
        ] {
            assert!(
                !source.contains(forbidden),
                "{} uses {forbidden}",
                path.display()
            );
        }
    }
}

#[test]
fn all_page_views_build() {
    let app = App::default();
    let _ = flat3d_app::view_games::view(&app.games);
    let _ = flat3d_app::view_setup::view(&app.setup);
    let _ = flat3d_app::view_logs::view(&app.logs);
}
