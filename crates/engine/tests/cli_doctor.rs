//! End-to-end integration tests for `flat3d-inject doctor` (`cli::execute_with` and direct
//! `cli::doctor::doctor_report`).

use flat3d_inject::api::DoctorReport;
use flat3d_inject::cli::{doctor::doctor_report, execute_with, Ctx};
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::testing::FakeRunner;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

const CORE_CHECKS: [&str; 7] = [
    "glasses", "displays", "wrapper", "steam", "pins", "injector", "system",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn shipped_display() -> String {
    fs::read_to_string(repo_root().join("displays/xreal-one-pro.display")).unwrap()
}

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|s| (*s).to_string()).collect()
}

fn paths_with_env(case: &str, extra: &[(&str, String)]) -> EnginePaths {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-doctor-{case}"));
    let drm = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-doctor-drm-{case}"));
    let _ = fs::remove_dir_all(&home);
    let _ = fs::remove_dir_all(&drm);
    fs::create_dir_all(&home).unwrap();
    let mut env = BTreeMap::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        (
            "FLAT3D_DRM_DIR".to_string(),
            drm.to_string_lossy().into_owned(),
        ),
    ]);
    for (k, v) in extra {
        env.insert((*k).to_string(), v.clone());
    }
    EnginePaths::from_env(&env, 1000).unwrap()
}

fn paths(case: &str) -> EnginePaths {
    paths_with_env(case, &[])
}

fn seed_file(path: &Path, contents: &[u8], mode: u32) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// Seeds a healthy post-`flat3d-inject install` SteamOS user layout (shipped `.display`, shipped
/// `build`-status `.recipe` files, `libraryfolders.vdf`, and optional `flat3d-run` wrapper —
/// intentionally omitting `flat3d-uevr-inject.exe` to verify SteamOS hosts pass without it when no
/// `works-now` UEVR recipe is active).
fn green(case: &str, with_wrapper: bool) -> (EnginePaths, FakeRunner) {
    let p = paths(case);
    if with_wrapper {
        seed_file(&p.wrapper_bin(), b"#!/bin/sh\n", 0o755);
    }
    seed_file(
        &p.home
            .join(".local/share/Steam/steamapps/libraryfolders.vdf"),
        b"\"libraryfolders\" {}\n",
        0o644,
    );
    seed_file(
        &p.data.join("displays/xreal-one-pro.display"),
        shipped_display().as_bytes(),
        0o644,
    );
    let repo_recipes = repo_root().join("recipes");
    for entry in fs::read_dir(&repo_recipes).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "recipe") {
            let name = path.file_name().unwrap();
            seed_file(
                &p.data.join("recipes").join(name),
                &fs::read(&path).unwrap(),
                0o644,
            );
        }
    }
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
    assert!(out.stderr.is_empty(), "stderr empty in --json mode");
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

const UEVR_WORKS_NOW: &str = "\
name: Star Wars Zero Company
stereo-status: works-now
route: uevr
stereo-route: uevr full sbs 3840x1080
stereo-engine: Unreal Engine 5
stereo-api: dx12
stereo-mod: none
stereo-free: yes
stereo-safe: yes
stereo-checked: 2026-12-12
uevr-exe: ZeroCompany-Win64-Shipping.exe
";

const GEO11_WORKS_NOW: &str = "\
name: Control
stereo-status: works-now
route: geo11
stereo-route: geo-11 full sbs 3840x1080
stereo-engine: Northlight
stereo-api: dx11
stereo-mod: none
stereo-free: yes
stereo-safe: yes
stereo-checked: 2026-12-12
geo11-fix: control-fix
geo11-exe: Control_DX11.exe
";

#[test]
fn fresh_steamos_host_is_green_and_orders_all_seven_core_checks() {
    let (p, mut fake) = green("fresh-steamos-green", true);
    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(code, 0, "expected exit 0 on healthy SteamOS host: {env}");
    assert_eq!(env["ok"], true);
    assert_eq!(env["command"], "doctor");
    let data = &env["data"];
    assert_eq!(data["ok"], true);

    let core: Vec<&str> = names(data)
        .into_iter()
        .filter(|n| !n.starts_with("glasses-") && !n.starts_with("system-"))
        .collect();
    assert_eq!(core, CORE_CHECKS);

    assert_eq!(find_check(data, "pins")["ok"], true);
    assert_eq!(find_check(data, "pins")["detail"], "0 active route pins");
    assert_eq!(find_check(data, "pins")["fix"], "");

    assert_eq!(find_check(data, "injector")["ok"], true);
    assert_eq!(
        find_check(data, "injector")["detail"],
        "not needed (no works-now uevr recipe)"
    );
    assert_eq!(find_check(data, "injector")["fix"], "");

    // Direct Rust entry point returns the exact same DoctorReport without JSON round-tripping.
    let direct: DoctorReport = doctor_report(&p, &mut fake);
    let deserialized: DoctorReport = serde_json::from_value(data.clone()).unwrap();
    assert_eq!(direct, deserialized);
}

