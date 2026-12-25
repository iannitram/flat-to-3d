// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Mafia: The Old Country (`steam:1941540`) PROBE `dxgi.dll` proxy (#500). Not for release.
//
// Forwards the five dxgi.dll exports to the system dxgi.dll (the game loads version.dll from the system folder only). In MafiaTheOldCountry.exe only, a
// worker thread waits for GEngine, logs the engine's stereo device pointer, and (with the flag file
// `mafia_init_hmd.flag` beside the exe) calls the engine's own InitializeHMDDevice once, because this
// build never calls it, so `-emulatestereo` has no effect. Writes `flat3d-mafia.log` beside the exe.

#include <windows.h>
#include <intrin.h>

#include "ui_sbs.hpp"

#include <atomic>
#include <cmath>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cwchar>
#include <limits>
#include <mutex>
#include <string>

namespace mafia {
namespace {

// Build facts for the exe installed 2026-12-15 (560400672 bytes). Image base 0x140000000.
constexpr std::uintptr_t kGEngineRva = 0xB1D3670;           // UGameEngine* global
constexpr std::uintptr_t kGameEngineVtableRva = 0x97454B0;  // live engine object's vtable
constexpr std::uintptr_t kInitHmdRva = 0x4C3A890;           // UEngine::InitializeHMDDevice (slot 134)
constexpr std::uintptr_t kFakeDeviceVtableRva = 0x993E7A0;  // FFakeStereoRenderingDevice vtable
constexpr std::size_t kStereoDeviceOffset = 0xE30;          // UEngine::StereoRenderingDevice (TSharedPtr)
constexpr std::uint8_t kInitHmdPrologue[12] = {0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53};

std::wstring g_dir;
std::atomic<bool> g_game{false};
SRWLOCK g_log_lock = SRWLOCK_INIT;
std::once_flag g_real_once;
HMODULE g_real = nullptr;
std::uintptr_t g_base = 0;
DWORD g_main_tid = 0;
std::uintptr_t g_engine = 0;
std::uintptr_t g_orig_vtable = 0;
std::atomic<bool> g_init_done{false};
DWORD g_start_tick = 0;
DWORD g_delay_ms = 20000;
std::atomic<int> g_trigger_slot{-1};
constexpr int kMaxSlots = 1024;
std::atomic<std::uint32_t> g_main_counts[kMaxSlots];
std::atomic<std::uint32_t> g_other_counts[kMaxSlots];

void Log(const char* fmt, ...) {
    if (!g_game.load(std::memory_order_acquire)) return;
    AcquireSRWLockExclusive(&g_log_lock);
    if (FILE* f = _wfopen((g_dir + L"flat3d-mafia.log").c_str(), L"ab")) {
        SYSTEMTIME st{};
        GetLocalTime(&st);
        std::fprintf(f, "[%02u:%02u:%02u.%03u] ", st.wHour, st.wMinute, st.wSecond, st.wMilliseconds);
        va_list a;
        va_start(a, fmt);
        std::vfprintf(f, fmt, a);
        va_end(a);
        std::fputc('\n', f);
        std::fclose(f);
    }
    ReleaseSRWLockExclusive(&g_log_lock);
}

bool Readable(std::uintptr_t a, std::size_t n) {
    MEMORY_BASIC_INFORMATION mbi{};
    if (VirtualQuery(reinterpret_cast<void*>(a), &mbi, sizeof(mbi)) == 0) return false;
    if (mbi.State != MEM_COMMIT || (mbi.Protect & (PAGE_NOACCESS | PAGE_GUARD)) != 0) return false;
    return a + n <= reinterpret_cast<std::uintptr_t>(mbi.BaseAddress) + mbi.RegionSize;
}

std::uintptr_t LoadPtr(std::uintptr_t a) {
    if (!Readable(a, 8)) return 0;
    std::uintptr_t v = 0;
    std::memcpy(&v, reinterpret_cast<const void*>(a), 8);
    return v;
}

void LogGates(const char* when) {
    const std::uint8_t commandlet = *reinterpret_cast<const std::uint8_t*>(g_base + 0xAF46040);
    const std::int32_t guard = *reinterpret_cast<const std::int32_t*>(g_base + 0xAFD2828);
    const std::uint32_t tls_index = *reinterpret_cast<const std::uint32_t*>(g_base + 0xAE7CFDC);
    std::int32_t epoch = 0;
    __try {
        void** tls = reinterpret_cast<void**>(__readgsqword(0x58));
        epoch = *reinterpret_cast<const std::int32_t*>(static_cast<std::uint8_t*>(tls[tls_index]) + 0xF8);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        epoch = -12345;
    }
    const std::uint8_t cmd_ready = *reinterpret_cast<const std::uint8_t*>(g_base + 0xAF1A6F0);
    bool param = false;
    __try {
        param = reinterpret_cast<bool (*)(const wchar_t*, const wchar_t*)>(g_base + 0x305370)(
            reinterpret_cast<const wchar_t*>(g_base + 0xAF1A700), L"emulatestereo");
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        Log("probe: Param call faulted");
    }
    Log("probe gates (%s): commandlet=%u guard=%d epoch=%d tls_index=%u cmd_ready=%u Param(emulatestereo)=%d cmdline=%ls", when, commandlet, guard,
        epoch, tls_index, cmd_ready, param ? 1 : 0, reinterpret_cast<const wchar_t*>(g_base + 0xAF1A700));
}

bool CallInitHmd(std::uintptr_t engine, bool* result) {
    __try {
        *result = reinterpret_cast<bool (*)(std::uintptr_t)>(g_base + kInitHmdRva)(engine);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

double ReadIniDouble(const char* key, double fallback) {
    FILE* f = _wfopen((g_dir + L"flat3d-mafia.ini").c_str(), L"rb");
    if (!f) return fallback;
    char line[256];
    double v = fallback;
    const std::size_t klen = std::strlen(key);
    while (std::fgets(line, sizeof(line), f)) {
        if (std::strncmp(line, key, klen) == 0 && line[klen] == '=') v = std::strtod(line + klen + 1, nullptr);
    }
    std::fclose(f);
    return v;
}

// The fake device reads its eye offset and FOV from a settings object every frame:
// settings = (*0x456BE40())->[+0x110]; +0x100 = eye offset (metres, per eye), +0x104 = FOV (degrees).
std::atomic<float*> g_eye_offset_m{nullptr};  // settings +0x100: eye offset per eye, metres (read live by slot 11)
double g_convergence_m = 0.0;
bool g_fov_from_game = true;
std::atomic<bool> g_swap_eyes{false};
std::atomic<bool> g_bypass{false};
using CalcOffsetFn = void (*)(void* self, int view_index, double* view_rotation, float world_to_meters, double* view_location);
using ProjFn = double* (*)(void* self, double* out, int view_index);
CalcOffsetFn g_orig_calc = nullptr;
ProjFn g_orig_proj = nullptr;
std::atomic<float> g_game_fov[2]{std::numeric_limits<float>::quiet_NaN(), std::numeric_limits<float>::quiet_NaN()};
std::atomic<std::uint64_t> g_calc_calls{0};
std::atomic<std::uint64_t> g_proj_calls{0};
std::uintptr_t g_device_vtable_copy[1 + 128]{};

// Slot 11 CalculateStereoViewOffset: keeps the engine's eye offset (via settings +0x100) and probes the caller's
// FMinimalViewInfo for the live game camera FOV (in UE5, FMinimalViewInfo.FOV follows Rotation at +0x18).
void HookedCalcOffset(void* self, int view_index, double* view_rotation, float world_to_meters, double* view_location) {
    if (g_bypass.load(std::memory_order_relaxed)) {
        g_orig_calc(self, view_index, view_rotation, world_to_meters, view_location);
        return;
    }
    const int eff_view = g_swap_eyes.load(std::memory_order_relaxed) ? (view_index ^ 1) : view_index;
    g_orig_calc(self, eff_view, view_rotation, world_to_meters, view_location);
    if ((view_index == 0 || view_index == 1) && view_rotation != nullptr) {
        const auto ret_rva = reinterpret_cast<std::uintptr_t>(_ReturnAddress()) - g_base;
        float fov18 = std::numeric_limits<float>::quiet_NaN();
        float fov1c = std::numeric_limits<float>::quiet_NaN();
        float fov20 = std::numeric_limits<float>::quiet_NaN();
        const auto rot_addr = reinterpret_cast<std::uintptr_t>(view_rotation);
        if (Readable(rot_addr + 0x18, 12)) {
            std::memcpy(&fov18, reinterpret_cast<const void*>(rot_addr + 0x18), sizeof(fov18));
            std::memcpy(&fov1c, reinterpret_cast<const void*>(rot_addr + 0x1c), sizeof(fov1c));
            std::memcpy(&fov20, reinterpret_cast<const void*>(rot_addr + 0x20), sizeof(fov20));
        }
        if (std::isfinite(fov18) && fov18 >= 20.0f && fov18 <= 150.0f) {
            g_game_fov[view_index].store(fov18, std::memory_order_relaxed);
        }
        if (g_calc_calls.fetch_add(1, std::memory_order_relaxed) < 16) {
            Log("slot11: view=%d caller_rva=0x%llx rot=(%.2f,%.2f,%.2f) wtm=%.1f f18=%.2f f1c=%.2f f20=%.2f",
                view_index, static_cast<unsigned long long>(ret_rva), view_rotation[0], view_rotation[1],
                view_rotation[2], static_cast<double>(world_to_meters), static_cast<double>(fov18),
                static_cast<double>(fov1c), static_cast<double>(fov20));
        }
    }
}

// Slot 12 GetStereoProjectionMatrix: the engine's matrix (symmetric, reversed-Z, infinite far), then live game FOV
// (when fov_deg=0) and an off-axis shift so a point straight ahead at the convergence distance lands at the same place
// in both eyes: M[2][0] = sign * M[0][0] * eye_offset / convergence (left eye = view 0 = -1, as slot 11 shifts it left).
double* HookedProjection(void* self, double* out, int view_index) {
    double* m = g_orig_proj(self, out, view_index);
    if (g_bypass.load(std::memory_order_relaxed)) return m;
    if (m != nullptr && (view_index == 0 || view_index == 1)) {
        const double orig_m00 = m[0];
        const double orig_m11 = m[5];
        double fov = std::numeric_limits<double>::quiet_NaN();
        if (g_fov_from_game) {
            fov = static_cast<double>(g_game_fov[view_index].load(std::memory_order_relaxed));
        }
        if (std::isfinite(fov) && fov >= 20.0 && fov <= 150.0 && orig_m00 > 0.0 && orig_m11 > 0.0) {
            constexpr double kPi = 3.14159265358979323846;
            const double aspect = orig_m11 / orig_m00;
            m[0] = 1.0 / std::tan(fov * (kPi / 360.0));
            m[5] = m[0] * aspect;
        }
        const float* eo = g_eye_offset_m.load(std::memory_order_acquire);
        int sign = view_index == 0 ? -1 : 1;
        if (g_swap_eyes.load(std::memory_order_relaxed)) sign = -sign;
        if (eo != nullptr && g_convergence_m > 0.0) {
            m[8] = sign * m[0] * static_cast<double>(*eo) / g_convergence_m;
        }
        if (g_proj_calls.fetch_add(1, std::memory_order_relaxed) < 8) {
            Log("slot12: view=%d orig=(%.5f,%.5f) fov=%.2f -> m00=%.5f m11=%.5f m20=%.6f",
                view_index, orig_m00, orig_m11, fov, m[0], m[5], m[8]);
        }
    }
    return m;
}

// Points the device at a copy of its vtable whose slot 11 is HookedCalcOffset and slot 12 is HookedProjection.
void InstallDeviceHooks(std::uintptr_t dev, double fov_deg) {
    const double conv = ReadIniDouble("convergence_m", 0.0);
    g_convergence_m = (conv >= 0.3 && conv <= 100.0) ? conv : 0.0;
    g_fov_from_game = !(fov_deg >= 30.0 && fov_deg <= 150.0);
    const std::uintptr_t vt = LoadPtr(dev);
    if (vt != g_base + kFakeDeviceVtableRva) {
        Log("probe: device vtable 0x%llx is not the fake device's; device hooks off",
            static_cast<unsigned long long>(vt - g_base));
        return;
    }
    const std::uintptr_t lo = g_base + 0x1000, hi = g_base + 0x899C000;
    int n = 0;
    while (n < 128 && Readable(vt + n * 8, 8)) {
        const std::uintptr_t f = LoadPtr(vt + n * 8);
        if (f < lo || f >= hi) break;
        ++n;
    }
    if (n <= 12) { Log("probe: device vtable has %d slots; device hooks off", n); return; }
    g_device_vtable_copy[0] = LoadPtr(vt - 8);
    for (int i = 0; i < n; ++i) g_device_vtable_copy[1 + i] = LoadPtr(vt + i * 8);
    g_orig_calc = reinterpret_cast<CalcOffsetFn>(g_device_vtable_copy[1 + 11]);
    g_orig_proj = reinterpret_cast<ProjFn>(g_device_vtable_copy[1 + 12]);
    g_device_vtable_copy[1 + 11] = reinterpret_cast<std::uintptr_t>(&HookedCalcOffset);
    g_device_vtable_copy[1 + 12] = reinterpret_cast<std::uintptr_t>(&HookedProjection);
    *reinterpret_cast<std::uintptr_t*>(dev) = reinterpret_cast<std::uintptr_t>(&g_device_vtable_copy[1]);
    SetStereoActive(true);
    Log("probe: device hooks on (%d slots; slot 11+12 ours; fov_from_game=%d convergence=%.2f m)",
        n, g_fov_from_game ? 1 : 0, g_convergence_m);
}

void ApplyEyeOffset() {
    std::uintptr_t holder = 0;
    __try {
        holder = reinterpret_cast<std::uintptr_t (*)()>(g_base + 0x456BE40)();
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        Log("probe: settings getter faulted");
        return;
    }
    const std::uintptr_t settings = holder ? LoadPtr(holder + 0x110) : 0;
    if (!settings || !Readable(settings + 0x100, 8)) { Log("probe: no settings object (holder=%p)", reinterpret_cast<void*>(holder)); return; }
    auto* offset = reinterpret_cast<float*>(settings + 0x100);
    auto* fov = reinterpret_cast<float*>(settings + 0x104);
    const double ipd_mm = ReadIniDouble("ipd_mm", 64.0);
    Log("probe: settings=%p eye offset=%.4f fov=%.2f; ini ipd_mm=%.1f", reinterpret_cast<void*>(settings), *offset, *fov, ipd_mm);
    g_eye_offset_m.store(offset, std::memory_order_release);
    if (*offset > 0.0f && *offset < 1.0f && ipd_mm >= 20.0 && ipd_mm <= 200.0) {
        *offset = static_cast<float>(ipd_mm / 2000.0);
        Log("probe: eye offset set to %.4f m per eye", *offset);
    }
}

void DoInitHmd(std::uintptr_t engine) {
    // The game never calls InitializeHMDDevice and blanks FCommandLine after startup (CmdLine[0] = 0), so
    // Param("emulatestereo") fails. Put " -emulatestereo" in the buffer for this one call, then restore it.
    auto* cmd = reinterpret_cast<wchar_t*>(g_base + 0xAF1A700);
    static constexpr wchar_t kArg[] = L" -emulatestereo";
    wchar_t saved[sizeof(kArg) / sizeof(wchar_t)];
    std::memcpy(saved, cmd, sizeof(saved));
    std::memcpy(cmd, kArg, sizeof(kArg));
    bool r = false;
    LogGates("before");
    const bool ok = CallInitHmd(engine, &r);
    LogGates("after");
    std::memcpy(cmd, saved, sizeof(saved));
    const std::uintptr_t d = LoadPtr(engine + kStereoDeviceOffset);
    Log("probe: called InitializeHMDDevice ok=%d returned=%d device=%p vtable_rva=0x%llx (fake=0x%llx)", ok ? 1 : 0, r ? 1 : 0,
        reinterpret_cast<void*>(d), static_cast<unsigned long long>(d ? LoadPtr(d) - g_base : 0),
        static_cast<unsigned long long>(kFakeDeviceVtableRva));
}

// Called by the per-slot stubs, with every volatile argument register saved around it.
extern "C" void OnEngineCall(std::uint32_t slot) {
    if (slot >= kMaxSlots) return;
    if (GetCurrentThreadId() != g_main_tid) { g_other_counts[slot].fetch_add(1, std::memory_order_relaxed); return; }
    const std::uint32_t n = g_main_counts[slot].fetch_add(1, std::memory_order_relaxed) + 1;
    // Early in loading the device crashes a background worker; wait until the title screen (g_delay_ms after start).
    if (n >= 30 && GetTickCount() - g_start_tick >= g_delay_ms && !g_init_done.exchange(true)) {
        g_trigger_slot.store(static_cast<int>(slot));
        Log("probe: slot %u: main-thread call after the delay (tid %lu); calling InitializeHMDDevice here", slot, g_main_tid);
        DoInitHmd(g_engine);
        ApplyEyeOffset();
        // The device copies the settings FOV (90) into +8 when it is built and uses it for both eyes' projection.
        const double fov = ReadIniDouble("fov_deg", 0.0);
        const std::uintptr_t dev = LoadPtr(g_engine + kStereoDeviceOffset);
        if (dev && fov >= 30.0 && fov <= 150.0 && Readable(dev + 8, 4)) {
            Log("probe: device FOV %.2f -> %.2f", *reinterpret_cast<float*>(dev + 8), fov);
            *reinterpret_cast<float*>(dev + 8) = static_cast<float>(fov);
        }
        if (dev) InstallDeviceHooks(dev, fov);
        *reinterpret_cast<std::uintptr_t*>(g_engine) = g_orig_vtable;  // put the game's vtable back
        Log("probe: original vtable restored");
    }
}

// Builds a copy of the engine vtable whose every slot goes through a stub that calls OnEngineCall(slot) and then
// jumps to the original function. Returns the slot count, 0 on failure.
int SwapEngineVtable(std::uintptr_t engine) {
    const std::uintptr_t vt = LoadPtr(engine);
    const std::uintptr_t lo = g_base + 0x1000, hi = g_base + 0x899C000;
    int n = 0;
    while (n < kMaxSlots && Readable(vt + n * 8, 8)) {
        const std::uintptr_t f = LoadPtr(vt + n * 8);
        if (f < lo || f >= hi) break;
        ++n;
    }
    if (n < 64) { Log("probe: engine vtable has only %d code slots; not swapping", n); return 0; }
    constexpr std::size_t kStub = 0x80;
    auto* mem = static_cast<std::uint8_t*>(VirtualAlloc(nullptr, n * kStub + (n + 1) * 8, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE));
    if (!mem) return 0;
    auto* table = reinterpret_cast<std::uintptr_t*>(mem + n * kStub);  // table[0] = RTTI locator, table[1..n] = stubs
    table[0] = LoadPtr(vt - 8);
    static const std::uint8_t kPre[] = {
        0x51, 0x52, 0x41, 0x50, 0x41, 0x51,  // push rcx, rdx, r8, r9
        0x48, 0x83, 0xEC, 0x68,              // sub rsp, 0x68
        0x0F, 0x11, 0x44, 0x24, 0x20, 0x0F, 0x11, 0x4C, 0x24, 0x30, 0x0F, 0x11, 0x54, 0x24, 0x40, 0x0F, 0x11, 0x5C, 0x24, 0x50};
    static const std::uint8_t kPost[] = {
        0x0F, 0x10, 0x44, 0x24, 0x20, 0x0F, 0x10, 0x4C, 0x24, 0x30, 0x0F, 0x10, 0x54, 0x24, 0x40, 0x0F, 0x10, 0x5C, 0x24, 0x50,
        0x48, 0x83, 0xC4, 0x68,              // add rsp, 0x68
        0x41, 0x59, 0x41, 0x58, 0x5A, 0x59};  // pop r9, r8, rdx, rcx
    for (int i = 0; i < n; ++i) {
        std::uint8_t* p = mem + i * kStub;
        std::uint8_t* const data = mem + i * kStub + kStub - 16;  // [fn][orig]
        const std::uintptr_t fn = reinterpret_cast<std::uintptr_t>(&OnEngineCall);
        const std::uintptr_t orig = LoadPtr(vt + i * 8);
        std::memcpy(data, &fn, 8);
        std::memcpy(data + 8, &orig, 8);
        std::memcpy(p, kPre, sizeof(kPre)); p += sizeof(kPre);
        *p++ = 0xB9; const std::uint32_t slot = static_cast<std::uint32_t>(i); std::memcpy(p, &slot, 4); p += 4;  // mov ecx, slot
        *p++ = 0xFF; *p++ = 0x15; std::int32_t d = static_cast<std::int32_t>(data - (p + 4)); std::memcpy(p, &d, 4); p += 4;  // call [fn]
        std::memcpy(p, kPost, sizeof(kPost)); p += sizeof(kPost);
        *p++ = 0xFF; *p++ = 0x25; d = static_cast<std::int32_t>((data + 8) - (p + 4)); std::memcpy(p, &d, 4); p += 4;  // jmp [orig]
        table[i + 1] = reinterpret_cast<std::uintptr_t>(mem + i * kStub);
    }
    FlushInstructionCache(GetCurrentProcess(), mem, n * kStub);
    g_engine = engine;
    g_orig_vtable = vt;
    *reinterpret_cast<std::uintptr_t*>(engine) = reinterpret_cast<std::uintptr_t>(table + 1);
    return n;
}

DWORD WINAPI Worker(LPVOID) {
    g_base = reinterpret_cast<std::uintptr_t>(GetModuleHandleW(nullptr));
    const bool enabled = ReadIniDouble("enabled", 1.0) != 0.0;
    const double cfg_delay = ReadIniDouble("init_delay_ms", 20000.0);
    g_swap_eyes.store(ReadIniDouble("swap_eyes", 0.0) != 0.0, std::memory_order_relaxed);
    DWORD delay_ms = (cfg_delay >= 1000.0 && cfg_delay <= 120000.0) ? static_cast<DWORD>(cfg_delay) : 20000;
    if (FILE* f = _wfopen((g_dir + L"mafia_init_hmd.flag").c_str(), L"rb")) {
        char buf[32]{};
        if (std::fgets(buf, sizeof(buf), f) != nullptr && std::atoi(buf) > 1000) delay_ms = static_cast<DWORD>(std::atoi(buf));
        std::fclose(f);
    }
    const bool init = enabled && delay_ms > 0;
    g_delay_ms = delay_ms;
    Log("mafia: base=%p enabled=%d init_hmd=%d delay_ms=%lu swap_eyes=%d",
        reinterpret_cast<void*>(g_base), enabled ? 1 : 0, init ? 1 : 0, delay_ms,
        g_swap_eyes.load(std::memory_order_relaxed) ? 1 : 0);
    std::uintptr_t engine = 0;
    const DWORD t0 = GetTickCount();
    for (int i = 0; i < 1200 && engine == 0; ++i) {
        const std::uintptr_t e = LoadPtr(g_base + kGEngineRva);
        if (e != 0 && LoadPtr(e) == g_base + kGameEngineVtableRva) engine = e;
        else Sleep(50);
    }
    if (engine == 0) { Log("probe: no GEngine with the expected vtable after 60 s; stopping"); return 0; }
    Log("probe: GEngine=%p after %lu ms, device=%p", reinterpret_cast<void*>(engine), GetTickCount() - t0,
        reinterpret_cast<void*>(LoadPtr(engine + kStereoDeviceOffset)));
    bool called = false;
    if (init) {
        const int n = SwapEngineVtable(engine);
        Log("probe: engine vtable swapped (%d slots); main tid %lu", n, g_main_tid);
        called = true;  // the game-thread hook makes the call
    }
    bool f8_down = false, f9_down = false;
    int tick = 0;
    for (;;) {
        const std::uintptr_t dev = LoadPtr(engine + kStereoDeviceOffset);
        const bool f8 = (GetAsyncKeyState(VK_F8) & 0x8000) != 0;
        const bool f9 = (GetAsyncKeyState(VK_F9) & 0x8000) != 0;
        if (f8 && !f8_down) {
            const bool bypass = !g_bypass.load(std::memory_order_relaxed);
            g_bypass.store(bypass, std::memory_order_relaxed);
            SetStereoActive(!bypass && dev != 0);
            Log("hotkey F8: %s", bypass ? "bypass (flat 2D)" : "stereo active (3D)");
        }
        if (f9 && !f9_down) {
            const bool swap = !g_swap_eyes.load(std::memory_order_relaxed);
            g_swap_eyes.store(swap, std::memory_order_relaxed);
            Log("hotkey F9: swap_eyes=%d", swap ? 1 : 0);
        }
        f8_down = f8;
        f9_down = f9;

        if ((tick % 10) == 0) {
            const int s = tick / 10;
            if (init && !called && GetTickCount() - t0 >= delay_ms) {
                called = true;
                if (dev != 0) {
                    Log("probe: device already present (%p); not calling InitializeHMDDevice", reinterpret_cast<void*>(dev));
                } else if (!Readable(g_base + kInitHmdRva, sizeof(kInitHmdPrologue)) ||
                           std::memcmp(reinterpret_cast<const void*>(g_base + kInitHmdRva), kInitHmdPrologue, sizeof(kInitHmdPrologue)) != 0) {
                    Log("probe: InitializeHMDDevice prologue does not match this build; not calling it");
                } else {
                    Log("probe: worker-thread call is off; the game-thread hook makes the call");
                }
            }
            if (s == 20) {
                for (int i = 0; i < kMaxSlots; ++i) {
                    const std::uint32_t m = g_main_counts[i].load(), o = g_other_counts[i].load();
                    if (m || o) Log("probe: slot %d main=%u other=%u", i, m, o);
                }
            }
            static std::uintptr_t last = 1;
            if (dev != last) {
                Log("probe: t=%lu ms device=%p vtable_rva=0x%llx", GetTickCount() - t0, reinterpret_cast<void*>(dev),
                    static_cast<unsigned long long>(dev ? LoadPtr(dev) - g_base : 0));
                last = dev;
            }
        }
        ++tick;
        Sleep(50);
    }
}

}  // namespace

FARPROC Real(const char* symbol) {
    std::call_once(g_real_once, []() {
        wchar_t sys[MAX_PATH]{};
        const UINT n = GetSystemDirectoryW(sys, MAX_PATH);
        if (n > 0 && n + 16 < MAX_PATH) g_real = LoadLibraryW((std::wstring(sys, n) + L"\\dxgi.dll").c_str());
    });
    FARPROC p = g_real ? GetProcAddress(g_real, symbol) : nullptr;
    if (p == nullptr) std::abort();
    return p;
}

void Attach() {
    wchar_t exe[MAX_PATH]{};
    const DWORD len = GetModuleFileNameW(nullptr, exe, MAX_PATH);
    if (len == 0 || len >= MAX_PATH) return;
    const wchar_t* sep = std::wcsrchr(exe, L'\\');
    if (const wchar_t* f = std::wcsrchr(exe, L'/'); f != nullptr && (sep == nullptr || f > sep)) sep = f;
    const wchar_t* name = sep ? sep + 1 : exe;
    if (_wcsicmp(name, L"MafiaTheOldCountry.exe") != 0 || sep == nullptr) return;
    g_dir.assign(exe, static_cast<std::size_t>(sep + 1 - exe));
    g_game.store(true, std::memory_order_release);
    g_main_tid = GetCurrentThreadId();
    g_start_tick = GetTickCount();
    DeleteFileW((g_dir + L"flat3d-mafia.log").c_str());
    InitUiSbs(&Log, ReadIniDouble("hud_sbs", 1.0) != 0.0);
    Log("flat3d-mafia probe: attached (#500)");
    if (HANDLE t = CreateThread(nullptr, 0, Worker, nullptr, 0, nullptr)) CloseHandle(t);
}

}  // namespace mafia

#define FWD(ret, name, params, args)                                                   \
    ret WINAPI name params {                                                           \
        using Fn = ret(WINAPI*) params;                                                \
        return reinterpret_cast<Fn>(mafia::Real(#name)) args;                          \
    }

extern "C" {
HRESULT WINAPI CreateDXGIFactory(REFIID a, void** b) {
    using Fn = HRESULT(WINAPI*)(REFIID, void**);
    const HRESULT hr = reinterpret_cast<Fn>(mafia::Real("CreateDXGIFactory"))(a, b);
    if (SUCCEEDED(hr) && b && *b) mafia::OnFactoryCreated(*b);
    return hr;
}
HRESULT WINAPI CreateDXGIFactory1(REFIID a, void** b) {
    using Fn = HRESULT(WINAPI*)(REFIID, void**);
    const HRESULT hr = reinterpret_cast<Fn>(mafia::Real("CreateDXGIFactory1"))(a, b);
    if (SUCCEEDED(hr) && b && *b) mafia::OnFactoryCreated(*b);
    return hr;
}
HRESULT WINAPI CreateDXGIFactory2(UINT a, REFIID b, void** c) {
    using Fn = HRESULT(WINAPI*)(UINT, REFIID, void**);
    const HRESULT hr = reinterpret_cast<Fn>(mafia::Real("CreateDXGIFactory2"))(a, b, c);
    if (SUCCEEDED(hr) && c && *c) mafia::OnFactoryCreated(*c);
    return hr;
}
FWD(HRESULT, DXGIDeclareAdapterRemovalSupport, (), ())
FWD(HRESULT, DXGIGetDebugInterface1, (UINT a, REFIID b, void** c), (a, b, c))
}

BOOL APIENTRY DllMain(HINSTANCE instance, DWORD reason, LPVOID) {
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(instance);
        mafia::Attach();
    }
    return TRUE;
}
