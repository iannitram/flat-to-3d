//! Integration and wiring tests for `flat3d-app` (`#438`, `SPEC.md` M24, M40):
//! pure Elm transitions, persistent glasses banner & mid-game restart reminders, direct in-process
//! `flat3d_inject` engine calls, I/O isolation, and zero hardcoded UI prose in `crates/app/src/`.

use flat3d_app::{
    engine, games_page, logs_page, setup_page, update, view_glasses, App, Effect, Message, Tab,
};
use flat3d_inject::api::{DoctorCheck, DoctorReport, GameRow, GlassesState};
use flat3d_inject::face::desktop;
use flat3d_inject::glasses::{GlassesReport, EDID_BLOCK_LEN};
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::recipes::StoreKey;
use flat3d_inject::runs::{RunMode, RunRecord};
use flat3d_inject::undo::{Journal, JournalEntry};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn sample_glasses_report(state: GlassesState, detail: &str) -> GlassesReport {
    GlassesReport {
        state,
        connector: (state != GlassesState::NotConnected).then(|| "card0-DP-1".to_string()),
        profile: None,
        detail: detail.to_string(),
    }
}

fn sample_game_row(appid: u32, plays_3d: bool) -> GameRow {
    GameRow {
        appid,
        name: format!("Game {appid}"),
        status: "works-now".into(),
        status_label: "Works now".into(),
        status_colour: "#2e9e5b".into(),
        has_recipe: plays_3d,
        switch_on: true,
        plays_3d,
        flat_reason: (!plays_3d).then(|| "No recipe yet".into()),
        depth: 40,
        depth_min: 0,
        depth_max: 100,
        depth_default: 40,
        stereo_3d: true,
        sbs: true,
        control_seq: 1,
    }
}

#[test]
fn selecting_tabs_and_ticks_poll_glasses_and_active_page_data() {
    let mut app = App::default();
    assert_eq!(app.glasses_banner(), desktop::GLASSES_SCANNING);

    assert_eq!(
        update(&mut app, Message::Select(Tab::Games)),
        vec![
            Effect::LoadGlasses,
            Effect::LoadRows {
                filter: "works-now".into()
            },
            Effect::LoadPresets,
        ]
    );
    assert_eq!(app.active, Tab::Games);

    assert_eq!(
        update(&mut app, Message::Select(Tab::Setup)),
        vec![Effect::LoadGlasses]
    );
    assert_eq!(
        update(&mut app, Message::Tick(3)),
        vec![Effect::LoadGlasses]
    );
    assert_eq!(app.now, 3);
    assert_eq!(app.ticks, 1);

    assert_eq!(
        update(&mut app, Message::Select(Tab::Logs)),
        vec![Effect::LoadGlasses, Effect::LoadLogs]
    );
    assert_eq!(
        update(&mut app, Message::Tick(4)),
        vec![Effect::LoadGlasses, Effect::LoadLogs]
    );
    assert_eq!(app.now, 4);
    assert_eq!(app.ticks, 2);
}

#[test]
fn glasses_banner_updates_and_auto_reloads_games_rows_on_mode_change() {
    let mut app = App {
        active: Tab::Games,
        ..App::default()
    };
    app.games.filter = "works-now".into();

    // Initial detection on Games tab triggers a row refresh for the newly discovered state.
    let normal = sample_glasses_report(
        GlassesState::Normal,
        "Xreal One Pro connected on card0-DP-1 in normal mode (1920x1080)",
    );
    assert_eq!(
        update(
            &mut app,
            Message::GlassesLoaded(Ok((normal.clone(), false)))
        ),
        vec![Effect::LoadRows {
            filter: "works-now".into()
        }]
    );
    assert_eq!(app.glasses, Some(GlassesState::Normal));
    assert!(app.glasses_banner().starts_with("Connected (normal mode)"));
    assert_eq!(app.glasses_notice, None);

    // Steady-state tick with unchanged GlassesState does not redundantly reload rows.
    assert!(update(&mut app, Message::GlassesLoaded(Ok((normal, false)))).is_empty());

    // Switching glasses to 3D mode reloads rows automatically so plays_3d & flat_reason update.
    let three_d = sample_glasses_report(
        GlassesState::ThreeD,
        "Xreal One Pro connected on card0-DP-1 in 3D mode (3840x1080 @ 60 Hz)",
    );
    let effects = update(&mut app, Message::GlassesLoaded(Ok((three_d, false))));
    assert!(effects.contains(&Effect::LoadRows {
        filter: "works-now".into()
    }));
    assert!(effects.iter().any(|e| matches!(e, Effect::Notify(_))));
    assert_eq!(app.glasses, Some(GlassesState::ThreeD));
    assert!(app.glasses_banner().starts_with("Connected (3D mode)"));
    assert_eq!(app.glasses_notice, None);
}

