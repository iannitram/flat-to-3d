//! Per-route [`RouteHandler`] trait seam, pin fetching orchestration, `.env` caching, and
//! transactional staging (`#433`, `#434`, rulings 74 & 77).
//!
//! # Architectural Role
//! `injectors` connects declarative per-game recipes (`recipes/*.recipe`) to self-contained engine
//! route modules (`uevr`, `geo11`, `aw2`, and upcoming per-game routes) behind a single
//! [`RouteHandler`] trait and reversible disk journals (`undo` and `epic_user_settings`). Both CLI
//! setup (`flat3d-inject inject <appid>`) and launch-time preparation (`flat3d-run` via
//! [`crate::wrapper`]) funnel through [`ensure_applied`].
//!
//! # Step-by-Step Lifecycle ([`ensure_applied_with_routes`])
//! 1. **Epic Games Fast-Path**: When `game.appid == 0` and `game.name` starts with `"epic:"`,
//!    dispatches to [`ensure_applied_epic`], which validates `app_name` and `exe`, computes the 3D
//!    environment via [`RouteHandler::supports_epic_env`], and splices a guarded per-exe block into
//!    `$HOME/.config/epic-proton/user_settings.py`.
//! 2. **Idempotent Reuse Check ([`reuse_in`])**: For Steam titles, checks whether
//!    `<data_dir>/undo/<appid>.txt` exists, belongs to `appid`, still has every file in
//!    `record.created` present on disk (catching Steam "Verify Integrity of Game Files" or prefix
//!    resets), and matches `<data_dir>/env/<appid>.env` on both `recipe.route_id` and
//!    [`RouteSettings`]. When all four hold, returns the cached [`RouteEnv`] immediately with zero
//!    disk writes or network traffic.
//! 3. **Exact Route Resolution**: Resolves `recipe.route_id` against `routes` via [`find_route_in`]
//!    (never inspecting `stereo-route`), returning `"refused: ..."` when `route_id` is absent or
//!    unregistered.
//! 4. **Stale Setup Rollback**: If an undo record already exists (meaning the recipe's route or
//!    settings changed, or a staged file went missing), calls [`RouteHandler::undo`] to restore
//!    clean flat files and deletes the stale `.env` cache before re-applying.
//! 5. **Pin Pre-Fetching**: Queries [`RouteHandler::pins_to_fetch`], validates each pin in
//!    `packaging/pins`, and downloads/unpacks missing archives into `<cache_dir>/<key>/<version>`
//!    via [`fetch::fetch`].
//! 6. **Transactional Route Application**: Calls [`RouteHandler::apply`] with [`ApplyContext`] to
//!    stage files and build an in-memory [`UndoRecord`] + [`RouteEnv`].
//! 7. **Two-Phase Journal & Cache Commit**:
//!    - Atomically saves `<data_dir>/undo/<appid>.txt` via [`undo::save_record`]. If saving fails,
//!      immediately rolls back all staged game/prefix files via [`undo::rollback`].
//!    - Atomically writes `<data_dir>/env/<appid>.env` via [`crate::fsx::write_atomic`]. If writing
//!      fails, calls [`undo::rollback`] and deletes the undo record so disk state remains clean.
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
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// Alan Wake 2 (Northlight engine) `renderer.ini` JSON patcher and `version.dll` proxy staging.
pub mod aw2;
/// Pinned, SHA-256 and byte-size verified archive fetcher backed by `packaging/pins`.
pub mod fetch;
/// Geo-11 Direct3D 11 stereo wrapper (`d3d11.dll`, `d3dxdm.ini` Full-SBS, `d3dx.ini`, shader fixes).
pub mod geo11;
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

/// Arguments passed to [`RouteHandler::apply`] when staging a stereo route on disk.
pub struct ApplyContext<'a> {
    /// Installed Steam game target (`appid`, `name`, `install_dir`).
    pub game: &'a Game,
    /// Validated per-route settings extracted from the game's `.recipe`.
    pub settings: &'a RouteSettings,
    /// Resolved XDG, cache, and data directories.
    pub paths: &'a EnginePaths,
    /// Downloadable artifact pin manifest (`packaging/pins` or test fixture table).
    pub pins: &'a BTreeMap<String, fetch::Pin>,
}

/// Unified per-route interface owning route identity, recipe setting validation, pin dependencies,
/// file staging, and undo (`#434`, ruling 77).
///
/// Adding a new game or engine route requires implementing this trait on one static handler value
/// inside its own route module and registering that value in [`ROUTES`].
pub trait RouteHandler: Sync {
    /// Exact machine-readable route identifier matched against a recipe's `route:` key.
    fn id(&self) -> &'static str;

