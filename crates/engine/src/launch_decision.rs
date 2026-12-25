//! Single pure decision gate choosing *"3D with this route, or flat for this reason"* (`#432`,
//! `#433`, `#434`, rulings 74 & 77, `SPEC.md` M9, M30, M40).
//!
//! # Architectural Role
//! Prior to `A1` / `X3`, four call sites independently evaluated subsets of recipe safety,
//! readiness tier, route lookup, per-game 3D switches, and display mode:
//! - [`crate::wrapper`] (`flat3d-run %command%` launch planning and run records),
//! - [`crate::injectors::check_injectable`] (`flat3d-inject inject <appid>` safety/readiness gate),
//! - [`crate::face::rows`] (`GameRow::plays_3d` and `GameRow::flat_reason` in both UI faces), and
//! - [`crate::face::collection`] (`"3D Ready"` Steam library collection membership).
//!
//! [`decide`] consolidates all four checks into **one pure function** taking `(GlassesState,
//! switch_on, Option<&Recipe>)` with zero filesystem or IPC reads, resolving routes strictly by
//! the recipe's exact `route:` identifier (`recipe.route_id`, never `stereo-route`), and
//! [`FlatReason`] owns **all** machine-readable reason codes, human-facing UI/log wording, and
//! `inject` refusal messages in one module so explanations never drift across Desktop Mode, Decky,
//! `run.log`, and CLI commands.
//!
//! # Blocker Precedence Order
//! [`decide`] evaluates preconditions from static game/recipe support to user preference to live
//! hardware state:
//! 1. [`FlatReason::NoRecipe`] (`recipe` is `None`)
//! 2. [`FlatReason::NotSafe`] (`recipe.safe != "yes"`)
//! 3. [`FlatReason::NotWorksNow`] (`recipe.status != "works-now"`)
//! 4. [`FlatReason::NoRoute`] (`recipe.route_id` is `None` or unknown in
//!    [`crate::injectors::ROUTES`])
//! 5. [`FlatReason::SwitchOff`] (`!switch_on`)
//! 6. [`FlatReason::GlassesNotConnected`] (`glasses == GlassesState::NotConnected`)
//! 7. [`FlatReason::GlassesNormalMode`] (`glasses == GlassesState::Normal`)
//! 8. [`LaunchDecision::ThreeD`] (`glasses == GlassesState::ThreeD`, carrying the resolved route
//!    identifier)
//!
//! Ordering static recipe gates ahead of transient glasses state ensures an unverified or
//! recipe-less title always displays `"No recipe yet"` or `"Status is Needs a build"` in the UI
//! even when the glasses are unplugged or in `1920x1080` normal mode.

use crate::api::GlassesState;
use crate::injectors::{find_route_in, RouteHandler, ROUTES};
use crate::recipes::Recipe;
use crate::status::status_label;

/// Ordered machine-readable reason codes emitted by [`FlatReason::code`].
pub const DECISION_FLAT_CODES: [&str; 7] = [
    "no-recipe",
    "not-safe",
    "not-works-now",
    "no-route",
    "game-switch-off",
    "glasses-not-connected",
    "glasses-normal-mode",
];

/// Outcome of [`decide`]: either engage Full-SBS 3D with a concrete registered route identifier or
/// run flat for a typed [`FlatReason`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchDecision {
    /// Engage stereoscopic Full-SBS (`3840x1080`) 3D injection using `route`.
    ThreeD {
        /// Exact route identifier resolved from the recipe's `route:` declaration (e.g. `"uevr"`,
        /// `"geo11"`, or `"aw2"`).
        route: String,
    },
    /// Launch or classify the game as standard 2D flat play for `reason`.
    Flat {
        /// Highest-priority blocker explaining why Full-SBS 3D is not active.
        reason: FlatReason,
    },
}

