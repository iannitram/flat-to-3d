//! Steam `%command%` launch wrapper binary (`flat3d-run`).
//!
//! # Architectural Role
//! Steam invokes a configured game launch option of the form `flat3d-run %command%`, passing the
//! Proton/reaper executable and all game arguments as `argv[1..]`, along with Steam's per-app
//! launch environment (`SteamAppId`, `SteamGameId`, `STEAM_COMPAT_DATA_PATH`, `WINEDLLOVERRIDES`,
//! etc.).
//!
//! This binary is the thin OS-facing shell around [`flat3d_inject::wrapper`]:
//! 1. **Lossless Argument Preservation**: Raw `OsString` arguments from `std::env::args_os()` are
//!    retained verbatim for the final OS `exec` / `spawn` call so non-UTF-8 filesystem bytes are
//!    never corrupted, while lossy UTF-8 copies are handed to [`run_with`] for diagnostics and
//!    logging.
//! 2. **Never-Break-Flat-Launch Guarantee**: If [`EnginePaths::from_env`] cannot resolve user
//!    directories (for example, when `HOME` is unset or empty), `flat3d-run` logs a one-line
//!    warning to `stderr` and immediately executes the original game command with an empty
//!    [`ExecSpec`] delta so the game still starts normally in 2D flat mode.
//! 3. **Desktop Mode Auto-3D & Conditional 2D Restore (`#553`, ruling 80)**: When Xreal glasses are
//!    connected in Normal 2D mode outside `gamescope` and the target game's 3D switch + recipe
//!    would engage a stereo route, `flat3d-run` switches the glasses to Full-SBS 3D (`3840x1080`)
//!    over USB (`169.254.2.1:52999`), waits for DRM + compositor settle, spawns and waits on the
//!    game child (forwarding termination signals), and restores Normal 2D on exit **only** because
//!    `flat3d-run` itself auto-switched `2D -> 3D` at launch (and no other live `3d` run exists).
//!    When no auto-switch took place, `flat3d-run` uses zero-overhead in-place `execvp`.

use flat3d_inject::api::GlassesState;
use flat3d_inject::exec::{CommandRunner, SystemRunner};
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::runs::RunMode;
use flat3d_inject::sys;
use flat3d_inject::wrapper::{
    note_run, other_live_3d_run_exists, remove_run_record, run_with, would_engage_3d_if_switched,
    ExecSpec,
};
use flat3d_inject::xreal_host::{
    apply_display_mode_for_paths, switch_and_wait_drm_for_paths, XrealDisplayMode,
    FAST_RESTORE_CONTROL_TIMEOUT,
};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::process::Command;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

#[cfg(unix)]
static LAST_SIGNAL: AtomicI32 = AtomicI32::new(0);

#[cfg(unix)]
extern "C" fn record_signal(sig: i32) {
    LAST_SIGNAL.store(sig, Ordering::SeqCst);
}

#[cfg(unix)]
fn install_signal_forwarders() {
    #[repr(C)]
    struct SigSet {
        bits: [usize; 16],
    }

    #[repr(C)]
    struct SigAction {
        sa_handler: usize,
        sa_flags: usize,
        sa_restorer: usize,
        sa_mask: SigSet,
    }

    const SIGHUP: i32 = 1;
    const SIGINT: i32 = 2;
    const SIGQUIT: i32 = 3;
    const SIGTERM: i32 = 15;
    const SA_RESTART: usize = 0x1000_0000;

    extern "C" {
        fn sigemptyset(set: *mut SigSet) -> i32;
        fn sigaction(sig: i32, act: *const SigAction, oldact: *mut SigAction) -> i32;
    }

    unsafe {
        let mut mask = SigSet { bits: [0; 16] };
        let _ = sigemptyset(&mut mask as *mut SigSet);
        let act = SigAction {
            sa_handler: record_signal as *const () as usize,
            sa_flags: SA_RESTART,
            sa_restorer: 0,
            sa_mask: mask,
        };
        for sig in [SIGHUP, SIGINT, SIGQUIT, SIGTERM] {
            let _ = sigaction(sig, &act as *const SigAction, std::ptr::null_mut());
        }
    }
}

#[cfg(unix)]
fn forward_signal_if_pending(child_pid: u32) {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    let sig = LAST_SIGNAL.swap(0, Ordering::SeqCst);
    if sig > 0 && child_pid > 0 {
        unsafe {
            let _ = kill(child_pid as i32, sig);
        }
    }
}

fn build_command(argv: &[OsString], spec: &ExecSpec) -> io::Result<Command> {
    let Some((program, rest)) = argv.split_first() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "no game command",
        ));
    };
    let mut command = Command::new(program);
    command.args(rest).envs(spec.env.iter().cloned());
    for key in &spec.unset {
        command.env_remove(key);
    }
    Ok(command)
}

/// Replaces the current process image via `execvp` (zero wrapper overhead when no exit restore is
/// required).
fn exec(argv: &[OsString], spec: &ExecSpec) -> io::Result<i32> {
    let mut command = build_command(argv, spec)?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec())
    }
    #[cfg(not(unix))]
    {
        command.status().map(|status| status.code().unwrap_or(1))
    }
}

