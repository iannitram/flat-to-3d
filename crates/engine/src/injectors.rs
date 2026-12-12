//! Stereo route selection, pin fetching orchestration, `.env` caching, and transactional staging.
//!
//! # Architectural Role
//! `injectors` is the central router connecting declarative per-game recipes (`recipes/*.recipe`)
//! to concrete engine injection backends (`uevr`, `geo11`, `aw2`, `port`) and reversible disk
//! journals (`undo` and `epic_user_settings`). Both CLI setup (`flat3d-inject inject <appid>`) and
//! launch-time preparation (`flat3d-run` via [`crate::wrapper`]) funnel through [`ensure_applied`].
//!
//! # Step-by-Step Lifecycle ([`ensure_applied_in`])
//! 1. **Epic Games Fast-Path**: When `game.appid == 0` and `game.name` starts with `"epic:"`,
//!    dispatches to [`ensure_applied_epic`], which validates `app_name` and `exe`, computes the 3D
//!    environment, and splices a guarded per-exe block into `$HOME/.config/epic-proton/user_settings.py`.
//! 2. **Idempotent Reuse Check ([`reuse`])**: For Steam titles, checks whether `<data_dir>/undo/<appid>.txt`
//!    exists, belongs to `appid`, still has every file in `record.created` present on disk (catching
//!    Steam "Verify Integrity of Game Files" or prefix resets), and matches `<data_dir>/env/<appid>.env`
//!    on both [`Route`] and [`RouteSettings`]. When all four hold, returns the cached [`RouteEnv`]
//!    immediately with zero disk writes or network traffic.
//! 3. **Stale Setup Rollback**: If an undo record already exists (meaning the recipe's route or
//!    settings changed, or a staged file went missing), calls [`undo::undo_game`] to restore clean
//!    flat files and deletes the stale `.env` cache before re-applying.
//! 4. **Route Resolution & Pin Pre-Fetching**: Maps `recipe.route` via [`route_of`], determines
//!    required pin keys (`["uevr", <uevr-profile>?]` or `["geo11", <geo11-fix>?]`), validates each
//!    pin in `packaging/pins`, and downloads/unpacks missing archives into `<cache_dir>/<key>/<version>`
//!    via [`fetch::fetch`].
//! 5. **Transactional Route Application**: Calls the per-engine backend ([`uevr::apply_with`] or
//!    [`geo11::apply_in`]) to stage files and build an in-memory [`UndoRecord`] + [`RouteEnv`].
//! 6. **Two-Phase Journal & Cache Commit**:
//!    - Atomically saves `<data_dir>/undo/<appid>.txt` via [`undo::save_record`]. If saving fails,
//!      immediately rolls back all staged game/prefix files via [`undo::put_back`].
//!    - Atomically writes `<data_dir>/env/<appid>.env` via [`crate::fsx::write_atomic`]. If writing
//!      fails, calls [`undo::put_back`] and deletes the undo record so disk state remains clean.
//!
//! # On-Disk `flat3d-env 1` Cache Format (`<data_dir>/env/<appid>.env`)
//! Tab-separated lines with values escaped via [`undo::escape`] (`\\`, `\n`, `\t`) so arbitrary
//! paths and shell fragments stay on single lines:
//! ```text
//! flat3d-env 1
//! route\tgeo11
//! setting\tgeo11-exe\tBinaries/Win64/Game.exe
//! setting\tgeo11-separation\t40
//! set\tWINEDLLOVERRIDES\td3d11,nvapi64=n,b
//! unset\tXR_RUNTIME_JSON
//! ```
//!
//! # Coded Error String Convention
//! Internal route functions return `Result<_, String>` formatted as `"<code>: <message>"` where
//! `<code>` is one of [`crate::api::ERROR_CODES`] (`refused`, `not-found`, `bad-recipe`, `io`,
//! `command-failed`, etc.), allowing [`string_api_error`] to promote string errors losslessly into
//! structured [`ApiError`] JSON responses for the CLI and Decky UI.

use crate::api::{self, ApiError};
use crate::exec::CommandRunner;
use crate::paths::EnginePaths;
use crate::recipes::{self, Recipe, RouteSettings};
use crate::steam::{self, Game};
use crate::undo::{self, UndoRecord};
use std::fs;

