use flat3d_inject::injectors::geo11::{self, Geo11Settings, Layout};
use flat3d_inject::recipes::RouteSettings;
use flat3d_inject::undo::{record_path, undo_game};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn root(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("geo11")
        .join(name);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn put(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) {
    let path = path.as_ref();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn settings(items: &[(&str, &str)]) -> RouteSettings {
    items
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect::<BTreeMap<_, _>>()
}

fn geo11_overlay(cache: &Path) {
    let version = cache.join("geo11/geo-11_v0.7.12");
    for arch in ["x64", "x32"] {
        put(version.join(arch).join("d3d11.dll"), arch);
        put(version.join(arch).join("nvapi64.dll"), arch);
        put(
            version.join(arch).join("d3dxdm.ini"),
            "direct_mode=sbs\ndm_separation=30\ndm_convergence=1.0\n",
        );
    }
}

fn control(cache: &Path, game: &Path) -> RouteSettings {
    put(
        cache.join("control-fix/d3dx.ini"),
        "[Stereo]\nforce_stereo = 0\n[Device]\n;get_resolution_from = depth_buffer\n",
    );
    put(cache.join("control-fix/d3d11.dll"), "fix");
    put(cache.join("control-fix/ShaderFixes/a-ps.txt"), "shader");
    geo11_overlay(cache);
    put(game.join("Control_DX11.exe"), "exe");
    put(game.join("dxgi.dll"), "old dxgi");
    settings(&[
        ("geo11-fix", "control-fix"),
        ("geo11-exe", "Control_DX11.exe"),
        ("geo11-d3dx", "get_resolution_from=swap_chain"),
        ("geo11-remove-first", "dxgi.dll"),
    ])
}

#[test]
fn d3dxdm_and_layout_formats_are_exact() {
    let d = Geo11Settings::default();
    assert_eq!(
        geo11::d3dxdm_text(&d),
        "direct_mode=sbs\ndm_separation=40\ndm_convergence=2.0\n"
    );
    for (layout, name) in [
        (Layout::Sbs, "sbs"),
        (Layout::Tab, "tab"),
        (Layout::SbsRev, "sbs_reversed"),
        (Layout::TabRev, "tab_reversed"),
    ] {
        assert_eq!(geo11::direct_mode(layout), name);
    }
}

#[test]
fn apply_and_undo_restore_game_tree() {
    let r = root("apply-undo");
    let cache = r.join("cache");
    let game = r.join("game");
    let data = r.join("data");
    let m = control(&cache, &game);
    let (applied, env) = geo11::apply(&cache, &game, 870780, &m).unwrap();
    flat3d_inject::undo::save_record(&data, &applied.record).unwrap();
    assert!(record_path(&data, 870780).exists());
    assert_eq!(
        env.env,
        vec![("WINEDLLOVERRIDES".into(), "d3d11,nvapi64=n,b".into())]
    );
    undo_game(&data, 870780).unwrap();
    assert_eq!(
        fs::read_to_string(game.join("dxgi.dll")).unwrap(),
        "old dxgi"
    );
    assert!(!game.join("d3d11.dll").exists());
}