    /// Exhaustive list of route-specific `.recipe` keys accepted by this route.
    fn allowed_keys(&self) -> &'static [&'static str];

    /// Validates route-specific key/value settings (called after `allowed_keys` membership).
    fn check_settings(&self, settings: &RouteSettings) -> Result<(), String>;

    /// Lists `packaging/pins` artifact keys that must be fetched before [`Self::apply`].
    fn pins_to_fetch(&self, settings: &RouteSettings) -> Vec<String>;

    /// Stages the route into the game folder or Proton prefix, returning an [`UndoRecord`] and
    /// launch-time [`RouteEnv`].
    fn apply(&self, ctx: &ApplyContext<'_>) -> Result<(UndoRecord, RouteEnv), String>;

    /// Reverses a previously saved [`UndoRecord`] for `appid` under `data_dir`.
    fn undo(&self, data_dir: &Path, appid: u32) -> Result<api::UndoResult, ApiError> {
        undo::undo_game(data_dir, appid)
    }

    /// Returns the launch-time [`RouteEnv`] for an Epic Games Store `user_settings.py` hook when
    /// this route supports Epic launches, or a coded diagnostic when it requires a Steam game
    /// folder.
    fn supports_epic_env(&self) -> Result<RouteEnv, String> {
        Err(format!(
            "not-built: the {} route needs a Steam game folder; it is not built for an Epic game: #356 (WP-31)",
            self.id()
        ))
    }
}

/// Built-in stereo route handlers registered in the engine (`uevr`, `geo11`, `aw2`).
pub const ROUTES: &[&dyn RouteHandler] = &[&uevr::ROUTE, &geo11::ROUTE, &aw2::ROUTE];

/// Looks up a [`RouteHandler`] by exact `id` inside a caller-supplied `routes` slice.
///
/// Enables tests to exercise synthetic [`RouteHandler`] implementations end-to-end without editing
/// [`ROUTES`] or `injectors.rs` (`#434`).
pub fn find_route_in<'a>(
    routes: &'a [&'a dyn RouteHandler],
    id: &str,
) -> Option<&'a dyn RouteHandler> {
    routes.iter().copied().find(|r| r.id() == id)
}

/// Looks up a built-in [`RouteHandler`] in [`ROUTES`] by exact `route:` identifier.
pub fn find_route(id: &str) -> Option<&'static dyn RouteHandler> {
    find_route_in(ROUTES, id)
}

/// Make sure `game` is staged on disk for its recipe's stereo route using [`ROUTES`] and the
/// embedded [`fetch::PINS`] table, and return the [`RouteEnv`] needed to launch it in 3D.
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
pub fn ensure_applied_in(
    game: &Game,
    recipe: &Recipe,
    settings: &RouteSettings,
    p: &EnginePaths,
    r: &mut dyn CommandRunner,
    pins: &BTreeMap<String, fetch::Pin>,
) -> Result<RouteEnv, String> {
    ensure_applied_with_routes(ROUTES, game, recipe, settings, p, r, pins)
}

/// Like [`ensure_applied_in`], but dispatches against a caller-supplied `routes` slice so tests
/// can plug in fake [`RouteHandler`] implementations without editing `injectors.rs` (`#434`).
///
/// Guarantees transactional disk state: if saving `<data_dir>/undo/<appid>.txt` or
/// `<data_dir>/env/<appid>.env` fails after route files were staged, [`undo::rollback`]
/// immediately reverts the game and prefix folders before returning the coded error string.
pub fn ensure_applied_with_routes(
    routes: &[&dyn RouteHandler],
    game: &Game,
    recipe: &Recipe,
    settings: &RouteSettings,
    p: &EnginePaths,
    r: &mut dyn CommandRunner,
    pins: &BTreeMap<String, fetch::Pin>,
) -> Result<RouteEnv, String> {
    if game.appid == 0 && game.name.starts_with("epic:") {
        return ensure_applied_epic(routes, game, recipe, settings, p);
    }
    if let Some(env) = reuse_in(routes, game.appid, recipe, settings, p) {
        return Ok(env);
    }
    let Some(handler) = recipe
        .route_id
        .as_deref()
        .and_then(|id| find_route_in(routes, id))
    else {
        let why = check_injectable_with_routes(routes, recipe)
            .err()
            .unwrap_or_else(|| format!("{} has no stereo route", recipe.name));
        return Err(format!("refused: {why}"));
    };
    let env_path = p.env_file(game.appid);
    if undo::record_path(&p.data, game.appid).exists() {
        handler
            .undo(&p.data, game.appid)
            .map_err(api_error_string)?;
        match fs::remove_file(&env_path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("io: cannot remove {}: {e}", env_path.display())),
        }
    }

    for key in handler.pins_to_fetch(settings) {
        let pin = fetch::pin_in(pins, &key).map_err(fetch_error_string)?;
        fetch::fetch(&pin, p, r).map_err(fetch_error_string)?;
    }
    let ctx = ApplyContext {
        game,
        settings,
        paths: p,
        pins,
    };
    let (record, env) = handler.apply(&ctx)?;

    let rec_path = match undo::save_record(&p.data, &record) {
        Ok(path) => path,
        Err(e) => {
            undo::rollback(&record);
            return Err(api_error_string(e));
        }
    };
    let written = env_path
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| {
            crate::fsx::write_atomic(
                &env_path,
                env_file_text(handler.id(), settings, &env).as_bytes(),
            )
        });
    if let Err(e) = written {
        undo::rollback(&record);
        let _ = fs::remove_file(&rec_path);
        return Err(format!("io: cannot write {}: {e}", env_path.display()));
    }
    Ok(env)
}

