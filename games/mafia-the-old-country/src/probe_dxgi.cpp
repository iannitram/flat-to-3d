// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Mafia: The Old Country (`steam:1941540`) PROBE `dxgi.dll` proxy (#500). Not for release.
//
// Forwards the five dxgi.dll exports to the system dxgi.dll (the game loads version.dll from the system folder only). In MafiaTheOldCountry.exe only, a
// worker thread waits for GEngine, logs the engine's stereo device pointer, and (with the flag file
// `mafia_init_hmd.flag` beside the exe) calls the engine's own InitializeHMDDevice once, because this
// build never calls it, so `-emulatestereo` has no effect. Writes `flat3d-mafia.log` beside the exe.

#include <windows.h>
#include <intrin.h>

#include <atomic>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cwchar>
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

DWORD WINAPI Worker(LPVOID) {
    g_base = reinterpret_cast<std::uintptr_t>(GetModuleHandleW(nullptr));
    const bool init = GetFileAttributesW((g_dir + L"mafia_init_hmd.flag").c_str()) != INVALID_FILE_ATTRIBUTES;
    DWORD delay_ms = 20000;
    if (FILE* f = _wfopen((g_dir + L"mafia_init_hmd.flag").c_str(), L"rb")) {
        char buf[32]{};
        if (std::fgets(buf, sizeof(buf), f) != nullptr && std::atoi(buf) > 0) delay_ms = static_cast<DWORD>(std::atoi(buf));
        std::fclose(f);
    }
    Log("probe: base=%p init_hmd=%d delay_ms=%lu cmdline=%ls", reinterpret_cast<void*>(g_base), init ? 1 : 0, delay_ms, GetCommandLineW());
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
    for (int s = 0; s < 600; ++s) {
        const std::uintptr_t dev = LoadPtr(engine + kStereoDeviceOffset);
        if (init && !called && GetTickCount() - t0 >= delay_ms) {
            called = true;
            if (dev != 0) {
                Log("probe: device already present (%p); not calling InitializeHMDDevice", reinterpret_cast<void*>(dev));
            } else if (!Readable(g_base + kInitHmdRva, sizeof(kInitHmdPrologue)) ||
                       std::memcmp(reinterpret_cast<const void*>(g_base + kInitHmdRva), kInitHmdPrologue, sizeof(kInitHmdPrologue)) != 0) {
                Log("probe: InitializeHMDDevice prologue does not match this build; not calling it");
            } else {
                bool r = false;
                // The game blanks FCommandLine after startup (CmdLine[0] = 0), so Param("emulatestereo") fails.
                // Put the leading space back for this one call, then restore the blank.
                auto* cmd = reinterpret_cast<wchar_t*>(g_base + 0xAF1A700);
                const wchar_t saved = cmd[0];
                if (saved == 0 && cmd[1] == L'-') cmd[0] = L' ';
                LogGates("before");
                const bool ok = CallInitHmd(engine, &r);
                LogGates("after");
                cmd[0] = saved;
                const std::uintptr_t d = LoadPtr(engine + kStereoDeviceOffset);
                Log("probe: called InitializeHMDDevice ok=%d returned=%d device=%p vtable_rva=0x%llx (fake=0x%llx)", ok ? 1 : 0, r ? 1 : 0,
                    reinterpret_cast<void*>(d), static_cast<unsigned long long>(d ? LoadPtr(d) - g_base : 0),
                    static_cast<unsigned long long>(kFakeDeviceVtableRva));
            }
        }
        static std::uintptr_t last = 1;
        if (dev != last) {
            Log("probe: t=%lu ms device=%p vtable_rva=0x%llx", GetTickCount() - t0, reinterpret_cast<void*>(dev),
                static_cast<unsigned long long>(dev ? LoadPtr(dev) - g_base : 0));
            last = dev;
        }
        Sleep(500);
    }
    Log("probe: done");
    return 0;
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
    DeleteFileW((g_dir + L"flat3d-mafia.log").c_str());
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
FWD(HRESULT, CreateDXGIFactory, (REFIID a, void** b), (a, b))
FWD(HRESULT, CreateDXGIFactory1, (REFIID a, void** b), (a, b))
FWD(HRESULT, CreateDXGIFactory2, (UINT a, REFIID b, void** c), (a, b, c))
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