/// Spawns `argv` as a child process and waits for completion while forwarding POSIX termination
/// signals so `flat3d-run` can restore Normal 2D mode on exit.
fn spawn_and_wait(argv: &[OsString], spec: &ExecSpec) -> io::Result<i32> {
    let mut command = build_command(argv, spec)?;
    #[cfg(unix)]
    install_signal_forwarders();
    let mut child = command.spawn()?;
    #[cfg(unix)]
    let child_pid = child.id();
    loop {
        #[cfg(unix)]
        forward_signal_if_pending(child_pid);
        if let Some(status) = child.try_wait()? {
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                if let Some(code) = status.code() {
                    return Ok(code);
                }
                if let Some(sig) = status.signal() {
                    return Ok(128 + sig);
                }
            }
            return Ok(status.code().unwrap_or(1));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn desktop_auto_glasses_allowed(env: &BTreeMap<String, String>) -> bool {
    if env
        .get("GAMESCOPE_WAYLAND_DISPLAY")
        .is_some_and(|v| !v.trim().is_empty())
    {
        return false;
    }
    env.get("FLAT3D_AUTO_GLASSES_MODE").map(String::as_str) != Some("0")
}

/// Waits for KDE KWin / Xwayland in Desktop Mode to expose the `3840x1080` mode after DRM sysfs
/// flips to Full-SBS 3D so games querying desktop/monitor bounds at startup see `3840x1080`.
fn wait_desktop_compositor_3d(runner: &mut dyn CommandRunner) {
    let deadline = Instant::now() + Duration::from_millis(2500);
    let probe_cmd = vec!["kscreen-doctor".to_string(), "-o".to_string()];
    let first = runner.run(&probe_cmd);
    if !first.success {
        std::thread::sleep(Duration::from_millis(650));
        return;
    }
    if first.stdout.contains("3840x1080") {
        std::thread::sleep(Duration::from_millis(200));
        return;
    }
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(250));
        let out = runner.run(&probe_cmd);
        if !out.success {
            break;
        }
        if out.stdout.contains("3840x1080") {
            std::thread::sleep(Duration::from_millis(200));
            return;
        }
    }
}

fn pid_alive(pid: u32) -> bool {
    pid > 0 && std::path::Path::new(&format!("/proc/{pid}")).exists()
}

fn maybe_auto_switch_glasses_to_3d(
    env: &BTreeMap<String, String>,
    paths: &EnginePaths,
    runner: &mut dyn CommandRunner,
) -> bool {
    if !desktop_auto_glasses_allowed(env) {
        return false;
    }
    let Ok(report) = flat3d_inject::glasses::detect_in_paths(paths) else {
        return false;
    };
    if report.state != GlassesState::Normal {
        return false;
    }
    if !would_engage_3d_if_switched(env, paths) {
        return false;
    }
    match switch_and_wait_drm_for_paths(paths, XrealDisplayMode::Stereo3d, Duration::from_secs(6)) {
        Ok(after) if after.glasses == GlassesState::ThreeD.as_str() => {
            wait_desktop_compositor_3d(runner);
            true
        }
        Ok(_) => false,
        Err(err) => {
            eprintln!("flat3d-run: auto-3d switch skipped: {}", err.message);
            false
        }
    }
}

fn maybe_restore_glasses_to_2d(paths: &EnginePaths, my_pid: u32) {
    if other_live_3d_run_exists(paths, my_pid, &pid_alive) {
        return;
    }
    let Ok(report) = flat3d_inject::glasses::detect_in_paths(paths) else {
        return;
    };
    if report.state != GlassesState::ThreeD {
        return;
    }
    let _ = apply_display_mode_for_paths(
        paths,
        XrealDisplayMode::Normal2d,
        FAST_RESTORE_CONTROL_TIMEOUT,
    );
}

fn main() {
    let argv: Vec<OsString> = std::env::args_os().skip(1).collect();
    let env: BTreeMap<_, _> = std::env::vars_os()
        .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    let result = match EnginePaths::from_env(&env, sys::current_uid()) {
        Ok(paths) => {
            let my_pid = std::process::id();
            let mut runner = SystemRunner;
            let auto_switched_to_3d = maybe_auto_switch_glasses_to_3d(&env, &paths, &mut runner);
            let now = sys::unix_now();
            let lossy: Vec<String> = argv
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            let (launch, result) =
                run_with(&lossy, &env, &paths, my_pid, now, &mut runner, |planned| {
                    if auto_switched_to_3d {
                        note_run(&paths, planned, now, "glasses-auto-3d", "on");
                        spawn_and_wait(&argv, &planned.command)
                    } else {
                        exec(&argv, &planned.command)
                    }
                });
            if auto_switched_to_3d {
                remove_run_record(&paths, my_pid);
                if launch.record.mode == RunMode::ThreeD || result.is_err() {
                    maybe_restore_glasses_to_2d(&paths, my_pid);
                }
            }
            result
        }
        Err(error) => {
            eprintln!("flat3d-run: paths: {}: {}", error.code, error.message);
            let flat = ExecSpec {
                argv: Vec::new(),
                env: Vec::new(),
                unset: Vec::new(),
            };
            exec(&argv, &flat)
        }
    };
    match result {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("flat3d-run: {error}");
            std::process::exit(1);
        }
    }
}
