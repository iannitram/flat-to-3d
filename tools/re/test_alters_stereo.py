#!/usr/bin/env python3
"""Host checks for The Alters (`steam:1601570`, Unreal Engine 5) `dxgi.dll` stereo proxy (#490):
1. `dxgi.def` exports exactly the five forwarded dxgi functions, each defined in the source.
2. The eye offset and projection edit in `include/alters/stereo_math.hpp`, built and run with the
   host C++20 compiler.
3. `tools/build-win.sh --alters --dry-run` paths.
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
ALTERS_DIR = ROOT / "games" / "the-alters"
BUILD_WIN_SH = ROOT / "tools" / "build-win.sh"
HOOKS_DOC = ROOT / "docs" / "hooks" / "1601570-the-alters.md"

DXGI_EXPORTS = [
    "CreateDXGIFactory",
    "CreateDXGIFactory1",
    "CreateDXGIFactory2",
    "DXGIDeclareAdapterRemovalSupport",
    "DXGIGetDebugInterface1",
]

HARNESS = r"""
#include "alters/build_facts.hpp"
#include "alters/stereo_math.hpp"

#include <cmath>

using namespace alters::math;

namespace {
bool near(double a, double b, double eps = 1e-9) { return std::fabs(a - b) <= eps; }

// Unreal reversed-Z infinite-far projection as FFakeStereoRenderingDevice writes it.
void FakeDeviceMatrix(double* m, double fov_deg, double w, double h, double near_z) {
    for (int i = 0; i < 16; ++i) m[i] = 0.0;
    m[0] = 1.0 / std::tan(0.5 * fov_deg * kPi / 180.0);
    m[5] = m[0] * w / h;
    m[11] = 1.0;
    m[14] = near_z;
}

// Horizontal NDC of a view-space point (x right, z forward) through matrix m.
double NdcX(const double* m, double x, double z) { return (x * m[0] + z * m[8]) / z; }
}  // namespace

