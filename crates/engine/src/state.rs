//! Runtime state directory paths for active game run records.

/// The runtime state directory under `XDG_RUNTIME_DIR`, falling back to `/tmp/flat3d-<uid>`.
pub fn state_dir(runtime_dir: Option<&str>, uid: u32) -> String {
    let dir = runtime_dir
        .map(|d| d.strip_suffix('/').unwrap_or(d))
        .filter(|d| !d.is_empty());
    match dir {
        Some(d) => format!("{}/flat3d", d),
        None => format!("/tmp/flat3d-{}", uid),
    }
}

/// The directory of per-run records.
pub fn runs_dir(dir: &str) -> String {
    format!("{}/runs", dir)
}

/// One run's record, `runs/run-<pid>.txt`.
pub fn run_record_path(dir: &str, pid: u32) -> String {
    format!("{}/runs/run-{}.txt", dir, pid)
}
