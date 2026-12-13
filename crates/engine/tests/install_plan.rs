use flat3d_inject::install::*;

fn p(a: &str, b: &str) -> (String, String) {
    (a.to_string(), b.to_string())
}
const H: &str = "/opt/user-home";

#[test]
fn install_copies_the_two_engine_binaries_and_keeps_user_config_out_of_uninstall() {
    assert_eq!(bin_dir(H), "/opt/user-home/.local/bin");
    let plan = install_plan(H, "/opt/f3d");
    assert_eq!(
        plan.copies,
        vec![
            p(
                "/opt/f3d/flat3d-inject",
                "/opt/user-home/.local/bin/flat3d-inject"
            ),
            p(
                "/opt/f3d/flat3d-run",
                "/opt/user-home/.local/bin/flat3d-run"
            ),
        ]
    );
    assert_eq!(
        plan.dirs,
        vec![
            "/opt/user-home/.local/bin",
            "/opt/user-home/.local/share/flat3d/recipes",
            "/opt/user-home/.local/share/flat3d/displays",
            "/opt/user-home/.local/share/flat3d/systems",
        ]
    );
    assert_eq!(
        plan.trees,
        vec![
            p(
                "/opt/f3d/recipes",
                "/opt/user-home/.local/share/flat3d/recipes"
            ),
            p(
                "/opt/f3d/displays",
                "/opt/user-home/.local/share/flat3d/displays"
            ),
            p(
                "/opt/f3d/systems",
                "/opt/user-home/.local/share/flat3d/systems"
            ),
        ]
    );
    let uninstall = uninstall_plan(H);
    assert_eq!(
        uninstall.launch_records,
        "/opt/user-home/.local/share/flat3d/undo"
    );
    for r in uninstall.removes {
        assert!(
            !r.contains(".config/flat3d") && !r.contains(".local/state"),
            "{r}"
        );
    }
}
