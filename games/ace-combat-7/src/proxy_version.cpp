// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — ACE COMBAT 7: SKIES UNKNOWN (`steam:502500`, Unreal Engine 4.18, DX11)
// Loader-lock-safe `version.dll` proxy, `Ace7Game.exe` executable guard, `flat3d-ac7.ini`
// parser, and `flat3d-ac7.log` diagnostic logger (#41, #47, rulings 52, 64, 70).
//
// Loader-Lock & Process Safety Guarantees:
// 1. `DllMain` never calls `LoadLibraryW` or scans `.text`: it only disables thread notifications
//    and checks `GetModuleFileNameW(nullptr)` case-insensitively for `Ace7Game.exe` so helper or
//    crash-reporter subprocesses remain untouched.
// 2. `<SystemDirectory>\version.dll` is loaded lazily outside `DllMain` via `InitOnceExecuteOnce`
//    on the first forwarded `version.dll` export call, where `flat3d-ac7.ini` is parsed and the
//    SteamStub 3.1 post-unpack watcher thread is spawned without blocking startup.

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <atomic>
#include <cmath>
#include <cstdarg>
#include <cstdio>
#include <cstdlib>
#include <cwchar>
#include <mutex>
#include <string>
#include <string_view>

#include "ac7sbs/runtime.hpp"

