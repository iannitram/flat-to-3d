"""Stand-in tests for AppImage and Decky zip package assembly."""

from __future__ import annotations

import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
import zipfile


ROOT = Path(__file__).resolve().parents[2]
PACKAGING = ROOT / "packaging"
APPIMAGETOOL_URL = "https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage"
APPIMAGETOOL_SHA = "ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0"
RUNTIME_URL = "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64"
RUNTIME_SHA = "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d"


def call(script: str, *args: str, env: dict[str, str] | None = None) -> subprocess.CompletedProcess[str]:
    merged = os.environ.copy()
    if env:
        merged.update(env)
    return subprocess.run(
        ["bash", str(PACKAGING / script), *args],
        cwd=ROOT,
        env=merged,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )


class PackagingTests(unittest.TestCase):
    def test_payload_bin_lists_only_inject_and_run(self) -> None:
        res = subprocess.run(
            ["bash", "-c", f'. "{PACKAGING / "lib.sh"}" && printf "%s\\n" "${{PAYLOAD_BIN[@]}}"'],
            cwd=ROOT,
            text=True,
            capture_output=True,
            check=True,
        )
        self.assertEqual(res.stdout.splitlines(), ["flat3d-inject", "flat3d-run"])

    def test_decky_zip_stages_binaries_and_shipped_data(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            (root / "decky" / "dist").mkdir(parents=True)
            for name in ("package.json", "plugin.json", "main.py", "README.md"):
                (root / "decky" / name).write_text("x", encoding="utf-8")
            (root / "decky" / "dist" / "index.js").write_text("x", encoding="utf-8")
            (root / "LICENSE").write_text("GPL-3.0", encoding="utf-8")
            (root / "recipes").mkdir()
            (root / "recipes" / "2651280-sm2.recipe").write_text("x", encoding="utf-8")
            (root / "displays").mkdir()
            (root / "displays" / "xreal-one-pro.display").write_text("x", encoding="utf-8")
            (root / "displays" / "README.md").write_text("x", encoding="utf-8")
            (root / "systems").mkdir()
            (root / "systems" / "steamos.system").write_text("x", encoding="utf-8")
            bins = Path(tmp) / "bins"
            bins.mkdir()
            for b in ("flat3d-inject", "flat3d-run"):
                (bins / b).write_text("#!/bin/sh\n", encoding="utf-8")
            out = Path(tmp) / "flat-to-3d.zip"
            res = call("build-decky.sh", "--skip-build", "--root", str(root), "--bin-dir", str(bins), "--out", str(out))
            self.assertEqual(res.returncode, 0, res.stderr)
            with zipfile.ZipFile(out) as zf:
                names = set(zf.namelist())
                self.assertIn("flat-to-3d/bin/flat3d-inject", names)
                self.assertIn("flat-to-3d/bin/flat3d-run", names)
                self.assertIn("flat-to-3d/bin/recipes/2651280-sm2.recipe", names)
                self.assertIn("flat-to-3d/bin/displays/xreal-one-pro.display", names)
                self.assertNotIn("flat-to-3d/bin/displays/README.md", names)
                self.assertIn("flat-to-3d/bin/systems/steamos.system", names)

    def test_appimage_and_decky_dry_run_list_expected_payload(self) -> None:
        res = call("build-appimage.sh", "--dry-run")
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertIn("flat3d-app", res.stdout)
        self.assertIn("flat3d-inject", res.stdout)
        self.assertIn("flat3d-run", res.stdout)
        self.assertIn("usr/displays", res.stdout)
        self.assertIn("displays/*.display", res.stdout)

        decky_res = call("build-decky.sh", "--dry-run")
        self.assertEqual(decky_res.returncode, 0, decky_res.stderr)
        self.assertIn("bin/displays", decky_res.stdout)
        self.assertIn("displays/*.display", decky_res.stdout)


if __name__ == "__main__":
    unittest.main()
