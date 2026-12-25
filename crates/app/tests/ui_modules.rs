//! Integration tests for the expanded Desktop Mode companion app:
//! theme, Glasses page (profile, SBS calibration, Xreal host controls), per-game stereo presets,
//! SBS-friendly 2D view mode, keyboard/gamepad navigation, notifications, and log search/export.

use flat3d_app::gamepad::{map_linux_js_event, FocusState, NavAction};
use flat3d_app::glasses_page::{self, GlassesEffect, GlassesMessage, GlassesPageState};
use flat3d_app::{games_page, logs_page, theme, update, view_shell, App, Effect, Message, Tab};
use flat3d_inject::api::GlassesState;
use flat3d_inject::glasses::GlassesReport;
use flat3d_inject::presets::StereoPreset;
use flat3d_inject::rows::GameRow;
use flat3d_inject::xreal_host::{XrealDisplayMode, XrealHostCommand};

fn sample_row(appid: u32) -> GameRow {
    GameRow {
        appid,
        name: "Spider-Man 2".into(),
        status: "works-now".into(),
        status_label: "Works now".into(),
        status_colour: "#3FB950".into(),
        switch_on: true,
        plays_3d: true,
        flat_reason: None,
        depth: 65,
        depth_min: 0,
        depth_max: 100,
        depth_default: 50,
        stereo_3d: true,
        sbs: true,
        control_seq: 1,
        has_recipe: true,
    }
}

#[test]
fn theme_parses_hex_colors_and_builds_dark_theme() {
    let _ = theme::app_theme();
    let blue = theme::status_color("#1A9FFF");
    assert!((blue.r - (0x1A as f32 / 255.0)).abs() < 0.01);
    let fallback = theme::status_color("#ZZZZZZ");
    assert_eq!(fallback, theme::TEXT_MUTED);
}

#[test]
fn glasses_page_clamps_depth_and_brightness_and_emits_host_commands() {
    let mut state = GlassesPageState::default();
    assert!(glasses_page::update(&mut state, GlassesMessage::SetTestDepth(2.5)).is_empty());
    assert_eq!(state.test_depth, 1.0);
    assert!(glasses_page::update(&mut state, GlassesMessage::SetTestDepth(f32::NAN)).is_empty());
    assert_eq!(state.test_depth, 0.0);

    let eff = glasses_page::update(&mut state, GlassesMessage::SetBrightness(150));
    assert_eq!(
        eff,
        vec![GlassesEffect::ApplyHostCommand(
            XrealHostCommand::SetBrightness(100)
        )]
    );
    assert_eq!(state.host.brightness, 100);

    let eff2 = glasses_page::update(&mut state, GlassesMessage::SetKeepAwake(true));
    assert_eq!(
        eff2,
        vec![GlassesEffect::ApplyHostCommand(
            XrealHostCommand::SetKeepAwake(true)
        )]
    );
    assert!(state.host.keep_awake);

    let eff3 = glasses_page::update(
        &mut state,
        GlassesMessage::RequestMode(XrealDisplayMode::Stereo3d),
    );
    assert_eq!(
        eff3,
        vec![GlassesEffect::ApplyHostCommand(
            XrealHostCommand::RequestMode(XrealDisplayMode::Stereo3d)
        )]
    );
}

#[test]
fn games_presets_save_apply_and_reset_roundtrip() {
    let mut state = games_page::GamesState::default();
    state.rows = vec![sample_row(2651280)];

    // Draft and save custom preset from current row (depth 65 / 100 = 0.65)
    assert!(games_page::update(
        &mut state,
        games_page::Msg::PresetDraftChanged {
            appid: 2651280,
            name: "Night Swinging".into(),
        }
    )
    .is_none());
    let save_action = games_page::update(&mut state, games_page::Msg::SavePreset(2651280));
    assert!(matches!(
        save_action,
        Some(games_page::Action::SavePresets(_))
    ));

    let saved = state.presets_for(2651280);
    assert!(saved.iter().any(|p| p.name == "Night Swinging"));

    // Apply a preset and verify live control action
    let preset = StereoPreset {
        name: "Subtle".into(),
        depth: 0.35,
        stereo_3d: true,
        sbs: true,
    };
    let apply_action = games_page::update(
        &mut state,
        games_page::Msg::ApplyPreset {
            appid: 2651280,
            preset,
        },
    );
    assert_eq!(
        apply_action,
        Some(games_page::Action::SetLiveControl {
            appid: 2651280,
            depth: Some(35),
            stereo_3d: Some(true),
            sbs: Some(true),
        })
    );

    // Reset restores builtins
    let reset_action = games_page::update(&mut state, games_page::Msg::ResetPresets(2651280));
    assert!(matches!(
        reset_action,
        Some(games_page::Action::SavePresets(_))
    ));
    assert!(!state
        .presets_for(2651280)
        .iter()
        .any(|p| p.name == "Night Swinging"));
}

