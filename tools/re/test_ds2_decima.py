#!/usr/bin/env python3
"""Ruling-52 static verification, RTTI offset parity, pattern uniqueness, and build-win tests
for Death Stranding 2 (`steam:3280350`, Decima Engine, `#444`, `#445`, `#448`)."""

import importlib.util
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
DS2_DIR = ROOT / "games" / "death-stranding-2"
DECIMA_THIRD_PARTY = ROOT / "third_party" / "ds2-decima"
TYPES_JSON = DECIMA_THIRD_PARTY / "odradek_ds2_camera_types.json"
CHECK_PATTERNS_PY = DECIMA_THIRD_PARTY / "check_patterns.py"
BUILD_WIN_SH = ROOT / "tools" / "build-win.sh"


def _load_check_patterns():
    spec = importlib.util.spec_from_file_location("ds2_check_patterns", CHECK_PATTERNS_PY)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def _assemble_signature(sig: str, wildcard_fill: int = 0xAB) -> bytes:
    out = bytearray()
    for tok in sig.split():
        if tok.startswith("?"):
            out.append(wildcard_fill)
        else:
            out.append(int(tok, 16))
    return bytes(out)


class Ds2DecimaTests(unittest.TestCase):
    def test_no_hardcoded_image_base_or_fixed_rva_in_ds2_sources(self):
        inc_files = sorted((DS2_DIR / "include").rglob("*.hpp"))
        src_files = sorted((DS2_DIR / "src").rglob("*.cpp"))
        self.assertTrue(inc_files, "expected C++ headers under games/death-stranding-2/include")
        self.assertTrue(src_files, "expected C++ sources under games/death-stranding-2/src")

        image_base_re = re.compile(r"0x14[0-9a-fA-F]{6,8}\b")
        fixed_rva_jump_re = re.compile(
            r"(?:g_module_base|module_base|exe_base)\s*\+\s*0x[0-9a-fA-F]+"
        )

        for path in [*inc_files, *src_files]:
            text = path.read_text(encoding="utf-8")
            self.assertIsNone(
                image_base_re.search(text),
                f"{path}: hardcoded 0x140... image-base literal violates Ruling 52",
            )
            self.assertIsNone(
                fixed_rva_jump_re.search(text),
                f"{path}: hardcoded module_base + 0x... RVA jump violates Ruling 52",
            )

        # Verify version.def exports all 17 standard version.dll ordinals.
        version_def = (DS2_DIR / "version.def").read_text(encoding="utf-8")
        ordinals = re.findall(r"@(\d+)\b", version_def)
        self.assertEqual([int(x) for x in ordinals], list(range(1, 18)))

    def test_decima_types_offsets_match_odradek_rtti_dump(self):
        rtti = json.loads(TYPES_JSON.read_text(encoding="utf-8"))["types"]
        header = (DS2_DIR / "include" / "ds2sbs" / "decima_types.hpp").read_text(
            encoding="utf-8"
        )

        def json_attr_offsets(type_name: str) -> dict[str, int]:
            entries = rtti[type_name]["attrs"]
            return {e["name"]: e["offset"] for e in entries if "name" in e and "offset" in e}

        # Extract `inline constexpr std::size_t kName = 0x...;` constants from decima_types.hpp.
        consts: dict[str, int] = {}
        for name, raw_val in re.findall(
            r"inline\s+constexpr\s+std::size_t\s+(k\w+)\s*=\s*(0x[0-9a-fA-F]+|\d+)\s*;",
            header,
        ):
            consts[name] = int(raw_val, 0)

        # Extract `static_assert(offsetof(Struct, field) == ...);` assertions.
        static_offsets: dict[tuple[str, str], int] = {}
        for struct_name, field_name, raw_val in re.findall(
            r"static_assert\(\s*offsetof\(\s*(\w+)\s*,\s*(\w+)\s*\)\s*==\s*(0x[0-9a-fA-F]+|\d+)\s*\)",
            header,
        ):
            static_offsets[(struct_name, field_name)] = int(raw_val, 0)

        # 1. ViewFrustumInfo
        vf = json_attr_offsets("ViewFrustumInfo")
        self.assertEqual(consts["kViewFrustumWorldTransform"], vf["WorldTransform"])
        self.assertEqual(consts["kViewFrustumNear"], vf["Near"])
        self.assertEqual(consts["kViewFrustumFar"], vf["Far"])
        self.assertEqual(consts["kViewFrustumTop"], vf["Top"])
        self.assertEqual(consts["kViewFrustumBottom"], vf["Bottom"])
        self.assertEqual(consts["kViewFrustumLeft"], vf["Left"])
        self.assertEqual(consts["kViewFrustumRight"], vf["Right"])
        self.assertEqual(consts["kViewFrustumProjectionMode"], vf["ProjectionMode"])

        self.assertEqual(static_offsets[("ViewFrustumInfo", "world_transform")], vf["WorldTransform"])
        self.assertEqual(static_offsets[("ViewFrustumInfo", "near_plane")], vf["Near"])
        self.assertEqual(static_offsets[("ViewFrustumInfo", "far_plane")], vf["Far"])
        self.assertEqual(static_offsets[("ViewFrustumInfo", "top")], vf["Top"])
        self.assertEqual(static_offsets[("ViewFrustumInfo", "bottom")], vf["Bottom"])
        self.assertEqual(static_offsets[("ViewFrustumInfo", "left")], vf["Left"])
        self.assertEqual(static_offsets[("ViewFrustumInfo", "right")], vf["Right"])
        self.assertEqual(static_offsets[("ViewFrustumInfo", "projection_mode")], vf["ProjectionMode"])

        # 2. CameraState
        cs = json_attr_offsets("CameraState")
        self.assertEqual(rtti["CameraState"]["bases"][0], {"type": "ViewFrustumInfo", "offset": 0})
        self.assertEqual(consts["kCameraStateBaseFrustum"], cs["BaseFrustum"])
        self.assertEqual(consts["kCameraStateWorldToCamera"], cs["WorldToCamera"])
        self.assertEqual(consts["kCameraStateCameraToProjected"], cs["CameraToProjected"])
        self.assertEqual(consts["kCameraStateProjectedToCamera"], cs["ProjectedToCamera"])
        self.assertEqual(consts["kCameraStateWorldToProjected"], cs["WorldToProjected"])

        self.assertEqual(static_offsets[("CameraState", "frustum_info")], 0)
        self.assertEqual(static_offsets[("CameraState", "base_frustum")], cs["BaseFrustum"])
        self.assertEqual(static_offsets[("CameraState", "world_to_camera")], cs["WorldToCamera"])
        self.assertEqual(
            static_offsets[("CameraState", "camera_to_projected")], cs["CameraToProjected"]
        )
        self.assertEqual(
            static_offsets[("CameraState", "projected_to_camera")], cs["ProjectedToCamera"]
        )
        self.assertEqual(
            static_offsets[("CameraState", "world_to_projected")], cs["WorldToProjected"]
        )

        # 3. CameraEntity
        ce = json_attr_offsets("CameraEntity")
        self.assertEqual(consts["kCameraEntityFov"], ce["FOV"])
        self.assertEqual(consts["kCameraEntityNearFuzzy"], ce["NearFuzzy"])
        self.assertEqual(consts["kCameraEntityNearPlane"], ce["NearPlane"])
        self.assertEqual(consts["kCameraEntityFarPlane"], ce["FarPlane"])

        # 4. DSCameraParameter & CameraParmFloat / CameraParmVec3
        dsp = json_attr_offsets("DSCameraParameter")
        parm_f = json_attr_offsets("CameraParmFloat")
        parm_v3 = json_attr_offsets("CameraParmVec3")
        self.assertEqual(consts["kCameraParmVal"], parm_f["Val"])
        self.assertEqual(consts["kCameraParmVal"], parm_v3["Val"])
        self.assertEqual(consts["kDSCameraParamBase"], dsp["Base"])
        self.assertEqual(consts["kDSCameraParamType"], dsp["Type"])
        self.assertEqual(consts["kDSCameraParamBaseOffset"], dsp["BaseOffset"])
        self.assertEqual(consts["kDSCameraParamDistance"], dsp["Distance"])
        self.assertEqual(consts["kDSCameraParamOffset"], dsp["Offset"])
        self.assertEqual(consts["kDSCameraParamFov"], dsp["FOV"])
        self.assertEqual(consts["kDSCameraParamCenterShift"], dsp["CenterShift"])
        self.assertEqual(consts["kDSCameraParamDistAtRotXMin"], dsp["DistanceAtRotXMin"])
        self.assertEqual(consts["kDSCameraParamDistAtRotXMax"], dsp["DistanceAtRotXMax"])
        self.assertEqual(consts["kDSCameraParamNearPlane"], dsp["NearPlane"])

        # 5. Transform & matrix primitives
        wt = json_attr_offsets("WorldTransform")
        self.assertEqual(static_offsets[("WorldTransform", "position")], wt["Position"])
        self.assertEqual(static_offsets[("WorldTransform", "orientation")], wt["Orientation"])

        rm = json_attr_offsets("RotMatrix")
        self.assertEqual(static_offsets[("RotMatrix", "col0")], rm["Col0"])
        self.assertEqual(static_offsets[("RotMatrix", "col1")], rm["Col1"])
        self.assertEqual(static_offsets[("RotMatrix", "col2")], rm["Col2"])

        m44 = json_attr_offsets("Mat44")
        self.assertEqual(static_offsets[("Mat44", "col0")], m44["Col0"])
        self.assertEqual(static_offsets[("Mat44", "col1")], m44["Col1"])
        self.assertEqual(static_offsets[("Mat44", "col2")], m44["Col2"])
        self.assertEqual(static_offsets[("Mat44", "col3")], m44["Col3"])

        # Verify EDSCameraType::Around == 12 matches JSON enum definition.
        cam_types = {v["name"]: v["value"] for v in rtti["EDSCameraType"]["values"]}
        self.assertEqual(cam_types["Around"], 12)
        self.assertRegex(header, r"Around\s*=\s*12\b")

    def test_check_patterns_uniqueness_on_synthetic_pe_buffers(self):
        cp = _load_check_patterns()
        sigs = list(cp.PATTERNS.values())
        self.assertEqual(len(sigs), 2)

        # Confirm camera_hook.cpp uses the exact same normalized signatures as check_patterns.py.
        camera_hook_cpp = (DS2_DIR / "src" / "camera_hook.cpp").read_text(encoding="utf-8")
        norm = lambda s: " ".join("?" if t.startswith("?") else t.upper() for t in s.split())
        cpp_ctor = re.search(
            r'kSigStreamingManagerCtor\s*=\s*"([^"]+)"', camera_hook_cpp
        ).group(1)
        cpp_store = re.search(
            r'kSigStreamingManagerStore\s*=\s*"([^"]+)"', camera_hook_cpp
        ).group(1)
        self.assertEqual(
            {norm(cpp_ctor), norm(cpp_store)},
            {norm(s) for s in sigs},
        )

        blob0 = _assemble_signature(sigs[0], wildcard_fill=0x11)
        blob1 = _assemble_signature(sigs[1], wildcard_fill=0x7A)

        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)

            # 1. Unique match (1 each) -> exit 0, prints OK.
            unique_exe = root / "unique_ds2.bin"
            unique_exe.write_bytes(b"MZ" + b"\x90" * 64 + blob0 + b"\xcc" * 128 + blob1 + b"\x00" * 64)
            res_ok = subprocess.run(
                [sys.executable, str(CHECK_PATTERNS_PY), str(unique_exe)],
                capture_output=True,
                text=True,
            )
            self.assertEqual(res_ok.returncode, 0, res_ok.stdout + res_ok.stderr)
            self.assertIn("OK", res_ok.stdout)
            self.assertNotIn("NOT OK", res_ok.stdout)

            # 2. Missing pattern (0 matches) -> exit 1, prints NOT OK.
            miss_exe = root / "miss_ds2.bin"
            miss_exe.write_bytes(b"MZ" + b"\x90" * 64 + blob0 + b"\x00" * 128)
            res_miss = subprocess.run(
                [sys.executable, str(CHECK_PATTERNS_PY), str(miss_exe)],
                capture_output=True,
                text=True,
            )
            self.assertEqual(res_miss.returncode, 1)
            self.assertIn("0 match(es)", res_miss.stdout)
            self.assertIn("NOT OK", res_miss.stdout)

            # 3. Ambiguous pattern (2 matches) -> exit 1, prints NOT OK.
            dup_exe = root / "dup_ds2.bin"
            dup_exe.write_bytes(
                b"MZ" + b"\x90" * 32 + blob0 + b"\x90" * 32 + blob0 + b"\xcc" * 32 + blob1
            )
            res_dup = subprocess.run(
                [sys.executable, str(CHECK_PATTERNS_PY), str(dup_exe)],
                capture_output=True,
                text=True,
            )
            self.assertEqual(res_dup.returncode, 1)
            self.assertIn("2 match(es)", res_dup.stdout)
            self.assertIn("NOT OK", res_dup.stdout)

    def test_build_win_dry_run_default_uevr_and_ds2_install(self):
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            xwin = root / "xwin"
            for rel in (
                "crt/include/vcruntime.h",
                "crt/lib/x86_64/libcmt.lib",
                "crt/lib/x86_64/libvcruntime.lib",
                "sdk/lib/um/x86_64/kernel32.lib",
                "sdk/lib/ucrt/x86_64/libucrt.lib",
            ):
                p = xwin / rel
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_bytes(b"stub")

            # Provide a minimal stub `rustup` in PATH so default UEVR --dry-run succeeds even inside
            # Python-only CI jobs where `x86_64-pc-windows-msvc` was not added to host rustup.
            bindir = root / "bin"
            bindir.mkdir()
            fake_rustup = bindir / "rustup"
            fake_rustup.write_text(
                "#!/bin/sh\necho x86_64-pc-windows-msvc\n", encoding="utf-8"
            )
            fake_rustup.chmod(0o755)

            xdg_data = root / "xdg-data"
            target_dir = root / "target-win"
            env = {
                **os.environ,
                "FLAT3D_XWIN_DIR": str(xwin),
                "CARGO_TARGET_DIR": str(target_dir),
                "XDG_DATA_HOME": str(xdg_data),
                "PATH": f"{bindir}:{os.environ.get('PATH', '')}",
            }

            # 1. Default no-target behavior (`flat3d-uevr-inject.exe`) stays unchanged.
            uevr = subprocess.run(
                ["bash", str(BUILD_WIN_SH), "--dry-run", "--install"],
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(uevr.returncode, 0, uevr.stderr + uevr.stdout)
            self.assertIn("flat3d-uevr-inject", uevr.stdout)
            self.assertIn("dist/tools/flat3d-uevr-inject.exe", uevr.stdout)
            self.assertIn(f"{xdg_data}/flat3d/bin/flat3d-uevr-inject.exe", uevr.stdout)

            # 2. `--ds2 --install --dry-run` plans CMake clang-cl-xwin build & decima install path.
            ds2 = subprocess.run(
                ["bash", str(BUILD_WIN_SH), "--ds2", "--install", "--dry-run"],
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(ds2.returncode, 0, ds2.stderr + ds2.stdout)
            self.assertIn("cmake/clang-cl-xwin.cmake", ds2.stdout)
            self.assertIn("games/death-stranding-2", ds2.stdout)
            self.assertIn("dist/games/death-stranding-2/version.dll", ds2.stdout)
            self.assertIn(f"{xdg_data}/flat3d/bin/decima/version.dll", ds2.stdout)

            # 3. `--target ds2 --dry-run` works cleanly even when xwin directory does not exist.
            env_no_xwin = {**env, "FLAT3D_XWIN_DIR": str(root / "absent-xwin")}
            ds2_no_xwin = subprocess.run(
                ["bash", str(BUILD_WIN_SH), "--target", "ds2", "--dry-run"],
                capture_output=True,
                text=True,
                env=env_no_xwin,
            )
            self.assertEqual(ds2_no_xwin.returncode, 0, ds2_no_xwin.stderr + ds2_no_xwin.stdout)
            self.assertIn("dist/games/death-stranding-2/version.dll", ds2_no_xwin.stdout)


if __name__ == "__main__":
    unittest.main()