/// Alan Wake 2 (Northlight engine) `renderer.ini` JSON patcher and `version.dll` proxy staging.
pub mod aw2;
/// Pinned, SHA-256 and byte-size verified archive fetcher backed by `packaging/pins`.
pub mod fetch;
/// Geo-11 Direct3D 11 stereo wrapper (`d3d11.dll`, `d3dxdm.ini` Full-SBS, `d3dx.ini`, shader fixes).
pub mod geo11;
/// Placeholder seam for custom per-game native stereo ports (such as SM2VR and Decima).
pub mod port;
/// UEVR Unreal Engine 4/5 injector staging (`config.txt`, `PROTON_REMOTE_DEBUG_CMD`, `Z:\` DLL paths).
pub mod uevr;
/// UEVR community profile archive reader (Kaon layout rules) and `config.txt` key merger.
pub mod uevr_profile;

/// Launch-time environment delta returned by a stereo route for [`crate::wrapper::exec_spec_with`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RouteEnv {
    /// `(KEY, VALUE)` environment variables the route requires (e.g., `PROTON_REMOTE_DEBUG_CMD` for
    /// UEVR or `WINEDLLOVERRIDES` for Geo-11).
    pub env: Vec<(String, String)>,
    /// Inherited environment variable names that must be unset before starting Proton (e.g.,
    /// `XR_RUNTIME_JSON` so host OpenXR runtimes do not hijack UEVR's bundled `openxr_loader.dll`).
    pub unset: Vec<String>,
}

/// Make sure `game` is staged on disk for its recipe's stereo route using the embedded
/// [`fetch::PINS`] table, and return the [`RouteEnv`] needed to launch it in 3D.
///
/// Reuses an existing valid setup when neither the recipe route/settings nor the staged files have
/// changed; otherwise rolls back any prior setup, fetches missing pins, applies the route, and
/// persists both the undo record and `.env` cache atomically.
///
/// # Errors
/// Returns coded error strings (`refused: ...`, `not-found: ...`, `bad-recipe: ...`, `io: ...`,
/// `command-failed: ...`) when the recipe is not injectable, a required pin cannot be fetched, or
/// filesystem staging fails.
pub fn ensure_applied(
    game: &Game,
    recipe: &Recipe,
    settings: &RouteSettings,
    p: &EnginePaths,
    r: &mut dyn CommandRunner,
) -> Result<RouteEnv, String> {
    ensure_applied_in(
        game,
        recipe,
        settings,
        p,
        r,
        &fetch::parse_pins(fetch::PINS),
    )
}

