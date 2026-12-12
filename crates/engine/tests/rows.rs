use flat3d_inject::api::Game;
use flat3d_inject::rows::game_rows;
use flat3d_inject::switches::Settings;
use std::collections::BTreeSet;

fn g(appid: u32, name: &str, status: &str, has_recipe: bool) -> Game {
    Game {
        appid,
        name: name.into(),
        install_dir: format!("/g/{appid}"),
        status: status.into(),
        has_recipe,
    }
}
fn games() -> Vec<Game> {
    vec![
        g(3, "Untested One", "untested", false),
        g(2, "Control", "likely", true),
        g(1, "Spider-Man 2", "works-now", true),
    ]
}
fn settings(off: &[u32]) -> Settings {
    Settings {
        off: BTreeSet::from_iter(off.iter().copied()),
    }
}

#[test]
fn rows_are_sorted_with_label_and_colour() {
    let got = game_rows(&games(), "all", &settings(&[]), true);
    assert_eq!(
        got.iter().map(|r| r.appid).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    assert_eq!(
        got.iter()
            .map(|r| r.status_label.as_str())
            .collect::<Vec<_>>(),
        vec!["Works now", "Likely", "Untested"]
    );
}

#[test]
fn only_a_works_now_game_with_a_recipe_a_switch_and_glasses_in_3d_plays_in_3d() {
    let got = game_rows(&games(), "all", &settings(&[]), true);
    assert_eq!(
        got.iter().map(|r| r.plays_3d).collect::<Vec<_>>(),
        vec![true, false, false]
    );
    assert_eq!(got[0].flat_reason, None);
    assert_eq!(got[1].flat_reason, Some("Status is Likely".into()));
    assert_eq!(got[2].flat_reason, Some("No recipe yet".into()));
}

#[test]
fn switch_off_and_glasses_not_3d_report_reasons() {
    let got = game_rows(&games(), "all", &settings(&[1]), true);
    assert_eq!(got[0].flat_reason, Some("3D switch is off".into()));
    let got = game_rows(&games(), "all", &settings(&[]), false);
    assert_eq!(
        got[0].flat_reason,
        Some("Glasses are not in 3D mode".into())
    );
}
