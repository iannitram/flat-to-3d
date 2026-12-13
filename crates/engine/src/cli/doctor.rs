//! Parser and handler for `flat3d-inject doctor`: read-only host readiness checks with runnable
//! remediation commands.
//!
//! # Architectural Role & Exit-Code Semantics
//! Both CLI operators and Desktop Mode's **Setup** screen rely on `doctor` to verify that the
//! SteamOS host has every prerequisite in place before launching a game in Full-SBS 3D:
//! 1. `"wrapper"`: `~/.local/bin/flat3d-run` exists as a regular file with executable mode bits
//!    (`0o111`), fixable via `flat3d-inject install`.
//! 2. `"steam"`: `~/.local/share/Steam/steamapps/libraryfolders.vdf` exists (Steam has run at least
//!    once), fixable via launching `steam`.
//! 3. `"pins"`: every external artifact in [`fetch::PINS`] (`packaging/pins`) has a locked SHA-256
//!    digest rather than [`fetch::TBD`], fixable via `packaging/pin.sh <key>`.
//! 4. `"injector"`: cross-built Windows helper `~/.local/share/flat3d/bin/flat3d-uevr-inject.exe`
//!    is present, fixable via `tools/build-win.sh --install`.
//! 5. `"glasses"` & `"glasses-<problem_id>"`: probes `/sys/class/drm` connectors against
//!    `displays/*.display`. All three connection states (`NotConnected`, `Normal`, `ThreeD`) and
//!    any matched display profile's `known-problem` advisories carry `ok: true` (informational,
//!    never a failure); only a syntactically malformed `.display` file produces `ok: false`.
//! 6. `"system"` & `"system-<problem_id>"`: matches `/etc/os-release` and GPU identity against
//!    `systems/*.system`. Matched profiles and their `known-problem` entries carry `ok: true`;
//!    only a syntactically broken `.system` file produces `ok: false`.
//!
//! When any check has `ok: false`, `DoctorReport.ok` becomes `false` and [`super::ok_exit`] causes
//! `flat3d-inject doctor` (including `--json`) to exit with status `1` so shell scripts and CI
//! gates can fail fast while still parsing the full JSON report.

use super::{AnyCommand, Ctx, DoctorCommand};
use crate::{
    api::{ApiError, DoctorCheck, DoctorReport},
    exec::CommandRunner,
    glasses,
    injectors::fetch::{self, Pin},
    paths::EnginePaths,
    steam::DEFAULT_STEAM_ROOT,
    systems,
};
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Usage diagnostic emitted when `doctor` receives trailing positional or flag arguments.
const DOCTOR_USAGE: &str = "usage: flat3d-inject doctor";

/// Row parser for `flat3d-inject doctor` in [`super::COMMANDS`].
pub fn parse(args: &[String]) -> Option<Result<AnyCommand, String>> {
    match args.first().map(String::as_str) {
        Some("doctor") if args.len() == 1 => Some(Ok(AnyCommand::Doctor(DoctorCommand::Run))),
        Some("doctor") => Some(Err(DOCTOR_USAGE.to_string())),
        _ => None,
    }
}

/// Row execution handler for `flat3d-inject doctor` in [`super::COMMANDS`].
pub fn run_command(cmd: &AnyCommand, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let AnyCommand::Doctor(doc) = cmd else {
        return Err(ApiError::new("usage", DOCTOR_USAGE));
    };
    run(doc, ctx)
}

/// Executes the `doctor` subcommand against `ctx.paths`, `ctx.runner`, and the compiled
/// [`fetch::PINS`] manifest, serializing the resulting [`DoctorReport`] to a `serde_json::Value`.
pub fn run(_cmd: &DoctorCommand, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let pins = fetch::parse_pins(fetch::PINS);
    let report = doctor(ctx.paths, ctx.runner, &pins);
    serde_json::to_value(report).map_err(|e| ApiError::new("io", &e.to_string()))
}