/// Like [`ensure_applied`], but resolves downloadable pin metadata from the caller-supplied `pins`
/// table instead of the compiled-in `packaging/pins` text (enabling offline fixture tests).
///
/// Guarantees transactional disk state: if saving `<data_dir>/undo/<appid>.txt` or
/// `<data_dir>/env/<appid>.env` fails after route files were staged, [`undo::put_back`] immediately
/// reverts the game and prefix folders before returning the coded error string.
pub fn ensure_applied_in(
    game: &Game,
    recipe: &Recipe,
    settings: &RouteSettings,
    p: &EnginePaths,
    r: &mut dyn CommandRunner,
    pins: &std::collections::BTreeMap<String, fetch::Pin>,
) -> Result<RouteEnv, String> {
    if game.appid == 0 && game.name.starts_with("epic:") {
        return ensure_applied_epic(game, recipe, settings, p);
    }
    if let Some(env) = reuse(game.appid, recipe, settings, p) {
        return Ok(env);
    }
    let env_path = p.env_file(game.appid);
    if undo::record_path(&p.data, game.appid).exists() {
        undo::undo_game(&p.data, game.appid).map_err(api_error_string)?;
        match fs::remove_file(&env_path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("io: cannot remove {}: {e}", env_path.display())),
        }
    }

    let route = route_of(&recipe.route);
    let keys = match route {
        Route::Uevr => {
            let mut keys = vec!["uevr".to_string()];
            keys.extend(settings.get("uevr-profile").cloned());
            keys
        }
        Route::Geo11 => {
            let mut keys = vec!["geo11".to_string()];
            keys.extend(settings.get("geo11-fix").cloned());
            keys
        }
        Route::Port => return Err(PORT_NOT_BUILT.into()),
        Route::Aw2 => return Err(
            "not-built: AW2 route needs the Epic store seam through ensure_applied: #450 (WP-31)"
                .into(),
        ),
        Route::NoRoute => {
            let why = check_injectable(recipe)
                .err()
                .unwrap_or_else(|| format!("{} has no stereo route", recipe.name));
            return Err(format!("refused: {why}"));
        }
    };
    for key in keys {
        let pin = fetch::pin_in(pins, &key).map_err(fetch_error_string)?;
        fetch::fetch(&pin, p, r).map_err(fetch_error_string)?;
    }
    let (record, env) = match route {
        Route::Uevr => {
            let (applied, env) = uevr::apply_with(game, settings, p)?;
            (applied.record, env)
        }
        Route::Geo11 => {
            let (applied, env) =
                geo11::apply_in(&p.cache(), &game.install_dir, game.appid, settings, pins)?;
            (applied.record, env)
        }
        Route::Port | Route::Aw2 | Route::NoRoute => unreachable!("returned above"),
    };

    let rec_path = match undo::save_record(&p.data, &record) {
        Ok(path) => path,
        Err(e) => {
            undo::put_back(&record);
            return Err(api_error_string(e));
        }
    };
    let written = env_path
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| {
            crate::fsx::write_atomic(&env_path, env_file_text(route, settings, &env).as_bytes())
        });
    if let Err(e) = written {
        undo::put_back(&record);
        let _ = fs::remove_file(&rec_path);
        return Err(format!("io: cannot write {}: {e}", env_path.display()));
    }
    Ok(env)
}

/// Canonical roadmap stub diagnostic returned whenever `Route::Port` is requested before WP-27 lands.
const PORT_NOT_BUILT: &str = "not-built: port route: #27b (WP-27)";

/// Stage an Epic Games Store title (`game.appid == 0`, `game.name == "epic:<app_name>"`) by
/// validating its store key and target executable name, computing its 3D environment delta, and
/// splicing a marked per-executable hook block into `$HOME/.config/epic-proton/user_settings.py`.
fn ensure_applied_epic(
    game: &Game,
    recipe: &Recipe,
    settings: &RouteSettings,
    p: &EnginePaths,
) -> Result<RouteEnv, String> {
    let key: recipes::StoreKey = game
        .name
        .parse()
        .map_err(|e: recipes::RecipeError| format!("refused: {e}"))?;
    let recipes::StoreKey::Epic(app_name) = key else {
        return Err(format!("refused: not an Epic key: {}", game.name));
    };
    crate::epic_user_settings::check_app_name(&app_name).map_err(api_error_string)?;
    let exe = settings
        .get(recipes::EPIC_EXE_KEY)
        .ok_or_else(|| format!("bad-recipe: the recipe for epic:{app_name} has no `exe:` line"))?;
    crate::epic_user_settings::check_exe(exe).map_err(api_error_string)?;
    let (route, injector) = epic_injector_env(recipe, settings)?;
    let env = crate::epic_user_settings::three_d_env(route, &injector);
    crate::epic_user_settings::apply(p, &app_name, exe, &env).map_err(api_error_string)?;
    Ok(injector)
}

/// Validate an Epic recipe's injectability and route settings, returning its resolved [`Route`] and
/// injector-specific [`RouteEnv`].
///
/// Currently supports [`Route::Aw2`] (whose launch-time environment comes solely from the baseline
/// 3D Proton settings wrapped by [`crate::epic_user_settings::three_d_env`]), while returning coded
/// diagnostics for [`Route::NoRoute`] (`refused:`) and routes awaiting Epic game-folder resolution.
pub fn epic_injector_env(
    recipe: &Recipe,
    settings: &RouteSettings,
) -> Result<(Route, RouteEnv), String> {
    check_injectable(recipe).map_err(|why| format!("refused: {why}"))?;
    recipes::check_route_settings(&recipe.route, settings)
        .map_err(|e| format!("bad-recipe: {e}"))?;
    match route_of(&recipe.route) {
        Route::Port => Err(PORT_NOT_BUILT.into()),
        Route::NoRoute => Err(format!("refused: {} has no stereo route", recipe.name)),
        route @ (Route::Uevr | Route::Geo11) => Err(format!(
            "not-built: the {} route needs a Steam game folder; it is not built for an Epic game: #356 (WP-31)",
            route_name(route)
        )),
        Route::Aw2 => Ok((Route::Aw2, RouteEnv::default())),
    }
}

