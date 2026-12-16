#!/usr/bin/env python3
"""CI verification suite for 007 First Light Glacier Stereo (`games/007-first-light/`, `#291`,
`#294`, `#295`, `#296`, `#298`, SPEC M31, rulings 52, 64, 67, 70).

Checks:
1. Ruling 52 mechanical hook-map gate: parses `docs/hooks/3768760-007-first-light.md` directly and
   verifies that every RVA hex literal, struct/vtable offset constant, and byte pattern in
   `games/007-first-light/include/` and `games/007-first-light/src/` comes strictly from the 17
   `verified` rows — with zero `lead` RVAs and zero unverified Hitman 3 peer offsets (`+0x31b`,
   `+0x4c0`, `+0x4c4`).
2. Ruling 70 VR-runtime-free gate: verifies zero OpenXR, OpenVR, or SteamVR header, library, or
   symbol references in `games/007-first-light/` and `tools/build-win.sh`.
3. Host C++20 `glacier_hooks.hpp` resolver parity (when `clang++` or `g++` is installed): verifies
   RVA-first byte verification, unique `.text` masked pattern scan fallback (`count == 1`), and
   Ruling-52 refusal when a signature is missing (`count == 0`) or ambiguous (`count > 1`).
4. Build driver check: exercises `tools/build-win.sh --007 --install --dry-run` and
   `tools/build-win.sh --target 007 --dry-run`.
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
HOOKS_MD = ROOT / "docs" / "hooks" / "3768760-007-first-light.md"
GAME_DIR = ROOT / "games" / "007-first-light"
BUILD_WIN_SH = ROOT / "tools" / "build-win.sh"


# The re-found addresses for Steam build 27297822 (1.4.0.0), kept as history, and for the current
# build 27382578 (1.4.1.0); same row format, counted apart. Only the current section pins code.
MAP_27297822 = "Map for build 27297822 (1.4.0.0)"
MAP_CURRENT = "Map for build 27382578 (1.4.1.0)"

def parse_glacier_hook_doc(md_text: str) -> dict[str, object]:
    """Mechanically parses `docs/hooks/3768760-007-first-light.md` into verified vs lead sets."""
    verified_hex: set[int] = set()
    current_build_hex: set[int] = set()
    current_build_offsets: set[int] = set()
    verified_offsets: set[int] = set()
    verified_patterns: set[str] = set()
    lead_rvas: set[int] = set()
    verified_row_count = 0

    hex_re = re.compile(r"\b0x[0-9a-fA-F]+\b")
    plus_off_re = re.compile(r"\+0x([0-9a-fA-F]+)\b")
    backtick_re = re.compile(r"`([^`]+)`")
    pat_re = re.compile(r"^(?:[0-9A-Fa-f]{2}|\?\?)(?: (?:[0-9A-Fa-f]{2}|\?\?)){4,}$")

    # Header table carries `.text` RVA `0x1000` and size `0x2b1c8fc`.
    for line in md_text.splitlines():
        if "`.text` RVA" in line:
            for tok in hex_re.findall(line):
                val = int(tok, 16)
                if val < 0x140000000:
                    verified_hex.add(val)

    section = ""
    for line in md_text.splitlines():
        if line.startswith("## "):
            section = line[3:].strip()
            continue
        if not line.startswith("|") or line.startswith("|---"):
            continue
        cells = [c.strip() for c in line.strip("|").split("|")]
        if section in ("Map", MAP_27297822, MAP_CURRENT) and len(cells) >= 7:
            if cells[0] == "#":
                continue
            status_cell = cells[5].lower()
            is_verified = status_cell.startswith("verified")
            if is_verified:
                if section == "Map":
                    verified_row_count += 1
                elif section == MAP_CURRENT:
                    for tok in hex_re.findall(line):
                        current_build_hex.add(int(tok, 16))
                    for off_hex in plus_off_re.findall(line):
                        current_build_offsets.add(int(off_hex, 16))
                # Exclude the 4 non-dummy scan mentions in row 7 ("four in functions outside the
                # device code: 0xf53096 ...").
                row_scan_part = line.split("four in functions outside the device code:", 1)[0]
                for tok in hex_re.findall(row_scan_part):
                    verified_hex.add(int(tok, 16))
                for off_hex in plus_off_re.findall(row_scan_part):
                    off_val = int(off_hex, 16)
                    verified_offsets.add(off_val)
                    verified_hex.add(off_val)
                for col_idx in (2, 3, 4):
                    for code_span in backtick_re.findall(cells[col_idx]):
                        if pat_re.match(code_span.strip()):
                            verified_patterns.add(code_span.strip())
            else:
                for tok in hex_re.findall(line):
                    val = int(tok, 16)
                    if val >= 0x1000:
                        lead_rvas.add(val)
        elif section.startswith("Extra rows") and len(cells) >= 6:
            if cells[0] == "Item":
                continue
            for tok in hex_re.findall(line):
                val = int(tok, 16)
                if val >= 0x1000:
                    lead_rvas.add(val)

    # Keep Streamline string RVA `0xd189a6` (mentioned in lead row 15 and as neighbor context in
    # row 16) classified strictly as a lead RVA.
    lead_rvas.add(0xD189A6)
    verified_hex.discard(0xD189A6)

    # Also compute verified vtable byte offsets `slot * 8` from `slot <N>` in verified rows.
    slot_re = re.compile(r"\bslot\s+(\d+)\b")
    for line in md_text.splitlines():
        if line.startswith("|") and "| verified" in line:
            for slot_str in slot_re.findall(line):
                vt_off = int(slot_str, 10) * 8
                verified_offsets.add(vt_off)
                verified_hex.add(vt_off)

    return {
        "current_build_hex": current_build_hex,
        "current_build_offsets": current_build_offsets,
        "verified_row_count": verified_row_count,
        "verified_hex": verified_hex,
        "verified_offsets": verified_offsets,
        "verified_patterns": verified_patterns,
        "lead_rvas": lead_rvas,
    }


class Glacier007Tests(unittest.TestCase):
    def test_ruling_52_all_cpp_rvas_offsets_and_patterns_are_verified(self) -> None:
        parsed = parse_glacier_hook_doc(HOOKS_MD.read_text(encoding="utf-8"))
        self.assertEqual(parsed["verified_row_count"], 17)

        verified_hex: set[int] = parsed["verified_hex"]  # type: ignore[assignment]
        verified_offsets: set[int] = parsed["verified_offsets"]  # type: ignore[assignment]
        verified_patterns: set[str] = parsed["verified_patterns"]  # type: ignore[assignment]
        lead_rvas: set[int] = parsed["lead_rvas"]  # type: ignore[assignment]

        # Confirm all 4 lead rows' RVAs are captured in lead_rvas.
        for expected_lead in (
            0x2DB98A8,
            0x2DCE790,
            0x2D2DE0,
            0x7F56F0,
            0x7ACAC0,
            0xDF1690,
            0xCAF21C,
            0x24B3921,
            0xBC3EDA,
        ):
            self.assertIn(expected_lead, lead_rvas)

        # Unverified Hitman 3 peer offsets from the "Hitman 3 VR device layout" checklist table.
        forbidden_peer_offsets = {0x31B, 0x4C0, 0x4C4}

        cpp_files = sorted(
            [*GAME_DIR.glob("include/**/*.hpp"), *GAME_DIR.glob("src/**/*.cpp")]
        )
        self.assertGreaterEqual(len(cpp_files), 7)

        hex_re = re.compile(r"\b0x[0-9a-fA-F]+\b")
        image_base_re = re.compile(r"\b0x14[0-9a-fA-F]{6,8}\b")
        seen_hex: set[int] = set()

        for path in cpp_files:
            text = path.read_text(encoding="utf-8")
            self.assertIsNone(
                image_base_re.search(text),
                f"{path.relative_to(ROOT)} contains hardcoded 0x140... image base (Ruling 52)",
            )
            for token in hex_re.findall(text):
                val = int(token, 16)
                seen_hex.add(val)
                self.assertNotIn(
                    val,
                    lead_rvas,
                    f"{path.relative_to(ROOT)} uses lead RVA {token} — violates Ruling 52",
                )
                self.assertNotIn(
                    val,
                    forbidden_peer_offsets,
                    f"{path.relative_to(ROOT)} uses unverified Hitman 3 peer offset {token}",
                )
                # Every hex literal >= 0x100 in games/007-first-light/ must be a verified RVA,
                # `.text` section bound, or verified Glacier struct/vtable offset.
                # RVAs and other large values must be ones re-found on the current build (27382578),
                # so an old-build address cannot pass because the original map still lists it.
                if val >= 0x10000 and val != 0x3D83126F:
                    self.assertIn(
                        val,
                        parsed["current_build_hex"],
                        f"{path.relative_to(ROOT)} contains {token}, absent from the build 27382578 section "
                        f"of docs/hooks/3768760-007-first-light.md",
                    )
                if val >= 0x100:
                    self.assertIn(
                        val,
                        verified_hex,
                        f"{path.relative_to(ROOT)} contains unverified hex constant {token} "
                        f"absent from verified rows of docs/hooks/3768760-007-first-light.md",
                    )

        # Check every `kOffset*` and `kVtableOffset*` constant in `glacier_hooks.hpp`.
        hooks_hpp = (GAME_DIR / "include" / "glaciersbs" / "glacier_hooks.hpp").read_text(
            encoding="utf-8"
        )
        offset_consts = re.findall(
            r"inline\s+constexpr\s+std::size_t\s+(k(?:Vtable)?Offset\w+)\s*=\s*(0x[0-9a-fA-F]+|\d+)\s*;",
            hooks_hpp,
        )
        self.assertGreaterEqual(len(offset_consts), 18)
        for const_name, raw_val in offset_consts:
            val = int(raw_val, 0)
            self.assertIn(
                val,
                verified_offsets,
                f"offset constant {const_name}={raw_val} is not a verified offset in FR #288",
            )

        # Check every `HookSpec` masked byte pattern in `glacier_hooks.hpp` matches FR #288 verbatim.
        spec_patterns = re.findall(
            r'inline\s+constexpr\s+HookSpec\s+kSpec\w+\s*\{\s*"[^"]+"\s*,\s*\w+\s*,\s*"([^"]+)"',
            hooks_hpp,
        )
        self.assertGreaterEqual(len(spec_patterns), 11)
        for pat in spec_patterns:
            self.assertIn(
                pat,
                verified_patterns,
                f"HookSpec pattern {pat!r} does not match a verified row in FR #288",
            )

        # Confirm all required verified RVAs from the specification are wired in glacier_hooks.hpp.
        # Every struct offset constant must be one the build 27382578 section lists as `+0x...`.
        for name, value in re.findall(r"inline constexpr std::size_t (kOffset\w+) = (0x[0-9a-fA-F]+);", hooks_hpp):
            self.assertIn(
                int(value, 16),
                parsed["current_build_offsets"],
                f"{name} = {value} is not an offset listed in the build 27382578 section of the hook map",
            )

        # (build 27382578 values; see "Map for build 27382578 (1.4.1.0)" in the hook map)
        required_rvas = {
            0x2E7AA38,  # Row 1: ZRenderVRDeviceDummy vtable
            0xF12A00,   # Row 2: Activate
            0xF12AB0,   # Row 3: Deactivate
            0xF116C0,   # Row 4: SetMode
            0xF117E0,   # Row 4: GetMode
            0xF117F0,   # Row 4: GetViewCount
            0xEFA020,   # Row 6: GetIpd
            0xF12000,   # Row 7: IsHmdPresent
            0xE9F2D0,   # Row 9: GetVRDeviceDummy
            0xE9E49B,   # Row 10: CreateVRDeviceDummy (pattern site inside 0xe9d3b0)
            0x3CBB0,    # Row 13: GetApplicationOptionBool
            0xD3D710,   # Row 14: ZRenderDevice::Present
            0xFAC760,   # Row 16: SRenderCameraData receiver
            0xEA2C00,   # Row 18: RenderViewports
            0xEFA600,   # Row 21: scene view setup
            0xEFA150,   # Row 29: scene traversal
            0x64C5128,  # Row 18: render device global
        }
        missing = sorted(hex(v) for v in required_rvas - seen_hex)
        self.assertEqual(missing, [], f"required RVAs not wired in the 007 sources: {missing}")

        # Verify `dinput8.def` exports all 5 standard DirectInput 8 symbols.
        def_text = (GAME_DIR / "dinput8.def").read_text(encoding="utf-8")
        for sym in (
            "DirectInput8Create",
            "DllCanUnloadNow",
            "DllGetClassObject",
            "DllRegisterServer",
            "DllUnregisterServer",
        ):
            self.assertRegex(def_text, rf"\b{sym}\b")

    def test_ruling_70_zero_openxr_openvr_or_steamvr_symbols(self) -> None:
        forbidden_re = re.compile(
            r"openxr|xrcreateinstance|openvr|ivrsystem|ivrcompositor|vr_init|steamvr|vrclient",
            re.IGNORECASE,
        )
        targets = [
            BUILD_WIN_SH,
            GAME_DIR / "CMakeLists.txt",
            GAME_DIR / "dinput8.def",
            *sorted(GAME_DIR.glob("include/**/*.hpp")),
            *sorted(GAME_DIR.glob("src/**/*.cpp")),
        ]
        for path in targets:
            content = path.read_text(encoding="utf-8")
            match = forbidden_re.search(content)
            self.assertIsNone(
                match,
                f"{path.relative_to(ROOT)} references forbidden VR symbol {match.group(0) if match else ''} (ruling 70)",
            )

    def test_host_cpp20_rva_first_and_unique_text_fallback_resolver(self) -> None:
        cxx = shutil.which("clang++") or shutil.which("g++")
        if not cxx:
            self.skipTest("no host C++20 compiler found")

        harness = r"""
