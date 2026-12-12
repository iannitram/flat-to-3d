use flat3d_inject::injectors::Route;
use flat3d_inject::recipes::Recipe;
use flat3d_inject::wrapper::{plan, FlatReason, Plan};

fn recipe(route: &str, status: &str, safe: &str) -> Recipe {
    Recipe {
        appid: 2075800,
        name: "Zero Company".into(),
        status: status.into(),
        route: route.into(),
        engine: "Unreal 5.6".into(),
        api: "DX12".into(),
        mod_url: "https://example.com".into(),
        free: "yes".into(),
        safe: safe.into(),
        checked: "2026-11-01".into(),
    }
}

#[test]
fn a_good_launch_is_3d_with_the_recipes_route() {
    let r = recipe("uevr", "works-now", "yes");
    assert_eq!(
        plan(true, true, Some(&r)),
        Plan::ThreeD { route: Route::Uevr }
    );
    let g = recipe("geo-11", "works-now", "yes");
    assert_eq!(
        plan(true, true, Some(&g)),
        Plan::ThreeD {
            route: Route::Geo11
        }
    );
}

#[test]
fn flat_reasons_are_checked_in_order() {
    let r = recipe("uevr", "works-now", "yes");
    assert_eq!(
        plan(true, true, None),
        Plan::Flat {
            reason: FlatReason::NoRecipe
        }
    );
    assert_eq!(
        plan(true, false, Some(&r)),
        Plan::Flat {
            reason: FlatReason::SwitchOff
        }
    );
    assert_eq!(
        plan(false, true, Some(&r)),
        Plan::Flat {
            reason: FlatReason::GlassesNot3d
        }
    );
}