/// Attempt to reuse an already-staged stereo setup for `appid` without touching the game folder.
///
/// Returns `Some(RouteEnv)` only when:
/// 1. `<data_dir>/undo/<appid>.txt` exists, parses cleanly, and matches `appid`,
/// 2. Every file listed in `record.created` (including the `.flat3d-applied` marker and staged DLLs
///    or `config.txt`) still exists on disk, and
/// 3. `<data_dir>/env/<appid>.env` exists, parses cleanly, and its saved [`Route`] and
///    [`RouteSettings`] are identical to the current `recipe` and `settings`.
///
/// Any mismatch returns `None`, signaling [`ensure_applied_in`] to cleanly undo and re-stage.
fn reuse(
    appid: u32,
    recipe: &Recipe,
    settings: &RouteSettings,
    p: &EnginePaths,
) -> Option<RouteEnv> {
    let record = fs::read_to_string(undo::record_path(&p.data, appid)).ok()?;
    let record = UndoRecord::from_text(&record).ok()?;
    if record.appid != appid || !record.created.iter().all(|path| path.exists()) {
        return None;
    }
    let (route, saved, env) = parse_env_file(&fs::read_to_string(p.env_file(appid)).ok()?).ok()?;
    (route == route_of(&recipe.route) && saved == *settings).then_some(env)
}

/// Convert a [`Route`] enum variant into its canonical lowercase token used in `flat3d-env 1` files
/// and [`api::InjectResult::route`] responses.
fn route_name(route: Route) -> &'static str {
    match route {
        Route::Uevr => "uevr",
        Route::Geo11 => "geo11",
        Route::Port => "port",
        Route::Aw2 => "aw2",
        Route::NoRoute => "none",
    }
}

/// Format a structured [`ApiError`] into the `"<code>: <message>"` convention used by internal
/// `Result<_, String>` route pipelines.
fn api_error_string(e: ApiError) -> String {
    format!("{}: {}", e.code, e.message)
}

/// Convert a [`fetch::FetchError`] into its coded `"<code>: <message>"` string via [`ApiError`].
fn fetch_error_string(e: fetch::FetchError) -> String {
    api_error_string(ApiError::from(e))
}

/// Serialize a [`Route`], [`RouteSettings`], and [`RouteEnv`] into the `flat3d-env 1` text format
/// persisted at `<data_dir>/env/<appid>.env`.
///
/// All keys and values are escaped with [`undo::escape`] so embedded tabs, newlines, or backslashes
/// (such as Windows `Z:\...` DLL paths in `PROTON_REMOTE_DEBUG_CMD`) round-trip losslessly through
/// [`parse_env_file`].
pub fn env_file_text(route: Route, settings: &RouteSettings, env: &RouteEnv) -> String {
    let mut text = format!("flat3d-env 1\nroute\t{}\n", route_name(route));
    for (key, value) in settings {
        text.push_str(&format!(
            "setting\t{}\t{}\n",
            undo::escape(key),
            undo::escape(value)
        ));
    }
    for (key, value) in &env.env {
        text.push_str(&format!(
            "set\t{}\t{}\n",
            undo::escape(key),
            undo::escape(value)
        ));
    }
    for key in &env.unset {
        text.push_str(&format!("unset\t{}\n", undo::escape(key)));
    }
    text
}

