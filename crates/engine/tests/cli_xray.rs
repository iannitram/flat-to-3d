#[path = "support/scenes.rs"]
mod scenes;

use flat3d_inject::api::{ComfortVerdict, Response, XrayReport};
use flat3d_inject::cli::{execute_with, parse_any, AnyCommand, Ctx, ViewCommand};
use flat3d_inject::live_control;
use flat3d_inject::recipes::StoreKey;
use flat3d_inject::stereo_xray::{GRID_COLS, GRID_ROWS};
use flat3d_inject::testing::FakeRunner;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::time::{Duration, SystemTime};

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|s| (*s).to_string()).collect()
}

fn texture_pixel(x: i32, y: i32, seed: u32) -> u8 {
    let mut h = (x.wrapping_mul(374_761_393) as u32)
        ^ (y.wrapping_mul(668_265_263) as u32)
        ^ seed.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) & 0xFF) as u8
}

/// Writes a synthetic Full-SBS P6 PPM image where perimeter HUD rows use `hud_shift` and interior
/// scene rows use `scene_shift` (`x_R = x_L + shift`).
fn write_sbs_ppm(
    path: &Path,
    eye_w: u32,
    eye_h: u32,
    scene_shift: i32,
    hud_shift: i32,
    mtime_secs: Option<u64>,
) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let full_w = eye_w * 2;
    let hud_band = (eye_h as usize * 2) / GRID_ROWS;
    let mut rgb = Vec::with_capacity((full_w * eye_h * 3) as usize);
    for y in 0..eye_h as usize {
        let is_hud = y < hud_band || y >= eye_h as usize - hud_band;
        let shift = if is_hud { hud_shift } else { scene_shift };
        for x in 0..eye_w as usize {
            let v = texture_pixel(x as i32, y as i32, 1);
            rgb.extend_from_slice(&[v, v, v]);
        }
        for x in 0..eye_w as usize {
            let v = texture_pixel(x as i32 - shift, y as i32, 1);
            rgb.extend_from_slice(&[v, v, v]);
        }
    }
    let mut file = File::create(path).unwrap();
    write!(file, "P6\n{full_w} {eye_h}\n255\n").unwrap();
    file.write_all(&rgb).unwrap();
    file.flush().unwrap();
    if let Some(secs) = mtime_secs {
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }
}

#[test]
fn parses_valid_xray_forms_and_rejects_invalid_usage() {
    let bare = parse_any(&args(&["xray"])).unwrap();
    assert!(!bare.json);
    assert_eq!(
        bare.command,
        AnyCommand::View(ViewCommand::Xray {
            path: None,
            appid: None,
            ceiling_millideg: None,
        })
    );

    let with_path = parse_any(&args(&["xray", "/tmp/a.png"])).unwrap();
    assert_eq!(
        with_path.command,
        AnyCommand::View(ViewCommand::Xray {
            path: Some("/tmp/a.png".into()),
            appid: None,
            ceiling_millideg: None,
        })
    );

    let with_flags = parse_any(&args(&["xray", "--appid", "42", "--ceiling-deg", "0.8"])).unwrap();
    assert_eq!(
        with_flags.command,
        AnyCommand::View(ViewCommand::Xray {
            path: None,
            appid: Some(42),
            ceiling_millideg: Some(800),
        })
    );

    let with_json_and_path = parse_any(&args(&[
        "xray",
        "--json",
        "/tmp/a.png",
        "--ceiling-deg",
        "1.5",
    ]))
    .unwrap();
    assert!(with_json_and_path.json);
    assert_eq!(
        with_json_and_path.command,
        AnyCommand::View(ViewCommand::Xray {
            path: Some("/tmp/a.png".into()),
            appid: None,
            ceiling_millideg: Some(1500),
        })
    );

    let reordered = parse_any(&args(&[
        "xray",
        "--ceiling-deg",
        "10.0",
        "/tmp/b.ppm",
        "--appid",
        "7",
    ]))
    .unwrap();
    assert_eq!(
        reordered.command,
        AnyCommand::View(ViewCommand::Xray {
            path: Some("/tmp/b.ppm".into()),
            appid: Some(7),
            ceiling_millideg: Some(10_000),
        })
    );

    let paths = scenes::no_steam("cli-xray-usage");
    for bad in [
        &["xray", "--unknown"][..],
        &["xray", "--appid"][..],
        &["xray", "--appid", "abc"][..],
        &["xray", "--ceiling-deg"][..],
        &["xray", "--ceiling-deg", "nope"][..],
        &["xray", "--ceiling-deg", "0"][..],
        &["xray", "--ceiling-deg", "0.0001"][..],
        &["xray", "--ceiling-deg", "-1.0"][..],
        &["xray", "--ceiling-deg", "10.1"][..],
        &["xray", "--ceiling-deg", "NaN"][..],
        &["xray", "--ceiling-deg", "inf"][..],
        &["xray", "/tmp/a.png", "/tmp/b.png"][..],
        &["xray", "--appid", "1", "--appid", "2"][..],
        &["xray", "--ceiling-deg", "1.0", "--ceiling-deg", "2.0"][..],
    ] {
        let mut runner = FakeRunner::new();
        let mut ctx = Ctx {
            paths: &paths,
            runner: &mut runner,
            json: true,
        };
        let mut argv = args(bad);
        argv.push("--json".into());
        let out = execute_with(&argv, &mut ctx);
        assert_eq!(out.code, 2, "expected exit code 2 for {bad:?}");
        assert!(
            out.stderr.is_empty(),
            "stderr should be empty in --json mode"
        );
        let env: Response<serde_json::Value> = serde_json::from_str(out.stdout.trim()).unwrap();
        assert!(!env.ok, "expected ok: false for {bad:?}");
        assert_eq!(env.error.unwrap().code, "usage", "bad args: {bad:?}");
    }
}

