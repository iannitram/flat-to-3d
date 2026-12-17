// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — The Alters (`steam:1601570`) `dxgi.dll` proxy: forwards the five exports to the
// real dxgi.dll from the system directory, filters to `TheAlters-Win64-Shipping.exe`, reads
// `flat3d-alters.ini` and writes `flat3d-alters.log` beside the exe (#490).
//
// Modelled on games/death-stranding-2/src/proxy_version.cpp: the real DLL is loaded lazily from
// GetSystemDirectoryW on the first forwarded call, never under the loader lock. For a static load
// DllMain also checks the exe build and installs the GetProjectionData entry hook, before the
// exe's entry point runs; then it starts the worker thread (ini and hotkeys).

#include <windows.h>

#include <atomic>
#include <cstdarg>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cwchar>
#include <string>
#include <string_view>

#include "alters/build_facts.hpp"
#include "alters/runtime.hpp"
#include "ui_sbs.hpp"

namespace alters {
namespace {

constexpr const wchar_t* kConfigFileName = L"flat3d-alters.ini";
constexpr const wchar_t* kLogFileName = L"flat3d-alters.log";

// A plain SRWLOCK: usable from any thread, no C++ runtime lock object to construct.
SRWLOCK g_log_lock = SRWLOCK_INIT;
std::wstring g_game_dir;
std::atomic<bool> g_is_game_process{false};
INIT_ONCE g_real_dxgi_once = INIT_ONCE_STATIC_INIT;
HMODULE g_real_dxgi = nullptr;

std::string TrimAscii(std::string_view s) {
    while (!s.empty() && (s.front() == ' ' || s.front() == '\t' || s.front() == '\r' ||
                          s.front() == '\n')) {
        s.remove_prefix(1);
    }
    while (!s.empty() && (s.back() == ' ' || s.back() == '\t' || s.back() == '\r' ||
                          s.back() == '\n')) {
        s.remove_suffix(1);
    }
    return std::string(s);
}

bool ParseBool(const std::string& v, bool fallback) {
    if (v == "1" || v == "true" || v == "on" || v == "yes") return true;
    if (v == "0" || v == "false" || v == "off" || v == "no") return false;
    return fallback;
}

BOOL CALLBACK LoadRealDxgi(PINIT_ONCE, PVOID, PVOID*) {
    wchar_t sys_dir[MAX_PATH]{};
    const UINT n = GetSystemDirectoryW(sys_dir, MAX_PATH);
    if (n == 0 || n + 10 >= MAX_PATH) {
        return TRUE;
    }
    std::wstring full_path(sys_dir, n);
    full_path += L"\\dxgi.dll";
    g_real_dxgi = LoadLibraryW(full_path.c_str());
    if (g_real_dxgi == nullptr) {
        Log("dxgi: could not load the system dxgi.dll (error %lu)", GetLastError());
    }
    return TRUE;
}

FARPROC RealDxgiExport(const char* symbol) {
    InitOnceExecuteOnce(&g_real_dxgi_once, LoadRealDxgi, nullptr, nullptr);
    if (g_real_dxgi == nullptr) return nullptr;
    return GetProcAddress(g_real_dxgi, symbol);
}

DWORD WINAPI WorkerThread(LPVOID) {
    const Config config = LoadConfig();
    RunStereoWorker(config);
    return 0;
}

}  // namespace

void Log(const char* fmt, ...) {
    if (!g_is_game_process.load(std::memory_order_acquire) || g_game_dir.empty()) {
        return;
    }
    AcquireSRWLockExclusive(&g_log_lock);
    const std::wstring path = g_game_dir + kLogFileName;
    FILE* f = _wfopen(path.c_str(), L"ab");
    if (!f) {
        ReleaseSRWLockExclusive(&g_log_lock);
        return;
    }

    SYSTEMTIME st{};
    GetLocalTime(&st);
    std::fprintf(f, "[%02u:%02u:%02u.%03u] [tid:%lu] ", static_cast<unsigned>(st.wHour),
                 static_cast<unsigned>(st.wMinute), static_cast<unsigned>(st.wSecond),
                 static_cast<unsigned>(st.wMilliseconds),
                 static_cast<unsigned long>(GetCurrentThreadId()));
    va_list args;
    va_start(args, fmt);
    std::vfprintf(f, fmt, args);
    va_end(args);
    std::fputc('\n', f);
    std::fclose(f);
    ReleaseSRWLockExclusive(&g_log_lock);
}

Config LoadConfig() {
    Config config{};
    const std::wstring ini_path = g_game_dir + kConfigFileName;
    FILE* f = _wfopen(ini_path.c_str(), L"rb");
    if (!f) {
        Log("config: %ls not found; using defaults", kConfigFileName);
    } else {
        char line_buf[512];
        while (std::fgets(line_buf, sizeof(line_buf), f) != nullptr) {
            const std::string line = TrimAscii(line_buf);
            if (line.empty() || line[0] == '#' || line[0] == ';' || line[0] == '[') continue;
            const std::size_t eq = line.find('=');
            if (eq == std::string::npos) continue;
            const std::string key = TrimAscii(std::string_view(line).substr(0, eq));
            const std::string val = TrimAscii(std::string_view(line).substr(eq + 1));
            if (key == "ipd_mm") {
                const double v = std::strtod(val.c_str(), nullptr);
                if (v >= 40.0 && v <= 85.0) config.ipd_mm = v;
                else Log("config: ipd_mm=%s out of range 40..85; kept %.1f", val.c_str(), config.ipd_mm);
            } else if (key == "convergence_m") {
                const double v = std::strtod(val.c_str(), nullptr);
                if (v >= 0.3 && v <= 100.0) config.convergence_m = v;
                else Log("config: convergence_m=%s out of range 0.3..100; kept %.2f", val.c_str(),
                         config.convergence_m);
            } else if (key == "enabled") {
                config.enabled = ParseBool(val, config.enabled);
            } else if (key == "fov_from_game") {
                config.fov_from_game = ParseBool(val, config.fov_from_game);
            } else if (key == "swap_eyes") {
                config.swap_eyes = ParseBool(val, config.swap_eyes);
            } else if (key == "hud_sbs") {
                config.hud_sbs = ParseBool(val, config.hud_sbs);
            }
        }
        std::fclose(f);
    }
    Log("config: ipd_mm=%.1f convergence_m=%.2f enabled=%d fov_from_game=%d swap_eyes=%d hud_sbs=%d",
        config.ipd_mm, config.convergence_m, config.enabled ? 1 : 0, config.fov_from_game ? 1 : 0,
        config.swap_eyes ? 1 : 0, config.hud_sbs ? 1 : 0);
    InitUiSbs(&Log, config.hud_sbs);
    return config;
}

}  // namespace alters

