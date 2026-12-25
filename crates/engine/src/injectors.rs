//! Per-route [`RouteHandler`] trait seam, pin fetching orchestration, journal-only reuse, and
//! transactional staging (`#41`, `#298`, `#433`, `#434`, `#435`, `#437`, `#441`, `#448`, rulings
//! 74, 75 & 77).
//!
//! # Architectural Role
//! `injectors` connects declarative per-game recipes (`recipes/*.recipe`) to self-contained engine
//! route modules (`uevr`, `geo11`, `sm2vr`, `decima`, `glacier`, `ac7`, `aw2`, and upcoming per-game
//! routes) behind a single [`RouteHandler`] trait, store-neutral [`InstalledGame`] targets, and
//! unified per-game change journals ([`crate::undo::Journal`] and [`crate::epic_user_settings`]).
//! Both CLI setup (`flat3d-inject inject <appid>`) and launch-time preparation (`flat3d-run` via
//! [`crate::wrapper`]) funnel through [`ensure_applied`].
//!
//! # Step-by-Step Lifecycle ([`ensure_applied_with_routes`])
//! 1. **Epic Games Store Hook Dispatch**: When `game.key` is [`recipes::StoreKey::Epic`],
//!    delegates directly to [`crate::epic_user_settings::ensure_applied_with_routes`] without
//!    fabricating a synthetic Steam `appid == 0` game.
//! 2. **Journal-Only Idempotent Reuse ([`reuse_in`])**: Resolves `recipe.route_id` against
//!    `routes`, reads `<data_dir>/undo/<key>.txt` via [`undo::read_journal_keyed`], and calls
//!    [`undo::Journal::reusable_env`]—checking in one place that the active route ID and
//!    [`RouteSettings`] match and every created file, replaced backup, and patched INI file still
//!    exists on disk. Zero separate `.env` files are written or read.
//! 3. **Exact Route Resolution**: Resolves `recipe.route_id` against `routes` via [`find_route_in`]
//!    (never inspecting `stereo-route`), returning `"refused: ..."` when `route_id` is absent or
//!    unregistered.
//! 4. **Stale Setup Rollback**: If `<data_dir>/undo/<key>.txt` already exists (meaning the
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
//!    atomically writes `<data_dir>/undo/<key>.txt` in a single [`undo::write_journal`]
//!    call—rolling back all staged game/prefix mutations via [`undo::rollback`] if writing the
//!    journal fails.

use crate::api::{self, ApiError};
use crate::exec::CommandRunner;
use crate::paths::EnginePaths;
use crate::recipes::{self, Recipe, RouteSettings, StoreKey};
use crate::store::{InstalledGame, Store, STEAM_STORE};
use crate::undo::{self, Journal};
use std::collections::BTreeMap;
use std::path::Path;

/// ACE COMBAT 7: SKIES UNKNOWN (`ac7-sbs`) clean-room UE 4.18 `IStereoRendering` `version.dll` proxy.
pub mod ac7;
/// The Alters (UE5 DX12) `dxgi.dll` stereo emulation proxy and `flat3d-alters.ini` staging.
pub mod alters;
/// Alan Wake 2 (Northlight engine) `renderer.ini` JSON patcher and `version.dll` proxy staging.
pub mod aw2;
/// DEATH STRANDING 2: ON THE BEACH (Decima engine) `version.dll` proxy and `flat3d-decima.ini` staging.
pub mod decima;
/// Pinned, SHA-256 and byte-size verified archive fetcher backed by `packaging/pins`.
pub mod fetch;
/// Geo-11 Direct3D 11 stereo wrapper (`d3d11.dll`, `d3dxdm.ini` Full-SBS, `d3dx.ini`, shader fixes).
pub mod geo11;
/// 007 First Light (Glacier engine) `Retail/dinput8.dll` stereo3d plugin and `flat3d-glacier.ini` staging.
pub mod glacier;
/// Mafia: The Old Country (UE5 DX12) `dxgi.dll` stereo emulation proxy and `flat3d-mafia.ini` staging.
pub mod mafia;
/// Marvel's Spider-Man 2 (`sm2vr-sbs`) OpenXR-free `version.dll` proxy and `sm2vr-sbs.ini` staging.
pub mod sm2vr;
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
    /// Extra command-line arguments appended to the game invocation only when launching in 3D
    /// (e.g., `-emulatestereo -windowed -ResX=3840 -ResY=1080` for UE5 stereo emulation).
    pub args: Vec<String>,
}

