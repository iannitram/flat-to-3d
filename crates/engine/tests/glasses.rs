//! Stereoscopic `.display` profiles and stateless `/sys/class/drm` glasses detection (`#431`, M35).

use flat3d_inject::api::GlassesState;
use flat3d_inject::glasses::{
    detect, detect_in_paths, load_all_displays, load_displays, parse_display, parse_edid,
    DisplayError, DisplayProfile, DrmReader, EdidError, SysfsDrmReader, EDID_BLOCK_LEN,
};
use flat3d_inject::paths::EnginePaths;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn evidence_dir() -> PathBuf {
    repo_root().join("docs/notes/evidence/2026-12-06-glasses")
}

fn read_hex_bytes(path: &Path) -> Vec<u8> {
    let hex: String = fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    assert_eq!(hex.len() % 2, 0);
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

fn read_modes_file(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

fn shipped_xreal_profile() -> DisplayProfile {
    let profiles = load_displays(&repo_root().join("displays"))
        .unwrap_or_else(|e| panic!("displays/*.display failed to load: {e}"));
    profiles
        .get("xreal-one-pro")
        .expect("displays/xreal-one-pro.display")
        .clone()
}

/// Synthesizes a valid 128-byte VESA base EDID block for non-Xreal displays (such as an internal
/// laptop `eDP-1` panel or an external desktop monitor) with a valid header and 0-modulo-256
/// checksum.
fn build_synthetic_edid(
    vendor: [u8; 3],
    product: u16,
    monitor_name: &str,
    width: u16,
    height: u16,
    pixel_clock_10khz: u16,
) -> Vec<u8> {
    let mut block = vec![0u8; EDID_BLOCK_LEN];
    block[0..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
    let c0 = u16::from(vendor[0] - b'A' + 1) & 0x1f;
    let c1 = u16::from(vendor[1] - b'A' + 1) & 0x1f;
    let c2 = u16::from(vendor[2] - b'A' + 1) & 0x1f;
    let mfg = (c0 << 10) | (c1 << 5) | c2;
    block[8..10].copy_from_slice(&mfg.to_be_bytes());
    block[10..12].copy_from_slice(&product.to_le_bytes());
    block[16] = 10;
    block[17] = 35; // 2025
    block[18] = 1;
    block[19] = 4;

    // Descriptor 0 (offset 54): Detailed Timing Descriptor.
    let h_blank: u16 = 160;
    let v_blank: u16 = 45;
    block[54..56].copy_from_slice(&pixel_clock_10khz.to_le_bytes());
    block[56] = (width & 0xff) as u8;
    block[57] = (h_blank & 0xff) as u8;
    block[58] = (((width >> 8) as u8 & 0x0f) << 4) | ((h_blank >> 8) as u8 & 0x0f);
    block[59] = (height & 0xff) as u8;
    block[60] = (v_blank & 0xff) as u8;
    block[61] = (((height >> 8) as u8 & 0x0f) << 4) | ((v_blank >> 8) as u8 & 0x0f);

    // Descriptor 1 (offset 72): Monitor Name (`0xFC`).
    block[72..77].copy_from_slice(&[0x00, 0x00, 0x00, 0xfc, 0x00]);
    let name_bytes = monitor_name.as_bytes();
    let copy_len = name_bytes.len().min(12);
    block[77..77 + copy_len].copy_from_slice(&name_bytes[..copy_len]);
    if copy_len < 13 {
        block[77 + copy_len] = 0x0a;
    }

    let sum_127: u8 = block[..127].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    block[127] = 0u8.wrapping_sub(sum_127);
    block
}

struct MockConnector {
    status: Result<String, io::ErrorKind>,
    edid: Result<Vec<u8>, io::ErrorKind>,
    modes: Result<Vec<String>, io::ErrorKind>,
}

impl MockConnector {
    fn connected(edid: Vec<u8>, modes: Vec<String>) -> Self {
        Self {
            status: Ok("connected".to_string()),
            edid: Ok(edid),
            modes: Ok(modes),
        }
    }

    fn disconnected() -> Self {
        Self {
            status: Ok("disconnected".to_string()),
            edid: Ok(Vec::new()),
            modes: Ok(Vec::new()),
        }
    }
}

#[derive(Default)]
struct FakeDrm {
    root_error: Option<io::ErrorKind>,
    ports: BTreeMap<String, MockConnector>,
}

impl FakeDrm {
    fn with_port(mut self, name: &str, port: MockConnector) -> Self {
        self.ports.insert(name.to_string(), port);
        self
    }
}

impl DrmReader for FakeDrm {
    fn connectors(&self) -> io::Result<Vec<String>> {
        if let Some(kind) = self.root_error {
            return Err(io::Error::new(kind, "mock DRM root error"));
        }
        Ok(self.ports.keys().cloned().collect())
    }

    fn status(&self, connector: &str) -> io::Result<String> {
        let port = self
            .ports
            .get(connector)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such connector"))?;
        port.status
            .clone()
            .map_err(|kind| io::Error::new(kind, "mock status error"))
    }

    fn edid(&self, connector: &str) -> io::Result<Vec<u8>> {
        let port = self
            .ports
            .get(connector)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such connector"))?;
        port.edid
            .clone()
            .map_err(|kind| io::Error::new(kind, "mock edid error"))
    }

    fn modes(&self, connector: &str) -> io::Result<Vec<String>> {
        let port = self
            .ports
            .get(connector)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such connector"))?;
        port.modes
            .clone()
            .map_err(|kind| io::Error::new(kind, "mock modes error"))
    }
}

#[test]
fn glasses_state_wire_contract_matches_api_spec() {
    for (variant, token, is_3d) in [
        (GlassesState::NotConnected, "not-connected", false),
        (GlassesState::Normal, "normal", false),
        (GlassesState::ThreeD, "3d", true),
    ] {
        assert_eq!(variant.as_str(), token);
        assert_eq!(variant.is_3d(), is_3d);
        let json = serde_json::to_string(&variant).unwrap();
        assert_eq!(json, format!("\"{token}\""));
        let round: GlassesState = serde_json::from_str(&json).unwrap();
        assert_eq!(round, variant);
    }
}

#[test]
fn repo_ships_xreal_one_pro_display_profile_with_expected_fields_and_known_problems() {
    let profile = shipped_xreal_profile();
    assert_eq!(profile.id, "xreal-one-pro");
    assert_eq!(profile.name, "Xreal One Pro");
    assert_eq!(profile.edid_vendor, *b"MRG");
    assert_eq!(profile.edid_vendor_str(), "MRG");
    assert_eq!(profile.edid_product, 0x4100);
    assert_eq!(profile.edid_name, "XREAL One Pro");
    assert_eq!(profile.panel_width, 1920);
    assert_eq!(profile.panel_height, 1080);
    assert_eq!(profile.sbs_width, 3840);
    assert_eq!(profile.sbs_height, 1080);
    assert_eq!(profile.sbs_refresh_rate, 60);
    assert_eq!(
        profile.extra.get("usb-id").map(String::as_str),
        Some("3318:0436")
    );
    assert_eq!(profile.problems.len(), 3);
    assert_eq!(profile.problems[0].id, "half-sbs-edid-ambiguous");
    assert!(!profile.problems[0].is_open());
    assert_eq!(profile.problems[1].id, "kde-x11-scale-125");
    assert!(profile.problems[1].is_open());
    assert_eq!(profile.problems[2].id, "gamescope-mode-switch-unverified");
    assert!(profile.problems[2].is_open());
}

#[test]
fn detects_not_connected_normal_and_3d_from_captured_hardware_evidence() {
    let profile = shipped_xreal_profile();
    let profiles = [profile];
    let ev = evidence_dir();

    // 1. NotConnected: empty DRM or disconnected port during 1.87s hotplug transition.
    let empty_report = detect(&FakeDrm::default(), &profiles);
    assert_eq!(empty_report.state, GlassesState::NotConnected);
    assert!(empty_report.connector.is_none());
    assert!(empty_report.profile.is_none());
    assert_eq!(empty_report.to_status_report().glasses, "not-connected");

    let disconnected_drm =
        FakeDrm::default().with_port("card0-DP-1", MockConnector::disconnected());
    assert_eq!(
        detect(&disconnected_drm, &profiles).state,
        GlassesState::NotConnected
    );

    // 2. Normal 2D mode (`normal-mode.edid.hex` + `normal-mode.modes.txt`).
    let normal_edid = read_hex_bytes(&ev.join("normal-mode.edid.hex"));
    let normal_modes = read_modes_file(&ev.join("normal-mode.modes.txt"));
    let parsed_normal = parse_edid(&normal_edid).expect("valid normal-mode EDID");
    assert_eq!(parsed_normal.vendor_str(), "MRG");
    assert_eq!(parsed_normal.product_code, 0x4100);
    assert_eq!(parsed_normal.monitor_name.as_deref(), Some("XREAL One Pro"));

    let normal_drm = FakeDrm::default().with_port(
        "card0-DP-1",
        MockConnector::connected(normal_edid.clone(), normal_modes),
    );
    let normal_report = detect(&normal_drm, &profiles);
    assert_eq!(normal_report.state, GlassesState::Normal);
    assert_eq!(normal_report.connector.as_deref(), Some("card0-DP-1"));
    assert_eq!(
        normal_report.profile.as_ref().map(|p| p.id.as_str()),
        Some("xreal-one-pro")
    );
    assert_eq!(normal_report.to_status_report().glasses, "normal");

    // 3. Full-SBS 3D mode (`3d-mode.edid.hex` + `3d-mode.modes.txt`).
    let sbs_edid = read_hex_bytes(&ev.join("3d-mode.edid.hex"));
    let sbs_modes = read_modes_file(&ev.join("3d-mode.modes.txt"));
    let parsed_sbs = parse_edid(&sbs_edid).expect("valid 3d-mode EDID");
    assert_eq!(parsed_sbs.timings.len(), 1);
    assert_eq!(parsed_sbs.timings[0].width, 3840);
    assert_eq!(parsed_sbs.timings[0].height, 1080);
    assert_eq!(parsed_sbs.timings[0].pixel_clock_khz, 297_000);
    assert_eq!(parsed_sbs.timings[0].refresh_hz(), 60);

    let sbs_drm = FakeDrm::default().with_port(
        "card0-DP-1",
        MockConnector::connected(sbs_edid, sbs_modes.clone()),
    );
    let sbs_report = detect(&sbs_drm, &profiles);
    assert_eq!(sbs_report.state, GlassesState::ThreeD);
    assert_eq!(sbs_report.connector.as_deref(), Some("card0-DP-1"));
    assert_eq!(sbs_report.to_status_report().glasses, "3d");

    // Fallback: sysfs `modes` reporting `3840x1080` even if EDID DTDs only listed 1920x1080.
    let modes_fallback_drm = FakeDrm::default().with_port(
        "card0-DP-1",
        MockConnector::connected(normal_edid, sbs_modes),
    );
    assert_eq!(
        detect(&modes_fallback_drm, &profiles).state,
        GlassesState::ThreeD
    );
}

#[test]
fn unknown_internal_and_external_displays_do_not_false_match() {
    let profiles = [shipped_xreal_profile()];
    let ev = evidence_dir();

    // Internal laptop eDP-1 (BOE 0x095F, 1920x1200) and external 3840x1080 ultrawide monitor
    // (DEL 0xA0B5 "DELL U2720Q", deliberately matching 3840x1080 dimensions to prove vendor/name
    // gating).
    let edp_edid = build_synthetic_edid(*b"BOE", 0x095f, "NV156FHM", 1920, 1200, 15_400);
    let dell_edid = build_synthetic_edid(*b"DEL", 0xa0b5, "DELL U2720Q", 3840, 1080, 29_700);
    assert!(parse_edid(&edp_edid).is_ok());
    assert!(parse_edid(&dell_edid).is_ok());

    let only_monitors = FakeDrm::default()
        .with_port(
            "card0-eDP-1",
            MockConnector::connected(edp_edid.clone(), vec!["1920x1200".into()]),
        )
        .with_port(
            "card0-HDMI-A-1",
            MockConnector::connected(dell_edid.clone(), vec!["3840x1080".into()]),
        );
    let report = detect(&only_monitors, &profiles);
    assert_eq!(report.state, GlassesState::NotConnected);
    assert!(report.profile.is_none());

    // Plugging Xreal One Pro into card0-DP-2 alongside both monitors detects Xreal One Pro!
    let with_glasses = only_monitors.with_port(
        "card0-DP-2",
        MockConnector::connected(
            read_hex_bytes(&ev.join("3d-mode.edid.hex")),
            read_modes_file(&ev.join("3d-mode.modes.txt")),
        ),
    );
    let matched = detect(&with_glasses, &profiles);
    assert_eq!(matched.state, GlassesState::ThreeD);
    assert_eq!(matched.connector.as_deref(), Some("card0-DP-2"));
}

#[test]
fn unreadable_connectors_and_truncated_edids_are_skipped_without_failing() {
    let profiles = [shipped_xreal_profile()];
    let ev = evidence_dir();
    let normal_edid = read_hex_bytes(&ev.join("normal-mode.edid.hex"));
    let normal_modes = read_modes_file(&ev.join("normal-mode.modes.txt"));

    assert_eq!(parse_edid(&normal_edid[..64]), Err(EdidError::TooShort));
    assert_eq!(parse_edid(&[0u8; 128]), Err(EdidError::BadHeader));
    let mut bad_checksum = normal_edid.clone();
    bad_checksum[127] ^= 0x01;
    assert_eq!(parse_edid(&bad_checksum), Err(EdidError::BadChecksum));

    let drm = FakeDrm::default()
        // Connector 1: PermissionDenied reading status.
        .with_port(
            "card0-DP-1",
            MockConnector {
                status: Err(io::ErrorKind::PermissionDenied),
                edid: Ok(normal_edid.clone()),
                modes: Ok(normal_modes.clone()),
            },
        )
        // Connector 2: PermissionDenied reading edid.
        .with_port(
            "card0-DP-2",
            MockConnector {
                status: Ok("connected".into()),
                edid: Err(io::ErrorKind::PermissionDenied),
                modes: Ok(normal_modes.clone()),
            },
        )
        // Connector 3: Truncated 40-byte EDID.
        .with_port(
            "card0-DP-3",
            MockConnector::connected(normal_edid[..40].to_vec(), normal_modes.clone()),
        )
        // Connector 4: Valid Xreal One Pro (even with unreadable `modes` sysfs file).
        .with_port(
            "card0-DP-4",
            MockConnector {
                status: Ok("connected".into()),
                edid: Ok(normal_edid),
                modes: Err(io::ErrorKind::PermissionDenied),
            },
        );

    let report = detect(&drm, &profiles);
    assert_eq!(report.state, GlassesState::Normal);
    assert_eq!(report.connector.as_deref(), Some("card0-DP-4"));

    // Unreadable DRM root degrades cleanly to NotConnected.
    let broken_root = FakeDrm {
        root_error: Some(io::ErrorKind::PermissionDenied),
        ports: BTreeMap::new(),
    };
    let root_report = detect(&broken_root, &profiles);
    assert_eq!(root_report.state, GlassesState::NotConnected);
}

#[test]
fn sysfs_drm_reader_and_detect_in_paths_work_end_to_end() {
    let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("glasses-sysfs");
    let _ = fs::remove_dir_all(&tmp);
    let missing_reader = SysfsDrmReader::new(tmp.join("does-not-exist"));
    assert_eq!(missing_reader.connectors().unwrap(), Vec::<String>::new());

    let drm_root = tmp.join("drm");
    for non_port in ["card0", "renderD128"] {
        fs::create_dir_all(drm_root.join(non_port)).unwrap();
    }
    fs::write(drm_root.join("version"), "drm 1.1.0\n").unwrap();

    let edp = drm_root.join("card0-eDP-1");
    fs::create_dir_all(&edp).unwrap();
    fs::write(edp.join("status"), "connected\n").unwrap();
    fs::write(
        edp.join("edid"),
        build_synthetic_edid(*b"BOE", 0x095f, "INTERNAL", 1920, 1200, 15_400),
    )
    .unwrap();
    fs::write(edp.join("modes"), "1920x1200\n").unwrap();

    let dp1 = drm_root.join("card0-DP-1");
    fs::create_dir_all(&dp1).unwrap();
    fs::write(dp1.join("status"), "connected\n").unwrap();
    let ev = evidence_dir();
    fs::write(
        dp1.join("edid"),
        read_hex_bytes(&ev.join("3d-mode.edid.hex")),
    )
    .unwrap();
    fs::copy(ev.join("3d-mode.modes.txt"), dp1.join("modes")).unwrap();

    let reader = SysfsDrmReader::new(&drm_root);
    assert_eq!(
        reader.connectors().unwrap(),
        vec!["card0-DP-1".to_string(), "card0-eDP-1".to_string()]
    );

    let home = tmp.join("home");
    fs::create_dir_all(&home).unwrap();
    let env = BTreeMap::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        (
            "FLAT3D_SRC_DIR".to_string(),
            repo_root().to_string_lossy().into_owned(),
        ),
        (
            "FLAT3D_DRM_DIR".to_string(),
            drm_root.to_string_lossy().into_owned(),
        ),
    ]);
    let paths = EnginePaths::from_env(&env, 1000).unwrap();
    let report = detect_in_paths(&paths).unwrap();
    assert_eq!(report.state, GlassesState::ThreeD);
    assert_eq!(report.connector.as_deref(), Some("card0-DP-1"));
}

#[test]
fn display_parser_ignores_unknown_optional_keys_and_rejects_malformed_files() {
    let valid_with_unknown = "\
# future display metadata
name: Custom Glasses
edid-vendor: XYZ
edid-product: 12ab
edid-name: Custom 3D
panel-width: 1920
panel-height: 1080
sbs-width: 3840
sbs-height: 1080
sbs-refresh-rate: 72
future-experimental-flag: enabled
";
    let parsed = parse_display(valid_with_unknown).unwrap();
    assert_eq!(parsed.edid_product, 0x12ab);
    assert_eq!(parsed.sbs_refresh_rate, 72);
    assert_eq!(
        parsed
            .extra
            .get("future-experimental-flag")
            .map(String::as_str),
        Some("enabled")
    );

    assert!(matches!(
        parse_display("not a key value line\n"),
        Err(DisplayError::BadLine { line: 1, .. })
    ));
    assert!(matches!(
        parse_display("name: A\nname: B\n"),
        Err(DisplayError::DuplicateKey { line: 2, .. })
    ));
    assert!(matches!(
        parse_display("name: OnlyName\n"),
        Err(DisplayError::MissingKey(k)) if k == "edid-vendor"
    ));

    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("glasses-bad-dir");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("broken.display"), "name: Broken\n").unwrap();
    match load_displays(&dir) {
        Err(DisplayError::InFile { file, .. }) => assert_eq!(file, "broken.display"),
        other => panic!("expected InFile(broken.display), got {other:?}"),
    }

    // Shadowing: earlier directory in load_all_displays shadows later directory with same stem.
    let high = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("glasses-shadow-high");
    let low = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("glasses-shadow-low");
    let _ = fs::remove_dir_all(&high);
    let _ = fs::remove_dir_all(&low);
    fs::create_dir_all(&high).unwrap();
    fs::create_dir_all(&low).unwrap();
    fs::write(high.join("custom.display"), valid_with_unknown).unwrap();
    fs::write(
        low.join("custom.display"),
        valid_with_unknown.replace("Custom Glasses", "Shadowed Lower"),
    )
    .unwrap();
    let merged = load_all_displays(&[high, low]).unwrap();
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].name, "Custom Glasses");
}

#[test]
fn code_map_marks_glasses_rs_and_xreal_display_present() {
    let map = fs::read_to_string(repo_root().join("docs/code-map.md")).unwrap();
    assert!(map.contains(
        "| `crates/engine/src/glasses.rs`, `displays/xreal-one-pro.display` | present |"
    ));
}
