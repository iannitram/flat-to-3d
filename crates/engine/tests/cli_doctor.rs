//! `flat3d-inject doctor` through `cli::execute_with`.

use flat3d_inject::cli::{execute_with, Ctx};
use flat3d_inject::injectors::fetch;
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::testing::FakeRunner;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

const CHECKS: [&str; 5] = ["wrapper", "steam", "pins", "injector", "glasses"];

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|s| (*s).to_string()).collect()
}

fn paths(case: &str) -> EnginePaths {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-doctor-{case}"));
    let drm = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-doctor-drm-{case}"));
    let _ = fs::remove_dir_all(&home);
    let _ = fs::remove_dir_all(&drm);
    fs::create_dir_all(&home).unwrap();
    let env = BTreeMap::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        (
            "FLAT3D_DRM_DIR".to_string(),
            drm.to_string_lossy().into_owned(),
        ),
    ]);
    EnginePaths::from_env(&env, 1000).unwrap()
}

fn seed_file(path: &Path, mode: u32) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, b"x").unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn green(case: &str, with_wrapper: bool) -> (EnginePaths, FakeRunner) {
    let p = paths(case);
    let home = p.home.clone();
    if with_wrapper {
        seed_file(&p.wrapper_bin(), 0o755);
    }
    seed_file(
        &home.join(".local/share/Steam/steamapps/libraryfolders.vdf"),
        0o644,
    );
    seed_file(&p.data.join("bin/flat3d-uevr-inject.exe"), 0o644);
    (p, FakeRunner::new())
}

fn doctor(p: &EnginePaths, fake: &mut FakeRunner) -> (i32, serde_json::Value) {
    let mut ctx = Ctx {
        paths: p,
        runner: fake,
        json: true,
    };
    let out = execute_with(&args(&["doctor", "--json"]), &mut ctx);
    assert_eq!(out.stdout.lines().count(), 1, "one envelope line");
    (out.code, serde_json::from_str(out.stdout.trim()).unwrap())
}

fn names(data: &serde_json::Value) -> Vec<&str> {
    data["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect()
}

fn find_check<'a>(data: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    data["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("missing check {name} in {data}"))
}

