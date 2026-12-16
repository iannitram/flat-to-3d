/**
 * @file proxy_dinput8.cpp
 * @brief Loader-lock-safe `Retail/dinput8.dll` proxy, `007FirstLight.exe` process filter,
 *        `flat3d-glacier.ini` configuration loader, and `Retail/flat3d-glacier.log` writer
 *        (`#291`, `#294`, `#295`, `#296`, `#298`, SPEC M31 & M40).
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Architectural Credits:
 * - `OrfeasZ/ZKntSDK` (GPL-3.0-or-later) & `OrfeasZ/ZHMModSDK` (GPL-3.0): `Retail/dinput8.dll`
 *   loader entry point for IO Interactive Glacier titles.
 * - `games/death-stranding-2/src/proxy_version.cpp` (Flat to 3D, GPL-3.0-only): lazy
 *   `InitOnceExecuteOnce` + `GetSystemDirectoryW` + `\dinput8.dll` export forwarding outside
 *   `DllMain` loader lock.
 */

#include <windows.h>
#include <unknwn.h>

#include <atomic>
#include <cstdarg>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cwchar>
#include <mutex>
#include <string>
#include <string_view>

#include "glaciersbs/detour.hpp"
#include "glaciersbs/runtime.hpp"

namespace glaciersbs {
namespace {

constexpr const wchar_t* kTargetExeName = L"007FirstLight.exe";
constexpr const wchar_t* kConfigFileName = L"flat3d-glacier.ini";
constexpr const wchar_t* kLogFileName = L"flat3d-glacier.log";

std::mutex g_log_mutex;
std::wstring g_retail_dir;
std::atomic<bool> g_is_007_process{false};
std::atomic<bool> g_stereo_active{false};
GlacierConfig g_config{};

INIT_ONCE g_real_dinput8_once = INIT_ONCE_STATIC_INIT;
HMODULE g_real_dinput8_dll = nullptr;

INIT_ONCE g_plugin_init_once = INIT_ONCE_STATIC_INIT;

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
    const std::wstring ini_path = g_retail_dir + kConfigFileName;
    FILE* f = _wfopen(ini_path.c_str(), L"rb");
    if (f == nullptr) {
        Log("config: %ls not found; using defaults (ipd_mm=64.0, checked_build=27297822, offline=1)",
            kConfigFileName);
        return;
    }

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
                g_config.ipd_mm = parsed;
            }
        } else if (key == "checked_build") {
            if (!val.empty()) {
                g_config.checked_build = val;
            }
        } else if (key == "offline") {
            if (val == "1" || val == "yes" || val == "true") {
                g_config.offline = true;
            } else if (val == "0" || val == "no" || val == "false") {
                g_config.offline = false;
            }
        } else if (key == "sbs_width") {
            const unsigned long parsed = std::strtoul(val.c_str(), nullptr, 10);
            if (parsed >= 1280UL && parsed <= 16384UL) {
                g_config.sbs_width = static_cast<std::uint32_t>(parsed);
            }
        } else if (key == "sbs_height") {
            const unsigned long parsed = std::strtoul(val.c_str(), nullptr, 10);
            if (parsed >= 720UL && parsed <= 8192UL) {
                g_config.sbs_height = static_cast<std::uint32_t>(parsed);
            }
        } else if (key == "gate_stage") {
            const unsigned long parsed = std::strtoul(val.c_str(), nullptr, 10);
            if (parsed <= 3UL) {
                g_config.gate_stage = static_cast<std::uint32_t>(parsed);
            }
        } else if (key == "smoke_shift_m") {
            const float parsed = std::strtof(val.c_str(), nullptr);
            if (parsed >= -2.0f && parsed <= 2.0f) {
                g_config.smoke_shift_m = parsed;
            }
        } else if (key == "eye_width") {
            const unsigned long parsed = std::strtoul(val.c_str(), nullptr, 10);
            if (parsed >= 640UL && parsed <= 8192UL) {
                g_config.eye_width = static_cast<std::uint32_t>(parsed);
            }
        } else if (key == "eye_height") {
            const unsigned long parsed = std::strtoul(val.c_str(), nullptr, 10);
            if (parsed >= 720UL && parsed <= 8192UL) {
                g_config.eye_height = static_cast<std::uint32_t>(parsed);
            }
        }
    }
    std::fclose(f);

    Log("config: loaded ipd_mm=%.2f (%.4f m) checked_build=%s offline=%d sbs=%ux%u eye=%ux%u "
        "gate_stage=%u smoke_shift_m=%.3f",
        g_config.ipd_mm,
        g_config.ipd_metres(),
        g_config.checked_build.c_str(),
        g_config.offline ? 1 : 0,
        g_config.sbs_width,
        g_config.sbs_height,
        g_config.eye_width,
        g_config.eye_height,
        g_config.gate_stage,
        g_config.smoke_shift_m);
}

