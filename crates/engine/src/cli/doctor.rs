//! Parser, direct library entry points, and handler for `flat3d-inject doctor`: read-only host
//! readiness checks with runnable remediation commands (`#315`, `SPEC.md` M24).
//!
//! # Architectural Role & Ordered Check Pipeline
//! Both terminal operators (`flat3d-inject doctor [--json]`), Game Mode (`decky/`), and Desktop
//! Mode's **Setup** screen ([`doctor_report`], linked directly in-process by `crates/app`) rely on
//! this module to verify that a Linux / SteamOS host has every prerequisite ready for Full-SBS 3D
//! launches without mutating any files on disk:
//! 1. `"glasses"` & `"glasses-<problem_id>"`: probes `/sys/class/drm` connectors against loaded
//!    `.display` profiles ([`glasses::detect`]). All three connection states (`NotConnected`,
//!    `Normal`, `ThreeD`) and any matched display profile's `known-problem` advisories carry
//!    `ok: true` (informational status, never a host-configuration failure).
//! 2. `"displays"`: validates every `.display` file across [`EnginePaths::display_dirs`]
//!    ([`glasses::load_all_displays`]). Reports `ok: false` with `"flat3d-inject install"` when no
//!    display profiles are installed or layered via `$FLAT3D_SRC_DIR`, and reports `ok: false` with
//!    `"fix the display file named in the message"` when any `.display` file is malformed.
//! 3. `"wrapper"`: verifies `~/.local/bin/flat3d-run` exists as a regular file with at least one
//!    Unix execute bit (`0o111`), fixable via `"flat3d-inject install"`.
//! 4. `"steam"`: verifies `~/.local/share/Steam/steamapps/libraryfolders.vdf` exists (Steam has
//!    initialized its library layout at least once), fixable via `"steam"`.
//! 5. `"pins"`: loads and validates `.recipe` files across existing directories in
//!    [`EnginePaths::recipe_dirs`] (`$FLAT3D_SRC_DIR/recipes` shadowing `<data>/recipes` by
//!    [`recipes::StoreKey`]), collects every `packaging/pins` key required by active `works-now`
//!    routes via [`injectors::RouteHandler::pins_to_fetch`], and verifies each required pin passes
//!    [`fetch::pin_in`]. Phase-gated `TBD-at-pin` or `fetch: manual` rows in `packaging/pins` that
//!    no `works-now` recipe uses do not turn a healthy SteamOS installation red, whereas any
//!    unpinned key required by an active `works-now` recipe reports `ok: false` with
//!    `"packaging/pin.sh <first>"` (and any malformed `.recipe` file reports `ok: false` with a
//!    `fix` naming that recipe file).
//! 6. `"injector"`: checks `<data>/bin/flat3d-uevr-inject.exe`. Reports `ok: true` when the helper
//!    `.exe` is present or when no active `works-now` recipe uses `route: uevr`
//!    (`"not needed (no works-now uevr recipe)"`), and reports `ok: false` with
//!    `"tools/build-win.sh --install"` as soon as a `works-now` UEVR recipe is active without the
//!    cross-compiled Windows injector.
//! 7. `"system"` & `"system-<problem_id>"`: matches `/etc/os-release` and GPU probes (`lspci`,
//!    `glxinfo`, `vulkaninfo`) against `systems/*.system`. Matched profiles and their
//!    `known-problem` advisories carry `ok: true`; only a syntactically broken `.system` file
//!    produces `ok: false`.
//!
//! # Exit-Code Semantics
//! `DoctorReport.ok` is the logical AND of all `checks`. When `DoctorReport.ok` is `false`,
//! [`super::ok_exit`] causes `flat3d-inject doctor` (including `--json`) to exit with POSIX status
//! `1` while still printing the complete `Response::success("doctor", report)` JSON envelope on
//! `stdout`.

use super::{AnyCommand, Ctx, DoctorCommand};
use crate::{
    api::{ApiError, DoctorCheck, DoctorReport},
    exec::CommandRunner,
    glasses,
    injectors::{
        self,
        fetch::{self, Pin},
    },
    paths::EnginePaths,
    recipes::{self, Recipe, RecipeError, RouteSettings},
    steam::DEFAULT_STEAM_ROOT,
    systems,
};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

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
    let report = doctor_report(ctx.paths, ctx.runner);
    serde_json::to_value(report).map_err(|e| ApiError::new("io", &e.to_string()))
}