namespace ac7sbs {
namespace {

constexpr const wchar_t* kTargetExeName = L"Ace7Game.exe";
constexpr const wchar_t* kConfigFileName = L"flat3d-ac7.ini";
constexpr const wchar_t* kLogFileName = L"flat3d-ac7.log";

INIT_ONCE g_real_version_once = INIT_ONCE_STATIC_INIT;
HMODULE g_real_version_dll = nullptr;

INIT_ONCE g_bootstrap_once = INIT_ONCE_STATIC_INIT;
std::atomic<bool> g_is_ac7_process{false};
std::wstring g_game_dir;
std::mutex g_log_mutex;

std::string TrimAscii(std::string_view s) {
    while (!s.empty() &&
           (s.front() == ' ' || s.front() == '\t' || s.front() == '\r' || s.front() == '\n')) {
        s.remove_prefix(1);
    }
    while (!s.empty() &&
           (s.back() == ' ' || s.back() == '\t' || s.back() == '\r' || s.back() == '\n')) {
        s.remove_suffix(1);
    }
    return std::string(s);
}

void LoadIniConfig() {
    const std::wstring ini_path = g_game_dir + kConfigFileName;
    FILE* f = _wfopen(ini_path.c_str(), L"rb");
    if (f == nullptr) {
        Log("config: %ls not found; using defaults (ipd_mm=64.0, convergence_m=10.0, world_scale=4.0, fov_deg=90.0)",
            kConfigFileName);
        return;
    }

    math::StereoTuning tuning = CurrentTuning();
    char line_buf[512];
    while (std::fgets(line_buf, sizeof(line_buf), f) != nullptr) {
        const std::string line = TrimAscii(line_buf);
        if (line.empty() || line[0] == '#' || line[0] == ';' || line[0] == '[') {
            continue;
        }
        const std::size_t eq = line.find('=');
        if (eq == std::string::npos) {
            continue;
        }
        const std::string key = TrimAscii(std::string_view(line).substr(0, eq));
        const std::string val = TrimAscii(std::string_view(line).substr(eq + 1));

        if (key == "ipd_mm") {
            const float parsed = std::strtof(val.c_str(), nullptr);
            if (std::isfinite(parsed) && parsed >= 40.0f && parsed <= 85.0f) {
                tuning.ipd_mm = parsed;
            }
        } else if (key == "convergence_m") {
            const float parsed = std::strtof(val.c_str(), nullptr);
            if (std::isfinite(parsed) && parsed >= 1.0f && parsed <= 500.0f) {
                tuning.convergence_m = parsed;
            }
        } else if (key == "world_scale") {
            const float parsed = std::strtof(val.c_str(), nullptr);
            if (std::isfinite(parsed) && parsed >= 0.5f && parsed <= 20.0f) {
                tuning.world_scale = parsed;
            }
        } else if (key == "fov_deg") {
            const float parsed = std::strtof(val.c_str(), nullptr);
            if (std::isfinite(parsed) && parsed >= 60.0f && parsed <= 120.0f) {
                tuning.fov_deg = parsed;
            }
        } else if (key == "sbs_width") {
            const unsigned long parsed = std::strtoul(val.c_str(), nullptr, 10);
            if (parsed >= 1280UL && parsed <= 16384UL) {
                tuning.sbs_width = static_cast<std::uint32_t>(parsed);
            }
        } else if (key == "sbs_height") {
            const unsigned long parsed = std::strtoul(val.c_str(), nullptr, 10);
            if (parsed >= 720UL && parsed <= 8192UL) {
                tuning.sbs_height = static_cast<std::uint32_t>(parsed);
            }
        } else if (key == "eye_width") {
            const unsigned long parsed = std::strtoul(val.c_str(), nullptr, 10);
            if (parsed >= 640UL && parsed <= 8192UL) {
                tuning.eye_width = static_cast<std::uint32_t>(parsed);
            }
        } else if (key == "eye_height") {
            const unsigned long parsed = std::strtoul(val.c_str(), nullptr, 10);
            if (parsed >= 720UL && parsed <= 8192UL) {
                tuning.eye_height = static_cast<std::uint32_t>(parsed);
            }
        }
    }
    std::fclose(f);
    SetCurrentTuning(tuning);
    Log("config: loaded ipd_mm=%.1f convergence_m=%.1f world_scale=%.1f fov_deg=%.1f sbs=%ux%u eye=%ux%u",
        tuning.ipd_mm,
        tuning.convergence_m,
        tuning.world_scale,
        tuning.fov_deg,
        tuning.sbs_width,
        tuning.sbs_height,
        tuning.eye_width,
        tuning.eye_height);
}

BOOL CALLBACK LoadSystemVersionCallback(PINIT_ONCE, PVOID, PVOID*) noexcept {
    wchar_t sys_dir[MAX_PATH]{};
    const UINT n = GetSystemDirectoryW(sys_dir, MAX_PATH);
    if (n == 0 || n + 13 >= MAX_PATH) {
        return FALSE;
    }
    std::wstring full_path(sys_dir, n);
    full_path += L"\\version.dll";
    g_real_version_dll = LoadLibraryW(full_path.c_str());
    return g_real_version_dll != nullptr ? TRUE : FALSE;
}

BOOL CALLBACK BootstrapStereoWatcherCallback(PINIT_ONCE, PVOID, PVOID*) noexcept {
    if (!g_is_ac7_process.load(std::memory_order_acquire)) {
        return TRUE;
    }
    DeleteFileW((g_game_dir + kLogFileName).c_str());
    Log("flat3d-ac7-proxy: attached to Ace7Game.exe (loader-lock safe; starting SteamStub watcher)");
    LoadIniConfig();
    StartStereoDeviceWatcher();
    return TRUE;
}

FARPROC ResolveVersionExport(const char* symbol) noexcept {
    if (g_is_ac7_process.load(std::memory_order_relaxed)) {
        InitOnceExecuteOnce(&g_bootstrap_once, &BootstrapStereoWatcherCallback, nullptr, nullptr);
    }
    if (!InitOnceExecuteOnce(&g_real_version_once, &LoadSystemVersionCallback, nullptr, nullptr) ||
        g_real_version_dll == nullptr) {
        TerminateProcess(GetCurrentProcess(), 1);
    }
    FARPROC proc = GetProcAddress(g_real_version_dll, symbol);
    if (proc == nullptr) {
        TerminateProcess(GetCurrentProcess(), 1);
    }
    return proc;
}

}  // namespace

void Log(const char* fmt, ...) {
    if (!g_is_ac7_process.load(std::memory_order_acquire) || g_game_dir.empty()) {
        return;
    }
    std::lock_guard<std::mutex> lock(g_log_mutex);
    const std::wstring path = g_game_dir + kLogFileName;
    FILE* f = _wfopen(path.c_str(), L"ab");
    if (f == nullptr) {
        return;
    }

    SYSTEMTIME st{};
    GetLocalTime(&st);
    std::fprintf(f,
                 "[%02u:%02u:%02u.%03u] [pid:%lu] ",
                 static_cast<unsigned>(st.wHour),
                 static_cast<unsigned>(st.wMinute),
                 static_cast<unsigned>(st.wSecond),
                 static_cast<unsigned>(st.wMilliseconds),
                 static_cast<unsigned long>(GetCurrentProcessId()));
    va_list args;
    va_start(args, fmt);
    std::vfprintf(f, fmt, args);
    va_end(args);
    std::fputc('\n', f);
    std::fclose(f);
}

}  // namespace ac7sbs

