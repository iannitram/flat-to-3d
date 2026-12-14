// SPDX-License-Identifier: GPL-3.0-only AND MIT
// Flat to 3D — Control (`steam:870780`, Remedy Northlight, Direct3D 12) `3840x1080` borderless
// Full-SBS window widener, `1920x1080` single-eye client-rect aspect spoof, and `x mod 1920`
// mouse coordinate remapper (#451).
//
// Derived from `AndrewGaspar/threshold` @ `4eb9c5b022dad251869c64a4b90aef1ba4e1ebac`
// (`third_party/threshold-sbs/window.cpp`):
//   MIT License — Copyright (c) 2026 Andrew Gaspar (`third_party/threshold-sbs/LICENSE`).

#include <windows.h>
#include <dxgi.h>

#include <atomic>
#include <cstdint>

#include "controlsbs/runtime.hpp"

namespace controlsbs {
namespace {

// Verified byte signatures from `third_party/threshold-sbs/window.cpp` on `app_rmdwin10_f.dll`
// (`TimeDateStamp == 0x67e06a82`, Steam build `21225456`, file version `0.0.518.2177`).
constexpr const char* kSigAppMonitorScan =
    "40 53 48 83 ec 20 33 db 4c 8d 05 ?? ?? ?? ?? 45 33 c9 89 1d";
constexpr const char* kSigAppCursorNorm =
    "48 89 5c 24 18 55 56 57 48 83 ec 40 48 8b 05 ?? ?? ?? ?? 48 33 c4";

std::atomic<bool> g_window_enabled{false};
std::atomic<bool> g_app_sig_matched{false};
std::atomic<bool> g_widen_refused{false};
std::atomic<std::int32_t> g_engine_w{static_cast<std::int32_t>(kSingleEyeWidth)};
std::atomic<std::int32_t> g_engine_h{static_cast<std::int32_t>(kSingleEyeHeight)};
std::atomic<std::int32_t> g_real_client_w{static_cast<std::int32_t>(kFullSbsWidth)};

HWND g_hwnd = nullptr;
WNDPROC g_prev_wndproc = nullptr;
UINT g_msg_widen = 0;

std::uint32_t ReadModuleTimeDateStamp(HMODULE mod, const std::uint8_t** out_text,
                                      std::size_t* out_text_size) noexcept {
    if (mod == nullptr) {
        return 0;
    }
    const auto* base = reinterpret_cast<const std::uint8_t*>(mod);
    const auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(base);
    if (dos->e_magic != IMAGE_DOS_SIGNATURE) {
        return 0;
    }
    const auto* nt = reinterpret_cast<const IMAGE_NT_HEADERS64*>(base + dos->e_lfanew);
    if (nt->Signature != IMAGE_NT_SIGNATURE) {
        return 0;
    }
    if (out_text != nullptr && out_text_size != nullptr) {
        *out_text = nullptr;
        *out_text_size = 0;
        const IMAGE_SECTION_HEADER* sec = IMAGE_FIRST_SECTION(nt);
        for (WORD i = 0; i < nt->FileHeader.NumberOfSections; ++i) {
            if (sec[i].Name[0] == '.' && sec[i].Name[1] == 't' && sec[i].Name[2] == 'e' &&
                sec[i].Name[3] == 'x' && sec[i].Name[4] == 't') {
                *out_text = base + sec[i].VirtualAddress;
                *out_text_size = sec[i].Misc.VirtualSize;
                break;
            }
        }
    }
    return nt->FileHeader.TimeDateStamp;
}

std::size_t CountPatternMatches(const std::uint8_t* hay, std::size_t hay_len,
                                const char* pattern) noexcept {
    if (hay == nullptr || hay_len == 0 || pattern == nullptr) {
        return 0;
    }
    std::uint8_t pat_bytes[64]{};
    bool pat_wild[64]{};
    std::size_t pat_len = 0;

    const char* p = pattern;
    while (*p != '\0' && pat_len < 64) {
        while (*p == ' ') {
            ++p;
        }
        if (*p == '\0') {
            break;
        }
        if (*p == '?') {
            pat_wild[pat_len] = true;
            while (*p == '?') {
                ++p;
            }
            ++pat_len;
        } else {
            char* end = nullptr;
            const unsigned long v = std::strtoul(p, &end, 16);
            if (end == p) {
                break;
            }
            pat_bytes[pat_len] = static_cast<std::uint8_t>(v);
            pat_wild[pat_len] = false;
            ++pat_len;
            p = end;
        }
    }
    if (pat_len == 0 || hay_len < pat_len) {
        return 0;
    }
    std::size_t matches = 0;
    for (std::size_t i = 0; i + pat_len <= hay_len; ++i) {
        bool ok = true;
        for (std::size_t j = 0; j < pat_len; ++j) {
            if (!pat_wild[j] && hay[i + j] != pat_bytes[j]) {
                ok = false;
                break;
            }
        }
        if (ok) {
            ++matches;
        }
    }
    return matches;
}

// Widens the swapchain HWND to `2 * eye_w x eye_h` (`3840x1080` borderless) on the window's own
// thread while Northlight retains its `1920x1080` single-eye client size (`window.cpp` `widen`).
void WidenWindowOnOwnerThread() {
    if (g_hwnd == nullptr || !Telemetry().stereo_active.load(std::memory_order_acquire)) {
        return;
    }
    const std::int32_t ew = g_engine_w.load(std::memory_order_relaxed);
    const std::int32_t eh = g_engine_h.load(std::memory_order_relaxed);
    if (ew <= 0 || eh <= 0) {
        return;
    }

    RECT cr{};
    GetClientRect(g_hwnd, &cr);
    if ((cr.right - cr.left) == 2 * ew && (cr.bottom - cr.top) == eh) {
        g_real_client_w.store(2 * ew, std::memory_order_relaxed);
        return;
    }

    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    GetMonitorInfoW(MonitorFromWindow(g_hwnd, MONITOR_DEFAULTTONEAREST), &mi);
    const std::int32_t mon_w = mi.rcMonitor.right - mi.rcMonitor.left;
    const std::int32_t mon_h = mi.rcMonitor.bottom - mi.rcMonitor.top;
    if (mon_w < 2 * ew) {
        if (!g_widen_refused.exchange(true, std::memory_order_relaxed)) {
            Log("window: monitor width %d < 2 * %d (glasses not in 3840x1080 3D mode); "
                "leaving HWND at %ldx%ld",
                mon_w,
                ew,
                cr.right - cr.left,
                cr.bottom - cr.top);
        }
        return;
    }

    const auto style = static_cast<DWORD>(GetWindowLongW(g_hwnd, GWL_STYLE));
    const auto ex_style = static_cast<DWORD>(GetWindowLongW(g_hwnd, GWL_EXSTYLE));
    RECT target{0, 0, 2 * ew, eh};
    AdjustWindowRectEx(&target, style, FALSE, ex_style);

    const int cx = target.right - target.left;
    const int cy = target.bottom - target.top;
    const bool borderless = (style & WS_POPUP) != 0 ||
                            SpoofMonitorRightEdge(mi.rcMonitor.left,
                                                  mi.rcMonitor.top,
                                                  mi.rcMonitor.right,
                                                  mi.rcMonitor.bottom) < mi.rcMonitor.right;
    const int x = borderless ? mi.rcMonitor.left
                             : (mi.rcMonitor.left + (cx <= mon_w ? (mon_w - cx) / 2 : 0));
    const int y = borderless ? mi.rcMonitor.top
                             : (mi.rcMonitor.top + (cy <= mon_h ? (mon_h - cy) / 2 : 0));

    SetWindowPos(g_hwnd, nullptr, x, y, cx, cy, SWP_NOZORDER | SWP_NOACTIVATE);
    Telemetry().window_widens.fetch_add(1, std::memory_order_relaxed);

    RECT got{};
    GetClientRect(g_hwnd, &got);
    g_real_client_w.store(got.right - got.left, std::memory_order_relaxed);
    const bool ok = (got.right - got.left) == 2 * ew && (got.bottom - got.top) == eh;
    g_widen_refused.store(!ok, std::memory_order_relaxed);
    Log("window: widened client %ldx%ld -> %ldx%ld (spoofed engine single-eye=%dx%d, borderless=%d)",
        cr.right - cr.left,
        cr.bottom - cr.top,
        got.right - got.left,
        got.bottom - got.top,
        ew,
        eh,
        borderless ? 1 : 0);
}

LRESULT CALLBACK SubclassedWindowProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (g_msg_widen != 0 && msg == g_msg_widen) {
        WidenWindowOnOwnerThread();
        return 0;
    }

