/**
 * @file live_control.cpp
 * @brief Poller for the engine's per-game `flat3d-live 1` control record (`SPEC.md` M41, ruling 79).
 *
 * SPDX-License-Identifier: GPL-3.0-only
 */

#include "sm2sbs/live_control.hpp"
#include "sm2sbs/config.hpp"

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <algorithm>
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <string_view>

namespace sm2sbs::live {
namespace {

constexpr std::uint32_t kControlPathChars = 1024U;
constexpr std::uint32_t kDepthChars = 16U;
constexpr std::uint32_t kReadBufferBytes = 512U;
constexpr std::uint32_t kPollIntervalMs = 500U;
constexpr std::uint32_t kDepthMax = 100U;
constexpr std::uint32_t kDepthDefault = 50U;

wchar_t g_control_path[kControlPathChars] = {};
bool g_path_valid = false;
float g_base_ipd_mm = 64.0f;

std::atomic<float> g_effective_ipd_m{0.064f};
std::atomic<bool> g_force_2d{false};
std::atomic<std::uint64_t> g_applied_seq{0};
std::atomic<bool> g_applied_record{false};
std::atomic<std::uint64_t> g_last_poll_ms{0};
std::atomic<bool> g_polled_once{false};
std::atomic<bool> g_sbs_restart_logged{false};

struct ControlState {
    std::uint32_t depth = kDepthDefault;
    bool stereo_3d = true;
    bool sbs = true;
    std::uint64_t seq = 0;
    bool header_ok = false;
};

std::string_view trim_ascii(std::string_view s) noexcept {
    while (!s.empty() && (s.front() == ' ' || s.front() == '\t' || s.front() == '\r' || s.front() == '\n')) {
        s.remove_prefix(1);
    }
    while (!s.empty() && (s.back() == ' ' || s.back() == '\t' || s.back() == '\r' || s.back() == '\n')) {
        s.remove_suffix(1);
    }
    return s;
}

bool parse_u64(std::string_view s, std::uint64_t& out) noexcept {
    if (s.empty()) return false;
    const std::uint64_t max_val = ~static_cast<std::uint64_t>(0);
    std::uint64_t acc = 0;
    for (const char c : s) {
        if (c < '0' || c > '9') return false;
        const std::uint64_t d = static_cast<std::uint64_t>(c - '0');
        if (acc > (max_val - d) / 10U) return false;
        acc = acc * 10U + d;
    }
    out = acc;
    return true;
}

bool parse_u32(std::string_view s, std::uint32_t& out) noexcept {
    std::uint64_t v = 0;
    if (!parse_u64(s, v) || v > 0xFFFFFFFFULL) return false;
    out = static_cast<std::uint32_t>(v);
    return true;
}

bool parse_record(std::string_view text, ControlState& out) noexcept {
    out = ControlState{};
    bool first_line = true;
    std::size_t pos = 0;
    while (pos <= text.size()) {
        const std::size_t nl = text.find('\n', pos);
        const std::string_view raw = (nl == std::string_view::npos)
            ? text.substr(pos)
            : text.substr(pos, nl - pos);
        const std::string_view line = trim_ascii(raw);
        if (first_line) {
            first_line = false;
            if (line != "flat3d-live 1") return false;
            out.header_ok = true;
        } else if (!line.empty()) {
            const std::size_t tab = line.find('\t');
            if (tab != std::string_view::npos) {
                const std::string_view key = line.substr(0, tab);
                const std::string_view val = trim_ascii(line.substr(tab + 1));
                if (key == "depth") {
                    std::uint32_t d = 0;
                    if (parse_u32(val, d)) {
                        out.depth = std::min(d, kDepthMax);
                    }
                } else if (key == "stereo-3d") {
                    if (val == "0") out.stereo_3d = false;
                    else if (val == "1") out.stereo_3d = true;
                } else if (key == "sbs") {
                    if (val == "0") out.sbs = false;
                    else if (val == "1") out.sbs = true;
                } else if (key == "seq") {
                    std::uint64_t s = 0;
                    if (parse_u64(val, s)) out.seq = s;
                }
            }
        }
        if (nl == std::string_view::npos) break;
        pos = nl + 1;
    }
    return out.header_ok;
}

void apply_state(const ControlState& st) noexcept {
    const bool want_2d = !st.stereo_3d || !st.sbs;
    g_force_2d.store(want_2d, std::memory_order_release);
    if (!st.sbs && !g_sbs_restart_logged.exchange(true, std::memory_order_acq_rel)) {
        Logger::instance().write("[flat3d-sm2] live: sbs=0 requested (showing 2D centre view; full flat swapchain requires restart per M40)");
    }
    const float scale = static_cast<float>(st.depth) / static_cast<float>(kDepthDefault);
    const float ipd_mm = want_2d ? 0.0f : std::clamp(g_base_ipd_mm * scale, 0.0f, 85.0f);
    g_effective_ipd_m.store(ipd_mm * 0.001f, std::memory_order_release);
    g_applied_seq.store(st.seq, std::memory_order_release);
    g_applied_record.store(true, std::memory_order_release);
}

} // namespace

void init_from_environment(float base_ipd_mm) noexcept {
    g_base_ipd_mm = std::clamp(base_ipd_mm, 40.0f, 85.0f);
    const DWORD path_len = GetEnvironmentVariableW(L"FLAT3D_LIVE_CONTROL", g_control_path, kControlPathChars);
    g_path_valid = path_len > 0 && path_len < kControlPathChars;

    std::uint32_t launch_depth = kDepthDefault;
    wchar_t depth_buf[kDepthChars]{};
    const DWORD depth_len = GetEnvironmentVariableW(L"FLAT3D_LIVE_DEPTH", depth_buf, kDepthChars);
    if (depth_len > 0 && depth_len < kDepthChars) {
        char narrow[kDepthChars]{};
        std::size_t n = 0;
        bool ascii = true;
        for (DWORD i = 0; i < depth_len && n < kDepthChars - 1U; ++i) {
            if (depth_buf[i] > 127) {
                ascii = false;
                break;
            }
            narrow[n++] = static_cast<char>(depth_buf[i]);
        }
        std::uint32_t parsed = 0;
        if (ascii && parse_u32(std::string_view(narrow, n), parsed)) {
            launch_depth = std::min(parsed, kDepthMax);
        }
    }

    ControlState init_st{};
    init_st.depth = launch_depth;
    init_st.header_ok = true;
    apply_state(init_st);

    Logger::instance().write(
        "[flat3d-sm2] live: control=%d saved_depth=%u effective_ipd_mm=%.1f (M41)",
        g_path_valid ? 1 : 0,
        launch_depth,
        static_cast<double>(g_effective_ipd_m.load(std::memory_order_acquire) * 1000.0f));
}

void poll() noexcept {
    if (!g_path_valid) return;
    const std::uint64_t now_ms = GetTickCount64();
    if (g_polled_once.load(std::memory_order_acquire)) {
        const std::uint64_t prev_ms = g_last_poll_ms.load(std::memory_order_acquire);
        if (now_ms - prev_ms < kPollIntervalMs) return;
    }
    g_last_poll_ms.store(now_ms, std::memory_order_release);
    g_polled_once.store(true, std::memory_order_release);

    HANDLE h = CreateFileW(
        g_control_path,
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        nullptr);
    if (h == INVALID_HANDLE_VALUE) return;

    char buf[kReadBufferBytes]{};
    DWORD bytes_read = 0;
    const BOOL ok = ReadFile(h, buf, kReadBufferBytes - 1U, &bytes_read, nullptr);
    CloseHandle(h);
    if (!ok || bytes_read == 0) return;

    ControlState st{};
    if (!parse_record(std::string_view(buf, bytes_read), st)) return;

    if (!g_applied_record.load(std::memory_order_acquire) ||
        st.seq != g_applied_seq.load(std::memory_order_acquire)) {
        apply_state(st);
        Logger::instance().write(
            "[flat3d-sm2] live: seq=%llu depth=%u stereo_3d=%d sbs=%d ipd_mm=%.1f",
            static_cast<unsigned long long>(st.seq),
            st.depth,
            st.stereo_3d ? 1 : 0,
            st.sbs ? 1 : 0,
            static_cast<double>(g_effective_ipd_m.load(std::memory_order_acquire) * 1000.0f));
    }
}

float effective_ipd_metres() noexcept {
    return g_effective_ipd_m.load(std::memory_order_acquire);
}

bool force_2d() noexcept {
    return g_force_2d.load(std::memory_order_acquire);
}

} // namespace sm2sbs::live