// ---------------------------------------------------------------------------
// 17 forwarded Windows `version.dll` exports matching `version.def` (`@1`..`@17`)
// ---------------------------------------------------------------------------

extern "C" {

BOOL WINAPI GetFileVersionInfoA(LPCSTR lptstrFilename, DWORD dwHandle, DWORD dwLen, LPVOID lpData) {
    using Fn = BOOL(WINAPI*)(LPCSTR, DWORD, DWORD, LPVOID);
    return reinterpret_cast<Fn>(ac7sbs::ResolveVersionExport("GetFileVersionInfoA"))(
        lptstrFilename, dwHandle, dwLen, lpData);
}

BOOL WINAPI GetFileVersionInfoByHandle(DWORD dwFlags, HANDLE hFile, LPVOID* lplpData, PDWORD pdwLen) {
    using Fn = BOOL(WINAPI*)(DWORD, HANDLE, LPVOID*, PDWORD);
    return reinterpret_cast<Fn>(ac7sbs::ResolveVersionExport("GetFileVersionInfoByHandle"))(
        dwFlags, hFile, lplpData, pdwLen);
}

BOOL WINAPI GetFileVersionInfoExA(DWORD dwFlags, LPCSTR lpwstrFilename, DWORD dwHandle, DWORD dwLen,
                                  LPVOID lpData) {
    using Fn = BOOL(WINAPI*)(DWORD, LPCSTR, DWORD, DWORD, LPVOID);
    return reinterpret_cast<Fn>(ac7sbs::ResolveVersionExport("GetFileVersionInfoExA"))(
        dwFlags, lpwstrFilename, dwHandle, dwLen, lpData);
}

BOOL WINAPI GetFileVersionInfoExW(DWORD dwFlags, LPCWSTR lpwstrFilename, DWORD dwHandle, DWORD dwLen,
                                  LPVOID lpData) {
    using Fn = BOOL(WINAPI*)(DWORD, LPCWSTR, DWORD, DWORD, LPVOID);
    return reinterpret_cast<Fn>(ac7sbs::ResolveVersionExport("GetFileVersionInfoExW"))(
        dwFlags, lpwstrFilename, dwHandle, dwLen, lpData);
}

DWORD WINAPI GetFileVersionInfoSizeA(LPCSTR lptstrFilename, LPDWORD lpdwHandle) {
    using Fn = DWORD(WINAPI*)(LPCSTR, LPDWORD);
    return reinterpret_cast<Fn>(ac7sbs::ResolveVersionExport("GetFileVersionInfoSizeA"))(
        lptstrFilename, lpdwHandle);
}

DWORD WINAPI GetFileVersionInfoSizeExA(DWORD dwFlags, LPCSTR lpwstrFilename, LPDWORD lpdwHandle) {
    using Fn = DWORD(WINAPI*)(DWORD, LPCSTR, LPDWORD);
    return reinterpret_cast<Fn>(ac7sbs::ResolveVersionExport("GetFileVersionInfoSizeExA"))(
        dwFlags, lpwstrFilename, lpdwHandle);
}

DWORD WINAPI GetFileVersionInfoSizeExW(DWORD dwFlags, LPCWSTR lpwstrFilename, LPDWORD lpdwHandle) {
    using Fn = DWORD(WINAPI*)(DWORD, LPCWSTR, LPDWORD);
    return reinterpret_cast<Fn>(ac7sbs::ResolveVersionExport("GetFileVersionInfoSizeExW"))(
        dwFlags, lpwstrFilename, lpdwHandle);
}

DWORD WINAPI GetFileVersionInfoSizeW(LPCWSTR lptstrFilename, LPDWORD lpdwHandle) {
    using Fn = DWORD(WINAPI*)(LPCWSTR, LPDWORD);
    return reinterpret_cast<Fn>(ac7sbs::ResolveVersionExport("GetFileVersionInfoSizeW"))(
        lptstrFilename, lpdwHandle);
}

BOOL WINAPI GetFileVersionInfoW(LPCWSTR lptstrFilename, DWORD dwHandle, DWORD dwLen, LPVOID lpData) {
    using Fn = BOOL(WINAPI*)(LPCWSTR, DWORD, DWORD, LPVOID);
    return reinterpret_cast<Fn>(ac7sbs::ResolveVersionExport("GetFileVersionInfoW"))(
        lptstrFilename, dwHandle, dwLen, lpData);
}

DWORD WINAPI VerFindFileA(DWORD uFlags, LPSTR szFileName, LPSTR szWinDir, LPSTR szAppDir,
                          LPSTR szCurDir, PUINT lpuCurDirLen, LPSTR szDestDir, PUINT lpuDestDirLen) {
    using Fn = DWORD(WINAPI*)(DWORD, LPSTR, LPSTR, LPSTR, LPSTR, PUINT, LPSTR, PUINT);
    return reinterpret_cast<Fn>(ac7sbs::ResolveVersionExport("VerFindFileA"))(
        uFlags, szFileName, szWinDir, szAppDir, szCurDir, lpuCurDirLen, szDestDir, lpuDestDirLen);
}

DWORD WINAPI VerFindFileW(DWORD uFlags, LPWSTR szFileName, LPWSTR szWinDir, LPWSTR szAppDir,
                          LPWSTR szCurDir, PUINT lpuCurDirLen, LPWSTR szDestDir,
                          PUINT lpuDestDirLen) {
    using Fn = DWORD(WINAPI*)(DWORD, LPWSTR, LPWSTR, LPWSTR, LPWSTR, PUINT, LPWSTR, PUINT);
    return reinterpret_cast<Fn>(ac7sbs::ResolveVersionExport("VerFindFileW"))(
        uFlags, szFileName, szWinDir, szAppDir, szCurDir, lpuCurDirLen, szDestDir, lpuDestDirLen);
}

DWORD WINAPI VerInstallFileA(DWORD uFlags, LPSTR szSrcFileName, LPSTR szDestFileName,
                             LPSTR szSrcDir, LPSTR szDestDir, LPSTR szCurDir, LPSTR szTmpFile,
                             PUINT lpuTmpFileLen) {
    using Fn = DWORD(WINAPI*)(DWORD, LPSTR, LPSTR, LPSTR, LPSTR, LPSTR, LPSTR, PUINT);
    return reinterpret_cast<Fn>(ac7sbs::ResolveVersionExport("VerInstallFileA"))(
        uFlags, szSrcFileName, szDestFileName, szSrcDir, szDestDir, szCurDir, szTmpFile,
        lpuTmpFileLen);
}

DWORD WINAPI VerInstallFileW(DWORD uFlags, LPWSTR szSrcFileName, LPWSTR szDestFileName,
                             LPWSTR szSrcDir, LPWSTR szDestDir, LPWSTR szCurDir, LPWSTR szTmpFile,
                             PUINT lpuTmpFileLen) {
    using Fn = DWORD(WINAPI*)(DWORD, LPWSTR, LPWSTR, LPWSTR, LPWSTR, LPWSTR, LPWSTR, PUINT);
    return reinterpret_cast<Fn>(ac7sbs::ResolveVersionExport("VerInstallFileW"))(
        uFlags, szSrcFileName, szDestFileName, szSrcDir, szDestDir, szCurDir, szTmpFile,
        lpuTmpFileLen);
}

DWORD WINAPI VerLanguageNameA(DWORD wLang, LPSTR szLang, DWORD cchLang) {
    using Fn = DWORD(WINAPI*)(DWORD, LPSTR, DWORD);
    return reinterpret_cast<Fn>(ac7sbs::ResolveVersionExport("VerLanguageNameA"))(
        wLang, szLang, cchLang);
}

DWORD WINAPI VerLanguageNameW(DWORD wLang, LPWSTR szLang, DWORD cchLang) {
    using Fn = DWORD(WINAPI*)(DWORD, LPWSTR, DWORD);
    return reinterpret_cast<Fn>(ac7sbs::ResolveVersionExport("VerLanguageNameW"))(
        wLang, szLang, cchLang);
}

BOOL WINAPI VerQueryValueA(LPCVOID pBlock, LPCSTR lpSubBlock, LPVOID* lplpBuffer, PUINT puLen) {
    using Fn = BOOL(WINAPI*)(LPCVOID, LPCSTR, LPVOID*, PUINT);
    return reinterpret_cast<Fn>(ac7sbs::ResolveVersionExport("VerQueryValueA"))(
        pBlock, lpSubBlock, lplpBuffer, puLen);
}

BOOL WINAPI VerQueryValueW(LPCVOID pBlock, LPCWSTR lpSubBlock, LPVOID* lplpBuffer, PUINT puLen) {
    using Fn = BOOL(WINAPI*)(LPCVOID, LPCWSTR, LPVOID*, PUINT);
    return reinterpret_cast<Fn>(ac7sbs::ResolveVersionExport("VerQueryValueW"))(
        pBlock, lpSubBlock, lplpBuffer, puLen);
}

}  // extern "C"

