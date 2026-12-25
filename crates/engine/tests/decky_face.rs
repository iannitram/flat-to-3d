//! Contract tests locking the Game Mode Decky TypeScript frontend (`decky/src/engine.ts` and
//! `decky/src/types.ts`) against `flat3d_inject::cli::COMMANDS` and `flat3d_inject::api` (`#439`).

use flat3d_inject::{
    api,
    cli::{self, AnyCommand},
};
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs, path::Path};

fn engine_source() -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../decky/src/engine.ts"))
        .unwrap()
}

fn type_source() -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../decky/src/types.ts"))
        .unwrap()
}

fn sample_argv() -> Vec<(&'static str, Vec<&'static str>, Vec<&'static str>)> {
    vec![
        ("status", vec!["status"], vec!["status"]),
        ("rows", vec!["rows"], vec!["rows"]),
        (
            "rows",
            vec!["rows", "--filter", "works-now"],
            vec!["rows", "--filter"],
        ),
        (
            "setSwitch",
            vec!["switch", "set", "5", "on"],
            vec!["switch", "set", "on"],
        ),
        (
            "setControl",
            vec![
                "control",
                "set",
                "5",
                "--depth",
                "40",
                "--stereo-3d",
                "on",
                "--sbs",
                "off",
            ],
            vec!["control", "set", "--depth", "--stereo-3d", "--sbs"],
        ),
        (
            "setGlassesMode",
            vec!["glasses", "mode", "2d"],
            vec!["glasses", "mode"],
        ),
        (
            "setGlassesMode",
            vec!["glasses", "mode", "3d"],
            vec!["glasses", "mode"],
        ),
        (
            "launch",
            vec![
                "launch",
                "add",
                "--appid",
                "5",
                "--options",
                "%command% -dx11",
            ],
            vec!["launch", "--appid", "--options"],
        ),
        (
            "setGlassesMode",
            vec!["glasses", "mode", "2d"],
            vec!["glasses", "mode"],
        ),
        (
            "setGlassesMode",
            vec!["glasses", "mode", "3d"],
            vec!["glasses", "mode"],
        ),
        (
            "launch",
            vec![
                "launch",
                "remove",
                "--appid",
                "5",
                "--options",
                "%command% -dx11",
            ],
            vec!["launch", "--appid", "--options"],
        ),
        ("doctor", vec!["doctor"], vec!["doctor"]),
        ("collection", vec!["collection"], vec!["collection"]),
        (
            "collection",
            vec!["collection", "--current", "1,2"],
            vec!["collection", "--current"],
        ),
        (
            "logs",
            vec!["logs", "--limit", "500"],
            vec!["logs", "--limit"],
        ),
        ("xray", vec!["xray"], vec!["xray"]),
        (
            "xray",
            vec!["xray", "--appid", "5", "--ceiling-deg", "1.0"],
            vec!["xray", "--appid", "--ceiling-deg"],
        ),
    ]
}

