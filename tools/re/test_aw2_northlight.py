#!/usr/bin/env python3
"""Ruling-52 static verification, WR (#289) hook/offset parity, ER (#450) honesty check, and
`tools/build-win.sh --aw2` dry-run tests for Alan Wake 2 (`epic:AlanWake2`, Northlight Engine,
`#450`, `#299`, `#300`, `#301`)."""

from __future__ import annotations

import os
import pathlib
import re
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
HOOKS_MD = ROOT / "docs" / "hooks" / "epic-alan-wake-2.md"
EPIC_LAUNCHER_MD = ROOT / "docs" / "notes" / "research" / "epic-steamos-launcher.md"
HEROIC_LAUNCH_MD = ROOT / "docs" / "notes" / "aw2-heroic-launch.md"
HEROIC_FILES_MD = ROOT / "docs" / "notes" / "research" / "games" / "epic-alan-wake-2-heroic-files.md"
AW2_PROXY_DIR = ROOT / "games" / "alan-wake-2" / "proxy"
AW2_SRC_DIR = AW2_PROXY_DIR / "src"
AW2_RECIPE = ROOT / "recipes" / "epic-alan-wake-2.recipe"
BUILD_WIN_SH = ROOT / "tools" / "build-win.sh"


def _norm_hex_pattern(raw: str) -> str:
    return " ".join(tok.upper() for tok in raw.strip().split())


def _parse_wr_hook_doc() -> dict:
    text = HOOKS_MD.read_text(encoding="utf-8")

    # 1. Build identity (Epic 1.2.11, 61,416,960 bytes, SHA-256).
    size_match = re.search(r"`AlanWake2\.exe`\s*\(x64,\s*([0-9,]+)\s*bytes", text)
    sha_match = re.search(r"\|\s*SHA-256\s*\|\s*`([0-9a-f]{64})`\s*\|", text)
    build_match = re.search(r"\|\s*Store build\s*\|\s*Epic\s+`([^`]+)`", text)
    assert size_match and sha_match and build_match, "failed to parse Build table in epic-alan-wake-2.md"

    # 2. Hooks table: split `verified` vs `lead` rows.
    hooks_sec = text.split("## Hooks", 1)[1].split("\n## ", 1)[0]
    verified_hooks: dict[int, str] = {}
    verified_callsites: dict[int, str] = {}
    lead_hook_rvas: set[int] = set()

    for line in hooks_sec.splitlines():
        if not line.startswith("|") or line.startswith("|---") or line.startswith("| Hook |"):
            continue
        cells = [c.strip() for c in line.strip("|").split("|")]
        if len(cells) < 6:
            continue
        rva_cell, pat_cell, status_cell = cells[2], cells[3], cells[5]
        is_verified = status_cell.startswith("`verified`")
        if is_verified:
            if "function:" in pat_cell and "call site" in pat_cell:
                fn_rva = int(re.search(r"function\s+`(0x[0-9a-fA-F]+)`", rva_cell).group(1), 16)
                fn_pat = re.search(r"function:\s*`([^`]+)`", pat_cell).group(1)
                cs_rva = int(
                    re.search(r"call site\s*\(pattern at\s*`(0x[0-9a-fA-F]+)`\)", pat_cell).group(1),
                    16,
                )
                cs_pat = re.search(r"call site[^:]*:\s*`([^`]+)`", pat_cell).group(1)
                verified_hooks[fn_rva] = _norm_hex_pattern(fn_pat)
                verified_callsites[cs_rva] = _norm_hex_pattern(cs_pat)
            else:
                rva = int(re.search(r"`(0x[0-9a-fA-F]+)`", rva_cell).group(1), 16)
                pat = re.search(r"`([^`]+)`", pat_cell).group(1)
                verified_hooks[rva] = _norm_hex_pattern(pat)
        elif status_cell.startswith("`lead`"):
            for raw_hex in re.findall(r"0x[0-9a-fA-F]+", rva_cell + " " + cells[4]):
                val = int(raw_hex, 16)
                if val >= 0x100000:
                    lead_hook_rvas.add(val)

    # Remove any verified target RVA that was merely cross-referenced inside a lead's "How found" note.
    lead_hook_rvas -= set(verified_hooks.keys())
    lead_hook_rvas -= set(verified_callsites.keys())

    # 3. View layout: double-precision offsets (`verified` vs `lead`) and 14 `verified` float offsets.
    layout_sec = text.split("## View layout", 1)[1].split("\n## ", 1)[0]
    double_part, float_part = layout_sec.split("**Float shader copies**", 1)

    verified_double_offsets: set[int] = set()
    lead_double_offsets: set[int] = set()
    for line in double_part.splitlines():
        if line.startswith("| `+0x"):
            cells = [c.strip() for c in line.strip("|").split("|")]
            off = int(re.search(r"\+(0x[0-9a-fA-F]+)", cells[0]).group(1), 16)
            if "`lead`" in cells[1]:
                lead_double_offsets.add(off)
            else:
                verified_double_offsets.add(off)

    verified_float_offsets: dict[int, str] = {}
    for line in float_part.splitlines():
        if line.startswith("| `+0x"):
            cells = [c.strip() for c in line.strip("|").split("|")]
            off = int(re.search(r"\+(0x[0-9a-fA-F]+)", cells[0]).group(1), 16)
            const_name = re.search(r"`(g_\w+)`", cells[1]).group(1)
            verified_float_offsets[off] = const_name

    # 4. Historical 1.2.10 RVAs (must never be used in 1.2.11 code).
    hist_sec = text.split("## Earlier build", 1)[1]
    old_1_2_10_rvas: set[int] = set()
    for line in hist_sec.splitlines():
        if line.startswith("| `") or line.startswith("| Present"):
            cells = [c.strip() for c in line.strip("|").split("|")]
            for raw_hex in re.findall(r"0x[0-9a-fA-F]+", cells[1]):
                old_1_2_10_rvas.add(int(raw_hex, 16))

    return {
        "expected_size": int(size_match.group(1).replace(",", "")),
        "expected_sha256": sha_match.group(1),
        "expected_build": build_match.group(1),
        "verified_hooks": verified_hooks,
        "verified_callsites": verified_callsites,
        "lead_hook_rvas": lead_hook_rvas,
        "verified_double_offsets": verified_double_offsets,
        "lead_double_offsets": lead_double_offsets,
        "verified_float_offsets": verified_float_offsets,
        "old_1_2_10_rvas": old_1_2_10_rvas,
    }


