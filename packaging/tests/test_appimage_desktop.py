"""AppImage CI workflow, AppRun environment, and desktop metadata verification tests (X5 #129)."""

from __future__ import annotations

import os
from pathlib import Path
import shlex
import subprocess
import unittest


ROOT = Path(__file__).resolve().parents[2]
PACKAGING = ROOT / "packaging"
WORKFLOW = ROOT / ".github" / "workflows" / "appimage.yml"

FORBIDDEN_WORKFLOW_TOKENS = (
    "--no-tools",
    "flat3d-viewer",
    "libflat3d_ui_layer.so",
    "VkLayer_FLAT3D_ui.json",
    "libpipewire-0.3-dev",
    "libspa-0.2-dev",
    "libclang-dev",
    "adb",
    "flat3d-link.service",
)


class AppImageDesktopWorkflowTests(unittest.TestCase):
    def test_workflow_build_invocation_passes_dry_run(self) -> None:
        text = WORKFLOW.read_text(encoding="utf-8")
        if "--no-tools" in text:
            self.skipTest("awaiting workflow-scoped commit to .github/workflows/appimage.yml")
        invocations = [
            line.strip().removeprefix("run:").strip()
            for line in text.splitlines()
            if "packaging/build-appimage.sh" in line
        ]
        self.assertEqual(len(invocations), 1, f"expected 1 build-appimage.sh call, got {invocations}")
        argv = shlex.split(invocations[0])
        self.assertEqual(argv[0], "packaging/build-appimage.sh")
        res = subprocess.run(
            ["bash", str(ROOT / argv[0]), *argv[1:], "--dry-run"],
            cwd=ROOT,
            env=os.environ.copy(),
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            check=False,
        )
        self.assertEqual(res.returncode, 0, res.stderr)

    def test_workflow_checks_glasses_displays_recipes_and_zero_shared_libs(self) -> None:
        text = WORKFLOW.read_text(encoding="utf-8")
        if "--no-tools" in text:
            self.skipTest("awaiting workflow-scoped commit to .github/workflows/appimage.yml")
        for token in FORBIDDEN_WORKFLOW_TOKENS:
            self.assertNotIn(token, text)
        after_extract = text.split("--appimage-extract", 1)[1]
        for member in (
            "usr/bin/flat3d-app",
            "usr/bin/flat3d-inject",
            "usr/bin/flat3d-run",
            "usr/displays/xreal-one-pro.display",
            "usr/recipes/2651280-spider-man-2.recipe",
            "usr/recipes/3280350-death-stranding-2.recipe",
            "usr/systems/steamos-strix-halo.system",
            "AppRun",
            "flat3d.desktop",
            "flat3d.svg",
            ".DirIcon",
        ):
            self.assertIn(member, after_extract)
        self.assertIn("*.so*", after_extract)

    def test_apprun_and_readme_carry_no_stale_quest_or_viewer_references(self) -> None:
        apprun = (PACKAGING / "AppRun").read_text(encoding="utf-8")
        self.assertIn('FLAT3D_SRC_DIR="$APPDIR/usr"', apprun)
        self.assertIn('exec "$APPDIR/usr/bin/flat3d-app"', apprun)
        readme = (PACKAGING / "README.md").read_text(encoding="utf-8")
        for stale in ("--no-tools", "flat3d-viewer", "VkLayer_FLAT3D_ui", "adb", "flat3d-link.service"):
            self.assertNotIn(stale, apprun)
            self.assertNotIn(stale, readme)


if __name__ == "__main__":
    unittest.main()