/// Parse a `flat3d-env 1` cache file back into its `(Route, RouteSettings, RouteEnv)` tuple.
///
/// Rejects unknown format versions, missing or unrecognized `route\t<name>` lines, and malformed or
/// unknown record tags so corrupted cache files trigger a clean undo + re-apply instead of running
/// with partial environment variables.
pub fn parse_env_file(text: &str) -> Result<(Route, RouteSettings, RouteEnv), String> {
    let mut lines = text.lines();
    if lines.next() != Some("flat3d-env 1") {
        return Err("unknown env file header".into());
    }
    let route = match lines.next().and_then(|line| line.strip_prefix("route\t")) {
        Some("uevr") => Route::Uevr,
        Some("geo11") => Route::Geo11,
        Some("aw2") => Route::Aw2,
        Some("port") => Route::Port,
        Some("none") => Route::NoRoute,
        _ => return Err("missing or unknown route tag".into()),
    };
    let mut settings = RouteSettings::new();
    let mut env = RouteEnv::default();
    for line in lines {
        let fields: Vec<_> = line.split('\t').collect();
        match fields.as_slice() {
            ["setting", k, v] => {
                settings.insert(undo::unescape(k), undo::unescape(v));
            }
            ["set", k, v] => env.env.push((undo::unescape(k), undo::unescape(v))),
            ["unset", k] => env.unset.push(undo::unescape(k)),
            _ => {
                return Err(format!(
                    "unknown env file tag: {}",
                    fields.first().unwrap_or(&"")
                ))
            }
        }
    }
    Ok((route, settings, env))
}

/// Stereoscopic 3D injection backend family resolved from a recipe's `stereo-route` declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Unreal Engine 4/5 injection via UEVR + custom OpenXR Full-SBS loader (`openxr_loader.dll` +
    /// `UEVRBackend.dll` injected through `PROTON_REMOTE_DEBUG_CMD`).
    Uevr,
    /// Direct3D 11 geometric stereo via Geo-11 (`d3d11.dll` + `nvapi64.dll` + `d3dxdm.ini` direct
    /// SBS mode + `d3dx.ini` + optional community shader fixes).
    Geo11,
    /// Custom per-game native stereo screen port (recipes whose `stereo-route` begins with `"build"`).
    Port,
    /// Alan Wake 2 (Remedy Northlight engine) `renderer.ini` JSON settings + `version.dll` proxy.
    Aw2,
    /// No recognized or supported stereo route (e.g., `"none"` or unmapped description).
    NoRoute,
}

/// Classify a recipe's free-form `stereo-route` value into a strongly typed [`Route`].
///
/// Matching is case-insensitive after trimming whitespace:
/// - Leading `"build"` -> [`Route::Port`] (custom native stereo ports),
/// - Substring `"uevr"` -> [`Route::Uevr`],
/// - Substring `"geo-11"` -> [`Route::Geo11`],
/// - Substring `"aw2"` or `"alan wake 2"` -> [`Route::Aw2`],
/// - Anything else -> [`Route::NoRoute`].
pub fn route_of(stereo_route: &str) -> Route {
    let text = stereo_route.trim().to_lowercase();
    if text.starts_with("build") {
        Route::Port
    } else if text.contains("uevr") {
        Route::Uevr
    } else if text.contains("geo-11") {
        Route::Geo11
    } else if text.contains("aw2") || text.contains("alan wake 2") {
        Route::Aw2
    } else {
        Route::NoRoute
    }
}

/// Verify that a parsed [`Recipe`] passes all three safety and readiness gates required before any
/// files are fetched or injected into a user's game install or Proton prefix.
///
/// Checks in deterministic priority order:
/// 1. `recipe.safe == "yes"` (anti-cheat / online ban safety gate),
/// 2. `recipe.status == "works-now"` (verified end-to-end hardware status gate),
/// 3. `route_of(&recipe.route) != Route::NoRoute` (a concrete injector backend exists).
pub fn check_injectable(recipe: &Recipe) -> Result<(), String> {
    if recipe.safe != "yes" {
        return Err(format!(
            "{} is not safe to inject (stereo-safe is \"{}\")",
            recipe.name, recipe.safe
        ));
    }
    if recipe.status != "works-now" {
        return Err(format!(
            "{} is not works-now (stereo-status is \"{}\")",
            recipe.name, recipe.status
        ));
    }
    if route_of(&recipe.route) == Route::NoRoute {
        return Err(format!(
            "{} has no stereo route (stereo-route is \"{}\")",
            recipe.name, recipe.route
        ));
    }
    Ok(())
}