/// Runs all read-only host readiness checks against `p`, `r`, and the compiled-in [`fetch::PINS`]
/// manifest, returning a typed [`DoctorReport`] directly in Rust for Desktop Mode (`crates/app`).
pub fn doctor_report(p: &EnginePaths, r: &mut dyn CommandRunner) -> DoctorReport {
    let pins = fetch::parse_pins(fetch::PINS);
    doctor_report_in(p, r, &pins)
}

/// Like [`doctor_report`], but validates active route pin dependencies against a caller-supplied
/// `pins` table so tests can exercise custom pin configurations hermetically.
pub fn doctor_report_in(
    p: &EnginePaths,
    r: &mut dyn CommandRunner,
    pins: &BTreeMap<String, Pin>,
) -> DoctorReport {
    let mut checks = Vec::new();
    let reader = glasses::SysfsDrmReader::new(&p.drm_dir);

    // 1. Live DRM glasses connection/mode status (+ matched display advisories) and
    // 2. Display profile validity across `p.display_dirs`.
    match glasses::load_all_displays(&p.display_dirs) {
        Ok(profiles) => {
            let report = glasses::detect(&reader, &profiles);
            checks.push(check("glasses", true, report.detail, ""));
            if let Some(profile) = &report.profile {
                for problem in &profile.problems {
                    checks.push(advisory_check(
                        &format!("glasses-{}", problem.id),
                        problem.is_open(),
                        &problem.summary,
                        &problem.workaround,
                    ));
                }
            }
            if profiles.is_empty() {
                checks.push(check(
                    "displays",
                    false,
                    format!(
                        "no .display profiles in {}",
                        p.data.join("displays").display()
                    ),
                    "flat3d-inject install",
                ));
            } else {
                let names: Vec<&str> = profiles.iter().map(|d| d.name.as_str()).collect();
                let noun = if profiles.len() == 1 {
                    "display profile"
                } else {
                    "display profiles"
                };
                checks.push(check(
                    "displays",
                    true,
                    format!("{} {noun} ({})", profiles.len(), names.join(", ")),
                    "",
                ));
            }
        }
        Err(error) => {
            let fallback = glasses::detect(&reader, &[]);
            checks.push(check("glasses", true, fallback.detail, ""));
            checks.push(check(
                "displays",
                false,
                error.to_string(),
                "fix the display file named in the message",
            ));
        }
    }

    // 3. The Steam launch wrapper executable.
    let wrapper = p.wrapper_bin();
    checks.push(check(
        "wrapper",
        is_executable(&wrapper),
        wrapper.display().to_string(),
        "flat3d-inject install",
    ));

    // 4. Steam has initialized its library directory manifest.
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

    // 5. Active `works-now` recipe validation and required route pins.
    let active_recipes = load_active_recipes(&p.recipe_dirs);
    match &active_recipes {
        Ok(active) => {
            let mut required_pins = BTreeSet::new();
            for (recipe, settings) in active {
                if let Some(handler) = recipe.route_id.as_deref().and_then(injectors::find_route) {
                    for key in handler.pins_to_fetch(settings) {
                        required_pins.insert(key);
                    }
                }
            }
            let unpinned: Vec<&str> = required_pins
                .iter()
                .filter(|key| fetch::pin_in(pins, key).is_err())
                .map(String::as_str)
                .collect();
            match unpinned.first() {
                None => {
                    let detail = match required_pins.len() {
                        0 => "0 active route pins".to_string(),
                        1 => "1 active route pin verified".to_string(),
                        n => format!("{n} active route pins verified"),
                    };
                    checks.push(check("pins", true, detail, ""));
                }
                Some(first) => checks.push(check(
                    "pins",
                    false,
                    unpinned.join(", "),
                    &format!("packaging/pin.sh {first}"),
                )),
            }
        }
        Err((bad_path, detail)) => {
            checks.push(check(
                "pins",
                false,
                detail.clone(),
                &format!("fix {}", bad_path.display()),
            ));
        }
    }

    // 6. The cross-compiled Windows UEVR injector executable (required only when a `works-now`
    //    recipe uses `route: uevr`).
    let injector = p.data.join("bin/flat3d-uevr-inject.exe");
    let needs_uevr_injector = active_recipes.as_ref().is_ok_and(|active| {
        active
            .iter()
            .any(|(recipe, _)| recipe.route_id.as_deref() == Some("uevr"))
    });
    if injector.is_file() {
        checks.push(check("injector", true, injector.display().to_string(), ""));
    } else if needs_uevr_injector {
        checks.push(check(
            "injector",
            false,
            injector.display().to_string(),
            "tools/build-win.sh --install",
        ));
    } else {
        checks.push(check(
            "injector",
            true,
            "not needed (no works-now uevr recipe)".into(),
            "",
        ));
    }

    // 7. The matched system profile and its informational known-problem advisories.
    let facts = systems::detect(&p.os_release, r);
    match systems::find_system(&p.system_dirs, &facts) {
        Ok(Some(profile)) => {
            checks.push(check("system", true, profile.name.clone(), ""));
            for problem in &profile.problems {
                checks.push(advisory_check(
                    &format!("system-{}", problem.id),
                    problem.is_open(),
                    &problem.summary,
                    &problem.workaround,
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

/// Formats an informational (`ok: true`) `glasses-<id>` or `system-<id>` `known-problem` row.
fn advisory_check(name: &str, is_open: bool, summary: &str, workaround: &str) -> DoctorCheck {
    let status = if is_open { "open" } else { "worked around" };
    check(
        name,
        true,
        format!("{status}: {summary}; workaround: {workaround}"),
        "",
    )
}

/// Returns `true` iff `path` exists, is a regular file (following symlinks), and has at least one
/// Unix execute permission bit (`0o111`) set.
fn is_executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// Resolves the specific offending file path inside `dir` from a [`RecipeError`] so failing
/// `doctor` checks emit a concrete remediation path naming the broken `.recipe` file.
fn recipe_error_path(dir: &Path, error: &RecipeError) -> PathBuf {
    match error {
        RecipeError::InFile { file, .. } | RecipeError::BadFileName(file) => dir.join(file),
        RecipeError::DuplicateAppid { second, .. }
        | RecipeError::DuplicateStoreKey { second, .. } => dir.join(second),
        RecipeError::Io { path, .. } => PathBuf::from(path),
        _ => dir.to_path_buf(),
    }
}

/// Loads and validates every `.recipe` file across existing directories in `recipe_dirs`
/// (`$FLAT3D_SRC_DIR/recipes` shadowing `<data>/recipes` by [`recipes::StoreKey`]), returning all
/// active `works-now` `(Recipe, RouteSettings)` pairs or `(offending_path, diagnostic)` on the
/// first malformed recipe.
fn load_active_recipes(
    recipe_dirs: &[PathBuf],
) -> Result<Vec<(Recipe, RouteSettings)>, (PathBuf, String)> {
    let mut seen = BTreeSet::new();
    let mut active = Vec::new();
    for dir in recipe_dirs {
        if !dir.exists() {
            continue;
        }
        let keyed = recipes::load_recipes_keyed(dir).map_err(|error| {
            let path = recipe_error_path(dir, &error);
            (path, error.to_string())
        })?;
        for (store_key, recipe) in keyed {
            let (path, text) = recipes::find_recipe(std::slice::from_ref(dir), &store_key)
                .map_err(|msg| (dir.clone(), msg))?
                .ok_or_else(|| {
                    (
                        dir.clone(),
                        format!("{}: recipe disappeared during scan", store_key),
                    )
                })?;
            let settings = recipes::route_settings(&text);
            if let Err(msg) = recipes::check_route_settings(recipe.route_id.as_deref(), &settings) {
                let file = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                return Err((path, format!("{file}: {msg}")));
            }
            if !seen.insert(store_key) {
                continue;
            }
            if recipe.status == "works-now" {
                if let Err(msg) = injectors::check_injectable(&recipe) {
                    let file = path.file_name().map_or_else(
                        || path.display().to_string(),
                        |n| n.to_string_lossy().into_owned(),
                    );
                    return Err((path, format!("{file}: {msg}")));
                }
                active.push((recipe, settings));
            }
        }
    }
    Ok(active)
}
