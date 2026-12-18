//! End-to-end verification of the A3 Unified Change Journal (`#435`, ruling 75, `SPEC.md` M40).
//!
//! Covers:
//! 1. `flat3d-journal 1` wire-format round-tripping across all 5 entry kinds + applied-route
//!    metadata and explicit rejection of legacy `flat3d-undo 1` records.
//! 2. Strict reverse-order reversal across `CreatedFile`, `ReplacedFile`, `CreatedDir`,
//!    `IniPatch`, and `LaunchOptions`, preserving unrelated in-game INI edits while restoring
//!    patched INI keys byte-for-byte.
//! 3. Applying two routes' worth of changes to a fake game folder + Proton prefix and verifying
//!    `flat3d-inject undo <appid>` restores the entire tree byte-for-byte (`#435` Done criterion).
//! 4. Answering `"already applied?"` from the journal alone with zero `.env` sidecar files.
//! 5. Automatic flat-launch restoration via [`wrapper::run_with_glasses`] (`SPEC.md` M40) while
//!    retaining `LaunchOptions` in the journal for `uninstall`.

#[path = "support/uevr_home.rs"]
mod uevr_home;

use flat3d_inject::api::GlassesState;
use flat3d_inject::injectors::{self, aw2, fetch, RouteEnv};
use flat3d_inject::recipes::{Recipe, StoreKey};
use flat3d_inject::runs::RunMode;
use flat3d_inject::testing::FakeRunner;
use flat3d_inject::undo::{self, undo_actions, Journal, UndoAction};
use flat3d_inject::{install, launch_options, wrapper};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const GEO11_SHA: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const FIX_SHA: &str = "2222222222222222222222222222222222222222222222222222222222222222";

const FAKE_PINS: &str = "\
uevr.fetch: auto
uevr.version: nightly-01143-4ee5c6b6162dee2291fc75f9dfc57667f6d45a2d
uevr.url: https://example.invalid/uevr.zip
uevr.size: 5
uevr.sha256: 3333333333333333333333333333333333333333333333333333333333333333
uevr.license: MIT

geo11.fetch: auto
geo11.version: fixture-geo11-1
geo11.url: https://example.invalid/geo11-fixture.7z
geo11.size: 7
geo11.sha256: 1111111111111111111111111111111111111111111111111111111111111111
geo11.license: unstated

control-fix.fetch: auto
control-fix.version: fixture-fix-1
control-fix.url: https://example.invalid/control-fix-fixture.zip
control-fix.size: 9
control-fix.sha256: 2222222222222222222222222222222222222222222222222222222222222222
control-fix.license: unstated
";

