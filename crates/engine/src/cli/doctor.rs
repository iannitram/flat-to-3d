//! `flat3d-inject doctor`: read-only readiness checks, each with a runnable fix.

use super::{Ctx, DoctorCommand};
use crate::{
    api::{ApiError, DoctorCheck, DoctorReport},
    exec::CommandRunner,
    injectors::fetch::{self, Pin},
    paths::EnginePaths,
    steam::DEFAULT_STEAM_ROOT,
    systems,
};
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

pub fn run(_cmd: &DoctorCommand, ctx: &mut Ctx<'_>) -> Result<serde_json::Value, ApiError> {
    let pins = fetch::parse_pins(fetch::PINS);
    let report = doctor(ctx.paths, ctx.runner, &pins);
    serde_json::to_value(report).map_err(|e| ApiError::new("io", &e.to_string()))
}

fn check(name: &str, ok: bool, detail: String, fix: &str) -> DoctorCheck {
    DoctorCheck {
        name: name.into(),
        ok,
        detail,
        fix: if ok { String::new() } else { fix.into() },
    }
}

fn is_executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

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

    // 5. The shipped system profile and its known problems.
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
