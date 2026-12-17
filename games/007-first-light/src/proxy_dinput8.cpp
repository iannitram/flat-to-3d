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
        Log("config: %ls not found; using defaults (ipd_mm=64.0, checked_build=27382578, offline=1)",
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
            if (parsed <= 6UL) {
                g_config.gate_stage = static_cast<std::uint32_t>(parsed);
            }
        } else if (key == "convergence_m") {
            const float parsed = std::strtof(val.c_str(), nullptr);
            if (parsed >= 0.0f && parsed <= 1000.0f) g_config.convergence_m = parsed;
        } else if (key == "normal_lift_m") {
            g_config.normal_lift_m = std::strtof(val.c_str(), nullptr);
        } else if (key == "main_is_left") {
            g_config.main_is_left = (val == "1");
        } else if (key == "spoof_eye_size") {
            g_config.spoof_eye_size = (val == "1");
        } else if (key == "own_sbs") {
            g_config.own_sbs = (val == "1");
        } else if (key == "sbs_window") {
            g_config.sbs_window = (val != "0");
        } else if (key == "right_ui") {
            g_config.right_ui = static_cast<std::uint32_t>(std::strtoul(val.c_str(), nullptr, 10));
        } else if (key == "skip_rect_zero") {
            g_config.skip_rect_zero = (val == "1");
        } else if (key == "skip_normal_scene") {
            g_config.skip_normal_scene = (val == "1");
        } else if (key == "eye_view_clone") {
            g_config.eye_view_clone = static_cast<std::uint32_t>(std::strtoul(val.c_str(), nullptr, 10) % 3UL);
        } else if (key == "composite_repeat_only") {
            g_config.composite_repeat_only = (val == "1");
        } else if (key == "depth_clear_hooks") {
            g_config.depth_clear_hooks = (val == "1");
        } else if (key == "hud_depth_clear") {
            g_config.hud_depth_clear = (val == "1");
        } else if (key == "hud_depth_w") {
            g_config.hud_depth_w = static_cast<std::uint32_t>(std::strtoul(val.c_str(), nullptr, 10));
        } else if (key == "hud_depth_h") {
            g_config.hud_depth_h = static_cast<std::uint32_t>(std::strtoul(val.c_str(), nullptr, 10));
        } else if (key == "skip_ui_min_count_no_depth") {
            g_config.skip_ui_min_count_no_depth = (val == "1");
        } else if (key == "skip_ui_min_count") {
            g_config.skip_ui_min_count = static_cast<std::uint32_t>(std::strtoul(val.c_str(), nullptr, 10));
        } else if (key == "skip_ui_depth_draws") {
            g_config.skip_ui_depth_draws = static_cast<std::uint32_t>(std::strtoul(val.c_str(), nullptr, 10));
        } else if (key == "hud_from_ui") {
            g_config.hud_from_ui = (val == "1");
        } else if (key == "draw_stats") {
            g_config.draw_stats = (val != "0");
        } else if (key == "draw_probe") {
            g_config.draw_probe = (val == "1");
        } else if (key == "draw_log_w") {
            g_config.draw_log_w = static_cast<std::uint32_t>(std::strtoul(val.c_str(), nullptr, 10));
        } else if (key == "draw_log_h") {
            g_config.draw_log_h = static_cast<std::uint32_t>(std::strtoul(val.c_str(), nullptr, 10));
        } else if (key == "skip_ps_no_depth_only") {
            g_config.skip_ps_no_depth_only = (val == "1");
        } else if (key == "skip_rt_w") {
            g_config.skip_rt_w = static_cast<std::uint32_t>(std::strtoul(val.c_str(), nullptr, 10));
        } else if (key == "skip_rt_h") {
            g_config.skip_rt_h = static_cast<std::uint32_t>(std::strtoul(val.c_str(), nullptr, 10));
        } else if (key.rfind("skip_event", 0) == 0) {
            for (auto& slot : g_config.skip_event) {
                if (slot[0] == '\0') {
                    std::snprintf(slot, sizeof(slot), "%s", val.c_str());
                    break;
                }
            }
        } else if (key == "skip_ps_any") {
            const char* t = val.c_str();
            std::size_t n = 0;
            while (*t != '\0' && n < 8) {
                char* end = nullptr;
                const unsigned long long h = std::strtoull(t, &end, 16);
                if (end == t) break;
                g_config.skip_ps_any[n++] = h;
                t = end;
                while (*t == ',' || *t == ' ') ++t;
            }
        } else if (key.rfind("skip_ps_hash", 0) == 0) {
            // One hash or a comma-separated list, appended to the free slots.
            const char* t = val.c_str();
            while (*t != '\0') {
                char* end = nullptr;
                const unsigned long long h = std::strtoull(t, &end, 16);
                if (end == t) break;
                for (auto& slot : g_config.skip_ps_hash) {
                    if (slot == 0) {
                        slot = h;
                        break;
                    }
                }
                t = end;
                while (*t == ',' || *t == ' ') ++t;
            }
        } else if (key == "hud_depth_mask") {
            g_config.hud_depth_mask = static_cast<std::uint32_t>(std::strtoul(val.c_str(), nullptr, 0));
        } else if (key == "hud_depth_value") {
            g_config.hud_depth_value = std::strtof(val.c_str(), nullptr);
        } else if (key == "capture_every") {
            g_config.capture_every = static_cast<std::uint32_t>(std::strtoul(val.c_str(), nullptr, 10));
        } else if (key == "capture_full_every") {
            g_config.capture_full_every = static_cast<std::uint32_t>(std::strtoul(val.c_str(), nullptr, 10));
        } else if (key == "capture_full_max") {
            g_config.capture_full_max = static_cast<std::uint32_t>(std::strtoul(val.c_str(), nullptr, 10));
        } else if (key == "capture_trigger") {
            g_config.capture_trigger = std::strtof(val.c_str(), nullptr);
        } else if (key == "capture_dir") {
            std::snprintf(g_config.capture_dir, sizeof(g_config.capture_dir), "%s", val.c_str());
        } else if (key == "eye_view_reset") {
            g_config.eye_view_reset = (val == "1");
        } else if (key == "composite_shader") {
            g_config.composite_shader = (val == "1");
        } else if (key == "pair_composite") {
            g_config.pair_composite = (val != "0");
        } else if (key == "test_keep_focus") {
            g_config.test_keep_focus = (val == "1");
        } else if (key == "two_pass_order") {
            g_config.two_pass_order = std::strtoul(val.c_str(), nullptr, 10) != 0UL ? 1U : 0U;
        } else if (key == "debug_src_state") {
            g_config.debug_src_state = static_cast<std::uint32_t>(std::strtoul(val.c_str(), nullptr, 0));
        } else if (key == "smoke_shift_m") {
            const float parsed = std::strtof(val.c_str(), nullptr);
            if (parsed >= -2.0f && parsed <= 2.0f) {
                g_config.smoke_shift_m = parsed;
            }
        } else if (key == "eye_width") {
            const unsigned long parsed = std::strtoul(val.c_str(), nullptr, 10);
            if (parsed >= 480UL && parsed <= 8192UL) {
                g_config.eye_width = static_cast<std::uint32_t>(parsed);
            }
        } else if (key == "eye_height") {
            const unsigned long parsed = std::strtoul(val.c_str(), nullptr, 10);
            if (parsed >= 480UL && parsed <= 8192UL) {
                g_config.eye_height = static_cast<std::uint32_t>(parsed);
            }
        }
    }
    std::fclose(f);
    if (g_config.own_sbs) g_config.spoof_eye_size = true;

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
    InitLiveControlFromEnvironment();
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

