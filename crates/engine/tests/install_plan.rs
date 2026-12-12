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
    for r in uninstall_plan(H).removes {
        assert!(
            !r.contains(".config/flat3d") && !r.contains(".local/state"),
            "{r}"
        );
    }
}
