#!/usr/bin/env python3
"""CI verification suite for Control (`steam:870780`, Remedy Northlight, `#451`):
1. MIT copyright preservation (`Copyright (c) 2026 Andrew Gaspar`) alongside `GPL-3.0-only` across
   `third_party/threshold-sbs/LICENSE` and `games/control/`.
2. Zero OpenXR/OpenVR/SteamVR runtime imports or headers (ruling 70) + all 17 `version.dll`
   export ordinals (`@1`..`@17`) + Ruling 52 zero-hardcoded-image-base check.
3. `GR` `#287` (`docs/hooks/870780-control.md`) binary/DLL facts parity against `controlsbs/config.hpp`
   and `docs/notes/research/games/870780-control.md` (`#451`).
4. Host C++20 viewport/scissor halving, `+1920 px` CoherentUIGT HUD draw replay clipping,
   `3840x1080` -> `1920x1080` monitor/WM_SIZE aspect spoofing, mouse `x mod 1920` remapping, and
   `history_mask = 63` sanitization parity against `controlsbs/threshold_math.hpp`.
5. `tools/build-win.sh --control --install --dry-run` and `--target control --dry-run`.
"""

from __future__ import annotations

import math
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
CONTROL_DIR = ROOT / "games" / "control"
THRESHOLD_DIR = ROOT / "third_party" / "threshold-sbs"
HOOKS_DOC = ROOT / "docs" / "hooks" / "870780-control.md"
RESEARCH_DOC = ROOT / "docs" / "notes" / "research" / "games" / "870780-control.md"
BUILD_WIN_SH = ROOT / "tools" / "build-win.sh"