#[test]
fn mid_game_glasses_transition_shows_m40_restart_notice_until_dismissed_or_stopped() {
    let mut app = App {
        active: Tab::Setup,
        ..App::default()
    };

    // Game starts in 3D mode.
    let three_d = sample_glasses_report(GlassesState::ThreeD, "3840x1080 @ 60 Hz");
    assert!(update(
        &mut app,
        Message::GlassesLoaded(Ok((three_d.clone(), true)))
    )
    .is_empty());
    assert!(app.game_running);
    assert_eq!(app.glasses_notice, None);

    // Glasses switch to normal mode mid-game -> M40 restart notice appears.
    let normal = sample_glasses_report(GlassesState::Normal, "1920x1080");
    let transition_effects = update(&mut app, Message::GlassesLoaded(Ok((normal, true))));
    assert!(transition_effects
        .iter()
        .all(|e| matches!(e, Effect::Notify(_))));
    assert_eq!(
        app.glasses_notice.as_deref(),
        Some(desktop::mid_game_mode_change_notice(GlassesState::Normal))
    );

    // User can dismiss the notice explicitly.
    assert!(update(&mut app, Message::DismissGlassesNotice).is_empty());
    assert_eq!(app.glasses_notice, None);

    // Unplugging mid-game also surfaces the M40 restart notice, and exiting the game clears it.
    let unplugged = sample_glasses_report(GlassesState::NotConnected, "no supported glasses");
    assert!(update(
        &mut app,
        Message::GlassesLoaded(Ok((unplugged.clone(), true)))
    )
    .iter()
    .all(|e| matches!(e, Effect::Notify(_))));
    assert_eq!(
        app.glasses_notice.as_deref(),
        Some(desktop::mid_game_mode_change_notice(
            GlassesState::NotConnected
        ))
    );
    assert!(app.glasses_banner().starts_with("Not connected"));

    assert!(update(&mut app, Message::GlassesLoaded(Ok((unplugged, false)))).is_empty());
    assert!(!app.game_running);
    assert_eq!(app.glasses_notice, None);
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
fn games_live_controls_route_to_the_record_and_reload_rows() {
    let mut app = App {
        active: Tab::Games,
        ..App::default()
    };
    app.games.filter = "works-now".into();
    app.games.rows = vec![sample_game_row(7, true)];

    // The depth slider updates its row at once and asks the engine to write the control record.
    assert_eq!(
        update(
            &mut app,
            Message::Games(games_page::Msg::Depth {
                appid: 7,
                depth: 55
            })
        ),
        vec![Effect::SetLiveControl {
            appid: 7,
            depth: Some(55),
            stereo_3d: None,
            sbs: None
        }]
    );
    assert_eq!(app.games.rows[0].depth, 55);

    // The in-game 3D switch updates its row at once and asks for the same record write.
    assert_eq!(
        update(
            &mut app,
            Message::Games(games_page::Msg::Stereo3d {
                appid: 7,
                on: false
            })
        ),
        vec![Effect::SetLiveControl {
            appid: 7,
            depth: None,
            stereo_3d: Some(false),
            sbs: None
        }]
    );
    assert!(!app.games.rows[0].stereo_3d);

    // The SBS switch does the same.
    assert_eq!(
        update(
            &mut app,
            Message::Games(games_page::Msg::Sbs {
                appid: 7,
                on: false
            })
        ),
        vec![Effect::SetLiveControl {
            appid: 7,
            depth: None,
            stereo_3d: None,
            sbs: Some(false)
        }]
    );
    assert!(!app.games.rows[0].sbs);

    // A successful write reloads rows so depth, switches, and the change counter stay engine-owned.
    assert_eq!(
        update(&mut app, Message::LiveControlSaved(Ok(()))),
        vec![Effect::LoadRows {
            filter: "works-now".into()
        }]
    );

    // A failed write surfaces its error banner and asks for no reload.
    assert!(update(
        &mut app,
        Message::LiveControlSaved(Err("io: no record".into()))
    )
    .is_empty());
    assert_eq!(app.games.error.as_deref(), Some("io: no record"));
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

fn synthetic_xreal_3d_edid() -> Vec<u8> {
    let mut block = vec![0u8; EDID_BLOCK_LEN];
    block[0..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
    let vendor = *b"MRG";
    let c0 = u16::from(vendor[0] - b'A' + 1) & 0x1f;
    let c1 = u16::from(vendor[1] - b'A' + 1) & 0x1f;
    let c2 = u16::from(vendor[2] - b'A' + 1) & 0x1f;
    let mfg = (c0 << 10) | (c1 << 5) | c2;
    block[8..10].copy_from_slice(&mfg.to_be_bytes());
    block[10..12].copy_from_slice(&0x4100u16.to_le_bytes());
    block[18] = 1;
    block[19] = 4;

    let width: u16 = 3840;
    let height: u16 = 1080;
    let h_blank: u16 = 560;
    let v_blank: u16 = 45;
    let pixel_clock_10khz: u16 = 29700;
    block[54..56].copy_from_slice(&pixel_clock_10khz.to_le_bytes());
    block[56] = (width & 0xff) as u8;
    block[57] = (h_blank & 0xff) as u8;
    block[58] = (((width >> 8) as u8 & 0x0f) << 4) | ((h_blank >> 8) as u8 & 0x0f);
    block[59] = (height & 0xff) as u8;
    block[60] = (v_blank & 0xff) as u8;
    block[61] = (((height >> 8) as u8 & 0x0f) << 4) | ((v_blank >> 8) as u8 & 0x0f);

    let sum_127: u8 = block[..127].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    block[127] = 0u8.wrapping_sub(sum_127);
    block
}

#[test]
fn engine_perform_at_executes_all_effects_in_process_without_cli() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let unique = format!(
        "flat3d-app-wiring-{}-{}",
        std::process::id(),
        flat3d_inject::sys::unix_now()
    );
    let root = std::env::temp_dir().join(unique);
    let home = root.join("home");
    let runtime_dir = root.join("runtime");
    let drm_dir = root.join("drm");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&runtime_dir).unwrap();
    fs::create_dir_all(&drm_dir).unwrap();

    let env = BTreeMap::from([
        ("HOME".to_string(), home.display().to_string()),
        (
            "XDG_RUNTIME_DIR".to_string(),
            runtime_dir.display().to_string(),
        ),
        ("FLAT3D_DRM_DIR".to_string(), drm_dir.display().to_string()),
        (
            "FLAT3D_OS_RELEASE".to_string(),
            root.join("missing-os-release").display().to_string(),
        ),
    ]);
    let mut paths = EnginePaths::from_env(&env, 1000).unwrap();
    let recipes_dir = root.join("recipes");
    fs::create_dir_all(&recipes_dir).unwrap();
    paths.recipe_dirs = vec![recipes_dir.clone()];
    paths.display_dirs = vec![repo_root.join("displays")];
    paths.system_dirs = vec![repo_root.join("systems")];

    // Fake Steam library with installed app 870780 (Control).
    let steamapps = home.join(".local/share/Steam/steamapps");
    let game_dir = steamapps.join("common/Control");
    fs::create_dir_all(&game_dir).unwrap();
    fs::write(
        steamapps.join("libraryfolders.vdf"),
        format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
            home.join(".local/share/Steam").display()
        ),
    )
    .unwrap();
    fs::write(
        steamapps.join("appmanifest_870780.acf"),
        "\"AppState\"\n{\n\t\"appid\"\t\t\"870780\"\n\t\"name\"\t\t\"Control\"\n\t\"installdir\"\t\t\"Control\"\n\t\"StateFlags\"\t\t\"4\"\n}\n",
    )
    .unwrap();

    // Valid works-now recipe for 870780.
    fs::write(
        recipes_dir.join("870780-control.recipe"),
        "name: Control\nstereo-status: works-now\nroute: geo11\nstereo-route: geo-11 sbs\nstereo-engine: northlight\nstereo-api: dx11\nstereo-mod: none\nstereo-free: yes\nstereo-safe: yes\nstereo-checked: 2026-12-12\ngeo11-fix: control-fix\ngeo11-exe: Control_DX11.exe\ngeo11-layout: sbs\n",
    )
    .unwrap();

    // Connected Xreal One Pro DRM connector in Full-SBS 3D mode.
    let dp1 = drm_dir.join("card0-DP-1");
    fs::create_dir_all(&dp1).unwrap();
    fs::write(dp1.join("status"), "connected\n").unwrap();
    fs::write(dp1.join("edid"), synthetic_xreal_3d_edid()).unwrap();
    fs::write(dp1.join("modes"), "3840x1080\n1920x1080\n").unwrap();

    // Active run record for our own live PID + run.log breadcrumb.
    let runs_dir = paths.state_dir.join("runs");
    fs::create_dir_all(&runs_dir).unwrap();
    let self_pid = std::process::id();
    let run_rec = RunRecord {
        appid: 870780,
        pid: self_pid,
        mode: RunMode::ThreeD,
    };
    fs::write(
        runs_dir.join(format!("run-{self_pid}.txt")),
        run_rec.to_text(),
    )
    .unwrap();
    fs::create_dir_all(&paths.log_dir).unwrap();
    fs::write(paths.run_log(), "1700000000 launched 870780 in 3d\n").unwrap();

    // Journaled file for Undo(870780).
    let staged_file = game_dir.join("d3d11.dll");
    fs::write(&staged_file, b"proxy").unwrap();
    let journal = Journal {
        key: StoreKey::Steam(870780),
        applied: None,
        entries: vec![JournalEntry::CreatedFile(staged_file.clone())],
    };
    let undo_dir = paths.data.join("undo");
    fs::create_dir_all(&undo_dir).unwrap();
    fs::write(undo_dir.join("870780.txt"), journal.to_text()).unwrap();

    // 1. LoadGlasses detects 3D mode and live game run.
    match engine::perform_at(&paths, Effect::LoadGlasses) {
        Message::GlassesLoaded(Ok((report, running))) => {
            assert_eq!(report.state, GlassesState::ThreeD);
            assert!(running);
        }
        other => panic!("unexpected LoadGlasses outcome: {other:?}"),
    }

    // 2. LoadRows joins Steam catalog, recipe, settings, and 3D glasses -> plays_3d == true.
    match engine::perform_at(
        &paths,
        Effect::LoadRows {
            filter: "all".into(),
        },
    ) {
        Message::Games(games_page::Msg::Rows(Ok(rows))) => {
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].appid, 870780);
            assert!(rows[0].switch_on);
            assert!(rows[0].plays_3d);
            assert_eq!(rows[0].flat_reason, None);
            assert_eq!(desktop::row_outcome_label(&rows[0]), "Plays in 3D");
        }
        other => panic!("unexpected LoadRows outcome: {other:?}"),
    }

    // 3. SetSwitch persists game-off and updates subsequent LoadRows to flat.
    match engine::perform_at(
        &paths,
        Effect::SetSwitch {
            appid: 870780,
            on: false,
        },
    ) {
        Message::SwitchSaved(Ok(())) => {}
        other => panic!("unexpected SetSwitch outcome: {other:?}"),
    }
    match engine::perform_at(
        &paths,
        Effect::LoadRows {
            filter: "all".into(),
        },
    ) {
        Message::Games(games_page::Msg::Rows(Ok(rows))) => {
            assert!(!rows[0].switch_on);
            assert!(!rows[0].plays_3d);
            assert_eq!(rows[0].flat_reason.as_deref(), Some("3D switch is off"));
        }
        other => panic!("unexpected LoadRows after SetSwitch: {other:?}"),
    }

    // 4. SetLiveControl writes the per-game live record, clamped to the recipe range and counted.
    match engine::perform_at(
        &paths,
        Effect::SetLiveControl {
            appid: 870780,
            depth: Some(55),
            stereo_3d: None,
            sbs: Some(false),
        },
    ) {
        Message::LiveControlSaved(Ok(())) => {}
        other => panic!("unexpected SetLiveControl outcome: {other:?}"),
    }
    let record_path =
        flat3d_inject::live_control::record_path(&paths.live_dir(), &StoreKey::Steam(870780));
    let record = flat3d_inject::live_control::read(&record_path)
        .unwrap()
        .expect("the control record is written");
    assert_eq!(record.depth, 55);
    assert!(record.stereo_3d);
    assert!(!record.sbs);
    assert_eq!(record.seq, 2, "depth and SBS bumped the counter twice");
    match engine::perform_at(
        &paths,
        Effect::LoadRows {
            filter: "all".into(),
        },
    ) {
        Message::Games(games_page::Msg::Rows(Ok(rows))) => {
            assert_eq!(rows[0].depth, 55);
            assert!(rows[0].stereo_3d);
            assert!(!rows[0].sbs);
            assert_eq!(rows[0].control_seq, 2);
        }
        other => panic!("unexpected LoadRows after SetLiveControl: {other:?}"),
    }

    // 4b. The saved depth survives a relaunch: a fresh read of the record keeps it (M41).
    let relaunched = flat3d_inject::live_control::read_or(
        &record_path,
        &flat3d_inject::recipes::DepthRange::default(),
    );
    assert_eq!(relaunched.depth, 55);

    // 5. Undo reverses the journaled created file directly via flat3d_inject::undo::undo_game.
    match engine::perform_at(&paths, Effect::Undo(870780)) {
        Message::Games(games_page::Msg::UndoDone(Ok(summary))) => {
            assert!(!summary.is_empty());
            assert!(!staged_file.exists());
        }
        other => panic!("unexpected Undo outcome: {other:?}"),
    }

    // 6. RunSetup(Doctor) executes in-process and returns a structured DoctorReport.
    match engine::perform_at(&paths, Effect::RunSetup(setup_page::SetupKind::Doctor)) {
        Message::Setup(setup_page::Msg::Done(Ok(report))) => {
            assert!(report.checks.iter().any(|c| c.name == "glasses" && c.ok));
            assert!(report.checks.iter().any(|c| c.name == "steam" && c.ok));
        }
        other => panic!("unexpected RunSetup outcome: {other:?}"),
    }

    // 7. LoadLogs merges run.log and active run record directly.
    match engine::perform_at(&paths, Effect::LoadLogs) {
        Message::Logs(logs_page::Msg::Lines(lines)) => {
            assert!(lines.iter().any(|l| l.contains("launched 870780 in 3d")));
            assert!(lines.iter().any(|l| l.contains("record: appid=870780")));
        }
        other => panic!("unexpected LoadLogs outcome: {other:?}"),
    }

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn worker_stopped_routes_errors_to_matching_page_messages() {
    assert!(matches!(
        engine::worker_stopped(&Effect::LoadGlasses),
        Message::GlassesLoaded(Err(ref msg)) if msg == desktop::WORKER_STOPPED
    ));
    assert!(matches!(
        engine::worker_stopped(&Effect::LoadLogs),
        Message::Logs(logs_page::Msg::Failed(ref msg)) if msg == desktop::WORKER_STOPPED
    ));
    assert!(matches!(
        engine::worker_stopped(&Effect::SetLiveControl {
            appid: 1,
            depth: Some(10),
            stereo_3d: None,
            sbs: None
        }),
        Message::LiveControlSaved(Err(ref msg)) if msg == desktop::WORKER_STOPPED
    ));
}

