#!/usr/bin/env python3
"""CI verification suite for Marvel's Spider-Man 2 Full-SBS (`games/spiderman2/`, `#441`).

Checks:
1. Ruling 52 mechanical gate: every executable RVA hex constant in `games/spiderman2/include/`
   and `games/spiderman2/src/` exists in `games/spiderman2/map.toml` with `status = "verified"`,
   and zero `lead` or `pending` RVAs appear anywhere in `games/spiderman2/`.
2. Ruling 64/70 OpenXR-free gate: `games/spiderman2/` and `tools/build-spidy.sh` contain zero
   OpenXR or OpenVR header, loader, or symbol linkage.
3. Build driver & PE import verifier (`tools/build-spidy.sh --dry-run` and `--verify-pe`):
   accepts clean x86_64 PE32+ DLL fixtures and rejects synthetic PE32+ fixtures importing
   `openxr_loader.dll` or `xrCreateInstance`.
4. Converged fixed-screen stereo frustum math parity (both in Python and compiled as host C++20
   directly against `games/spiderman2/include/sm2sbs/stereo_math.hpp` when a C++20 compiler is
   installed): zero horizontal disparity at `z = convergence_m`, positive far parallax for
   `z > convergence_m`, and negative near parallax for `z < convergence_m`.
"""

from __future__ import annotations

import math
import pathlib
import re
import shutil
import struct
import subprocess
import tempfile
import tomllib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
SM2_DIR = ROOT / "games" / "spiderman2"
MAP_TOML = SM2_DIR / "map.toml"
BUILD_SCRIPT = ROOT / "tools" / "build-spidy.sh"


def build_synthetic_pe64(imports: list[tuple[str, list[str]]]) -> bytes:
    """Constructs a minimal valid x86_64 PE32+ DLL image with an `.rdata` import directory."""
    dos = bytearray(0x80)
    dos[0:2] = b"MZ"
    struct.pack_into("<I", dos, 0x3C, 0x80)

    pe_sig = b"PE\x00\x00"
    coff = struct.pack(
        "<HHIIIHH",
        0x8664,  # IMAGE_FILE_MACHINE_AMD64
        2,       # NumberOfSections (.text, .rdata)
        0,
        0,
        0,
        240,     # SizeOfOptionalHeader (PE32+)
        0x2022,  # EXECUTABLE_IMAGE | LARGE_ADDRESS_AWARE | DLL
    )

    rdata_rva = 0x2000
    rdata_raw = 0x600

    # Layout .rdata import directory at RVA 0x2000:
    # - (N + 1) * 20-byte IMAGE_IMPORT_DESCRIPTORs
    # - Per-DLL ILT (8 bytes * (M + 1)) and IAT (8 bytes * (M + 1))
    # - DLL ASCII strings and 2-byte-hint + ASCII symbol strings
    rdata = bytearray(0x1000)
    desc_table_size = (len(imports) + 1) * 20
    cursor = desc_table_size

    for idx, (dll_name, syms) in enumerate(imports):
        cursor = (cursor + 7) & ~7
        ilt_off = cursor
        cursor += (len(syms) + 1) * 8
        iat_off = cursor
        cursor += (len(syms) + 1) * 8

        dll_name_off = cursor
        dll_bytes = dll_name.encode("ascii") + b"\x00"
        rdata[cursor : cursor + len(dll_bytes)] = dll_bytes
        cursor += len(dll_bytes)

        for sym_i, sym in enumerate(syms):
            if cursor % 2:
                cursor += 1
            hn_off = cursor
            sym_bytes = struct.pack("<H", sym_i) + sym.encode("ascii") + b"\x00"
            rdata[cursor : cursor + len(sym_bytes)] = sym_bytes
            cursor += len(sym_bytes)
            hn_rva = rdata_rva + hn_off
            struct.pack_into("<Q", rdata, ilt_off + sym_i * 8, hn_rva)
            struct.pack_into("<Q", rdata, iat_off + sym_i * 8, hn_rva)

        struct.pack_into(
            "<IIIII",
            rdata,
            idx * 20,
            rdata_rva + ilt_off,
            0,
            0,
            rdata_rva + dll_name_off,
            rdata_rva + iat_off,
        )

    import_dir_size = desc_table_size if imports else 0
    import_dir_rva = rdata_rva if imports else 0

    opt = bytearray(240)
    struct.pack_into("<HBBIIIII", opt, 0, 0x20B, 14, 0, 0x200, 0x1000, 0, 0x1000, 0x1000)
    struct.pack_into("<QIIHHHHHHIIIIHHQQQQII", opt, 24,
                     0x180000000, 0x1000, 0x200, 6, 0, 0, 0, 6, 0, 0,
                     0x4000, 0x400, 0, 3, 0x0160,
                     0x100000, 0x1000, 0x100000, 0x1000, 0, 16)
    # Data directory [1] = Import Table (offset 112 + 8 = 120 in PE32+ OptionalHeader)
    struct.pack_into("<II", opt, 120, import_dir_rva, import_dir_size)

    sec_text = struct.pack(
        "<8sIIIIIIHHI",
        b".text\x00\x00\x00",
        0x200,
        0x1000,
        0x200,
        0x400,
        0,
        0,
        0,
        0,
        0x60000020,
    )
    sec_rdata = struct.pack(
        "<8sIIIIIIHHI",
        b".rdata\x00\x00",
        len(rdata),
        rdata_rva,
        len(rdata),
        rdata_raw,
        0,
        0,
        0,
        0,
        0x40000040,
    )

    image = bytearray(rdata_raw + len(rdata))
    image[0 : len(dos)] = dos
    pos = 0x80
    for chunk in (pe_sig, coff, opt, sec_text, sec_rdata):
        image[pos : pos + len(chunk)] = chunk
        pos += len(chunk)
    image[0x400] = 0xC3  # ret
    image[rdata_raw : rdata_raw + len(rdata)] = rdata
    return bytes(image)