class ControlThresholdSbsTests(unittest.TestCase):
    def test_mit_copyright_and_gpl_attribution_preserved(self) -> None:
        upstream_license = (THRESHOLD_DIR / "LICENSE").read_text(encoding="utf-8")
        self.assertIn("MIT License", upstream_license)
        self.assertIn("Copyright (c) 2026 Andrew Gaspar", upstream_license)

        inc_files = sorted((CONTROL_DIR / "include").rglob("*.hpp"))
        src_files = sorted((CONTROL_DIR / "src").rglob("*.cpp"))
        self.assertGreaterEqual(len(inc_files), 3)
        self.assertGreaterEqual(len(src_files), 4)

        checked_files = [
            CONTROL_DIR / "CMakeLists.txt",
            CONTROL_DIR / "README.md",
            *inc_files,
            *src_files,
        ]
        for path in checked_files:
            text = path.read_text(encoding="utf-8")
            self.assertIn(
                "Copyright (c) 2026 Andrew Gaspar",
                text,
                f"{path.relative_to(ROOT)} must preserve Andrew Gaspar's MIT copyright notice",
            )
            self.assertIn(
                "GPL-3.0-only",
                text,
                f"{path.relative_to(ROOT)} must carry the repository GPL-3.0-only notice",
            )

    def test_zero_openxr_or_steamvr_imports_and_17_version_exports(self) -> None:
        forbidden_vr_tokens = (
            "openxr.h",
            "openxr_platform.h",
            "openxr_loader",
            "xrCreateInstance",
            "OpenXR-SDK",
            "openvr.h",
            "openvr_api",
            "VR_InitInternal",
            "steamvr",
        )
        targets = [
            BUILD_WIN_SH,
            CONTROL_DIR / "CMakeLists.txt",
            CONTROL_DIR / "version.def",
            *sorted((CONTROL_DIR / "include").rglob("*.hpp")),
            *sorted((CONTROL_DIR / "src").rglob("*.cpp")),
        ]
        image_base_re = re.compile(r"0x14[0-9a-fA-F]{6,8}\b")

        for path in targets:
            text = path.read_text(encoding="utf-8")
            lower = text.lower()
            for needle in forbidden_vr_tokens:
                self.assertNotIn(
                    needle.lower(),
                    lower,
                    f"{path.relative_to(ROOT)} must not reference VR runtime token {needle} (ruling 70)",
                )
            if path.suffix in {".hpp", ".cpp"}:
                self.assertIsNone(
                    image_base_re.search(text),
                    f"{path.relative_to(ROOT)} contains hardcoded 0x140... image base (Ruling 52)",
                )

        version_def = (CONTROL_DIR / "version.def").read_text(encoding="utf-8")
        ordinals = [int(x) for x in re.findall(r"@(\d+)\b", version_def)]
        self.assertEqual(ordinals, list(range(1, 18)))

    def test_gr_287_hook_map_and_research_facts_parity(self) -> None:
        hooks_md = HOOKS_DOC.read_text(encoding="utf-8")
        research_md = RESEARCH_DOC.read_text(encoding="utf-8")
        cfg_hpp = (CONTROL_DIR / "include" / "controlsbs" / "config.hpp").read_text(
            encoding="utf-8"
        )

        # Steam build id 21225456 & Northlight file version 0.0.518.2177.
        for expected in ("21225456", "0.0.518.2177"):
            self.assertIn(expected, hooks_md)
            self.assertIn(expected, research_md)
            self.assertIn(expected, cfg_hpp)

        # Verified PE SHA-256 digests from GR #287 Header.
        dx11_sha = "0b0d1023d13ccf532d58374f320ea67ee9517465e7015cf4e5e29156afd03160"
        d3d7_sha = "8811716b71ec719c666142a371f8205bb20fc42f2349e4f076437824053ced90"
        self.assertIn(dx11_sha, hooks_md)
        self.assertIn(dx11_sha, cfg_hpp)
        self.assertIn(d3d7_sha, hooks_md)
        self.assertIn(d3d7_sha, cfg_hpp)

        # Row H10 DX12 imports (`d3d_rmdwin10_f.dll` -> `d3d12.dll` + `dxgi.dll` `CreateDXGIFactory1`).
        for dx12_fact in ("d3d_rmdwin10_f.dll", "d3d12.dll", "dxgi.dll", "CreateDXGIFactory1"):
            self.assertIn(dx12_fact, hooks_md)
            self.assertIn(dx12_fact, research_md)

        # Fix 1.01 shader-hash rot counts (6 matched, 35 missing of 41 hashes).
        self.assertIn("| Fix 1.01 hashes (the list to match) | 41 |", hooks_md)
        self.assertIn("| Matched: loaded by the current build | 6 |", hooks_md)
        self.assertIn("| Missing: not among the 1,448 shaders the build loaded | 35 |", hooks_md)
        self.assertIn("kLostiFix101TotalHashes = 41", cfg_hpp)
        self.assertIn("kLostiFix101MatchedHashes = 6", cfg_hpp)
        self.assertIn("kLostiFix101MissingHashes = 35", cfg_hpp)

        # Dated #451 evaluation section in research note.
        self.assertIn(
            "## 8. Peer evaluation: AndrewGaspar/threshold DX12 Full-SBS vs DX11 Geo-11 (2026-12-13, #451)",
            research_md,
        )

    def test_viewport_scissor_hud_and_mouse_mod_1920_host_cpp20_parity(self) -> None:
        # 1. Python reference checks matching `threshold-sbs/{gpu.cpp,window.cpp,eyestate.cpp}`.
        for raw_x in (0, 1, 959, 1919, 1920, 1921, 2880, 3839):
            remapped = ((raw_x % 1920) * 3840) // 1920
            self.assertAlmostEqual(
                remapped / 3840.0,
                (raw_x % 1920) / 1920.0,
                places=7,
            )

        for norm_x in (0.0, 0.25, 0.499, 0.5, 0.75, 0.999):
            scaled = norm_x * (3840.0 / 1920.0)
            eye_u = scaled - math.floor(scaled)
            self.assertGreaterEqual(eye_u, 0.0)
            self.assertLess(eye_u, 1.0)

        # 2. Compile and run `controlsbs/threshold_math.hpp` directly with host C++20 compiler.
        cxx = shutil.which("clang++") or shutil.which("g++")
        self.assertIsNotNone(cxx, "expected clang++ or g++ on host to test C++20 header parity")
        harness = r"""
#include "controlsbs/config.hpp"
#include "controlsbs/threshold_math.hpp"
#include <cmath>

int main() {
    using namespace controlsbs;

    // 1. Left [0..1920) and Right [1920..3840) Full-SBS viewports and scissors.
    const auto vp_l = MakeEyeViewport(Eye::Left);
    const auto vp_r = MakeEyeViewport(Eye::Right);
    if (vp_l.x != 0.0f || vp_l.w != 1920.0f || vp_l.h != 1080.0f) return 1;
    if (vp_r.x != 1920.0f || vp_r.w != 1920.0f || vp_r.h != 1080.0f) return 2;

    const auto sc_l = MakeEyeScissor(Eye::Left);
    const auto sc_r = MakeEyeScissor(Eye::Right);
    if (sc_l.left != 0 || sc_l.right != 1920 || sc_l.bottom != 1080) return 3;
    if (sc_r.left != 1920 || sc_r.right != 3840 || sc_r.bottom != 1080) return 4;

    // Full 3840-wide swapchain viewport/scissor halves cleanly into each eye half.
    const ViewportRect full_vp{0.0f, 0.0f, 3840.0f, 1080.0f, 0.0f, 1.0f};
    const auto halved_r = MapViewportToEyeHalf(full_vp, Eye::Right, 1920, 1920);
    if (halved_r.x != 1920.0f || halved_r.w != 1920.0f) return 5;

    const ScissorBox full_sc{0, 0, 3840, 1080};
    const auto halved_sc_l = MapScissorToEyeHalf(full_sc, Eye::Left, 1920, 1920);
    const auto halved_sc_r = MapScissorToEyeHalf(full_sc, Eye::Right, 1920, 1920);
    if (halved_sc_l.left != 0 || halved_sc_l.right != 1920) return 6;
    if (halved_sc_r.left != 1920 || halved_sc_r.right != 3840) return 7;

    // 2. +1920 px CoherentUIGT 2D HUD draw replay & half-eye clipping (`gpu.cpp` `issue_at`).
    const ViewportRect hud_vp{0.0f, 0.0f, 1920.0f, 1080.0f, 0.0f, 1.0f};
    const ScissorBox hud_sc{100, 50, 500, 200};
    const auto dup = ShiftAndClipHudDraw(hud_vp, hud_sc, 1920.0f, 1920, 3840);
    if (!dup.visible || dup.viewport.x != 1920.0f || dup.scissor.left != 2020 ||
        dup.scissor.right != 2420) {
        return 8;
    }
    // Scissor pushed entirely outside [1920, 3840) is culled cleanly.
    const ScissorBox offscreen_sc{0, 0, 40, 40};
    const auto culled = ShiftAndClipHudDraw(hud_vp, offscreen_sc, -50.0f, 0, 0);
    if (!culled.visible) return 9;
    const auto culled_right = ShiftAndClipHudDraw(hud_vp, offscreen_sc, 1800.0f, 1920, 3840);
    if (culled_right.visible) return 10;

    // 3. Doubled 3840x1080 monitor halving (`w >= 3*h`) and WM_SIZE 3840 -> 1920 spoofing.
    if (!ShouldHalveDoubledMonitor(3840, 1080)) return 11;
    if (ShouldHalveDoubledMonitor(1920, 1080)) return 12;
    if (ShouldHalveDoubledMonitor(2560, 1080)) return 13;
    if (SpoofMonitorRightEdge(0, 0, 3840, 1080) != 1920) return 14;
    if (SpoofMonitorRightEdge(0, 0, 1920, 1080) != 1920) return 15;
    if (SpoofWmSizeWidth(3840, 1920) != 1920) return 16;

    // 4. Mouse `x mod 1920` remapping in both [0..1920) and [1920..3840) halves.
    for (int raw_x : {0, 480, 960, 1919, 1920, 2400, 2880, 3839}) {
        const int lparam_x = RemapAbsoluteMouseLparamX(raw_x, 1920, 3840);
        const double engine_u = static_cast<double>(lparam_x) / 3840.0;
        const double expected_u = static_cast<double>(raw_x % 1920) / 1920.0;
        if (std::fabs(engine_u - expected_u) > 1.0e-6) return 17;
    }
    if (std::fabs(RemapNormalizedCursorX(0.25f, 1920, 3840) - 0.5f) > 1.0e-5f) return 18;
    if (std::fabs(RemapNormalizedCursorX(0.75f, 1920, 3840) - 0.5f) > 1.0e-5f) return 19;

    // 5. History mask sanitization (`eyestate.cpp`: bit 32 requires bit 2) & INI parser.
    if (SanitizeHistoryMask(63) != 63) return 20;
    if (SanitizeHistoryMask(32) != 0) return 21;
    if (SanitizeHistoryMask(34) != 34) return 22;

    const auto ini = ParseControlIniText(
        "[control]\nipd_mm=65.5\nconvergence_m=2.25\nhistory_mask=63\ntile_hold=2\nas_once=16\n");
    if (std::fabs(ini.ipd_mm - 65.5f) > 1.0e-4f) return 23;
    if (std::fabs(ini.convergence_m - 2.25f) > 1.0e-4f) return 24;
    if (ini.history_mask != 63 || ini.tile_hold != 2 || ini.as_once != 16) return 25;

    if (kLostiFix101MatchedHashes + kLostiFix101MissingHashes != kLostiFix101TotalHashes) return 26;
    return 0;
}
"""
        with tempfile.TemporaryDirectory() as td:
            tdir = pathlib.Path(td)
            cpp_path = tdir / "test_control_math.cpp"
            bin_path = tdir / "test_control_math"
            cpp_path.write_text(harness, encoding="utf-8")
            comp = subprocess.run(
                [
                    cxx,
                    "-std=c++20",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    f"-I{CONTROL_DIR / 'include'}",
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
                [str(bin_path)], capture_output=True, text=True, check=False
            )
            self.assertEqual(run_res.returncode, 0, f"C++20 parity binary exited {run_res.returncode}")

    def test_build_win_control_dry_run_and_install_paths(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            xdg_data = root / "xdg-data"
            target_dir = root / "target-win"
            absent_xwin = root / "absent-xwin"
            env = {
                **os.environ,
                "FLAT3D_XWIN_DIR": str(absent_xwin),
                "CARGO_TARGET_DIR": str(target_dir),
                "XDG_DATA_HOME": str(xdg_data),
            }

            res = subprocess.run(
                ["bash", str(BUILD_WIN_SH), "--control", "--install", "--dry-run"],
                capture_output=True,
                text=True,
                env=env,
                check=False,
            )
            self.assertEqual(res.returncode, 0, res.stderr + res.stdout)
            self.assertIn("cmake/clang-cl-xwin.cmake", res.stdout)
            self.assertIn("games/control", res.stdout)
            self.assertIn(f"{target_dir}/control-cmake", res.stdout)
            self.assertIn("dist/games/control/version.dll", res.stdout)
            self.assertIn(f"{xdg_data}/flat3d/bin/control-sbs/version.dll", res.stdout)

            res_target = subprocess.run(
                ["bash", str(BUILD_WIN_SH), "--target", "control", "--dry-run"],
                capture_output=True,
                text=True,
                env=env,
                check=False,
            )
            self.assertEqual(res_target.returncode, 0, res_target.stderr + res_target.stdout)
            self.assertIn("dist/games/control/version.dll", res_target.stdout)
            self.assertNotIn("install -Dm755", res_target.stdout)


if __name__ == "__main__":
    unittest.main()
