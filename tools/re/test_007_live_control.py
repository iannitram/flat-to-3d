#!/usr/bin/env python3
"""Host checks for the 007 First Light `flat3d-live 1` control record (`games/007-first-light/`,
`#505`, SPEC M41, ruling 79).

Checks:
1. The C++ wire-format constants match `crates/engine/src/live_control.rs` (`HEADER`,
   `LIVE_CONTROL_ENV`, `LIVE_DEPTH_ENV`) and the poll interval stays inside 500..1000 ms.
2. The pure C++20 parser (`include/glaciersbs/live_control.hpp`) builds and runs on the host with
   `clang++` / `g++`, verifying valid, partial, and damaged `flat3d-live 1` records plus the
   depth-to-ipd mapping.
3. The poller is wired into the plugin: `CMakeLists.txt` compiles `src/live_control.cpp`,
   `proxy_dinput8.cpp` calls `InitLiveControlFromEnvironment`, `sbs_present.cpp` calls
   `PollLiveControl`, and `dummy_vr_probe.cpp` writes `LiveSeparationMetres`.
4. The record read path uses a fixed stack buffer and does not allocate (`std::string`,
   `std::vector`, `new`).
"""

from __future__ import annotations

import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
GAME_DIR = ROOT / "games" / "007-first-light"
HEADER = GAME_DIR / "include" / "glaciersbs" / "live_control.hpp"
POLLER = GAME_DIR / "src" / "live_control.cpp"
RUST_LIVE_CONTROL = ROOT / "crates" / "engine" / "src" / "live_control.rs"

HARNESS = r"""
#include "glaciersbs/live_control.hpp"

#include <string_view>

using namespace glaciersbs::live;

int main() {
    // 1. Valid full record: every field comes from the file.
    const ControlState v = ParseLiveControl(
        "flat3d-live 1\ndepth\t40\nstereo-3d\t0\nsbs\t0\nseq\t7\n", 50);
    if (!v.header_ok || v.depth != 40 || v.stereo_3d || v.sbs || v.seq != 7) return 1;

    // 2. Partial record: header and depth only, both switches stay on and seq is 0.
    const ControlState p = ParseLiveControl("flat3d-live 1\ndepth\t30\n", 50);
    if (!p.header_ok || p.depth != 30 || !p.stereo_3d || !p.sbs || p.seq != 0) return 2;

    // 3. Missing header: no record, the fallback depth is kept and nothing is claimed.
    const ControlState no_header = ParseLiveControl("depth\t40\nseq\t9\n", 77);
    if (no_header.header_ok || no_header.depth != 77 || !no_header.stereo_3d || !no_header.sbs)
        return 3;
    if (no_header.seq != 0) return 4;

    // 4. Damaged values: each field keeps its default (depth = fallback, switches on, seq 0).
    const ControlState damaged = ParseLiveControl(
        "flat3d-live 1\ndepth\tbad\nstereo-3d\tmaybe\nsbs\t\nseq\t99999999999999999999\n", 12);
    if (!damaged.header_ok || damaged.depth != 12 || !damaged.stereo_3d || !damaged.sbs) return 5;
    if (damaged.seq != 0) return 6;

    // 5. Tolerated: CRLF, surrounding whitespace and unknown keys.
    const ControlState tolerant =
        ParseLiveControl("flat3d-live 1\r\ndepth\t 55 \r\nfoo\tbar\r\nstereo-3d\ton\r\n", 5);
    if (!tolerant.header_ok || tolerant.depth != 55 || !tolerant.stereo_3d) return 7;
    if (tolerant.seq != 0) return 8;

    // 6. Depth-to-ipd mapping: 0 is flat, 50/100 of 64 mm is 32 mm, above max clamps.
    if (DepthToSeparationMillimetres(0, 100, 64.0f) != 0.0f) return 9;
    if (DepthToSeparationMillimetres(50, 100, 64.0f) != 32.0f) return 10;
    if (DepthToSeparationMillimetres(100, 100, 64.0f) != 64.0f) return 11;
    if (DepthToSeparationMillimetres(200, 100, 64.0f) != 64.0f) return 12;
    if (DepthToSeparationMillimetres(50, 0, 64.0f) != 0.0f) return 13;

    // 7. stereo-3d off forces the effective depth to 0 (centre view in both halves).
    ControlState off = v;  // depth 40, stereo_3d false
    if (EffectiveDepth(off) != 0) return 14;
    if (SeparationMillimetresFor(off, 64.0f, 100) != 0.0f) return 15;
    if (EffectiveDepth(p) != 30) return 16;
    if (SeparationMillimetresFor(p, 64.0f, 100) != 19.2f) return 17;

    // 8. The header constant is the engine's magic line.
    if (kHeader != "flat3d-live 1") return 18;

    return 0;
}
"""