/// Typed explanation for why [`decide`] chose a flat launch instead of Full-SBS 3D.
///
/// Variants follow strict static-to-dynamic precedence so UI badges, `run.log` entries, active
/// `runs/run-<pid>.txt` records, and `inject` refusals report the most fundamental blocker first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlatReason {
    /// No validated `.recipe` file exists for this game.
    NoRecipe,
    /// Recipe's `stereo-safe` value is not `"yes"` (anti-cheat or online safety blocker).
    NotSafe {
        /// Raw `stereo-safe` value from the recipe (for example `"no"` or `"offline"`).
        safe: String,
    },
    /// Recipe's `stereo-status` tier is not yet `"works-now"`.
    NotWorksNow {
        /// Raw `stereo-status` token from the recipe (for example `"build"` or `"likely"`).
        status: String,
    },
    /// Recipe omits `route:` or names a `route:` id not registered in the active route table.
    NoRoute {
        /// Raw `route:` identifier from the recipe, or `"none"` when `route:` is absent.
        route: String,
    },
    /// The user turned off this game's per-game 3D switch in `~/.config/flat3d/settings`.
    SwitchOff,
    /// No supported stereoscopic glasses are connected on any DRM connector.
    GlassesNotConnected,
    /// Glasses are connected in standard 2D mode (`1920x1080`) rather than `3840x1080` 3D mode.
    GlassesNormalMode,
}

impl FlatReason {
    /// Compact machine-readable token recorded in `runs/run-<pid>.txt` (`reason\t<code>`).
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoRecipe => "no-recipe",
            Self::NotSafe { .. } => "not-safe",
            Self::NotWorksNow { .. } => "not-works-now",
            Self::NoRoute { .. } => "no-route",
            Self::SwitchOff => "game-switch-off",
            Self::GlassesNotConnected => "glasses-not-connected",
            Self::GlassesNormalMode => "glasses-normal-mode",
        }
    }

    /// Human-facing explanation displayed in `GameRow.flat_reason` (Desktop Mode and Decky) and
    /// logged by `flat3d-run` to `~/.local/state/flat3d/run.log`.
    pub fn ui_reason(&self) -> String {
        match self {
            Self::NoRecipe => "No recipe yet".to_string(),
            Self::NotSafe { .. } => "Not safe to inject".to_string(),
            Self::NotWorksNow { status } => format!("Status is {}", status_label(status)),
            Self::NoRoute { .. } => "No stereo route".to_string(),
            Self::SwitchOff => "3D switch is off".to_string(),
            Self::GlassesNotConnected => "Glasses are not connected".to_string(),
            Self::GlassesNormalMode => "Glasses are in normal mode (switch to 3D mode)".to_string(),
        }
    }

    /// Detailed refusal diagnostic returned by [`crate::injectors::check_injectable`] when
    /// `flat3d-inject inject` refuses to stage a recipe for `game_name`.
    pub fn inject_refusal(&self, game_name: &str) -> String {
        match self {
            Self::NotSafe { safe } => {
                format!("{game_name} is not safe to inject (stereo-safe is \"{safe}\")")
            }
            Self::NotWorksNow { status } => {
                format!("{game_name} is not works-now (stereo-status is \"{status}\")")
            }
            Self::NoRoute { route } => {
                format!("{game_name} has no stereo route (route is \"{route}\")")
            }
            Self::NoRecipe => format!("{game_name} has no recipe"),
            Self::SwitchOff => format!("{game_name} has its 3D switch turned off"),
            Self::GlassesNotConnected => format!("{game_name}: glasses are not connected"),
            Self::GlassesNormalMode => {
                format!("{game_name}: glasses are in normal mode (switch to 3D mode)")
            }
        }
    }

    /// Maps a rendered [`Self::ui_reason`] phrase back to its canonical [`Self::code`] token so
    /// [`crate::wrapper::record_text`] derives run-record reason codes without duplicating any
    /// wording literals outside this module.
    pub fn code_from_ui_reason(text: &str) -> Option<&'static str> {
        match text {
            "No recipe yet" => Some("no-recipe"),
            "Not safe to inject" => Some("not-safe"),
            "No stereo route" => Some("no-route"),
            "3D switch is off" => Some("game-switch-off"),
            "Glasses are not connected" => Some("glasses-not-connected"),
            "Glasses are in normal mode (switch to 3D mode)" => Some("glasses-normal-mode"),
            _ if text.starts_with("Status is ") => Some("not-works-now"),
            _ => None,
        }
    }
}

