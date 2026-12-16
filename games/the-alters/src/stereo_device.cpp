// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — The Alters (`steam:1601570`) stereo device patch (#490).
//
// With `-emulatestereo`, Unreal Engine 5 creates FFakeStereoRenderingDevice and renders two real
// views per frame side by side (no alternate-eye rendering, ruling 78). This file waits for that
// device behind GEngine, takes a shared reference on it so it cannot be freed under us, copies
// its IStereoRendering vtable into our memory, replaces slot 11 (CalculateStereoViewOffset) and
// slot 12 (GetStereoProjectionMatrix) with ours, and points the object's vtable pointer at the
// copy. Our vtable stays installed; F9 (bypass) makes our slots forward to the originals.
// The exe must be this exact build (PE header fields, vtable RVA, slot prologues, call site);
// otherwise it logs why and changes nothing.

#include <windows.h>

#include <intrin.h>

#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <limits>

#include "alters/build_facts.hpp"
#include "alters/runtime.hpp"
#include "alters/stereo_math.hpp"

namespace alters {
namespace {

namespace f = facts;

using CalcOffsetFn = void (*)(void* self, int view_index, double* view_rotation,
                              float world_to_meters, double* view_location);
using GetProjFn = double* (*)(void* self, double* out_matrix, int view_index);

constexpr DWORD kWaitTimeoutMs = 10U * 60U * 1000U;
constexpr DWORD kPollMs = 50;
constexpr DWORD kProgressEveryMs = 10U * 1000U;
constexpr std::uint64_t kDetailedCalls = 8;
constexpr std::uint64_t kSummaryEveryProjCalls = 600;

struct Range {
    std::uintptr_t begin = 0;
    std::uintptr_t end = 0;
    bool Contains(std::uintptr_t p, std::size_t n = 1) const {
        return p >= begin && p + n <= end && p + n >= p;
    }
};

struct DevicePair {
    void* object = nullptr;
    void* controller = nullptr;
};

std::uintptr_t g_base = 0;
Range g_image;
Range g_text;
Range g_data;

Config g_config;
void* g_device = nullptr;  // the object our vtable is installed on (worker thread only)
std::uintptr_t g_vtable_block[1 + f::kMaxVtableSlots]{};
bool g_vtable_built = false;
CalcOffsetFn g_orig_calc = nullptr;
GetProjFn g_orig_proj = nullptr;

// Requested by the hotkeys (worker thread); latched once per eye pair at the start of our
// slot 11 for view 0, and the latched values serve all four calls of that pair.
std::atomic<bool> g_req_swap{false};
std::atomic<bool> g_req_bypass{false};
std::atomic<bool> g_swap{false};
std::atomic<bool> g_bypass{false};

std::atomic<float> g_game_fov[2] = {std::numeric_limits<float>::quiet_NaN(),
                                    std::numeric_limits<float>::quiet_NaN()};
std::atomic<std::uint64_t> g_calc_calls{0};
std::atomic<std::uint64_t> g_calc_other_index{0};
std::atomic<std::uint64_t> g_fov_captures{0};
std::atomic<std::uint64_t> g_proj_calls{0};
std::atomic<std::uint64_t> g_proj_game_fov{0};
std::atomic<std::uint64_t> g_bypassed_pairs{0};

bool Readable(const void* p, std::size_t n) {
    MEMORY_BASIC_INFORMATION mbi{};
    if (VirtualQuery(p, &mbi, sizeof(mbi)) == 0) return false;
    if (mbi.State != MEM_COMMIT) return false;
    if ((mbi.Protect & (PAGE_NOACCESS | PAGE_GUARD)) != 0) return false;
    const auto region_end = reinterpret_cast<std::uintptr_t>(mbi.BaseAddress) + mbi.RegionSize;
    return reinterpret_cast<std::uintptr_t>(p) + n <= region_end;
}

// Reads the PE header and refuses any exe that is not the exact build the RVAs belong to.
bool CheckExeBuild() {
    const auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(g_base);
    if (dos->e_magic != IMAGE_DOS_SIGNATURE) return false;
    const auto* nt = reinterpret_cast<const IMAGE_NT_HEADERS64*>(g_base + dos->e_lfanew);
    if (nt->Signature != IMAGE_NT_SIGNATURE ||
        nt->OptionalHeader.Magic != IMAGE_NT_OPTIONAL_HDR64_MAGIC) {
        return false;
    }
    const unsigned long ts = nt->FileHeader.TimeDateStamp;
    const unsigned long soi = nt->OptionalHeader.SizeOfImage;
    const unsigned long sum = nt->OptionalHeader.CheckSum;
    Log("module: base=%p TimeDateStamp=0x%08lx SizeOfImage=0x%lx CheckSum=0x%08lx",
        reinterpret_cast<void*>(g_base), ts, soi, sum);
    if (ts != f::kTimeDateStamp || soi != f::kSizeOfImage || sum != f::kCheckSum) {
        Log("check: not the expected build (want TimeDateStamp=0x%08lx SizeOfImage=0x%lx "
            "CheckSum=0x%08lx); changing nothing",
            static_cast<unsigned long>(f::kTimeDateStamp),
            static_cast<unsigned long>(f::kSizeOfImage), static_cast<unsigned long>(f::kCheckSum));
        return false;
    }
    g_image = Range{g_base, g_base + soi};
    const IMAGE_SECTION_HEADER* sec = IMAGE_FIRST_SECTION(nt);
    for (WORD i = 0; i < nt->FileHeader.NumberOfSections; ++i, ++sec) {
        char name[9]{};
        std::memcpy(name, sec->Name, 8);
        const Range r{g_base + sec->VirtualAddress,
                      g_base + sec->VirtualAddress + sec->Misc.VirtualSize};
        if (std::strcmp(name, ".text") == 0) g_text = r;
        if (std::strcmp(name, ".data") == 0) g_data = r;
    }
    if (g_text.begin == 0 || g_data.begin == 0) {
        Log("check: .text or .data section missing; changing nothing");
        return false;
    }
    if (!g_data.Contains(g_base + f::kGEngineRva, sizeof(void*))) {
        Log("check: GEngine RVA 0x%x is not inside .data; changing nothing",
            static_cast<unsigned>(f::kGEngineRva));
        return false;
    }
    const std::uintptr_t ret = g_base + f::kGetProjectionDataRetRva;
    if (!g_text.Contains(ret - 2, 2)) {
        Log("check: GetProjectionData return RVA 0x%x is not inside .text; changing nothing",
            static_cast<unsigned>(f::kGetProjectionDataRetRva));
        return false;
    }
    const auto* call = reinterpret_cast<const std::uint8_t*>(ret - 2);
    if (call[0] != 0xFF || call[1] != 0xD3) {
        Log("check: no `call rbx` before return RVA 0x%x (found %02x %02x); changing nothing",
            static_cast<unsigned>(f::kGetProjectionDataRetRva), call[0], call[1]);
        return false;
    }
    return true;
}

std::uintptr_t Rva(const void* p) {
    return reinterpret_cast<std::uintptr_t>(p) - g_base;
}

void* LoadPtr(std::uintptr_t addr) {
    return *reinterpret_cast<void* volatile*>(addr);
}

// Reads the TSharedPtr {object, controller} at GEngine+0xfa8. The two qwords are read twice and
// accepted only when both reads agree, so a pair torn by a concurrent assignment is rejected.
DevicePair ReadDevicePair() {
    void* engine = LoadPtr(g_base + f::kGEngineRva);
    if (engine == nullptr) return {};
    const auto slot = reinterpret_cast<std::uintptr_t>(engine) + f::kEngineStereoDeviceOffset;
    if (!Readable(reinterpret_cast<void*>(slot), 2 * sizeof(void*))) return {};
    for (int attempt = 0; attempt < 4; ++attempt) {
        const DevicePair a{LoadPtr(slot), LoadPtr(slot + sizeof(void*))};
        const DevicePair b{LoadPtr(slot), LoadPtr(slot + sizeof(void*))};
        if (a.object == b.object && a.controller == b.controller) return a;
    }
    return {};
}

// Adds one shared reference to the device's controller (FReferenceControllerBase +0x8), only
// while the count is above zero. The reference is never released: the device then outlives any
// reset of GEngine's pointer, and at process exit it simply leaks, which is harmless.
bool TakeSharedReference(void* controller) {
    if (controller == nullptr || !Readable(controller, f::kControllerWeakCountOffset + 4)) {
        return false;
    }
    auto* count = reinterpret_cast<volatile LONG*>(static_cast<char*>(controller) +
                                                   f::kControllerSharedCountOffset);
    for (;;) {
        const LONG seen = *count;
        if (seen <= 0) return false;
        if (InterlockedCompareExchange(count, seen + 1, seen) == seen) return true;
    }
}

// ---- our slot 11: CalculateStereoViewOffset ------------------------------------------------

void HookCalculateStereoViewOffset(void* self, int view_index, double* view_rotation,
                                   float world_to_meters, double* view_location) {
    if (view_index == 0) {
        g_swap.store(g_req_swap.load(std::memory_order_relaxed), std::memory_order_relaxed);
        const bool bypass = g_req_bypass.load(std::memory_order_relaxed);
        g_bypass.store(bypass, std::memory_order_relaxed);
        if (bypass) g_bypassed_pairs.fetch_add(1, std::memory_order_relaxed);
    }
    const int sign = math::EyeSign(view_index, g_swap.load(std::memory_order_relaxed));
    if (sign == 0 || g_bypass.load(std::memory_order_relaxed) || view_rotation == nullptr ||
        view_location == nullptr) {
        if (sign == 0) g_calc_other_index.fetch_add(1, std::memory_order_relaxed);
        g_orig_calc(self, view_index, view_rotation, world_to_meters, view_location);
        return;
    }

    float captured_fov = std::numeric_limits<float>::quiet_NaN();
    const auto ret = reinterpret_cast<std::uintptr_t>(_ReturnAddress());
    if (ret == g_base + f::kGetProjectionDataRetRva) {
        std::memcpy(&captured_fov,
                    reinterpret_cast<const char*>(view_rotation) + f::kViewInfoFovOffsetFromRotation,
                    sizeof(captured_fov));
        g_game_fov[view_index].store(captured_fov, std::memory_order_relaxed);
        g_fov_captures.fetch_add(1, std::memory_order_relaxed);
    }

    const math::Rotator rot{view_rotation[0], view_rotation[1], view_rotation[2]};
    const math::Vec3 d = math::EyeOffset(rot, sign, g_config.ipd_mm, world_to_meters);
    view_location[0] += d.x;
    view_location[1] += d.y;
    view_location[2] += d.z;

    const std::uint64_t n = g_calc_calls.fetch_add(1, std::memory_order_relaxed);
    if (n < kDetailedCalls) {
        Log("slot11: view=%d sign=%+d caller_rva=0x%llx rot=(%.2f, %.2f, %.2f) wtm=%.1f "
            "delta=(%.3f, %.3f, %.3f) captured_fov=%.2f",
            view_index, sign, static_cast<unsigned long long>(ret - g_base), rot.pitch, rot.yaw,
            rot.roll, static_cast<double>(world_to_meters), d.x, d.y, d.z,
            static_cast<double>(captured_fov));
    }
}

// ---- our slot 12: GetStereoProjectionMatrix ------------------------------------------------

double* HookGetStereoProjectionMatrix(void* self, double* out_matrix, int view_index) {
    double* m = g_orig_proj(self, out_matrix, view_index);
    if (g_bypass.load(std::memory_order_relaxed)) return m;
    const int sign = math::EyeSign(view_index, g_swap.load(std::memory_order_relaxed));
    if (sign == 0 || m == nullptr) return m;

    double fov = std::numeric_limits<double>::quiet_NaN();
    if (g_config.fov_from_game) {
        fov = static_cast<double>(g_game_fov[view_index].load(std::memory_order_relaxed));
    }
    const double orig_m00 = m[0];
    const double orig_m11 = m[5];
    const math::ProjectionEdit e =
        math::EditProjection(m, sign, fov, g_config.ipd_mm, g_config.convergence_m);
    if (e.fov_applied) g_proj_game_fov.fetch_add(1, std::memory_order_relaxed);

    const std::uint64_t n = g_proj_calls.fetch_add(1, std::memory_order_relaxed);
    if (n < kDetailedCalls) {
        float device_fov = 0.0f;
        std::memcpy(&device_fov, static_cast<const char*>(self) + f::kFakeDeviceFovOffset,
                    sizeof(device_fov));
        Log("slot12: view=%d sign=%+d fov_used=%.2f (%s; device fov=%.2f) original M00=%.5f "
            "M11=%.5f -> M00=%.5f M11=%.5f M20=%.6f",
            view_index, sign, e.fov_applied ? fov : static_cast<double>(device_fov),
            e.fov_applied ? "game" : "device", static_cast<double>(device_fov), orig_m00, orig_m11,
            e.m00, e.m11, e.m20);
    }
    if (n > 0 && n % kSummaryEveryProjCalls == 0) {
        Log("summary: slot11 eye calls=%llu other-index calls=%llu fov captures=%llu "
            "slot12 edits=%llu with game fov=%llu; bypassed pairs=%llu; game fov L=%.2f R=%.2f; "
            "swap=%d",
            static_cast<unsigned long long>(g_calc_calls.load()),
            static_cast<unsigned long long>(g_calc_other_index.load()),
            static_cast<unsigned long long>(g_fov_captures.load()),
            static_cast<unsigned long long>(n + 1),
            static_cast<unsigned long long>(g_proj_game_fov.load()),
            static_cast<unsigned long long>(g_bypassed_pairs.load()),
            static_cast<double>(g_game_fov[0].load()), static_cast<double>(g_game_fov[1].load()),
            g_swap.load() ? 1 : 0);
    }
    return m;
}

// ---- patch -----------------------------------------------------------------------------------

// Checks the object's vtable against this build and builds our copy the first time.
bool CheckVtableAndBuildCopy(const std::uintptr_t* vtable) {
    const auto vt = reinterpret_cast<std::uintptr_t>(vtable);
    if (Rva(vtable) != f::kFakeStereoVtableRva) {
        Log("patch: device vtable RVA 0x%llx is not FFakeStereoRenderingDevice's 0x%x; "
            "changing nothing",
            static_cast<unsigned long long>(Rva(vtable)),
            static_cast<unsigned>(f::kFakeStereoVtableRva));
        return false;
    }
    if (g_vtable_built) return true;
    if (!g_image.Contains(vt - sizeof(void*), (1 + f::kMinVtableSlots) * sizeof(void*))) {
        Log("patch: device vtable is not inside the exe image; changing nothing");
        return false;
    }

    std::size_t count = 0;
    while (count < f::kMaxVtableSlots &&
           g_image.Contains(vt + count * sizeof(void*), sizeof(void*)) &&
           g_text.Contains(vtable[count])) {
        ++count;
    }
    if (count < f::kMinVtableSlots) {
        Log("patch: vtable has %zu slots pointing into .text (need %zu); changing nothing", count,
            f::kMinVtableSlots);
        return false;
    }
    const std::uintptr_t s11 = vtable[f::kSlotCalculateStereoViewOffset];
    const std::uintptr_t s12 = vtable[f::kSlotGetStereoProjectionMatrix];
    Log("patch: vtable RVA=0x%llx, %zu slots; slot11 RVA=0x%llx slot12 RVA=0x%llx",
        static_cast<unsigned long long>(Rva(vtable)), count,
        static_cast<unsigned long long>(s11 - g_base),
        static_cast<unsigned long long>(s12 - g_base));
    if (!g_text.Contains(s11, sizeof(f::kSlot11Prologue)) ||
        std::memcmp(reinterpret_cast<const void*>(s11), f::kSlot11Prologue,
                    sizeof(f::kSlot11Prologue)) != 0) {
        Log("patch: slot11 prologue does not match this build; changing nothing");
        return false;
    }
    if (!g_text.Contains(s12, sizeof(f::kSlot12Prologue)) ||
        std::memcmp(reinterpret_cast<const void*>(s12), f::kSlot12Prologue,
                    sizeof(f::kSlot12Prologue)) != 0) {
        Log("patch: slot12 prologue does not match this build; changing nothing");
        return false;
    }

    g_orig_calc = reinterpret_cast<CalcOffsetFn>(s11);
    g_orig_proj = reinterpret_cast<GetProjFn>(s12);
    // Keep the qword in front of the vtable (MSVC's RTTI locator slot) in front of the copy too.
    g_vtable_block[0] = vtable[-1];
    std::memcpy(&g_vtable_block[1], vtable, count * sizeof(void*));
    g_vtable_block[1 + f::kSlotCalculateStereoViewOffset] =
        reinterpret_cast<std::uintptr_t>(&HookCalculateStereoViewOffset);
    g_vtable_block[1 + f::kSlotGetStereoProjectionMatrix] =
        reinterpret_cast<std::uintptr_t>(&HookGetStereoProjectionMatrix);
    g_vtable_built = true;
    return true;
}

enum class PatchResult { kInstalled, kRetry, kRefused };

// Validates the pair, takes a shared reference, re-reads the pair, and installs our vtable.
PatchResult PatchDevice(const DevicePair& pair) {
    if (pair.object == nullptr) return PatchResult::kRetry;
    if (pair.controller == nullptr) {
        Log("patch: device %p has no reference controller; changing nothing", pair.object);
        return PatchResult::kRefused;
    }
    if (!Readable(pair.object, f::kFakeDeviceHeightOffset + 4)) {
        Log("patch: device %p is not readable; changing nothing", pair.object);
        return PatchResult::kRefused;
    }
    const auto* vtable = *static_cast<std::uintptr_t* const*>(pair.object);
    if (reinterpret_cast<const void*>(vtable) == static_cast<const void*>(&g_vtable_block[1])) {
        g_device = pair.object;  // already ours
        return PatchResult::kInstalled;
    }
    if (!CheckVtableAndBuildCopy(vtable)) return PatchResult::kRefused;

    if (!TakeSharedReference(pair.controller)) {
        Log("patch: could not take a reference on controller %p; changing nothing",
            pair.controller);
        return PatchResult::kRetry;
    }
    const DevicePair again = ReadDevicePair();
    if (again.object != pair.object || again.controller != pair.controller) {
        // Our reference keeps the old object alive (leaked); the caller retries with the new one.
        Log("patch: device pointer changed while taking the reference; retrying");
        return PatchResult::kRetry;
    }

    int width = 0, height = 0;
    float fov = 0.0f;
    std::memcpy(&fov, static_cast<const char*>(pair.object) + f::kFakeDeviceFovOffset, 4);
    std::memcpy(&width, static_cast<const char*>(pair.object) + f::kFakeDeviceWidthOffset, 4);
    std::memcpy(&height, static_cast<const char*>(pair.object) + f::kFakeDeviceHeightOffset, 4);
    Log("patch: device=%p controller=%p (reference taken) fov=%.2f width=%d height=%d",
        pair.object, pair.controller, static_cast<double>(fov), width, height);

    InterlockedExchangePointer(reinterpret_cast<PVOID volatile*>(pair.object),
                               static_cast<void*>(&g_vtable_block[1]));
    g_device = pair.object;
    Log("patch: installed our vtable copy at %p (F9 bypass, F8 swap eyes)",
        static_cast<void*>(&g_vtable_block[1]));
    return PatchResult::kInstalled;
}

// Hotkeys, and re-patching if the engine recreates its stereo device.
void MonitorLoop() {
    bool f8_down = false, f9_down = false;
    void* refused = nullptr;
    for (;;) {
        Sleep(kPollMs);
        const bool f8 = (GetAsyncKeyState(VK_F8) & 0x8000) != 0;
        const bool f9 = (GetAsyncKeyState(VK_F9) & 0x8000) != 0;
        if (f8 && !f8_down) {
            const bool swap = !g_req_swap.load();
            g_req_swap.store(swap);
            Log("hotkey F8: swap_eyes=%d (from the next eye pair)", swap ? 1 : 0);
        }
        if (f9 && !f9_down) {
            const bool bypass = !g_req_bypass.load();
            g_req_bypass.store(bypass);
            Log("hotkey F9: %s (from the next eye pair)",
                bypass ? "bypass, original slots" : "our slots");
        }
        f8_down = f8;
        f9_down = f9;

        const DevicePair pair = ReadDevicePair();
        if (pair.object != nullptr && pair.object != g_device && pair.object != refused) {
            Log("monitor: GEngine's stereo device changed from %p to %p; patching the new one",
                g_device, pair.object);
            if (PatchDevice(pair) == PatchResult::kRefused) refused = pair.object;
        }
    }
}

}  // namespace

void RunStereoWorker(const Config& config) {
    g_config = config;
    g_req_swap.store(config.swap_eyes);
    g_swap.store(config.swap_eyes);
    if (!config.enabled) {
        Log("worker: enabled=0 in the ini; leaving the stereo device unchanged");
        return;
    }

    g_base = reinterpret_cast<std::uintptr_t>(GetModuleHandleW(f::kExeName));
    if (g_base == 0) {
        Log("worker: %ls module not found; changing nothing", f::kExeName);
        return;
    }
    if (!CheckExeBuild()) return;

    Log("worker: waiting for GEngine (RVA 0x%x) and its stereo device (+0x%zx/+0x%zx)",
        static_cast<unsigned>(f::kGEngineRva), f::kEngineStereoDeviceOffset,
        f::kEngineStereoControllerOffset);
    const ULONGLONG start = GetTickCount64();
    ULONGLONG next_progress = start + kProgressEveryMs;
    void* last_seen = nullptr;
    for (;;) {
        const DevicePair pair = ReadDevicePair();
        if (pair.object != nullptr) {
            if (pair.object != last_seen) {
                last_seen = pair.object;
                Log("worker: stereo device found after %llu ms: object=%p controller=%p",
                    static_cast<unsigned long long>(GetTickCount64() - start), pair.object,
                    pair.controller);
            }
            const PatchResult r = PatchDevice(pair);
            if (r == PatchResult::kInstalled) break;
            if (r == PatchResult::kRefused) return;  // not this build's device: change nothing
        }
        const ULONGLONG now = GetTickCount64();
        if (now - start >= kWaitTimeoutMs) {
            Log("worker: gave up after %lu s (GEngine=%p, no patched device). Was the game "
                "launched with -emulatestereo? Changing nothing.",
                static_cast<unsigned long>(kWaitTimeoutMs / 1000U),
                LoadPtr(g_base + f::kGEngineRva));
            return;
        }
        if (now >= next_progress) {
            Log("worker: still waiting after %llu s (GEngine=%p)",
                static_cast<unsigned long long>((now - start) / 1000ULL),
                LoadPtr(g_base + f::kGEngineRva));
            next_progress += kProgressEveryMs;
        }
        Sleep(kPollMs);
    }
    MonitorLoop();
}

}  // namespace alters
