/**
 * @file config.hpp
 * @brief Runtime configuration loader (`sm2vr-sbs.ini`) and thread-safe diagnostic logger
 *        (`flat3d-sm2vr.log`) for the Marvel's Spider-Man 2 Full-SBS proxy DLL.
 *
 * SPDX-License-Identifier: GPL-3.0-only
 */

#pragma once

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <algorithm>
#include <cctype>
#include <cmath>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <string>

namespace sm2sbs {

/** @brief Stereo and D3D12 Full-SBS compositor parameters loaded from `sm2vr-sbs.ini`. */
struct Config {
    float ipd_mm{64.0f};
    float convergence_m{2.50f};
    uint32_t sbs_width{3840};
    uint32_t sbs_height{1080};
    uint32_t eye_width{1920};
    uint32_t eye_height{1080};
    uint32_t render_ring_mb{1024};
    bool ray_tracing_eyes{false};
    bool halton_taa{false};
    bool suppress_eye_bloom{true};
    bool eye_occlusion{true};
    bool disable_eye_flares{false};
    bool eye_srgb_overlay{true};
    bool eye_map_look{true};  // #488: eyes take the world map's look (view+0x1e30) while it is open
    bool eye_tone_generic_fix{false};
    bool view_diag{false};
    bool compositor_fxaa{false};  // #552: keep false by default (12-step fxaa311 over 5760x1620 Xwayland swapchain costs -18 fps: 49.9 -> 31.8 fps)
    bool cap_sbs_swapchain{false}; // #552: keep false under Xwayland 1.5x scale (5760x1620 X11 HWND clips 3840x1080 swapchain to top-left 2/3)
    // UI-only SubmitScene(primary) (0x2d01b30 r8d flag filter + submit_render_pass 0x2c828b0 3D pass skip,
    // gated by query_ui_mode 0xcac280 + kind = 3 offscreen overlay scan) skips primary 3D scene geometry for
    // 39-51 fps city / 51-60 fps bridge while keeping Coherent HUD, Title/Pause menus, FNSM Phone, and World Map
    // live in both eyes (#552, #555).
    bool rest_main_view{true};
    bool rest_main_view_marks{true};
    bool rest_main_view_ui{false};

    float ipd_metres() const noexcept {
        return std::clamp(ipd_mm, 40.0f, 85.0f) * 0.001f;
    }
};

/** @brief Thread-safe append-only file logger writing to `flat3d-sm2vr.log` (or `FLAT3D_SM2_LOG`). */
class Logger {
public:
    static Logger& instance() noexcept {
        static Logger logger;
        return logger;
    }

    void init(const std::filesystem::path& game_dir) noexcept {
        AcquireSRWLockExclusive(&lock_);
        if (!initialized_) {
            wchar_t env_buf[1024]{};
            const DWORD env_len = GetEnvironmentVariableW(L"FLAT3D_SM2_LOG", env_buf, 1024);
            if (env_len > 0 && env_len < 1024) {
                log_path_ = std::filesystem::path(env_buf);
            } else {
                log_path_ = game_dir / L"flat3d-sm2vr.log";
            }
            initialized_ = true;
        }
        ReleaseSRWLockExclusive(&lock_);
    }