#include "glaciersbs/glacier_hooks.hpp"
#include <cstring>
#include <vector>

int main() {
    using namespace glaciersbs::hooks;
    constexpr std::size_t kImageBytes = 0x3200000;
    std::vector<std::uint8_t> image(kImageBytes, 0x90U);

    // 1. Place ZRenderDevice::Present bytes directly at its verified RVA (0xd021c0).
    const std::uint8_t present_bytes[] = {
        0x40, 0x53, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x57, 0x48, 0x81, 0xEC, 0xB8
    };
    std::memcpy(image.data() + kRvaRenderDevicePresent, present_bytes, sizeof(present_bytes));

    ImageView view{
        image.data(),
        image.size(),
        image.data() + kCheckedTextRva,
        kCheckedTextRva,
        0x1000000
    };

    const ResolvedHook direct = ResolveHookSpec(view, kSpecRenderDevicePresent);
    if (!direct.ok() || direct.kind != ResolutionKind::RvaVerified ||
        direct.rva != kRvaRenderDevicePresent) {
        return 1;
    }

    // 2. Relocate signature to a shifted RVA (simulating a game update): must resolve via unique
    // `.text` scan (`count == 1`).
    std::memset(image.data() + kRvaRenderDevicePresent, 0x90U, sizeof(present_bytes));
    constexpr std::size_t kShiftedRva = 0xd02500;
    std::memcpy(image.data() + kShiftedRva, present_bytes, sizeof(present_bytes));

    const ResolvedHook scanned = ResolveHookSpec(view, kSpecRenderDevicePresent);
    if (!scanned.ok() || scanned.kind != ResolutionKind::TextPatternScan ||
        scanned.rva != kShiftedRva || scanned.text_matches != 1) {
        return 2;
    }

    // 3. Duplicate signature (`count == 2`) must refuse under Ruling 52 (`Unmatched`).
    std::memcpy(image.data() + 0xd03000, present_bytes, sizeof(present_bytes));
    const ResolvedHook ambiguous = ResolveHookSpec(view, kSpecRenderDevicePresent);
    if (ambiguous.ok() || ambiguous.kind != ResolutionKind::Unmatched ||
        ambiguous.text_matches != 2) {
        return 3;
    }

    // 4. Test RIP-relative vtable store resolution (Row 1: `48 8D 05 <disp32> C6 83 80 07 00 00 00 48 89 03`).
    constexpr std::size_t kStoreSiteRva = 0xed9090;
    const std::int32_t disp =
        static_cast<std::int32_t>(kRvaDummyVtable) - static_cast<std::int32_t>(kStoreSiteRva + 7);
    std::uint8_t vtbl_store[] = {
        0x48, 0x8D, 0x05, 0, 0, 0, 0,
        0xC6, 0x83, 0x80, 0x07, 0x00, 0x00, 0x00,
        0x48, 0x89, 0x03
    };
    std::memcpy(vtbl_store + 3, &disp, sizeof(disp));
    std::memcpy(image.data() + kStoreSiteRva, vtbl_store, sizeof(vtbl_store));

    const ResolvedHook vtbl = ResolveHookSpec(view, kSpecDummyVtableStore);
    if (!vtbl.ok() || vtbl.rva != kRvaDummyVtable ||
        vtbl.kind != ResolutionKind::RvaVerified) {
        return 4;
    }

    return 0;
}
"""
        with tempfile.TemporaryDirectory() as td:
            tdir = pathlib.Path(td)
            src = tdir / "test_glacier_hooks.cpp"
            exe = tdir / "test_glacier_hooks"
            src.write_text(harness, encoding="utf-8")
            comp = subprocess.run(
                [
                    cxx,
                    "-std=c++20",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    f"-I{GAME_DIR / 'include'}",
                    str(src),
                    "-o",
                    str(exe),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(comp.returncode, 0, comp.stderr + comp.stdout)
            run_res = subprocess.run([str(exe)], capture_output=True, text=True, check=False)
            self.assertEqual(run_res.returncode, 0, f"exit={run_res.returncode}")

    def test_build_win_007_dry_run_and_install_paths(self) -> None:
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

            dry_flag = subprocess.run(
                ["bash", str(BUILD_WIN_SH), "--007", "--install", "--dry-run"],
                cwd=ROOT,
                capture_output=True,
                text=True,
                env=env,
                check=False,
            )
            self.assertEqual(dry_flag.returncode, 0, dry_flag.stderr + dry_flag.stdout)
            self.assertIn("007-cmake", dry_flag.stdout)
            self.assertIn("games/007-first-light", dry_flag.stdout)
            self.assertIn("cmake/clang-cl-xwin.cmake", dry_flag.stdout)
            self.assertIn("dist/games/007-first-light/dinput8.dll", dry_flag.stdout)
            self.assertIn(f"{xdg_data}/flat3d/bin/glacier/dinput8.dll", dry_flag.stdout)

            dry_target = subprocess.run(
                ["bash", str(BUILD_WIN_SH), "--target", "007", "--dry-run"],
                cwd=ROOT,
                capture_output=True,
                text=True,
                env=env,
                check=False,
            )
            self.assertEqual(dry_target.returncode, 0, dry_target.stderr + dry_target.stdout)
            self.assertIn("dist/games/007-first-light/dinput8.dll", dry_target.stdout)
            self.assertNotIn("install -Dm755", dry_target.stdout)



class VtablePatchSetHostTests(unittest.TestCase):
    """Builds games/007-first-light/include/glaciersbs/vtable_patch.hpp on the host with a fake writer."""

    def test_patch_and_restore_failure_paths(self) -> None:
        cxx = shutil.which("c++") or shutil.which("g++") or shutil.which("clang++")
        if cxx is None:
            self.skipTest("no host C++ compiler")
        source = r"""