#[test]
fn app_sources_keep_io_in_engine_only() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "rs")
            || path.file_name().is_some_and(|n| n == "engine.rs")
        {
            continue;
        }
        let source = fs::read_to_string(&path).unwrap();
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

/// Strips Rust line (`//`) and nested block (`/* ... */`) comments while collecting every string
/// literal (`"..."` and raw `r#"..."#`) from executable code.
fn strip_comments_and_extract_strings(source: &str) -> (String, Vec<String>) {
    let bytes = source.as_bytes();
    let mut code = String::with_capacity(source.len());
    let mut literals = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        // Line comment.
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Nested block comment.
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            let mut depth = 1usize;
            i += 2;
            while i + 1 < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    if bytes[i] == b'\n' {
                        code.push('\n');
                    }
                    i += 1;
                }
            }
            continue;
        }
        // Raw string literal: r"...", r#"..."#, br"..."
        if (bytes[i] == b'r'
            && i + 1 < bytes.len()
            && (bytes[i + 1] == b'"' || bytes[i + 1] == b'#'))
            || (bytes[i] == b'b'
                && i + 2 < bytes.len()
                && bytes[i + 1] == b'r'
                && (bytes[i + 2] == b'"' || bytes[i + 2] == b'#'))
        {
            let start = if bytes[i] == b'b' { i + 2 } else { i + 1 };
            let mut hashes = 0usize;
            let mut j = start;
            while j < bytes.len() && bytes[j] == b'#' {
                hashes += 1;
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'"' {
                j += 1;
                let content_start = j;
                loop {
                    assert!(j < bytes.len(), "unterminated raw string literal");
                    if bytes[j] == b'"'
                        && j + hashes < bytes.len()
                        && bytes[j + 1..=j + hashes].iter().all(|&b| b == b'#')
                    {
                        literals
                            .push(String::from_utf8_lossy(&bytes[content_start..j]).into_owned());
                        code.push_str("\"\"");
                        i = j + 1 + hashes;
                        break;
                    }
                    j += 1;
                }
                continue;
            }
        }
        // Character literal (skip so `'\"'` does not open a string).
        if bytes[i] == b'\'' {
            if i + 2 < bytes.len() && bytes[i + 1] != b'\\' && bytes[i + 2] == b'\'' {
                code.push_str(&source[i..i + 3]);
                i += 3;
                continue;
            }
            if i + 3 < bytes.len() && bytes[i + 1] == b'\\' && bytes[i + 3] == b'\'' {
                code.push_str(&source[i..i + 4]);
                i += 4;
                continue;
            }
        }
        // Standard string literal.
        if bytes[i] == b'"' {
            i += 1;
            let mut lit = String::new();
            while i < bytes.len() {
                let ch = source[i..].chars().next().unwrap();
                i += ch.len_utf8();
                if ch == '\\' && i < bytes.len() {
                    let next = source[i..].chars().next().unwrap();
                    i += next.len_utf8();
                    lit.push(match next {
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        other => other,
                    });
                    continue;
                }
                if ch == '"' {
                    break;
                }
                lit.push(ch);
            }
            literals.push(lit);
            code.push_str("\"\"");
            continue;
        }

        let ch = source[i..].chars().next().unwrap();
        code.push(ch);
        i += ch.len_utf8();
    }

    (code, literals)
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn app_sources_contain_zero_command_spawns_and_zero_user_facing_sentences() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_rs_files(&root, &mut files);
    files.sort();
    assert!(!files.is_empty());

    for path in files {
        let source = fs::read_to_string(&path).unwrap();
        let (code, literals) = strip_comments_and_extract_strings(&source);
        assert!(
            !code.contains("Command::new"),
            "{} must call flat3d_inject directly instead of Command::new",
            path.display()
        );
        for lit in literals {
            assert!(
                lit.split_whitespace().count() <= 1
                    && !lit.chars().any(|c| c.is_ascii_alphabetic()),
                "{} defines string literal {:?}; user-facing copy belongs in flat3d_inject::face::desktop",
                path.display(),
                lit
            );
        }
    }
}

#[test]
fn all_page_views_and_glasses_banner_build() {
    let mut app = App::default();
    let _ = view_glasses(&app);
    app.glasses = Some(GlassesState::ThreeD);
    app.glasses_detail = "Xreal One Pro connected on card0-DP-1 in 3D mode".into();
    app.glasses_notice =
        Some(desktop::mid_game_mode_change_notice(GlassesState::ThreeD).to_string());
    let _ = view_glasses(&app);
    app.games.rows = vec![sample_game_row(1, true), sample_game_row(2, false)];
    let _ = flat3d_app::view_games::view(&app.games);
    let _ = flat3d_app::view_setup::view(&app.setup);
    let _ = flat3d_app::view_logs::view(&app.logs);
}