fn decode_hex_file(path: &Path) -> Vec<u8> {
    let hex: String = fs::read_to_string(path)
        .unwrap()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

fn tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let rel = path.strip_prefix(root).unwrap().to_path_buf();
            if path.is_dir() {
                out.insert(rel, Vec::new());
                walk(&path, root, out);
            } else {
                out.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

#[test]
fn exit_follows_report() {
    let (p, mut fake) = green("exit-follows", true);
    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(env["ok"], true);
    assert_eq!(env["command"], "doctor");
    let data = &env["data"];
    let all = names(data);
    assert_eq!(&all[..CHECKS.len()], &CHECKS[..]);
    assert_eq!(*all.last().unwrap(), "system");
    let no_tbd = !fetch::parse_pins(fetch::PINS)
        .values()
        .any(|pin| pin.sha256 == fetch::TBD);
    assert_eq!(data["ok"], no_tbd);
    assert_eq!(code, if data["ok"] == true { 0 } else { 1 });
}

#[test]
fn red_report_exits_1() {
    let (p, mut fake) = green("red-exits", false);
    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(code, 1);
    let data = &env["data"];
    assert_eq!(data["ok"], false);
    assert_eq!(data["checks"][0]["name"], "wrapper");
    assert_eq!(data["checks"][0]["ok"], false);
    assert!(data["checks"][0]["fix"]
        .as_str()
        .unwrap()
        .contains("flat3d-inject install"));
}

#[test]
fn doctor_runs_only_probes() {
    let (p, mut fake) = green("only-probes", true);
    let before = tree(&p.home);
    let _ = doctor(&p, &mut fake);
    assert_eq!(tree(&p.home), before, "doctor writes nothing");
    let probes: [&[&str]; 3] = [
        &["lspci", "-nn"],
        &["glxinfo", "-B"],
        &["vulkaninfo", "--summary"],
    ];
    for argv in &fake.ran {
        assert!(
            probes.iter().any(|probe| argv
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .starts_with(probe)),
            "not a probe: {argv:?}"
        );
    }
}

#[test]
fn doctor_reports_glasses_states_advisories_and_malformed_display_errors() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let evidence = repo.join("docs/notes/evidence/2026-12-06-glasses");
    let shipped = fs::read_to_string(repo.join("displays/xreal-one-pro.display")).unwrap();

    let (p, mut fake) = green("glasses-advisories", true);
    let displays = p.data.join("displays");
    fs::create_dir_all(&displays).unwrap();
    fs::write(displays.join("xreal-one-pro.display"), &shipped).unwrap();

    // 1. NotConnected is ok: true with no glasses-* advisories.
    let (_code, env) = doctor(&p, &mut fake);
    let data = &env["data"];
    let glasses_check = find_check(data, "glasses");
    assert_eq!(glasses_check["ok"], true);
    assert!(glasses_check["detail"]
        .as_str()
        .unwrap()
        .contains("no supported glasses connected"));
    assert!(!names(data).iter().any(|n| n.starts_with("glasses-")));

    // 2. Normal mode is ok: true and emits glasses-<problem_id> advisory rows.
    let dp1 = p.drm_dir.join("card0-DP-1");
    fs::create_dir_all(&dp1).unwrap();
    fs::write(dp1.join("status"), "connected\n").unwrap();
    fs::write(
        dp1.join("edid"),
        decode_hex_file(&evidence.join("normal-mode.edid.hex")),
    )
    .unwrap();
    fs::copy(evidence.join("normal-mode.modes.txt"), dp1.join("modes")).unwrap();

    let (_code, env) = doctor(&p, &mut fake);
    let data = &env["data"];
    let glasses_check = find_check(data, "glasses");
    assert_eq!(glasses_check["ok"], true);
    assert!(glasses_check["detail"]
        .as_str()
        .unwrap()
        .contains("normal mode (1920x1080)"));
    let half_sbs = find_check(data, "glasses-half-sbs-edid-ambiguous");
    assert_eq!(half_sbs["ok"], true);
    assert!(half_sbs["detail"]
        .as_str()
        .unwrap()
        .starts_with("worked around:"));
    let kde_scale = find_check(data, "glasses-kde-x11-scale-125");
    assert_eq!(kde_scale["ok"], true);
    assert!(kde_scale["detail"].as_str().unwrap().starts_with("open:"));

    // 3. 3D mode is ok: true and reports 3840x1080 @ 60 Hz.
    fs::write(
        dp1.join("edid"),
        decode_hex_file(&evidence.join("3d-mode.edid.hex")),
    )
    .unwrap();
    fs::copy(evidence.join("3d-mode.modes.txt"), dp1.join("modes")).unwrap();
    let (_code, env) = doctor(&p, &mut fake);
    let data = &env["data"];
    let glasses_check = find_check(data, "glasses");
    assert_eq!(glasses_check["ok"], true);
    assert!(glasses_check["detail"]
        .as_str()
        .unwrap()
        .contains("3D mode (3840x1080 @ 60 Hz)"));

    // 4. Malformed .display file turns the glasses check red (ok: false, exit 1).
    fs::write(displays.join("bad.display"), "name: Missing Keys\n").unwrap();
    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(code, 1);
    let data = &env["data"];
    assert_eq!(data["ok"], false);
    let glasses_check = find_check(data, "glasses");
    assert_eq!(glasses_check["ok"], false);
    assert!(glasses_check["detail"]
        .as_str()
        .unwrap()
        .contains("bad.display"));
    assert_eq!(
        glasses_check["fix"],
        "fix the display file named in the message"
    );
}