// ---------------------------------------------------------------------------
// The five dxgi.dll exports (dxgi.def). These are every dxgi export that the game, its plugins
// and the Proton prefix's D3D DLLs import, and all that DXVK's dxgi.dll exports.
// ---------------------------------------------------------------------------

extern "C" {

HRESULT WINAPI CreateDXGIFactory(REFIID riid, void** factory) {
    using Fn = HRESULT(WINAPI*)(REFIID, void**);
    const auto fn = reinterpret_cast<Fn>(alters::RealDxgiExport("CreateDXGIFactory"));
    if (fn == nullptr) return E_NOTIMPL;
    const HRESULT hr = fn(riid, factory);
    if (SUCCEEDED(hr) && factory != nullptr && *factory != nullptr) {
        alters::OnFactoryCreated(*factory);
    }
    return hr;
}

HRESULT WINAPI CreateDXGIFactory1(REFIID riid, void** factory) {
    using Fn = HRESULT(WINAPI*)(REFIID, void**);
    const auto fn = reinterpret_cast<Fn>(alters::RealDxgiExport("CreateDXGIFactory1"));
    if (fn == nullptr) return E_NOTIMPL;
    const HRESULT hr = fn(riid, factory);
    if (SUCCEEDED(hr) && factory != nullptr && *factory != nullptr) {
        alters::OnFactoryCreated(*factory);
    }
    return hr;
}

HRESULT WINAPI CreateDXGIFactory2(UINT flags, REFIID riid, void** factory) {
    using Fn = HRESULT(WINAPI*)(UINT, REFIID, void**);
    const auto fn = reinterpret_cast<Fn>(alters::RealDxgiExport("CreateDXGIFactory2"));
    if (fn == nullptr) return E_NOTIMPL;
    const HRESULT hr = fn(flags, riid, factory);
    if (SUCCEEDED(hr) && factory != nullptr && *factory != nullptr) {
        alters::OnFactoryCreated(*factory);
    }
    return hr;
}

HRESULT WINAPI DXGIDeclareAdapterRemovalSupport() {
    using Fn = HRESULT(WINAPI*)();
    const auto fn = reinterpret_cast<Fn>(alters::RealDxgiExport("DXGIDeclareAdapterRemovalSupport"));
    return fn != nullptr ? fn() : E_NOTIMPL;
}

HRESULT WINAPI DXGIGetDebugInterface1(UINT flags, REFIID riid, void** debug) {
    using Fn = HRESULT(WINAPI*)(UINT, REFIID, void**);
    const auto fn = reinterpret_cast<Fn>(alters::RealDxgiExport("DXGIGetDebugInterface1"));
    return fn != nullptr ? fn(flags, riid, debug) : E_NOINTERFACE;
}

}  // extern "C"

