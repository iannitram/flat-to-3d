#!/usr/bin/env python3
"""CI verification suite for ACE COMBAT 7: SKIES UNKNOWN Full-SBS (`games/ace-combat-7/`, `#41`).

Checks:
1. Ruling 52 mechanical gate: every executable RVA and masked `.text` byte pattern in
   `games/ace-combat-7/` corresponds strictly to a `verified` row in
   `docs/hooks/502500-ace-combat-7.md` (`AR`, `#286`), with zero `lead` RVAs and zero hardcoded
   `0x140...` image-base literals.
2. Ruling 70 VR-free & license-clean gate: zero OpenXR, OpenVR, SteamVR, UEVR, or UU3D headers,
   loaders, or symbols appear in `games/ace-combat-7/`.
3. Host C++20 unit test against `ue4_stereo_math.hpp` and `ac7_addresses.hpp`: verifies
   `AdjustViewRectForPass` (`3840x1080` -> `[0, 1920)` & `[1920, 3840)`),
   `CalculateStereoViewOffsetForPass` (symmetric lateral UE4 `+Y` right-axis shift without touching
   `FRotator`), `BuildStereoProjectionMatrix` (UE 4.18 reversed-Z `NearZ` at `M[3][2]`,
   `M[2][2] == 0.0f`, opposite convergence shear `M[2][0]`, zero disparity at `convergence_m`),
   and RIP-relative `GEngine` resolution on a synthetic unpacked `.text` section.
4. Build driver dry-run (`tools/build-win.sh --ac7 --install --dry-run` and `--target ac7`).
"""

from __future__ import annotations

import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
AC7_DIR = ROOT / "games" / "ace-combat-7"
HOOK_DOC = ROOT / "docs" / "hooks" / "502500-ace-combat-7.md"
BUILD_WIN_SH = ROOT / "tools" / "build-win.sh"


def _parse_hook_doc_tables(md_text: str) -> tuple[set[int], set[int], str]:
    """Extracts verified RVAs/offsets, lead-only executable RVAs (`>= 0x10000`), and concatenated
    verified pattern cells from `docs/hooks/502500-ace-combat-7.md`."""
    verified_hex: set[int] = set()
    lead_rvas: set[int] = set()
    verified_patterns_blob: list[str] = []

    hex_re = re.compile(r"\b0x[0-9a-fA-F]+\b")
    in_hook_table = False
    for line in md_text.splitlines():
        if line.startswith("## Checklist"):
            break
        if line.startswith("| Hook | Step use"):
            in_hook_table = True
            continue
        if not in_hook_table:
            continue
        if not line.startswith("|"):
            in_hook_table = False
            continue
        if line.startswith("|---"):
            continue
        cells = [c.strip() for c in line.strip("|").split("|")]
        if len(cells) < 6:
            continue
        status = cells[5].lower()
        row_hex = {int(tok, 16) for tok in hex_re.findall(line)}
        if status.startswith("verified"):
            verified_hex.update(row_hex)
            verified_patterns_blob.append(cells[3])
        elif status == "lead":
            lead_rvas.update(val for val in row_hex if val >= 0x10000)

    lead_only_rvas = lead_rvas - verified_hex
    norm_patterns = " ".join(" ".join(verified_patterns_blob).upper().split())
    return verified_hex, lead_only_rvas, norm_patterns