class SpiderMan2SbsTests(unittest.TestCase):
    def test_ruling_52_every_cpp_rva_is_verified_in_map_toml(self) -> None:
        with open(MAP_TOML, "rb") as f:
            doc = tomllib.load(f)

        verified_rvas: dict[int, str] = {}
        unverified_rvas: dict[int, tuple[str, str]] = {}
        for item in doc["item"]:
            raw = item.get("sm2", "").strip()
            if not raw:
                continue
            val = int(raw, 16)
            status = item.get("status", "")
            if status == "verified":
                verified_rvas[val] = item.get("sig", "")
            else:
                unverified_rvas[val] = (item["name"], status)

        cpp_files = sorted(
            [*SM2_DIR.glob("include/**/*.hpp"), *SM2_DIR.glob("src/**/*.cpp")]
        )
        self.assertGreaterEqual(len(cpp_files), 8)

        hex_re = re.compile(r"\b0x[0-9a-fA-F]+\b")
        seen_verified: set[int] = set()
        for path in cpp_files:
            text = path.read_text(encoding="utf-8")
            for token in hex_re.findall(text):
                val = int(token, 16)
                self.assertNotIn(
                    val,
                    unverified_rvas,
                    f"{path.relative_to(ROOT)} references non-verified RVA {token} "
                    f"({unverified_rvas.get(val)}) — violates Ruling 52",
                )
                # Spider-Man2.exe image spans [0x40000, 0x0fffffff]; every constant in that
                # address range must be a verified entry in games/spiderman2/map.toml.
                if 0x40000 <= val <= 0x0FFFFFFF:
                    self.assertIn(
                        val,
                        verified_rvas,
                        f"{path.relative_to(ROOT)} contains unverified RVA constant {token} "
                        f"not marked verified in games/spiderman2/map.toml (Ruling 52)",
                    )
                    seen_verified.add(val)

        # Confirm core S2/S3 stereo hooks & calls are actively wired.
        required = {
            0x2C95200,  # view descriptor submit
            0x2C75560,  # lens ctor (12 args)
            0x2C76310,  # pose setter
            0x2D01600,  # offscreen render setup (placeEyes)
            0x2C9C780,  # view maintenance
            0x2C9C590,  # create offscreen view
            0xC2CA220,  # ViewContextManager global
            0xC2CA250,  # offscreen slots
            0x2D016D0,  # display setup
            0x2C6C110,  # RenderAlloc ring create
            0x2DB5E90,  # TimeScaleSystem::Update
            0xC323720,  # frame game time (pause gate)
            0x2C36A30,  # PrepareSrgbOverlay (cmd 0xaf)
            0x2C892E0,  # get Coherent UI texture wrapper
            0xC2C7C10,  # Coherent UI overlay manager
            0x2C828B0,  # submit render pass (Job Hi spawner)
            0x2CD0930,  # ClearRenderTarget (1-quad shader clear)
            0xCAC280,   # query UI mode enum
            0xB0F1170,  # UI mode singleton root
            0xD36460,   # PauseMapDisplayer init
        }
        self.assertTrue(required.issubset(seen_verified))

        # Verify every signature string in addresses.hpp matches map.toml word-for-word.
        addr_text = (SM2_DIR / "include" / "sm2sbs" / "addresses.hpp").read_text(
            encoding="utf-8"
        )
        for rva_val in required:
            expected_sig = verified_rvas[rva_val]
            if expected_sig and not expected_sig.startswith("RTTI"):
                self.assertIn(
                    f'"{expected_sig}"',
                    addr_text,
                    f"RVA 0x{rva_val:x} missing exact map.toml masked signature in addresses.hpp",
                )

    def test_zero_openxr_or_openvr_linkage(self) -> None:
        forbidden = (
            "openxr.h",
            "openxr_platform.h",
            "openxr_loader",
            "xrCreateInstance",
            "OpenXR-SDK",
            "openvr.h",
            "openvr_api",
        )
        targets = [
            BUILD_SCRIPT,
            SM2_DIR / "CMakeLists.txt",
            SM2_DIR / "version.def",
            *sorted(SM2_DIR.glob("include/**/*.hpp")),
            *sorted(SM2_DIR.glob("src/**/*.cpp")),
        ]
        for path in targets:
            content = path.read_text(encoding="utf-8")
            for needle in forbidden:
                self.assertNotIn(
                    needle,
                    content,
                    f"{path.relative_to(ROOT)} must not reference {needle}",
                )

    def test_build_spidy_dry_run_and_pe_verifier(self) -> None:
        dry = subprocess.run(
            ["bash", str(BUILD_SCRIPT), "--dry-run", "--install"],
            cwd=ROOT,
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(dry.returncode, 0, dry.stderr + dry.stdout)
        self.assertIn("games/spiderman2", dry.stdout)
        self.assertIn("clang-cl-xwin.cmake", dry.stdout)
        self.assertIn("sm2vr-sbs/version.dll", dry.stdout)
        self.assertNotIn("SpidyVR", dry.stdout)

        with tempfile.TemporaryDirectory() as td:
            tdir = pathlib.Path(td)
            clean_dll = tdir / "clean_version.dll"
            clean_dll.write_bytes(
                build_synthetic_pe64(
                    [
                        ("KERNEL32.dll", ["DisableThreadLibraryCalls", "InitOnceExecuteOnce"]),
                        ("d3d12.dll", ["D3D12CreateDevice"]),
                        ("dxgi.dll", ["CreateDXGIFactory1"]),
                    ]
                )
            )
            ok_res = subprocess.run(
                ["bash", str(BUILD_SCRIPT), "--verify-pe", str(clean_dll)],
                cwd=ROOT,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(ok_res.returncode, 0, ok_res.stderr + ok_res.stdout)
            self.assertIn("0 VR runtime imports", ok_res.stdout)

            bad_loader_dll = tdir / "bad_openxr_dll.dll"
            bad_loader_dll.write_bytes(
                build_synthetic_pe64(
                    [
                        ("KERNEL32.dll", ["GetLastError"]),
                        ("openxr_loader.dll", ["xrCreateInstance"]),
                    ]
                )
            )
            bad_res = subprocess.run(
                ["bash", str(BUILD_SCRIPT), "--verify-pe", str(bad_loader_dll)],
                cwd=ROOT,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(bad_res.returncode, 0)
            self.assertIn("forbidden VR runtime imports", bad_res.stderr)
            self.assertIn("openxr_loader.dll", bad_res.stderr)

    def test_converged_stereo_frustum_math_parity(self) -> None:
        # Python analytical check matching compute_converged_eyes in stereo_math.hpp
        ipd_m = 0.064
        conv_m = 2.50
        half_sep = 0.5 * ipd_m
        shift = half_sep / conv_m
        base_left, base_right = -0.8, 0.8
        width_px = 1920.0

        def project_px(eye_idx: int, world_x: float, world_z: float) -> float:
            cam_x = -half_sep if eye_idx == 0 else +half_sep
            tan_shift = +shift if eye_idx == 0 else -shift
            l_tan = base_left + tan_shift
            r_tan = base_right + tan_shift
            u = ((world_x - cam_x) / world_z - l_tan) / (r_tan - l_tan)
            return u * width_px

        # 1. Screen-plane convergence point (0, 0, conv_m) has zero pixel disparity.
        disp_at_conv = project_px(1, 0.0, conv_m) - project_px(0, 0.0, conv_m)
        self.assertAlmostEqual(disp_at_conv, 0.0, places=5)

        # 2. Far skyline geometry (z > conv_m) has positive uncrossed parallax.
        disp_far = project_px(1, 0.0, 50.0) - project_px(0, 0.0, 50.0)
        self.assertGreater(disp_far, 20.0)

        # 3. Foreground geometry (z < conv_m) has negative crossed parallax.
        disp_near = project_px(1, 0.0, 1.25) - project_px(0, 0.0, 1.25)
        self.assertLess(disp_near, -20.0)

        # 4. Compile and run stereo_math.hpp directly under a host C++20 compiler when available.
        cxx = shutil.which("clang++") or shutil.which("g++")
        if cxx:
            harness = r"""
#include "sm2sbs/stereo_math.hpp"
#include <cmath>
#include <cstdlib>

int main() {
    const sm2sbs::Mat4 identity_pose = {
        1.0f, 0.0f, 0.0f, 0.0f,
        0.0f, 1.0f, 0.0f, 0.0f,
        0.0f, 0.0f, 1.0f, 0.0f,
        0.0f, 0.0f, 0.0f, 1.0f
    };
    const sm2sbs::FrustumBounds bounds{-0.8f, 0.8f, -0.45f, 0.45f};
    const sm2sbs::StereoParams params{0.064f, 2.50f};
    const auto pair = sm2sbs::compute_converged_eyes(identity_pose, bounds, params);

    const float u_l_conv = sm2sbs::project_eye_u(pair.eyes[0], 0.0f, 2.50f);
    const float u_r_conv = sm2sbs::project_eye_u(pair.eyes[1], 0.0f, 2.50f);
    if (std::abs((u_r_conv - u_l_conv) * 1920.0f) > 1.0e-3f) return 1;

    const float disp_far = (sm2sbs::project_eye_u(pair.eyes[1], 0.0f, 50.0f) -
                            sm2sbs::project_eye_u(pair.eyes[0], 0.0f, 50.0f)) * 1920.0f;
    if (!(disp_far > 20.0f)) return 2;

    const float disp_near = (sm2sbs::project_eye_u(pair.eyes[1], 0.0f, 1.25f) -
                             sm2sbs::project_eye_u(pair.eyes[0], 0.0f, 1.25f)) * 1920.0f;
    if (!(disp_near < -20.0f)) return 3;

    float jx = 0.0f, jy = 0.0f;
    sm2sbs::halton_taa::pixel_jitter(0, jx, jy);
    if (std::abs(jx) > 0.5f || std::abs(jy) > 0.5f) return 4;
    return 0;
}
"""
            with tempfile.TemporaryDirectory() as td:
                tdir = pathlib.Path(td)
                cpp_path = tdir / "test_math.cpp"
                bin_path = tdir / "test_math"
                cpp_path.write_text(harness, encoding="utf-8")
                comp = subprocess.run(
                    [
                        cxx,
                        "-std=c++20",
                        "-Wall",
                        "-Wextra",
                        "-Werror",
                        f"-I{SM2_DIR / 'include'}",
                        str(cpp_path),
                        "-o",
                        str(bin_path),
                    ],
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertEqual(comp.returncode, 0, comp.stderr + comp.stdout)
                run_bin = subprocess.run(
                    [str(bin_path)], capture_output=True, text=True, check=False
                )
                self.assertEqual(run_bin.returncode, 0)


if __name__ == "__main__":
    unittest.main()