/// Arguments passed to [`RouteHandler::apply`] when staging a stereo route on disk.
pub struct ApplyContext<'a> {
    /// Store-keyed installed game target (`key`, `name`, `install_dir`, `#437`).
    pub game: &'a InstalledGame,
    /// Validated per-route settings extracted from the game's `.recipe`.
    pub settings: &'a RouteSettings,
    /// Resolved XDG, cache, and data directories.
    pub paths: &'a EnginePaths,
    /// Downloadable artifact pin manifest (`packaging/pins` or test fixture table).
    pub pins: &'a BTreeMap<String, fetch::Pin>,
}

/// Unified per-route interface owning route identity, recipe setting validation, pin dependencies,
/// file staging, and undo (`#434`, `#435`, rulings 75 & 77).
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

/// Built-in stereo route handlers registered in the engine (`uevr`, `geo11`, `aw2`, `sm2vr-sbs`,
/// `decima`, `glacier`, `ac7-sbs`, `mafia`, `alters`).
pub const ROUTES: &[&dyn RouteHandler] = &[
    &uevr::ROUTE,
    &geo11::ROUTE,
    &aw2::ROUTE,
    &sm2vr::ROUTE,
    &decima::ROUTE,
    &glacier::ROUTE,
    &ac7::ROUTE,
    &mafia::ROUTE,
    &alters::ROUTE,
];

/// Looks up a [`RouteHandler`] by exact `id` inside a caller-supplied `routes` slice.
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
pub fn ensure_applied(
    game: impl Into<InstalledGame>,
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
    game: impl Into<InstalledGame>,
    recipe: &Recipe,
    settings: &RouteSettings,
    p: &EnginePaths,
    r: &mut dyn CommandRunner,
    pins: &BTreeMap<String, fetch::Pin>,
) -> Result<RouteEnv, String> {
    ensure_applied_with_routes(ROUTES, game, recipe, settings, p, r, pins)
}

