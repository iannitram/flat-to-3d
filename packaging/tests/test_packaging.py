"""End-to-end stand-in tests for AppImage and Decky zip package assembly (X5 #129, #134)."""

from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import textwrap
import unittest
import zipfile


ROOT = Path(__file__).resolve().parents[2]
PACKAGING = ROOT / "packaging"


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

    def test_build_appimage_rejects_removed_no_tools_flag(self) -> None:
        res = call("build-appimage.sh", "--no-tools")
        self.assertEqual(res.returncode, 2)
        self.assertIn("usage: packaging/build-appimage.sh", res.stderr)

    def test_appimage_stand_in_stages_full_appdir_with_zero_shared_libs(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            bins = tmp_path / "bins"
            bins.mkdir()
            for name in ("flat3d-app", "flat3d-inject", "flat3d-run"):
                binary = bins / name
                binary.write_text(f"#!/bin/sh\necho {name}\n", encoding="utf-8")
                binary.chmod(0o755)

            downloads = tmp_path / "downloads"
            downloads.mkdir()
            manifest_out = tmp_path / "appdir-manifest.json"
            fake_tool = downloads / "appimagetool-x86_64.AppImage"
            fake_tool.write_text(
                textwrap.dedent(
                    """\
                    #!/usr/bin/env python3
                    import json, os, pathlib, sys
                    assert sys.argv[1] == "--runtime-file", sys.argv
                    runtime = pathlib.Path(sys.argv[2])
                    appdir = pathlib.Path(sys.argv[3])
                    out = pathlib.Path(sys.argv[4])
                    assert runtime.is_file()
                    entries = sorted(p.relative_to(appdir).as_posix() for p in appdir.rglob("*"))
                    links = {
                        p.relative_to(appdir).as_posix(): os.readlink(p)
                        for p in appdir.rglob("*")
                        if p.is_symlink()
                    }
                    execs = sorted(
                        p.relative_to(appdir).as_posix()
                        for p in appdir.rglob("*")
                        if p.is_file() and not p.is_symlink() and os.access(p, os.X_OK)
                    )
                    manifest = pathlib.Path(os.environ["FAKE_APPDIR_MANIFEST"])
                    manifest.write_text(
                        json.dumps({
                            "arch": os.environ.get("ARCH"),
                            "extract_and_run": os.environ.get("APPIMAGE_EXTRACT_AND_RUN"),
                            "entries": entries,
                            "links": links,
                            "execs": execs,
                        }),
                        encoding="utf-8",
                    )
                    out.write_bytes(b"FAKE-APPIMAGE")
                    out.chmod(0o755)
                    """
                ),
                encoding="utf-8",
            )
            fake_runtime = downloads / "runtime-x86_64"
            fake_runtime.write_bytes(b"FAKE-TYPE2-RUNTIME")

            tool_sha = hashlib.sha256(fake_tool.read_bytes()).hexdigest()
            runtime_sha = hashlib.sha256(fake_runtime.read_bytes()).hexdigest()
            pins = tmp_path / "pins"
            pins.write_text(
                "appimagetool.url: https://example.invalid/appimagetool-x86_64.AppImage\n"
                f"appimagetool.sha256: {tool_sha}\n"
                "appimage-runtime.url: https://example.invalid/runtime-x86_64\n"
                f"appimage-runtime.sha256: {runtime_sha}\n",
                encoding="utf-8",
            )

            fake_bin = tmp_path / "fake-bin"
            fake_bin.mkdir()
            fake_curl = fake_bin / "curl"
            fake_curl.write_text(
                textwrap.dedent(
                    """\
                    #!/usr/bin/env python3
                    import os, pathlib, shutil, sys
                    out_idx = sys.argv.index("-o") + 1
                    dest = pathlib.Path(sys.argv[out_idx])
                    name = sys.argv[-1].rsplit("/", 1)[-1]
                    src_dir = pathlib.Path(os.environ["FAKE_DOWNLOADS"])
                    shutil.copyfile(src_dir / name, dest)
                    """
                ),
                encoding="utf-8",
            )
            fake_curl.chmod(0o755)

            out_appimage = tmp_path / "dist" / "Dimensions-x86_64.AppImage"
            env = {
                "PATH": f"{fake_bin}:{os.environ['PATH']}",
                "XDG_CACHE_HOME": str(tmp_path / "cache"),
                "FAKE_APPDIR_MANIFEST": str(manifest_out),
                "FAKE_DOWNLOADS": str(downloads),
            }
            res = call(
                "build-appimage.sh",
                "--skip-build",
                "--bin-dir",
                str(bins),
                "--pins",
                str(pins),
                "--out",
                str(out_appimage),
                env=env,
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertTrue(out_appimage.is_file())

            manifest = json.loads(manifest_out.read_text(encoding="utf-8"))
            self.assertEqual(manifest["arch"], "x86_64")
            self.assertEqual(manifest["extract_and_run"], "1")
            entries = set(manifest["entries"])
            for expected in (
                "AppRun",
                "flat3d.desktop",
                "flat3d.svg",
                ".DirIcon",
                "usr/bin/flat3d-app",
                "usr/bin/flat3d-inject",
                "usr/bin/flat3d-run",
                "usr/flat3d-inject",
                "usr/flat3d-run",
                "usr/displays/xreal-one-pro.display",
                "usr/recipes/2651280-spider-man-2.recipe",
                "usr/recipes/3280350-death-stranding-2.recipe",
                "usr/systems/steamos-strix-halo.system",
            ):
                self.assertIn(expected, entries)
            for excluded in (
                "usr/displays/README.md",
                "usr/recipes/README.md",
                "usr/systems/README.md",
                "usr/bin/flat3d-viewer",
                "usr/bin/libflat3d_ui_layer.so",
                "usr/bin/VkLayer_FLAT3D_ui.json",
            ):
                self.assertNotIn(excluded, entries)
            self.assertFalse([e for e in entries if ".so" in Path(e).name])
            self.assertEqual(manifest["links"]["usr/flat3d-inject"], "bin/flat3d-inject")
            self.assertEqual(manifest["links"]["usr/flat3d-run"], "bin/flat3d-run")
            self.assertEqual(manifest["links"][".DirIcon"], "flat3d.svg")
            for executable in (
                "AppRun",
                "usr/bin/flat3d-app",
                "usr/bin/flat3d-inject",
                "usr/bin/flat3d-run",
            ):
                self.assertIn(executable, manifest["execs"])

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
            (root / "recipes" / "README.md").write_text("x", encoding="utf-8")
            (root / "displays").mkdir()
            (root / "displays" / "xreal-one-pro.display").write_text("x", encoding="utf-8")
            (root / "displays" / "README.md").write_text("x", encoding="utf-8")
            (root / "systems").mkdir()
            (root / "systems" / "steamos.system").write_text("x", encoding="utf-8")
            (root / "systems" / "README.md").write_text("x", encoding="utf-8")
            bins = Path(tmp) / "bins"
            bins.mkdir()
            for b in ("flat3d-inject", "flat3d-run"):
                (bins / b).write_text("#!/bin/sh\n", encoding="utf-8")
            out = Path(tmp) / "flat-to-3d.zip"
            res = call(
                "build-decky.sh",
                "--skip-build",
                "--root",
                str(root),
                "--bin-dir",
                str(bins),
                "--out",
                str(out),
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            with zipfile.ZipFile(out) as zf:
                names = set(zf.namelist())
                for expected in (
                    "flat-to-3d/dist/index.js",
                    "flat-to-3d/package.json",
                    "flat-to-3d/plugin.json",
                    "flat-to-3d/main.py",
                    "flat-to-3d/README.md",
                    "flat-to-3d/LICENSE",
                    "flat-to-3d/bin/flat3d-inject",
                    "flat-to-3d/bin/flat3d-run",
                    "flat-to-3d/bin/recipes/2651280-sm2.recipe",
                    "flat-to-3d/bin/displays/xreal-one-pro.display",
                    "flat-to-3d/bin/systems/steamos.system",
                ):
                    self.assertIn(expected, names)
                for excluded in (
                    "flat-to-3d/bin/recipes/README.md",
                    "flat-to-3d/bin/displays/README.md",
                    "flat-to-3d/bin/systems/README.md",
                    "flat-to-3d/bin/flat3d-viewer",
                    "flat-to-3d/bin/adb",
                ):
                    self.assertNotIn(excluded, names)

    def test_appimage_and_decky_dry_run_list_expected_payload(self) -> None:
        res = call("build-appimage.sh", "--dry-run")
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertIn("flat3d-app", res.stdout)
        self.assertIn("flat3d-inject", res.stdout)
        self.assertIn("flat3d-run", res.stdout)
        self.assertIn("usr/displays", res.stdout)
        self.assertIn("displays/*.display", res.stdout)
        self.assertNotIn("flat3d-viewer", res.stdout)
        self.assertNotIn("VkLayer_FLAT3D_ui", res.stdout)

        decky_res = call("build-decky.sh", "--dry-run")
        self.assertEqual(decky_res.returncode, 0, decky_res.stderr)
        self.assertIn("bin/displays", decky_res.stdout)
        self.assertIn("displays/*.display", decky_res.stdout)
        self.assertNotIn("flat3d-viewer", decky_res.stdout)


if __name__ == "__main__":
    unittest.main()