#[test]
fn xray_explicit_ppm_returns_single_line_json_report() {
    let paths = scenes::no_steam("cli-xray-explicit");
    let ppm_path = paths.home.join("synthetic_sbs.ppm");
    // eye_w = 320, fov = 57 -> ceiling_px ~= 5.61 px; shift = 3 px -> Comfortable.
    write_sbs_ppm(&ppm_path, 320, 180, 3, 0, None);

    let mut runner = FakeRunner::new();
    let mut ctx = Ctx {
        paths: &paths,
        runner: &mut runner,
        json: true,
    };
    let out = execute_with(
        &args(&["xray", &ppm_path.to_string_lossy(), "--json"]),
        &mut ctx,
    );
    assert_eq!(
        out.code, 0,
        "stderr: {}, stdout: {}",
        out.stderr, out.stdout
    );
    assert!(out.stderr.is_empty());
    assert_eq!(out.stdout.lines().count(), 1, "must emit single-line JSON");

    let env: Response<XrayReport> = serde_json::from_str(out.stdout.trim()).unwrap();
    assert!(env.ok);
    assert_eq!(env.command, "xray");
    let report = env.data.expect("XrayReport payload");
    assert_eq!(report.verdict, ComfortVerdict::Comfortable);
    assert!(report.max_far_px > 0.0);
    assert!((report.ceiling_deg - 1.0).abs() < 1e-4);
    assert_eq!(report.tiles.len(), GRID_COLS * GRID_ROWS);
    assert_eq!(report.tiles.len(), 336);
}

#[test]
fn xray_appid_discovers_newest_screenshot_and_enriches_recommended_depth() {
    let paths = scenes::no_steam("cli-xray-appid-discover");
    let appid = 42u32;
    let shots_dir = paths.home.join(format!(
        ".local/share/Steam/userdata/1001/760/remote/{appid}/screenshots"
    ));
    let older = shots_dir.join("older_comfortable.ppm");
    let newer = shots_dir.join("newer_diverged.ppm");

    // Older screenshot is comfortable; newer screenshot is heavily diverged (shift = 20 px on 320 px eye,
    // where ceiling_px ~= 5.61 px).
    write_sbs_ppm(&older, 320, 180, 3, 0, Some(1_700_000_100));
    write_sbs_ppm(&newer, 320, 180, 20, 0, Some(1_700_000_200));

    // Seed live control depth = 80 so recommend_depth can compute a lower safe depth.
    live_control::set(&paths, &StoreKey::Steam(appid), Some(80), None, None).unwrap();

    let mut runner = FakeRunner::new();
    let mut ctx = Ctx {
        paths: &paths,
        runner: &mut runner,
        json: true,
    };
    let out = execute_with(&args(&["xray", "--appid", "42", "--json"]), &mut ctx);
    assert_eq!(
        out.code, 0,
        "stderr: {}, stdout: {}",
        out.stderr, out.stdout
    );
    assert!(out.stderr.is_empty());
    assert_eq!(out.stdout.lines().count(), 1);

    let env: Response<XrayReport> = serde_json::from_str(out.stdout.trim()).unwrap();
    assert!(env.ok);
    assert_eq!(env.command, "xray");
    let report = env.data.expect("XrayReport payload");
    assert_eq!(report.source_path, newer.display().to_string());
    assert_eq!(report.verdict, ComfortVerdict::Diverged);
    assert!(report.max_far_px > report.ceiling_px);
    let rec = report
        .recommended_depth
        .expect("diverged frame with active depth=80 should populate recommended_depth");
    assert!(rec < 80, "expected recommended depth < 80, got {rec}");
    assert_eq!(report.tiles.len(), 336);
}

#[test]
fn xray_missing_screenshot_returns_not_found_exit_1() {
    let paths = scenes::no_steam("cli-xray-missing");
    let mut runner = FakeRunner::new();
    let mut ctx = Ctx {
        paths: &paths,
        runner: &mut runner,
        json: true,
    };
    let out = execute_with(&args(&["xray", "--appid", "999999", "--json"]), &mut ctx);
    assert_eq!(out.code, 1);
    assert!(out.stderr.is_empty());
    assert_eq!(out.stdout.lines().count(), 1);

    let env: Response<serde_json::Value> = serde_json::from_str(out.stdout.trim()).unwrap();
    assert!(!env.ok);
    assert_eq!(env.command, "xray");
    assert_eq!(env.error.unwrap().code, "not-found");
}
