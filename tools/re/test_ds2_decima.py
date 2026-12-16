#!/usr/bin/env python3
"""Ruling-52 static verification, RTTI offset parity, pattern uniqueness, and build-win tests
for Death Stranding 2 (`steam:3280350`, Decima Engine, `#444`, `#445`, `#448`)."""

import importlib.util
import json
import os
import pathlib
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
DS2_DIR = ROOT / "games" / "death-stranding-2"
DECIMA_THIRD_PARTY = ROOT / "third_party" / "ds2-decima"
TYPES_JSON = DECIMA_THIRD_PARTY / "odradek_ds2_camera_types.json"
CHECK_PATTERNS_PY = DECIMA_THIRD_PARTY / "check_patterns.py"
BUILD_WIN_SH = ROOT / "tools" / "build-win.sh"
TWO_VIEWS_HPP = DS2_DIR / "include" / "ds2sbs" / "two_views.hpp"
HOOKS_DOC = ROOT / "docs" / "hooks" / "3280350-death-stranding-2.md"
# A local copy of the game's executable for research (never committed); tests that need it skip.
DS2_EXE = ROOT / ".re" / "DS2.exe"

SITE_RE = re.compile(
    r'\{"(\w+)",\s*SiteGroup::(\w+),\s*SiteKind::(\w+),\s*"([^"]*)",\s*(\d+),\s*"([^"]*)",\s*"([^"]*)"\}'
)


def two_view_sites():
    """(name, group, kind, pattern, offset, old, new) for every entry of two_views::kSites."""
    text = TWO_VIEWS_HPP.read_text(encoding="utf-8")
    body = text[text.index("kSites[] = {"):text.index("// clang-format on")]
    return [(n, g, k, p, int(o), old, new) for n, g, k, p, o, old, new in SITE_RE.findall(body)]


def pattern_regex(pattern: str):
    out = b""
    for tok in pattern.split():
        out += b"." if tok.startswith("?") else re.escape(bytes([int(tok, 16)]))
    return re.compile(out, re.DOTALL)


def text_section(path: pathlib.Path) -> bytes:
    """The raw bytes of a PE file's .text section."""
    data = path.read_bytes()
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    nsec = struct.unpack_from("<H", data, pe + 6)[0]
    opt_size = struct.unpack_from("<H", data, pe + 20)[0]
    sec = pe + 24 + opt_size
    for i in range(nsec):
        off = sec + 40 * i
        if data[off:off + 8].rstrip(b"\0") == b".text":
            vsize, _, raw_size, raw_ptr = struct.unpack_from("<IIII", data, off + 8)
            return data[raw_ptr:raw_ptr + min(vsize, raw_size)]
    raise AssertionError(".text not found")


