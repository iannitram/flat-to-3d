// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — The Alters (`steam:1601570`) stereo device patch (#490).
//
// With `-emulatestereo`, Unreal Engine 5 creates FFakeStereoRenderingDevice and renders two real
// views per frame side by side (no alternate-eye rendering, ruling 78).
//
// At process start, inside DllMain while the exe's static imports are resolved (before the
// exe's entry point, so no engine thread exists), the proxy checks that the exe is this exact
// build and installs an entry hook on ULocalPlayer::GetProjectionData. Everything that touches
// the device happens inside that hook, on the game thread, which is the thread that creates and
// replaces the device: read the TSharedPtr pair at GEngine+0xfa8, take one shared reference,
// check the vtable, and point the object at our vtable copy, in which slot 11
// (CalculateStereoViewOffset) and slot 12 (GetStereoProjectionMatrix) are ours. Our vtable
// stays installed; F8 (bypass) makes our slots forward to the originals, and F9 swaps the eyes. The worker thread
// reads the ini, then only polls hotkeys and logs; it never dereferences the device or its controller. Any mismatch logs why and changes nothing.

#include <windows.h>

#include <intrin.h>

#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <limits>

#include "alters/build_facts.hpp"
#include "alters/runtime.hpp"
#include "ui_sbs.hpp"
#include "alters/stereo_math.hpp"

