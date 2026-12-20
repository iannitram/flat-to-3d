/**
 * @file proxy_version.cpp
 * @brief Loader-lock-safe `version.dll` proxy for Marvel's Spider-Man 2 (`steam:2651280`),
 *        forwarding all 17 Windows `version.dll` exports to `<SystemDirectory>\version.dll`
 *        and bootstrapping the `< 3 s` RenderAlloc enlargement + Full-SBS stereo rig.
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Loader-Lock & Process Safety Guarantees:
 * 1. Never calls `LoadLibraryW`, D3D12, or DXGI inside `DllMain`: system `version.dll` is loaded
 *    lazily via `InitOnceExecuteOnce` (`GetSystemDirectoryW` + `\version.dll`) upon the first
 *    forwarded export call after PEB loader initialization completes.
 * 2. Checks `GetModuleFileNameW(nullptr)` case-insensitively for `Spider-Man2.exe` so helper
 *    subprocesses (`crs-handler.exe`, Steam helpers, crash reporters) run untouched.
 * 3. Guards Steam DRM / ticket initialization by keeping all 17 `version.dll` exports 100%
 *    transparent and refusing cleanly (leaving the game running flat without crashing) if any
 *    Ruling 52 byte signature fails verification.
 */

#include "sm2sbs/addresses.hpp"
#include "sm2sbs/config.hpp"
#include "sm2sbs/detour.hpp"
#include "sm2sbs/live_control.hpp"
#include "sm2sbs/sbs_compositor.hpp"
#include "sm2sbs/stereo_rig.hpp"

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <atomic>
#include <cwctype>
#include <filesystem>
#include <string>

namespace {

INIT_ONCE g_real_version_once = INIT_ONCE_STATIC_INIT;
HMODULE g_real_version_dll = nullptr;

INIT_ONCE g_bootstrap_once = INIT_ONCE_STATIC_INIT;
std::atomic<bool> g_is_target_exe{false};
std::filesystem::path g_game_dir;

std::wstring lowercase_wide(std::wstring s) {
    for (wchar_t& ch : s) {
        ch = static_cast<wchar_t>(std::towlower(ch));
    }
    return s;
}

BOOL CALLBACK load_system_version_cb(PINIT_ONCE, PVOID, PVOID*) noexcept {
    wchar_t sys_dir[MAX_PATH]{};
    const UINT n = GetSystemDirectoryW(sys_dir, MAX_PATH);
    if (n == 0 || n >= MAX_PATH) {
        return FALSE;
    }
    std::filesystem::path real_path(sys_dir);
    real_path /= L"version.dll";
    g_real_version_dll = LoadLibraryW(real_path.c_str());
    return g_real_version_dll != nullptr ? TRUE : FALSE;
}

FARPROC resolve_version_export(const char* name) noexcept {
    if (!InitOnceExecuteOnce(&g_real_version_once, &load_system_version_cb, nullptr, nullptr) ||
        !g_real_version_dll) {
        TerminateProcess(GetCurrentProcess(), 1);
    }
    FARPROC proc = GetProcAddress(g_real_version_dll, name);
    if (!proc) {
        TerminateProcess(GetCurrentProcess(), 1);
    }
    return proc;
}

uintptr_t g_module_base = 0;
size_t g_image_size = 0;

DWORD WINAPI deferred_d3d12_worker(LPVOID) noexcept {
    const sm2sbs::Config cfg = sm2sbs::load_config(g_game_dir);
    sm2sbs::SbsCompositor::instance().start(cfg, g_module_base, g_image_size);
    return 0;
}

/**
 * @brief Executes once on the first post-loader-lock `version.dll` export call inside
 *        `Spider-Man2.exe` (`< 3 s` from launch, before `RenderAlloc` initializes).
 */
BOOL CALLBACK bootstrap_sm2_stereo_cb(PINIT_ONCE, PVOID, PVOID*) noexcept {
    if (!g_is_target_exe.load(std::memory_order_acquire)) {
        return TRUE;
    }
    sm2sbs::Logger::instance().init(g_game_dir);
    const sm2sbs::Config cfg = sm2sbs::load_config(g_game_dir);
    sm2sbs::live::init_from_environment(cfg.ipd_mm);
    const auto base = reinterpret_cast<uintptr_t>(GetModuleHandleW(nullptr));

    sm2sbs::Logger::instance().write(
        "[flat3d-sm2] version.dll attached to Spider-Man2.exe pid=%lu base=0x%llx",
        static_cast<unsigned long>(GetCurrentProcessId()),
        static_cast<unsigned long long>(base));

    sm2sbs::rva::ResolvedAddresses addrs{};
    const char* failed_entry = nullptr;
    if (!sm2sbs::rva::resolve_verified_addresses(base, addrs, failed_entry)) {
        sm2sbs::Logger::instance().write(
            "[flat3d-sm2] refused: Ruling 52 signature verification failed on '%s'; leaving Spider-Man 2 running flat",
            failed_entry ? failed_entry : "unknown");
        return TRUE;
    }

    if (!sm2sbs::detour::initialize()) {
        sm2sbs::Logger::instance().write(
            "[flat3d-sm2] refused: detour subsystem init failed; leaving Spider-Man 2 running flat");
        return TRUE;
    }

    // Install synchronous engine hooks immediately (< 3 s) so RenderAlloc ring enlargement catches init.
    if (!sm2sbs::StereoRig::instance().start(cfg, addrs)) {
        sm2sbs::detour::shutdown();
        return TRUE;
    }

    // Install synchronous Win32 monitor/window spoofs before the game creates its window or DXGI device.
    sm2sbs::SbsCompositor::instance().install_early_window_hooks(cfg);

    g_module_base = addrs.module_base;
    g_image_size = addrs.image_size;

    // Bring up DXGI/D3D12 swapchain Present & queue hooks on a background worker thread so we
    // never block early CRT / Steam DRM ticket startup.
    HANDLE worker = CreateThread(nullptr, 0, &deferred_d3d12_worker, nullptr, 0, nullptr);
    if (worker) {
        CloseHandle(worker);
    }
    return TRUE;
}

inline void maybe_bootstrap() noexcept {
    if (g_is_target_exe.load(std::memory_order_relaxed)) {
        InitOnceExecuteOnce(&g_bootstrap_once, &bootstrap_sm2_stereo_cb, nullptr, nullptr);
    }
}

} // namespace

