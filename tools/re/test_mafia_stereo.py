"""Host tests for Mafia: The Old Country (`steam:1941540`) dxgi.dll stereo proxy (#500)."""

from __future__ import annotations

from pathlib import Path
import re
import subprocess
import unittest


ROOT = Path(__file__).resolve().parents[2]
MAFIA = ROOT / "games" / "mafia-the-old-country"


class MafiaStereoTests(unittest.TestCase):
    def test_build_win_mafia_dry_run(self) -> None:
        res = subprocess.run(
            ["bash", str(ROOT / "tools" / "build-win.sh"), "--mafia", "--dry-run"],
            cwd=ROOT,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            check=False,
        )
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertIn("mafia-the-old-country", res.stdout)
        self.assertIn("dxgi.dll", res.stdout)

    def test_dxgi_def_exports_match_forwarders(self) -> None:
        def_text = (MAFIA / "dxgi.def").read_text(encoding="utf-8")
        exports = [
            line.strip().split()[0]
            for line in def_text.splitlines()
            if line.strip() and not line.strip().startswith(("LIBRARY", "EXPORTS", ";"))
        ]
        self.assertEqual(
            exports,
            [
                "CreateDXGIFactory",
                "CreateDXGIFactory1",
                "CreateDXGIFactory2",
                "DXGIDeclareAdapterRemovalSupport",
                "DXGIGetDebugInterface1",
            ],
        )
        src_text = (MAFIA / "src" / "probe_dxgi.cpp").read_text(encoding="utf-8")
        for sym in exports:
            self.assertRegex(src_text, rf"\b{re.escape(sym)}\b")

    def test_cmake_links_no_dxgi_or_d3d12_import_libs(self) -> None:
        cmake_text = (MAFIA / "CMakeLists.txt").read_text(encoding="utf-8")
        link_block = cmake_text.split("target_link_libraries", 1)[1].split(")", 1)[0].split("PRIVATE", 1)[1].lower()
        self.assertNotIn("dxgi", link_block)
        self.assertNotIn("d3d12", link_block)


if __name__ == "__main__":
    unittest.main()