CODE_PATCH_HARNESS = r"""
#include <cstring>
#include "ds2sbs/code_patch.hpp"
using namespace ds2sbs::patch;

constexpr std::uint32_t kRx = 0x20;  // PAGE_EXECUTE_READ, every page's original protection
constexpr std::size_t kPage = 16;
constexpr int kPages = 4;
alignas(64) static std::uint8_t mem[kPage * kPages];

struct FakeMemory final : Memory {
    std::uint32_t prot[kPages]{};
    int protect_calls = 0, flush_calls = 0;
    int fail_protect_call = -1;          // fail this Protect call (0-based)
    int fail_flush_call = -1;            // fail this Flush call
    int fail_restore_page = -1;          // fail restoring this page to kRx ...
    int fail_restore_times = 0;          // ... this many times (-1 = always)
    bool wrote_readonly = false;         // a Copy hit a page that was not RWX
    bool captured_rwx = false;           // an `old` value handed back was RWX
    FakeMemory() { for (auto& p : prot) p = kRx; }
    std::size_t PageSize() const noexcept override { return kPage; }
    int index(std::uintptr_t page) const { return static_cast<int>((page - reinterpret_cast<std::uintptr_t>(mem)) / kPage); }
    bool Protect(std::uintptr_t page, std::uint32_t p, std::uint32_t* old) noexcept override {
        const int k = protect_calls++;
        const int i = index(page);
        if (k == fail_protect_call) return false;
        if (i == fail_restore_page && p == kRx && fail_restore_times != 0) {
            if (fail_restore_times > 0) --fail_restore_times;
            return false;
        }
        if (old != nullptr) { *old = prot[i]; if (prot[i] == kProtExecuteReadWrite) captured_rwx = true; }
        prot[i] = p;
        return true;
    }
    void Copy(std::uint8_t* at, const std::uint8_t* b, std::size_t n) noexcept override {
        for (std::size_t j = 0; j < n; ++j)
            if (prot[index(reinterpret_cast<std::uintptr_t>(at + j) & ~(kPage - 1))] != kProtExecuteReadWrite) wrote_readonly = true;
        std::memcpy(at, b, n);
    }
    bool Flush(const std::uint8_t*, std::size_t) noexcept override { return flush_calls++ != fail_flush_call; }
    bool all_original() const { for (auto p : prot) if (p != kRx) return false; return true; }
};

// Five writes; A and B share page 0, C straddles pages 1 and 2, D and E on page 3.
static const std::uint8_t olds[5][4] = {{1,1,1,1},{2,2,2,2},{3,3,3,3},{4,4,4,4},{5,5,5,5}};
static const std::uint8_t news[5][4] = {{9,1,1,1},{9,2,2,2},{9,3,3,3},{9,4,4,4},{9,5,5,5}};
static const std::size_t offs[5] = {0, 8, 30, 48, 56};
static CodeWrite writes[5];
static void reset() {
    static const char* names[5] = {"A", "B", "C", "D", "E"};
    for (int i = 0; i < 5; ++i) {
        std::memcpy(mem + offs[i], olds[i], 4);
        writes[i] = CodeWrite{names[i], mem + offs[i], news[i], olds[i], 4};
    }
}
static bool all_old() { for (int i = 0; i < 5; ++i) if (std::memcmp(mem + offs[i], olds[i], 4)) return false; return true; }
static bool all_new() { for (int i = 0; i < 5; ++i) if (std::memcmp(mem + offs[i], news[i], 4)) return false; return true; }
// The reviewer's invariant: never success while a page is still RWX; a failure either ends with
// every original protection back or reports rollback failures.
static bool invariant(const ApplyResult& r, const FakeMemory& m) {
    if (m.wrote_readonly || m.captured_rwx) return false;
    if (r.ok) return m.all_original();
    return r.rollback_failures() > 0 || m.all_original();
}

int main() {
    {  // all succeed: new bytes, original protection everywhere, 5 pages unprotected once each
        reset(); FakeMemory m;
        const ApplyResult r = ApplyAll(m, writes, 5);
        if (!r.ok || !all_new() || !invariant(r, m)) return 1;
    }
    for (int k = 0; k < 4; ++k) {  // the k-th of the 4 unprotects (pages 0..3) fails: everything put back
        reset(); FakeMemory m; m.fail_protect_call = k;
        const ApplyResult r = ApplyAll(m, writes, 5);
        if (r.ok || r.failed_step != FailStep::Unprotect || r.rollback_failures() != 0) return 10 + k;
        if (!all_old() || !invariant(r, m)) return 20 + k;
    }
    for (int k = 0; k < 5; ++k) {  // write k's flush fails: k and everything before put back
        reset(); FakeMemory m; m.fail_flush_call = k;
        const ApplyResult r = ApplyAll(m, writes, 5);
        if (r.ok || r.failed_step != FailStep::Flush || r.failed_index != static_cast<std::size_t>(k)) return 30 + k;
        if (!all_old() || r.rollback_failures() != 0 || !invariant(r, m)) return 40 + k;
    }
    {  // reviewer's reproduction: restoring page 1's protection fails once on the success path.
       // Must not report success; rollback re-unprotects (without re-capturing RWX), restores the
       // bytes, and the second restore succeeds: original bytes and protection, no failures left.
        reset(); FakeMemory m; m.fail_restore_page = 1; m.fail_restore_times = 1;
        const ApplyResult r = ApplyAll(m, writes, 5);
        if (r.ok || r.failed_step != FailStep::ProtectRestore) return 50;
        if (!all_old() || !m.all_original() || r.rollback_failures() != 0 || !invariant(r, m)) return 51;
    }
    {  // restoring page 1's protection always fails: reported, never success
        reset(); FakeMemory m; m.fail_restore_page = 1; m.fail_restore_times = -1;
        const ApplyResult r = ApplyAll(m, writes, 5);
        if (r.ok || r.protect_failed_count != 1 || r.protect_failed[0] != reinterpret_cast<std::uintptr_t>(mem + kPage)) return 52;
        if (r.rollback_failures() == 0 || !all_old() || !invariant(r, m)) return 53;
    }
    {  // write 3's flush fails and the rollback flush of B fails: B reported as left patched
        reset(); FakeMemory m; m.fail_flush_call = 3;
        // flush calls: A0 B1 C2 D3(fail) | rollback D4 C5 B6 A7
        struct Twice final : Memory {
            FakeMemory& f; explicit Twice(FakeMemory& x) : f(x) {}
            std::size_t PageSize() const noexcept override { return f.PageSize(); }
            bool Protect(std::uintptr_t p, std::uint32_t q, std::uint32_t* o) noexcept override { return f.Protect(p, q, o); }
            void Copy(std::uint8_t* a, const std::uint8_t* b, std::size_t n) noexcept override { f.Copy(a, b, n); }
            bool Flush(const std::uint8_t* a, std::size_t n) noexcept override { const int k = f.flush_calls; return f.Flush(a, n) && k != 6; }
        } w(m);
        const ApplyResult r = ApplyAll(w, writes, 5);
        if (r.ok || !r.left_partly_patched() || r.restore_failed_count != 1 || r.restore_failed[0] != 1) return 60;
        if (!invariant(r, m)) return 61;
    }
    {  // too many writes: nothing touched
        reset(); FakeMemory m;
        const ApplyResult r = ApplyAll(m, writes, kMaxWrites + 1);
        if (r.ok || r.failed_step != FailStep::TooMany || m.protect_calls != 0) return 70;
    }
    return 0;
}
"""