#[test]
fn logs_search_and_diagnostics_export_flow() {
    let mut app = App::default();
    app.glasses = Some(GlassesState::ThreeD);
    app.glasses_detail = "Xreal One Pro 3840x1080".into();
    app.logs.lines = vec![
        "launch: spiderman2 started in 3D".into(),
        "error: connector timeout".into(),
    ];

    update(
        &mut app,
        Message::Logs(logs_page::Msg::SetSearch("spider".into())),
    );
    assert_eq!(
        logs_page::visible(&app.logs),
        vec!["launch: spiderman2 started in 3D"]
    );

    let effects = update(&mut app, Message::Logs(logs_page::Msg::ExportPressed));
    assert_eq!(effects.len(), 1);
    match &effects[0] {
        Effect::ExportDiagnostics(bundle) => {
            assert!(bundle.contains("Xreal One Pro 3840x1080"));
            assert!(bundle.contains("launch: spiderman2 started in 3D"));
        }
        other => panic!("expected ExportDiagnostics, got {other:?}"),
    }
}

#[test]
fn gamepad_navigation_cycles_tabs_toggles_sbs_and_moves_focus() {
    let mut app = App::default();
    assert_eq!(app.active, Tab::Games);

    let _ = update(&mut app, Message::Nav(NavAction::NextTab));
    assert_eq!(app.active, Tab::Glasses);
    let _ = update(&mut app, Message::Nav(NavAction::NextTab));
    assert_eq!(app.active, Tab::Setup);
    let _ = update(&mut app, Message::Nav(NavAction::PrevTab));
    let _ = update(&mut app, Message::Nav(NavAction::PrevTab));
    assert_eq!(app.active, Tab::Games);
    app.games.rows = vec![sample_row(1), sample_row(2)];

    let _ = update(&mut app, Message::Nav(NavAction::Down));
    assert_eq!(app.focus.item_index, 1);
    let _ = update(&mut app, Message::Nav(NavAction::ToggleSbs));
    assert!(app.sbs_view);

    // View builds cleanly in both normal and SBS 2D view modes across all 4 tabs
    for tab in Tab::ALL {
        app.active = tab;
        app.sbs_view = false;
        let _ = view_shell(&app);
        app.sbs_view = true;
        let _ = view_shell(&app);
    }

    // Verify Linux js_event mapping and FocusState helpers
    assert_eq!(map_linux_js_event(1, 0, 1), Some(NavAction::Confirm));
    assert_eq!(map_linux_js_event(1, 4, 1), Some(NavAction::PrevTab));
    assert_eq!(map_linux_js_event(1, 5, 1), Some(NavAction::NextTab));
    assert_eq!(map_linux_js_event(1, 6, 1), Some(NavAction::ToggleSbs));
    let mut focus = FocusState::default();
    focus.move_prev(0);
    assert_eq!(focus.item_index, 0);
}

#[test]
fn notifications_toggle_suppresses_transition_alerts() {
    let mut app = App::default();
    update(&mut app, Message::ToggleNotifications(false));
    let report = GlassesReport {
        state: GlassesState::ThreeD,
        detail: "3840x1080".into(),
        connector: None,
        profile: None,
    };
    let effects = update(&mut app, Message::GlassesLoaded(Ok((report, false))));
    assert!(effects.iter().all(|e| !matches!(e, Effect::Notify(_))));
}

#[test]
fn stereo_xray_flow_applies_depth_saves_preset_exports_diagnostics_and_renders() {
    use flat3d_app::xray_page::{XrayMsg, XrayViewMode};
    use flat3d_inject::face::xray;
    use flat3d_inject::stereo_xray::{ComfortVerdict, TileZone, XrayReport, GRID_COLS, GRID_ROWS};

    let mut app = App::default();
    app.games.rows = vec![sample_row(2651280)];

    let effects = update(
        &mut app,
        Message::Games(games_page::Msg::AnalyzeGame(2651280)),
    );
    assert_eq!(app.active, Tab::Glasses);
    assert!(app.xray.busy);
    assert_eq!(app.xray.target_appid, Some(2651280));
    assert!(effects.iter().any(|e| matches!(
        e,
        Effect::AnalyzeScreenshot {
            appid: Some(2651280),
            current_depth: Some((65, 0, 100)),
            ..
        }
    )));

    let mut tiles = vec![TileZone::SafeDepth; GRID_COLS * GRID_ROWS];
    tiles[0] = TileZone::HudPlane;
    tiles[1] = TileZone::NearLimit;
    tiles[2] = TileZone::Diverged;
    tiles[3] = TileZone::Mismatch;
    let report = XrayReport {
        source_path: "/tmp/shot.png".into(),
        width: 3840,
        height: 1080,
        grid_cols: GRID_COLS,
        grid_rows: GRID_ROWS,
        tiles,
        p5_px: -0.5,
        p50_px: 14.2,
        p95_px: 38.0,
        max_far_px: 45.6,
        hud_disparity_px: 0.3,
        hud_aligned: true,
        eyes_swapped: false,
        lr_sync_score: 0.94,
        ceiling_deg: 1.0,
        ceiling_px: 33.7,
        verdict: ComfortVerdict::Diverged,
        recommended_depth: Some(48),
    };
    assert!(update(&mut app, Message::Xray(XrayMsg::Analyzed(Ok(report)))).is_empty());
    assert!(!app.xray.busy);
    assert!(app.xray.report.is_some());

    let apply_eff = update(&mut app, Message::Xray(XrayMsg::ApplyRecommendedDepth));
    assert_eq!(
        apply_eff,
        vec![Effect::SetLiveControl {
            appid: 2651280,
            depth: Some(48),
            stereo_3d: None,
            sbs: None,
        }]
    );
    assert_eq!(app.games.rows[0].depth, 48);

    let save_eff = update(&mut app, Message::Xray(XrayMsg::SaveRecommendedPreset));
    assert!(matches!(save_eff.as_slice(), [Effect::SavePresets(_)]));
    assert!(app
        .games
        .presets_for(2651280)
        .iter()
        .any(|p| p.name == xray::PRESET_NAME_AUTO));

    assert!(update(&mut app, Message::Xray(XrayMsg::SetCeilingDeg(1.5))).is_empty());
    assert_eq!(app.xray.ceiling_deg, 1.5);
    assert!(update(
        &mut app,
        Message::Xray(XrayMsg::SetViewMode(XrayViewMode::LrSync))
    )
    .is_empty());
    app.sbs_view = false;
    let _ = view_shell(&app);
    app.sbs_view = true;
    let _ = view_shell(&app);

    let export_eff = update(&mut app, Message::Logs(logs_page::Msg::ExportPressed));
    match export_eff.as_slice() {
        [Effect::ExportDiagnostics(bundle)] => {
            assert!(bundle.contains("[Stereo X-Ray]"));
            assert!(bundle.contains("Safe max depth: 48"));
        }
        other => panic!("expected ExportDiagnostics, got {other:?}"),
    }
}

