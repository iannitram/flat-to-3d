//! Offline Geo-11 apply, idempotent reuse, and undo round-trip test through `ensure_applied_in`.

use flat3d_inject::injectors::{self, fetch};
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::recipes::{Recipe, RouteSettings};
use flat3d_inject::steam::Game;
use flat3d_inject::testing::FakeRunner;
use flat3d_inject::undo;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[path = "support/uevr_home.rs"]
mod uevr_home;

const GEO11_SHA: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const FIX_SHA: &str = "2222222222222222222222222222222222222222222222222222222222222222";

const FAKE_PINS: &str = "\
geo11.fetch: auto
geo11.version: fixture-geo11-1
geo11.url: https://example.invalid/geo11-fixture.7z
geo11.size: 7
geo11.sha256: 1111111111111111111111111111111111111111111111111111111111111111
geo11.license: unstated

control-fix.fetch: auto
control-fix.version: fixture-fix-1
control-fix.url: https://example.invalid/control-fix-fixture.zip
control-fix.size: 9
control-fix.sha256: 2222222222222222222222222222222222222222222222222222222222222222
control-fix.license: unstated
";

fn recipe() -> Recipe {
    Recipe {
        appid: 2075800,
        name: "Game".into(),
        status: "works-now".into(),
        route_id: Some("geo11".into()),
        route: "geo-11: sbs".into(),
        engine: "custom".into(),
        api: "dx11".into(),
        mod_url: "none".into(),
        free: "yes".into(),
        safe: "yes".into(),
        checked: "2026-11-17".into(),
        depth: Default::default(),
    }
}

fn settings() -> RouteSettings {
    BTreeMap::from([
        ("geo11-exe".into(), "Game.exe".into()),
        ("geo11-fix".into(), "control-fix".into()),
        ("geo11-layout".into(), "sbs".into()),
        ("geo11-separation".into(), "55".into()),
    ])
}

fn write_file(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn seeded(case: &str) -> (EnginePaths, Game, BTreeMap<String, fetch::Pin>) {
    let (_root, p, game) = uevr_home::home(case);
    write_file(&game.install_dir.join("Game.exe"), "exe");
    write_file(&game.install_dir.join("d3d11.dll"), "game d3d11");
    let pins = fetch::parse_pins(FAKE_PINS);

    let geo11 = fetch::cache_dir(&pins["geo11"], &p);
    write_file(&geo11.join(fetch::MARKER), &format!("{GEO11_SHA}\n"));
    write_file(&geo11.join("3Dmigoto/x64/d3d11.dll"), "geo11 d3d11");
    write_file(&geo11.join("3Dmigoto/x64/nvapi64.dll"), "geo11 nvapi64");
    write_file(&geo11.join("3Dmigoto/x64/d3dxdm.ini"), "direct_mode=sbs\n");

    let fix = fetch::cache_dir(&pins["control-fix"], &p);
    write_file(&fix.join(fetch::MARKER), &format!("{FIX_SHA}\n"));
    write_file(&fix.join("d3dx.ini"), "[Stereo]\nforce_stereo=0\n");
    write_file(&fix.join("ShaderFixes/abc-ps.txt"), "shader");

    (p, game, pins)
}

fn tree(dir: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let mut out = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for entry in fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            let rel = path.strip_prefix(dir).unwrap().to_path_buf();
            if path.is_dir() {
                dirs.push(path);
                out.push((rel, None));
            } else {
                out.push((rel, Some(fs::read(&path).unwrap())));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn geo11_fixture_apply_reuse_and_undo_round_trip() {
    let (p, game, pins) = seeded("geo11-fixture-roundtrip");
    let before = tree(&game.install_dir);
    let mut runner = FakeRunner::new();
    let env = injectors::ensure_applied_in(&game, &recipe(), &settings(), &p, &mut runner, &pins)
        .unwrap();
    assert!(runner.ran.is_empty());
    let reused =
        injectors::ensure_applied_in(&game, &recipe(), &settings(), &p, &mut runner, &pins)
            .unwrap();
    assert_eq!(env, reused);
    undo::undo_game(&p.data, game.appid).unwrap();
    assert_eq!(tree(&game.install_dir), before);
}