FREEZE_HARNESS = r"""
#include "ds2sbs/thread_freeze.hpp"
using namespace ds2sbs::freeze;

// Snapshots come from a script: list k is lists[min(k, n-1)].
struct FakeThreads final : ThreadApi {
    const std::uint32_t (*lists)[8] = nullptr;
    const std::size_t* sizes = nullptr;
    std::size_t n = 0, calls = 0;
    std::uint32_t exited_id = 0, failing_id = 0;
    bool list_error_on_second = false;
    std::size_t suspended = 0, resumed_all = 0;
    bool Snapshot(ThreadIds& out) noexcept override {
        const std::size_t k = calls < n ? calls : n - 1;
        if (list_error_on_second && calls == 1) { ++calls; return false; }
        ++calls;
        out.count = 0;
        for (std::size_t i = 0; i < sizes[k]; ++i) out.ids[out.count++] = lists[k][i];
        return true;
    }
    SuspendStatus Suspend(std::uint32_t id) noexcept override {
        if (id == exited_id) return SuspendStatus::Exited;
        if (id == failing_id) return SuspendStatus::Failed;
        ++suspended;
        return SuspendStatus::Ok;
    }
    void ResumeAll() noexcept override { ++resumed_all; suspended = 0; }
};

static ThreadIds list, frozen, exited;

int main() {
    const std::uint32_t self = 1;
    {  // grows twice, then stable: all others frozen, 4 lists, nothing resumed
        static const std::uint32_t l[4][8] = {{1, 2, 3}, {1, 2, 3, 4}, {1, 2, 3, 4, 5}, {1, 2, 3, 4, 5}};
        static const std::size_t s[4] = {3, 4, 5, 5};
        FakeThreads f; f.lists = l; f.sizes = s; f.n = 4;
        const FreezeResult r = FreezeStable(f, self, list, frozen, exited);
        if (r.status != FreezeStatus::Frozen || r.rounds != 4) return 1;
        if (frozen.count != 4 || frozen.Contains(self) || !frozen.Contains(5)) return 2;
        if (f.suspended != 4 || f.resumed_all != 0) return 3;
    }
    {  // a new thread in every list: never stable, refused and everything resumed
        static std::uint32_t l[kMaxRounds + 2][8];
        static std::size_t s[kMaxRounds + 2];
        for (int k = 0; k < kMaxRounds + 2; ++k) { l[k][0] = 1; l[k][1] = 100 + static_cast<std::uint32_t>(k); s[k] = 2; }
        FakeThreads f; f.lists = l; f.sizes = s; f.n = kMaxRounds + 2;
        const FreezeResult r = FreezeStable(f, self, list, frozen, exited);
        if (r.status != FreezeStatus::Unstable || r.rounds != kMaxRounds) return 10;
        if (f.resumed_all != 1 || f.suspended != 0) return 11;
    }
    {  // a thread that exited before it could be opened is skipped, not counted as new again
        static const std::uint32_t l[2][8] = {{1, 2, 7}, {1, 2, 7}};
        static const std::size_t s[2] = {3, 3};
        FakeThreads f; f.lists = l; f.sizes = s; f.n = 2; f.exited_id = 7;
        const FreezeResult r = FreezeStable(f, self, list, frozen, exited);
        if (r.status != FreezeStatus::Frozen || r.rounds != 2 || frozen.count != 1 || !exited.Contains(7)) return 20;
    }
    {  // a thread that cannot be opened or suspended refuses the whole freeze
        static const std::uint32_t l[1][8] = {{1, 2, 3}};
        static const std::size_t s[1] = {3};
        FakeThreads f; f.lists = l; f.sizes = s; f.n = 1; f.failing_id = 3;
        const FreezeResult r = FreezeStable(f, self, list, frozen, exited);
        if (r.status != FreezeStatus::ThreadFailed || r.failed_id != 3 || f.resumed_all != 1) return 30;
    }
    {  // a list error after threads are suspended refuses and resumes them
        static const std::uint32_t l[2][8] = {{1, 2}, {1, 2}};
        static const std::size_t s[2] = {2, 2};
        FakeThreads f; f.lists = l; f.sizes = s; f.n = 2; f.list_error_on_second = true;
        const FreezeResult r = FreezeStable(f, self, list, frozen, exited);
        if (r.status != FreezeStatus::ListFailed || f.resumed_all != 1) return 40;
    }
    return 0;
}
"""