/// Stage an Epic Games Store title (`game.appid == 0`, `game.name == "epic:<app_name>"`) by
/// validating its store key and target executable name, computing its 3D environment delta, and
/// splicing a marked per-executable hook block into `$HOME/.config/epic-proton/user_settings.py`.
fn ensure_applied_epic(
    routes: &[&dyn RouteHandler],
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
    let (route_id, injector) = epic_injector_env_with_routes(routes, recipe, settings)?;
    let env = crate::epic_user_settings::three_d_env(&route_id, &injector);
    crate::epic_user_settings::apply(p, &app_name, exe, &env).map_err(api_error_string)?;
    Ok(injector)
}

/// Validate an Epic recipe's injectability and route settings against [`ROUTES`], returning its
/// canonical route identifier and injector-specific [`RouteEnv`].
pub fn epic_injector_env(
    recipe: &Recipe,
    settings: &RouteSettings,
) -> Result<(String, RouteEnv), String> {
    epic_injector_env_with_routes(ROUTES, recipe, settings)
}

/// Like [`epic_injector_env`], but resolves `recipe.route_id` against a caller-supplied `routes`
/// slice and queries [`RouteHandler::supports_epic_env`].
pub fn epic_injector_env_with_routes(
    routes: &[&dyn RouteHandler],
    recipe: &Recipe,
    settings: &RouteSettings,
) -> Result<(String, RouteEnv), String> {
    check_injectable_with_routes(routes, recipe).map_err(|why| format!("refused: {why}"))?;
    recipes::check_route_settings_in(routes, recipe.route_id.as_deref(), settings)
        .map_err(|e| format!("bad-recipe: {e}"))?;
    let Some(handler) = recipe
        .route_id
        .as_deref()
        .and_then(|id| find_route_in(routes, id))
    else {
        return Err(format!("refused: {} has no stereo route", recipe.name));
    };
    let env = handler.supports_epic_env()?;
    Ok((handler.id().to_string(), env))
}

