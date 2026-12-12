use flat3d_inject::{api::ApiError, install, testing::FakeRunner};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn fixture(name: &str, omit: &[&str]) -> (PathBuf, PathBuf, PathBuf) {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("install_execute")
        .join(name);
    let _ = fs::remove_dir_all(&root);
    let home = root.join("home");
    let src = root.join("src");
    fs::create_dir_all(&home).unwrap();
    for (path, data) in [
        ("flat3d-inject", "inject"),
        ("flat3d-run", "run"),
        ("recipes/1-a.recipe", "recipe"),
        ("recipes/notes.txt", "notes"),
        ("displays/xreal-one-pro.display", "display"),
        ("displays/README.md", "readme"),
        ("systems/steamos.system", "system"),
    ] {
        if omit.contains(&path) {
            continue;
        }
        let file = src.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, data).unwrap();
    }
    (root, home, src)
}

fn plan(home: &Path, src: &Path) -> install::InstallPlan {
    install::install_plan(home.to_str().unwrap(), src.to_str().unwrap())
}

fn err(result: Result<flat3d_inject::api::InstallReport, ApiError>, code: &str) -> ApiError {
    let error = result.unwrap_err();
    assert_eq!(error.code, code);
    error
}

fn mode(path: PathBuf) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn execute_copies_binaries_and_shipped_data_with_no_commands() {
    let (_, home, src) = fixture("copies", &[]);
    let p = plan(&home, &src);
    let mut runner = FakeRunner::new();
    let report = install::execute(&p, &mut runner).unwrap();
    assert!(runner.ran.is_empty());
    assert_eq!(report.summary, "");
    assert_eq!(mode(home.join(".local/bin/flat3d-inject")), 0o755);
    assert_eq!(mode(home.join(".local/bin/flat3d-run")), 0o755);
    assert!(home.join(".local/share/flat3d/recipes/1-a.recipe").exists());
    assert!(!home.join(".local/share/flat3d/recipes/notes.txt").exists());
    assert_eq!(
        mode(home.join(".local/share/flat3d/displays/xreal-one-pro.display")),
        0o644
    );
    assert!(!home.join(".local/share/flat3d/displays/README.md").exists());
    assert!(home
        .join(".local/share/flat3d/systems/steamos.system")
        .exists());
}

#[test]
fn missing_binary_is_io_and_outside_roots_are_refused() {
    let (_, home, src) = fixture("missing-bin", &["flat3d-run"]);
    let e = err(
        install::execute(&plan(&home, &src), &mut FakeRunner::new()),
        "io",
    );
    assert!(e
        .message
        .contains("; fix: run flat3d-inject install from the release folder"));

    let (_, home, src) = fixture("bad-dir", &[]);
    let mut p = plan(&home, &src);
    p.dirs.push(format!("{}/.config/flat3d", home.display()));
    err(install::execute(&p, &mut FakeRunner::new()), "refused");
}

#[test]
fn uninstall_keeps_config_and_state() {
    let (_, home, src) = fixture("preserve", &[]);
    let p = plan(&home, &src);
    install::execute(&p, &mut FakeRunner::new()).unwrap();
    let config = home.join(".config/flat3d/settings");
    let state = home.join(".local/state/flat3d/x");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::create_dir_all(state.parent().unwrap()).unwrap();
    fs::write(&config, "x").unwrap();
    fs::write(&state, "x").unwrap();
    let mut manifest = fs::read_to_string(&p.manifest).unwrap();
    manifest.push_str(&format!("{}\n{}\n", config.display(), state.display()));
    fs::write(&p.manifest, manifest).unwrap();
    let report = install::execute_uninstall(
        &install::uninstall_plan(home.to_str().unwrap()),
        &mut FakeRunner::new(),
    )
    .unwrap();
    assert!(config.exists() && state.exists());
    assert!(report
        .summary
        .contains(&format!("refused {}", config.display())));
}