    void write(const char* fmt, ...) noexcept {
        char buf[1024]{};
        va_list args;
        va_start(args, fmt);
        const int n = std::vsnprintf(buf, sizeof(buf) - 2, fmt, args);
        va_end(args);
        if (n <= 0) {
            return;
        }
        const size_t len = std::min<size_t>(static_cast<size_t>(n), sizeof(buf) - 2);
        buf[len] = '\n';
        buf[len + 1] = '\0';

        AcquireSRWLockExclusive(&lock_);
        if (initialized_ && !log_path_.empty()) {
            HANDLE h = CreateFileW(
                log_path_.c_str(),
                FILE_APPEND_DATA,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                nullptr,
                OPEN_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                nullptr);
            if (h != INVALID_HANDLE_VALUE) {
                DWORD written = 0;
                WriteFile(h, buf, static_cast<DWORD>(len + 1), &written, nullptr);
                CloseHandle(h);
            }
        }
        ReleaseSRWLockExclusive(&lock_);
    }

private:
    Logger() = default;
    SRWLOCK lock_ = SRWLOCK_INIT;
    std::filesystem::path log_path_;
    bool initialized_{false};
};

inline std::string trim_ascii(std::string s) {
    auto not_space = [](unsigned char c) { return !std::isspace(c); };
    s.erase(s.begin(), std::find_if(s.begin(), s.end(), not_space));
    s.erase(std::find_if(s.rbegin(), s.rend(), not_space).base(), s.end());
    return s;
}

/** @brief Loads `sm2vr-sbs.ini` from `game_dir`, clamping all values to safe stereo ranges. */
inline Config load_config(const std::filesystem::path& game_dir) {
    Config cfg{};
    const auto ini_path = game_dir / L"sm2vr-sbs.ini";
    std::ifstream in(ini_path);
    if (!in.is_open()) {
        return cfg;
    }
    std::string line;
    while (std::getline(in, line)) {
        const auto trimmed = trim_ascii(line);
        if (trimmed.empty() || trimmed[0] == '#' || trimmed[0] == ';' || trimmed[0] == '[') {
            continue;
        }
        const auto eq = trimmed.find('=');
        if (eq == std::string::npos) {
            continue;
        }
        const std::string key = trim_ascii(trimmed.substr(0, eq));
        const std::string val = trim_ascii(trimmed.substr(eq + 1));
        char* end = nullptr;
        if (key == "ipd_mm") {
            const float v = std::strtof(val.c_str(), &end);
            if (end != val.c_str() && std::isfinite(v)) cfg.ipd_mm = std::clamp(v, 40.0f, 85.0f);
        } else if (key == "convergence_m") {
            const float v = std::strtof(val.c_str(), &end);
            if (end != val.c_str() && std::isfinite(v)) cfg.convergence_m = std::clamp(v, 0.50f, 20.0f);
        } else if (key == "sbs_width") {
            const unsigned long v = std::strtoul(val.c_str(), &end, 10);
            if (end != val.c_str() && v >= 128 && v <= 16384) cfg.sbs_width = static_cast<uint32_t>(v);
        } else if (key == "sbs_height") {
            const unsigned long v = std::strtoul(val.c_str(), &end, 10);
            if (end != val.c_str() && v >= 64 && v <= 8192) cfg.sbs_height = static_cast<uint32_t>(v);
        } else if (key == "eye_width") {
            const unsigned long v = std::strtoul(val.c_str(), &end, 10);
            if (end != val.c_str() && v >= 64 && v <= 8192) cfg.eye_width = static_cast<uint32_t>(v);
        } else if (key == "eye_height") {
            const unsigned long v = std::strtoul(val.c_str(), &end, 10);
            if (end != val.c_str() && v >= 64 && v <= 8192) cfg.eye_height = static_cast<uint32_t>(v);
        } else if (key == "render_ring_mb") {
            const unsigned long v = std::strtoul(val.c_str(), &end, 10);
            if (end != val.c_str() && v >= 512 && v <= 4096) cfg.render_ring_mb = static_cast<uint32_t>(v);
        } else if (key == "ray_tracing_eyes") {
            cfg.ray_tracing_eyes = (val == "true" || val == "1" || val == "yes");
        } else if (key == "halton_taa") {
            cfg.halton_taa = !(val == "false" || val == "0" || val == "no");
        } else if (key == "suppress_eye_bloom") {
            cfg.suppress_eye_bloom = !(val == "false" || val == "0" || val == "no");
        } else if (key == "eye_occlusion") {
            cfg.eye_occlusion = !(val == "false" || val == "0" || val == "no");
        } else if (key == "disable_eye_flares") {
            cfg.disable_eye_flares = (val == "true" || val == "1" || val == "yes");
        } else if (key == "eye_map_look") {
            cfg.eye_map_look = !(val == "false" || val == "0" || val == "no");
        } else if (key == "eye_srgb_overlay") {
            cfg.eye_srgb_overlay = !(val == "false" || val == "0" || val == "no");
        } else if (key == "eye_tone_generic_fix") {
            cfg.eye_tone_generic_fix = !(val == "false" || val == "0" || val == "no");
        } else if (key == "view_diag") {
            cfg.view_diag = (val == "true" || val == "1" || val == "yes");
        } else if (key == "compositor_fxaa") {
            cfg.compositor_fxaa = !(val == "false" || val == "0" || val == "no");
        } else if (key == "cap_sbs_swapchain") {
            cfg.cap_sbs_swapchain = !(val == "false" || val == "0" || val == "no");
        } else if (key == "rest_main_view") {
            cfg.rest_main_view = !(val == "false" || val == "0" || val == "no");
        } else if (key == "rest_main_view_marks") {
            cfg.rest_main_view_marks = !(val == "false" || val == "0" || val == "no");
        } else if (key == "rest_main_view_ui") {
            cfg.rest_main_view_ui = (val == "true" || val == "1" || val == "yes");


        }
    }
    return cfg;
}

} // namespace sm2sbs