int main() {
    // Eye signs: left minus, right plus, other indices untouched; swap exchanges them.
    if (EyeSign(0, false) != -1 || EyeSign(1, false) != 1) return 1;
    if (EyeSign(-1, false) != 0 || EyeSign(2, false) != 0) return 2;
    if (EyeSign(0, true) != 1 || EyeSign(1, true) != -1) return 3;

    // Level camera facing +X: right is +Y. 64 mm at WorldToMeters 100 -> +-3.2 cm.
    {
        const Vec3 l = EyeOffset(Rotator{0, 0, 0}, -1, 64.0, 100.0);
        const Vec3 r = EyeOffset(Rotator{0, 0, 0}, 1, 64.0, 100.0);
        if (!near(l.x, 0) || !near(l.y, -3.2) || !near(l.z, 0)) return 4;
        if (!near(r.x, 0) || !near(r.y, 3.2) || !near(r.z, 0)) return 5;
    }
    // Yaw 90 (facing +Y): right is -X.
    {
        const Vec3 r = EyeOffset(Rotator{0, 90, 0}, 1, 64.0, 100.0);
        if (!near(r.x, -3.2, 1e-9) || !near(r.y, 0, 1e-9) || !near(r.z, 0)) return 6;
    }
    // Roll 90: right is -Z. Pitch alone leaves right on +Y.
    {
        const Vec3 r = EyeOffset(Rotator{0, 0, 90}, 1, 64.0, 100.0);
        if (!near(r.x, 0, 1e-9) || !near(r.y, 0, 1e-9) || !near(r.z, -3.2, 1e-9)) return 7;
        const Vec3 p = EyeOffset(Rotator{45, 0, 0}, 1, 64.0, 100.0);
        if (!near(p.x, 0, 1e-9) || !near(p.y, 3.2, 1e-9) || !near(p.z, 0, 1e-9)) return 8;
    }
    // Any rotation: the offset has length ipd/2 and is perpendicular to forward.
    {
        const Rotator rot{-17.0, 123.0, 31.0};
        const Vec3 o = EyeOffset(rot, -1, 64.0, 100.0);
        const double len = std::sqrt(o.x * o.x + o.y * o.y + o.z * o.z);
        if (!near(len, 3.2, 1e-9)) return 9;
        const double p = rot.pitch * kPi / 180.0, y = rot.yaw * kPi / 180.0;
        const double fx = std::cos(p) * std::cos(y), fy = std::cos(p) * std::sin(y), fz = std::sin(p);
        if (!near(o.x * fx + o.y * fy + o.z * fz, 0.0, 1e-9)) return 10;
    }

    // FOV validation.
    if (!IsUsableGameFov(90.0) || IsUsableGameFov(10.0) || IsUsableGameFov(175.0)) return 11;
    if (IsUsableGameFov(std::nan(""))) return 12;

    // Projection: original from a 90 degree device FOV at 1920x1080 per eye.
    {
        double l[16], r[16];
        FakeDeviceMatrix(l, 90.0, 1920.0, 1080.0, 10.0);
        FakeDeviceMatrix(r, 90.0, 1920.0, 1080.0, 10.0);
        const ProjectionEdit el = EditProjection(l, -1, 70.0, 64.0, 3.0);
        const ProjectionEdit er = EditProjection(r, 1, 70.0, 64.0, 3.0);
        if (!el.fov_applied || !er.fov_applied) return 13;
        const double m00 = 1.0 / std::tan(35.0 * kPi / 180.0);
        if (!near(l[0], m00) || !near(l[5], m00 * 1920.0 / 1080.0)) return 14;
        if (!(l[8] < 0.0 && r[8] > 0.0) || !near(l[8], -r[8])) return 15;
        if (!near(l[8], -m00 * 0.032 / 3.0)) return 16;
        // Rest of the matrix untouched.
        if (l[11] != 1.0 || l[14] != 10.0 || l[10] != 0.0 || l[15] != 0.0) return 17;

        // Zero disparity at the convergence distance (300 cm), with eyes at -+3.2 cm.
        const double ul = NdcX(l, 0.0 + 3.2, 300.0);
        const double ur = NdcX(r, 0.0 - 3.2, 300.0);
        if (!near(ul, 0.0, 1e-12) || !near(ur, 0.0, 1e-12)) return 18;
        // Beyond convergence the disparity is uncrossed (right image right of the left image),
        // nearer than convergence it is crossed.
        if (!(NdcX(l, 3.2, 3000.0) < NdcX(r, -3.2, 3000.0))) return 19;
        if (!(NdcX(l, 3.2, 100.0) > NdcX(r, -3.2, 100.0))) return 20;
    }
    // Unusable FOV keeps the original M00/M11 but still adds convergence.
    {
        double m[16];
        FakeDeviceMatrix(m, 90.0, 1920.0, 1080.0, 10.0);
        const ProjectionEdit e = EditProjection(m, 1, std::nan(""), 64.0, 3.0);
        if (e.fov_applied || !near(m[0], 1.0, 1e-12) || !near(m[5], 1920.0 / 1080.0, 1e-12)) return 21;
        if (!near(m[8], 0.032 / 3.0)) return 22;
    }

    // Build facts: slot byte offsets and prologue lengths.
    if (alters::facts::kSlotCalculateStereoViewOffset * 8 != 0x58) return 23;
    if (alters::facts::kSlotGetStereoProjectionMatrix * 8 != 0x60) return 24;
    if (sizeof(alters::facts::kSlot11Prologue) != 16 || sizeof(alters::facts::kSlot12Prologue) != 15)
        return 25;
    return 0;
}
"""


class AltersStereoTests(unittest.TestCase):
    def test_dxgi_def_exports_match_forwarders(self) -> None:
        def_text = (ALTERS_DIR / "dxgi.def").read_text(encoding="utf-8")
        self.assertIn("LIBRARY dxgi", def_text)
        names = re.findall(r"^\s+(\w+)\s*$", def_text, re.M)
        self.assertEqual(names, DXGI_EXPORTS)
        src = (ALTERS_DIR / "src" / "proxy_dxgi.cpp").read_text(encoding="utf-8")
        for name in DXGI_EXPORTS:
            self.assertRegex(src, rf"HRESULT WINAPI {name}\(", name)
            self.assertIn(f'RealDxgiExport("{name}")', src)
        self.assertIn("GetSystemDirectoryW", src)

    def test_build_facts_match_hook_map(self) -> None:
        facts = (ALTERS_DIR / "include" / "alters" / "build_facts.hpp").read_text(encoding="utf-8")
        doc = HOOKS_DOC.read_text(encoding="utf-8").lower()
        for name in ("kTimeDateStamp", "kSizeOfImage", "kCheckSum", "kGEngineRva",
                     "kGetProjectionDataRetRva", "kFakeStereoVtableRva", "kGetProjectionDataRva"):
            m = re.search(rf"{name} = (0x[0-9a-fA-F]+);", facts)
            self.assertIsNotNone(m, name)
            self.assertIn(f"`0x{int(m.group(1), 16):x}`", doc.replace("0x0a40f00e", "0xa40f00e"), name)
        for name, off in (("kEngineStereoDeviceOffset", 0xFA8), ("kEngineStereoControllerOffset", 0xFB0),
                          ("kControllerSharedCountOffset", 0x8), ("kControllerWeakCountOffset", 0xC)):
            self.assertRegex(facts, rf"{name} = 0x{off:x};")

    def test_get_projection_data_entry_bytes_match_hook_map(self) -> None:
        src = (ALTERS_DIR / "src" / "stereo_device.cpp").read_text(encoding="utf-8")
        m = re.search(r"kGetProjectionDataEntry\[\] = \{([^}]*)\}", src)
        self.assertIsNotNone(m)
        entry = " ".join(f"{int(x, 16):02X}" for x in re.findall(r"0x[0-9A-Fa-f]{2}", m.group(1)))
        self.assertEqual(entry, "40 55 56 57 41 54 41 56 41 57 48 8D AC 24 18 F4 FF FF")
        self.assertIn(entry, HOOKS_DOC.read_text(encoding="utf-8"))

    def test_no_absolute_image_addresses(self) -> None:
        for path in [*(ALTERS_DIR / "include").rglob("*.hpp"), *(ALTERS_DIR / "src").rglob("*.cpp")]:
            text = path.read_text(encoding="utf-8")
            self.assertIsNone(re.search(r"0x14[0-9a-fA-F]{8}\b", text), f"{path}: absolute address")

    def test_stereo_math_host_cxx20(self) -> None:
        cxx = shutil.which("clang++") or shutil.which("g++")
        if not cxx:
            self.skipTest("no host C++20 compiler (clang++/g++) found")
        with tempfile.TemporaryDirectory() as td:
            tdir = pathlib.Path(td)
            cpp = tdir / "alters_math.cpp"
            exe = tdir / "alters_math"
            cpp.write_text(HARNESS, encoding="utf-8")
            comp = subprocess.run(
                [cxx, "-std=c++20", "-Wall", "-Wextra", "-Werror",
                 f"-I{ALTERS_DIR / 'include'}", str(cpp), "-o", str(exe)],
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(comp.returncode, 0, comp.stderr + comp.stdout)
            run = subprocess.run([str(exe)], capture_output=True, text=True, check=False)
            self.assertEqual(run.returncode, 0, f"stereo math check #{run.returncode} failed")

    def test_build_win_alters_dry_run(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            env = {
                **os.environ,
                "FLAT3D_XWIN_DIR": str(root / "absent-xwin"),
                "CARGO_TARGET_DIR": str(root / "target-win"),
                "XDG_DATA_HOME": str(root / "xdg-data"),
            }
            res = subprocess.run(
                ["bash", str(BUILD_WIN_SH), "--alters", "--install", "--dry-run"],
                cwd=ROOT, capture_output=True, text=True, env=env, check=False,
            )
            self.assertEqual(res.returncode, 0, res.stderr + res.stdout)
            self.assertIn("cmake/clang-cl-xwin.cmake", res.stdout)
            self.assertIn("games/the-alters", res.stdout)
            self.assertIn(f"{root / 'target-win'}/alters-cmake", res.stdout)
            self.assertIn("dist/games/the-alters/dxgi.dll", res.stdout)
            self.assertIn(f"{root / 'xdg-data'}/flat3d/bin/alters/dxgi.dll", res.stdout)

            res = subprocess.run(
                ["bash", str(BUILD_WIN_SH), "--target", "alters", "--dry-run"],
                cwd=ROOT, capture_output=True, text=True, env=env, check=False,
            )
            self.assertEqual(res.returncode, 0, res.stderr + res.stdout)
            self.assertIn("dist/games/the-alters/dxgi.dll", res.stdout)
            self.assertNotIn("install -Dm755", res.stdout)


if __name__ == "__main__":
    unittest.main()