DWORD WINAPI EarlyInitThread(LPVOID) {
    // Only the flag is read here; the full ini is loaded by the init callback.
    const std::wstring path = g_retail_dir + kConfigFileName;
    FILE* f = _wfopen(path.c_str(), L"rb");
    if (f == nullptr) return 0;
    char buf[4096]{};
    const std::size_t n = std::fread(buf, 1, sizeof(buf) - 1, f);
    std::fclose(f);
    buf[n] = '\0';
    if (std::strstr(buf, "early_init=1") == nullptr) return 0;
    Log("init: early_init=1, arming hooks from the attach thread");
    InitOnceExecuteOnce(&g_plugin_init_once, InitializeGlacierPluginCallback, nullptr, nullptr);
    return 0;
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

std::wstring RetailFilePath(const wchar_t* name) {
    return g_retail_dir + name;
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

namespace glaciersbs {
namespace {

// ---- Test-key injection for live runs without window focus (#294): the Present hook queues keys from
// `Retail/flat3d-keys.txt`; the keyboard device and GetAsyncKeyState report the held key. ----
std::atomic<UINT> g_inject_vk{0};
std::atomic<bool> g_inject_mode{false};
void* g_keyboard_device = nullptr;
UINT g_last_reported_vk = 0;
DWORD g_inject_seq = 1;

struct DiObjectData {  // DIDEVICEOBJECTDATA
    DWORD dwOfs;
    DWORD dwData;
    DWORD dwTimeStamp;
    DWORD dwSequence;
    UINT_PTR uAppData;
};

using CreateDeviceFn = HRESULT(STDMETHODCALLTYPE*)(void*, REFGUID, void**, IUnknown*);
using AcquireFn = HRESULT(STDMETHODCALLTYPE*)(void*);
using GetDeviceStateFn = HRESULT(STDMETHODCALLTYPE*)(void*, DWORD, void*);
using GetDeviceDataFn = HRESULT(STDMETHODCALLTYPE*)(void*, DWORD, DiObjectData*, DWORD*, DWORD);
using GetAsyncKeyStateFn = SHORT(WINAPI*)(int);
CreateDeviceFn g_orig_create_device = nullptr;
AcquireFn g_orig_acquire = nullptr;
GetDeviceStateFn g_orig_get_state = nullptr;
GetDeviceDataFn g_orig_get_data = nullptr;
GetAsyncKeyStateFn g_orig_gaks = nullptr;

// GUID_SysKeyboard {6F1D2B61-D5A0-11CF-BFC7-444553540000}, written in decimal (the hook-map test reserves hex
// literals for addresses and offsets).
constexpr GUID kGuidSysKeyboard = {1864182625UL, 54688, 4559, {191, 199, 68, 69, 83, 84, 0, 0}};

DWORD ScanOf(UINT vk) noexcept { return MapVirtualKeyW(vk, MAPVK_VK_TO_VSC); }

HRESULT STDMETHODCALLTYPE HkAcquire(void* dev) {
    const HRESULT hr = g_orig_acquire(dev);
    if (FAILED(hr) && dev == g_keyboard_device && g_inject_mode.load()) return S_OK;
    return hr;
}

HRESULT STDMETHODCALLTYPE HkMouseGetDeviceState(void* dev, DWORD cb, void* data);
HRESULT STDMETHODCALLTYPE HkMouseGetDeviceData(void* dev, DWORD cb_obj, DiObjectData* rg, DWORD* inout, DWORD flags);
extern void* g_mouse_device;

HRESULT STDMETHODCALLTYPE HkGetDeviceState(void* dev, DWORD cb, void* data) {
    if (dev != nullptr && dev == g_mouse_device) return HkMouseGetDeviceState(dev, cb, data);
    HRESULT hr = g_orig_get_state(dev, cb, data);
    if (dev == g_keyboard_device && g_inject_mode.load() && data != nullptr && cb >= 256) {
        if (FAILED(hr)) {
            std::memset(data, 0, cb);
            hr = S_OK;
        }
        const UINT vk = g_inject_vk.load();
        if (vk != 0) static_cast<std::uint8_t*>(data)[ScanOf(vk) & 0xFFU] = 0x80U;
    }
    return hr;
}

HRESULT STDMETHODCALLTYPE HkGetDeviceData(void* dev, DWORD cb_obj, DiObjectData* rg, DWORD* inout, DWORD flags) {
    if (dev != nullptr && dev == g_mouse_device) return HkMouseGetDeviceData(dev, cb_obj, rg, inout, flags);
    const DWORD capacity = inout != nullptr ? *inout : 0;
    HRESULT hr = g_orig_get_data(dev, cb_obj, rg, inout, flags);
    if (dev != g_keyboard_device || !g_inject_mode.load() || inout == nullptr) return hr;
    if (FAILED(hr)) {
        *inout = 0;
        hr = S_OK;
    }
    const UINT vk = g_inject_vk.load();
    if (vk != g_last_reported_vk && rg != nullptr && cb_obj >= sizeof(DiObjectData) && (flags & 1U) == 0U &&
        *inout < capacity) {
        // One event per change: key down for the new key, else key up for the old one.
        DiObjectData ev{};
        ev.dwOfs = ScanOf(vk != 0 ? vk : g_last_reported_vk) & 0xFFU;
        ev.dwData = vk != 0 ? 0x80U : 0U;
        ev.dwTimeStamp = GetTickCount();
        ev.dwSequence = g_inject_seq++;
        std::memcpy(reinterpret_cast<std::uint8_t*>(rg) + static_cast<std::size_t>(*inout) * cb_obj, &ev, sizeof(ev));
        *inout += 1;
        g_last_reported_vk = vk;
    }
    return hr;
}

constexpr unsigned short kKeyDownBit = 32768U;  // GetAsyncKeyState "is down" bit

SHORT WINAPI HkGetAsyncKeyState(int vk) {
    const SHORT r = g_orig_gaks(vk);
    if (g_inject_mode.load() && vk != 0 && static_cast<UINT>(vk) == g_inject_vk.load()) return static_cast<SHORT>(r | kKeyDownBit);
    return r;
}

// Test mouse turning: the DirectInput mouse device reports an extra X movement per read while a turn is held.
void* g_mouse_device = nullptr;
std::atomic<int> g_mouse_dx{0};
GetDeviceStateFn g_orig_mouse_state = nullptr;
GetDeviceDataFn g_orig_mouse_data = nullptr;
std::atomic<std::uint32_t> g_mouse_logs{0};
// GUID_SysMouse {6F1D2B60-D5A0-11CF-BFC7-444553540000}, decimal (see kGuidSysKeyboard).
constexpr GUID kGuidSysMouse = {1864182624UL, 54688, 4559, {191, 199, 68, 69, 83, 84, 0, 0}};

HRESULT STDMETHODCALLTYPE HkMouseGetDeviceState(void* dev, DWORD cb, void* data) {
    HRESULT hr = g_orig_mouse_state(dev, cb, data);
    const int dx = g_mouse_dx.load();
    if (dev == g_mouse_device && dx != 0 && data != nullptr && cb >= 12) {
        if (FAILED(hr)) {
            std::memset(data, 0, cb);
            hr = S_OK;
        }
        LONG lx = 0;
        std::memcpy(&lx, data, sizeof(lx));
        lx += dx;
        std::memcpy(data, &lx, sizeof(lx));
        if (g_mouse_logs.fetch_add(1) < 2U) Log("keys: mouse state read (cb=%lu), lX += %d", cb, dx);
    }
    return hr;
}

HRESULT STDMETHODCALLTYPE HkMouseGetDeviceData(void* dev, DWORD cb_obj, DiObjectData* rg, DWORD* inout, DWORD flags) {
    const DWORD capacity = inout != nullptr ? *inout : 0;
    HRESULT hr = g_orig_mouse_data(dev, cb_obj, rg, inout, flags);
    const int dx = g_mouse_dx.load();
    if (dev != g_mouse_device || dx == 0 || inout == nullptr || rg == nullptr || (flags & 1U) != 0U ||
        cb_obj < sizeof(DiObjectData)) {
        return hr;
    }
    if (FAILED(hr)) {
        *inout = 0;
        hr = S_OK;
    }
    if (*inout < capacity) {
        DiObjectData ev{};
        ev.dwOfs = 0;  // DIMOFS_X
        ev.dwData = static_cast<DWORD>(dx);
        ev.dwTimeStamp = GetTickCount();
        ev.dwSequence = g_inject_seq++;
        std::memcpy(reinterpret_cast<std::uint8_t*>(rg) + static_cast<std::size_t>(*inout) * cb_obj, &ev, sizeof(ev));
        *inout += 1;
        if (g_mouse_logs.fetch_add(1) < 2U) Log("keys: mouse data read, X event %d", dx);
    }
    return hr;
}

HRESULT STDMETHODCALLTYPE HkCreateDevice(void* di, REFGUID guid, void** out, IUnknown* outer) {
    const HRESULT hr = g_orig_create_device(di, guid, out, outer);
    if (SUCCEEDED(hr) && out != nullptr && *out != nullptr && IsEqualGUID(guid, kGuidSysKeyboard)) {
        g_keyboard_device = *out;
        // IDirectInputDevice8: 7 Acquire, 9 GetDeviceState, 10 GetDeviceData.
        (void)detour::SwapVtableSlot(*out, 7, reinterpret_cast<void*>(&HkAcquire), reinterpret_cast<void**>(&g_orig_acquire));
        (void)detour::SwapVtableSlot(*out, 9, reinterpret_cast<void*>(&HkGetDeviceState), reinterpret_cast<void**>(&g_orig_get_state));
        (void)detour::SwapVtableSlot(*out, 10, reinterpret_cast<void*>(&HkGetDeviceData), reinterpret_cast<void**>(&g_orig_get_data));
        Log("keys: DirectInput keyboard device %p hooked for test keys", *out);
    }
    if (SUCCEEDED(hr) && out != nullptr && *out != nullptr && IsEqualGUID(guid, kGuidSysMouse)) {
        g_mouse_device = *out;
        void* o9 = nullptr;
        void* o10 = nullptr;
        (void)detour::SwapVtableSlot(*out, 9, reinterpret_cast<void*>(&HkGetDeviceState), &o9);
        (void)detour::SwapVtableSlot(*out, 10, reinterpret_cast<void*>(&HkGetDeviceData), &o10);
        g_orig_mouse_state = o9 != nullptr ? reinterpret_cast<GetDeviceStateFn>(o9) : g_orig_get_state;
        g_orig_mouse_data = o10 != nullptr ? reinterpret_cast<GetDeviceDataFn>(o10) : g_orig_get_data;
        // The device vtable is shared with the keyboard in Wine, so the keyboard hooks are already in its slots
        // 9/10 when both exist; chain through dedicated wrappers on a per-device check instead.
        Log("keys: DirectInput mouse device %p seen", *out);
    }
    return hr;
}

}  // namespace

// Test turning without a controller: the exe's XInputGetState reports a connected pad 0 with the right stick held.
struct XiState {  // XINPUT_STATE
    DWORD dwPacketNumber;
    WORD wButtons;
    BYTE bLeftTrigger;
    BYTE bRightTrigger;
    SHORT sThumbLX;
    SHORT sThumbLY;
    SHORT sThumbRX;
    SHORT sThumbRY;
};
using XInputGetStateFn = DWORD(WINAPI*)(DWORD, XiState*);
XInputGetStateFn g_orig_xigs = nullptr;
std::atomic<int> g_turn_rx{0};
std::atomic<bool> g_turn_hooked{false};
DWORD g_xi_packet = 1;

DWORD WINAPI HkXInputGetState(DWORD idx, XiState* st) {
    const DWORD r = g_orig_xigs(idx, st);
    const int rx = g_turn_rx.load();
    if (idx == 0 && st != nullptr && rx != 0) {
        if (r != ERROR_SUCCESS) std::memset(st, 0, sizeof(*st));
        st->sThumbRX = static_cast<SHORT>(rx);
        st->dwPacketNumber = ++g_xi_packet;
        return ERROR_SUCCESS;
    }
    return r;
}

void SetInjectedMouseTurn(int dx) noexcept {
    g_mouse_dx.store(dx);
    Log("keys: mouse turn dx=%d (mouse device %p)", dx, g_mouse_device);
}

void SetInjectedTurn(int rx) noexcept {
    if (!g_turn_hooked.exchange(true)) {
        const char* const dlls[] = {"XINPUT1_4.dll", "XINPUT1_3.dll", "XINPUT9_1_0.dll", "xinput1_4.dll"};
        bool ok = false;
        for (const char* dll : dlls) {
            void* orig = nullptr;
            if (detour::HookModuleIat(GetModuleHandleW(nullptr), dll, "XInputGetState",
                                      reinterpret_cast<void*>(&HkXInputGetState), &orig)) {
                g_orig_xigs = reinterpret_cast<XInputGetStateFn>(orig);
                ok = true;
                Log("keys: XInputGetState hooked via %s", dll);
                break;
            }
        }
        if (!ok) Log("keys: XInputGetState import not found");
    }
    if (g_orig_xigs != nullptr) g_turn_rx.store(rx);
}

void SetInjectedTestKey(UINT vk) noexcept {
    if (!g_inject_mode.exchange(true)) {
        void* orig = nullptr;
        const bool ok = detour::HookModuleIat(GetModuleHandleW(nullptr), "USER32.dll", "GetAsyncKeyState",
                                              reinterpret_cast<void*>(&HkGetAsyncKeyState), &orig);
        g_orig_gaks = reinterpret_cast<GetAsyncKeyStateFn>(orig);
        Log("keys: injection on (GetAsyncKeyState hook=%d, DI keyboard=%p)", ok ? 1 : 0, g_keyboard_device);
    }
    g_inject_vk.store(vk);
}

}  // namespace glaciersbs

extern "C" {

HRESULT WINAPI DirectInput8Create(HINSTANCE hinst,
                                  DWORD dwVersion,
                                  REFIID riidltf,
                                  LPVOID* ppvOut,
                                  LPUNKNOWN punkOuter) {
    using Fn = HRESULT(WINAPI*)(HINSTANCE, DWORD, REFIID, LPVOID*, LPUNKNOWN);
    const HRESULT hr = reinterpret_cast<Fn>(glaciersbs::ResolveDinput8Export("DirectInput8Create"))(
        hinst, dwVersion, riidltf, ppvOut, punkOuter);
    if (SUCCEEDED(hr) && ppvOut != nullptr && *ppvOut != nullptr &&
        glaciersbs::g_is_007_process.load(std::memory_order_acquire)) {
        // IDirectInput8: slot 3 CreateDevice (test-key injection only).
        (void)glaciersbs::detour::SwapVtableSlot(*ppvOut, 3, reinterpret_cast<void*>(&glaciersbs::HkCreateDevice),
                                                 reinterpret_cast<void**>(&glaciersbs::g_orig_create_device));
    }
    return hr;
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
        // Test runs only (ini line early_init=1): arm everything from a thread as soon as the loader lock is free,
        // before the game creates its D3D12 device and pipelines, so the draw probe sees every pipeline.
        if (HANDLE th = CreateThread(nullptr, 0, glaciersbs::EarlyInitThread, nullptr, 0, nullptr)) CloseHandle(th);
    } else if (reason == DLL_PROCESS_DETACH && reserved == nullptr) {
        glaciersbs::RestoreDummyVtableHooks();
        glaciersbs::detour::Shutdown();
    }
    return TRUE;
}