class Aw2NorthlightTests(unittest.TestCase):
    def test_patterns_rs_matches_all_eight_verified_wr_hooks_and_zero_leads(self):
        doc = _parse_wr_hook_doc()
        self.assertEqual(len(doc["verified_hooks"]), 14)
        self.assertEqual(len(doc["verified_double_offsets"]), 6)
        self.assertEqual(len(doc["lead_double_offsets"]), 2)
        self.assertEqual(len(doc["verified_float_offsets"]), 14)

        patterns_rs = (AW2_SRC_DIR / "patterns.rs").read_text(encoding="utf-8")

        # Verify pinned Epic 1.2.11 size and SHA-256 constants match WR (#289).
        size_const = int(
            re.search(r"pub const EXPECTED_EXE_SIZE:\s*u64\s*=\s*([0-9_]+);", patterns_rs)
            .group(1)
            .replace("_", "")
        )
        sha_const = re.search(
            r'pub const EXPECTED_EXE_SHA256:\s*&str\s*=\s*"([0-9a-f]{64})";',
            patterns_rs,
        ).group(1)
        self.assertEqual(size_const, doc["expected_size"])
        self.assertEqual(sha_const, doc["expected_sha256"])

        # Extract every `pub const ...: HookSpec = HookSpec { ... }` literal plus verified helper
        # signature pairs (`ACQUIRE_ACTIVE_CMD_LIST_*`, `RELEASE_ACTIVE_CMD_LIST_*`) in patterns.rs.
        code_hooks: dict[int, str] = {}
        for block in re.findall(
            r"pub const \w+:\s*HookSpec\s*=\s*HookSpec\s*\{([^}]+)\}", patterns_rs, re.S
        ):
            rva = int(re.search(r"rva:\s*(0x[0-9a-fA-F]+)", block).group(1), 16)
            pat = re.search(r'pattern:\s*"([^"]+)"', block).group(1)
            code_hooks[rva] = _norm_hex_pattern(pat)
        for prefix in ("ACQUIRE_ACTIVE_CMD_LIST", "RELEASE_ACTIVE_CMD_LIST"):
            rva = int(
                re.search(
                    rf"pub const {prefix}_RVA:\s*usize\s*=\s*(0x[0-9a-fA-F]+);",
                    patterns_rs,
                ).group(1),
                16,
            )
            pat = _norm_hex_pattern(
                re.search(
                    rf'pub const {prefix}_PATTERN:\s*&str\s*=\s*"([^"]+)";',
                    patterns_rs,
                ).group(1)
            )
            code_hooks[rva] = pat

        self.assertEqual(
            code_hooks,
            doc["verified_hooks"],
            "patterns.rs HookSpec + helper signature table must match all 14 verified hook rows 1-to-1",
        )

        # Verify Present callsite constant (`0x204b704`) also matches WR #289.
        cs_rva = int(
            re.search(
                r"pub const DEVICE_PRESENT_CALLSITE_RVA:\s*usize\s*=\s*(0x[0-9a-fA-F]+);",
                patterns_rs,
            ).group(1),
            16,
        )
        cs_pat = _norm_hex_pattern(
            re.search(
                r'pub const DEVICE_PRESENT_CALLSITE_PATTERN:\s*&str\s*=\s*"([^"]+)";',
                patterns_rs,
            ).group(1)
        )
        self.assertEqual({cs_rva: cs_pat}, doc["verified_callsites"])

    def test_view_stereo_rs_uses_only_verified_offsets_and_zero_lead_or_image_base_literals(self):
        doc = _parse_wr_hook_doc()
        view_rs = (AW2_SRC_DIR / "view_stereo.rs").read_text(encoding="utf-8")

        f64_offsets: set[int] = set()
        f32_offsets: set[int] = set()
        for name, raw_hex in re.findall(
            r"pub const (OFFSET_\w+):\s*usize\s*=\s*(0x[0-9a-fA-F]+);", view_rs
        ):
            val = int(raw_hex, 16)
            if name.endswith("_F64"):
                f64_offsets.add(val)
            elif name.endswith("_F32"):
                f32_offsets.add(val)
            else:
                self.fail(f"unexpected offset constant naming: {name}")

        self.assertEqual(f64_offsets, doc["verified_double_offsets"])
        self.assertEqual(f32_offsets, set(doc["verified_float_offsets"].keys()))

        # Scan every `.rs` file in `games/alan-wake-2/proxy/src/` to forbid:
        # - Hardcoded 64-bit `0x140000000`+ image-base virtual addresses (9+ hex digits)
        # - Any `lead` double offset (`0x3c0`, `0x440`, `0x4a0`)
        # - Any `lead` hook RVA (`0x21befc0`, `0x204bf95`, `0x204c05e`, `0x204c000`, `0x204c02d`)
        # - Any retired Epic `1.2.10` RVA
        forbidden_hex_values = (
            doc["lead_double_offsets"]
            | {0x4A0}
            | doc["lead_hook_rvas"]
            | doc["old_1_2_10_rvas"]
        )
        rs_files = sorted(AW2_SRC_DIR.glob("*.rs"))
        self.assertGreaterEqual(len(rs_files), 5)
        for path in rs_files:
            src = path.read_text(encoding="utf-8")
            self.assertIsNone(
                re.search(r"0x14[0-9a-fA-F]{7,10}\b", src),
                f"{path}: hardcoded 0x140000000+ image-base literal violates Ruling 52",
            )
            for lit in re.findall(r"0x[0-9a-fA-F]+\b", src):
                val = int(lit, 16)
                self.assertNotIn(
                    val,
                    forbidden_hex_values,
                    f"{path}: forbidden lead or 1.2.10 hex literal {lit} violates Ruling 52",
                )

        # Confirm version.def exports all 17 version.dll ordinals `@1`..`@17`.
        version_def = (AW2_PROXY_DIR / "version.def").read_text(encoding="utf-8")
        ordinals = [int(x) for x in re.findall(r"@(\d+)\b", version_def)]
        self.assertEqual(ordinals, list(range(1, 18)))

    def test_epic_launcher_research_note_and_shipped_build_recipe_honesty(self):
        for hist_doc in (HEROIC_LAUNCH_MD, HEROIC_FILES_MD):
            content = hist_doc.read_text(encoding="utf-8")
            self.assertIn("Historical note (2026-12-06, ruling 76):", content)
            self.assertIn("epic-steamos-launcher.md", content)

        er_text = EPIC_LAUNCHER_MD.read_text(encoding="utf-8")
        questions_sec = er_text.split("## 3.", 1)[1].split("\n## 4.", 1)[0]
        question_blocks = questions_sec.split("### Question ")[1:]
        self.assertEqual(len(question_blocks), 5)
        for idx, qblock in enumerate(question_blocks, 1):
            self.assertIn(
                "pending owner run of sessions/er-epic-launcher.toml on Strix Halo",
                qblock,
                f"Question {idx} in epic-steamos-launcher.md must be marked pending",
            )

        recipe_text = AW2_RECIPE.read_text(encoding="utf-8")
        self.assertIn("store-key: epic:AlanWake2\n", recipe_text)
        self.assertIn("route: aw2\n", recipe_text)
        self.assertIn("stereo-status: build\n", recipe_text)
        self.assertIn("exe: AlanWake2.exe\n", recipe_text)

    def test_build_win_aw2_install_dry_run(self):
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

            aw2 = subprocess.run(
                ["bash", str(BUILD_WIN_SH), "--aw2", "--install", "--dry-run"],
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(aw2.returncode, 0, aw2.stderr + aw2.stdout)
            self.assertIn(
                "cargo build --locked --release -p flat3d-aw2-proxy --target x86_64-pc-windows-msvc",
                aw2.stdout,
            )
            self.assertIn(
                f"{target_dir}/x86_64-pc-windows-msvc/release/version.dll",
                aw2.stdout,
            )
            self.assertIn("dist/games/alan-wake-2/version.dll", aw2.stdout)
            self.assertIn(f"{xdg_data}/flat3d/bin/aw2/version.dll", aw2.stdout)

            aw2_dbg = subprocess.run(
                ["bash", str(BUILD_WIN_SH), "--target", "aw2", "--debug", "--dry-run"],
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(aw2_dbg.returncode, 0, aw2_dbg.stderr + aw2_dbg.stdout)
            self.assertIn(
                "cargo build --locked -p flat3d-aw2-proxy --target x86_64-pc-windows-msvc",
                aw2_dbg.stdout,
            )
            self.assertIn(
                f"{target_dir}/x86_64-pc-windows-msvc/debug/version.dll",
                aw2_dbg.stdout,
            )
            self.assertNotIn("install -Dm755", aw2_dbg.stdout)


if __name__ == "__main__":
    unittest.main()
