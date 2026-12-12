use flat3d_inject::face::logs;
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::runs::{RunMode, RunRecord};
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

fn paths(test: &str) -> EnginePaths {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("face_logs")
        .join(test);
    let _ = fs::remove_dir_all(&root);
    EnginePaths {
        home: root.join("home"),
        uid: 0,
        state_dir: root.join("runtime"),
        config: root.join("config"),
        data: root.join("data"),
        cache_dir: root.join("cache"),
        log_dir: root.join("logs"),
        bin: root.join("bin"),
        recipe_dirs: vec![],
        display_dirs: vec![],
        system_dirs: vec![],
        drm_dir: root.join("drm"),
        os_release: PathBuf::from("/etc/os-release"),
    }
}

fn write_log(path: PathBuf, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn write_record(p: &EnginePaths, appid: u32, pid: u32, mode: RunMode, ts: u64) {
    let path = PathBuf::from(flat3d_inject::state::run_record_path(
        &p.state_dir.to_string_lossy(),
        pid,
    ));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let record = RunRecord { appid, pid, mode };
    let mut file = File::create(&path).unwrap();
    file.write_all(record.to_text().as_bytes()).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(ts))
        .unwrap();
}

#[test]
fn merges_run_log_and_records_newest_first() {
    let p = paths("merges_sources");
    write_log(p.run_log(), "100 appid=1 pid=2 a\n300 appid=1 pid=2 c\n");
    write_record(&p, 1, 2, RunMode::ThreeD, 250);
    assert_eq!(
        logs::read_logs(&p, 500),
        [
            "300 run: appid=1 pid=2 c",
            "250 record: appid=1 pid=2 mode=3d",
            "100 run: appid=1 pid=2 a"
        ]
    );
}

#[test]
fn max_truncates_and_blanks_drop() {
    let p = paths("max_truncates_and_blanks_drop");
    write_log(p.run_log(), "1 a\n\n\r\n2 b\n3 c\n");
    assert_eq!(logs::read_logs(&p, 2), ["3 run: c", "2 run: b"]);
}

#[test]
fn missing_dirs_give_empty() {
    assert!(logs::read_logs(&paths("missing_dirs_give_empty"), 500).is_empty());
}

#[test]
fn log_lines_newest_first() {
    let text = "a\r\n\n b\n";
    assert_eq!(logs::log_lines(text, 500), [" b", "a"]);
}

#[test]
fn is_error_line_words() {
    for line in [
        "Command failed: exit 1",
        "Could not run command",
        "exec: No such file",
    ] {
        assert!(logs::is_error_line(line));
    }
    assert!(!logs::is_error_line("100 run: ready"));
}
