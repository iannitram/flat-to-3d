//! Per-route [`RouteHandler`] trait seam, pin fetching orchestration, journal-only reuse, and
//! transactional staging (`#433`, `#434`, `#435`, rulings 74, 75 & 77).
//!
//! # Architectural Role
//! `injectors` connects declarative per-game recipes (`recipes/*.recipe`) to self-contained engine
//! route modules (`uevr`, `geo11`, `aw2`, and upcoming per-game routes) behind a single
//! [`RouteHandler`] trait and unified per-game change journals ([`crate::undo::Journal`] and
//! [`crate::epic_user_settings`]). Both CLI setup (`flat3d-inject inject <appid>`) and launch-time
//! preparation (`flat3d-run` via [`crate::wrapper`]) funnel through [`ensure_applied`].
//!
//! # Step-by-Step Lifecycle ([`ensure_applied_with_routes`])
//! 1. **Epic Games Fast-Path**: When `game.appid == 0` and `game.name` starts with `"epic:"`,
//!    dispatches to [`ensure_applied_epic`], which validates `app_name` and `exe`, computes the 3D
//!    environment via [`RouteHandler::supports_epic_env`], and splices a guarded per-exe block into
//!    `$HOME/.config/epic-proton/user_settings.py`.
//! 2. **Journal-Only Idempotent Reuse ([`reuse_in`])**: For Steam titles, resolves
//!    `recipe.route_id` against `routes`, reads `<data_dir>/undo/<appid>.txt` via
//!    [`undo::read_journal`], and calls [`undo::Journal::reusable_env`]—checking in one place that
//!    the active route ID and [`RouteSettings`] match and every created file, replaced backup, and
//!    patched INI file still exists on disk. Zero separate `.env` files are written or read.
//! 3. **Exact Route Resolution**: Resolves `recipe.route_id` against `routes` via [`find_route_in`]
//!    (never inspecting `stereo-route`), returning `"refused: ..."` when `route_id` is absent or
//!    unregistered.
//! 4. **Stale Setup Rollback**: If `<data_dir>/undo/<appid>.txt` already exists (meaning the
//!    recipe's route or settings changed, a staged file went missing, or `LaunchOptions` was
//!    recorded), captures any recorded `LaunchOptions` and calls [`undo::undo_route_changes`] to
//!    restore clean flat game files before re-applying.
//! 5. **Pin Pre-Fetching**: Queries [`RouteHandler::pins_to_fetch`], validates each pin in
//!    `packaging/pins`, and downloads/unpacks missing archives into `<cache_dir>/<key>/<version>`
//!    via [`fetch::fetch`].
//! 6. **Transactional Route Application & Single Atomic Journal Commit**: Calls
//!    [`RouteHandler::apply`] with [`ApplyContext`] to stage files and build an in-memory
//!    [`undo::Journal`] + [`RouteEnv`], preserves any existing
//!    [`undo::JournalEntry::LaunchOptions`], attaches [`undo::Journal::set_applied_route`], and
//!    atomically writes `<data_dir>/undo/<appid>.txt` in a single [`undo::write_journal`]
//!    call—rolling back all staged game/prefix mutations via [`undo::rollback`] if writing the
//!    journal fails.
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
use crate::undo::{self, Journal};
use std::collections::BTreeMap;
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
/// file staging, and undo (`#434`, `#435`, rulings 75 & 77).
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

    /// Stages the route into the game folder or Proton prefix, returning an uncommitted
    /// [`Journal`] and launch-time [`RouteEnv`].
    fn apply(&self, ctx: &ApplyContext<'_>) -> Result<(Journal, RouteEnv), String>;

    /// Reverses a previously saved [`Journal`] for `appid` under `data_dir`.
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
/// Reuses an existing valid setup directly from `<data_dir>/undo/<appid>.txt` when neither the
/// recipe route/settings nor the staged files have changed; otherwise rolls back any prior route
/// mutations, fetches missing pins, applies the route, and persists the unified [`Journal`]
/// atomically.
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
/// Guarantees transactional disk state: if saving `<data_dir>/undo/<appid>.txt` fails after route
/// files were staged, [`undo::rollback`] immediately reverts the game and prefix folders before
/// returning the coded error string.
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

    let store_key = recipes::StoreKey::Steam(game.appid);
    let prior_launch_options = if undo::record_path_keyed(&p.data, &store_key).exists() {
        let existing = undo::read_journal_keyed(&p.data, &store_key).map_err(api_error_string)?;
        let opts = existing
            .launch_options()
            .map(|(before, applied)| (before.to_string(), applied.to_string()));
        undo::undo_route_changes(&p.data, &store_key).map_err(api_error_string)?;
        opts
    } else {
        None
    };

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
    let (mut journal, env) = handler.apply(&ctx)?;
    if let Some((before, applied)) = prior_launch_options {
        journal
            .entries
            .insert(0, undo::JournalEntry::LaunchOptions { before, applied });
    }
    journal.set_applied_route(handler.id(), settings.clone(), env.clone());

    if let Err(e) = undo::write_journal(&p.data, &journal) {
        undo::rollback(&journal);
        return Err(api_error_string(e));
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

/// Like [`epic_injector_env`], but resolves the route against a caller-supplied `routes` slice.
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

/// Attempt to reuse an already-staged stereo setup for `appid` directly from its change journal
/// (`<data_dir>/undo/<appid>.txt`) without touching the game folder or reading any `.env` file.
fn reuse_in(
    routes: &[&dyn RouteHandler],
    appid: u32,
    recipe: &Recipe,
    settings: &RouteSettings,
    p: &EnginePaths,
) -> Option<RouteEnv> {
    let expected_id = recipe.route_id.as_deref()?;
    find_route_in(routes, expected_id)?;
    let journal = undo::read_journal(&p.data, appid).ok()?;
    journal.reusable_env(expected_id, settings)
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

/// Verify that a parsed [`Recipe`] passes all three safety, readiness, and route-existence gates
/// against [`ROUTES`] before any files are fetched or injected.
///
/// Delegates directly to [`crate::launch_decision::decide`] with `(`[`api::GlassesState::ThreeD`]`,
/// true, Some(recipe))` and formats any refusal through
/// [`crate::launch_decision::FlatReason::inject_refusal`] so `inject` shares the single decision
/// module with zero duplicate recipe checks.
pub fn check_injectable(recipe: &Recipe) -> Result<(), String> {
    check_injectable_with_routes(ROUTES, recipe)
}

/// Like [`check_injectable`], but validates `recipe.route_id` against a caller-supplied `routes`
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
/// Note that `launched` is always `false`: `inject` prepares files and persists the unified
/// [`Journal`], while actual game execution happens when Steam subsequently runs
/// `flat3d-run %command%`.
///
/// # Errors
/// Returns [`ApiError`] with code:
/// - `"not-found"` when no recipe exists for `appid`, the Steam title is not installed, or a
///   required manual/unfetched pin is missing,
/// - `"bad-recipe"` when recipe syntax, `route:`, or route-specific settings fail validation,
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
    recipes::check_recipe(&recipe).map_err(|e| ApiError::new("bad-recipe", &e.to_string()))?;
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
}