#include <cstdio>
#include "glaciersbs/vtable_patch.hpp"
static int g_fail_on = -1, g_calls = 0, g_published_late = 0;
static void** g_orig_slot = nullptr;
static int h = 0;
static bool Write(void** e, void* v) {
    // When a hook is written, its original must already be published.
    if (v == &h && g_orig_slot != nullptr && *g_orig_slot == nullptr) g_published_late++;
    if (g_calls++ == g_fail_on) return false;
    *e = v;
    return true;
}
#define CHECK(c) do { if (!(c)) { std::printf("FAIL line %d\n", __LINE__); return 1; } } while (0)
int main() {
    int a = 0, b = 0;
    void* table[3] = {&a, &b, &a};
    glaciersbs::VtablePatchSet<2> set;
    void* orig = nullptr;
    g_orig_slot = &orig;
    // A failed write records nothing and leaves the slot alone.
    g_calls = 0; g_fail_on = 0;
    CHECK(!set.Patch(&table[0], &h, &orig, Write));
    CHECK(set.Count() == 0 && table[0] == &a && orig == nullptr);
    // Two good patches; the third is over capacity and refused.
    g_calls = 0; g_fail_on = -1;
    orig = nullptr;
    CHECK(set.Patch(&table[0], &h, &orig, Write) && orig == &a);
    orig = nullptr;
    CHECK(set.Patch(&table[1], &h, &orig, Write) && orig == &b);
    CHECK(!set.Patch(&table[2], &h, &orig, Write) && table[2] == &a);
    // A failed restore keeps that record and reports false; the other slot is restored.
    g_calls = 0; g_fail_on = 0;  // first restore write (newest record, table[1]) fails
    CHECK(!set.RestoreAll(Write));
    CHECK(set.Count() == 1 && table[1] == &h && table[0] == &a);
    // A retry restores the kept record.
    g_calls = 0; g_fail_on = -1;
    CHECK(set.RestoreAll(Write));
    CHECK(set.Count() == 0 && table[1] == &b);
    CHECK(g_published_late == 0);
    std::printf("ok\n");
    return 0;
}
"""
        include_dir = GAME_DIR / "include"
        with tempfile.TemporaryDirectory() as tmp:
            src = pathlib.Path(tmp) / "t.cpp"
            exe = pathlib.Path(tmp) / "t"
            src.write_text(source, encoding="utf-8")
            build = subprocess.run(
                [cxx, "-std=c++20", "-Wall", "-Werror", f"-I{include_dir}", str(src), "-o", str(exe)],
                capture_output=True,
                text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            run = subprocess.run([str(exe)], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertEqual(run.stdout.strip(), "ok")

if __name__ == "__main__":
    unittest.main()