/// Like [`ensure_applied_in`], but dispatches against a caller-supplied `routes` slice so tests
/// can plug in fake [`RouteHandler`] implementations without editing `injectors.rs` (`#434`,
/// `#437`).
pub fn ensure_applied_with_routes(
    routes: &[&dyn RouteHandler],
    game: impl Into<InstalledGame>,
    recipe: &Recipe,
    settings: &RouteSettings,
    p: &EnginePaths,
    r: &mut dyn CommandRunner,
    pins: &BTreeMap<String, fetch::Pin>,
) -> Result<RouteEnv, String> {
    let game = game.into();
    if let StoreKey::Epic(app_name) = &game.key {
        return crate::epic_user_settings::ensure_applied_with_routes(
            routes, app_name, recipe, settings, p,
        );
    }
    if let Some(env) = reuse_in(routes, &game.key, recipe, settings, p) {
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

    let prior_launch_options = if undo::record_path_keyed(&p.data, &game.key).exists() {
        let existing = undo::read_journal_keyed(&p.data, &game.key).map_err(api_error_string)?;
        let opts = existing
            .launch_options()
            .map(|(before, applied)| (before.to_string(), applied.to_string()));
        undo::undo_route_changes(&p.data, &game.key).map_err(api_error_string)?;
        opts
    } else {
        None
    };

    for key in handler.pins_to_fetch(settings) {
        let pin = fetch::pin_in(pins, &key).map_err(fetch_error_string)?;
        fetch::fetch(&pin, p, r).map_err(fetch_error_string)?;
    }
    let ctx = ApplyContext {
        game: &game,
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

/// Attempt to reuse an already-staged stereo setup for `key` directly from its change journal
/// (`<data_dir>/undo/<key>.txt`) without touching the game folder or reading any `.env` file.
fn reuse_in(
    routes: &[&dyn RouteHandler],
    key: &StoreKey,
    recipe: &Recipe,
    settings: &RouteSettings,
    p: &EnginePaths,
) -> Option<RouteEnv> {
    let expected_id = recipe.route_id.as_deref()?;
    find_route_in(routes, expected_id)?;
    let journal = undo::read_journal_keyed(&p.data, key).ok()?;
    journal.reusable_env(expected_id, settings)
}

/// Format a structured [`ApiError`] into the `"<code>: <message>"` convention used by internal
/// `Result<_, String>` route pipelines.
pub(crate) fn api_error_string(e: ApiError) -> String {
    format!("{}: {}", e.code, e.message)
}

/// Convert a [`fetch::FetchError`] into its coded `"<code>: <message>"` string via [`ApiError`].
fn fetch_error_string(e: fetch::FetchError) -> String {
    api_error_string(ApiError::from(e))
}

/// Verify that a parsed [`Recipe`] passes all three safety, readiness, and route-existence gates
/// against [`ROUTES`] before any files are fetched or injected.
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
/// recipe, discovers its install directory via [`STEAM_STORE`], stages its stereo route, and
/// reports an [`api::InjectResult`].
pub fn inject(
    p: &EnginePaths,
    appid: u32,
    r: &mut dyn CommandRunner,
) -> Result<api::InjectResult, ApiError> {
    let key = StoreKey::Steam(appid);
    let (_, text) = recipes::find_recipe(&p.recipe_dirs, &key)
        .map_err(|e| ApiError::new("bad-recipe", &e))?
        .ok_or_else(|| ApiError::new("not-found", &format!("no recipe for {appid}")))?;
    let recipe = recipes::parse_recipe_keyed(key.clone(), &text)
        .map_err(|e| ApiError::new("bad-recipe", &e.to_string()))?;
    recipes::check_recipe(&recipe).map_err(|e| ApiError::new("bad-recipe", &e.to_string()))?;
    let sw = crate::switches::read_settings(&p.settings()).unwrap_or_default();
    let opt_in = sw.explicit_opt_in(appid);
    match crate::launch_decision::decide_with_opt_in(
        ROUTES,
        api::GlassesState::ThreeD,
        true,
        opt_in,
        Some(&recipe),
    ) {
        crate::launch_decision::LaunchDecision::ThreeD { .. } => {}
        crate::launch_decision::LaunchDecision::Flat { reason } => {
            return Err(ApiError::new(
                "refused",
                &reason.inject_refusal(&recipe.name),
            ));
        }
    }
    let settings = recipes::route_settings(&text);
    recipes::check_route_settings(recipe.route_id.as_deref(), &settings)
        .map_err(|e| ApiError::new("bad-recipe", &e))?;
    let games = STEAM_STORE.installed_games(p)?;
    let game = games
        .into_iter()
        .find(|game| game.key == key)
        .ok_or_else(|| ApiError::new("not-found", &format!("{appid} is not installed")))?;
    let reused = reuse_in(ROUTES, &key, &recipe, &settings, p).is_some();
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

/// Cleans up a prior unjournaled or empty-journaled Flat-to-3D proxy stage in `target_dir` so
/// re-staging never returns an empty `Journal` and never backs up our own stereo proxy DLL as
/// `.flat3d-backup` (`#553`).
pub fn clean_prior_flat3d_stage(
    marker: &Path,
    proxy_dest: &Path,
    config_dest: &Path,
    backup_suffix: &str,
) -> Result<bool, String> {
    let proxy_bak =
        std::path::PathBuf::from(format!("{}{backup_suffix}", proxy_dest.to_string_lossy()));
    let config_bak =
        std::path::PathBuf::from(format!("{}{backup_suffix}", config_dest.to_string_lossy()));

    if marker.exists() {
        for (dest, bak) in [(proxy_dest, &proxy_bak), (config_dest, &config_bak)] {
            if bak.exists() {
                std::fs::rename(bak, dest).map_err(|e| {
                    format!(
                        "io: cannot restore {} to {}: {e}",
                        bak.display(),
                        dest.display()
                    )
                })?;
            } else if dest.exists() {
                std::fs::remove_file(dest)
                    .map_err(|e| format!("io: cannot remove {}: {e}", dest.display()))?;
            }
        }
        let _ = std::fs::remove_file(marker);
        return Ok(true);
    }

    // Preserve the "refused: orphaned backup without marker" safety invariant when `.flat3d-backup`
    // files exist without our marker file.
    if proxy_bak.exists() || config_bak.exists() {
        return Ok(false);
    }

    // Detect an unjournaled, markerless PE proxy DLL built by this project (`>= 4 KiB` PE carrying
    // embedded `flat3d-` / `sm2vr-sbs` / `FLAT3D_LIVE_CONTROL` signatures) so we never back it up as
    // the user's "original flat DLL".
    if is_our_compiled_proxy_dll(proxy_dest) {
        std::fs::remove_file(proxy_dest)
            .map_err(|e| format!("io: cannot remove orphaned {}: {e}", proxy_dest.display()))?;
        if is_our_generated_ini(config_dest) {
            let _ = std::fs::remove_file(config_dest);
        }
        return Ok(true);
    }
    Ok(false)
}

fn is_our_compiled_proxy_dll(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() < 4096 || meta.len() > 32 * 1024 * 1024 {
        return false;
    }
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    if !bytes.starts_with(b"MZ") {
        return false;
    }
    for sig in [
        &b"flat3d-"[..],
        &b"sm2vr-sbs"[..],
        &b"FLAT3D_LIVE_CONTROL"[..],
        &b"ds2sbs"[..],
        &b"glaciersbs"[..],
        &b"ac7sbs"[..],
    ] {
        if bytes.windows(sig.len()).any(|w| w == sig) {
            return true;
        }
    }
    false
}

fn is_our_generated_ini(path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    text.contains("flat3d")
        || text.contains("[sm2vr_sbs]")
        || text.contains("[decima]")
        || text.contains("[glacier]")
        || text.contains("[mafia]")
        || text.contains("[alters]")
        || text.contains("[ac7]")
}

/// Reverses journaled route files AND sweeps any unjournaled/orphaned proxy files for `game` when
/// switched off before launch (`#553`).
pub fn unstage_route_or_orphans(
    paths: &EnginePaths,
    game: &InstalledGame,
    recipe: &Recipe,
    settings: &RouteSettings,
) {
    let _ = undo::undo_route_changes(&paths.data, &game.key);
    let dir = &game.install_dir;
    match recipe.route_id.as_deref() {
        Some("decima") => {
            let _ = clean_prior_flat3d_stage(
                &dir.join(decima::MARKER_FILENAME),
                &dir.join(decima::PROXY_FILENAME),
                &dir.join(decima::CONFIG_FILENAME),
                decima::BACKUP_SUFFIX,
            );
        }
        Some("sm2vr-sbs") => {
            let _ = clean_prior_flat3d_stage(
                &dir.join(sm2vr::MARKER_FILENAME),
                &dir.join("version.dll"),
                &dir.join(sm2vr::CONFIG_FILENAME),
                sm2vr::BACKUP_SUFFIX,
            );
        }
        Some("glacier") => {
            let sub = settings
                .get("glacier-exe-dir")
                .map(String::as_str)
                .unwrap_or(glacier::DEFAULT_EXE_DIR);
            let t = dir.join(sub);
            let _ = clean_prior_flat3d_stage(
                &t.join(glacier::MARKER_FILENAME),
                &t.join(glacier::PLUGIN_FILENAME),
                &t.join(glacier::CONFIG_FILENAME),
                glacier::BACKUP_SUFFIX,
            );
        }
        Some("mafia") => {
            let sub = settings
                .get("mafia-exe-dir")
                .map(String::as_str)
                .unwrap_or(mafia::DEFAULT_EXE_DIR);
            let t = dir.join(sub);
            let _ = clean_prior_flat3d_stage(
                &t.join(mafia::MARKER_FILENAME),
                &t.join(mafia::PLUGIN_FILENAME),
                &t.join(mafia::CONFIG_FILENAME),
                mafia::BACKUP_SUFFIX,
            );
        }
        Some("alters") => {
            let sub = settings
                .get("alters-exe-dir")
                .map(String::as_str)
                .unwrap_or(alters::DEFAULT_EXE_DIR);
            let t = dir.join(sub);
            let _ = clean_prior_flat3d_stage(
                &t.join(alters::MARKER_FILENAME),
                &t.join(alters::PLUGIN_FILENAME),
                &t.join(alters::CONFIG_FILENAME),
                alters::BACKUP_SUFFIX,
            );
        }
        Some("ac7-sbs") => {
            let _ = clean_prior_flat3d_stage(
                &dir.join(ac7::MARKER_FILENAME),
                &dir.join(ac7::PROXY_FILENAME),
                &dir.join(ac7::CONFIG_FILENAME),
                ac7::BACKUP_SUFFIX,
            );
        }
        _ => {}
    }
}

/// Unified per-game `3D` switch handler shared across Desktop Mode (`crates/app`) and the CLI /
/// Decky QAM (`flat3d-inject switch set <appid> on|off`, `#553`, ruling 80):
/// 1. Persists status-aware `game-off` / `game-on` in `~/.config/flat3d/settings`.
/// 2. Updates `stereo-3d` in `<data>/live/steam-<appid>.txt` so a running stereo session responds
///    within `<= 1 s`.
/// 3. When the game is **not** currently running and is installed on disk:
///    - On `true`: optionally attaches `flat3d-run %command%` in Steam (`sync_steam`) and stages
///      route files best-effort.
///    - On `false`: unstages route files and orphaned proxy DLLs immediately so flat 2D launches
///      are guaranteed.
pub fn set_game_switch(
    paths: &EnginePaths,
    runner: &mut dyn CommandRunner,
    appid: u32,
    on: bool,
    sync_steam: bool,
) -> Result<api::SwitchState, ApiError> {
    let key = StoreKey::Steam(appid);
    let recipe_pair = recipes::find_recipe(&paths.recipe_dirs, &key)
        .ok()
        .flatten()
        .and_then(|(_, text)| {
            let rec = recipes::parse_recipe_keyed(key.clone(), &text).ok()?;
            recipes::check_recipe(&rec).ok()?;
            let rs = recipes::route_settings(&text);
            Some((rec, rs))
        });
    let status = recipe_pair.as_ref().map(|(r, _)| r.status.as_str());

    let settings_path = paths.settings();
    let mut sw =
        crate::switches::read_settings(&settings_path).map_err(|e| ApiError::new("io", &e))?;
    sw.set_game_for_status(appid, on, status);
    crate::switches::write_settings(&settings_path, &sw)
        .map_err(|e| ApiError::new("io", &e.to_string()))?;

    if let Some((recipe, route_settings)) = &recipe_pair {
        let _ = crate::live_control::set(paths, &key, None, Some(on), Some(true));
        let is_running = if sync_steam {
            crate::steam::cef::running_steam_appids(paths).contains(&appid)
        } else {
            crate::face::desktop::active_game_running(paths)
        };
        if !is_running {
            if let Ok(games) = STEAM_STORE.installed_games(paths) {
                if let Some(installed) = games.into_iter().find(|g| g.key == key) {
                    if on {
                        if sync_steam {
                            let _ =
                                crate::steam::cef::sync_steam_launch_options(paths, appid, true);
                        }
                        let _ = ensure_applied(&installed, recipe, route_settings, paths, runner);
                    } else {
                        unstage_route_or_orphans(paths, &installed, recipe, route_settings);
                    }
                }
            }
        }
    }

    Ok(api::SwitchState {
        appid,
        on: sw.game_on_for_status(appid, status),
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
