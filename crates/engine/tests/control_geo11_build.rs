//! Integration tests for `recipes/870780-control.recipe` (`stereo-status: build` on `route: geo11`,
//! `SPEC M21`, `SPEC M22`, `M40`, `#451`) and transactional Geo-11 staging + `dxgi.dll` backup/undo
//! on a fake *Control Ultimate Edition* (`steam:870780`) installation directory.

use flat3d_inject::api::GlassesState;
use flat3d_inject::injectors::{check_injectable, ensure_applied_in, fetch, find_route, geo11};
use flat3d_inject::launch_decision::{decide, FlatReason, LaunchDecision};
use flat3d_inject::paths::EnginePaths;
use flat3d_inject::recipes::{
    check_route_settings, find_recipe, load_recipes, load_recipes_keyed, route_settings, Recipe,
    StoreKey,
};
use flat3d_inject::steam::Game;
use flat3d_inject::testing::FakeRunner;
use flat3d_inject::undo::{record_path, undo_game};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const CONTROL_APPID: u32 = 870780;

const FAKE_CONTROL_PINS: &str = "\
geo11.fetch: auto
geo11.version: 0.7.12
geo11.url: https://example.invalid/geo-11_v0.7.12.7z
geo11.size: 6548894
geo11.sha256: 1111111111111111111111111111111111111111111111111111111111111111
geo11.license: unstated