#[test]
fn every_decky_wrapper_is_listed_and_dispatches_with_main_json() {
    let source = engine_source();
    let declared: BTreeSet<String> = source
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let rest = line.strip_prefix("export const ")?;
            let (name, rhs) = rest.split_once('=')?;
            assert!(
                !rhs.contains("\"--json\"") && !rhs.contains("'--json'"),
                "{}: must not pass --json because decky/main.py appends it once",
                name.trim()
            );
            rhs.contains("engine<").then(|| name.trim().to_string())
        })
        .collect();
    let table: BTreeSet<String> = sample_argv()
        .iter()
        .map(|(name, _, _)| (*name).into())
        .collect();
    assert_eq!(declared, table);
    for (name, argv, literals) in sample_argv() {
        let mut command: Vec<String> = argv.iter().map(|s| (*s).into()).collect();
        command.push("--json".into());
        let parsed = cli::parse_any(&command).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert!(matches!(
            parsed.command,
            AnyCommand::View(_)
                | AnyCommand::Switch(_)
                | AnyCommand::Control(_)
                | AnyCommand::Glasses(_)
                | AnyCommand::System(_)
                | AnyCommand::Engine(_)
                | AnyCommand::Doctor(_)
        ));
        assert!(
            cli::COMMANDS
                .iter()
                .any(|spec| spec.id == parsed.command.id()),
            "{name}: id {:?} is not a COMMANDS row",
            parsed.command.id()
        );
        let start = source
            .find(&format!("export const {name} "))
            .unwrap_or_else(|| panic!("{name} not exported"));
        let after = start + "export const ".len();
        let end = source[after..]
            .find("export")
            .map_or(source.len(), |offset| after + offset);
        let line = &source[start..end];
        let mut at = 0;
        for literal in literals {
            let quoted = format!("\"{literal}\"");
            let found = line[at..]
                .find(&quoted)
                .unwrap_or_else(|| panic!("{name} missing {quoted}"));
            at += found + quoted.len();
        }
    }
}

fn keys(value: &Value) -> BTreeSet<String> {
    value.as_object().unwrap().keys().cloned().collect()
}

fn union_literals(type_source: &str, prefix: &str) -> BTreeSet<String> {
    let line = type_source
        .lines()
        .find(|line| line.starts_with(prefix))
        .unwrap_or_else(|| panic!("missing `{prefix}` in decky/src/types.ts"));
    line.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect()
}

