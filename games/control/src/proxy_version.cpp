// SPDX-License-Identifier: GPL-3.0-only AND MIT
// Flat to 3D — Control (`steam:870780`, Remedy Northlight, Direct3D 12) Quiver-free `version.dll`
// proxy loader, `Control_DX12.exe` process filter, `flat3d-control.ini` reader, and
// `flat3d-control-threshold.log` telemetry writer (#451).
//
// License & attribution:
// - Repository (`iannitram/flat-to-3d`): GPL-3.0-only.
// - Stereoscopic DX12 architecture derived from `AndrewGaspar/threshold` @
//   `4eb9c5b022dad251869c64a4b90aef1ba4e1ebac` (`third_party/threshold-sbs/`):
//   MIT License — Copyright (c) 2026 Andrew Gaspar (`third_party/threshold-sbs/LICENSE`).
// - Lazy loader-lock-safe `GetSystemDirectoryW` + `\version.dll` 17-export forwarding pattern from
//   `games/alan-wake-2/proxy/src/lib.rs` and `games/death-stranding-2/src/proxy_version.cpp`.

#include <windows.h>

#include <atomic>
#include <cstdarg>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cwchar>
#include <mutex>
#include <string>

#include "controlsbs/runtime.hpp"

namespace controlsbs {
namespace {

std::mutex g_log_mutex;
std::wstring g_game_dir;
std::atomic<bool> g_is_control_dx12{false};
std::once_flag g_real_version_once;
HMODULE g_real_version_dll = nullptr;
std::once_flag g_hooks_once;

ControlIniValues g_config{};
RuntimeTelemetry g_telemetry{};

void LoadControlIniFromDisk() {
    const std::wstring ini_path = g_game_dir + kConfigFileName;
    FILE* f = _wfopen(ini_path.c_str(), L"rb");
    if (f == nullptr) {
        SetActiveConfig(ControlIniValues{});
        Log("config: %ls not present; using defaults (sbs=%ux%u eye=%ux%u hud_dup=+%dpx "
            "history_mask=%d tile_hold=%d dlss_per_eye=1 as_once=%d)",
            kConfigFileName,
            g_config.sbs_width,
            g_config.sbs_height,
            g_config.eye_width,
            g_config.eye_height,
            static_cast<int>(g_config.hud_dup_offset_px),
            g_config.history_mask,
            g_config.tile_hold,
            g_config.as_once);
        return;
    }

    std::string contents;
    char chunk[1024];
    while (const std::size_t got = std::fread(chunk, 1, sizeof(chunk), f)) {
        contents.append(chunk, got);
    }
    std::fclose(f);

    const ControlIniValues parsed = ParseControlIniText(contents);
    SetActiveConfig(parsed);
    Log("config: loaded %ls (stereo=%d ipd_mm=%.2f convergence_m=%.2f sbs=%ux%u eye=%ux%u "
        "hud_dup=+%dpx history_mask=%d tile_hold=%d dlss_per_eye=%d as_once=%d vsync_off=%d)",
        kConfigFileName,
        parsed.stereo_enabled ? 1 : 0,
        parsed.ipd_mm,
        parsed.convergence_m,
        parsed.sbs_width,
        parsed.sbs_height,
        parsed.eye_width,
        parsed.eye_height,
        static_cast<int>(parsed.hud_dup_offset_px),
        parsed.history_mask,
        parsed.tile_hold,
        parsed.dlss_per_eye ? 1 : 0,
        parsed.as_once,
        parsed.disable_vsync ? 1 : 0);
}

HMODULE RealVersionModule() {
    std::call_once(g_real_version_once, []() {
        wchar_t sys_dir[MAX_PATH]{};
        const UINT n = GetSystemDirectoryW(sys_dir, MAX_PATH);
        if (n == 0 || n + 13 >= MAX_PATH) {
            std::abort();
        }
        std::wstring full_path(sys_dir, n);
        full_path += L"\\version.dll";
        g_real_version_dll = LoadLibraryW(full_path.c_str());
        if (g_real_version_dll == nullptr) {
            std::abort();
        }
    });
    return g_real_version_dll;
}

FARPROC ResolveVersionExport(const char* symbol) {
    // Arm the threshold DX12 Full-SBS harness once outside DllMain's NT PEB loader lock on the
    // first post-attach `version.dll` export call inside `Control_DX12.exe`.
    if (g_is_control_dx12.load(std::memory_order_acquire)) {
        std::call_once(g_hooks_once, []() {
            LoadControlIniFromDisk();
            const bool win_ok = StartWindowSpoof();
            const bool eye_ok = StartEyeStateMux();
            const bool d3d_ok = InstallD3d12SbsHooks();
            Log("startup: threshold Quiver-free harness armed (window_spoof=%d eyestate_mux=%d "
                "d3d12_sbs=%d target_build=%u/%s)",
                win_ok ? 1 : 0,
                eye_ok ? 1 : 0,
                d3d_ok ? 1 : 0,
                static_cast<unsigned>(kSteamBuildId),
                kNorthlightFileVersion);
        });
    }
    FARPROC proc = GetProcAddress(RealVersionModule(), symbol);
    if (proc == nullptr) {
        std::abort();
    }
    return proc;
}

}  // namespace

void Log(const char* fmt, ...) {
    if (!g_is_control_dx12.load(std::memory_order_acquire) || g_game_dir.empty()) {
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

const ControlIniValues& ActiveConfig() noexcept {
    return g_config;
}

void SetActiveConfig(const ControlIniValues& cfg) noexcept {
    g_config = cfg;
    g_telemetry.stereo_active.store(cfg.stereo_enabled, std::memory_order_release);
}

RuntimeTelemetry& Telemetry() noexcept {
    return g_telemetry;
}

}  // namespace controlsbs

// ---------------------------------------------------------------------------
// 17 forwarded `version.dll` exports matching `version.def` (`@1`..`@17`)
// ---------------------------------------------------------------------------

extern "C" {

BOOL WINAPI GetFileVersionInfoA(LPCSTR lptstrFilename, DWORD dwHandle, DWORD dwLen, LPVOID lpData) {
    using Fn = BOOL(WINAPI*)(LPCSTR, DWORD, DWORD, LPVOID);
    return reinterpret_cast<Fn>(controlsbs::ResolveVersionExport("GetFileVersionInfoA"))(
        lptstrFilename, dwHandle, dwLen, lpData);
}

BOOL WINAPI GetFileVersionInfoByHandle(DWORD dwFlags, HANDLE hFile, LPVOID* lplpData, PDWORD pdwLen) {
    using Fn = BOOL(WINAPI*)(DWORD, HANDLE, LPVOID*, PDWORD);
    return reinterpret_cast<Fn>(controlsbs::ResolveVersionExport("GetFileVersionInfoByHandle"))(
        dwFlags, hFile, lplpData, pdwLen);
}

BOOL WINAPI GetFileVersionInfoExA(DWORD dwFlags, LPCSTR lpwstrFilename, DWORD dwHandle, DWORD dwLen,
                                  LPVOID lpData) {
    using Fn = BOOL(WINAPI*)(DWORD, LPCSTR, DWORD, DWORD, LPVOID);
    return reinterpret_cast<Fn>(controlsbs::ResolveVersionExport("GetFileVersionInfoExA"))(
        dwFlags, lpwstrFilename, dwHandle, dwLen, lpData);
}

BOOL WINAPI GetFileVersionInfoExW(DWORD dwFlags, LPCWSTR lpwstrFilename, DWORD dwHandle, DWORD dwLen,
                                  LPVOID lpData) {
    using Fn = BOOL(WINAPI*)(DWORD, LPCWSTR, DWORD, DWORD, LPVOID);
    return reinterpret_cast<Fn>(controlsbs::ResolveVersionExport("GetFileVersionInfoExW"))(
        dwFlags, lpwstrFilename, dwHandle, dwLen, lpData);
}

DWORD WINAPI GetFileVersionInfoSizeA(LPCSTR lptstrFilename, LPDWORD lpdwHandle) {
    using Fn = DWORD(WINAPI*)(LPCSTR, LPDWORD);
    return reinterpret_cast<Fn>(controlsbs::ResolveVersionExport("GetFileVersionInfoSizeA"))(
        lptstrFilename, lpdwHandle);
}

DWORD WINAPI GetFileVersionInfoSizeExA(DWORD dwFlags, LPCSTR lpwstrFilename, LPDWORD lpdwHandle) {
    using Fn = DWORD(WINAPI*)(DWORD, LPCSTR, LPDWORD);
    return reinterpret_cast<Fn>(controlsbs::ResolveVersionExport("GetFileVersionInfoSizeExA"))(
        dwFlags, lpwstrFilename, lpdwHandle);
}

DWORD WINAPI GetFileVersionInfoSizeExW(DWORD dwFlags, LPCWSTR lpwstrFilename, LPDWORD lpdwHandle) {
    using Fn = DWORD(WINAPI*)(DWORD, LPCWSTR, LPDWORD);
    return reinterpret_cast<Fn>(controlsbs::ResolveVersionExport("GetFileVersionInfoSizeExW"))(
        dwFlags, lpwstrFilename, lpdwHandle);
}

DWORD WINAPI GetFileVersionInfoSizeW(LPCWSTR lptstrFilename, LPDWORD lpdwHandle) {
    using Fn = DWORD(WINAPI*)(LPCWSTR, LPDWORD);
    return reinterpret_cast<Fn>(controlsbs::ResolveVersionExport("GetFileVersionInfoSizeW"))(
        lptstrFilename, lpdwHandle);
}

BOOL WINAPI GetFileVersionInfoW(LPCWSTR lptstrFilename, DWORD dwHandle, DWORD dwLen, LPVOID lpData) {
    using Fn = BOOL(WINAPI*)(LPCWSTR, DWORD, DWORD, LPVOID);
    return reinterpret_cast<Fn>(controlsbs::ResolveVersionExport("GetFileVersionInfoW"))(
        lptstrFilename, dwHandle, dwLen, lpData);
}

DWORD WINAPI VerFindFileA(DWORD uFlags, LPSTR szFileName, LPSTR szWinDir, LPSTR szAppDir,
                          LPSTR szCurDir, PUINT lpuCurDirLen, LPSTR szDestDir, PUINT lpuDestDirLen) {
    using Fn = DWORD(WINAPI*)(DWORD, LPSTR, LPSTR, LPSTR, LPSTR, PUINT, LPSTR, PUINT);
    return reinterpret_cast<Fn>(controlsbs::ResolveVersionExport("VerFindFileA"))(
        uFlags, szFileName, szWinDir, szAppDir, szCurDir, lpuCurDirLen, szDestDir, lpuDestDirLen);
}

DWORD WINAPI VerFindFileW(DWORD uFlags, LPWSTR szFileName, LPWSTR szWinDir, LPWSTR szAppDir,
                          LPWSTR szCurDir, PUINT lpuCurDirLen, LPWSTR szDestDir,
                          PUINT lpuDestDirLen) {
    using Fn = DWORD(WINAPI*)(DWORD, LPWSTR, LPWSTR, LPWSTR, LPWSTR, PUINT, LPWSTR, PUINT);
    return reinterpret_cast<Fn>(controlsbs::ResolveVersionExport("VerFindFileW"))(
        uFlags, szFileName, szWinDir, szAppDir, szCurDir, lpuCurDirLen, szDestDir, lpuDestDirLen);
}

DWORD WINAPI VerInstallFileA(DWORD uFlags, LPSTR szSrcFileName, LPSTR szDestFileName,
                             LPSTR szSrcDir, LPSTR szDestDir, LPSTR szCurDir, LPSTR szTmpFile,
                             PUINT lpuTmpFileLen) {
    using Fn = DWORD(WINAPI*)(DWORD, LPSTR, LPSTR, LPSTR, LPSTR, LPSTR, LPSTR, PUINT);
    return reinterpret_cast<Fn>(controlsbs::ResolveVersionExport("VerInstallFileA"))(
        uFlags, szSrcFileName, szDestFileName, szSrcDir, szDestDir, szCurDir, szTmpFile,
        lpuTmpFileLen);
}

DWORD WINAPI VerInstallFileW(DWORD uFlags, LPWSTR szSrcFileName, LPWSTR szDestFileName,
                             LPWSTR szSrcDir, LPWSTR szDestDir, LPWSTR szCurDir, LPWSTR szTmpFile,
                             PUINT lpuTmpFileLen) {
    using Fn = DWORD(WINAPI*)(DWORD, LPWSTR, LPWSTR, LPWSTR, LPWSTR, LPWSTR, LPWSTR, PUINT);
    return reinterpret_cast<Fn>(controlsbs::ResolveVersionExport("VerInstallFileW"))(
        uFlags, szSrcFileName, szDestFileName, szSrcDir, szDestDir, szCurDir, szTmpFile,
        lpuTmpFileLen);
}

DWORD WINAPI VerLanguageNameA(DWORD wLang, LPSTR szLang, DWORD cchLang) {
    using Fn = DWORD(WINAPI*)(DWORD, LPSTR, DWORD);
    return reinterpret_cast<Fn>(controlsbs::ResolveVersionExport("VerLanguageNameA"))(
        wLang, szLang, cchLang);
}

DWORD WINAPI VerLanguageNameW(DWORD wLang, LPWSTR szLang, DWORD cchLang) {
    using Fn = DWORD(WINAPI*)(DWORD, LPWSTR, DWORD);
    return reinterpret_cast<Fn>(controlsbs::ResolveVersionExport("VerLanguageNameW"))(
        wLang, szLang, cchLang);
}

BOOL WINAPI VerQueryValueA(LPCVOID pBlock, LPCSTR lpSubBlock, LPVOID* lplpBuffer, PUINT puLen) {
    using Fn = BOOL(WINAPI*)(LPCVOID, LPCSTR, LPVOID*, PUINT);
    return reinterpret_cast<Fn>(controlsbs::ResolveVersionExport("VerQueryValueA"))(
        pBlock, lpSubBlock, lplpBuffer, puLen);
}

BOOL WINAPI VerQueryValueW(LPCVOID pBlock, LPCWSTR lpSubBlock, LPVOID* lplpBuffer, PUINT puLen) {
    using Fn = BOOL(WINAPI*)(LPCVOID, LPCWSTR, LPVOID*, PUINT);
    return reinterpret_cast<Fn>(controlsbs::ResolveVersionExport("VerQueryValueW"))(
        pBlock, lpSubBlock, lplpBuffer, puLen);
}

}  // extern "C"

BOOL APIENTRY DllMain(HINSTANCE instance, DWORD reason, LPVOID /*reserved*/) {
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
        const wchar_t* basename = (sep != nullptr) ? (sep + 1) : exe_path;
        if (_wcsicmp(basename, controlsbs::kTargetExeName) != 0) {
            // `Control.exe` launcher, `Control_DX11.exe` (Geo-11 route), or child helper:
            // remain inert and forward transparently.
            return TRUE;
        }

        if (sep != nullptr) {
            controlsbs::g_game_dir.assign(exe_path, static_cast<std::size_t>((sep + 1) - exe_path));
        }
        controlsbs::g_is_control_dx12.store(true, std::memory_order_release);
        DeleteFileW((controlsbs::g_game_dir + controlsbs::kLogFileName).c_str());
        controlsbs::Log("flat3d-control-threshold: attached to Control_DX12.exe "
                        "(MIT threshold core Copyright (c) 2026 Andrew Gaspar; GPL-3.0-only harness)");
    }
    return TRUE;
}