control-fix.fetch: auto
control-fix.version: 1.01
control-fix.url: https://example.invalid/Control_3D-VisionReadyFix_1.01.zip
control-fix.size: 3296439
control-fix.sha256: c5da0ef29396a8b819b830ac022a7057d6b9ad9371271e85e67f3a37d43f410d
control-fix.license: unstated
";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn temp_root(label: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("control-geo11-build")
        .join(label);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn write_bytes(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) {
    let path = path.as_ref();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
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
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn shipped_control_recipe_loads_at_build_status_on_geo11_with_valid_settings() {
    let recipes_dir = repo_root().join("recipes");
    let steam_map = load_recipes(&recipes_dir).unwrap();
    let recipe = steam_map
        .get(&CONTROL_APPID)
        .expect("recipes/870780-control.recipe must load under appid 870780");

    assert_eq!(recipe.appid, CONTROL_APPID);
    assert_eq!(recipe.name, "Control Ultimate Edition");
    assert_eq!(recipe.route_id.as_deref(), Some("geo11"));
    assert_eq!(recipe.status, "build");
    assert_eq!(recipe.engine, "northlight");
    assert_eq!(recipe.api, "dx11");
    assert_eq!(
        recipe.mod_url,
        "https://helixmod.blogspot.com/2019/10/control-3d-vision-ready-fix-losti-v100.html"
    );
    assert_eq!(recipe.free, "yes");
    assert_eq!(recipe.safe, "yes");
    assert_eq!(recipe.checked, "2026-12-13");

    let keyed = load_recipes_keyed(&recipes_dir).unwrap();
    assert_eq!(keyed.get(&StoreKey::Steam(CONTROL_APPID)), Some(recipe));

    let (path, raw_text) = find_recipe(&[recipes_dir], &StoreKey::Steam(CONTROL_APPID))
        .unwrap()
        .expect("find_recipe must locate 870780-control.recipe");
    assert_eq!(path.file_name().unwrap(), "870780-control.recipe");

    let settings = route_settings(&raw_text);
    check_route_settings(recipe.route_id.as_deref(), &settings)
        .expect("Control Geo-11 route settings must pass check_route_settings");
    assert_eq!(
        settings.get("geo11-fix").map(String::as_str),
        Some("control-fix")
    );
    assert_eq!(
        settings.get("geo11-exe").map(String::as_str),
        Some("Control_DX11.exe")
    );
    assert_eq!(
        settings.get("geo11-layout").map(String::as_str),
        Some("sbs")
    );
    assert_eq!(
        settings.get("geo11-separation").map(String::as_str),
        Some("40")
    );
    assert_eq!(
        settings.get("geo11-convergence").map(String::as_str),
        Some("2.0")
    );
    assert_eq!(
        settings.get("geo11-remove-first").map(String::as_str),
        Some("dxgi.dll")
    );

    let handler = find_route("geo11").expect("geo11 route handler registered");
    assert_eq!(
        handler.pins_to_fetch(&settings),
        vec!["geo11".to_string(), "control-fix".to_string()]
    );

    // While at `stereo-status: build`, `flat3d-run` launches flat and manual `inject` refuses.
    assert!(check_injectable(recipe)
        .unwrap_err()
        .contains("is not works-now"));
    assert_eq!(
        decide(GlassesState::ThreeD, true, Some(recipe)),
        LaunchDecision::Flat {
            reason: FlatReason::NotWorksNow {
                status: "build".into()
            }
        }
    );
}

#[test]
fn applying_control_geo11_settings_removes_scaler_dxgi_stages_sbs_and_undoes_byte_for_byte() {
    let root = temp_root("apply-and-undo");
    let home = root.join("home");
    let env_map = BTreeMap::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        (
            "XDG_RUNTIME_DIR".to_string(),
            root.join("run").to_string_lossy().into_owned(),
        ),
    ]);
    let paths = EnginePaths::from_env(&env_map, 1000).unwrap();

    // Load exact settings from shipped `recipes/870780-control.recipe`.
    let recipes_dir = repo_root().join("recipes");
    let shipped = load_recipes(&recipes_dir).unwrap();
    let build_recipe = shipped.get(&CONTROL_APPID).unwrap();
    let (_, raw_text) = find_recipe(&[recipes_dir], &StoreKey::Steam(CONTROL_APPID))
        .unwrap()
        .unwrap();
    let settings = route_settings(&raw_text);

    // Seed fake `Control` game root mirroring the observed install layout (`Control_DX11.exe`,
    // `Control_DX12.exe`, `d3d_rmdwin7_f.dll`, `renderer.ini`, and colliding scaler `dxgi.dll`).
    let game_dir = home.join(".local/share/Steam/steamapps/common/Control");
    write_bytes(game_dir.join("Control.exe"), b"launcher-90kb");
    write_bytes(
        game_dir.join("Control_DX11.exe"),
        b"MZ-control-dx11-0b0d1023",
    );
    write_bytes(
        game_dir.join("Control_DX12.exe"),
        b"MZ-control-dx12-northlight",
    );
    write_bytes(
        game_dir.join("d3d_rmdwin7_f.dll"),
        b"MZ-d3d-rmdwin7-8811716b",
    );
    write_bytes(game_dir.join("renderer.ini"), b"{\"m_eAllowHDR\":0}\n");
    write_bytes(
        game_dir.join("dxgi.dll"),
        b"MZ-helixsr-optiscaler-26mb-proxy",
    );
    write_bytes(
        game_dir.join("OptiScaler.ini"),
        b"[Upscalers]\nDx12Upscaler=auto\n",
    );
    let before = tree(&game_dir);

    // Seed unpacked `geo11` (0.7.12) and `control-fix` (1.01) cache directories.
    let pins = fetch::parse_pins(FAKE_CONTROL_PINS);
    let geo11_cache = fetch::cache_dir(&pins["geo11"], &paths);
    write_bytes(
        geo11_cache.join(fetch::MARKER),
        format!("{}\n", pins["geo11"].sha256),
    );
    write_bytes(
        geo11_cache.join("x64/d3d11.dll"),
        b"MZ-geo11-0.7.12-x64-d3d11",
    );
    write_bytes(
        geo11_cache.join("x64/nvapi64.dll"),
        b"MZ-geo11-0.7.12-x64-nvapi64",
    );
    write_bytes(
        geo11_cache.join("x64/d3dxdm.ini"),
        b"direct_mode=katanga\r\ndm_separation=15\r\ndm_convergence=1.2\r\n",
    );
    // Geo-11 0.7.7+ ships an optional `dxgi.dll` early-load shim; `geo11.rs` must never copy it.
    write_bytes(
        geo11_cache.join("Optional/dxgi.dll"),
        b"MZ-geo11-optional-dxgi-never-copied",
    );

    let fix_cache = fetch::cache_dir(&pins["control-fix"], &paths);
    write_bytes(
        fix_cache.join(fetch::MARKER),
        format!("{}\n", pins["control-fix"].sha256),
    );
    write_bytes(fix_cache.join("d3d11.dll"), b"MZ-old-2019-3dmigoto-d3d11");
    write_bytes(
        fix_cache.join("d3dx.ini"),
        b"[Stereo]\r\n;force_stereo=1\r\n[Include]\r\ninclude = ShaderFixes\\Control_ShaderRegEx_Losti.ini\r\n",
    );
    write_bytes(
        fix_cache.join("ShaderFixes/Control_ShaderRegEx_Losti.ini"),
        b"[ShaderRegex_Shadows]\nshader_model = ps_5_0\n",
    );
    write_bytes(
        fix_cache.join("ShaderFixes/6d3b0d226e3088f3-vs_replace.txt"),
        b"// verified matched VS hash in GR #287\n",
    );
    write_bytes(fix_cache.join("README.txt"), b"ignored root readme");

    // 1. Direct `geo11::apply_in` + `undo_game(&paths.data, 870780)` round-trip.
    let (applied, route_env) =
        geo11::apply_in(&paths.cache(), &game_dir, CONTROL_APPID, &settings, &pins).unwrap();
    flat3d_inject::undo::save_record(&paths.data, &applied.record).unwrap();
    assert!(record_path(&paths.data, CONTROL_APPID).is_file());

    // Pre-existing scaler `dxgi.dll` is removed and backed up; Geo-11's optional `dxgi.dll` is not
    // copied, so `WINEDLLOVERRIDES` stays `"d3d11,nvapi64=n,b"`.
    assert!(!game_dir.join("dxgi.dll").exists());
    assert_eq!(
        fs::read(game_dir.join("dxgi.dll.flat3d-backup")).unwrap(),
        b"MZ-helixsr-optiscaler-26mb-proxy"
    );
    assert_eq!(
        route_env.env,
        vec![("WINEDLLOVERRIDES".into(), "d3d11,nvapi64=n,b".into())]
    );

    // Geo-11 `x64/d3d11.dll` wins over the 2019 fix's `d3d11.dll`, `d3dxdm.ini` is patched to SBS
    // (separation=40, convergence=2.0), `d3dx.ini` enables `force_stereo=2`, and `ShaderFixes/` is staged.
    assert_eq!(
        fs::read(game_dir.join("d3d11.dll")).unwrap(),
        b"MZ-geo11-0.7.12-x64-d3d11"
    );
    assert_eq!(
        fs::read(game_dir.join("nvapi64.dll")).unwrap(),
        b"MZ-geo11-0.7.12-x64-nvapi64"
    );
    let d3dxdm = fs::read_to_string(game_dir.join("d3dxdm.ini")).unwrap();
    assert!(d3dxdm.contains("direct_mode=sbs"), "{d3dxdm}");
    assert!(d3dxdm.contains("dm_separation=40"), "{d3dxdm}");
    assert!(d3dxdm.contains("dm_convergence=2.0"), "{d3dxdm}");

    let d3dx = fs::read_to_string(game_dir.join("d3dx.ini")).unwrap();
    assert!(d3dx.contains("force_stereo=2"), "{d3dx}");
    assert!(game_dir
        .join("ShaderFixes/Control_ShaderRegEx_Losti.ini")
        .is_file());
    assert!(game_dir
        .join("ShaderFixes/6d3b0d226e3088f3-vs_replace.txt")
        .is_file());
    assert!(!game_dir.join("README.txt").exists());

    // `undo_game` restores `dxgi.dll` and the entire folder byte-for-byte.
    undo_game(&paths.data, CONTROL_APPID).unwrap();
    assert_eq!(tree(&game_dir), before);

    // 2. End-to-end `ensure_applied_in` (simulating post-G4 `works-now` promotion) + idempotent reuse + undo.
    let works_now_recipe = Recipe {
        status: "works-now".into(),
        ..build_recipe.clone()
    };
    let game = Game {
        appid: CONTROL_APPID,
        name: works_now_recipe.name.clone(),
        install_dir: game_dir.clone(),
    };
    let mut runner = FakeRunner::new();
    let env1 = ensure_applied_in(
        &game,
        &works_now_recipe,
        &settings,
        &paths,
        &mut runner,
        &pins,
    )
    .unwrap();
    let env2 = ensure_applied_in(
        &game,
        &works_now_recipe,
        &settings,
        &paths,
        &mut runner,
        &pins,
    )
    .unwrap();
    assert_eq!(env1, env2);
    assert!(!game_dir.join("dxgi.dll").exists());
    assert!(game_dir.join("d3d11.dll").is_file());

    undo_game(&paths.data, CONTROL_APPID).unwrap();
    assert_eq!(tree(&game_dir), before);
}