#[test]
fn missing_or_non_executable_wrapper_and_missing_steam_vdf_exit_1() {
    let (p, mut fake) = green("red-wrapper", false);
    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(code, 1);
    let data = &env["data"];
    assert_eq!(data["ok"], false);
    let wrapper = find_check(data, "wrapper");
    assert_eq!(wrapper["ok"], false);
    assert_eq!(wrapper["fix"], "flat3d-inject install");

    // Non-executable regular file (0o644) also fails wrapper check.
    seed_file(&p.wrapper_bin(), b"#!/bin/sh\n", 0o644);
    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(code, 1);
    assert_eq!(find_check(&env["data"], "wrapper")["ok"], false);

    // Making wrapper 0o755 restores green, and removing libraryfolders.vdf turns steam red.
    fs::set_permissions(p.wrapper_bin(), fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_file(
        p.home
            .join(".local/share/Steam/steamapps/libraryfolders.vdf"),
    )
    .unwrap();
    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(code, 1);
    let steam = find_check(&env["data"], "steam");
    assert_eq!(steam["ok"], false);
    assert_eq!(steam["fix"], "steam");
}

#[test]
fn doctor_runs_only_probes_and_mutates_zero_files() {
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
fn displays_check_covers_missing_src_layered_and_malformed_profiles() {
    // 1. Missing .display profiles in both FLAT3D_SRC_DIR and ~/.local/share/flat3d/displays.
    let (p, mut fake) = green("displays-missing", true);
    fs::remove_dir_all(p.data.join("displays")).unwrap();
    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(code, 1);
    let disp = find_check(&env["data"], "displays");
    assert_eq!(disp["ok"], false);
    assert_eq!(disp["fix"], "flat3d-inject install");
    assert_eq!(find_check(&env["data"], "glasses")["ok"], true);

    // 2. FLAT3D_SRC_DIR/displays satisfies the displays check even before install.
    let p_src = paths_with_env(
        "displays-src-dir",
        &[("FLAT3D_SRC_DIR", repo_root().to_string_lossy().into_owned())],
    );
    seed_file(&p_src.wrapper_bin(), b"#!/bin/sh\n", 0o755);
    seed_file(
        &p_src
            .home
            .join(".local/share/Steam/steamapps/libraryfolders.vdf"),
        b"\"libraryfolders\" {}\n",
        0o644,
    );
    let (code, env) = doctor(&p_src, &mut fake);
    assert_eq!(code, 0, "{env}");
    let disp = find_check(&env["data"], "displays");
    assert_eq!(disp["ok"], true);
    assert!(disp["detail"].as_str().unwrap().contains("Xreal One Pro"));
}

#[test]
fn doctor_reports_glasses_states_advisories_and_malformed_display_errors() {
    let repo = repo_root();
    let evidence = repo.join("docs/notes/evidence/2026-12-06-glasses");

    let (p, mut fake) = green("glasses-advisories", true);
    let displays = p.data.join("displays");

    // 1. NotConnected is ok: true with no glasses-* advisories.
    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(code, 0);
    let data = &env["data"];
    let glasses_check = find_check(data, "glasses");
    assert_eq!(glasses_check["ok"], true);
    assert!(glasses_check["detail"]
        .as_str()
        .unwrap()
        .contains("no supported glasses connected"));
    assert!(!names(data).iter().any(|n| n.starts_with("glasses-")));

    // 2. Normal mode is ok: true and emits glasses-<problem_id> advisory rows ahead of displays.
    let dp1 = p.drm_dir.join("card0-DP-1");
    fs::create_dir_all(&dp1).unwrap();
    fs::write(dp1.join("status"), "connected\n").unwrap();
    fs::write(
        dp1.join("edid"),
        decode_hex_file(&evidence.join("normal-mode.edid.hex")),
    )
    .unwrap();
    fs::copy(evidence.join("normal-mode.modes.txt"), dp1.join("modes")).unwrap();

    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(code, 0);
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

    let all_names = names(data);
    let glasses_pos = all_names.iter().position(|&n| n == "glasses").unwrap();
    let displays_pos = all_names.iter().position(|&n| n == "displays").unwrap();
    assert!(
        displays_pos > glasses_pos + 2,
        "glasses-* advisories follow glasses before displays: {all_names:?}"
    );

    // 3. 3D mode is ok: true and reports 3840x1080 @ 60 Hz.
    fs::write(
        dp1.join("edid"),
        decode_hex_file(&evidence.join("3d-mode.edid.hex")),
    )
    .unwrap();
    fs::copy(evidence.join("3d-mode.modes.txt"), dp1.join("modes")).unwrap();
    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(code, 0);
    let data = &env["data"];
    let glasses_check = find_check(data, "glasses");
    assert_eq!(glasses_check["ok"], true);
    assert!(glasses_check["detail"]
        .as_str()
        .unwrap()
        .contains("3D mode (3840x1080 @ 60 Hz)"));

    // 4. Malformed .display file turns the displays check red (ok: false, exit 1).
    fs::write(displays.join("bad.display"), "name: Missing Keys\n").unwrap();
    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(code, 1);
    let data = &env["data"];
    assert_eq!(data["ok"], false);
    let displays_check = find_check(data, "displays");
    assert_eq!(displays_check["ok"], false);
    assert!(displays_check["detail"]
        .as_str()
        .unwrap()
        .contains("bad.display"));
    assert_eq!(
        displays_check["fix"],
        "fix the display file named in the message"
    );
}

#[test]
fn pins_and_injector_scope_to_active_works_now_recipes_and_catch_malformed_recipes() {
    let (p, mut fake) = green("pins-and-injector", true);
    let recipes_dir = p.data.join("recipes");

    // 1. Non-`works-now` recipe referencing TBD-at-pin `geo11` + `control-fix` stays green.
    let geo11_untested =
        GEO11_WORKS_NOW.replace("stereo-status: works-now", "stereo-status: untested");
    seed_file(
        &recipes_dir.join("870780-control.recipe"),
        geo11_untested.as_bytes(),
        0o644,
    );
    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(code, 0, "{env}");
    assert_eq!(
        find_check(&env["data"], "pins")["detail"],
        "0 active route pins"
    );

    // 2. Promoting Geo-11 recipe to `works-now` turns `pins` red with `packaging/pin.sh control-fix`
    //    while `injector` remains ok (not a UEVR route).
    seed_file(
        &recipes_dir.join("870780-control.recipe"),
        GEO11_WORKS_NOW.as_bytes(),
        0o644,
    );
    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(code, 1);
    let pins_check = find_check(&env["data"], "pins");
    assert_eq!(pins_check["ok"], false);
    assert_eq!(pins_check["detail"], "control-fix, geo11");
    assert_eq!(pins_check["fix"], "packaging/pin.sh control-fix");
    assert_eq!(find_check(&env["data"], "injector")["ok"], true);
    fs::remove_file(recipes_dir.join("870780-control.recipe")).unwrap();

    // 3. Adding a `works-now` UEVR recipe verifies the pinned `uevr` digest (`pins` ok: true),
    //    but turns `injector` red until `flat3d-uevr-inject.exe` is installed.
    seed_file(
        &recipes_dir.join("2075800-zero-company.recipe"),
        UEVR_WORKS_NOW.as_bytes(),
        0o644,
    );
    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(code, 1);
    let pins_check = find_check(&env["data"], "pins");
    assert_eq!(pins_check["ok"], true);
    assert_eq!(pins_check["detail"], "1 active route pin verified");
    let inj = find_check(&env["data"], "injector");
    assert_eq!(inj["ok"], false);
    assert_eq!(inj["fix"], "tools/build-win.sh --install");
    assert!(inj["detail"]
        .as_str()
        .unwrap()
        .ends_with("bin/flat3d-uevr-inject.exe"));

    // 4. Installing `flat3d-uevr-inject.exe` turns the whole report green again.
    let exe = p.data.join("bin/flat3d-uevr-inject.exe");
    seed_file(&exe, b"MZ", 0o644);
    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(code, 0, "{env}");
    assert_eq!(find_check(&env["data"], "injector")["ok"], true);
    assert_eq!(
        find_check(&env["data"], "injector")["detail"],
        exe.display().to_string()
    );

    // 5. Active UEVR recipe referencing a `fetch: manual` or unknown profile pin fails `pins`.
    let manual_profile = format!("{UEVR_WORKS_NOW}uevr-profile: ac7-prereqs\n");
    seed_file(
        &recipes_dir.join("2075800-zero-company.recipe"),
        manual_profile.as_bytes(),
        0o644,
    );
    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(code, 1);
    let pins_check = find_check(&env["data"], "pins");
    assert_eq!(pins_check["ok"], false);
    assert_eq!(pins_check["detail"], "ac7-prereqs");
    assert_eq!(pins_check["fix"], "packaging/pin.sh ac7-prereqs");
    fs::remove_file(recipes_dir.join("2075800-zero-company.recipe")).unwrap();

    // 6. Malformed `.recipe` file is never silently swallowed and names the broken recipe file.
    seed_file(
        &recipes_dir.join("999999-broken.recipe"),
        b"name: Broken Recipe\n",
        0o644,
    );
    let (code, env) = doctor(&p, &mut fake);
    assert_eq!(code, 1);
    let pins_check = find_check(&env["data"], "pins");
    assert_eq!(pins_check["ok"], false);
    assert!(pins_check["detail"]
        .as_str()
        .unwrap()
        .contains("999999-broken.recipe"));
    assert!(pins_check["fix"]
        .as_str()
        .unwrap()
        .contains("999999-broken.recipe"));
}