TWO_VIEW_MATH_HARNESS = r"""
#include <cmath>
#include <cstdio>
#include "ds2sbs/two_views.hpp"
using namespace ds2sbs;
static bool near_eq(double a, double b) { return std::fabs(a - b) < 1e-5; }
int main() {
    two_views::ViewRect full{0, 0, 3840, 1080}, l{}, r{};
    if (!two_views::SplitSideBySide(full, l, r)) return 1;
    if (l.x0 != 0 || l.x1 != 1920 || r.x0 != 1920 || r.x1 != 3840 || l.y1 != 1080 || r.y0 != 0) return 2;
    two_views::ViewRect odd{10, 4, 1931, 900};  // half = 960 & ~7 = 960
    if (!two_views::SplitSideBySide(odd, l, r) || l.x1 != 970 || r.x0 != 970 || r.x1 != 1931) return 3;
    two_views::ViewRect tiny{0, 0, 100, 100};
    if (two_views::SplitSideBySide(tiny, l, r)) return 4;

    decima::ViewFrustumInfo vf{};
    vf.world_transform.position = {10.0, 20.0, 30.0};
    vf.world_transform.orientation.col0 = {0.0f, 1.0f, 0.0f};  // right vector along +y
    vf.near_plane = 0.1f; vf.far_plane = 1000.0f;
    vf.left = -0.2f; vf.right = 0.2f; vf.top = 0.1f; vf.bottom = -0.1f;
    decima::ViewFrustumInfo le = vf, re = vf;
    two_views::OffsetEyeFrustum(le, -0.032, 3.0);
    two_views::OffsetEyeFrustum(re, +0.032, 3.0);
    if (!near_eq(le.world_transform.position.y, 19.968) || !near_eq(re.world_transform.position.y, 20.032)) return 5;
    if (!near_eq(le.world_transform.position.x, 10.0) || !near_eq(re.world_transform.position.z, 30.0)) return 6;
    // Half the width, shifted off-axis by -d * near / convergence.
    const double s = 0.032 * 0.1 / 3.0;
    if (!near_eq(le.right - le.left, 0.2) || !near_eq(re.right - re.left, 0.2)) return 7;
    if (!near_eq(le.left, -0.1 + s) || !near_eq(le.right, 0.1 + s)) return 8;
    if (!near_eq(re.left, -0.1 - s) || !near_eq(re.right, 0.1 - s)) return 9;
    if (le.top != vf.top || le.near_plane != vf.near_plane) return 10;
    // A point on the axis at the convergence distance projects to the same place in both eyes:
    // camera-space x of the point is -d, the frustum centre at that depth is shift * conv / near.
    const double zc = 3.0;
    const double lx = 0.032, rx = -0.032;
    const double lc = 0.5 * (le.left + le.right) * zc / le.near_plane;
    const double rc = 0.5 * (re.left + re.right) * zc / re.near_plane;
    if (!near_eq(lx - lc, 0.0) || !near_eq(rx - rc, 0.0)) return 11;
    std::puts("ok");
    return 0;
}
"""


def _load_check_patterns():
    spec = importlib.util.spec_from_file_location("ds2_check_patterns", CHECK_PATTERNS_PY)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def _assemble_signature(sig: str, wildcard_fill: int = 0xAB) -> bytes:
    out = bytearray()
    for tok in sig.split():
        if tok.startswith("?"):
            out.append(wildcard_fill)
        else:
            out.append(int(tok, 16))
    return bytes(out)