class Ac7SbsTests(unittest.TestCase):
    def test_ruling_52_every_rva_and_pattern_matches_verified_hook_doc_rows(self) -> None:
        hook_md = HOOK_DOC.read_text(encoding="utf-8")
        verified_hex, lead_only_rvas, verified_patterns = _parse_hook_doc_tables(hook_md)
        self.assertIn(0x3CBBC28, verified_hex)
        self.assertIn(0x118F45C, verified_hex)
        self.assertIn(0xAC8, verified_hex)
        self.assertIn(0x183C514, lead_only_rvas)
        self.assertIn(0x1095A88, lead_only_rvas)

        cpp_files = sorted(
            [*AC7_DIR.glob("include/**/*.hpp"), *AC7_DIR.glob("src/**/*.cpp")]
        )
        self.assertGreaterEqual(len(cpp_files), 5)

        image_base_re = re.compile(r"\b0x14[0-9a-fA-F]{6,8}\b")
        fixed_rva_jump_re = re.compile(
            r"(?:g_module_base|module_base|exe_base)\s*\+\s*0x[0-9a-fA-F]+"
        )
        hex_re = re.compile(r"\b0x[0-9a-fA-F]+\b")

        seen_rvas: set[int] = set()
        for path in cpp_files:
            text = path.read_text(encoding="utf-8")
            self.assertIsNone(
                image_base_re.search(text),
                f"{path.relative_to(ROOT)} contains hardcoded 0x140... image-base literal (Ruling 52)",
            )
            self.assertIsNone(
                fixed_rva_jump_re.search(text),
                f"{path.relative_to(ROOT)} contains fixed module_base + RVA jump (Ruling 52)",
            )
            for tok in hex_re.findall(text):
                val = int(tok, 16)
                self.assertNotIn(
                    val,
                    lead_only_rvas,
                    f"{path.relative_to(ROOT)} references unverified `lead` RVA {tok} (Ruling 52)",
                )
                if 0x10000 <= val <= 0x0FFFFFFF:
                    self.assertIn(
                        val,
                        verified_hex,
                        f"{path.relative_to(ROOT)} references RVA {tok} absent from verified rows "
                        f"in docs/hooks/502500-ace-combat-7.md (Ruling 52)",
                    )
                    seen_rvas.add(val)

        # Confirm core verified stereo RVAs are represented in ac7_addresses.hpp.
        for required_rva in (0x118F45C, 0x3CBBC28, 0x183C2A1, 0x183C495, 0x183CA58):
            self.assertIn(required_rva, seen_rvas)

        # Verify every `kSig*` byte pattern in ac7_addresses.hpp matches a verified pattern cell.
        addr_hpp = (AC7_DIR / "include" / "ac7sbs" / "ac7_addresses.hpp").read_text(
            encoding="utf-8"
        )
        sig_defs = re.findall(
            r"kSig\w+\s*=\s*((?:\"[^\"]+\"\s*)+);",
            addr_hpp,
        )
        self.assertGreaterEqual(len(sig_defs), 5)
        for raw_concat in sig_defs:
            parts = re.findall(r'"([^"]+)"', raw_concat)
            sig = " ".join(" ".join(parts).upper().split())
            self.assertIn(
                sig,
                verified_patterns,
                f"Signature '{sig}' in ac7_addresses.hpp not found verbatim in verified rows of "
                f"docs/hooks/502500-ace-combat-7.md",
            )

        # Verify version.def exports all 17 standard Windows version.dll ordinals.
        version_def = (AC7_DIR / "version.def").read_text(encoding="utf-8")
        ordinals = [int(x) for x in re.findall(r"@(\d+)\b", version_def)]
        self.assertEqual(ordinals, list(range(1, 18)))

    def test_ruling_70_zero_openxr_openvr_steamvr_or_uevr_linkage(self) -> None:
        forbidden = (
            "openxr.h",
            "openxr_platform.h",
            "openxr_loader",
            "xrCreateInstance",
            "OpenXR-SDK",
            "openvr.h",
            "openvr_api",
            "VR_InitInternal",
            "steamvr",
            "uevr/API.hpp",
            "uevr::",
            "UEVR_",
            "FFakeStereoRenderingHook",
            "UU3D",
        )
        targets = [
            AC7_DIR / "CMakeLists.txt",
            AC7_DIR / "version.def",
            *sorted(AC7_DIR.glob("include/**/*.hpp")),
            *sorted(AC7_DIR.glob("src/**/*.cpp")),
        ]
        for path in targets:
            text = path.read_text(encoding="utf-8")
            for token in forbidden:
                self.assertNotIn(
                    token,
                    text,
                    f"{path.relative_to(ROOT)} must not reference {token} (Ruling 70 / PEERS.md)",
                )

    def test_ue4_stereo_math_and_pattern_resolver_host_cxx20(self) -> None:
        cxx = shutil.which("clang++") or shutil.which("g++")
        if not cxx:
            self.skipTest("no host C++20 compiler (clang++/g++) found")

        harness = r"""
#include "ac7sbs/ac7_addresses.hpp"
#include "ac7sbs/ue4_stereo_math.hpp"

#include <cmath>
#include <cstdint>
#include <cstring>
#include <vector>

namespace {

bool approx(float a, float b, float eps = 1.0e-4f) {
    return std::fabs(a - b) <= eps;
}

void write_pattern_bytes(std::vector<std::uint8_t>& buf,
                         std::size_t offset,
                         std::string_view sig) {
    const auto parsed = ac7sbs::addr::ParsePattern(sig);
    for (std::size_t i = 0; i < parsed->size(); ++i) {
        buf[offset + i] = (*parsed)[i].wildcard ? 0x00U : (*parsed)[i].value;
    }
}

}  // namespace

int main() {
    using namespace ac7sbs::math;

    // 1. AdjustViewRectForPass splits 3840x1080 into [0, 1920) and [1920, 3840).
    {
        std::int32_t lx = 0, ly = 0;
        std::uint32_t lw = 3840, lh = 1080;
        AdjustViewRectForPass(true, 1, lx, ly, lw, lh);
        if (lx != 0 || ly != 0 || lw != 1920U || lh != 1080U) return 1;

        std::int32_t rx = 0, ry = 0;
        std::uint32_t rw = 3840, rh = 1080;
        AdjustViewRectForPass(true, 2, rx, ry, rw, rh);
        if (rx != 1920 || ry != 0 || rw != 1920U || rh != 1080U) return 2;

        std::int32_t fx = 0, fy = 0;
        std::uint32_t fw = 3840, fh = 1080;
        AdjustViewRectForPass(false, 1, fx, fy, fw, fh);
        if (fx != 0 || fw != 3840U || fh != 1080U) return 3;
    }

    // 2. CalculateStereoViewOffsetForPass shifts symmetrically along UE4 +Y right axis without
    //    modifying FRotator (Ruling 67).
    {
        StereoTuning tuning{};
        tuning.ipd_mm = 64.0f;       // 0.064 m
        tuning.world_scale = 4.0f;   // 0.256 m effective baseline -> ±12.8 cm (±12.8 UU at WTM=100)

        // Level flight facing +X: Right is +Y = (0, 1, 0).
        FRotator rot_l{12.5f, 0.0f, 0.0f};
        FRotator rot_r = rot_l;
        FVector loc_l{1000.0f, 200.0f, 500.0f};
        FVector loc_r = loc_l;
        CalculateStereoViewOffsetForPass(true, 1, rot_l, 100.0f, loc_l, tuning);
        CalculateStereoViewOffsetForPass(true, 2, rot_r, 100.0f, loc_r, tuning);

        // ViewRotation must remain strictly untouched!
        if (rot_l.pitch != 12.5f || rot_l.yaw != 0.0f || rot_l.roll != 0.0f) return 4;
        if (rot_r.pitch != 12.5f || rot_r.yaw != 0.0f || rot_r.roll != 0.0f) return 5;

        if (!approx(loc_l.x, 1000.0f) || !approx(loc_l.y, 200.0f - 12.8f) || !approx(loc_l.z, 500.0f)) return 6;
        if (!approx(loc_r.x, 1000.0f) || !approx(loc_r.y, 200.0f + 12.8f) || !approx(loc_r.z, 500.0f)) return 7;

        // 90-degree right bank (Roll = +90, Pitch = 0, Yaw = 0): local Right points along -Z (0, 0, -1).
        FRotator bank_rot{0.0f, 0.0f, 90.0f};
        FVector bank_l{0.0f, 0.0f, 100.0f};
        FVector bank_r{0.0f, 0.0f, 100.0f};
        CalculateStereoViewOffsetForPass(true, 1, bank_rot, 100.0f, bank_l, tuning);
        CalculateStereoViewOffsetForPass(true, 2, bank_rot, 100.0f, bank_r, tuning);
        if (!approx(bank_l.z, 100.0f + 12.8f, 1.0e-3f) || !approx(bank_r.z, 100.0f - 12.8f, 1.0e-3f)) return 8;
        if (!approx(bank_l.x, 0.0f, 1.0e-3f) || !approx(bank_l.y, 0.0f, 1.0e-3f)) return 9;
    }

    // 3. BuildStereoProjectionMatrix writes UE 4.18 reversed-Z (NearZ at M[3][2], M[2][2] == 0)
    //    and opposite convergence frustum shear M[2][0].
    {
        StereoTuning tuning{};
        tuning.ipd_mm = 64.0f;
        tuning.convergence_m = 10.0f;
        tuning.world_scale = 4.0f;
        tuning.fov_deg = 90.0f;
        tuning.near_z_uu = 10.0f;
        tuning.eye_width = 1920;
        tuning.eye_height = 1080;

        const FMatrix proj_l = BuildStereoProjectionMatrix(true, 1, tuning);
        const FMatrix proj_r = BuildStereoProjectionMatrix(true, 2, tuning);

        if (!approx(proj_l.m[0][0], 1.0f)) return 10;
        if (!approx(proj_l.m[1][1], 1920.0f / 1080.0f)) return 11;
        if (proj_l.m[2][2] != 0.0f || proj_r.m[2][2] != 0.0f) return 12;
        if (proj_l.m[2][3] != 1.0f || proj_r.m[2][3] != 1.0f) return 13;
        if (proj_l.m[3][2] != 10.0f || proj_r.m[3][2] != 10.0f) return 14;
        if (proj_l.m[3][3] != 0.0f || proj_r.m[3][3] != 0.0f) return 15;

        // Left shear < 0, Right shear > 0, exact opposite magnitude.
        if (!(proj_l.m[2][0] < 0.0f && proj_r.m[2][0] > 0.0f)) return 16;
        if (!approx(proj_l.m[2][0], -proj_r.m[2][0])) return 17;

        // Zero horizontal pixel disparity at z == convergence_m (10.0 m).
        const float disp_conv = (ProjectEyeHorizontalU(2, 0.0f, 10.0f, tuning) -
                                 ProjectEyeHorizontalU(1, 0.0f, 10.0f, tuning)) * 1920.0f;
        if (std::fabs(disp_conv) > 1.0e-3f) return 18;

        // Far clouds/horizon (z = 500 m > 10 m) -> positive uncrossed disparity.
        const float disp_far = (ProjectEyeHorizontalU(2, 0.0f, 500.0f, tuning) -
                                ProjectEyeHorizontalU(1, 0.0f, 500.0f, tuning)) * 1920.0f;
        if (!(disp_far > 20.0f && disp_far < 30.0f)) return 19;

        // Near smoke/canopy (z = 5 m < 10 m) -> negative crossed disparity.
        const float disp_near = (ProjectEyeHorizontalU(2, 0.0f, 5.0f, tuning) -
                                 ProjectEyeHorizontalU(1, 0.0f, 5.0f, tuning)) * 1920.0f;
        if (!(disp_near < -20.0f)) return 20;
    }

    // 4. World-scale preset cycle (1x -> 2x -> 4x -> 8x -> 1x).
    {
        float s = 1.0f;
        s = CycleWorldScalePreset(s);
        if (s != 2.0f) return 21;
        s = CycleWorldScalePreset(s);
        if (s != 4.0f) return 22;
        s = CycleWorldScalePreset(s);
        if (s != 8.0f) return 23;
        s = CycleWorldScalePreset(s);
        if (s != 1.0f) return 24;
    }

    // 5. VerifyAndResolveStereoSites resolves GEngine via RIP-relative displacement and rejects
    //    encrypted or duplicate buffers.
    {
        std::vector<std::uint8_t> image(0x4000, 0xCC);
        const auto base = reinterpret_cast<std::uintptr_t>(image.data());
        ac7sbs::addr::SectionSpan span{image.data() + 0x200, 0x2000, base, 0x200};

        // Encrypted buffer -> fails cleanly.
        ac7sbs::addr::VerifiedStereoSites sites{};
        const char* failed = nullptr;
        if (ac7sbs::addr::VerifyAndResolveStereoSites(span, base + image.size(), sites, failed)) {
            return 25;
        }

        // Populate unique decrypted signatures inside `.text` [0x200..0x2200), pointing RIP-rel
        // `48 8B 0D disp32` at fake `GEngine` in `.data` at RVA 0x3400.
        write_pattern_bytes(image, 0x400, ac7sbs::addr::kSigGEngineStereoCheck);
        const std::int32_t disp = static_cast<std::int32_t>(0x3400 - (0x400 + 7));
        std::memcpy(image.data() + 0x400 + 3, &disp, sizeof(disp));
        write_pattern_bytes(image, 0x800, ac7sbs::addr::kSigAdjustViewRectCallSite);
        write_pattern_bytes(image, 0xC00, ac7sbs::addr::kSigCalcViewOffsetCallSite);
        write_pattern_bytes(image, 0x1000, ac7sbs::addr::kSigGetProjMatrixCallSite);

        if (!ac7sbs::addr::VerifyAndResolveStereoSites(span, base + image.size(), sites, failed)) {
            return 26;
        }
        if (sites.gengine_global_addr != base + 0x3400) return 27;

        // Duplicate pattern -> Ruling 52 ambiguity rejection.
        write_pattern_bytes(image, 0x1400, ac7sbs::addr::kSigGetProjMatrixCallSite);
        if (ac7sbs::addr::VerifyAndResolveStereoSites(span, base + image.size(), sites, failed)) {
            return 28;
        }
    }

    return 0;
}
"""
        with tempfile.TemporaryDirectory() as td:
            tdir = pathlib.Path(td)
            cpp_path = tdir / "test_ac7_math.cpp"
            bin_path = tdir / "test_ac7_math"
            cpp_path.write_text(harness, encoding="utf-8")
            comp = subprocess.run(
                [
                    cxx,
                    "-std=c++20",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    f"-I{AC7_DIR / 'include'}",
                    str(cpp_path),
                    "-o",
                    str(bin_path),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(comp.returncode, 0, comp.stderr + comp.stdout)
            run_res = subprocess.run(
                [str(bin_path)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(
                run_res.returncode,
                0,
                f"C++20 stereo math test failed at check #{run_res.returncode}",
            )

    def test_build_win_ac7_dry_run_and_install_paths(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            xdg_data = root / "xdg-data"
            target_dir = root / "target-win"
            env = {
                **os.environ,
                "FLAT3D_XWIN_DIR": str(root / "absent-xwin"),
                "CARGO_TARGET_DIR": str(target_dir),
                "XDG_DATA_HOME": str(xdg_data),
            }

            ac7 = subprocess.run(
                ["bash", str(BUILD_WIN_SH), "--ac7", "--install", "--dry-run"],
                cwd=ROOT,
                capture_output=True,
                text=True,
                env=env,
                check=False,
            )
            self.assertEqual(ac7.returncode, 0, ac7.stderr + ac7.stdout)
            self.assertIn("cmake/clang-cl-xwin.cmake", ac7.stdout)
            self.assertIn("games/ace-combat-7", ac7.stdout)
            self.assertIn(f"{target_dir}/ac7-cmake", ac7.stdout)
            self.assertIn("dist/games/ace-combat-7/version.dll", ac7.stdout)
            self.assertIn(f"{xdg_data}/flat3d/bin/ac7-sbs/version.dll", ac7.stdout)

            ac7_target = subprocess.run(
                ["bash", str(BUILD_WIN_SH), "--target", "ac7", "--dry-run"],
                cwd=ROOT,
                capture_output=True,
                text=True,
                env=env,
                check=False,
            )
            self.assertEqual(ac7_target.returncode, 0, ac7_target.stderr + ac7_target.stdout)
            self.assertIn("dist/games/ace-combat-7/version.dll", ac7_target.stdout)
            self.assertNotIn("install -Dm755", ac7_target.stdout)


if __name__ == "__main__":
    unittest.main()
