// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) loader-lock-safe `version.dll` proxy,
// `DS2.exe` process filter, `flat3d-decima.ini` loader, and `flat3d-ds2.log` logger (#445, #448).
//
// Architectural credits:
// - `games/alan-wake-2/proxy/src/lib.rs` (Flat to 3D, GPL-3.0-only): lazy `GetSystemDirectoryW` +
//   `\version.dll` export resolution outside `DllMain` loader lock with exact x64 parameter lists.
// - `ahvonenj/ds2-arachnophobia-mod` (`third_party/ds2-decima/ds2_camera_hooks.cpp`, GPL-3.0):
//   `GetModuleFileNameW(nullptr)` `DS2.exe` guard so crash-reporter child processes in the game
//   folder never activate hooks or clobber log files.

#include <windows.h>

#include <algorithm>
#include <atomic>
#include <cstdarg>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cwchar>
#include <mutex>
#include <string>
#include <string_view>

#include "ds2sbs/live_control.hpp"
#include "ds2sbs/runtime.hpp"

namespace ds2sbs {
namespace {

constexpr const wchar_t* kTargetExeName = L"DS2.exe";
constexpr const wchar_t* kConfigFileName = L"flat3d-decima.ini";
constexpr const wchar_t* kLogFileName = L"flat3d-ds2.log";

std::mutex g_log_mutex;
std::wstring g_game_dir;
std::atomic<bool> g_is_ds2_process{false};
std::once_flag g_real_version_once;
HMODULE g_real_version_dll = nullptr;
std::once_flag g_hooks_once;
stereo::StereoCameraRig g_rig{};
bool g_static_load = false;
bool g_hooks_installed = false;

// While `DllMain` runs, `Log` only formats into this fixed buffer (no allocation, no file I/O);
// `FlushDeferredLog` writes it out on the first normal `version.dll` call.
std::atomic<bool> g_defer_log{false};
char g_deferred_log[32768];
std::size_t g_deferred_len = 0;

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

void LoadIniConfig() {
    const std::wstring ini_path = g_game_dir + kConfigFileName;
    FILE* f = _wfopen(ini_path.c_str(), L"rb");
    if (!f) {
        Log("config: %ls not found; using defaults (ipd_mm=64.0, convergence_m=3.0, stereo_mode=dual, ds2_aa_off=1)",
            kConfigFileName);
        return;
    }

    stereo::StereoParams params = g_rig.Params();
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
            if (parsed >= 40.0f && parsed <= 85.0f) {
                params.ipd_mm = parsed;
            }
        } else if (key == "convergence_m") {
            const float parsed = std::strtof(val.c_str(), nullptr);
            if (parsed >= 0.5f && parsed <= 25.0f) {
                params.convergence_m = parsed;
            }
        } else if (key == "stereo_mode") {
            // `dual` = two real views per frame (#446). `flat` (or `off`) leaves the game's single
            // view alone. An old `aer` value selects `dual`: alternate-eye rendering is retired
            // (ruling 78).
            if (val == "aer") {
                Log("config: stereo_mode=aer is retired (ruling 78: never alternate-eye); using dual");
                params.two_views = true;
            } else if (val == "dual") {
                params.two_views = true;
            } else if (val == "flat" || val == "off") {
                params.two_views = false;
            } else {
                Log("config: unknown stereo_mode=%s; running flat", val.c_str());
                params.two_views = false;
            }
        } else if (key == "ds2_aa_off") {
            params.aa_off = !(val == "0" || val == "false");
        } else if (key == "sbs_width") {
            const unsigned long parsed = std::strtoul(val.c_str(), nullptr, 10);
            if (parsed >= 1280UL && parsed <= 16384UL) params.sbs_width = static_cast<std::uint32_t>(parsed);
        } else if (key == "sbs_height") {
            const unsigned long parsed = std::strtoul(val.c_str(), nullptr, 10);
            if (parsed >= 720UL && parsed <= 8192UL) params.sbs_height = static_cast<std::uint32_t>(parsed);
        } else if (key == "eye_width") {
            const unsigned long parsed = std::strtoul(val.c_str(), nullptr, 10);
            if (parsed >= 640UL && parsed <= 8192UL) params.eye_width = static_cast<std::uint32_t>(parsed);
        } else if (key == "eye_height") {
            const unsigned long parsed = std::strtoul(val.c_str(), nullptr, 10);
            if (parsed >= 720UL && parsed <= 8192UL) params.eye_height = static_cast<std::uint32_t>(parsed);
        } else if (key == "motion_blur") {
            params.disable_motion_blur = (val == "0" || val == "false");
        } else if (key == "chromatic_aberration") {
            params.disable_chromatic_aberration = (val == "0" || val == "false");
        } else if (key == "vsync") {
            params.disable_vsync = (val == "0" || val == "false");
        } else if (key == "render_scale") {
            char* end_ptr = nullptr;
            const float parsed = std::strtof(val.c_str(), &end_ptr);
            if (end_ptr != val.c_str() && parsed > 0.0f) {
                params.render_scale = std::clamp(parsed, 0.50f, 1.00f);
            }
        }
    }
    std::fclose(f);
    if (params.two_views && !params.aa_off) {
        Log("config: ds2_aa_off=0 overridden; anti-aliasing and dynamic resolution are forced off "
            "while two views are on (no per-eye temporal history yet)");
        params.aa_off = true;
    }
    g_rig.SetParams(params);
    Log("config: loaded ipd_mm=%.2f convergence_m=%.2f stereo_mode=%s ds2_aa_off=%d "
        "render_scale=%.2f sbs=%ux%u eye=%ux%u",
        params.ipd_mm,
        params.convergence_m,
        params.two_views ? "dual" : "flat",
        params.aa_off ? 1 : 0,
        params.render_scale,
        params.sbs_width,
        params.sbs_height,
        params.eye_width,
        params.eye_height);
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
    // Perform lazy one-time stereo hook initialization outside DllMain's loader lock on the first
    // post-attach version.dll call inside `DS2.exe`.
    if (g_is_ds2_process.load(std::memory_order_acquire)) {
        std::call_once(g_hooks_once, []() {
            FlushDeferredLog();
            LoadIniConfig();
            live::InitFromEnvironment(g_rig.Params().ipd_mm);
            MarkTwoViewConfigReady();
            LogTwoViewInstall();
            if (!g_static_load) {
                Log("flat3d-ds2-proxy: loaded late (dynamic LoadLibrary), so nothing was installed; "
                    "forwarding only, the game runs flat");
            } else if (g_hooks_installed) {
                InstallDxgiSbsHooks();
            } else {
                Log("ruling-52: camera pattern gate did not match uniquely; running unmodified flat");
            }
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
    if (!g_is_ds2_process.load(std::memory_order_acquire) || g_game_dir.empty()) {
        return;
    }
    if (g_defer_log.load(std::memory_order_acquire)) {
        // DllMain: only this thread runs; format into the fixed buffer.
        if (g_deferred_len + 2 < sizeof(g_deferred_log)) {
            va_list args;
            va_start(args, fmt);
            const int n = std::vsnprintf(g_deferred_log + g_deferred_len,
                                         sizeof(g_deferred_log) - g_deferred_len - 1, fmt, args);
            va_end(args);
            if (n > 0) {
                g_deferred_len += std::min<std::size_t>(static_cast<std::size_t>(n),
                                                        sizeof(g_deferred_log) - g_deferred_len - 2);
                g_deferred_log[g_deferred_len++] = '\n';
                g_deferred_log[g_deferred_len] = '\0';
            }
        }
        return;
    }
    std::lock_guard<std::mutex> lock(g_log_mutex);
    const std::wstring path = g_game_dir + kLogFileName;
    FILE* f = _wfopen(path.c_str(), L"ab");
    if (!f) return;

    // Lines buffered in DllMain come first, whichever thread logs first after it.
    if (g_deferred_len != 0) {
        const char* line = g_deferred_log;
        while (*line != '\0') {
            const char* end = std::strchr(line, '\n');
            const std::size_t len =
                end != nullptr ? static_cast<std::size_t>(end - line) : std::strlen(line);
            std::fprintf(f, "[process start] %.*s\n", static_cast<int>(len), line);
            if (end == nullptr) break;
            line = end + 1;
        }
        g_deferred_len = 0;
        g_deferred_log[0] = '\0';
    }

    SYSTEMTIME st{};
    GetLocalTime(&st);
    std::fprintf(f, "[%02u:%02u:%02u.%03u] [pid:%lu] ",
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

void FlushDeferredLog() {
    // DllMain is over: from now on `Log` writes the file, starting with the buffered lines.
    g_defer_log.store(false, std::memory_order_release);
    Log("flat3d-ds2-proxy: first version.dll call; process-start lines are above");
}

stereo::StereoCameraRig& GlobalRig() noexcept {
    return g_rig;
}

}  // namespace ds2sbs

// ---------------------------------------------------------------------------
// 17 forwarded `version.dll` exports matching `version.def` (`@1`..`@17`)
// ---------------------------------------------------------------------------

extern "C" {

BOOL WINAPI GetFileVersionInfoA(LPCSTR lptstrFilename, DWORD dwHandle, DWORD dwLen, LPVOID lpData) {
    using Fn = BOOL(WINAPI*)(LPCSTR, DWORD, DWORD, LPVOID);
    return reinterpret_cast<Fn>(ds2sbs::ResolveVersionExport("GetFileVersionInfoA"))(
        lptstrFilename, dwHandle, dwLen, lpData);
}

BOOL WINAPI GetFileVersionInfoByHandle(DWORD dwFlags, HANDLE hFile, LPVOID* lplpData, PDWORD pdwLen) {
    using Fn = BOOL(WINAPI*)(DWORD, HANDLE, LPVOID*, PDWORD);
    return reinterpret_cast<Fn>(ds2sbs::ResolveVersionExport("GetFileVersionInfoByHandle"))(
        dwFlags, hFile, lplpData, pdwLen);
}

BOOL WINAPI GetFileVersionInfoExA(DWORD dwFlags, LPCSTR lpwstrFilename, DWORD dwHandle, DWORD dwLen,
                                  LPVOID lpData) {
    using Fn = BOOL(WINAPI*)(DWORD, LPCSTR, DWORD, DWORD, LPVOID);
    return reinterpret_cast<Fn>(ds2sbs::ResolveVersionExport("GetFileVersionInfoExA"))(
        dwFlags, lpwstrFilename, dwHandle, dwLen, lpData);
}

BOOL WINAPI GetFileVersionInfoExW(DWORD dwFlags, LPCWSTR lpwstrFilename, DWORD dwHandle, DWORD dwLen,
                                  LPVOID lpData) {
    using Fn = BOOL(WINAPI*)(DWORD, LPCWSTR, DWORD, DWORD, LPVOID);
    return reinterpret_cast<Fn>(ds2sbs::ResolveVersionExport("GetFileVersionInfoExW"))(
        dwFlags, lpwstrFilename, dwHandle, dwLen, lpData);
}

DWORD WINAPI GetFileVersionInfoSizeA(LPCSTR lptstrFilename, LPDWORD lpdwHandle) {
    using Fn = DWORD(WINAPI*)(LPCSTR, LPDWORD);
    return reinterpret_cast<Fn>(ds2sbs::ResolveVersionExport("GetFileVersionInfoSizeA"))(
        lptstrFilename, lpdwHandle);
}

DWORD WINAPI GetFileVersionInfoSizeExA(DWORD dwFlags, LPCSTR lpwstrFilename, LPDWORD lpdwHandle) {
    using Fn = DWORD(WINAPI*)(DWORD, LPCSTR, LPDWORD);
    return reinterpret_cast<Fn>(ds2sbs::ResolveVersionExport("GetFileVersionInfoSizeExA"))(
        dwFlags, lpwstrFilename, lpdwHandle);
}

DWORD WINAPI GetFileVersionInfoSizeExW(DWORD dwFlags, LPCWSTR lpwstrFilename, LPDWORD lpdwHandle) {
    using Fn = DWORD(WINAPI*)(DWORD, LPCWSTR, LPDWORD);
    return reinterpret_cast<Fn>(ds2sbs::ResolveVersionExport("GetFileVersionInfoSizeExW"))(
        dwFlags, lpwstrFilename, lpdwHandle);
}

DWORD WINAPI GetFileVersionInfoSizeW(LPCWSTR lptstrFilename, LPDWORD lpdwHandle) {
    using Fn = DWORD(WINAPI*)(LPCWSTR, LPDWORD);
    return reinterpret_cast<Fn>(ds2sbs::ResolveVersionExport("GetFileVersionInfoSizeW"))(
        lptstrFilename, lpdwHandle);
}

BOOL WINAPI GetFileVersionInfoW(LPCWSTR lptstrFilename, DWORD dwHandle, DWORD dwLen, LPVOID lpData) {
    using Fn = BOOL(WINAPI*)(LPCWSTR, DWORD, DWORD, LPVOID);
    return reinterpret_cast<Fn>(ds2sbs::ResolveVersionExport("GetFileVersionInfoW"))(
        lptstrFilename, dwHandle, dwLen, lpData);
}

DWORD WINAPI VerFindFileA(DWORD uFlags, LPCSTR szFileName, LPCSTR szWinDir, LPCSTR szAppDir,
                          LPSTR szCurDir, PUINT lpuCurDirLen, LPSTR szDestDir, PUINT lpuDestDirLen) {
    using Fn = DWORD(WINAPI*)(DWORD, LPCSTR, LPCSTR, LPCSTR, LPSTR, PUINT, LPSTR, PUINT);
    return reinterpret_cast<Fn>(ds2sbs::ResolveVersionExport("VerFindFileA"))(
        uFlags, szFileName, szWinDir, szAppDir, szCurDir, lpuCurDirLen, szDestDir, lpuDestDirLen);
}

DWORD WINAPI VerFindFileW(DWORD uFlags, LPCWSTR szFileName, LPCWSTR szWinDir, LPCWSTR szAppDir,
                          LPWSTR szCurDir, PUINT lpuCurDirLen, LPWSTR szDestDir,
                          PUINT lpuDestDirLen) {
    using Fn = DWORD(WINAPI*)(DWORD, LPCWSTR, LPCWSTR, LPCWSTR, LPWSTR, PUINT, LPWSTR, PUINT);
    return reinterpret_cast<Fn>(ds2sbs::ResolveVersionExport("VerFindFileW"))(
        uFlags, szFileName, szWinDir, szAppDir, szCurDir, lpuCurDirLen, szDestDir, lpuDestDirLen);
}

DWORD WINAPI VerInstallFileA(DWORD uFlags, LPCSTR szSrcFileName, LPCSTR szDestFileName,
                             LPCSTR szSrcDir, LPCSTR szDestDir, LPCSTR szCurDir, LPSTR szTmpFile,
                             PUINT lpuTmpFileLen) {
    using Fn = DWORD(WINAPI*)(DWORD, LPCSTR, LPCSTR, LPCSTR, LPCSTR, LPCSTR, LPSTR, PUINT);
    return reinterpret_cast<Fn>(ds2sbs::ResolveVersionExport("VerInstallFileA"))(
        uFlags, szSrcFileName, szDestFileName, szSrcDir, szDestDir, szCurDir, szTmpFile,
        lpuTmpFileLen);
}

DWORD WINAPI VerInstallFileW(DWORD uFlags, LPCWSTR szSrcFileName, LPCWSTR szDestFileName,
                             LPCWSTR szSrcDir, LPCWSTR szDestDir, LPCWSTR szCurDir, LPWSTR szTmpFile,
                             PUINT lpuTmpFileLen) {
    using Fn = DWORD(WINAPI*)(DWORD, LPCWSTR, LPCWSTR, LPCWSTR, LPCWSTR, LPCWSTR, LPWSTR, PUINT);
    return reinterpret_cast<Fn>(ds2sbs::ResolveVersionExport("VerInstallFileW"))(
        uFlags, szSrcFileName, szDestFileName, szSrcDir, szDestDir, szCurDir, szTmpFile,
        lpuTmpFileLen);
}

DWORD WINAPI VerLanguageNameA(DWORD wLang, LPSTR szLang, DWORD cchLang) {
    using Fn = DWORD(WINAPI*)(DWORD, LPSTR, DWORD);
    return reinterpret_cast<Fn>(ds2sbs::ResolveVersionExport("VerLanguageNameA"))(
        wLang, szLang, cchLang);
}

DWORD WINAPI VerLanguageNameW(DWORD wLang, LPWSTR szLang, DWORD cchLang) {
    using Fn = DWORD(WINAPI*)(DWORD, LPWSTR, DWORD);
    return reinterpret_cast<Fn>(ds2sbs::ResolveVersionExport("VerLanguageNameW"))(
        wLang, szLang, cchLang);
}

BOOL WINAPI VerQueryValueA(LPCVOID pBlock, LPCSTR lpSubBlock, LPVOID* lplpBuffer, PUINT puLen) {
    using Fn = BOOL(WINAPI*)(LPCVOID, LPCSTR, LPVOID*, PUINT);
    return reinterpret_cast<Fn>(ds2sbs::ResolveVersionExport("VerQueryValueA"))(
        pBlock, lpSubBlock, lplpBuffer, puLen);
}

BOOL WINAPI VerQueryValueW(LPCVOID pBlock, LPCWSTR lpSubBlock, LPVOID* lplpBuffer, PUINT puLen) {
    using Fn = BOOL(WINAPI*)(LPCVOID, LPCWSTR, LPVOID*, PUINT);
    return reinterpret_cast<Fn>(ds2sbs::ResolveVersionExport("VerQueryValueW"))(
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
        if (_wcsicmp(basename, ds2sbs::kTargetExeName) != 0) {
            // Child helper executable (such as the crash reporter): leave untouched and silent.
            return TRUE;
        }

        if (sep != nullptr) {
            ds2sbs::g_game_dir.assign(exe_path, static_cast<std::size_t>((sep + 1) - exe_path));
        }
        DeleteFileW((ds2sbs::g_game_dir + ds2sbs::kLogFileName).c_str());
        ds2sbs::g_defer_log.store(true, std::memory_order_release);
        ds2sbs::g_is_ds2_process.store(true, std::memory_order_release);

        // `DS2.exe` imports `version.dll` statically. A non-null `reserved` means a static load:
        // the loader attaches us while it resolves the exe's imports, before the exe's entry point
        // runs and before any game thread exists, so every code write happens now, with nothing
        // else executing. A dynamic (late) load installs nothing.
        ds2sbs::g_static_load = reserved != nullptr;
        if (ds2sbs::g_static_load) {
            ds2sbs::Log("flat3d-ds2-proxy: attached to DS2.exe (static load); installing at process "
                        "start");
            ds2sbs::g_hooks_installed = ds2sbs::InstallDecimaCameraHooks();
        } else {
            ds2sbs::Log("flat3d-ds2-proxy: attached to DS2.exe (dynamic load); installing nothing");
        }
        // Leaving DllMain: later lines (from any thread) write the file and flush the buffer first.
        ds2sbs::g_defer_log.store(false, std::memory_order_release);
    }
    return TRUE;
}