class Ds2DecimaTests(unittest.TestCase):
    def test_no_hardcoded_image_base_or_fixed_rva_in_ds2_sources(self):
        inc_files = sorted((DS2_DIR / "include").rglob("*.hpp"))
        src_files = sorted((DS2_DIR / "src").rglob("*.cpp"))
        self.assertTrue(inc_files, "expected C++ headers under games/death-stranding-2/include")
        self.assertTrue(src_files, "expected C++ sources under games/death-stranding-2/src")

        image_base_re = re.compile(r"0x14[0-9a-fA-F]{6,8}\b")
        fixed_rva_jump_re = re.compile(
            r"(?:g_module_base|module_base|exe_base)\s*\+\s*0x[0-9a-fA-F]+"
        )

        for path in [*inc_files, *src_files]:
            text = path.read_text(encoding="utf-8")
            self.assertIsNone(
                image_base_re.search(text),
                f"{path}: hardcoded 0x140... image-base literal violates Ruling 52",
            )
            self.assertIsNone(
                fixed_rva_jump_re.search(text),
                f"{path}: hardcoded module_base + 0x... RVA jump violates Ruling 52",
            )

        # Verify version.def exports all 17 standard version.dll ordinals.
        version_def = (DS2_DIR / "version.def").read_text(encoding="utf-8")
        ordinals = re.findall(r"@(\d+)\b", version_def)
        self.assertEqual([int(x) for x in ordinals], list(range(1, 18)))

    def test_decima_types_offsets_match_odradek_rtti_dump(self):
        rtti = json.loads(TYPES_JSON.read_text(encoding="utf-8"))["types"]
        header = (DS2_DIR / "include" / "ds2sbs" / "decima_types.hpp").read_text(
            encoding="utf-8"
        )

        def json_attr_offsets(type_name: str) -> dict[str, int]:
            entries = rtti[type_name]["attrs"]
            return {e["name"]: e["offset"] for e in entries if "name" in e and "offset" in e}

        # Extract `inline constexpr std::size_t kName = 0x...;` constants from decima_types.hpp.
        consts: dict[str, int] = {}
        for name, raw_val in re.findall(
            r"inline\s+constexpr\s+std::size_t\s+(k\w+)\s*=\s*(0x[0-9a-fA-F]+|\d+)\s*;",
            header,
        ):
            consts[name] = int(raw_val, 0)

        # Extract `static_assert(offsetof(Struct, field) == ...);` assertions.
        static_offsets: dict[tuple[str, str], int] = {}
        for struct_name, field_name, raw_val in re.findall(
            r"static_assert\(\s*offsetof\(\s*(\w+)\s*,\s*(\w+)\s*\)\s*==\s*(0x[0-9a-fA-F]+|\d+)\s*\)",
            header,
        ):
            static_offsets[(struct_name, field_name)] = int(raw_val, 0)

        # 1. ViewFrustumInfo
        vf = json_attr_offsets("ViewFrustumInfo")
        self.assertEqual(consts["kViewFrustumWorldTransform"], vf["WorldTransform"])
        self.assertEqual(consts["kViewFrustumNear"], vf["Near"])
        self.assertEqual(consts["kViewFrustumFar"], vf["Far"])
        self.assertEqual(consts["kViewFrustumTop"], vf["Top"])
        self.assertEqual(consts["kViewFrustumBottom"], vf["Bottom"])
        self.assertEqual(consts["kViewFrustumLeft"], vf["Left"])
        self.assertEqual(consts["kViewFrustumRight"], vf["Right"])
        self.assertEqual(consts["kViewFrustumProjectionMode"], vf["ProjectionMode"])

        self.assertEqual(static_offsets[("ViewFrustumInfo", "world_transform")], vf["WorldTransform"])
        self.assertEqual(static_offsets[("ViewFrustumInfo", "near_plane")], vf["Near"])
        self.assertEqual(static_offsets[("ViewFrustumInfo", "far_plane")], vf["Far"])
        self.assertEqual(static_offsets[("ViewFrustumInfo", "top")], vf["Top"])
        self.assertEqual(static_offsets[("ViewFrustumInfo", "bottom")], vf["Bottom"])
        self.assertEqual(static_offsets[("ViewFrustumInfo", "left")], vf["Left"])
        self.assertEqual(static_offsets[("ViewFrustumInfo", "right")], vf["Right"])
        self.assertEqual(static_offsets[("ViewFrustumInfo", "projection_mode")], vf["ProjectionMode"])

        # 2. CameraState
        cs = json_attr_offsets("CameraState")
        self.assertEqual(rtti["CameraState"]["bases"][0], {"type": "ViewFrustumInfo", "offset": 0})
        self.assertEqual(consts["kCameraStateBaseFrustum"], cs["BaseFrustum"])
        self.assertEqual(consts["kCameraStateWorldToCamera"], cs["WorldToCamera"])
        self.assertEqual(consts["kCameraStateCameraToProjected"], cs["CameraToProjected"])
        self.assertEqual(consts["kCameraStateProjectedToCamera"], cs["ProjectedToCamera"])
        self.assertEqual(consts["kCameraStateWorldToProjected"], cs["WorldToProjected"])

        self.assertEqual(static_offsets[("CameraState", "frustum_info")], 0)
        self.assertEqual(static_offsets[("CameraState", "base_frustum")], cs["BaseFrustum"])
        self.assertEqual(static_offsets[("CameraState", "world_to_camera")], cs["WorldToCamera"])
        self.assertEqual(
            static_offsets[("CameraState", "camera_to_projected")], cs["CameraToProjected"]
        )
        self.assertEqual(
            static_offsets[("CameraState", "projected_to_camera")], cs["ProjectedToCamera"]
        )
        self.assertEqual(
            static_offsets[("CameraState", "world_to_projected")], cs["WorldToProjected"]
        )

        # 3. CameraEntity
        ce = json_attr_offsets("CameraEntity")
        self.assertEqual(consts["kCameraEntityFov"], ce["FOV"])
        self.assertEqual(consts["kCameraEntityNearFuzzy"], ce["NearFuzzy"])
        self.assertEqual(consts["kCameraEntityNearPlane"], ce["NearPlane"])
        self.assertEqual(consts["kCameraEntityFarPlane"], ce["FarPlane"])

        # 4. DSCameraParameter & CameraParmFloat / CameraParmVec3
        dsp = json_attr_offsets("DSCameraParameter")
        parm_f = json_attr_offsets("CameraParmFloat")
        parm_v3 = json_attr_offsets("CameraParmVec3")
        self.assertEqual(consts["kCameraParmVal"], parm_f["Val"])
        self.assertEqual(consts["kCameraParmVal"], parm_v3["Val"])
        self.assertEqual(consts["kDSCameraParamBase"], dsp["Base"])
        self.assertEqual(consts["kDSCameraParamType"], dsp["Type"])
        self.assertEqual(consts["kDSCameraParamBaseOffset"], dsp["BaseOffset"])
        self.assertEqual(consts["kDSCameraParamDistance"], dsp["Distance"])
        self.assertEqual(consts["kDSCameraParamOffset"], dsp["Offset"])
        self.assertEqual(consts["kDSCameraParamFov"], dsp["FOV"])
        self.assertEqual(consts["kDSCameraParamCenterShift"], dsp["CenterShift"])
        self.assertEqual(consts["kDSCameraParamDistAtRotXMin"], dsp["DistanceAtRotXMin"])
        self.assertEqual(consts["kDSCameraParamDistAtRotXMax"], dsp["DistanceAtRotXMax"])
        self.assertEqual(consts["kDSCameraParamNearPlane"], dsp["NearPlane"])

        # 5. Transform & matrix primitives
        wt = json_attr_offsets("WorldTransform")
        self.assertEqual(static_offsets[("WorldTransform", "position")], wt["Position"])
        self.assertEqual(static_offsets[("WorldTransform", "orientation")], wt["Orientation"])

        rm = json_attr_offsets("RotMatrix")
        self.assertEqual(static_offsets[("RotMatrix", "col0")], rm["Col0"])
        self.assertEqual(static_offsets[("RotMatrix", "col1")], rm["Col1"])
        self.assertEqual(static_offsets[("RotMatrix", "col2")], rm["Col2"])

        m44 = json_attr_offsets("Mat44")
        self.assertEqual(static_offsets[("Mat44", "col0")], m44["Col0"])
        self.assertEqual(static_offsets[("Mat44", "col1")], m44["Col1"])
        self.assertEqual(static_offsets[("Mat44", "col2")], m44["Col2"])
        self.assertEqual(static_offsets[("Mat44", "col3")], m44["Col3"])

        # Verify EDSCameraType::Around == 12 matches JSON enum definition.
        cam_types = {v["name"]: v["value"] for v in rtti["EDSCameraType"]["values"]}
        self.assertEqual(cam_types["Around"], 12)
        self.assertRegex(header, r"Around\s*=\s*12\b")

    def test_check_patterns_uniqueness_on_synthetic_pe_buffers(self):
        cp = _load_check_patterns()
        sigs = list(cp.PATTERNS.values())
        self.assertEqual(len(sigs), 2)

        # Confirm camera_hook.cpp uses the exact same normalized signatures as check_patterns.py.
        camera_hook_cpp = (DS2_DIR / "src" / "camera_hook.cpp").read_text(encoding="utf-8")
        norm = lambda s: " ".join("?" if t.startswith("?") else t.upper() for t in s.split())
        cpp_ctor = re.search(
            r'kSigStreamingManagerCtor\s*=\s*"([^"]+)"', camera_hook_cpp
        ).group(1)
        cpp_store = re.search(
            r'kSigStreamingManagerStore\s*=\s*"([^"]+)"', camera_hook_cpp
        ).group(1)
        self.assertEqual(
            {norm(cpp_ctor), norm(cpp_store)},
            {norm(s) for s in sigs},
        )

        blob0 = _assemble_signature(sigs[0], wildcard_fill=0x11)
        blob1 = _assemble_signature(sigs[1], wildcard_fill=0x7A)

        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)

            # 1. Unique match (1 each) -> exit 0, prints OK.
            unique_exe = root / "unique_ds2.bin"
            unique_exe.write_bytes(b"MZ" + b"\x90" * 64 + blob0 + b"\xcc" * 128 + blob1 + b"\x00" * 64)
            res_ok = subprocess.run(
                [sys.executable, str(CHECK_PATTERNS_PY), str(unique_exe)],
                capture_output=True,
                text=True,
            )
            self.assertEqual(res_ok.returncode, 0, res_ok.stdout + res_ok.stderr)
            self.assertIn("OK", res_ok.stdout)
            self.assertNotIn("NOT OK", res_ok.stdout)

            # 2. Missing pattern (0 matches) -> exit 1, prints NOT OK.
            miss_exe = root / "miss_ds2.bin"
            miss_exe.write_bytes(b"MZ" + b"\x90" * 64 + blob0 + b"\x00" * 128)
            res_miss = subprocess.run(
                [sys.executable, str(CHECK_PATTERNS_PY), str(miss_exe)],
                capture_output=True,
                text=True,
            )
            self.assertEqual(res_miss.returncode, 1)
            self.assertIn("0 match(es)", res_miss.stdout)
            self.assertIn("NOT OK", res_miss.stdout)

            # 3. Ambiguous pattern (2 matches) -> exit 1, prints NOT OK.
            dup_exe = root / "dup_ds2.bin"
            dup_exe.write_bytes(
                b"MZ" + b"\x90" * 32 + blob0 + b"\x90" * 32 + blob0 + b"\xcc" * 32 + blob1
            )
            res_dup = subprocess.run(
                [sys.executable, str(CHECK_PATTERNS_PY), str(dup_exe)],
                capture_output=True,
                text=True,
            )
            self.assertEqual(res_dup.returncode, 1)
            self.assertIn("2 match(es)", res_dup.stdout)
            self.assertIn("NOT OK", res_dup.stdout)

    def test_two_view_site_table_is_well_formed(self):
        sites = two_view_sites()
        self.assertEqual(len(sites), 48)
        names = [s[0] for s in sites]
        self.assertEqual(len(names), len(set(names)))
        kinds = {s[0]: s[2] for s in sites}
        self.assertEqual(kinds["SourceSetConsumer"], "Hook")
        self.assertEqual(kinds["CameraStateSetFromFrustum"], "Function")
        self.assertEqual(kinds["RecordFromCamera"], "Function")
        self.assertEqual(kinds["ViewModeArrayRead"], "RipRead")
        self.assertEqual(sum(1 for s in sites if s[2] == "Patch"), 44)
        self.assertEqual(sum(1 for s in sites if s[1] == "AntiAliasOff"), 4)
        doc = HOOKS_DOC.read_text(encoding="utf-8")
        for name, _group, kind, pattern, offset, old, new in sites:
            toks = pattern.split()
            old_b = old.split()
            self.assertTrue(old_b, name)
            # The checked bytes lie inside the pattern and agree with its fixed bytes.
            self.assertLessEqual(offset + len(old_b), len(toks), name)
            for i, b in enumerate(old_b):
                t = toks[offset + i]
                self.assertTrue(t.startswith("?") or t == b, f"{name}: byte {i}")
            if kind == "Patch":
                self.assertEqual(len(new.split()), len(old_b), name)
            else:
                self.assertEqual(new, "", name)
            self.assertTrue(name in doc, f"{name} missing from the hook map")
            self.assertTrue(f"`{pattern}`" in doc, f"{name}: pattern missing from the hook map")

    @unittest.skipUnless(DS2_EXE.exists(), "no local DS2.exe in .re/ (research copy, never committed)")
    def test_two_view_sites_match_once_in_ds2_exe(self):
        text = text_section(DS2_EXE)
        for name, _group, _kind, pattern, offset, old, _new in two_view_sites():
            hits = [m.start() for m in pattern_regex(pattern).finditer(text)]
            self.assertEqual(len(hits), 1, f"{name}: {len(hits)} matches in .text")
            at = hits[0] + offset
            self.assertEqual(text[at:at + len(old.split())], bytes.fromhex(old.replace(" ", "")), name)

    def _run_host_harness(self, source: str, name: str):
        cxx = shutil.which("clang++") or shutil.which("g++")
        if not cxx:
            self.skipTest("no host C++20 compiler (clang++/g++) found")
        with tempfile.TemporaryDirectory() as td:
            tdir = pathlib.Path(td)
            cpp = tdir / f"{name}.cpp"
            exe = tdir / name
            cpp.write_text(source, encoding="utf-8")
            comp = subprocess.run(
                [cxx, "-std=c++20", "-Wall", "-Wextra", "-Werror",
                 f"-I{DS2_DIR / 'include'}", str(cpp), "-o", str(exe)],
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(comp.returncode, 0, comp.stderr + comp.stdout)
            run = subprocess.run([str(exe)], capture_output=True, text=True, check=False)
            self.assertEqual(run.returncode, 0, f"{name} check #{run.returncode} failed")

    def test_code_patch_rollback_with_injected_failures(self):
        self._run_host_harness(CODE_PATCH_HARNESS, "code_patch_rollback")

    def test_thread_freeze_waits_for_a_stable_set(self):
        self._run_host_harness(FREEZE_HARNESS, "thread_freeze")

    def test_two_view_math_host_cxx20(self):
        cxx = shutil.which("clang++") or shutil.which("g++")
        if not cxx:
            self.skipTest("no host C++20 compiler (clang++/g++) found")
        with tempfile.TemporaryDirectory() as td:
            tdir = pathlib.Path(td)
            cpp = tdir / "two_view_math.cpp"
            exe = tdir / "two_view_math"
            cpp.write_text(TWO_VIEW_MATH_HARNESS, encoding="utf-8")
            comp = subprocess.run(
                [cxx, "-std=c++20", "-Wall", "-Wextra", "-Werror",
                 f"-I{DS2_DIR / 'include'}", str(cpp), "-o", str(exe)],
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(comp.returncode, 0, comp.stderr + comp.stdout)
            run = subprocess.run([str(exe)], capture_output=True, text=True, check=False)
            self.assertEqual(run.returncode, 0, f"two-view math check #{run.returncode} failed")

    def test_build_win_dry_run_default_uevr_and_ds2_install(self):
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            xwin = root / "xwin"
            for rel in (
                "crt/include/vcruntime.h",
                "crt/lib/x86_64/libcmt.lib",
                "crt/lib/x86_64/libvcruntime.lib",
                "sdk/lib/um/x86_64/kernel32.lib",
                "sdk/lib/ucrt/x86_64/libucrt.lib",
            ):
                p = xwin / rel
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_bytes(b"stub")

            # Provide a minimal stub `rustup` in PATH so default UEVR --dry-run succeeds even inside
            # Python-only CI jobs where `x86_64-pc-windows-msvc` was not added to host rustup.
            bindir = root / "bin"
            bindir.mkdir()
            fake_rustup = bindir / "rustup"
            fake_rustup.write_text(
                "#!/bin/sh\necho x86_64-pc-windows-msvc\n", encoding="utf-8"
            )
            fake_rustup.chmod(0o755)

            xdg_data = root / "xdg-data"
            target_dir = root / "target-win"
            env = {
                **os.environ,
                "FLAT3D_XWIN_DIR": str(xwin),
                "CARGO_TARGET_DIR": str(target_dir),
                "XDG_DATA_HOME": str(xdg_data),
                "PATH": f"{bindir}:{os.environ.get('PATH', '')}",
            }

            # 1. Default no-target behavior (`flat3d-uevr-inject.exe`) stays unchanged.
            uevr = subprocess.run(
                ["bash", str(BUILD_WIN_SH), "--dry-run", "--install"],
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(uevr.returncode, 0, uevr.stderr + uevr.stdout)
            self.assertIn("flat3d-uevr-inject", uevr.stdout)
            self.assertIn("dist/tools/flat3d-uevr-inject.exe", uevr.stdout)
            self.assertIn(f"{xdg_data}/flat3d/bin/flat3d-uevr-inject.exe", uevr.stdout)

            # 2. `--ds2 --install --dry-run` plans CMake clang-cl-xwin build & decima install path.
            ds2 = subprocess.run(
                ["bash", str(BUILD_WIN_SH), "--ds2", "--install", "--dry-run"],
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(ds2.returncode, 0, ds2.stderr + ds2.stdout)
            self.assertIn("cmake/clang-cl-xwin.cmake", ds2.stdout)
            self.assertIn("games/death-stranding-2", ds2.stdout)
            self.assertIn("dist/games/death-stranding-2/version.dll", ds2.stdout)
            self.assertIn(f"{xdg_data}/flat3d/bin/decima/version.dll", ds2.stdout)

            # 3. `--target ds2 --dry-run` works cleanly even when xwin directory does not exist.
            env_no_xwin = {**env, "FLAT3D_XWIN_DIR": str(root / "absent-xwin")}
            ds2_no_xwin = subprocess.run(
                ["bash", str(BUILD_WIN_SH), "--target", "ds2", "--dry-run"],
                capture_output=True,
                text=True,
                env=env_no_xwin,
            )
            self.assertEqual(ds2_no_xwin.returncode, 0, ds2_no_xwin.stderr + ds2_no_xwin.stdout)
            self.assertIn("dist/games/death-stranding-2/version.dll", ds2_no_xwin.stdout)


if __name__ == "__main__":
    unittest.main()