#[test]
fn decky_error_codes_and_type_mirrors_match_rust() {
    let type_source = type_source();

    assert_eq!(
        union_literals(&type_source, "export type ErrorCode"),
        api::ERROR_CODES.iter().map(|s| (*s).to_string()).collect()
    );
    assert_eq!(
        union_literals(&type_source, "export type GlassesState"),
        [
            api::GlassesState::NotConnected,
            api::GlassesState::Normal,
            api::GlassesState::ThreeD,
        ]
        .into_iter()
        .map(|state| state.as_str().to_string())
        .collect()
    );
    assert_eq!(
        union_literals(&type_source, "export type ComfortVerdict"),
        [
            api::ComfortVerdict::Comfortable,
            api::ComfortVerdict::NearLimit,
            api::ComfortVerdict::Diverged,
            api::ComfortVerdict::SwappedEyes,
            api::ComfortVerdict::Desynced,
        ]
        .into_iter()
        .map(|v| serde_json::to_value(v)
            .unwrap()
            .as_str()
            .unwrap()
            .to_string())
        .collect()
    );
    assert_eq!(
        union_literals(&type_source, "export type TileZone"),
        [
            api::TileZone::HudPlane,
            api::TileZone::SafeDepth,
            api::TileZone::NearLimit,
            api::TileZone::Diverged,
            api::TileZone::Mismatch,
        ]
        .into_iter()
        .map(|z| serde_json::to_value(z)
            .unwrap()
            .as_str()
            .unwrap()
            .to_string())
        .collect()
    );

    let values = [
        (
            "StatusReport",
            json!(api::StatusReport {
                glasses: "3d".into(),
                message: "ok".into(),
            }),
        ),
        (
            "Game",
            json!(api::Game {
                appid: 1,
                store_key: "steam:1".into(),
                name: "Game".into(),
                install_dir: "/games/Game".into(),
                status: "works-now".into(),
                has_recipe: true,
            }),
        ),
        (
            "Recipe",
            json!(api::Recipe {
                appid: 1,
                name: "Game".into(),
                status: "works-now".into(),
                route: "uevr".into(),
                engine: "Unreal Engine 5".into(),
                api: "dx12".into(),
                mod_url: "none".into(),
                free: "yes".into(),
                safe: "yes".into(),
                checked: "2026-12-12".into(),
            }),
        ),
        (
            "GameRow",
            json!(api::GameRow {
                appid: 1,
                name: "Game".into(),
                status: "works-now".into(),
                status_label: "Works now".into(),
                status_colour: "#2e9e5b".into(),
                has_recipe: true,
                switch_on: true,
                plays_3d: true,
                flat_reason: None,
                depth: 40,
                depth_min: 0,
                depth_max: 100,
                depth_default: 40,
                stereo_3d: true,
                sbs: true,
                control_seq: 1,
            }),
        ),
        (
            "LiveControlState",
            json!(api::LiveControlState {
                store_key: "steam:1".into(),
                depth: 40,
                stereo_3d: true,
                sbs: true,
                seq: 1,
            }),
        ),
        (
            "InjectResult",
            json!(api::InjectResult {
                appid: 1,
                route: "uevr".into(),
                launched: false,
                summary: "prepared".into(),
            }),
        ),
        (
            "UndoResult",
            json!(api::UndoResult {
                appid: 1,
                restored: vec![],
                summary: "clean".into(),
            }),
        ),
        (
            "SwitchState",
            json!(api::SwitchState { appid: 1, on: true }),
        ),
        (
            "LaunchText",
            json!(api::LaunchText {
                options: "x".into()
            }),
        ),
        (
            "CollectionPlan",
            json!(api::CollectionPlan {
                name: "x".into(),
                wanted: vec![],
                add: vec![],
                remove: vec![]
            }),
        ),
        (
            "LogLines",
            json!(api::LogLines {
                lines: vec![],
                text: "".into()
            }),
        ),
        (
            "InstallReport",
            json!(api::InstallReport {
                written: vec![],
                ran: vec![],
                summary: "installed".into(),
            }),
        ),
        (
            "SetupReport",
            json!(api::SetupReport {
                steps: vec![],
                summary: "fetched".into(),
            }),
        ),
        (
            "DoctorCheck",
            json!(api::DoctorCheck {
                name: "x".into(),
                ok: true,
                detail: "ok".into(),
                fix: "".into()
            }),
        ),
        (
            "DoctorReport",
            json!(api::DoctorReport {
                ok: true,
                checks: vec![]
            }),
        ),
        (
            "ApiError",
            json!(api::ApiError {
                code: "io".into(),
                message: "failed".into(),
            }),
        ),
        (
            "XrayReport",
            json!(api::XrayReport {
                source_path: "/tmp/shot.png".into(),
                width: 3840,
                height: 1080,
                grid_cols: 24,
                grid_rows: 14,
                tiles: vec![api::TileZone::SafeDepth],
                p5_px: 0.0,
                p50_px: 10.0,
                p95_px: 20.0,
                max_far_px: 22.0,
                hud_disparity_px: 0.2,
                hud_aligned: true,
                eyes_swapped: false,
                lr_sync_score: 0.98,
                ceiling_deg: 1.0,
                ceiling_px: 33.7,
                verdict: api::ComfortVerdict::Comfortable,
                recommended_depth: Some(40),
            }),
        ),
    ];

    let declared_interfaces: BTreeSet<String> = type_source
        .lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("export interface ")?;
            Some(rest.split_whitespace().next()?.to_string())
        })
        .collect();
    let expected_interfaces: BTreeSet<String> =
        values.iter().map(|(name, _)| (*name).to_string()).collect();
    assert_eq!(declared_interfaces, expected_interfaces);

    for (name, sample) in values {
        let prefix = format!("export interface {name} {{");
        let declaration = type_source
            .split_once(&prefix)
            .unwrap_or_else(|| panic!("missing {name}"))
            .1
            .split('}')
            .next()
            .unwrap();
        let mirror: BTreeSet<String> = declaration
            .split(';')
            .filter_map(|field| {
                field
                    .trim()
                    .split_once(':')
                    .map(|(key, _)| key.trim().trim_end_matches('?').to_string())
            })
            .collect();
        let rust_keys = keys(&sample);
        assert_eq!(mirror, rust_keys, "{name}");
    }
}