class LiveControl007Tests(unittest.TestCase):
    def test_wire_constants_match_the_engine(self) -> None:
        rust = RUST_LIVE_CONTROL.read_text(encoding="utf-8")
        for const, value in (
            ("HEADER", "flat3d-live 1"),
            ("LIVE_CONTROL_ENV", "FLAT3D_LIVE_CONTROL"),
            ("LIVE_DEPTH_ENV", "FLAT3D_LIVE_DEPTH"),
        ):
            m = re.search(rf'{const}:\s*&str\s*=\s*"([^"]+)"', rust)
            self.assertIsNotNone(m, f"{const} not found in live_control.rs")
            self.assertEqual(m.group(1), value)

        header = HEADER.read_text(encoding="utf-8")
        for const, value in (
            ("kHeader", "flat3d-live 1"),
            ("kControlPathEnv", "FLAT3D_LIVE_CONTROL"),
            ("kDepthEnv", "FLAT3D_LIVE_DEPTH"),
        ):
            m = re.search(rf'{const}\s*=\s*"([^"]+)"', header)
            self.assertIsNotNone(m, f"{const} not found in live_control.hpp")
            self.assertEqual(m.group(1), value)

        poll = re.search(r"kPollIntervalMs\s*=\s*(\d+)U", header)
        self.assertIsNotNone(poll)
        self.assertGreaterEqual(int(poll.group(1)), 500)
        self.assertLessEqual(int(poll.group(1)), 1000)

    def test_live_control_parser_and_depth_map_on_host(self) -> None:
        cxx = shutil.which("clang++") or shutil.which("g++")
        if not cxx:
            self.skipTest("no host C++20 compiler (clang++/g++) found")
        with tempfile.TemporaryDirectory() as td:
            tdir = pathlib.Path(td)
            cpp = tdir / "live_control_test.cpp"
            exe = tdir / "live_control_test"
            cpp.write_text(HARNESS, encoding="utf-8")
            comp = subprocess.run(
                [
                    cxx,
                    "-std=c++20",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    f"-I{GAME_DIR / 'include'}",
                    str(cpp),
                    "-o",
                    str(exe),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(comp.returncode, 0, comp.stderr + comp.stdout)
            run = subprocess.run(
                [str(exe)], capture_output=True, text=True, check=False
            )
            self.assertEqual(
                run.returncode, 0, f"live control check #{run.returncode} failed"
            )

    def test_poller_is_wired_into_the_plugin(self) -> None:
        cmake = (GAME_DIR / "CMakeLists.txt").read_text(encoding="utf-8")
        self.assertIn("src/live_control.cpp", cmake)

        proxy = (GAME_DIR / "src" / "proxy_dinput8.cpp").read_text(encoding="utf-8")
        self.assertIn("InitLiveControlFromEnvironment();", proxy)

        present = (GAME_DIR / "src" / "sbs_present.cpp").read_text(encoding="utf-8")
        self.assertRegex(present, r"\bPollLiveControl\(\);")

        probe = (GAME_DIR / "src" / "dummy_vr_probe.cpp").read_text(encoding="utf-8")
        self.assertIn("LiveSeparationMetres()", probe)

    def test_record_read_path_does_not_allocate(self) -> None:
        poller = POLLER.read_text(encoding="utf-8")
        self.assertIn("char buffer[", poller)
        self.assertIsNone(
            re.search(r"std::string(?!_view)", poller),
            "record read path must not allocate a std::string",
        )
        self.assertIsNone(
            re.search(r"std::vector", poller),
            "record read path must not allocate a std::vector",
        )
        self.assertIsNone(
            re.search(r"\bnew\b", poller), "record read path must not allocate"
        )
        self.assertIsNone(
            re.search(r"\bmalloc\b", poller), "record read path must not allocate"
        )


if __name__ == "__main__":
    unittest.main()