fn scratch(case: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("change_journal")
        .join(case);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_bytes(path: &Path, bytes: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// Snapshot every directory (`None`) and regular file (`Some(bytes)`) under `root`, sorted by
/// relative path so equality verifies 100% byte-for-byte restoration.
fn snapshot_tree(root: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, Option<Vec<u8>>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let rel = path.strip_prefix(root).unwrap().to_path_buf();
            if path.is_dir() {
                out.push((rel, None));
                walk(root, &path, out);
            } else {
                out.push((rel, Some(fs::read(&path).unwrap())));
            }
        }
    }
    let mut out = Vec::new();
    if root.exists() {
        walk(root, root, &mut out);
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn recipe(appid: u32, route_id: &str) -> Recipe {
    Recipe {
        appid,
        name: "Test Game".into(),
        status: "works-now".into(),
        route_id: Some(route_id.into()),
        route: format!("{route_id} description"),
        engine: "custom".into(),
        api: "dx11".into(),
        mod_url: "none".into(),
        free: "yes".into(),
        safe: "yes".into(),
        checked: "2026-12-12".into(),
        depth: Default::default(),
    }
}

#[test]
fn flat3d_journal_round_trips_all_entry_kinds_and_rejects_legacy_undo_v1() {
    let root = scratch("roundtrip-and-reject");
    let ini_path = root.join("cfg/Game\tUser.ini");
    write_bytes(&ini_path, "[Display]\r\nWidth = 1920\r\nVolume=80");

    let mut journal = Journal::new(StoreKey::Steam(2651280));
    journal.set_applied_route(
        "geo11",
        BTreeMap::from([("geo11-exe".into(), "Bin\\Game\t.exe".into())]),
        RouteEnv {
            env: vec![("WINEDLLOVERRIDES".into(), "d3d11,nvapi64=n,b\n\r\\".into())],
            unset: vec!["XR_RUNTIME_JSON".into()],
            args: Vec::new(),
        },
    );
    journal.set_launch_options(
        "MANGOHUD=1 %command% -novid\t\\x",
        "MANGOHUD=1 ~/.local/bin/flat3d-run %command% -novid\t\\x",
    );
    journal
        .create_dir_all(&root.join("ShaderFixes/Sub"))
        .unwrap();
    journal
        .write_file(
            &root.join("ShaderFixes/Sub/fix.hlsl"),
            b"ps_5_0",
            &root.join("ShaderFixes/Sub/fix.hlsl.bak"),
        )
        .unwrap();
    write_bytes(&root.join("d3d11.dll"), b"original-d3d11");
    journal
        .write_file(
            &root.join("d3d11.dll"),
            b"geo11-d3d11",
            &root.join("d3d11.dll.flat3d-backup"),
        )
        .unwrap();
    journal
        .patch_ini(
            &ini_path,
            &[
                ("Display", "Width", "3840"),
                ("Stereo", "FullSBS", "true\r"),
            ],
        )
        .unwrap();

    let wire = journal.to_text();
    assert!(wire.starts_with("flat3d-journal 1\nkey\tsteam:2651280\n"));
    let parsed = Journal::from_text(&wire).unwrap();
    assert_eq!(parsed, journal);

    // Ruling 75: legacy `flat3d-undo 1` files are explicitly rejected.
    let fixture = include_str!("fixtures/steam-undo-870780.txt");
    assert!(fixture.starts_with("flat3d-undo 1\n"));
    assert_eq!(
        Journal::from_text(fixture),
        Err("not a change journal".to_string())
    );
}

#[test]
fn reverse_order_undo_restores_all_five_kinds_and_preserves_in_game_ini_changes() {
    let root = scratch("all-five-kinds");
    let game = root.join("game");
    let data = root.join("data");
    fs::create_dir_all(&game).unwrap();

    let existing_dll = game.join("d3d11.dll");
    let existing_ini = game.join("Config/Engine.ini");
    let original_ini = "[Display]\r\nResolution = 1920x1080 \r\nAudioVolume=80";
    write_bytes(&existing_dll, b"game-native-dll");
    write_bytes(&existing_ini, original_ini);

    let mut journal = Journal::steam(500);
    journal.set_launch_options("-skipintro", "flat3d-run %command% -skipintro");
    journal
        .write_file(
            &existing_dll,
            b"stereo-proxy-dll",
            &game.join("d3d11.dll.flat3d-backup"),
        )
        .unwrap();
    journal
        .patch_ini(
            &existing_ini,
            &[
                ("Display", "Resolution", "3840x1080"),
                ("Stereo", "EnableSBS", "1"),
            ],
        )
        .unwrap();
    let created_ini = game.join("NewSub/Created.ini");
    journal
        .patch_ini(&created_ini, &[("Hook", "Mode", "sbs")])
        .unwrap();
    let marker = game.join("NewSub/.flat3d-applied");
    journal
        .write_file(&marker, b"ok", &game.join("NewSub/.flat3d-applied.bak"))
        .unwrap();

    let actions = undo_actions(&journal);
    assert!(matches!(&actions[0], UndoAction::RemoveFile(p) if p == &marker));
    assert!(matches!(&actions[1], UndoAction::RestoreIni { path, .. } if path == &created_ini));
    assert!(matches!(&actions[2], UndoAction::RemoveDir(d) if d == &game.join("NewSub")));
    assert!(matches!(&actions[3], UndoAction::RestoreIni { path, .. } if path == &existing_ini));
    assert!(matches!(&actions[4], UndoAction::RestoreFile { path, .. } if path == &existing_dll));
    assert_eq!(
        actions[5],
        UndoAction::SetLaunchOptions("-skipintro".into())
    );

    // Simulate the game rewriting an unrelated INI key (`AudioVolume=55`) during 3D play.
    let during_play = fs::read_to_string(&existing_ini)
        .unwrap()
        .replace("AudioVolume=80", "AudioVolume=55");
    fs::write(&existing_ini, during_play).unwrap();

    undo::save_record(&data, &journal).unwrap();
    let res = undo::undo_game(&data, 500).unwrap();
    assert_eq!(res.appid, 500);
    assert_eq!(fs::read(&existing_dll).unwrap(), b"game-native-dll");
    assert!(!game.join("d3d11.dll.flat3d-backup").exists());
    assert!(!game.join("NewSub").exists());
    assert_eq!(
        fs::read_to_string(&existing_ini).unwrap(),
        "[Display]\r\nResolution = 1920x1080 \r\nAudioVolume=55"
    );
    assert!(!undo::record_path(&data, 500).exists());
}

#[test]
fn two_routes_worth_of_changes_undo_via_cli_byte_for_byte() {
    // #435 Done criterion: apply two routes' worth of changes to a fake game folder + prefix and
    // verify `flat3d-inject undo <game>` restores the entire tree byte-for-byte.
    let (_tmp, p, game) = uevr_home::uevr_ready("two-routes-byte-exact");
    let library = game.install_dir.parent().unwrap().parent().unwrap();
    let prefix = library
        .join("compatdata")
        .join(game.appid.to_string())
        .join("pfx");
    let renderer =
        prefix.join("drive_c/users/steamuser/AppData/Local/Remedy/AlanWake2/renderer.ini");
    let engine_ini = game.install_dir.join("Config/GameUserSettings.ini");
    let proxy_src = p.cache().join("aw2-proxy/version.dll");

    write_bytes(&game.install_dir.join("Game.exe"), b"shipping-exe\x00\xff");
    write_bytes(&game.install_dir.join("d3d11.dll"), b"original-d3d11-bytes");
    write_bytes(&game.install_dir.join("dxgi.dll"), b"original-dxgi-bytes");
    write_bytes(&game.install_dir.join("bin/keep.dll"), b"keep-me");
    write_bytes(
        &engine_ini,
        "; user comment\r\n[/Script/Engine.GameUserSettings]\r\nResolutionSizeX = 1920\r\nResolutionSizeY = 1080\r\nbUseVSync=True",
    );
    write_bytes(
        &renderer,
        b"{\r\n  \"m_eWindowMode\": 1,\r\n  \"m_bFilmGrain\": true\r\n}\r\n",
    );
    write_bytes(&proxy_src, b"aw2-stereo-version-dll");

    let pins = fetch::parse_pins(FAKE_PINS);
    let uevr_cache = fetch::cache_dir(&pins["uevr"], &p);
    write_bytes(
        &uevr_cache.join(fetch::MARKER),
        format!("{}\n", pins["uevr"].sha256),
    );
    let geo11_cache = fetch::cache_dir(&pins["geo11"], &p);
    write_bytes(&geo11_cache.join(fetch::MARKER), format!("{GEO11_SHA}\n"));
    write_bytes(&geo11_cache.join("3Dmigoto/x64/d3d11.dll"), b"geo11-d3d11");
    write_bytes(
        &geo11_cache.join("3Dmigoto/x64/nvapi64.dll"),
        b"geo11-nvapi",
    );
    write_bytes(
        &geo11_cache.join("3Dmigoto/x64/d3dxdm.ini"),
        b"direct_mode=sbs\n",
    );
    let fix_cache = fetch::cache_dir(&pins["control-fix"], &p);
    write_bytes(&fix_cache.join(fetch::MARKER), format!("{FIX_SHA}\n"));
    write_bytes(
        &fix_cache.join("d3dx.ini"),
        b"[Stereo]\nforce_stereo=0\n[Device]\n;get_resolution_from = depth_buffer\n",
    );
    write_bytes(&fix_cache.join("ShaderFixes/stereo-ps.txt"), b"shader-fix");
    write_bytes(&fix_cache.join("Nested/Deep/lut.bin"), b"\x01\x02\x03");

    let baseline = snapshot_tree(library);

    // 1. First route via `ensure_applied_in`: UEVR stages profile + marker + created prefix folders,
    //    followed by switching to Geo-11 via `ensure_applied_in` (which undoes UEVR and stages Geo-11).
    let mut runner = FakeRunner::new();
    let uevr_settings = BTreeMap::from([("uevr-exe".into(), "Game.exe".into())]);
    injectors::ensure_applied_in(
        &game,
        &recipe(game.appid, "uevr"),
        &uevr_settings,
        &p,
        &mut runner,
        &pins,
    )
    .unwrap();

    let geo11_settings = BTreeMap::from([
        ("geo11-exe".into(), "Game.exe".into()),
        ("geo11-fix".into(), "control-fix".into()),
        ("geo11-remove-first".into(), "dxgi.dll".into()),
        ("geo11-d3dx".into(), "get_resolution_from=swap_chain".into()),
    ]);
    injectors::ensure_applied_in(
        &game,
        &recipe(game.appid, "geo11"),
        &geo11_settings,
        &p,
        &mut runner,
        &pins,
    )
    .unwrap();

    // 2. Layer a second route's mutations (AW2 renderer.ini JSON backup/replace + version.dll proxy
    //    + GameUserSettings.ini key-level stereo overrides) directly into the same game's journal
    //    so one journal carries two full routes' worth of changes simultaneously!
    let mut journal = undo::read_journal(&p.data, game.appid).unwrap();
    let aw2_journal = aw2::apply(game.appid, &game.install_dir, &prefix, &proxy_src).unwrap();
    journal.entries.extend(aw2_journal.entries);
    journal
        .patch_ini(
            &engine_ini,
            &[
                ("/Script/Engine.GameUserSettings", "ResolutionSizeX", "3840"),
                ("/Script/Engine.GameUserSettings", "bUseVSync", "False"),
                ("Stereo3D", "EyeSeparation", "40"),
            ],
        )
        .unwrap();
    journal
        .patch_ini(
            &engine_ini,
            &[("/Script/Engine.GameUserSettings", "ResolutionSizeX", "7680")],
        )
        .unwrap();
    undo::write_journal(&p.data, &journal).unwrap();

    assert_ne!(snapshot_tree(library), baseline);

    // 3. Run the real `flat3d-inject undo <appid> --json` CLI binary and verify byte-for-byte restore!
    let xdg_data = p.data.parent().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_flat3d-inject"))
        .args(["undo", &game.appid.to_string(), "--json"])
        .env("HOME", &p.home)
        .env("XDG_DATA_HOME", xdg_data)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("\"ok\":true"));
    assert!(!undo::record_path(&p.data, game.appid).exists());
    assert_eq!(snapshot_tree(library), baseline);
}

#[test]
fn journal_answers_already_applied_alone_and_preserves_launch_options_on_restage() {
    let (_tmp, p, game) = uevr_home::home("journal-alone-reuse");
    write_bytes(&game.install_dir.join("Game.exe"), b"exe");
    write_bytes(&game.install_dir.join("dxgi.dll"), b"old-dxgi");
    let pins = fetch::parse_pins(FAKE_PINS);
    let geo11_cache = fetch::cache_dir(&pins["geo11"], &p);
    write_bytes(&geo11_cache.join(fetch::MARKER), format!("{GEO11_SHA}\n"));
    write_bytes(&geo11_cache.join("3Dmigoto/x64/d3d11.dll"), b"geo11-d3d11");
    write_bytes(
        &geo11_cache.join("3Dmigoto/x64/nvapi64.dll"),
        b"geo11-nvapi",
    );
    write_bytes(
        &geo11_cache.join("3Dmigoto/x64/d3dxdm.ini"),
        b"direct_mode=sbs\n",
    );
    let fix_cache = fetch::cache_dir(&pins["control-fix"], &p);
    write_bytes(&fix_cache.join(fetch::MARKER), format!("{FIX_SHA}\n"));
    write_bytes(&fix_cache.join("d3dx.ini"), b"[Stereo]\nforce_stereo=0\n");

    launch_options::save_record(
        &p.data,
        game.appid,
        "-nolauncher",
        "~/.local/bin/flat3d-run %command% -nolauncher",
    )
    .unwrap();

    let rec = recipe(game.appid, "geo11");
    let mut settings = BTreeMap::from([
        ("geo11-exe".into(), "Game.exe".into()),
        ("geo11-fix".into(), "control-fix".into()),
        ("geo11-remove-first".into(), "dxgi.dll".into()),
        ("geo11-separation".into(), "40".into()),
    ]);
    let mut runner = FakeRunner::new();
    let first =
        injectors::ensure_applied_in(&game, &rec, &settings, &p, &mut runner, &pins).unwrap();
    assert!(!p.data.join("env").exists());

    // Second call reuses directly from the journal (even with `geo11-remove-first` having moved `dxgi.dll`).
    let journal_before = fs::read_to_string(undo::record_path(&p.data, game.appid)).unwrap();
    let second =
        injectors::ensure_applied_in(&game, &rec, &settings, &p, &mut runner, &pins).unwrap();
    assert_eq!(first, second);
    assert_eq!(
        fs::read_to_string(undo::record_path(&p.data, game.appid)).unwrap(),
        journal_before
    );

    // Changing a setting undoes and re-stages while preserving `LaunchOptions` in the journal!
    settings.insert("geo11-separation".into(), "65".into());
    injectors::ensure_applied_in(&game, &rec, &settings, &p, &mut runner, &pins).unwrap();
    assert!(fs::read_to_string(game.install_dir.join("d3dxdm.ini"))
        .unwrap()
        .contains("dm_separation=65"));

    // Deleting a staged file triggers clean re-staging as well while keeping `LaunchOptions`.
    fs::remove_file(game.install_dir.join("nvapi64.dll")).unwrap();
    injectors::ensure_applied_in(&game, &rec, &settings, &p, &mut runner, &pins).unwrap();
    assert!(game.install_dir.join("nvapi64.dll").is_file());

    let saved_launch = launch_options::read_record(&p.data, game.appid)
        .unwrap()
        .unwrap();
    assert_eq!(saved_launch.before, "-nolauncher");
    assert_eq!(
        saved_launch.applied,
        "~/.local/bin/flat3d-run %command% -nolauncher"
    );
}

#[test]
fn flat_launch_after_3d_restores_games_own_settings_and_keeps_launch_record_for_uninstall() {
    // SPEC M40: after playing in 3D, a flat launch (`GlassesState::Normal`) restores persistent 3D
    // DLLs and INI edits before the game starts so the game finds its own settings, while keeping
    // `LaunchOptions` in the journal so `uninstall` still cleans `localconfig.vdf`.
    let (root, mut p, game) = uevr_home::uevr_ready("m40-flat-launch-after-3d");
    let library = root.join("lib");
    let steam = p.home.join(flat3d_inject::steam::DEFAULT_STEAM_ROOT);
    write_bytes(
        &steam.join("steamapps/libraryfolders.vdf"),
        format!(
            "\"libraryfolders\" {{\n \"0\" {{ \"path\" \"{}\" }}\n}}\n",
            library.display()
        ),
    );
    write_bytes(
        &library.join("steamapps/appmanifest_2075800.acf"),
        "\"AppState\" {\n \"appid\" \"2075800\"\n \"name\" \"Game\"\n \"StateFlags\" \"4\"\n \"installdir\" \"G\"\n}\n",
    );

    let game_ini = game.install_dir.join("Saved/Config/Engine.ini");
    let flat_ini =
        "[SystemSettings]\r\nr.MotionBlurQuality=4\r\nr.DefaultFeature.AntiAliasing=2\r\n";
    write_bytes(&game_ini, flat_ini);
    write_bytes(&game.install_dir.join("Game.exe"), b"exe");
    write_bytes(&game.install_dir.join("d3d11.dll"), b"flat-d3d11");
    let baseline_game = snapshot_tree(&game.install_dir);

    let pin = fetch::pin("uevr").unwrap();
    let cache_dir = fetch::cache_dir(&pin, &p);
    write_bytes(&cache_dir.join(fetch::MARKER), format!("{}\n", pin.sha256));
    let recipes_dir = root.join("recipes");
    write_bytes(
        &recipes_dir.join("2075800-game.recipe"),
        "name: Game\nstereo-status: works-now\nroute: uevr\nstereo-route: uevr\nstereo-engine: UE5\nstereo-api: dx12\nstereo-mod: none\nstereo-free: yes\nstereo-safe: yes\nstereo-checked: 2026-12-12\nuevr-exe: Game.exe\n",
    );
    p.recipe_dirs = vec![recipes_dir];

    let wrapper_bin = p.wrapper_bin().to_string_lossy().into_owned();
    let before_opts = "-novid";
    let applied_opts = launch_options::add_wrapper_at(before_opts, &wrapper_bin);
    launch_options::save_record(&p.data, game.appid, before_opts, &applied_opts).unwrap();
    let localconfig = steam.join("userdata/1/config/localconfig.vdf");
    write_bytes(
        &localconfig,
        format!(
            "\"UserLocalConfigStore\" {{\n \"Software\" {{\n  \"Valve\" {{\n   \"Steam\" {{\n    \"apps\" {{\n     \"2075800\" {{\n      \"LaunchOptions\" \"{applied_opts}\"\n     }}\n    }}\n   }}\n  }}\n }}\n}}\n"
        ),
    );

    let env = BTreeMap::from([
        ("HOME".into(), p.home.to_string_lossy().into_owned()),
        ("SteamAppId".into(), game.appid.to_string()),
    ]);
    let argv = vec!["Game.exe".to_string()];

    // 1. Launch in 3D (`GlassesState::ThreeD`).
    let (launch_3d, res_3d) = wrapper::run_with_glasses(
        &argv,
        &env,
        &p,
        GlassesState::ThreeD,
        101,
        1_700_000_001,
        &mut FakeRunner::new(),
        |planned| {
            assert_eq!(planned.record.mode, RunMode::ThreeD);
            Ok(())
        },
    );
    res_3d.unwrap();
    assert_eq!(launch_3d.record.mode, RunMode::ThreeD);

    let mut active_journal = undo::read_journal(&p.data, game.appid).unwrap();
    active_journal
        .write_file(
            &game.install_dir.join("d3d11.dll"),
            b"stereo-3d-dll",
            &game.install_dir.join("d3d11.dll.flat3d-backup"),
        )
        .unwrap();
    active_journal
        .patch_ini(&game_ini, &[("SystemSettings", "r.MotionBlurQuality", "0")])
        .unwrap();
    undo::write_journal(&p.data, &active_journal).unwrap();
    assert_eq!(
        fs::read(game.install_dir.join("d3d11.dll")).unwrap(),
        b"stereo-3d-dll"
    );
    assert!(fs::read_to_string(&game_ini)
        .unwrap()
        .contains("r.MotionBlurQuality=0"));

    // 2. Launch FLAT (`GlassesState::Normal`): inside `launcher`, verify the game immediately
    //    sees its own pre-3D `Engine.ini` and `d3d11.dll` byte-for-byte!
    let (_launch_flat, res_flat) = wrapper::run_with_glasses(
        &argv,
        &env,
        &p,
        GlassesState::Normal,
        102,
        1_700_000_002,
        &mut FakeRunner::new(),
        |planned| {
            assert_eq!(planned.record.mode, RunMode::Flat);
            assert!(planned.command.env.is_empty());
            assert_eq!(snapshot_tree(&game.install_dir), baseline_game);
            assert_eq!(fs::read_to_string(&game_ini).unwrap(), flat_ini);
            Ok(())
        },
    );
    res_flat.unwrap();
    assert!(!root.join("lib/steamapps/compatdata").exists());

    // 3. `LaunchOptions` survived flat restoration so `uninstall` strips `flat3d-run` cleanly!
    let keep = launch_options::read_record(&p.data, game.appid)
        .unwrap()
        .unwrap();
    assert_eq!(keep.before, before_opts);

    let mut uplan = install::uninstall_plan(&p.home.to_string_lossy());
    uplan.launch_records = p.data.join("undo").to_string_lossy().into_owned();
    install::execute_uninstall(&uplan, &mut FakeRunner::new()).unwrap();
    let vdf_after = fs::read_to_string(&localconfig).unwrap();
    assert!(vdf_after.contains("\"LaunchOptions\" \"-novid\""));
    assert!(!vdf_after.contains("flat3d-run"));
    assert!(!undo::record_path(&p.data, game.appid).exists());
}
