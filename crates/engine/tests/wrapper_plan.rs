//! Policy ordering and route resolution tests for `wrapper::plan` (`#432`, `#433`, `#434`).

use flat3d_inject::api::GlassesState;
use flat3d_inject::recipes::Recipe;
use flat3d_inject::wrapper::{plan, FlatReason, Plan};

fn recipe(route_id: Option<&str>, status: &str, safe: &str) -> Recipe {
    Recipe {
        appid: 2075800,
        name: "Zero Company".into(),
        status: status.into(),
        route_id: route_id.map(str::to_string),
        route: "descriptive text".into(),
        engine: "Unreal 5.6".into(),
        api: "DX12".into(),
        mod_url: "https://example.com".into(),
        free: "yes".into(),
        safe: safe.into(),
        checked: "2026-11-01".into(),
        depth: Default::default(),
    }
}

#[test]
fn a_good_launch_is_3d_with_the_recipes_route() {
    let r = recipe(Some("uevr"), "works-now", "yes");
    assert_eq!(
        plan(GlassesState::ThreeD, true, Some(&r)),
        Plan::ThreeD {
            route: "uevr".into()
        }
    );
    let g = recipe(Some("geo11"), "works-now", "yes");
    assert_eq!(
        plan(GlassesState::ThreeD, true, Some(&g)),
        Plan::ThreeD {
            route: "geo11".into()
        }
    );
}

#[test]
fn flat_reasons_are_checked_in_order() {
    let r = recipe(Some("uevr"), "works-now", "yes");
    assert_eq!(
        plan(GlassesState::NotConnected, false, None),
        Plan::Flat {
            reason: FlatReason::NoRecipe
        }
    );
    assert_eq!(
        plan(
            GlassesState::NotConnected,
            false,
            Some(&recipe(None, "build", "no"))
        ),
        Plan::Flat {
            reason: FlatReason::NotSafe { safe: "no".into() }
        }
    );
    assert_eq!(
        plan(
            GlassesState::NotConnected,
            false,
            Some(&recipe(None, "build", "yes"))
        ),
        Plan::Flat {
            reason: FlatReason::NotWorksNow {
                status: "build".into()
            }
        }
    );
    assert_eq!(
        plan(
            GlassesState::NotConnected,
            false,
            Some(&recipe(None, "works-now", "yes"))
        ),
        Plan::Flat {
            reason: FlatReason::NoRoute {
                route: "none".into()
            }
        }
    );
    assert_eq!(
        plan(GlassesState::NotConnected, false, Some(&r)),
        Plan::Flat {
            reason: FlatReason::SwitchOff
        }
    );
    assert_eq!(
        plan(GlassesState::NotConnected, true, Some(&r)),
        Plan::Flat {
            reason: FlatReason::GlassesNotConnected
        }
    );
    assert_eq!(
        plan(GlassesState::Normal, true, Some(&r)),
        Plan::Flat {
            reason: FlatReason::GlassesNormalMode
        }
    );
}
