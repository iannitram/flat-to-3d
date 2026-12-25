// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) `flat3d-live 1` live control poller and async
// atomic `VK_F8` write-back (`#553`, SPEC M41, rulings 79 & 80).

#include "ds2sbs/live_control.hpp"
#include "ds2sbs/runtime.hpp"

#include <windows.h>

#include <algorithm>
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cwchar>
#include <string_view>

namespace ds2sbs::live {
namespace {

constexpr std::uint32_t kControlPathChars = 1024U;
constexpr std::uint32_t kDepthChars = 16U;
constexpr std::uint32_t kReadBufferBytes = 512U;
constexpr std::uint32_t kPollIntervalMs = 500U;
constexpr std::uint32_t kDepthMax = 100U;
constexpr std::uint32_t kDepthDefault = 50U;
constexpr const wchar_t* kFallbackRelXdg = L"\\flat3d\\live\\steam-3280350.txt";
constexpr const wchar_t* kFallbackRelHome = L"\\.local\\share\\flat3d\\live\\steam-3280350.txt";

wchar_t g_control_path[kControlPathChars] = {};
bool g_path_valid = false;
float g_base_ipd_mm = 64.0f;

std::atomic<std::uint32_t> g_current_depth{kDepthDefault};
std::atomic<bool> g_stereo_3d{true};
std::atomic<std::uint64_t> g_applied_seq{0};
std::atomic<bool> g_applied_record{false};
std::atomic<std::uint64_t> g_last_poll_ms{0};
std::atomic<bool> g_polled_once{false};
std::atomic<bool> g_write_worker_running{false};
std::atomic<bool> g_write_dirty{false};

struct ControlState {
    std::uint32_t depth = kDepthDefault;
    bool stereo_3d = true;
    bool sbs = true;
    std::uint64_t seq = 0;
    bool header_ok = false;
};

bool BuildWineFallbackPath(const wchar_t* env_name, const wchar_t* suffix) noexcept {
    wchar_t raw[kControlPathChars]{};
    const DWORD n = GetEnvironmentVariableW(env_name, raw, kControlPathChars);
    if (n == 0 || n >= kControlPathChars - 64U) {
        return false;
    }
    const std::size_t suffix_len = std::wcslen(suffix);
    const bool has_drive = (n >= 2 && raw[1] == L':');
    const std::size_t prefix_len = has_drive ? 0U : 2U;
    if (prefix_len + n + suffix_len + 1U >= kControlPathChars) {
        return false;
    }
    std::size_t out = 0;
    if (!has_drive) {
        g_control_path[out++] = L'Z';
        g_control_path[out++] = L':';
    }
    for (DWORD i = 0; i < n; ++i) {
        const wchar_t ch = (raw[i] == L'/') ? L'\\' : raw[i];
        if (i + 1U == n && ch == L'\\') {
            continue;
        }
        g_control_path[out++] = ch;
    }
    for (std::size_t i = 0; i < suffix_len; ++i) {
        g_control_path[out++] = suffix[i];
    }
    g_control_path[out] = L'\0';
    return out > 4U;
}

void EnsureParentDirsForFile(const wchar_t* file_path) noexcept {
    wchar_t dir[kControlPathChars]{};
    const std::size_t len = std::wcslen(file_path);
    if (len == 0 || len >= kControlPathChars) return;
    for (std::size_t i = 0; i < len; ++i) {
        dir[i] = file_path[i];
        if ((file_path[i] == L'\\' || file_path[i] == L'/') && i > 3U) {
            dir[i] = L'\0';
            CreateDirectoryW(dir, nullptr);
            dir[i] = file_path[i];
        }
    }
}

std::string_view TrimAscii(std::string_view s) noexcept {
    while (!s.empty() &&
           (s.front() == ' ' || s.front() == '\t' || s.front() == '\r' || s.front() == '\n')) {
        s.remove_prefix(1);
    }
    while (!s.empty() &&
           (s.back() == ' ' || s.back() == '\t' || s.back() == '\r' || s.back() == '\n')) {
        s.remove_suffix(1);
    }
    return s;
}

bool ParseU64(std::string_view s, std::uint64_t& out) noexcept {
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

bool ParseU32(std::string_view s, std::uint32_t& out) noexcept {
    std::uint64_t v = 0;
    if (!ParseU64(s, v) || v > 0xFFFFFFFFULL) return false;
    out = static_cast<std::uint32_t>(v);
    return true;
}

bool ParseRecord(std::string_view text, ControlState& out) noexcept {
    out = ControlState{};
    bool first_line = true;
    std::size_t pos = 0;
    while (pos <= text.size()) {
        const std::size_t nl = text.find('\n', pos);
        const std::string_view raw =
            (nl == std::string_view::npos) ? text.substr(pos) : text.substr(pos, nl - pos);
        const std::string_view line = TrimAscii(raw);
        if (first_line) {
            first_line = false;
            if (line != "flat3d-live 1") return false;
            out.header_ok = true;
        } else if (!line.empty()) {
            const std::size_t tab = line.find('\t');
            if (tab != std::string_view::npos) {
                const std::string_view key = line.substr(0, tab);
                const std::string_view val = TrimAscii(line.substr(tab + 1));
                if (key == "depth") {
                    std::uint32_t d = 0;
                    if (ParseU32(val, d)) out.depth = std::min(d, kDepthMax);
                } else if (key == "stereo-3d") {
                    if (val == "0" || val == "off") out.stereo_3d = false;
                    else if (val == "1" || val == "on") out.stereo_3d = true;
                } else if (key == "sbs") {
                    if (val == "0" || val == "off") out.sbs = false;
                    else if (val == "1" || val == "on") out.sbs = true;
                } else if (key == "seq") {
                    std::uint64_t s = 0;
                    if (ParseU64(val, s)) out.seq = s;
                }
            }
        }
        if (nl == std::string_view::npos) break;
        pos = nl + 1;
    }
    return out.header_ok;
}

float ComputeScaledIpdMm(std::uint32_t depth, bool want_3d) noexcept {
    if (!want_3d) return 0.0f;
    const float scale = static_cast<float>(depth) / static_cast<float>(kDepthDefault);
    return std::clamp(g_base_ipd_mm * scale, 0.0f, g_base_ipd_mm * 2.0f);
}

void ApplyStateToRig(const ControlState& st, bool update_mode) noexcept {
    const bool want_3d = st.stereo_3d && st.sbs;
    g_current_depth.store(st.depth, std::memory_order_release);
    g_stereo_3d.store(want_3d, std::memory_order_release);

    auto& rig = GlobalRig();
    stereo::StereoParams params = rig.Params();
    params.ipd_mm = ComputeScaledIpdMm(st.depth, want_3d);
    rig.SetParams(params);
    if (update_mode && params.two_views) {
        rig.SetMode(want_3d ? stereo::DebugViewMode::StereoSbs
                            : stereo::DebugViewMode::FlatCenter);
    }
    g_applied_seq.store(st.seq, std::memory_order_release);
    g_applied_record.store(true, std::memory_order_release);
}

void WriteStateSync() noexcept {
    if (!g_path_valid) return;
    const std::size_t base_len = std::wcslen(g_control_path);
    if (base_len == 0 || base_len + 6U >= kControlPathChars) return;

    wchar_t tmp_path[kControlPathChars]{};
    std::wmemcpy(tmp_path, g_control_path, base_len);
    std::wmemcpy(tmp_path + base_len, L".tmp", 5);

    EnsureParentDirsForFile(g_control_path);

    const std::uint32_t depth = g_current_depth.load(std::memory_order_acquire);
    const bool st_3d = g_stereo_3d.load(std::memory_order_acquire);
    const std::uint64_t seq = g_applied_seq.load(std::memory_order_acquire);

    char payload[256]{};
    const int n = std::snprintf(
        payload, sizeof(payload),
        "flat3d-live 1\ndepth\t%u\nstereo-3d\t%u\nsbs\t1\nseq\t%llu\n",
        depth, st_3d ? 1U : 0U, static_cast<unsigned long long>(seq));
    if (n <= 0 || static_cast<std::size_t>(n) >= sizeof(payload)) return;

    HANDLE h = CreateFileW(tmp_path, GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS,
                           FILE_ATTRIBUTE_NORMAL, nullptr);
    if (h == INVALID_HANDLE_VALUE) return;

    DWORD written = 0;
    const BOOL ok = WriteFile(h, payload, static_cast<DWORD>(n), &written, nullptr);
    CloseHandle(h);
    if (!ok || written != static_cast<DWORD>(n)) {
        DeleteFileW(tmp_path);
        return;
    }
    if (!MoveFileExW(tmp_path, g_control_path, MOVEFILE_REPLACE_EXISTING)) {
        DeleteFileW(tmp_path);
    }
}

DWORD WINAPI WriteBackWorker(LPVOID) noexcept {
    while (g_write_dirty.exchange(false, std::memory_order_acq_rel)) {
        WriteStateSync();
    }
    g_write_worker_running.store(false, std::memory_order_release);
    if (g_write_dirty.exchange(false, std::memory_order_acq_rel)) {
        WriteStateSync();
    }
    return 0;
}

void ScheduleWriteBack() noexcept {
    if (!g_path_valid) return;
    g_write_dirty.store(true, std::memory_order_release);
    if (!g_write_worker_running.exchange(true, std::memory_order_acq_rel)) {
        if (!QueueUserWorkItem(&WriteBackWorker, nullptr, WT_EXECUTEDEFAULT)) {
            g_write_worker_running.store(false, std::memory_order_release);
            g_write_dirty.store(false, std::memory_order_release);
            WriteStateSync();
        }
    }
}

}  // namespace

void InitFromEnvironment(float base_ipd_mm) noexcept {
    g_base_ipd_mm = std::clamp(base_ipd_mm, 40.0f, 85.0f);
    const DWORD path_len =
        GetEnvironmentVariableW(L"FLAT3D_LIVE_CONTROL", g_control_path, kControlPathChars);
    if (path_len > 0 && path_len < kControlPathChars) {
        g_path_valid = true;
    } else if (BuildWineFallbackPath(L"XDG_DATA_HOME", kFallbackRelXdg) ||
               BuildWineFallbackPath(L"HOME", kFallbackRelHome)) {
        g_path_valid = true;
    } else {
        g_path_valid = false;
    }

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
        if (ascii && ParseU32(std::string_view(narrow, n), parsed)) {
            launch_depth = std::min(parsed, kDepthMax);
        }
    }