#[test]
fn glasses_firmware_check_opens_download_when_behind_and_renders_all_states() {
    use flat3d_app::view_glasses_page;
    use flat3d_inject::api::GlassesState;
    use flat3d_inject::xreal_host::{
        FirmwareInfo, FirmwareStatus, XrealHostCommand, XREAL_OTA_URL,
    };

    let mut state = GlassesPageState::default();
    assert_eq!(
        glasses_page::update(&mut state, GlassesMessage::CheckFirmware),
        vec![GlassesEffect::CheckFirmware]
    );
    assert!(state.firmware_loading);

    let behind = FirmwareInfo {
        installed: Some("1.7.0.20250925155123".into()),
        latest: Some("1.9.2".into()),
        status: FirmwareStatus::UpdateAvailable,
        download_url: XREAL_OTA_URL.into(),
        source_online: false,
        detail: "Installed firmware 1.7.0.20250925155123".into(),
    };
    assert!(glasses_page::update(&mut state, GlassesMessage::FirmwareLoaded(behind)).is_empty());
    assert!(!state.firmware_loading);
    assert_eq!(state.firmware.status, FirmwareStatus::UpdateAvailable);

    assert_eq!(
        glasses_page::update(&mut state, GlassesMessage::OpenFirmwareDownload),
        vec![GlassesEffect::OpenUrl(XREAL_OTA_URL.to_string())]
    );
    let _ = view_glasses_page::view_cards(&state, Some(GlassesState::Normal), "card0-DP-1");

    let up_to_date = FirmwareInfo {
        installed: Some("1.9.2".into()),
        latest: Some("1.9.2".into()),
        status: FirmwareStatus::UpToDate,
        download_url: XREAL_OTA_URL.into(),
        source_online: true,
        detail: "Installed firmware 1.9.2".into(),
    };
    assert!(
        glasses_page::update(&mut state, GlassesMessage::FirmwareLoaded(up_to_date)).is_empty()
    );
    let _ = view_glasses_page::view_cards(&state, Some(GlassesState::ThreeD), "card0-DP-1");

    assert_eq!(
        glasses_page::update(&mut state, GlassesMessage::SetDimmer(2)),
        vec![GlassesEffect::ApplyHostCommand(
            XrealHostCommand::SetDimmer(2)
        )]
    );
    assert_eq!(state.host.dimmer, 2);

    assert_eq!(
        glasses_page::update(&mut state, GlassesMessage::SetColorTemp(7)),
        vec![GlassesEffect::ApplyHostCommand(
            XrealHostCommand::SetColorTemp(7)
        )]
    );
    assert_eq!(state.host.color_temp, 7);

    assert_eq!(
        glasses_page::update(&mut state, GlassesMessage::SetScreenEnabled(false)),
        vec![GlassesEffect::ApplyHostCommand(
            XrealHostCommand::SetScreenEnabled(false)
        )]
    );
    assert!(!state.host.screen_enabled);

    assert_eq!(
        glasses_page::update(&mut state, GlassesMessage::Recenter),
        vec![GlassesEffect::ApplyHostCommand(XrealHostCommand::Recenter)]
    );

    let unknown = FirmwareInfo::default();
    assert!(glasses_page::update(&mut state, GlassesMessage::FirmwareLoaded(unknown)).is_empty());
    let _ = view_glasses_page::view_cards(&state, None, "");
}