/// Constructs a [`DoctorCheck`], automatically clearing `fix` to `""` whenever `ok` is `true` so
/// passing checks never display stale remediation commands in UI cards or JSON output.
fn check(name: &str, ok: bool, detail: String, fix: &str) -> DoctorCheck {
    DoctorCheck {
        name: name.into(),
        ok,
        detail,
        fix: if ok { String::new() } else { fix.into() },
    }
}

/// Returns `true` iff `path` exists, is a regular file (following symlinks), and has at least one
/// Unix execute permission bit (`0o111`) set.
fn is_executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// Evaluates all six host readiness categories in deterministic order and aggregates them into a
/// [`DoctorReport`] without mutating any files on disk.
fn doctor(
    p: &EnginePaths,
    r: &mut dyn CommandRunner,
    pins: &BTreeMap<String, Pin>,
) -> DoctorReport {
    let mut checks = Vec::new();

    // 1. The launch wrapper.
    let wrapper = p.wrapper_bin();
    checks.push(check(
        "wrapper",
        is_executable(&wrapper),
        wrapper.display().to_string(),
        "flat3d-inject install",
    ));

    // 2. Steam has written its library list.
    let vdf = p
        .home
        .join(DEFAULT_STEAM_ROOT)
        .join("steamapps/libraryfolders.vdf");
    checks.push(check(
        "steam",
        vdf.is_file(),
        vdf.display().to_string(),
        "steam",
    ));

    // 3. No pin still waits for its checksum.
    let unpinned: Vec<&str> = pins
        .iter()
        .filter(|(_, pin)| pin.sha256 == fetch::TBD)
        .map(|(key, _)| key.as_str())
        .collect();
    checks.push(match unpinned.first() {
        None => check("pins", true, format!("{} pins", pins.len()), ""),
        Some(first) => check(
            "pins",
            false,
            unpinned.join(", "),
            &format!("packaging/pin.sh {first}"),
        ),
    });

    // 4. The Windows UEVR injector executable.
    let injector = p.data.join("bin/flat3d-uevr-inject.exe");
    checks.push(check(
        "injector",
        injector.exists(),
        injector.display().to_string(),
        "tools/build-win.sh --install",
    ));

    // 5. Stereoscopic glasses state and matched display profile advisories.
    match glasses::detect_in_paths(p) {
        Ok(report) => {
            checks.push(check("glasses", true, report.detail, ""));
            if let Some(profile) = &report.profile {
                for problem in &profile.problems {
                    let status = if problem.is_open() {
                        "open"
                    } else {
                        "worked around"
                    };
                    checks.push(check(
                        &format!("glasses-{}", problem.id),
                        true,
                        format!(
                            "{status}: {}; workaround: {}",
                            problem.summary, problem.workaround
                        ),
                        "",
                    ));
                }
            }
        }
        Err(error) => checks.push(check(
            "glasses",
            false,
            error.to_string(),
            "fix the display file named in the message",
        )),
    }

    // 6. The shipped system profile and its known problems.
    let facts = systems::detect(&p.os_release, r);
    match systems::find_system(&p.system_dirs, &facts) {
        Ok(Some(profile)) => {
            checks.push(check("system", true, profile.name.clone(), ""));
            for problem in &profile.problems {
                let status = if problem.is_open() {
                    "open"
                } else {
                    "worked around"
                };
                checks.push(check(
                    &format!("system-{}", problem.id),
                    true,
                    format!(
                        "{status}: {}; workaround: {}",
                        problem.summary, problem.workaround
                    ),
                    "",
                ));
            }
        }
        Ok(None) => checks.push(check("system", true, "unknown system".into(), "")),
        Err(error) => checks.push(check(
            "system",
            false,
            error.to_string(),
            "fix the system file named in the message",
        )),
    }

    DoctorReport {
        ok: checks.iter().all(|c| c.ok),
        checks,
    }
}
