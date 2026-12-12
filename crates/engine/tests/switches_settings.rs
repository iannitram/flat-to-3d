use flat3d_inject::switches::{parse_settings, settings_text, Settings};

#[test]
fn everything_is_on_by_default() {
    let s = Settings::default();
    assert!(s.off.is_empty());
    assert!(s.game_on(2075800));
}

#[test]
fn off_games_are_listed_in_order_and_legacy_lines_are_ignored() {
    let mut s = Settings::default();
    s.set_game(502500, false);
    s.set_game(100, false);
    assert_eq!(
        settings_text(&s),
        "flat3d-settings 1\ngame-off\t100\ngame-off\t502500\n"
    );
    assert_eq!(parse_settings(&settings_text(&s)), s);

    let legacy = "flat3d-settings 1\nauto-3d\toff\ntunnel\ton\ngame-off\t42\n";
    let parsed = parse_settings(legacy);
    assert!(!parsed.game_on(42));
    assert_eq!(settings_text(&parsed), "flat3d-settings 1\ngame-off\t42\n");
}