/// Attempt to reuse an already-staged stereo setup for `appid` without touching the game folder.
///
/// Returns `Some(RouteEnv)` only when:
/// 1. `<data_dir>/undo/<appid>.txt` exists, parses cleanly, and matches `appid`,
/// 2. Every file listed in `record.created` (including the `.flat3d-applied` marker and staged DLLs
///    or `config.txt`) still exists on disk, and
/// 3. `<data_dir>/env/<appid>.env` exists, parses cleanly against `routes`, and its saved route ID
///    and [`RouteSettings`] are identical to `recipe.route_id` and `settings`.
///
/// Any mismatch returns `None`, signaling [`ensure_applied_with_routes`] to cleanly undo and
/// re-stage.
fn reuse_in(
    routes: &[&dyn RouteHandler],
    appid: u32,
    recipe: &Recipe,
    settings: &RouteSettings,
    p: &EnginePaths,
) -> Option<RouteEnv> {
    let expected_id = recipe.route_id.as_deref()?;
    find_route_in(routes, expected_id)?;
    let record = fs::read_to_string(undo::record_path(&p.data, appid)).ok()?;
    let record = UndoRecord::from_text(&record).ok()?;
    if record.appid != appid || !record.created.iter().all(|path| path.exists()) {
        return None;
    }
    let (saved_route, saved_settings, env) =
        parse_env_file_in(routes, &fs::read_to_string(p.env_file(appid)).ok()?).ok()?;
    (saved_route == expected_id && saved_settings == *settings).then_some(env)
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

/// Serialize a `route_id`, [`RouteSettings`], and [`RouteEnv`] into the `flat3d-env 1` text format
/// persisted at `<data_dir>/env/<appid>.env`.
///
/// All keys and values are escaped with [`undo::escape`] so embedded tabs, newlines, or backslashes
/// (such as Windows `Z:\...` DLL paths in `PROTON_REMOTE_DEBUG_CMD`) round-trip losslessly through
/// [`parse_env_file`].
pub fn env_file_text(route_id: &str, settings: &RouteSettings, env: &RouteEnv) -> String {
    let mut text = format!("flat3d-env 1\nroute\t{}\n", undo::escape(route_id));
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

/// Parse a `flat3d-env 1` cache file back into its `(route_id, RouteSettings, RouteEnv)` tuple,
/// validating `route_id` against [`ROUTES`].
///
/// Rejects unknown format versions, missing or unrecognized `route\t<id>` lines, and malformed or
/// unknown record tags so corrupted cache files trigger a clean undo + re-apply instead of running
/// with partial environment variables.
pub fn parse_env_file(text: &str) -> Result<(String, RouteSettings, RouteEnv), String> {
    parse_env_file_in(ROUTES, text)
}

/// Like [`parse_env_file`], but validates the saved `route\t<id>` tag against a caller-supplied
/// `routes` registry.
pub fn parse_env_file_in(
    routes: &[&dyn RouteHandler],
    text: &str,
) -> Result<(String, RouteSettings, RouteEnv), String> {
    let mut lines = text.lines();
    if lines.next() != Some("flat3d-env 1") {
        return Err("unknown env file header".into());
    }
    let Some(raw_route) = lines.next().and_then(|line| line.strip_prefix("route\t")) else {
        return Err("missing or unknown route tag".into());
    };
    let route_id = undo::unescape(raw_route);
    if find_route_in(routes, &route_id).is_none() {
        return Err("missing or unknown route tag".into());
    }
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
    Ok((route_id, settings, env))
}

/// Verify that a parsed [`Recipe`] passes all three safety, readiness, and route-existence gates
/// against [`ROUTES`] before any files are fetched or injected into a user's game install or Proton
/// prefix.
///
/// Delegates directly to [`crate::launch_decision::decide`] with `(`[`api::GlassesState::ThreeD`]`,
/// true, Some(recipe))` and formats any refusal through
/// [`crate::launch_decision::FlatReason::inject_refusal`] so `inject` shares the single decision
/// module with zero duplicate recipe checks.
pub fn check_injectable(recipe: &Recipe) -> Result<(), String> {
    check_injectable_with_routes(ROUTES, recipe)
}

/// Like [`check_injectable`], but resolves `recipe.route_id` against a caller-supplied `routes`
/// slice.
pub fn check_injectable_with_routes(
    routes: &[&dyn RouteHandler],
    recipe: &Recipe,
) -> Result<(), String> {
    match crate::launch_decision::decide_with_routes(
        routes,
        api::GlassesState::ThreeD,
        true,
        Some(recipe),
    ) {
        crate::launch_decision::LaunchDecision::ThreeD { .. } => Ok(()),
        crate::launch_decision::LaunchDecision::Flat { reason } => {
            Err(reason.inject_refusal(&recipe.name))
        }
    }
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
/// - `"bad-recipe"` when recipe syntax, core field values, `route:`, or route-specific settings
///   fail validation,
/// - `"refused"` when [`check_injectable`] rejects the title (unsafe, not `works-now`, or no route),
/// - `"io"` or `"command-failed"` on disk or pin-fetch failures.
pub fn inject(
    p: &EnginePaths,
    appid: u32,
    r: &mut dyn CommandRunner,
) -> Result<api::InjectResult, ApiError> {
    let (path, text) = crate::catalog::find_recipe(&p.recipe_dirs, appid)
        .map_err(|e| ApiError::new("bad-recipe", &e))?
        .ok_or_else(|| ApiError::new("not-found", &format!("no recipe for {appid}")))?;
    let recipe = recipes::parse_recipe(appid, &text)
        .and_then(|recipe| {
            recipes::check_recipe(&recipe)?;
            Ok(recipe)
        })
        .map_err(|e| ApiError::new("bad-recipe", &format!("{}: {e}", path.display())))?;
    check_injectable(&recipe).map_err(|e| ApiError::new("refused", &e))?;
    let settings = recipes::route_settings(&text);
    recipes::check_route_settings(recipe.route_id.as_deref(), &settings)
        .map_err(|e| ApiError::new("bad-recipe", &e))?;
    let games = steam::installed_games(&p.home.join(steam::DEFAULT_STEAM_ROOT))
        .map_err(|e| ApiError::new("io", &e.to_string()))?;
    let game = games
        .into_iter()
        .find(|game| game.appid == appid)
        .ok_or_else(|| ApiError::new("not-found", &format!("{appid} is not installed")))?;
    let reused = reuse_in(ROUTES, appid, &recipe, &settings, p).is_some();
    ensure_applied(&game, &recipe, &settings, p, r).map_err(|e| string_api_error(&e))?;
    let route = recipe.route_id.as_deref().unwrap_or("none");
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