BOOL CALLBACK LoadRealDinput8Callback(PINIT_ONCE /*once*/, PVOID /*param*/, PVOID* /*ctx*/) {
    wchar_t sys_dir[MAX_PATH]{};
    const UINT n = GetSystemDirectoryW(sys_dir, MAX_PATH);
    if (n == 0 || n + 14 >= MAX_PATH) {
        return FALSE;
    }
    std::wstring full_path(sys_dir, n);
    full_path += L"\\dinput8.dll";
    g_real_dinput8_dll = LoadLibraryW(full_path.c_str());
    return g_real_dinput8_dll != nullptr ? TRUE : FALSE;
}

HMODULE RealDinput8Module() noexcept {
    if (!InitOnceExecuteOnce(&g_real_dinput8_once, LoadRealDinput8Callback, nullptr, nullptr) ||
        g_real_dinput8_dll == nullptr) {
        std::abort();
    }
    return g_real_dinput8_dll;
}

BOOL CALLBACK InitializeGlacierPluginCallback(PINIT_ONCE /*once*/,
                                              PVOID /*param*/,
                                              PVOID* /*ctx*/) {
    LoadIniConfig();
    if (!detour::Initialize()) {
        Log("detour: failed to allocate executable trampoline slab; staying flat");
        return TRUE;
    }
    if (g_config.offline) {
        InstallWinsockOfflineGuard();
    }
    if (VerifyAndInstallGlacierHooks()) {
        InstallDxgiSbsHooks();
    } else {
        Log("ruling-52: Glacier hook verification refused activation; running 007FirstLight.exe flat");
    }
    return TRUE;
}

FARPROC ResolveDinput8Export(const char* symbol) noexcept {
    if (g_is_007_process.load(std::memory_order_acquire)) {
        InitOnceExecuteOnce(&g_plugin_init_once, InitializeGlacierPluginCallback, nullptr, nullptr);
    }
    FARPROC proc = GetProcAddress(RealDinput8Module(), symbol);
    if (proc == nullptr) {
        std::abort();
    }
    return proc;
}

}  // namespace

void Log(const char* fmt, ...) {
    if (!g_is_007_process.load(std::memory_order_acquire) || g_retail_dir.empty()) {
        return;
    }
    std::lock_guard<std::mutex> lock(g_log_mutex);
    const std::wstring path = g_retail_dir + kLogFileName;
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

const GlacierConfig& ActiveConfig() noexcept {
    return g_config;
}

bool IsStereo3DActive() noexcept {
    return g_stereo_active.load(std::memory_order_acquire);
}

void SetStereo3DActive(bool active) noexcept {
    g_stereo_active.store(active, std::memory_order_release);
}

}  // namespace glaciersbs

// ---------------------------------------------------------------------------
// 5 forwarded `dinput8.dll` exports matching `dinput8.def`
// ---------------------------------------------------------------------------

extern "C" {

HRESULT WINAPI DirectInput8Create(HINSTANCE hinst,
                                  DWORD dwVersion,
                                  REFIID riidltf,
                                  LPVOID* ppvOut,
                                  LPUNKNOWN punkOuter) {
    using Fn = HRESULT(WINAPI*)(HINSTANCE, DWORD, REFIID, LPVOID*, LPUNKNOWN);
    return reinterpret_cast<Fn>(glaciersbs::ResolveDinput8Export("DirectInput8Create"))(
        hinst, dwVersion, riidltf, ppvOut, punkOuter);
}

HRESULT WINAPI DllCanUnloadNow(void) {
    using Fn = HRESULT(WINAPI*)(void);
    return reinterpret_cast<Fn>(glaciersbs::ResolveDinput8Export("DllCanUnloadNow"))();
}

HRESULT WINAPI DllGetClassObject(REFCLSID rclsid, REFIID riid, LPVOID* ppv) {
    using Fn = HRESULT(WINAPI*)(REFCLSID, REFIID, LPVOID*);
    return reinterpret_cast<Fn>(glaciersbs::ResolveDinput8Export("DllGetClassObject"))(
        rclsid, riid, ppv);
}

HRESULT WINAPI DllRegisterServer(void) {
    using Fn = HRESULT(WINAPI*)(void);
    return reinterpret_cast<Fn>(glaciersbs::ResolveDinput8Export("DllRegisterServer"))();
}

HRESULT WINAPI DllUnregisterServer(void) {
    using Fn = HRESULT(WINAPI*)(void);
    return reinterpret_cast<Fn>(glaciersbs::ResolveDinput8Export("DllUnregisterServer"))();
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
        if (_wcsicmp(basename, glaciersbs::kTargetExeName) != 0) {
            return TRUE;
        }

        if (sep != nullptr) {
            glaciersbs::g_retail_dir.assign(exe_path,
                                            static_cast<std::size_t>((sep + 1) - exe_path));
        }
        glaciersbs::g_is_007_process.store(true, std::memory_order_release);
        DeleteFileW((glaciersbs::g_retail_dir + glaciersbs::kLogFileName).c_str());
        glaciersbs::Log(
            "flat3d-glacier: attached to 007FirstLight.exe (zero loader-lock LoadLibraryW; "
            "hooks arm on first dinput8 call)");
    } else if (reason == DLL_PROCESS_DETACH && reserved == nullptr) {
        glaciersbs::RestoreDummyVtableHooks();
        glaciersbs::detour::Shutdown();
    }
    return TRUE;
}