/// High-level CLI/API entry point (`flat3d-inject inject <appid>`) that validates a Steam game's
/// recipe, discovers its install directory, stages its stereo route, and reports an
/// [`api::InjectResult`].
///
/// Note that `launched` is always `false`: `inject` prepares files and caches `<appid>.env`, while
/// actual game execution happens when Steam subsequently runs `flat3d-run %command%`.
///
/// # Errors
/// Returns [`ApiError`] with code:
/// - `"not-found"` when no recipe exists for `appid`, the Steam title is not installed, or a
///   required manual/unfetched pin is missing,
/// - `"bad-recipe"` when recipe syntax or route-specific settings fail validation,
/// - `"refused"` when [`check_injectable`] rejects the title (unsafe, not `works-now`, or no route),
/// - `"io"` or `"command-failed"` on disk or pin-fetch failures.
pub fn inject(
    p: &EnginePaths,
    appid: u32,
    r: &mut dyn CommandRunner,
) -> Result<api::InjectResult, ApiError> {
    let (_, text) = crate::catalog::find_recipe(&p.recipe_dirs, appid)
        .map_err(|e| ApiError::new("bad-recipe", &e))?
        .ok_or_else(|| ApiError::new("not-found", &format!("no recipe for {appid}")))?;
    let recipe = recipes::parse_recipe(appid, &text)
        .map_err(|e| ApiError::new("bad-recipe", &e.to_string()))?;
    check_injectable(&recipe).map_err(|e| ApiError::new("refused", &e))?;
    let settings = recipes::route_settings(&text);
    recipes::check_route_settings(&recipe.route, &settings)
        .map_err(|e| ApiError::new("bad-recipe", &e))?;
    let games = steam::installed_games(&p.home.join(steam::DEFAULT_STEAM_ROOT))
        .map_err(|e| ApiError::new("io", &e.to_string()))?;
    let game = games
        .into_iter()
        .find(|game| game.appid == appid)
        .ok_or_else(|| ApiError::new("not-found", &format!("{appid} is not installed")))?;
    let reused = reuse(appid, &recipe, &settings, p).is_some();
    ensure_applied(&game, &recipe, &settings, p, r).map_err(|e| string_api_error(&e))?;
    let route = route_name(route_of(&recipe.route));
    Ok(api::InjectResult {
        appid,
        route: route.into(),
        launched: false,
        summary: if reused {
            format!("{}: already set up", recipe.name)
        } else {
            format!("{}: set up for {}", recipe.name, route)
        },
    })
}

/// Parse a `"<code>: <message>"` string into a structured [`ApiError`] when `<code>` is a known
/// entry in [`api::ERROR_CODES`], falling back to `"command-failed"` with the full `text` when no
/// recognized prefix is present.
pub(crate) fn string_api_error(text: &str) -> ApiError {
    match text.split_once(": ") {
        Some((code, message)) if api::ERROR_CODES.contains(&code) => ApiError::new(code, message),
        _ => ApiError::new("command-failed", text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_strings_split_on_a_known_code_only() {
        let e = string_api_error("not-found: no pin `x`");
        assert_eq!(
            (e.code.as_str(), e.message.as_str()),
            ("not-found", "no pin `x`")
        );
        let e = string_api_error("weird: thing");
        assert_eq!(
            (e.code.as_str(), e.message.as_str()),
            ("command-failed", "weird: thing")
        );
        let e = string_api_error("no prefix");
        assert_eq!(
            (e.code.as_str(), e.message.as_str()),
            ("command-failed", "no prefix")
        );
    }

    #[test]
    fn env_file_rejects_unknown_header_and_tag() {
        assert!(parse_env_file("flat3d-env 2\nroute\tuevr\n").is_err());
        assert!(parse_env_file("flat3d-env 1\nroute\tbogus\n").is_err());
        assert!(parse_env_file("flat3d-env 1\nroute\tuevr\nextra\tx\n").is_err());
        assert!(parse_env_file("flat3d-env 1\nroute\tuevr\nset\tonly-key\n").is_err());
    }
}