BOOL APIENTRY DllMain(HINSTANCE instance, DWORD reason, LPVOID reserved) {
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(instance);

        wchar_t exe_path[MAX_PATH]{};
        const DWORD len = GetModuleFileNameW(nullptr, exe_path, MAX_PATH);
        if (len == 0 || len >= MAX_PATH) {
            return TRUE;
        }
        const wchar_t* slash_back = std::wcsrchr(exe_path, L'\\');
        const wchar_t* slash_fwd = std::wcsrchr(exe_path, L'/');
        const wchar_t* sep = slash_back;
        if (slash_fwd != nullptr && (sep == nullptr || slash_fwd > sep)) {
            sep = slash_fwd;
        }
        const wchar_t* basename = sep != nullptr ? (sep + 1) : exe_path;
        if (_wcsicmp(basename, ac7sbs::kTargetExeName) != 0) {
            return TRUE;
        }

        if (sep != nullptr) {
            ac7sbs::g_game_dir.assign(exe_path, static_cast<std::size_t>((sep + 1) - exe_path));
        }
        ac7sbs::g_is_ac7_process.store(true, std::memory_order_release);
    } else if (reason == DLL_PROCESS_DETACH) {
        if (ac7sbs::g_is_ac7_process.load(std::memory_order_acquire)) {
            ac7sbs::StopStereoDeviceWatcher(reserved != nullptr);
        }
    }
    return TRUE;
}