BOOL APIENTRY DllMain(HINSTANCE instance, DWORD reason, LPVOID reserved) {
    if (reason != DLL_PROCESS_ATTACH) return TRUE;
    DisableThreadLibraryCalls(instance);

    wchar_t exe_path[MAX_PATH]{};
    const DWORD len = GetModuleFileNameW(nullptr, exe_path, MAX_PATH);
    if (len == 0 || len >= MAX_PATH) return TRUE;
    const wchar_t* slash_back = std::wcsrchr(exe_path, L'\\');
    const wchar_t* slash_fwd = std::wcsrchr(exe_path, L'/');
    const wchar_t* sep = slash_back;
    if (slash_fwd != nullptr && (sep == nullptr || slash_fwd > sep)) sep = slash_fwd;
    const wchar_t* basename = sep != nullptr ? (sep + 1) : exe_path;
    if (_wcsicmp(basename, alters::facts::kExeName) != 0) {
        // Another process (crash reporter, tools): forward only, stay silent.
        return TRUE;
    }
    if (sep != nullptr) {
        alters::g_game_dir.assign(exe_path, static_cast<std::size_t>((sep + 1) - exe_path));
    }
    alters::g_is_game_process.store(true, std::memory_order_release);
    DeleteFileW((alters::g_game_dir + alters::kLogFileName).c_str());
    alters::Log("flat3d-alters: attached to %ls (dxgi.dll proxy, #490)", alters::facts::kExeName);
    alters::InitUiSbs(&alters::Log, true);

    // A non-null `reserved` means a static load: the exe imports dxgi.dll, so we are loaded while
    // its imports are resolved, before its entry point runs and before any engine thread exists.
    // Only then is the inline hook written. A dynamic (late) load changes nothing.
    if (reserved != nullptr) {
        alters::InstallAtProcessStart();
    } else {
        alters::Log("flat3d-alters: loaded late (dynamic LoadLibrary), so the stereo takeover is "
                    "off; forwarding only");
    }

    // The thread starts running only after the loader lock is released.
    HANDLE thread = CreateThread(nullptr, 0, alters::WorkerThread, nullptr, 0, nullptr);
    if (thread != nullptr) {
        CloseHandle(thread);
    } else {
        alters::Log("flat3d-alters: CreateThread failed (%lu); running unmodified", GetLastError());
    }
    return TRUE;
}