    if (Telemetry().stereo_active.load(std::memory_order_relaxed)) {
        if (msg == WM_SIZE && wp != SIZE_MINIMIZED) {
            const auto real_w = static_cast<std::int32_t>(LOWORD(lp));
            const auto real_h = static_cast<std::int32_t>(HIWORD(lp));
            const std::int32_t ew = g_engine_w.load(std::memory_order_relaxed);
            g_real_client_w.store(real_w, std::memory_order_relaxed);

            if (ew > 0 && real_w == ew && !g_widen_refused.load(std::memory_order_relaxed)) {
                PostMessageW(hwnd, g_msg_widen, 0, 0);
            } else {
                const std::int32_t spoofed_w = SpoofWmSizeWidth(real_w, ew);
                if (spoofed_w > 0 && spoofed_w != real_w) {
                    g_engine_w.store(spoofed_w, std::memory_order_relaxed);
                    lp = MAKELPARAM(static_cast<WORD>(spoofed_w), static_cast<WORD>(real_h));
                }
            }
        } else if (msg >= WM_MOUSEMOVE && msg <= WM_MBUTTONDBLCLK) {
            const std::int32_t ew = g_engine_w.load(std::memory_order_relaxed);
            const std::int32_t rw = g_real_client_w.load(std::memory_order_relaxed);
            const auto raw_x = static_cast<std::int32_t>(static_cast<short>(LOWORD(lp)));
            const auto raw_y = static_cast<std::int32_t>(static_cast<short>(HIWORD(lp)));
            const std::int32_t remapped_x = RemapAbsoluteMouseLparamX(raw_x, ew, rw);
            if (remapped_x != raw_x) {
                lp = MAKELPARAM(static_cast<WORD>(remapped_x), static_cast<WORD>(raw_y));
                Telemetry().mouse_remaps.fetch_add(1, std::memory_order_relaxed);
            }
        }
    }
    return CallWindowProcW(g_prev_wndproc, hwnd, msg, wp, lp);
}

}  // namespace

