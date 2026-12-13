use flat3d_inject::paths::EnginePaths;
use flat3d_inject::undo;
use std::collections::BTreeMap;
use std::path::PathBuf;

fn env(values: &[(&str, &str)]) -> BTreeMap<String, String> {
    values
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn from_env_uses_xdg_locations_and_source_recipe_first() {
    let p = EnginePaths::from_env(
        &env(&[
            ("HOME", "/h"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("XDG_DATA_HOME", "/data"),
            ("XDG_CACHE_HOME", "/cache"),
            ("FLAT3D_SRC_DIR", "/src"),
            ("FLAT3D_DRM_DIR", "/fake/drm"),
        ]),
        1000,
    )
    .unwrap();
    assert_eq!(p.home, PathBuf::from("/h"));
    assert_eq!(p.uid, 1000);
    assert_eq!(p.state_dir, PathBuf::from("/run/user/1000/flat3d"));
    assert_eq!(p.config, PathBuf::from("/h/.config/flat3d"));
    assert_eq!(p.data, PathBuf::from("/data/flat3d"));
    assert_eq!(p.cache_dir, PathBuf::from("/cache/flat3d"));
    assert_eq!(p.log_dir, PathBuf::from("/h/.local/state/flat3d"));
    assert_eq!(p.bin, PathBuf::from("/h/.local/bin"));
    assert_eq!(
        p.recipe_dirs,
        [
            PathBuf::from("/src/recipes"),
            PathBuf::from("/data/flat3d/recipes")
        ]
    );
    assert_eq!(
        p.display_dirs,
        [
            PathBuf::from("/src/displays"),
            PathBuf::from("/data/flat3d/displays")
        ]
    );
    assert_eq!(
        p.system_dirs,
        [
            PathBuf::from("/src/systems"),
            PathBuf::from("/data/flat3d/systems")
        ]
    );
    assert_eq!(p.drm_dir, PathBuf::from("/fake/drm"));
}

#[test]
fn missing_or_empty_home_is_not_found() {
    assert_eq!(
        EnginePaths::from_env(&BTreeMap::new(), 1).unwrap_err().code,
        "not-found"
    );
    assert_eq!(
        EnginePaths::from_env(&env(&[("HOME", "")]), 1)
            .unwrap_err()
            .code,
        "not-found"
    );
}

#[test]
fn accessors_use_the_frozen_paths() {
    let p = EnginePaths::from_env(
        &env(&[
            ("HOME", "/h"),
            ("XDG_DATA_HOME", "/d"),
            ("XDG_CACHE_HOME", "/c"),
        ]),
        9,
    )
    .unwrap();
    assert_eq!(p.settings(), PathBuf::from("/h/.config/flat3d/settings"));
    assert_eq!(p.run_log(), PathBuf::from("/h/.local/state/flat3d/run.log"));
    assert_eq!(p.cache(), PathBuf::from("/c/flat3d"));
    assert_eq!(p.uevr_cache(), PathBuf::from("/c/flat3d/uevr"));
    assert_eq!(
        undo::record_path(&p.data, 5),
        PathBuf::from("/d/flat3d/undo/5.txt")
    );
    assert_eq!(p.wrapper_bin(), PathBuf::from("/h/.local/bin/flat3d-run"));
    assert_eq!(p.pins(), PathBuf::from("/d/flat3d/pins"));
    assert_eq!(p.display_dirs, [PathBuf::from("/d/flat3d/displays")]);
    assert_eq!(p.drm_dir, PathBuf::from("/sys/class/drm"));
}