// ---- All 17 transparent Windows version.dll exports (matching version.def @1..@17) ----

extern "C" {

BOOL WINAPI GetFileVersionInfoA(LPCSTR lptstrFilename, DWORD dwHandle, DWORD dwLen, LPVOID lpData) {
    maybe_bootstrap();
    using Fn = BOOL(WINAPI*)(LPCSTR, DWORD, DWORD, LPVOID);
    return reinterpret_cast<Fn>(resolve_version_export("GetFileVersionInfoA"))(
        lptstrFilename, dwHandle, dwLen, lpData);
}

BOOL WINAPI GetFileVersionInfoByHandle(DWORD dwFlags, HANDLE hFile, LPVOID* lplpData, PDWORD pdwLen) {
    maybe_bootstrap();
    using Fn = BOOL(WINAPI*)(DWORD, HANDLE, LPVOID*, PDWORD);
    return reinterpret_cast<Fn>(resolve_version_export("GetFileVersionInfoByHandle"))(
        dwFlags, hFile, lplpData, pdwLen);
}

BOOL WINAPI GetFileVersionInfoExA(DWORD dwFlags, LPCSTR lpwstrFilename, DWORD dwHandle, DWORD dwLen, LPVOID lpData) {
    maybe_bootstrap();
    using Fn = BOOL(WINAPI*)(DWORD, LPCSTR, DWORD, DWORD, LPVOID);
    return reinterpret_cast<Fn>(resolve_version_export("GetFileVersionInfoExA"))(
        dwFlags, lpwstrFilename, dwHandle, dwLen, lpData);
}

BOOL WINAPI GetFileVersionInfoExW(DWORD dwFlags, LPCWSTR lpwstrFilename, DWORD dwHandle, DWORD dwLen, LPVOID lpData) {
    maybe_bootstrap();
    using Fn = BOOL(WINAPI*)(DWORD, LPCWSTR, DWORD, DWORD, LPVOID);
    return reinterpret_cast<Fn>(resolve_version_export("GetFileVersionInfoExW"))(
        dwFlags, lpwstrFilename, dwHandle, dwLen, lpData);
}

DWORD WINAPI GetFileVersionInfoSizeA(LPCSTR lptstrFilename, LPDWORD lpdwHandle) {
    maybe_bootstrap();
    using Fn = DWORD(WINAPI*)(LPCSTR, LPDWORD);
    return reinterpret_cast<Fn>(resolve_version_export("GetFileVersionInfoSizeA"))(
        lptstrFilename, lpdwHandle);
}

DWORD WINAPI GetFileVersionInfoSizeExA(DWORD dwFlags, LPCSTR lpwstrFilename, LPDWORD lpdwHandle) {
    maybe_bootstrap();
    using Fn = DWORD(WINAPI*)(DWORD, LPCSTR, LPDWORD);
    return reinterpret_cast<Fn>(resolve_version_export("GetFileVersionInfoSizeExA"))(
        dwFlags, lpwstrFilename, lpdwHandle);
}

DWORD WINAPI GetFileVersionInfoSizeExW(DWORD dwFlags, LPCWSTR lpwstrFilename, LPDWORD lpdwHandle) {
    maybe_bootstrap();
    using Fn = DWORD(WINAPI*)(DWORD, LPCWSTR, LPDWORD);
    return reinterpret_cast<Fn>(resolve_version_export("GetFileVersionInfoSizeExW"))(
        dwFlags, lpwstrFilename, lpdwHandle);
}

DWORD WINAPI GetFileVersionInfoSizeW(LPCWSTR lptstrFilename, LPDWORD lpdwHandle) {
    maybe_bootstrap();
    using Fn = DWORD(WINAPI*)(LPCWSTR, LPDWORD);
    return reinterpret_cast<Fn>(resolve_version_export("GetFileVersionInfoSizeW"))(
        lptstrFilename, lpdwHandle);
}

BOOL WINAPI GetFileVersionInfoW(LPCWSTR lptstrFilename, DWORD dwHandle, DWORD dwLen, LPVOID lpData) {
    maybe_bootstrap();
    using Fn = BOOL(WINAPI*)(LPCWSTR, DWORD, DWORD, LPVOID);
    return reinterpret_cast<Fn>(resolve_version_export("GetFileVersionInfoW"))(
        lptstrFilename, dwHandle, dwLen, lpData);
}

DWORD WINAPI VerFindFileA(
    DWORD uFlags, LPCSTR szFileName, LPCSTR szWinDir, LPCSTR szAppDir,
    LPSTR szCurDir, PUINT lpuCurDirLen, LPSTR szDestDir, PUINT lpuDestDirLen) {
    maybe_bootstrap();
    using Fn = DWORD(WINAPI*)(DWORD, LPCSTR, LPCSTR, LPCSTR, LPSTR, PUINT, LPSTR, PUINT);
    return reinterpret_cast<Fn>(resolve_version_export("VerFindFileA"))(
        uFlags, szFileName, szWinDir, szAppDir, szCurDir, lpuCurDirLen, szDestDir, lpuDestDirLen);
}

DWORD WINAPI VerFindFileW(
    DWORD uFlags, LPCWSTR szFileName, LPCWSTR szWinDir, LPCWSTR szAppDir,
    LPWSTR szCurDir, PUINT lpuCurDirLen, LPWSTR szDestDir, PUINT lpuDestDirLen) {
    maybe_bootstrap();
    using Fn = DWORD(WINAPI*)(DWORD, LPCWSTR, LPCWSTR, LPCWSTR, LPWSTR, PUINT, LPWSTR, PUINT);
    return reinterpret_cast<Fn>(resolve_version_export("VerFindFileW"))(
        uFlags, szFileName, szWinDir, szAppDir, szCurDir, lpuCurDirLen, szDestDir, lpuDestDirLen);
}

DWORD WINAPI VerInstallFileA(
    DWORD uFlags, LPCSTR szSrcFileName, LPCSTR szDestFileName, LPCSTR szSrcDir,
    LPCSTR szDestDir, LPCSTR szCurDir, LPSTR szTmpFile, PUINT lpuTmpFileLen) {
    maybe_bootstrap();
    using Fn = DWORD(WINAPI*)(DWORD, LPCSTR, LPCSTR, LPCSTR, LPCSTR, LPCSTR, LPSTR, PUINT);
    return reinterpret_cast<Fn>(resolve_version_export("VerInstallFileA"))(
        uFlags, szSrcFileName, szDestFileName, szSrcDir, szDestDir, szCurDir, szTmpFile, lpuTmpFileLen);
}

DWORD WINAPI VerInstallFileW(
    DWORD uFlags, LPCWSTR szSrcFileName, LPCWSTR szDestFileName, LPCWSTR szSrcDir,
    LPCWSTR szDestDir, LPCWSTR szCurDir, LPWSTR szTmpFile, PUINT lpuTmpFileLen) {
    maybe_bootstrap();
    using Fn = DWORD(WINAPI*)(DWORD, LPCWSTR, LPCWSTR, LPCWSTR, LPCWSTR, LPCWSTR, LPWSTR, PUINT);
    return reinterpret_cast<Fn>(resolve_version_export("VerInstallFileW"))(
        uFlags, szSrcFileName, szDestFileName, szSrcDir, szDestDir, szCurDir, szTmpFile, lpuTmpFileLen);
}

DWORD WINAPI VerLanguageNameA(DWORD wLang, LPSTR szLang, DWORD cchLang) {
    maybe_bootstrap();
    using Fn = DWORD(WINAPI*)(DWORD, LPSTR, DWORD);
    return reinterpret_cast<Fn>(resolve_version_export("VerLanguageNameA"))(wLang, szLang, cchLang);
}

DWORD WINAPI VerLanguageNameW(DWORD wLang, LPWSTR szLang, DWORD cchLang) {
    maybe_bootstrap();
    using Fn = DWORD(WINAPI*)(DWORD, LPWSTR, DWORD);
    return reinterpret_cast<Fn>(resolve_version_export("VerLanguageNameW"))(wLang, szLang, cchLang);
}

BOOL WINAPI VerQueryValueA(LPCVOID pBlock, LPCSTR lpSubBlock, LPVOID* lplpBuffer, PUINT puLen) {
    maybe_bootstrap();
    using Fn = BOOL(WINAPI*)(LPCVOID, LPCSTR, LPVOID*, PUINT);
    return reinterpret_cast<Fn>(resolve_version_export("VerQueryValueA"))(
        pBlock, lpSubBlock, lplpBuffer, puLen);
}

BOOL WINAPI VerQueryValueW(LPCVOID pBlock, LPCWSTR lpSubBlock, LPVOID* lplpBuffer, PUINT puLen) {
    maybe_bootstrap();
    using Fn = BOOL(WINAPI*)(LPCVOID, LPCWSTR, LPVOID*, PUINT);
    return reinterpret_cast<Fn>(resolve_version_export("VerQueryValueW"))(
        pBlock, lpSubBlock, lplpBuffer, puLen);
}

} // extern "C"

BOOL WINAPI DllMain(HINSTANCE instance, DWORD reason, LPVOID reserved) {
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(instance);
        wchar_t exe_buf[1024]{};
        const DWORD len = GetModuleFileNameW(nullptr, exe_buf, 1024);
        if (len > 0 && len < 1024) {
            const std::filesystem::path exe_path(exe_buf);
            if (lowercase_wide(exe_path.filename().wstring()) == L"spider-man2.exe") {
                g_game_dir = exe_path.parent_path();
                g_is_target_exe.store(true, std::memory_order_release);
            }
        }
    } else if (reason == DLL_PROCESS_DETACH && reserved == nullptr) {
        if (g_is_target_exe.load(std::memory_order_acquire)) {
            sm2sbs::StereoRig::instance().stop();
            sm2sbs::SbsCompositor::instance().stop();
            sm2sbs::detour::shutdown();
        }
    }
    return TRUE;
}
