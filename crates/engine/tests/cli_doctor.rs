//! `flat3d-inject doctor` through `cli::execute_with`.

use flat3d_inject::cli::{execute_with, Ctx};
use flat3d_inject::injectors::fetch;
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::testing::FakeRunner;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

const CHECKS: [&str; 4] = ["wrapper", "steam", "pins", "injector"];

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|s| (*s).to_string()).collect()
}

fn paths(case: &str) -> EnginePaths {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-doctor-{case}"));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).unwrap();
    let env = BTreeMap::from([("HOME".to_string(), home.to_string_lossy().into_owned())]);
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