bool StartWindowSpoof() {
    const ControlIniValues& cfg = ActiveConfig();
    g_engine_w.store(static_cast<std::int32_t>(cfg.eye_width), std::memory_order_relaxed);
    g_engine_h.store(static_cast<std::int32_t>(cfg.eye_height), std::memory_order_relaxed);
    g_real_client_w.store(static_cast<std::int32_t>(cfg.sbs_width), std::memory_order_relaxed);

    g_msg_widen = RegisterWindowMessageW(L"flat3d.control.threshold.widen");

    HMODULE app_mod = GetModuleHandleW(kAppWin10DllName);
    const std::uint8_t* text_ptr = nullptr;
    std::size_t text_len = 0;
    const std::uint32_t stamp = ReadModuleTimeDateStamp(app_mod, &text_ptr, &text_len);
    if (app_mod != nullptr && stamp == kAppWin10AnalyzedStamp) {
        const std::size_t n_scan = CountPatternMatches(text_ptr, text_len, kSigAppMonitorScan);
        const std::size_t n_cur = CountPatternMatches(text_ptr, text_len, kSigAppCursorNorm);
        g_app_sig_matched.store(n_scan == 1 && n_cur == 1, std::memory_order_release);
        Log("window: app_rmdwin10_f.dll stamp=0x%08x verified (monitor_scan_matches=%zu "
            "cursor_norm_matches=%zu)",
            static_cast<unsigned>(stamp),
            n_scan,
            n_cur);
    } else {
        Log("window: app_rmdwin10_f.dll stamp=0x%08x (expected 0x%08x); using swapchain HWND "
            "GWLP_WNDPROC aspect spoof",
            static_cast<unsigned>(stamp),
            static_cast<unsigned>(kAppWin10AnalyzedStamp));
    }

    g_window_enabled.store(true, std::memory_order_release);
    return true;
}

void OnWindowPresent(IDXGISwapChain* swap_chain) {
    if (!g_window_enabled.load(std::memory_order_acquire) || g_prev_wndproc != nullptr ||
        swap_chain == nullptr) {
        return;
    }

    BOOL exclusive_fs = FALSE;
    if (SUCCEEDED(swap_chain->GetFullscreenState(&exclusive_fs, nullptr)) && exclusive_fs) {
        // Matches `window.cpp` line 234: never subclass an exclusive-fullscreen swapchain under
        // Proton / `vkd3d-proton`, because DXGI fires WM_SIZE every frame and stalls Present.
        static bool logged_fs = false;
        if (!logged_fs) {
            Log("window: exclusive fullscreen detected; leaving swapchain sizing to DXGI");
            logged_fs = true;
        }
        return;
    }

    DXGI_SWAP_CHAIN_DESC desc{};
    if (FAILED(swap_chain->GetDesc(&desc)) || desc.OutputWindow == nullptr) {
        return;
    }

    g_hwnd = desc.OutputWindow;
    RECT cr{};
    GetClientRect(g_hwnd, &cr);
    g_real_client_w.store(cr.right - cr.left, std::memory_order_relaxed);

    g_prev_wndproc = reinterpret_cast<WNDPROC>(SetWindowLongPtrW(
        g_hwnd, GWLP_WNDPROC, reinterpret_cast<LONG_PTR>(&SubclassedWindowProc)));
    if (g_prev_wndproc == nullptr) {
        Log("window: SetWindowLongPtrW(GWLP_WNDPROC) failed (err=%lu)",
            static_cast<unsigned long>(GetLastError()));
        g_window_enabled.store(false, std::memory_order_release);
        return;
    }
    PostMessageW(g_hwnd, g_msg_widen, 0, 0);
}

}  // namespace controlsbs