namespace alters {
namespace {

namespace f = facts;

using CalcOffsetFn = void (*)(void* self, int view_index, double* view_rotation,
                              float world_to_meters, double* view_location);
using GetProjFn = double* (*)(void* self, double* out_matrix, int view_index);

constexpr ULONGLONG kWaitLogUntilMs = 2U * 60U * 1000U;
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

std::uintptr_t g_base = 0;
Range g_image;
Range g_text;
Range g_data;

Config g_config;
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

// Adds one shared reference to the device's controller (FReferenceControllerBase +0x8), only
// while the count is above zero. Called on the game thread inside our GetProjectionData hook:
// that is the thread that creates and replaces the device (UEngine::InitializeHMDDevice), so
// the pair cannot be released under us here. The reference is never released: the device then
// outlives any later reset of GEngine's pointer, and at process exit it simply leaks.
bool TakeSharedReference(void* controller) {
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

using GetProjectionDataFn = std::uint64_t (*)(void* self, void* viewport, void* projection_data,
                                              std::uint64_t stereo_view_index);

// Entry of ULocalPlayer::GetProjectionData in this build. The first 18 bytes are six pushes and
// one `lea rbp, [rsp-0xbe8]`: no RIP-relative operand, no branch, so they run unchanged from the
// trampoline. They end on an instruction boundary (2+1+1+2+2+2+8), which the 14-byte jump needs.
constexpr std::uint8_t kGetProjectionDataEntry[] = {0x40, 0x55, 0x56, 0x57, 0x41, 0x54,
                                                    0x41, 0x56, 0x41, 0x57, 0x48, 0x8D,
                                                    0xAC, 0x24, 0x18, 0xF4, 0xFF, 0xFF};
constexpr std::size_t kStolenBytes = sizeof(kGetProjectionDataEntry);
constexpr std::size_t kAbsJumpBytes = 14;  // FF 25 00000000 <8-byte target>

GetProjectionDataFn g_gpd_trampoline = nullptr;
std::atomic<bool> g_hook_installed{false};
std::atomic<bool> g_takeover_enabled{false};  // set by the worker once the ini is read
std::atomic<void*> g_patched_device{nullptr};  // written on the game thread only
void* g_refused_device = nullptr;              // game thread only
void* g_retry_logged = nullptr;                // game thread only

void WriteAbsJump(std::uint8_t* at, const void* target) {
    at[0] = 0xFF;
    at[1] = 0x25;
    std::memset(at + 2, 0, 4);
    const auto t = reinterpret_cast<std::uint64_t>(target);
    std::memcpy(at + 6, &t, sizeof(t));
}

enum class PatchResult { kInstalled, kRetry, kRefused };

// Game thread only. Takes over the device GEngine currently holds.
PatchResult PatchDeviceOnGameThread(void* engine) {
    auto* slot = static_cast<char*>(engine) + f::kEngineStereoDeviceOffset;
    void* object = *reinterpret_cast<void**>(slot);
    void* controller = *reinterpret_cast<void**>(slot + sizeof(void*));
    if (controller == nullptr) {
        Log("patch: device %p has no reference controller; changing nothing", object);
        return PatchResult::kRefused;
    }
    const auto* vtable = *static_cast<std::uintptr_t* const*>(object);
    if (static_cast<const void*>(vtable) == static_cast<const void*>(&g_vtable_block[1])) {
        return PatchResult::kInstalled;  // already ours
    }
    if (!CheckVtableAndBuildCopy(vtable)) return PatchResult::kRefused;
    if (!TakeSharedReference(controller)) {
        if (g_retry_logged != object) {
            g_retry_logged = object;
            Log("patch: shared count of controller %p is not above zero; retrying next frame",
                controller);
        }
        return PatchResult::kRetry;
    }

    int width = 0, height = 0;
    float fov = 0.0f;
    std::memcpy(&fov, static_cast<const char*>(object) + f::kFakeDeviceFovOffset, 4);
    std::memcpy(&width, static_cast<const char*>(object) + f::kFakeDeviceWidthOffset, 4);
    std::memcpy(&height, static_cast<const char*>(object) + f::kFakeDeviceHeightOffset, 4);
    InterlockedExchangePointer(reinterpret_cast<PVOID volatile*>(object),
                               static_cast<void*>(&g_vtable_block[1]));
    Log("patch: on the game thread (tid %lu, in GetProjectionData): device=%p controller=%p "
        "(reference taken) fov=%.2f width=%d height=%d; our vtable copy at %p",
        static_cast<unsigned long>(GetCurrentThreadId()), object, controller,
        static_cast<double>(fov), width, height, static_cast<void*>(&g_vtable_block[1]));
    return PatchResult::kInstalled;
}

// Our GetProjectionData: runs on the game thread every frame, before slot 11 is called.
std::uint64_t HookGetProjectionData(void* self, void* viewport, void* projection_data,
                                    std::uint64_t stereo_view_index) {
    void* engine = g_takeover_enabled.load(std::memory_order_acquire)
                       ? LoadPtr(g_base + f::kGEngineRva)
                       : nullptr;
    if (engine != nullptr) {
        void* object =
            *reinterpret_cast<void**>(static_cast<char*>(engine) + f::kEngineStereoDeviceOffset);
        void* patched = g_patched_device.load(std::memory_order_relaxed);
        if (object != nullptr && object != patched && object != g_refused_device) {
            if (patched != nullptr) {
                Log("patch: GEngine's stereo device changed from %p to %p", patched, object);
            }
            const PatchResult r = PatchDeviceOnGameThread(engine);
            if (r == PatchResult::kInstalled) {
                g_patched_device.store(object, std::memory_order_relaxed);
            } else if (r == PatchResult::kRefused) {
                g_refused_device = object;
            }
        }
    }
    return g_gpd_trampoline(self, viewport, projection_data, stereo_view_index);
}

// Called from DllMain during the exe's static import resolution, before the exe's entry point
// runs: no engine thread exists yet, so no thread can be executing this prologue while the
// 18 bytes are written. VirtualAlloc, VirtualProtect and FlushInstructionCache are safe under
// the loader lock.
bool InstallGetProjectionDataHook() {
    auto* entry = reinterpret_cast<std::uint8_t*>(g_base + f::kGetProjectionDataRva);
    if (!g_text.Contains(reinterpret_cast<std::uintptr_t>(entry), kStolenBytes) ||
        std::memcmp(entry, kGetProjectionDataEntry, kStolenBytes) != 0) {
        Log("hook: GetProjectionData entry bytes do not match this build; changing nothing");
        return false;
    }
    auto* tramp = static_cast<std::uint8_t*>(VirtualAlloc(
        nullptr, 64, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE));
    if (tramp == nullptr) {
        Log("hook: VirtualAlloc for the trampoline failed (%lu); changing nothing", GetLastError());
        return false;
    }
    std::memcpy(tramp, entry, kStolenBytes);
    WriteAbsJump(tramp + kStolenBytes, entry + kStolenBytes);
    FlushInstructionCache(GetCurrentProcess(), tramp, kStolenBytes + kAbsJumpBytes);
    g_gpd_trampoline = reinterpret_cast<GetProjectionDataFn>(tramp);

    std::uint8_t patch[kStolenBytes];
    WriteAbsJump(patch, reinterpret_cast<const void*>(&HookGetProjectionData));
    std::memset(patch + kAbsJumpBytes, 0xCC, kStolenBytes - kAbsJumpBytes);

    DWORD old_protect = 0;
    if (!VirtualProtect(entry, kStolenBytes, PAGE_EXECUTE_READWRITE, &old_protect)) {
        Log("hook: VirtualProtect failed (%lu); changing nothing", GetLastError());
        VirtualFree(tramp, 0, MEM_RELEASE);
        g_gpd_trampoline = nullptr;
        return false;
    }
    std::memcpy(entry, patch, kStolenBytes);
    DWORD ignored = 0;
    VirtualProtect(entry, kStolenBytes, old_protect, &ignored);
    FlushInstructionCache(GetCurrentProcess(), entry, kStolenBytes);
    Log("hook: at process start (static load, before the exe entry point): GetProjectionData "
        "RVA 0x%x -> %p, trampoline %p (18 bytes + jump back to RVA 0x%x)",
        static_cast<unsigned>(f::kGetProjectionDataRva),
        reinterpret_cast<const void*>(&HookGetProjectionData), static_cast<void*>(tramp),
        static_cast<unsigned>(f::kGetProjectionDataRva + kStolenBytes));
    return true;
}

// Worker thread: hotkeys and logging only. It never touches the device or its controller.
void HotkeyLoop() {
    bool f8_down = false, f9_down = false;
    bool patched_logged = false;
    const ULONGLONG start = GetTickCount64();
    ULONGLONG next_progress = start + kProgressEveryMs;
    for (;;) {
        Sleep(kPollMs);
        const bool f8 = (GetAsyncKeyState(VK_F8) & 0x8000) != 0;
        const bool f9 = (GetAsyncKeyState(VK_F9) & 0x8000) != 0;
        if (f8 && !f8_down) {
            const bool bypass = !g_req_bypass.load();
            g_req_bypass.store(bypass);
            SetStereoActive(!bypass);
            Log("hotkey F8: %s (from the next eye pair)",
                bypass ? "bypass, original slots (2D)" : "our slots (3D)");
        }
        if (f9 && !f9_down) {
            const bool swap = !g_req_swap.load();
            g_req_swap.store(swap);
            Log("hotkey F9: swap_eyes=%d (from the next eye pair)", swap ? 1 : 0);
        }
        f8_down = f8;
        f9_down = f9;

        if (!patched_logged) {
            const ULONGLONG now = GetTickCount64();
            if (g_patched_device.load() != nullptr) {
                patched_logged = true;
                SetStereoActive(!g_req_bypass.load());
                Log("worker: device patched %llu ms after the worker started",
                    static_cast<unsigned long long>(now - start));
            } else if (now >= next_progress) {
                Log("worker: no patched device after %llu s (GEngine=%p). The game must be "
                    "launched with -emulatestereo.",
                    static_cast<unsigned long long>((now - start) / 1000ULL),
                    LoadPtr(g_base + f::kGEngineRva));
                next_progress += (now - start < kWaitLogUntilMs) ? kProgressEveryMs
                                                                 : 6U * kProgressEveryMs;
            }
        }
    }
}

}  // namespace

bool InstallAtProcessStart() {
    g_base = reinterpret_cast<std::uintptr_t>(GetModuleHandleW(nullptr));
    if (g_base == 0) {
        Log("start: exe module not found; changing nothing");
        return false;
    }
    if (!CheckExeBuild()) return false;
    if (!InstallGetProjectionDataHook()) return false;
    g_hook_installed.store(true, std::memory_order_release);
    return true;
}

void RunStereoWorker(const Config& config) {
    g_config = config;
    g_req_swap.store(config.swap_eyes);
    g_swap.store(config.swap_eyes);
    if (!g_hook_installed.load(std::memory_order_acquire)) {
        Log("worker: the GetProjectionData hook is not installed; stereo takeover is off");
        return;
    }
    if (!config.enabled) {
        Log("worker: enabled=0 in the ini; the hook only forwards, the stereo device is unchanged");
        return;
    }
    // Publishes the config to the game thread: the hook does nothing until this is set.
    g_takeover_enabled.store(true, std::memory_order_release);
    HotkeyLoop();
}

}  // namespace alters