    ControlState init_st{};
    init_st.depth = launch_depth;
    init_st.header_ok = true;
    ApplyStateToRig(init_st, false);
    g_applied_record.store(false, std::memory_order_release);

    Log("live: control=%d saved_depth=%u effective_ipd_mm=%.2f (M41)",
        g_path_valid ? 1 : 0, launch_depth,
        static_cast<double>(GlobalRig().Params().ipd_mm));
}

void Poll() noexcept {
    if (!g_path_valid) return;
    const std::uint64_t now_ms = GetTickCount64();
    if (g_polled_once.load(std::memory_order_acquire)) {
        const std::uint64_t prev_ms = g_last_poll_ms.load(std::memory_order_acquire);
        if (now_ms - prev_ms < kPollIntervalMs) return;
    }
    g_last_poll_ms.store(now_ms, std::memory_order_release);
    g_polled_once.store(true, std::memory_order_release);

    HANDLE h = CreateFileW(g_control_path, GENERIC_READ,
                           FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr,
                           OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (h == INVALID_HANDLE_VALUE) return;

    char buf[kReadBufferBytes]{};
    DWORD bytes_read = 0;
    const BOOL ok = ReadFile(h, buf, kReadBufferBytes - 1U, &bytes_read, nullptr);
    CloseHandle(h);
    if (!ok || bytes_read == 0) return;

    ControlState st{};
    if (!ParseRecord(std::string_view(buf, bytes_read), st)) return;

    const bool had_record = g_applied_record.load(std::memory_order_acquire);
    const std::uint64_t cur_seq = g_applied_seq.load(std::memory_order_acquire);
    if (!had_record || st.seq > cur_seq) {
        ApplyStateToRig(st, true);
        Log("live: seq=%llu depth=%u stereo_3d=%d sbs=%d ipd_mm=%.2f mode=%s",
            static_cast<unsigned long long>(st.seq), st.depth, st.stereo_3d ? 1 : 0,
            st.sbs ? 1 : 0, static_cast<double>(GlobalRig().Params().ipd_mm),
            stereo::DebugViewModeName(GlobalRig().Mode()));
    }
}

void OnHotkeyStereoToggle(bool stereo_3d) noexcept {
    const std::uint32_t depth = g_current_depth.load(std::memory_order_acquire);
    g_stereo_3d.store(stereo_3d, std::memory_order_release);

    auto& rig = GlobalRig();
    stereo::StereoParams params = rig.Params();
    params.ipd_mm = ComputeScaledIpdMm(depth, stereo_3d);
    rig.SetParams(params);

    const std::uint64_t next_seq = g_applied_seq.fetch_add(1, std::memory_order_acq_rel) + 1U;
    g_applied_record.store(true, std::memory_order_release);
    ScheduleWriteBack();
    Log("live: F8 write-back seq=%llu stereo_3d=%d depth=%u ipd_mm=%.2f",
        static_cast<unsigned long long>(next_seq), stereo_3d ? 1 : 0, depth,
        static_cast<double>(params.ipd_mm));
}

}  // namespace ds2sbs::live