/// Pure launch policy deciding whether a game runs in Full-SBS 3D or flat 2D mode against the
/// built-in [`ROUTES`] registry.
///
/// Shared by `flat3d-run` ([`crate::wrapper::plan`]), `flat3d-inject inject`
/// ([`crate::injectors::check_injectable`]), UI library rows ([`crate::face::rows::game_rows`]),
/// and Steam's `"3D Ready"` collection ([`crate::face::collection::three_d_ready_appids`]).
pub fn decide(glasses: GlassesState, switch_on: bool, recipe: Option<&Recipe>) -> LaunchDecision {
    decide_with_routes(ROUTES, glasses, switch_on, recipe)
}

/// Status- and opt-in-aware launch policy (ruling 80): allows an `In-progress` (`build`) recipe
/// with a registered route (and no unpinned `TBD-at-pin` artifacts) to launch in 3D when the user
/// has explicitly turned its 3D switch on (`settings.explicit_opt_in(appid)`).
pub fn decide_for_settings(
    glasses: GlassesState,
    settings: &crate::switches::Settings,
    appid: u32,
    recipe: Option<&Recipe>,
) -> LaunchDecision {
    let status = recipe.map(|r| r.status.as_str());
    let switch_on = settings.game_on_for_status(appid, status);
    let explicit_opt_in = settings.explicit_opt_in(appid);
    decide_with_opt_in(ROUTES, glasses, switch_on, explicit_opt_in, recipe)
}

/// Like [`decide`], but resolves `recipe.route_id` against a caller-supplied `routes` slice so
/// tests can evaluate custom [`RouteHandler`] implementations without editing `injectors.rs`.
pub fn decide_with_routes(
    routes: &[&dyn RouteHandler],
    glasses: GlassesState,
    switch_on: bool,
    recipe: Option<&Recipe>,
) -> LaunchDecision {
    decide_with_opt_in(routes, glasses, switch_on, false, recipe)
}

/// Core route/status/switch/glasses evaluator supporting explicit opt-in testing of `build`-tier
/// routes when `explicit_opt_in && switch_on` (`#553`, ruling 80).
pub fn decide_with_opt_in(
    routes: &[&dyn RouteHandler],
    glasses: GlassesState,
    switch_on: bool,
    explicit_opt_in: bool,
    recipe: Option<&Recipe>,
) -> LaunchDecision {
    let Some(recipe) = recipe else {
        return LaunchDecision::Flat {
            reason: FlatReason::NoRecipe,
        };
    };
    if recipe.safe != "yes" {
        return LaunchDecision::Flat {
            reason: FlatReason::NotSafe {
                safe: recipe.safe.clone(),
            },
        };
    }
    let handler = recipe
        .route_id
        .as_deref()
        .and_then(|id| find_route_in(routes, id));
    let allow_opt_in_build =
        recipe.status == "build" && explicit_opt_in && switch_on && handler.is_some();
    if recipe.status != "works-now" && !allow_opt_in_build {
        return LaunchDecision::Flat {
            reason: FlatReason::NotWorksNow {
                status: recipe.status.clone(),
            },
        };
    }
    let Some(handler) = handler else {
        return LaunchDecision::Flat {
            reason: FlatReason::NoRoute {
                route: recipe.route_id.clone().unwrap_or_else(|| "none".into()),
            },
        };
    };
    if !switch_on {
        return LaunchDecision::Flat {
            reason: FlatReason::SwitchOff,
        };
    }
    match glasses {
        GlassesState::NotConnected => LaunchDecision::Flat {
            reason: FlatReason::GlassesNotConnected,
        },
        GlassesState::Normal => LaunchDecision::Flat {
            reason: FlatReason::GlassesNormalMode,
        },
        GlassesState::ThreeD => LaunchDecision::ThreeD {
            route: handler.id().to_string(),
        },
    }
}
