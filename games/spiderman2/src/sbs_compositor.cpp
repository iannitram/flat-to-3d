/**
 * @file sbs_compositor.cpp
 * @brief Direct3D 12 `IDXGISwapChain::Present` `3840x1080` Full-SBS backbuffer compositor,
 *        Halton(2,3) temporal history blend, and `1920x1080` borderless window aspect spoofer.
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Provenance & Credits:
 * - AndrewGaspar/threshold @ 4eb9c5b022dad251869c64a4b90aef1ba4e1ebac (MIT, Andrew Gaspar):
 *   D3D12 command-list ring + `CopyTextureRegion` `[0..1920)` / `[1920..3840)` swapchain placement
 *   (`gpu.cpp`) and `WM_SIZE` / mouse-coordinate `1920x1080` window aspect spoofing (`window.cpp`).
 * - howesjamie5-code/SM2VR @ f5f99d102224ce16fe8d6cd281f20b3aed3a965d (GPL-3.0, based on SpidyVR):
 *   Proton-compatible hidden-window D3D12 swapchain vtable discovery (`render_probe.cpp`) and
 *   command-list barrier state tracking (`eye_capture.cpp`).
 * - lecutis7of9/HEROVR @ 5d0fc4f78cc604095073ad359789a22977a298e9 (v0.0.83, GPL-3.0):
 *   zero-RVA 88% temporal history accumulation (`eye_taa.hpp`).
 */

#include "sm2sbs/sbs_compositor.hpp"
#include "sm2sbs/detour.hpp"
#include "sm2sbs/live_control.hpp"
#include "sm2sbs/stereo_math.hpp"

#include <d3dcompiler.h>
#include <wrl/client.h>
#include <algorithm>
#include <array>
#include <atomic>
#include <cstdio>
#include <cstring>
#include <filesystem>

namespace sm2sbs {
namespace {

using Microsoft::WRL::ComPtr;

using PresentFn = HRESULT(STDMETHODCALLTYPE*)(IDXGISwapChain*, UINT, UINT);
using ExecuteFn = void(STDMETHODCALLTYPE*)(ID3D12CommandQueue*, UINT, ID3D12CommandList* const*);
using BarrierFn = void(STDMETHODCALLTYPE*)(ID3D12GraphicsCommandList*, UINT, const D3D12_RESOURCE_BARRIER*);
using ClResetFn = HRESULT(STDMETHODCALLTYPE*)(
    ID3D12GraphicsCommandList*, ID3D12CommandAllocator*, ID3D12PipelineState*);
using DrawInstancedFn = void(STDMETHODCALLTYPE*)(
    ID3D12GraphicsCommandList*, UINT, UINT, UINT, UINT);
using DrawIndexedInstancedFn = void(STDMETHODCALLTYPE*)(
    ID3D12GraphicsCommandList*, UINT, UINT, UINT, INT, UINT);
using ClearRtvFn = void(STDMETHODCALLTYPE*)(
    ID3D12GraphicsCommandList*, D3D12_CPU_DESCRIPTOR_HANDLE, const FLOAT[4], UINT, const D3D12_RECT*);

PresentFn g_orig_present = nullptr;
ExecuteFn g_orig_execute = nullptr;
BarrierFn g_orig_barrier = nullptr;
ClResetFn g_orig_cl_reset = nullptr;
DrawInstancedFn g_orig_draw_instanced = nullptr;
DrawIndexedInstancedFn g_orig_draw_indexed_instanced = nullptr;
ClearRtvFn g_orig_clear_rtv = nullptr;

Config g_cfg{};
uintptr_t g_game_base = 0;
size_t g_game_size = 0;
std::atomic<bool> g_active{false};
std::atomic<bool> g_auto_2d_mode{true};
std::atomic<bool> g_force_2d{false};
// F8 / Back+LB cycles auto -> force-2D -> force-3D -> auto. Force-3D overrides auto-2D (the map camera
// and the pre-movement opening), to compare 3D against the game's own 2D on any screen.
std::atomic<bool> g_force_3d{false};
std::atomic<bool> g_prev_toggle_down{false};
std::atomic<bool> g_bb_full_sbs{true};
std::atomic<bool> g_primary_rested{false};
std::atomic<uint64_t> g_latest_pair_frame{0};
std::atomic<uint64_t> g_composited_frames{0};

struct Flat3dXInputState {
    DWORD dwPacketNumber;
    WORD wButtons;
    BYTE bLeftTrigger;
    BYTE bRightTrigger;
    SHORT sThumbLX;
    SHORT sThumbLY;
    SHORT sThumbRX;
    SHORT sThumbRY;
};
using XInputGetStateFn = DWORD(WINAPI*)(DWORD, Flat3dXInputState*);

XInputGetStateFn resolve_xinput_get_state() noexcept {
    static std::atomic<bool> probed{false};
    static XInputGetStateFn fn = nullptr;
    if (!probed.exchange(true, std::memory_order_acq_rel)) {
        static constexpr const wchar_t* kDlls[] = {
            L"xinput1_4.dll",
            L"xinput1_3.dll",
            L"xinput9_1_0.dll",
        };
        for (const wchar_t* name : kDlls) {
            if (HMODULE mod = LoadLibraryW(name)) {
                if (auto p = reinterpret_cast<XInputGetStateFn>(GetProcAddress(mod, "XInputGetState"))) {
                    fn = p;
                    Logger::instance().write("[flat3d-sm2] xinput loaded for gamepad Back+LB toggle");
                    break;
                }
            }
        }
    }
    return fn;
}

struct Flat3dJoyInfoEx {
    DWORD dwSize;
    DWORD dwFlags;
    DWORD dwXpos;
    DWORD dwYpos;
    DWORD dwZpos;
    DWORD dwRpos;
    DWORD dwUpos;
    DWORD dwVpos;
    DWORD dwButtons;
    DWORD dwButtonNumber;
    DWORD dwPOV;
    DWORD dwReserved1;
    DWORD dwReserved2;
};
using JoyGetPosExFn = UINT(WINAPI*)(UINT, Flat3dJoyInfoEx*);

JoyGetPosExFn resolve_joy_get_pos_ex() noexcept {
    static std::atomic<bool> probed{false};
    static JoyGetPosExFn fn = nullptr;
    if (!probed.exchange(true, std::memory_order_acq_rel)) {
        if (HMODULE mod = LoadLibraryW(L"winmm.dll")) {
            fn = reinterpret_cast<JoyGetPosExFn>(GetProcAddress(mod, "joyGetPosEx"));
        }
    }
    return fn;
}

bool is_gamepad_2d_combo_down() noexcept {
    static std::atomic<bool> logged_api{false};
    if (auto fn = resolve_xinput_get_state()) {
        constexpr WORD kBackLb = 0x0020 | 0x0100; // XINPUT_GAMEPAD_BACK | XINPUT_GAMEPAD_LEFT_SHOULDER
        for (DWORD slot = 0; slot < 4; ++slot) {
            Flat3dXInputState st{};
            if (fn(slot, &st) == ERROR_SUCCESS) {
                if (!logged_api.exchange(true, std::memory_order_relaxed)) {
                    Logger::instance().write("[flat3d-sm2] gamepad poll: XInput active on slot %lu",
                                             static_cast<unsigned long>(slot));
                }
                if ((st.wButtons & kBackLb) == kBackLb) {
                    return true;
                }
            }
        }
    }
    if (auto joy_fn = resolve_joy_get_pos_ex()) {
        constexpr DWORD kJoyReturnButtons = 0x00000080u;
        constexpr DWORD kJoyBackLb = (1u << 4) | (1u << 6); // LB (btn 5) + Back/View (btn 7)
        for (UINT id = 0; id < 4; ++id) {
            Flat3dJoyInfoEx ji{};
            ji.dwSize = sizeof(ji);
            ji.dwFlags = kJoyReturnButtons;
            if (joy_fn(id, &ji) == 0) {
                if (!logged_api.exchange(true, std::memory_order_relaxed)) {
                    Logger::instance().write("[flat3d-sm2] gamepad poll: winmm joyGetPosEx active on id %u", id);
                }
                if ((ji.dwButtons & kJoyBackLb) == kJoyBackLb) {
                    return true;
                }
            }
        }
    }
    return false;
}

ComPtr<ID3D12Resource> g_menu_copy_tex;
uint32_t g_menu_copy_w = 0;
uint32_t g_menu_copy_h = 0;
DXGI_FORMAT g_menu_copy_fmt = DXGI_FORMAT_UNKNOWN;

bool ensure_menu_copy_tex(ID3D12Device* dev, uint32_t w, uint32_t h, DXGI_FORMAT fmt) noexcept {
    if (g_menu_copy_tex && g_menu_copy_w == w && g_menu_copy_h == h && g_menu_copy_fmt == fmt) {
        return true;
    }
    D3D12_HEAP_PROPERTIES hp{};
    hp.Type = D3D12_HEAP_TYPE_DEFAULT;
    D3D12_RESOURCE_DESC rd{};
    rd.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D;
    rd.Width = w;
    rd.Height = h;
    rd.DepthOrArraySize = 1;
    rd.MipLevels = 1;
    rd.Format = fmt;
    rd.SampleDesc.Count = 1;
    rd.Layout = D3D12_TEXTURE_LAYOUT_UNKNOWN;
    rd.Flags = D3D12_RESOURCE_FLAG_NONE;
    g_menu_copy_tex.Reset();
    if (FAILED(dev->CreateCommittedResource(
            &hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_COPY_DEST,
            nullptr, IID_PPV_ARGS(&g_menu_copy_tex)))) {
        return false;
    }
    g_menu_copy_w = w;
    g_menu_copy_h = h;
    g_menu_copy_fmt = fmt;
    return true;
}

void copy_subrect(
    ID3D12GraphicsCommandList* cl,
    ID3D12Resource* dst,
    UINT dst_x,
    UINT dst_y,
    ID3D12Resource* src,
    UINT src_x,
    UINT src_y,
    UINT w,
    UINT h) noexcept {
    D3D12_TEXTURE_COPY_LOCATION d{}, s{};
    d.pResource = dst;
    d.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    d.SubresourceIndex = 0;
    s.pResource = src;
    s.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    s.SubresourceIndex = 0;
    D3D12_BOX box{src_x, src_y, 0u, src_x + w, src_y + h, 1u};
    cl->CopyTextureRegion(&d, dst_x, dst_y, 0, &s, &box);
}

SRWLOCK g_gpu_lock = SRWLOCK_INIT;
std::atomic<bool> g_queue_captured{false};
ID3D12Device* g_device = nullptr;
ID3D12CommandQueue* g_direct_queue = nullptr;
ComPtr<ID3D12Resource> g_eye_tex[2]{};
D3D12_RESOURCE_STATES g_eye_state[2]{
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
};
bool g_eye_state_known[2]{false, false};

ComPtr<ID3D12Resource> g_coherent_ui_tex;
ComPtr<ID3D12Resource> g_ui_tex;
D3D12_RESOURCE_STATES g_ui_state = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
bool g_ui_state_known = false;
uint64_t g_ui_last_touch_frame = 0;
ComPtr<ID3D12Resource> g_mono_tex;
D3D12_RESOURCE_STATES g_mono_state = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
uint64_t g_mono_last_touch_frame = 0;

std::atomic<ID3D12Resource*> g_eye_ptr[2]{nullptr, nullptr};
std::atomic<D3D12_RESOURCE_STATES> g_eye_state_a[2]{
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
};
std::atomic<bool> g_eye_state_known_a[2]{false, false};
std::atomic<ID3D12Resource*> g_coherent_ui_ptr{nullptr};
std::atomic<ID3D12Resource*> g_ui_ptr{nullptr};
std::atomic<D3D12_RESOURCE_STATES> g_ui_state_a{D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE};
std::atomic<bool> g_ui_state_known_a{false};
std::atomic<uint64_t> g_ui_touch_a{0};
std::atomic<ID3D12Resource*> g_mono_ptr{nullptr};
std::atomic<D3D12_RESOURCE_STATES> g_mono_state_a{D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE};
std::atomic<uint64_t> g_mono_touch_a{0};
std::atomic<bool> g_all_tracked{false};
bool g_coherent_diag_logged = false;

// Lock-free per-command-list draw counter + pre-clear Coherent UI GPU snapshot (#552).
// Live probe #1 proved Coherent Renoir renders into 3 triple-buffered 1920x1080 RGBA8 render targets
// transitioning RENDER_TARGET -> GENERIC_READ (0xac3), and ClearRenderTarget wipes them to (0,0,0,0)
// after ToneMap(eye[1]) and before IDXGISwapChain::Present. Snapshotting via CopyResource on the
// RENDER_TARGET -> GENERIC_READ transition when draws_since_clear > 0 preserves the live UI frame.
struct ClDrawSlot {
    std::atomic<ID3D12GraphicsCommandList*> cl{nullptr};
    std::atomic<uint32_t> indexed_draws{0};
    std::atomic<uint32_t> instanced_draws{0};
};
constexpr size_t kClTrackSlots = 256;
ClDrawSlot g_cl_slots[kClTrackSlots]{};

ClDrawSlot* find_or_insert_cl_slot(ID3D12GraphicsCommandList* cl) noexcept {
    if (!cl) return nullptr;
    const size_t base = (reinterpret_cast<uintptr_t>(cl) >> 5) & (kClTrackSlots - 1u);
    for (size_t step = 0; step < 32; ++step) {
        ClDrawSlot& slot = g_cl_slots[(base + step) & (kClTrackSlots - 1u)];
        ID3D12GraphicsCommandList* cur = slot.cl.load(std::memory_order_acquire);
        if (cur == cl) {
            return &slot;
        }
        if (cur == nullptr) {
            ID3D12GraphicsCommandList* expected = nullptr;
            if (slot.cl.compare_exchange_strong(
                    expected, cl, std::memory_order_acq_rel, std::memory_order_acquire)) {
                return &slot;
            }
            if (expected == cl) {
                return &slot;
            }
        }
    }
    return nullptr;
}

SRWLOCK g_snap_lock = SRWLOCK_INIT;
ComPtr<ID3D12Resource> g_ui_snap_tex;
uint32_t g_ui_snap_w = 0;
uint32_t g_ui_snap_h = 0;
DXGI_FORMAT g_ui_snap_fmt = DXGI_FORMAT_UNKNOWN;
std::atomic<uint64_t> g_ui_snap_frame{0};
std::atomic<uint64_t> g_ui_snap_count{0};
std::atomic<ID3D12Resource*> g_ui_snap_last_src{nullptr};
std::atomic<ID3D12Resource*> g_ui_snap_rejected{nullptr};
std::atomic<bool> g_ui_snap_verified_a{false};
bool g_ui_snap_verified = false;
uint64_t g_menu_2d_enter_frame = 0;
bool g_prev_menu_2d = true;

struct ReacquireCand {
    ComPtr<ID3D12Resource> res;
    D3D12_RESOURCE_STATES state{D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE};
    uint32_t width{0};
    uint32_t height{0};
    DXGI_FORMAT fmt{DXGI_FORMAT_UNKNOWN};
    uint64_t last_rt_seq{0};
    bool saw_coherent_generic{false};
    bool saw_mono_psr{false};
};
bool g_reacquire_ui = false;
bool g_reacquire_was_stale = false;
uint64_t g_reacquire_start_frame = 0;
uint64_t g_barrier_seq = 0;
ReacquireCand g_reacquire_cands[16]{};
size_t g_reacquire_count = 0;
bool g_ui_validated = false;
bool g_ui_is_root = false;

std::atomic<bool> g_prev_probe_down{false};
std::atomic<bool> g_probe_active_a{false};
bool g_probe_active = false;
uint64_t g_probe_start_frame = 0;
uint32_t g_probe_seq = 0;
ReacquireCand g_probe_cands[16]{};
size_t g_probe_count = 0;

bool is_rgba8_like_fmt(DXGI_FORMAT fmt) noexcept {
    switch (fmt) {
    case DXGI_FORMAT_R8G8B8A8_TYPELESS:
    case DXGI_FORMAT_R8G8B8A8_UNORM:
    case DXGI_FORMAT_R8G8B8A8_UNORM_SRGB:
    case DXGI_FORMAT_B8G8R8A8_TYPELESS:
    case DXGI_FORMAT_B8G8R8A8_UNORM:
    case DXGI_FORMAT_B8G8R8A8_UNORM_SRGB:
        return true;
    default:
        return false;
    }
}

bool is_bgra_fmt(DXGI_FORMAT fmt) noexcept {
    return fmt == DXGI_FORMAT_B8G8R8A8_TYPELESS ||
           fmt == DXGI_FORMAT_B8G8R8A8_UNORM ||
           fmt == DXGI_FORMAT_B8G8R8A8_UNORM_SRGB;
}

std::filesystem::path probe_output_dir() noexcept {
    wchar_t env_buf[1024]{};
    const DWORD env_len = GetEnvironmentVariableW(L"FLAT3D_SM2_LOG", env_buf, 1024);
    if (env_len > 0 && env_len < 1024) {
        std::filesystem::path p(env_buf);
        if (p.has_parent_path()) {
            return p.parent_path();
        }
    }
    std::error_code ec;
    return std::filesystem::current_path(ec);
}

void write_probe_bmp(
    const std::filesystem::path& path,
    const uint8_t* px_base,
    UINT row_pitch,
    uint32_t src_w,
    uint32_t src_h,
    bool bgra) noexcept {
    const uint32_t dst_w = (src_w > 2048) ? 960u : 480u;
    const uint32_t dst_h = 270u;
    const uint32_t dst_stride = ((dst_w * 3u) + 3u) & ~3u;
    const uint32_t img_bytes = dst_stride * dst_h;
    const uint32_t file_bytes = 54u + img_bytes;

    uint8_t hdr[54]{};
    hdr[0] = 'B';
    hdr[1] = 'M';
    std::memcpy(hdr + 2, &file_bytes, 4);
    const uint32_t off_bits = 54u;
    std::memcpy(hdr + 10, &off_bits, 4);
    const uint32_t dib_sz = 40u;
    std::memcpy(hdr + 14, &dib_sz, 4);
    const int32_t bw = static_cast<int32_t>(dst_w);
    const int32_t bh = -static_cast<int32_t>(dst_h); // top-down
    std::memcpy(hdr + 18, &bw, 4);
    std::memcpy(hdr + 22, &bh, 4);
    const uint16_t planes = 1;
    const uint16_t bpp = 24;
    std::memcpy(hdr + 26, &planes, 2);
    std::memcpy(hdr + 28, &bpp, 2);
    std::memcpy(hdr + 34, &img_bytes, 4);

    FILE* f = _wfopen(path.c_str(), L"wb");
    if (!f) {
        return;
    }
    std::fwrite(hdr, 1, sizeof(hdr), f);
    std::vector<uint8_t> line(dst_stride, 0);
    for (uint32_t dy = 0; dy < dst_h; ++dy) {
        const uint32_t sy = (dy * src_h) / dst_h;
        const uint8_t* srow = px_base + static_cast<size_t>(sy) * row_pitch;
        for (uint32_t dx = 0; dx < dst_w; ++dx) {
            const uint32_t sx = (dx * src_w) / dst_w;
            const uint8_t c0 = srow[sx * 4 + 0];
            const uint8_t c1 = srow[sx * 4 + 1];
            const uint8_t c2 = srow[sx * 4 + 2];
            line[dx * 3 + 0] = bgra ? c0 : c2; // B
            line[dx * 3 + 1] = c1;             // G
            line[dx * 3 + 2] = bgra ? c2 : c0; // R
        }
        std::fwrite(line.data(), 1, dst_stride, f);
    }
    std::fclose(f);
}

inline void refresh_all_tracked() noexcept {
    const bool ready =
        !g_reacquire_ui &&
        g_eye_ptr[0].load(std::memory_order_relaxed) != nullptr &&
        g_eye_ptr[1].load(std::memory_order_relaxed) != nullptr &&
        g_ui_ptr.load(std::memory_order_relaxed) != nullptr &&
        g_mono_ptr.load(std::memory_order_relaxed) != nullptr;
    g_all_tracked.store(ready, std::memory_order_release);
}

DXGI_FORMAT unorm_view_format(DXGI_FORMAT fmt) noexcept {
    switch (fmt) {
    case DXGI_FORMAT_R8G8B8A8_TYPELESS:
    case DXGI_FORMAT_R8G8B8A8_UNORM_SRGB:
        return DXGI_FORMAT_R8G8B8A8_UNORM;
    case DXGI_FORMAT_B8G8R8A8_TYPELESS:
    case DXGI_FORMAT_B8G8R8A8_UNORM_SRGB:
        return DXGI_FORMAT_B8G8R8A8_UNORM;
    default:
        return fmt;
    }
}

struct UiBlendPass {
    ComPtr<ID3D12RootSignature> root_sig;
    ComPtr<ID3D12PipelineState> pso_fast;
    ComPtr<ID3D12PipelineState> pso_fast_no_ui;
    ComPtr<ID3D12PipelineState> pso_fxaa;
    ComPtr<ID3D12PipelineState> pso_fxaa_no_ui;
    ComPtr<ID3D12DescriptorHeap> rtv_heap;
    ComPtr<ID3D12DescriptorHeap> srv_heap;
    UINT rtv_inc{0};
    UINT srv_inc{0};
    ID3D12Resource* rtv_bb[4]{};
    ID3D12Resource* cached_eye0{nullptr};
    ID3D12Resource* cached_eye1{nullptr};
    ID3D12Resource* cached_ui{nullptr};
    DXGI_FORMAT rtv_fmt{DXGI_FORMAT_UNKNOWN};
    bool cached_valid{false};
    bool ready{false};
    bool failed{false};

    void reset() noexcept {
        pso_fast.Reset();
        pso_fast_no_ui.Reset();
        pso_fxaa.Reset();
        pso_fxaa_no_ui.Reset();
        root_sig.Reset();
        rtv_heap.Reset();
        srv_heap.Reset();
        for (auto& p : rtv_bb) p = nullptr;
        cached_eye0 = nullptr;
        cached_eye1 = nullptr;
        cached_ui = nullptr;
        cached_valid = false;
        rtv_fmt = DXGI_FORMAT_UNKNOWN;
        ready = false;
        failed = false;
    }

    bool ensure(ID3D12Device* dev, DXGI_FORMAT bb_fmt) noexcept {
        const DXGI_FORMAT target_fmt = unorm_view_format(bb_fmt);
        if (ready && rtv_fmt == target_fmt) {
            return true;
        }
        if (failed && rtv_fmt == target_fmt) {
            return false;
        }
        reset();
        rtv_fmt = target_fmt;

        static constexpr const char kHlsl[] =
            "struct VSOut { float4 pos : SV_Position; float2 uv : TEXCOORD0; };\n"
            "VSOut vs_main(uint id : SV_VertexID) {\n"
            "    VSOut o;\n"
            "    float2 uv = float2((id << 1) & 2, id & 2);\n"
            "    o.pos = float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);\n"
            "    o.uv = uv;\n"
            "    return o;\n"
            "}\n"
            "Texture2D<float4> eye_tex : register(t0);\n"
            "Texture2D<float4> ui_tex  : register(t1);\n"
            "SamplerState samp_lin : register(s0);\n"
            "SamplerState samp_pt  : register(s1);\n"
            "float fxaa_luma(float3 rgb) { return dot(rgb, float3(0.299, 0.587, 0.114)); }\n"
            "float3 fxaa311(float2 uv, float2 rcp) {\n"
            "    float3 rgbM = eye_tex.SampleLevel(samp_lin, uv, 0).rgb;\n"
            "    float lumaM = fxaa_luma(rgbM);\n"
            "    float lumaN = fxaa_luma(eye_tex.SampleLevel(samp_lin, uv + float2(0.0, -rcp.y), 0).rgb);\n"
            "    float lumaS = fxaa_luma(eye_tex.SampleLevel(samp_lin, uv + float2(0.0,  rcp.y), 0).rgb);\n"
            "    float lumaW = fxaa_luma(eye_tex.SampleLevel(samp_lin, uv + float2(-rcp.x, 0.0), 0).rgb);\n"
            "    float lumaE = fxaa_luma(eye_tex.SampleLevel(samp_lin, uv + float2( rcp.x, 0.0), 0).rgb);\n"
            "    float rangeMax = max(max(lumaN, lumaS), max(max(lumaW, lumaE), lumaM));\n"
            "    float rangeMin = min(min(lumaN, lumaS), min(min(lumaW, lumaE), lumaM));\n"
            "    float range = rangeMax - rangeMin;\n"
            "    if (range < max(0.0625, rangeMax * 0.125)) return rgbM;\n"
            "    float lumaNW = fxaa_luma(eye_tex.SampleLevel(samp_lin, uv + float2(-rcp.x, -rcp.y), 0).rgb);\n"
            "    float lumaNE = fxaa_luma(eye_tex.SampleLevel(samp_lin, uv + float2( rcp.x, -rcp.y), 0).rgb);\n"
            "    float lumaSW = fxaa_luma(eye_tex.SampleLevel(samp_lin, uv + float2(-rcp.x,  rcp.y), 0).rgb);\n"
            "    float lumaSE = fxaa_luma(eye_tex.SampleLevel(samp_lin, uv + float2( rcp.x,  rcp.y), 0).rgb);\n"
            "    float lumaNS = lumaN + lumaS;\n"
            "    float lumaWE = lumaW + lumaE;\n"
            "    float subpixRcpRange = 1.0 / range;\n"
            "    float subpixNSWE = lumaNS + lumaWE;\n"
            "    float edgeHorz1 = (-2.0 * lumaM) + lumaNS;\n"
            "    float edgeVert1 = (-2.0 * lumaM) + lumaWE;\n"
            "    float lumaNESE = lumaNE + lumaSE;\n"
            "    float lumaNWNE = lumaNW + lumaNE;\n"
            "    float edgeHorz2 = (-2.0 * lumaE) + lumaNESE;\n"
            "    float edgeVert2 = (-2.0 * lumaN) + lumaNWNE;\n"
            "    float lumaNWSW = lumaNW + lumaSW;\n"
            "    float lumaSWSE = lumaSW + lumaSE;\n"
            "    float edgeHorz4 = (abs(edgeHorz1) * 2.0) + abs(edgeHorz2);\n"
            "    float edgeVert4 = (abs(edgeVert1) * 2.0) + abs(edgeVert2);\n"
            "    float edgeHorz3 = (-2.0 * lumaW) + lumaNWSW;\n"
            "    float edgeVert3 = (-2.0 * lumaS) + lumaSWSE;\n"
            "    float edgeHorz = abs(edgeHorz3) + edgeHorz4;\n"
            "    float edgeVert = abs(edgeVert3) + edgeVert4;\n"
            "    float subpixNWSWNESE = lumaNWSW + lumaNESE;\n"
            "    float lengthSign = rcp.x;\n"
            "    bool horzSpan = edgeHorz >= edgeVert;\n"
            "    float subpixA = subpixNSWE * 2.0 + subpixNWSWNESE;\n"
            "    if (!horzSpan) lumaN = lumaW;\n"
            "    if (!horzSpan) lumaS = lumaE;\n"
            "    if (horzSpan) lengthSign = rcp.y;\n"
            "    float subpixB = (subpixA * (1.0 / 12.0)) - lumaM;\n"
            "    float gradientN = lumaN - lumaM;\n"
            "    float gradientS = lumaS - lumaM;\n"
            "    float lumaNN = lumaN + lumaM;\n"
            "    float lumaSS = lumaS + lumaM;\n"
            "    bool pairN = abs(gradientN) >= abs(gradientS);\n"
            "    float gradient = max(abs(gradientN), abs(gradientS));\n"
            "    if (pairN) lengthSign = -lengthSign;\n"
            "    float subpixC = saturate(abs(subpixB) * subpixRcpRange);\n"
            "    float2 posB = uv;\n"
            "    float2 offNP = horzSpan ? float2(rcp.x, 0.0) : float2(0.0, rcp.y);\n"
            "    if (!horzSpan) posB.x += lengthSign * 0.5;\n"
            "    if ( horzSpan) posB.y += lengthSign * 0.5;\n"
            "    float2 posN = posB - offNP;\n"
            "    float2 posP = posB + offNP;\n"
            "    float subpixD = ((-2.0) * subpixC) + 3.0;\n"
            "    float lumaEndN = fxaa_luma(eye_tex.SampleLevel(samp_lin, posN, 0).rgb);\n"
            "    float subpixE = subpixC * subpixC;\n"
            "    float lumaEndP = fxaa_luma(eye_tex.SampleLevel(samp_lin, posP, 0).rgb);\n"
            "    if (!pairN) lumaNN = lumaSS;\n"
            "    float gradientScaled = gradient * 0.25;\n"
            "    float lumaMM = lumaM - lumaNN * 0.5;\n"
            "    float subpixF = subpixD * subpixE;\n"
            "    bool lumaMLTZero = lumaMM < 0.0;\n"
            "    lumaEndN -= lumaNN * 0.5;\n"
            "    lumaEndP -= lumaNN * 0.5;\n"
            "    bool doneN = abs(lumaEndN) >= gradientScaled;\n"
            "    bool doneP = abs(lumaEndP) >= gradientScaled;\n"
            "    if (!doneN) posN -= offNP * 1.5;\n"
            "    bool doneNP = (!doneN) || (!doneP);\n"
            "    if (!doneP) posP += offNP * 1.5;\n"
            "    static const float kSteps[10] = { 2.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0, 4.0, 8.0 };\n"
            "    [unroll] for (int s = 0; s < 10; ++s) {\n"
            "        if (!doneNP) break;\n"
            "        if (!doneN) lumaEndN = fxaa_luma(eye_tex.SampleLevel(samp_lin, posN, 0).rgb) - lumaNN * 0.5;\n"
            "        if (!doneP) lumaEndP = fxaa_luma(eye_tex.SampleLevel(samp_lin, posP, 0).rgb) - lumaNN * 0.5;\n"
            "        doneN = abs(lumaEndN) >= gradientScaled;\n"
            "        doneP = abs(lumaEndP) >= gradientScaled;\n"
            "        if (!doneN) posN -= offNP * kSteps[s];\n"
            "        doneNP = (!doneN) || (!doneP);\n"
            "        if (!doneP) posP += offNP * kSteps[s];\n"
            "    }\n"
            "    float dstN = horzSpan ? (uv.x - posN.x) : (uv.y - posN.y);\n"
            "    float dstP = horzSpan ? (posP.x - uv.x) : (posP.y - uv.y);\n"
            "    bool goodSpanN = (lumaEndN < 0.0) != lumaMLTZero;\n"
            "    float spanLength = dstP + dstN;\n"
            "    bool goodSpanP = (lumaEndP < 0.0) != lumaMLTZero;\n"
            "    float spanLengthRcp = 1.0 / max(spanLength, 1e-6);\n"
            "    bool directionN = dstN < dstP;\n"
            "    float dst = min(dstN, dstP);\n"
            "    bool goodSpan = directionN ? goodSpanN : goodSpanP;\n"
            "    float subpixG = subpixF * subpixF;\n"
            "    float pixelOffset = (dst * (-spanLengthRcp)) + 0.5;\n"
            "    float subpixH = subpixG * 0.75;\n"
            "    float pixelOffsetGood = goodSpan ? pixelOffset : 0.0;\n"
            "    float pixelOffsetSubpix = max(pixelOffsetGood, subpixH);\n"
            "    float2 posM = uv;\n"
            "    if (!horzSpan) posM.x += pixelOffsetSubpix * lengthSign;\n"
            "    if ( horzSpan) posM.y += pixelOffsetSubpix * lengthSign;\n"
            "    return eye_tex.SampleLevel(samp_lin, posM, 0).rgb;\n"
            "}\n"
            "float4 ps_fast(VSOut i) : SV_Target {\n"
            "    float3 rgb = eye_tex.SampleLevel(samp_lin, i.uv, 0).rgb;\n"
            "    float4 u = ui_tex.SampleLevel(samp_pt, i.uv, 0);\n"
            "    return float4(rgb * (1.0 - u.a) + u.rgb, 1.0);\n"
            "}\n"
            "float4 ps_fast_no_ui(VSOut i) : SV_Target {\n"
            "    return float4(eye_tex.SampleLevel(samp_lin, i.uv, 0).rgb, 1.0);\n"
            "}\n"
            "float4 ps_fxaa(VSOut i) : SV_Target {\n"
            "    uint w = 1, h = 1;\n"
            "    eye_tex.GetDimensions(w, h);\n"
            "    float3 aa_rgb = fxaa311(i.uv, float2(1.0 / max(w, 1u), 1.0 / max(h, 1u)));\n"
            "    float4 u = ui_tex.SampleLevel(samp_pt, i.uv, 0);\n"
            "    return float4(aa_rgb * (1.0 - u.a) + u.rgb, 1.0);\n"
            "}\n"
            "float4 ps_fxaa_no_ui(VSOut i) : SV_Target {\n"
            "    uint w = 1, h = 1;\n"
            "    eye_tex.GetDimensions(w, h);\n"
            "    float3 aa_rgb = fxaa311(i.uv, float2(1.0 / max(w, 1u), 1.0 / max(h, 1u)));\n"
            "    return float4(aa_rgb, 1.0);\n"
            "}\n";

        ComPtr<ID3DBlob> vs_blob, ps_fast_blob, ps_fast_noui_blob, ps_fxaa_blob, ps_fxaa_noui_blob, err_blob;
        HRESULT hr = D3DCompile(kHlsl, sizeof(kHlsl) - 1, "ui_blend.hlsl", nullptr, nullptr,
                                "vs_main", "vs_5_0", D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &vs_blob, &err_blob);
        if (FAILED(hr)) {
            Logger::instance().write("[flat3d-sm2] ui-blend: D3DCompile VS failed hr=0x%08x msg=%s",
                                     static_cast<unsigned>(hr),
                                     err_blob ? static_cast<const char*>(err_blob->GetBufferPointer()) : "");
            failed = true;
            return false;
        }
        auto compile_ps = [&](const char* entry, ComPtr<ID3DBlob>& out_blob) -> bool {
            err_blob.Reset();
            const HRESULT phr = D3DCompile(kHlsl, sizeof(kHlsl) - 1, "ui_blend.hlsl", nullptr, nullptr,
                                           entry, "ps_5_0", D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &out_blob, &err_blob);
            if (FAILED(phr)) {
                Logger::instance().write("[flat3d-sm2] ui-blend: D3DCompile %s failed hr=0x%08x msg=%s",
                                         entry, static_cast<unsigned>(phr),
                                         err_blob ? static_cast<const char*>(err_blob->GetBufferPointer()) : "");
                return false;
            }
            return true;
        };
        if (!compile_ps("ps_fast", ps_fast_blob) ||
            !compile_ps("ps_fast_no_ui", ps_fast_noui_blob) ||
            !compile_ps("ps_fxaa", ps_fxaa_blob) ||
            !compile_ps("ps_fxaa_no_ui", ps_fxaa_noui_blob)) {
            failed = true;
            return false;
        }

        D3D12_DESCRIPTOR_RANGE range{};
        range.RangeType = D3D12_DESCRIPTOR_RANGE_TYPE_SRV;
        range.NumDescriptors = 2;
        range.BaseShaderRegister = 0;
        range.OffsetInDescriptorsFromTableStart = D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND;

        D3D12_ROOT_PARAMETER param{};
        param.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE;
        param.DescriptorTable.NumDescriptorRanges = 1;
        param.DescriptorTable.pDescriptorRanges = &range;
        param.ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL;

        D3D12_STATIC_SAMPLER_DESC samps[2]{};
        samps[0].Filter = D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT;
        samps[0].AddressU = D3D12_TEXTURE_ADDRESS_MODE_CLAMP;
        samps[0].AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP;
        samps[0].AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP;
        samps[0].ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER;
        samps[0].MaxLOD = D3D12_FLOAT32_MAX;
        samps[0].ShaderRegister = 0;
        samps[0].ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL;

        samps[1] = samps[0];
        samps[1].Filter = D3D12_FILTER_MIN_MAG_MIP_POINT;
        samps[1].ShaderRegister = 1;

        D3D12_ROOT_SIGNATURE_DESC rsd{};
        rsd.NumParameters = 1;
        rsd.pParameters = &param;
        rsd.NumStaticSamplers = 2;
        rsd.pStaticSamplers = samps;
        rsd.Flags = D3D12_ROOT_SIGNATURE_FLAG_NONE;

        ComPtr<ID3DBlob> sig_blob, sig_err;
        hr = D3D12SerializeRootSignature(&rsd, D3D_ROOT_SIGNATURE_VERSION_1, &sig_blob, &sig_err);
        if (FAILED(hr)) {
            Logger::instance().write("[flat3d-sm2] ui-blend: SerializeRootSignature failed hr=0x%08x",
                                     static_cast<unsigned>(hr));
            failed = true;
            return false;
        }
        hr = dev->CreateRootSignature(0, sig_blob->GetBufferPointer(), sig_blob->GetBufferSize(),
                                      IID_PPV_ARGS(&root_sig));
        if (FAILED(hr)) {
            Logger::instance().write("[flat3d-sm2] ui-blend: CreateRootSignature failed hr=0x%08x",
                                     static_cast<unsigned>(hr));
            failed = true;
            return false;
        }

        D3D12_GRAPHICS_PIPELINE_STATE_DESC pd{};
        pd.pRootSignature = root_sig.Get();
        pd.VS = {vs_blob->GetBufferPointer(), vs_blob->GetBufferSize()};
        pd.BlendState.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL;
        pd.SampleMask = UINT_MAX;
        pd.RasterizerState.FillMode = D3D12_FILL_MODE_SOLID;
        pd.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
        pd.PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE;
        pd.NumRenderTargets = 1;
        pd.RTVFormats[0] = target_fmt;
        pd.SampleDesc.Count = 1;

        auto make_pso = [&](ID3DBlob* ps, ComPtr<ID3D12PipelineState>& out_pso) -> bool {
            pd.PS = {ps->GetBufferPointer(), ps->GetBufferSize()};
            return SUCCEEDED(dev->CreateGraphicsPipelineState(&pd, IID_PPV_ARGS(&out_pso)));
        };
        if (!make_pso(ps_fast_blob.Get(), pso_fast) ||
            !make_pso(ps_fast_noui_blob.Get(), pso_fast_no_ui) ||
            !make_pso(ps_fxaa_blob.Get(), pso_fxaa) ||
            !make_pso(ps_fxaa_noui_blob.Get(), pso_fxaa_no_ui)) {
            Logger::instance().write("[flat3d-sm2] ui-blend: CreateGraphicsPipelineState failed fmt=%u",
                                     static_cast<unsigned>(target_fmt));
            failed = true;
            return false;
        }

        D3D12_DESCRIPTOR_HEAP_DESC rtv_hd{};
        rtv_hd.NumDescriptors = 4;
        rtv_hd.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV;
        if (FAILED(dev->CreateDescriptorHeap(&rtv_hd, IID_PPV_ARGS(&rtv_heap)))) {
            failed = true;
            return false;
        }
        rtv_inc = dev->GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV);

        D3D12_DESCRIPTOR_HEAP_DESC srv_hd{};
        srv_hd.NumDescriptors = 4;
        srv_hd.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        srv_hd.Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;
        if (FAILED(dev->CreateDescriptorHeap(&srv_hd, IID_PPV_ARGS(&srv_heap)))) {
            failed = true;
            return false;
        }
        srv_inc = dev->GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        ready = true;
        Logger::instance().write("[flat3d-sm2] ui-blend pipeline ready fmt=%u fxaa=%d",
                                 static_cast<unsigned>(target_fmt),
                                 g_cfg.compositor_fxaa ? 1 : 0);
        return true;
    }
} g_ui_blend;

// 4-slot D3D12 command list ring (adapted from AndrewGaspar/threshold gpu.cpp, MIT).
struct CommandRing {
    static constexpr size_t kSlots = 4;
    ComPtr<ID3D12CommandAllocator> alloc[kSlots];
    ComPtr<ID3D12GraphicsCommandList> list[kSlots];
    uint64_t fence_val[kSlots]{};
    ComPtr<ID3D12Fence> fence;
    HANDLE event{nullptr};
    uint64_t next_fence{0};
    size_t cursor{0};
    size_t active_slot{0};
    bool ready{false};

    bool init(ID3D12Device* dev) noexcept {
        if (!dev || FAILED(dev->CreateFence(0, D3D12_FENCE_FLAG_NONE, IID_PPV_ARGS(&fence)))) {
            return false;
        }
        event = CreateEventW(nullptr, FALSE, FALSE, nullptr);
        if (!event) {
            return false;
        }
        for (size_t i = 0; i < kSlots; ++i) {
            if (FAILED(dev->CreateCommandAllocator(
                    D3D12_COMMAND_LIST_TYPE_DIRECT, IID_PPV_ARGS(&alloc[i]))) ||
                FAILED(dev->CreateCommandList(
                    0, D3D12_COMMAND_LIST_TYPE_DIRECT, alloc[i].Get(), nullptr, IID_PPV_ARGS(&list[i])))) {
                return false;
            }
            list[i]->Close();
        }
        ready = true;
        return true;
    }

    void wait(uint64_t val) noexcept {
        if (!ready || val == 0 || fence->GetCompletedValue() >= val) {
            return;
        }
        if (SUCCEEDED(fence->SetEventOnCompletion(val, event))) {
            WaitForSingleObject(event, 1000);
        }
    }

    ID3D12GraphicsCommandList* begin() noexcept {
        active_slot = cursor;
        cursor = (cursor + 1) % kSlots;
        wait(fence_val[active_slot]);
        if (FAILED(alloc[active_slot]->Reset()) ||
            FAILED(list[active_slot]->Reset(alloc[active_slot].Get(), nullptr))) {
            return nullptr;
        }
        return list[active_slot].Get();
    }

    void submit(ID3D12CommandQueue* q) noexcept {
        auto* cl = list[active_slot].Get();
        if (FAILED(cl->Close())) {
            return;
        }
        ID3D12CommandList* raw = cl;
        if (g_orig_execute) {
            g_orig_execute(q, 1, &raw);
        } else {
            q->ExecuteCommandLists(1, &raw);
        }
        const uint64_t sig = ++next_fence;
        q->Signal(fence.Get(), sig);
        fence_val[active_slot] = sig;
    }

    void drain() noexcept {
        wait(next_fence);
        if (event) {
            CloseHandle(event);
            event = nullptr;
        }
        ready = false;
    }
} g_ring;

// Optional zero-RVA Halton(2,3) temporal accumulation resources (`HEROVR` v0.0.83 `eye_taa.hpp`).
struct TemporalHistory {
    ComPtr<ID3D12Resource> accum[2];
    ComPtr<ID3D12Resource> prev[2];
    uint32_t width{};
    uint32_t height{};
    DXGI_FORMAT format{DXGI_FORMAT_UNKNOWN};
    bool seeded[2]{false, false};

    bool ensure(ID3D12Device* dev, uint32_t w, uint32_t h, DXGI_FORMAT fmt) noexcept {
        if (accum[0] && width == w && height == h && format == fmt) {
            return true;
        }
        D3D12_HEAP_PROPERTIES hp{};
        hp.Type = D3D12_HEAP_TYPE_DEFAULT;
        D3D12_RESOURCE_DESC rd{};
        rd.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D;
        rd.Width = w;
        rd.Height = h;
        rd.DepthOrArraySize = 1;
        rd.MipLevels = 1;
        rd.Format = fmt;
        rd.SampleDesc.Count = 1;
        rd.Layout = D3D12_TEXTURE_LAYOUT_UNKNOWN;
        rd.Flags = D3D12_RESOURCE_FLAG_NONE;

        for (unsigned i = 0; i < 2; ++i) {
            accum[i].Reset();
            prev[i].Reset();
            if (FAILED(dev->CreateCommittedResource(
                    &hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_COPY_SOURCE,
                    nullptr, IID_PPV_ARGS(&accum[i]))) ||
                FAILED(dev->CreateCommittedResource(
                    &hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_COPY_SOURCE,
                    nullptr, IID_PPV_ARGS(&prev[i])))) {
                return false;
            }
            seeded[i] = false;
        }
        width = w;
        height = h;
        format = fmt;
        return true;
    }
} g_history;

void emit_transition(
    ID3D12GraphicsCommandList* cl,
    ID3D12Resource* res,
    D3D12_RESOURCE_STATES before,
    D3D12_RESOURCE_STATES after) noexcept {
    if (!cl || !res || before == after) {
        return;
    }
    D3D12_RESOURCE_BARRIER b{};
    b.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
    b.Transition.pResource = res;
    b.Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
    b.Transition.StateBefore = before;
    b.Transition.StateAfter = after;
    if (g_orig_barrier) {
        g_orig_barrier(cl, 1, &b);
    } else {
        cl->ResourceBarrier(1, &b);
    }
}

void copy_region(
    ID3D12GraphicsCommandList* cl,
    ID3D12Resource* dst,
    UINT dst_x,
    UINT dst_y,
    ID3D12Resource* src,
    UINT w,
    UINT h) noexcept {
    D3D12_TEXTURE_COPY_LOCATION d{}, s{};
    d.pResource = dst;
    d.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    d.SubresourceIndex = 0;
    s.pResource = src;
    s.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    s.SubresourceIndex = 0;
    D3D12_BOX box{0u, 0u, 0u, w, h, 1u};
    cl->CopyTextureRegion(&d, dst_x, dst_y, 0, &s, &box);
}

// ---- Borderless 3840x1080 -> 1920x1080 window aspect spoof (threshold window.cpp, MIT) ----
HWND g_hwnd = nullptr;
WNDPROC g_prev_wndproc = nullptr;
UINT g_msg_widen = 0;
std::atomic<bool> g_early_window_spoof{false};
DWORD g_self_pid = 0;
thread_local bool t_bypass_window_spoof = false;

struct SpoofBypassGuard {
    bool prev{false};
    SpoofBypassGuard() noexcept : prev(t_bypass_window_spoof) { t_bypass_window_spoof = true; }
    ~SpoofBypassGuard() noexcept { t_bypass_window_spoof = prev; }
};

using GetMonitorInfoWFn        = BOOL(WINAPI*)(HMONITOR, LPMONITORINFO);
using GetMonitorInfoAFn        = BOOL(WINAPI*)(HMONITOR, LPMONITORINFO);
using GetClientRectFn          = BOOL(WINAPI*)(HWND, LPRECT);
using GetWindowRectFn          = BOOL(WINAPI*)(HWND, LPRECT);
using GetSystemMetricsFn       = int(WINAPI*)(int);
using EnumDisplaySettingsWFn   = BOOL(WINAPI*)(LPCWSTR, DWORD, DEVMODEW*);
using EnumDisplaySettingsExWFn = BOOL(WINAPI*)(LPCWSTR, DWORD, DEVMODEW*, DWORD);

GetMonitorInfoWFn        g_orig_get_monitor_info_w    = nullptr;
GetMonitorInfoAFn        g_orig_get_monitor_info_a    = nullptr;
GetClientRectFn          g_orig_get_client_rect       = nullptr;
GetWindowRectFn          g_orig_get_window_rect       = nullptr;
GetSystemMetricsFn       g_orig_get_system_metrics    = nullptr;
EnumDisplaySettingsWFn   g_orig_enum_disp_settings_w  = nullptr;
EnumDisplaySettingsExWFn g_orig_enum_disp_settings_ex = nullptr;

using CreateSwapChainForHwndFn = HRESULT(STDMETHODCALLTYPE*)(
    IDXGIFactory2*, IUnknown*, HWND, const DXGI_SWAP_CHAIN_DESC1*,
    const DXGI_SWAP_CHAIN_FULLSCREEN_DESC*, IDXGIOutput*, IDXGISwapChain1**);
using ResizeBuffersFn = HRESULT(STDMETHODCALLTYPE*)(IDXGISwapChain*, UINT, UINT, UINT, DXGI_FORMAT, UINT);
using GetDescFn           = HRESULT(STDMETHODCALLTYPE*)(IDXGISwapChain*, DXGI_SWAP_CHAIN_DESC*);
using GetDesc1Fn          = HRESULT(STDMETHODCALLTYPE*)(IDXGISwapChain1*, DXGI_SWAP_CHAIN_DESC1*);
using OutputGetDescFn     = HRESULT(STDMETHODCALLTYPE*)(IDXGIOutput*, DXGI_OUTPUT_DESC*);
using OutputGetModeListFn = HRESULT(STDMETHODCALLTYPE*)(IDXGIOutput*, DXGI_FORMAT, UINT, UINT*, DXGI_MODE_DESC*);
using ResourceGetDescFn   = D3D12_RESOURCE_DESC*(STDMETHODCALLTYPE*)(ID3D12Resource*, D3D12_RESOURCE_DESC*);

CreateSwapChainForHwndFn g_orig_create_swapchain_hwnd = nullptr;
ResizeBuffersFn          g_orig_resize_buffers        = nullptr;
GetDescFn                g_orig_get_desc              = nullptr;
GetDesc1Fn               g_orig_get_desc1             = nullptr;
OutputGetDescFn          g_orig_output_get_desc       = nullptr;
OutputGetModeListFn      g_orig_output_get_mode_list  = nullptr;
ResourceGetDescFn        g_orig_resource_get_desc     = nullptr;

bool is_sbs_monitor_dims(int w, int h) noexcept {
    return w >= static_cast<int>(g_cfg.sbs_width) &&
           h >= static_cast<int>(g_cfg.sbs_height) &&
           static_cast<int64_t>(w) * static_cast<int64_t>(g_cfg.sbs_height) ==
               static_cast<int64_t>(h) * static_cast<int64_t>(g_cfg.sbs_width);
}

void spoof_monitor_info(LPMONITORINFO lpmi) noexcept {
    if (!lpmi || t_bypass_window_spoof || !g_early_window_spoof.load(std::memory_order_acquire)) {
        return;
    }
    const LONG mw = lpmi->rcMonitor.right - lpmi->rcMonitor.left;
    const LONG mh = lpmi->rcMonitor.bottom - lpmi->rcMonitor.top;
    if (is_sbs_monitor_dims(mw, mh)) {
        lpmi->rcMonitor.right = lpmi->rcMonitor.left + static_cast<LONG>(g_cfg.eye_width);
        lpmi->rcMonitor.bottom = lpmi->rcMonitor.top + static_cast<LONG>(g_cfg.eye_height);
        const LONG ww = lpmi->rcWork.right - lpmi->rcWork.left;
        const LONG wh = lpmi->rcWork.bottom - lpmi->rcWork.top;
        if (is_sbs_monitor_dims(ww, wh)) {
            lpmi->rcWork.right = lpmi->rcWork.left + static_cast<LONG>(g_cfg.eye_width);
            lpmi->rcWork.bottom = lpmi->rcWork.top + static_cast<LONG>(g_cfg.eye_height);
        }
    }
}

BOOL WINAPI hk_get_monitor_info_w(HMONITOR mon, LPMONITORINFO lpmi) noexcept {
    const BOOL ok = g_orig_get_monitor_info_w ? g_orig_get_monitor_info_w(mon, lpmi) : FALSE;
    if (ok) spoof_monitor_info(lpmi);
    return ok;
}

BOOL WINAPI hk_get_monitor_info_a(HMONITOR mon, LPMONITORINFO lpmi) noexcept {
    const BOOL ok = g_orig_get_monitor_info_a ? g_orig_get_monitor_info_a(mon, lpmi) : FALSE;
    if (ok) spoof_monitor_info(lpmi);
    return ok;
}

void spoof_hwnd_rect(HWND hwnd, LPRECT rc) noexcept {
    if (!hwnd || !rc || t_bypass_window_spoof || !g_early_window_spoof.load(std::memory_order_acquire)) {
        return;
    }
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (pid != g_self_pid) {
        return;
    }
    if (is_sbs_monitor_dims(rc->right - rc->left, rc->bottom - rc->top)) {
        rc->right = rc->left + static_cast<LONG>(g_cfg.eye_width);
        rc->bottom = rc->top + static_cast<LONG>(g_cfg.eye_height);
    }
}

BOOL WINAPI hk_get_client_rect(HWND hwnd, LPRECT rc) noexcept {
    const BOOL ok = g_orig_get_client_rect ? g_orig_get_client_rect(hwnd, rc) : FALSE;
    if (ok) spoof_hwnd_rect(hwnd, rc);
    return ok;
}

BOOL WINAPI hk_get_window_rect(HWND hwnd, LPRECT rc) noexcept {
    const BOOL ok = g_orig_get_window_rect ? g_orig_get_window_rect(hwnd, rc) : FALSE;
    if (ok) spoof_hwnd_rect(hwnd, rc);
    return ok;
}

int WINAPI hk_get_system_metrics(int nIndex) noexcept {
    const int val = g_orig_get_system_metrics ? g_orig_get_system_metrics(nIndex) : 0;
    if (!t_bypass_window_spoof && g_early_window_spoof.load(std::memory_order_acquire) &&
        g_orig_get_system_metrics) {
        if (nIndex == SM_CXSCREEN || nIndex == SM_CXVIRTUALSCREEN) {
            const int cy = g_orig_get_system_metrics(nIndex == SM_CXSCREEN ? SM_CYSCREEN : SM_CYVIRTUALSCREEN);
            if (is_sbs_monitor_dims(val, cy)) {
                return static_cast<int>(g_cfg.eye_width);
            }
        } else if (nIndex == SM_CYSCREEN || nIndex == SM_CYVIRTUALSCREEN) {
            const int cx = g_orig_get_system_metrics(nIndex == SM_CYSCREEN ? SM_CXSCREEN : SM_CXVIRTUALSCREEN);
            if (is_sbs_monitor_dims(cx, val)) {
                return static_cast<int>(g_cfg.eye_height);
            }
        }
    }
    return val;
}

// Spider-Man2.exe sizes its menu UI (map, pause pages) from the monitor aspect it logs at
// startup ("Monitor 0: aspect = 3.55"). That value comes from GetDeviceCaps(HORZSIZE /
// VERTSIZE), the panel's physical size, not from the mode list or the window, so the
// 32:9 SBS panel made the game lay out 16:9 menu pages in the centre half of the UI
// target (#479). Report half the width for the SBS monitor, in pixels and in millimetres.
using GetDeviceCapsFn = int(WINAPI*)(HDC, int);
GetDeviceCapsFn g_orig_get_device_caps = nullptr;

int WINAPI hk_get_device_caps(HDC hdc, int index) noexcept {
    const int val = g_orig_get_device_caps ? g_orig_get_device_caps(hdc, index) : 0;
    if (t_bypass_window_spoof || !g_early_window_spoof.load(std::memory_order_acquire) ||
        !g_orig_get_device_caps) {
        return val;
    }
    if (index != HORZRES && index != DESKTOPHORZRES && index != HORZSIZE &&
        index != VERTRES && index != DESKTOPVERTRES) {
        return val;
    }
    const int px_w = g_orig_get_device_caps(hdc, HORZRES);
    const int px_h = g_orig_get_device_caps(hdc, VERTRES);
    if (!is_sbs_monitor_dims(px_w, px_h)) {
        return val;
    }
    if (index == HORZSIZE) {
        return static_cast<int>(static_cast<long long>(val) * g_cfg.eye_width / g_cfg.sbs_width);
    }
    if (index == VERTRES || index == DESKTOPVERTRES) {
        return static_cast<int>(g_cfg.eye_height);
    }
    return static_cast<int>(g_cfg.eye_width);
}

// Replace one import of `mod` by name. Wine's user32/gdi32 exports do not all take an
// inline detour (GetSystemMetrics did not), and the game calls these through its IAT.
bool patch_iat(HMODULE mod, const char* dll, const char* fn, void* hk, void** orig) noexcept {
    if (!mod) return false;
    auto* const base = reinterpret_cast<uint8_t*>(mod);
    const auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(base);
    if (dos->e_magic != IMAGE_DOS_SIGNATURE) return false;
    const auto* nt = reinterpret_cast<const IMAGE_NT_HEADERS64*>(base + dos->e_lfanew);
    const IMAGE_DATA_DIRECTORY& dir = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
    if (!dir.VirtualAddress) return false;
    bool patched = false;
    for (auto* imp = reinterpret_cast<const IMAGE_IMPORT_DESCRIPTOR*>(base + dir.VirtualAddress);
         imp->Name; ++imp) {
        if (_stricmp(reinterpret_cast<const char*>(base + imp->Name), dll) != 0 ||
            !imp->OriginalFirstThunk) {
            continue;
        }
        auto* names = reinterpret_cast<const IMAGE_THUNK_DATA64*>(base + imp->OriginalFirstThunk);
        auto* slots = reinterpret_cast<IMAGE_THUNK_DATA64*>(base + imp->FirstThunk);
        for (; names->u1.AddressOfData; ++names, ++slots) {
            if (IMAGE_SNAP_BY_ORDINAL64(names->u1.Ordinal)) continue;
            const auto* by_name = reinterpret_cast<const IMAGE_IMPORT_BY_NAME*>(base + names->u1.AddressOfData);
            if (std::strcmp(reinterpret_cast<const char*>(by_name->Name), fn) != 0) continue;
            DWORD old = 0;
            if (!VirtualProtect(&slots->u1.Function, sizeof(slots->u1.Function), PAGE_READWRITE, &old)) {
                continue;
            }
            if (orig && !*orig) {
                *orig = reinterpret_cast<void*>(slots->u1.Function);
            }
            slots->u1.Function = reinterpret_cast<ULONGLONG>(hk);
            VirtualProtect(&slots->u1.Function, sizeof(slots->u1.Function), old, &old);
            patched = true;
        }
    }
    return patched;
}

void spoof_devmode_w(DEVMODEW* dm) noexcept {
    if (!dm || t_bypass_window_spoof || !g_early_window_spoof.load(std::memory_order_acquire)) {
        return;
    }
    if (is_sbs_monitor_dims(static_cast<int>(dm->dmPelsWidth), static_cast<int>(dm->dmPelsHeight))) {
        dm->dmPelsWidth = g_cfg.eye_width;
        dm->dmPelsHeight = g_cfg.eye_height;
    }
}

BOOL WINAPI hk_enum_disp_settings_w(LPCWSTR lpszDeviceName, DWORD iModeNum, DEVMODEW* lpDevMode) noexcept {
    const BOOL ok = g_orig_enum_disp_settings_w
        ? g_orig_enum_disp_settings_w(lpszDeviceName, iModeNum, lpDevMode)
        : FALSE;
    if (ok) spoof_devmode_w(lpDevMode);
    return ok;
}

BOOL WINAPI hk_enum_disp_settings_ex_w(
    LPCWSTR lpszDeviceName, DWORD iModeNum, DEVMODEW* lpDevMode, DWORD dwFlags) noexcept {
    const BOOL ok = g_orig_enum_disp_settings_ex
        ? g_orig_enum_disp_settings_ex(lpszDeviceName, iModeNum, lpDevMode, dwFlags)
        : FALSE;
    if (ok) spoof_devmode_w(lpDevMode);
    return ok;
}

HRESULT STDMETHODCALLTYPE hk_output_get_desc(IDXGIOutput* out, DXGI_OUTPUT_DESC* pDesc) noexcept {
    const HRESULT hr = g_orig_output_get_desc(out, pDesc);
    if (SUCCEEDED(hr) && !t_bypass_window_spoof && pDesc) {
        const LONG w = pDesc->DesktopCoordinates.right - pDesc->DesktopCoordinates.left;
        const LONG h = pDesc->DesktopCoordinates.bottom - pDesc->DesktopCoordinates.top;
        if (is_sbs_monitor_dims(w, h)) {
            pDesc->DesktopCoordinates.right =
                pDesc->DesktopCoordinates.left + static_cast<LONG>(g_cfg.eye_width);
            pDesc->DesktopCoordinates.bottom =
                pDesc->DesktopCoordinates.top + static_cast<LONG>(g_cfg.eye_height);
        }
    }
    return hr;
}

HRESULT STDMETHODCALLTYPE hk_output_get_mode_list(
    IDXGIOutput* out,
    DXGI_FORMAT fmt,
    UINT flags,
    UINT* pNumModes,
    DXGI_MODE_DESC* pDesc) noexcept {
    const HRESULT hr = g_orig_output_get_mode_list(out, fmt, flags, pNumModes, pDesc);
    if (SUCCEEDED(hr) && !t_bypass_window_spoof && pNumModes && pDesc) {
        for (UINT i = 0; i < *pNumModes; ++i) {
            if (is_sbs_monitor_dims(static_cast<int>(pDesc[i].Width), static_cast<int>(pDesc[i].Height))) {
                pDesc[i].Width = g_cfg.eye_width;
                pDesc[i].Height = g_cfg.eye_height;
            }
        }
    }
    return hr;
}

D3D12_RESOURCE_DESC* STDMETHODCALLTYPE hk_resource_get_desc(
    ID3D12Resource* res,
    D3D12_RESOURCE_DESC* out) noexcept {
    D3D12_RESOURCE_DESC* ret = g_orig_resource_get_desc(res, out);
    if (ret && !t_bypass_window_spoof &&
        ret->Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D &&
        is_sbs_monitor_dims(static_cast<int>(ret->Width), static_cast<int>(ret->Height))) {
        ret->Width = g_cfg.eye_width;
        ret->Height = g_cfg.eye_height;
    }
    return ret;
}

bool sbs_monitor_size_for_hwnd(HWND hwnd, UINT& out_w, UINT& out_h) noexcept {
    if (!hwnd) return false;
    SpoofBypassGuard bypass;
    MONITORINFO mi{sizeof(mi)};
    if (!GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mi)) {
        return false;
    }
    const int mon_w = mi.rcMonitor.right - mi.rcMonitor.left;
    const int mon_h = mi.rcMonitor.bottom - mi.rcMonitor.top;
    if (is_sbs_monitor_dims(mon_w, mon_h)) {
        if (g_cfg.cap_sbs_swapchain) {
            out_w = g_cfg.sbs_width;
            out_h = g_cfg.sbs_height;
        } else {
            out_w = static_cast<UINT>(mon_w);
            out_h = static_cast<UINT>(mon_h);
        }
        return true;
    }
    return false;
}

HRESULT STDMETHODCALLTYPE hk_create_swapchain_hwnd(
    IDXGIFactory2* factory,
    IUnknown* pDevice,
    HWND hWnd,
    const DXGI_SWAP_CHAIN_DESC1* pDesc,
    const DXGI_SWAP_CHAIN_FULLSCREEN_DESC* pFullscreenDesc,
    IDXGIOutput* pRestrictToOutput,
    IDXGISwapChain1** ppSwapChain) noexcept {
    UINT target_w = g_cfg.sbs_width, target_h = g_cfg.sbs_height;
    if (!t_bypass_window_spoof && pDesc && hWnd && sbs_monitor_size_for_hwnd(hWnd, target_w, target_h) &&
        (pDesc->Width == g_cfg.eye_width || pDesc->Width == 0) &&
        (pDesc->Height == g_cfg.eye_height || pDesc->Height == 0)) {
        DXGI_SWAP_CHAIN_DESC1 widened = *pDesc;
        widened.Width = target_w;
        widened.Height = target_h;
        Logger::instance().write(
            "[flat3d-sm2] CreateSwapChainForHwnd: widened %ux%u -> %ux%u",
            pDesc->Width, pDesc->Height, widened.Width, widened.Height);
        return g_orig_create_swapchain_hwnd(
            factory, pDevice, hWnd, &widened, pFullscreenDesc, pRestrictToOutput, ppSwapChain);
    }
    return g_orig_create_swapchain_hwnd(
        factory, pDevice, hWnd, pDesc, pFullscreenDesc, pRestrictToOutput, ppSwapChain);
}

HRESULT STDMETHODCALLTYPE hk_resize_buffers(
    IDXGISwapChain* swap,
    UINT BufferCount,
    UINT Width,
    UINT Height,
    DXGI_FORMAT NewFormat,
    UINT SwapChainFlags) noexcept {
    // Drain compositor GPU work and clear cached backbuffer RTVs/menu texture before resize (#532).
    AcquireSRWLockExclusive(&g_gpu_lock);
    if (g_ring.ready) {
        g_ring.wait(g_ring.next_fence);
    }
    std::memset(g_ui_blend.rtv_bb, 0, sizeof(g_ui_blend.rtv_bb));
    g_menu_copy_tex.Reset();
    g_menu_copy_w = 0;
    g_menu_copy_h = 0;
    g_menu_copy_fmt = DXGI_FORMAT_UNKNOWN;
    g_ui_is_root = false;
    ReleaseSRWLockExclusive(&g_gpu_lock);

    if (!t_bypass_window_spoof && swap &&
        (Width == g_cfg.eye_width || Width == 0) &&
        (Height == g_cfg.eye_height || Height == 0)) {
        DXGI_SWAP_CHAIN_DESC sd{};
        HRESULT sd_hr = E_FAIL;
        {
            SpoofBypassGuard bypass;
            sd_hr = swap->GetDesc(&sd);
        }
        UINT target_w = g_cfg.sbs_width, target_h = g_cfg.sbs_height;
        if (SUCCEEDED(sd_hr) && sd.OutputWindow && sbs_monitor_size_for_hwnd(sd.OutputWindow, target_w, target_h)) {
            Logger::instance().write(
                "[flat3d-sm2] ResizeBuffers: widened %ux%u -> %ux%u",
                Width, Height, target_w, target_h);
            Width = target_w;
            Height = target_h;
        }
    }
    return g_orig_resize_buffers(swap, BufferCount, Width, Height, NewFormat, SwapChainFlags);
}

HRESULT STDMETHODCALLTYPE hk_get_desc(IDXGISwapChain* swap, DXGI_SWAP_CHAIN_DESC* pDesc) noexcept {
    const HRESULT hr = g_orig_get_desc(swap, pDesc);
    if (SUCCEEDED(hr) && !t_bypass_window_spoof && pDesc &&
        is_sbs_monitor_dims(static_cast<int>(pDesc->BufferDesc.Width), static_cast<int>(pDesc->BufferDesc.Height))) {
        pDesc->BufferDesc.Width = g_cfg.eye_width;
        pDesc->BufferDesc.Height = g_cfg.eye_height;
    }
    return hr;
}

HRESULT STDMETHODCALLTYPE hk_get_desc1(IDXGISwapChain1* swap, DXGI_SWAP_CHAIN_DESC1* pDesc) noexcept {
    const HRESULT hr = g_orig_get_desc1(swap, pDesc);
    if (SUCCEEDED(hr) && !t_bypass_window_spoof && pDesc &&
        is_sbs_monitor_dims(static_cast<int>(pDesc->Width), static_cast<int>(pDesc->Height))) {
        pDesc->Width = g_cfg.eye_width;
        pDesc->Height = g_cfg.eye_height;
    }
    return hr;
}

BOOL CALLBACK find_sbs_monitor_cb(HMONITOR mon, HDC, LPRECT, LPARAM out) noexcept {
    MONITORINFO mi{sizeof(mi)};
    if (GetMonitorInfoW(mon, &mi) &&
        is_sbs_monitor_dims(mi.rcMonitor.right - mi.rcMonitor.left, mi.rcMonitor.bottom - mi.rcMonitor.top)) {
        *reinterpret_cast<RECT*>(out) = mi.rcMonitor;
        return FALSE;
    }
    return TRUE;
}

void ensure_borderless_sbs_window(HWND hwnd) noexcept {
    if (!hwnd) return;
    SpoofBypassGuard bypass;
    MONITORINFO mi{sizeof(mi)};
    if (!GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mi)) {
        return;
    }
    int mon_w = mi.rcMonitor.right - mi.rcMonitor.left;
    int mon_h = mi.rcMonitor.bottom - mi.rcMonitor.top;
    if (!is_sbs_monitor_dims(mon_w, mon_h)) {
        // The game keeps the display it last ran on (its "Displaying on monitor" setting), so a
        // run made while the glasses were off puts the next run on the laptop panel. Move the
        // window to the 32:9 SBS monitor when one is connected; otherwise leave it flat.
        RECT sbs{};
        EnumDisplayMonitors(nullptr, nullptr, &find_sbs_monitor_cb, reinterpret_cast<LPARAM>(&sbs));
        const int sbs_w = sbs.right - sbs.left;
        const int sbs_h = sbs.bottom - sbs.top;
        if (!is_sbs_monitor_dims(sbs_w, sbs_h)) {
            return;
        }
        Logger::instance().write("[flat3d-sm2] window: moving to the SBS monitor at %ld,%ld (%dx%d)",
                                 sbs.left, sbs.top, sbs_w, sbs_h);
        mi.rcMonitor = sbs;
        mon_w = sbs_w;
        mon_h = sbs_h;
    }
    RECT cr{};
    GetClientRect(hwnd, &cr);
    RECT wr{};
    if ((cr.right - cr.left) == static_cast<LONG>(mon_w) &&
        (cr.bottom - cr.top) == static_cast<LONG>(mon_h) &&
        GetWindowRect(hwnd, &wr) &&
        wr.left == mi.rcMonitor.left && wr.top == mi.rcMonitor.top) {
        return;
    }
    // Strip bordered window styles if leftover Fullscreen=0 in user.reg opened a bordered window (#532).
    const LONG_PTR style = GetWindowLongPtrW(hwnd, GWL_STYLE);
    if ((style & (WS_CAPTION | WS_THICKFRAME)) != 0) {
        const LONG_PTR borderless = (style & ~(WS_CAPTION | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU)) |
                                    static_cast<LONG_PTR>(WS_POPUP);
        SetWindowLongPtrW(hwnd, GWL_STYLE, borderless);
    }
    SetWindowPos(
        hwnd,
        nullptr,
        mi.rcMonitor.left,
        mi.rcMonitor.top,
        mon_w,
        mon_h,
        SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
}

LRESULT CALLBACK sbs_wndproc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) noexcept {
    if (g_msg_widen && msg == g_msg_widen) {
        ensure_borderless_sbs_window(hwnd);
        return 0;
    }
    if ((msg == WM_DISPLAYCHANGE || msg == WM_EXITSIZEMOVE) && g_msg_widen) {
        PostMessageW(hwnd, g_msg_widen, 0, 0); // re-widen after a monitor or mode change
    }
    if (msg == WM_SIZE && wp != SIZE_MINIMIZED) {
        const int real_w = LOWORD(lp);
        const int real_h = HIWORD(lp);
        if (is_sbs_monitor_dims(real_w, real_h)) {
            // Report single-eye 1920x1080 (16:9) geometry so Coherent Gameface UI never stretches to 32:9.
            lp = MAKELPARAM(static_cast<WORD>(g_cfg.eye_width), static_cast<WORD>(g_cfg.eye_height));
        }
    } else if (msg >= WM_MOUSEMOVE && msg <= WM_MBUTTONDBLCLK) {
        const int eye_w = static_cast<int>(g_cfg.eye_width);
        const int sbs_w = static_cast<int>(g_cfg.sbs_width);
        const int x = static_cast<short>(LOWORD(lp));
        const int y = static_cast<short>(HIWORD(lp));
        if (eye_w > 0 && sbs_w > eye_w && x >= 0) {
            const int remapped_x = static_cast<int>((static_cast<int64_t>(x % eye_w) * sbs_w) / eye_w);
            lp = MAKELPARAM(remapped_x, y);
        }
    }
    return CallWindowProcW(g_prev_wndproc, hwnd, msg, wp, lp);
}

void attach_window_spoof(IDXGISwapChain* swap) noexcept {
    if (g_prev_wndproc || !swap) {
        return;
    }
    BOOL fullscreen = FALSE;
    if (SUCCEEDED(swap->GetFullscreenState(&fullscreen, nullptr)) && fullscreen) {
        return; // Never subclass exclusive fullscreen swapchains (avoids DXGI WM_SIZE loop).
    }
    DXGI_SWAP_CHAIN_DESC sd{};
    {
        SpoofBypassGuard bypass;
        if (FAILED(swap->GetDesc(&sd)) || !sd.OutputWindow) {
            return;
        }
    }
    g_hwnd = sd.OutputWindow;
    if (!g_msg_widen) {
        g_msg_widen = RegisterWindowMessageW(L"flat3d.sm2.sbs.widen");
    }
    g_prev_wndproc = reinterpret_cast<WNDPROC>(
        SetWindowLongPtrW(g_hwnd, GWLP_WNDPROC, reinterpret_cast<LONG_PTR>(&sbs_wndproc)));
    if (g_prev_wndproc && g_msg_widen) {
        PostMessageW(g_hwnd, g_msg_widen, 0, 0);
    }
}

// ---- D3D12 resource barrier, queue, and swapchain Present hooks ----

bool ensure_ui_snap_tex(ID3D12Device* dev, uint32_t w, uint32_t h, DXGI_FORMAT fmt) noexcept {
    if (!dev || w == 0 || h == 0) {
        return false;
    }
    const DXGI_FORMAT target_fmt = unorm_view_format(fmt);
    if (g_ui_snap_tex && g_ui_snap_w == w && g_ui_snap_h == h && g_ui_snap_fmt == target_fmt) {
        return true;
    }
    D3D12_HEAP_PROPERTIES hp{};
    hp.Type = D3D12_HEAP_TYPE_DEFAULT;
    D3D12_RESOURCE_DESC rd{};
    rd.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D;
    rd.Width = w;
    rd.Height = h;
    rd.DepthOrArraySize = 1;
    rd.MipLevels = 1;
    rd.Format = target_fmt;
    rd.SampleDesc.Count = 1;
    rd.Layout = D3D12_TEXTURE_LAYOUT_UNKNOWN;
    rd.Flags = D3D12_RESOURCE_FLAG_NONE;
    g_ui_snap_tex.Reset();
    if (FAILED(dev->CreateCommittedResource(
            &hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
            nullptr, IID_PPV_ARGS(&g_ui_snap_tex)))) {
        return false;
    }
    g_ui_snap_w = w;
    g_ui_snap_h = h;
    g_ui_snap_fmt = target_fmt;
    g_ui_snap_verified = false;
    g_ui_snap_verified_a.store(false, std::memory_order_release);
    return true;
}

HRESULT STDMETHODCALLTYPE hk_cl_reset(
    ID3D12GraphicsCommandList* cl,
    ID3D12CommandAllocator* alloc,
    ID3D12PipelineState* pso) noexcept {
    const HRESULT hr = g_orig_cl_reset(cl, alloc, pso);
    if (SUCCEEDED(hr) && g_active.load(std::memory_order_relaxed)) {
        if (ClDrawSlot* slot = find_or_insert_cl_slot(cl)) {
            slot->indexed_draws.store(0, std::memory_order_relaxed);
            slot->instanced_draws.store(0, std::memory_order_relaxed);
        }
    }
    return hr;
}

void STDMETHODCALLTYPE hk_draw_instanced(
    ID3D12GraphicsCommandList* cl,
    UINT vtx_count,
    UINT inst_count,
    UINT start_vtx,
    UINT start_inst) noexcept {
    if (g_active.load(std::memory_order_relaxed)) {
        if (ClDrawSlot* slot = find_or_insert_cl_slot(cl)) {
            slot->instanced_draws.fetch_add(1, std::memory_order_relaxed);
        }
    }
    g_orig_draw_instanced(cl, vtx_count, inst_count, start_vtx, start_inst);
}

void STDMETHODCALLTYPE hk_draw_indexed_instanced(
    ID3D12GraphicsCommandList* cl,
    UINT idx_count,
    UINT inst_count,
    UINT start_idx,
    INT base_vtx,
    UINT start_inst) noexcept {
    if (g_active.load(std::memory_order_relaxed)) {
        if (ClDrawSlot* slot = find_or_insert_cl_slot(cl)) {
            slot->indexed_draws.fetch_add(1, std::memory_order_relaxed);
        }
    }
    g_orig_draw_indexed_instanced(cl, idx_count, inst_count, start_idx, base_vtx, start_inst);
}

void STDMETHODCALLTYPE hk_clear_rtv(
    ID3D12GraphicsCommandList* cl,
    D3D12_CPU_DESCRIPTOR_HANDLE rtv,
    const FLOAT rgba[4],
    UINT num_rects,
    const D3D12_RECT* rects) noexcept {
    g_orig_clear_rtv(cl, rtv, rgba, num_rects, rects);
    if (g_active.load(std::memory_order_relaxed)) {
        const bool full_clear =
            num_rects == 0 || !rects ||
            ((rects[0].right - rects[0].left) >= static_cast<LONG>(g_cfg.eye_width) &&
             (rects[0].bottom - rects[0].top) >= static_cast<LONG>(g_cfg.eye_height));
        if (full_clear) {
            if (ClDrawSlot* slot = find_or_insert_cl_slot(cl)) {
                slot->indexed_draws.store(0, std::memory_order_relaxed);
                slot->instanced_draws.store(0, std::memory_order_relaxed);
            }
        }
    }
}

void STDMETHODCALLTYPE hk_resource_barrier(
    ID3D12GraphicsCommandList* cl,
    UINT count,
    const D3D12_RESOURCE_BARRIER* barriers) noexcept {
    ID3D12Resource* snap_src = nullptr;
    D3D12_RESOURCE_STATES snap_after = D3D12_RESOURCE_STATE_COMMON;
    DXGI_FORMAT snap_fmt = DXGI_FORMAT_UNKNOWN;
    uint32_t snap_idx_draws = 0;
    uint32_t snap_inst_draws = 0;

    if (g_active.load(std::memory_order_relaxed) && barriers) {
        // Only snapshot intermediate UI render targets when primary is fully rested (primary_rested == true).
        // Under UI-only SubmitScene(primary) (primary_rested == false), "Srgb Overlay Target" (g_ui_tex) is
        // committed every frame by post-tone composite and remains live & uncleared at Present (#555).
        if (cl && g_primary_rested.load(std::memory_order_relaxed)) {
            ID3D12Resource* const e0 = g_eye_ptr[0].load(std::memory_order_relaxed);
            ID3D12Resource* const e1 = g_eye_ptr[1].load(std::memory_order_relaxed);
            ID3D12Resource* const mo = g_mono_ptr.load(std::memory_order_relaxed);
            ID3D12Resource* const ui_coh = g_coherent_ui_ptr.load(std::memory_order_relaxed);
            ID3D12Resource* const rej = g_ui_snap_rejected.load(std::memory_order_relaxed);
            for (UINT i = 0; i < count; ++i) {
                if (barriers[i].Type != D3D12_RESOURCE_BARRIER_TYPE_TRANSITION) {
                    continue;
                }
                const auto& t = barriers[i].Transition;
                if (!t.pResource || t.pResource == e0 || t.pResource == e1 ||
                    t.pResource == mo || t.pResource == rej) {
                    continue;
                }
                if (t.StateAfter == D3D12_RESOURCE_STATE_RENDER_TARGET) {
                    SpoofBypassGuard bypass;
                    const D3D12_RESOURCE_DESC d = t.pResource->GetDesc();
                    if (d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D &&
                        d.Width == g_cfg.eye_width && d.Height == g_cfg.eye_height &&
                        is_rgba8_like_fmt(d.Format)) {
                        if (ClDrawSlot* slot = find_or_insert_cl_slot(cl)) {
                            slot->indexed_draws.store(0, std::memory_order_relaxed);
                            slot->instanced_draws.store(0, std::memory_order_relaxed);
                        }
                    }
                } else if (t.StateBefore == D3D12_RESOURCE_STATE_RENDER_TARGET &&
                           (t.StateAfter == D3D12_RESOURCE_STATE_GENERIC_READ ||
                            (ui_coh != nullptr && t.pResource == ui_coh &&
                             (t.StateAfter & (D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE |
                                              D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE)) != 0))) {
                    SpoofBypassGuard bypass;
                    const D3D12_RESOURCE_DESC d = t.pResource->GetDesc();
                    if (d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D &&
                        d.Width == g_cfg.eye_width && d.Height == g_cfg.eye_height &&
                        is_rgba8_like_fmt(d.Format)) {
                        ClDrawSlot* const slot = find_or_insert_cl_slot(cl);
                        const uint32_t idx_d = slot ? slot->indexed_draws.load(std::memory_order_relaxed) : 0;
                        const uint32_t inst_d = slot ? slot->instanced_draws.load(std::memory_order_relaxed) : 0;
                        static std::atomic<uint32_t> g_rt_gen_logs{0};
                        uint32_t log_n = g_rt_gen_logs.load(std::memory_order_relaxed);
                        if (log_n < 12 &&
                            g_rt_gen_logs.compare_exchange_weak(log_n, log_n + 1, std::memory_order_relaxed)) {
                            Logger::instance().write(
                                "[flat3d-sm2] ui-barrier #%u: cl=%p res=%p fmt=%u after=0x%x idx_draws=%u inst_draws=%u",
                                log_n + 1, cl, t.pResource, static_cast<unsigned>(d.Format),
                                static_cast<unsigned>(t.StateAfter), idx_d, inst_d);
                        }
                        // Filter out `ClearRenderTarget` (`0x2cd0930`), which executes a 1-quad indexed
                        // clear shader (`idx_draws == 1, inst_draws == 0`) rather than ClearRenderTargetView (#555).
                        if (idx_d >= 4 || inst_d >= 2) {
                            snap_src = t.pResource;
                            snap_after = t.StateAfter;
                            snap_fmt = d.Format;
                            snap_idx_draws = idx_d;
                            snap_inst_draws = inst_d;
                            if (slot) {
                                slot->indexed_draws.store(0, std::memory_order_relaxed);
                                slot->instanced_draws.store(0, std::memory_order_relaxed);
                            }
                        }
                    }
                }
            }
        }
        // Unconditionally update lock-free atomic barrier states across all 16 Job Hi workers
        // so lock contention on g_gpu_lock never drops a resource state transition (#555).
        {
            ID3D12Resource* const e0 = g_eye_ptr[0].load(std::memory_order_relaxed);
            ID3D12Resource* const e1 = g_eye_ptr[1].load(std::memory_order_relaxed);
            ID3D12Resource* const ui = g_ui_ptr.load(std::memory_order_relaxed);
            ID3D12Resource* const mo = g_mono_ptr.load(std::memory_order_relaxed);
            const uint64_t cur_pair = g_latest_pair_frame.load(std::memory_order_relaxed);
            for (UINT i = 0; i < count; ++i) {
                if (barriers[i].Type == D3D12_RESOURCE_BARRIER_TYPE_TRANSITION) {
                    const auto& t = barriers[i].Transition;
                    if (t.pResource == e0) {
                        g_eye_state_a[0].store(t.StateAfter, std::memory_order_relaxed);
                        g_eye_state_known_a[0].store(true, std::memory_order_relaxed);
                    } else if (t.pResource == e1) {
                        g_eye_state_a[1].store(t.StateAfter, std::memory_order_relaxed);
                        g_eye_state_known_a[1].store(true, std::memory_order_relaxed);
                    } else if (ui && t.pResource == ui) {
                        g_ui_state_a.store(t.StateAfter, std::memory_order_relaxed);
                        g_ui_state_known_a.store(true, std::memory_order_relaxed);
                        g_ui_touch_a.store(cur_pair, std::memory_order_relaxed);
                    } else if (mo && t.pResource == mo) {
                        g_mono_state_a.store(t.StateAfter, std::memory_order_relaxed);
                        g_mono_touch_a.store(cur_pair, std::memory_order_relaxed);
                    }
                }
            }
        }
        if ((!g_all_tracked.load(std::memory_order_acquire) ||
             g_probe_active_a.load(std::memory_order_acquire)) &&
            TryAcquireSRWLockExclusive(&g_gpu_lock)) {
            SpoofBypassGuard bypass;
            for (UINT i = 0; i < count; ++i) {
                if (barriers[i].Type == D3D12_RESOURCE_BARRIER_TYPE_TRANSITION) {
                    const auto& t = barriers[i].Transition;
                    for (unsigned eye = 0; eye < 2; ++eye) {
                        if (g_eye_tex[eye] && t.pResource == g_eye_tex[eye].Get()) {
                            g_eye_state[eye] = t.StateAfter;
                            g_eye_state_known[eye] = true;
                            g_eye_state_a[eye].store(t.StateAfter, std::memory_order_relaxed);
                            g_eye_state_known_a[eye].store(true, std::memory_order_relaxed);
                        }
                    }
                    if (g_probe_active &&
                        t.pResource &&
                        t.StateBefore == D3D12_RESOURCE_STATE_RENDER_TARGET &&
                        (t.StateAfter & (D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE |
                                         D3D12_RESOURCE_STATE_GENERIC_READ |
                                         D3D12_RESOURCE_STATE_COPY_SOURCE)) != 0) {
                        bool known_probe = false;
                        for (size_t k = 0; k < g_probe_count; ++k) {
                            if (g_probe_cands[k].res.Get() == t.pResource) {
                                g_probe_cands[k].state = t.StateAfter;
                                known_probe = true;
                                break;
                            }
                        }
                        if (!known_probe && g_probe_count < 16) {
                            const D3D12_RESOURCE_DESC d = t.pResource->GetDesc();
                            if (d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D &&
                                is_rgba8_like_fmt(d.Format) &&
                                (d.Width == g_cfg.eye_width || d.Width == g_cfg.sbs_width) &&
                                d.Height == g_cfg.eye_height) {
                                g_probe_cands[g_probe_count].res = t.pResource;
                                g_probe_cands[g_probe_count].state = t.StateAfter;
                                g_probe_cands[g_probe_count].width = static_cast<uint32_t>(d.Width);
                                g_probe_cands[g_probe_count].height = static_cast<uint32_t>(d.Height);
                                g_probe_cands[g_probe_count].fmt = d.Format;
                                ++g_probe_count;
                            }
                        }
                    }
                    if (t.pResource &&
                        t.pResource != g_eye_tex[0].Get() &&
                        t.pResource != g_eye_tex[1].Get()) {
                        if (g_ui_tex && t.pResource == g_ui_tex.Get()) {
                            g_ui_state = t.StateAfter;
                            g_ui_state_known = true;
                            g_ui_last_touch_frame = g_latest_pair_frame.load(std::memory_order_relaxed);
                            g_ui_state_a.store(t.StateAfter, std::memory_order_relaxed);
                            g_ui_state_known_a.store(true, std::memory_order_relaxed);
                            g_ui_touch_a.store(g_ui_last_touch_frame, std::memory_order_relaxed);
                        }
                        if (g_mono_tex && t.pResource == g_mono_tex.Get()) {
                            g_mono_state = t.StateAfter;
                            g_mono_last_touch_frame = g_latest_pair_frame.load(std::memory_order_relaxed);
                            g_mono_state_a.store(t.StateAfter, std::memory_order_relaxed);
                            g_mono_touch_a.store(g_mono_last_touch_frame, std::memory_order_relaxed);
                        }
                        if (g_reacquire_ui) {
                            const bool is_rt_to_coherent =
                                t.StateBefore == D3D12_RESOURCE_STATE_RENDER_TARGET &&
                                t.StateAfter == D3D12_RESOURCE_STATE_GENERIC_READ;
                            const bool is_rt_to_mono =
                                t.StateBefore == D3D12_RESOURCE_STATE_RENDER_TARGET &&
                                t.StateAfter == D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
                            bool known = false;
                            for (size_t k = 0; k < g_reacquire_count; ++k) {
                                if (g_reacquire_cands[k].res.Get() == t.pResource) {
                                    g_reacquire_cands[k].state = t.StateAfter;
                                    if (is_rt_to_coherent) {
                                        g_reacquire_cands[k].saw_coherent_generic = true;
                                        g_reacquire_cands[k].last_rt_seq = ++g_barrier_seq;
                                    } else if (is_rt_to_mono) {
                                        g_reacquire_cands[k].saw_mono_psr = true;
                                        g_reacquire_cands[k].last_rt_seq = ++g_barrier_seq;
                                    }
                                    known = true;
                                    break;
                                }
                            }
                            if (!known && (is_rt_to_coherent || is_rt_to_mono)) {
                                const D3D12_RESOURCE_DESC d = t.pResource->GetDesc();
                                if (is_rgba8_like_fmt(d.Format) &&
                                    d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D &&
                                    d.Width == g_cfg.eye_width &&
                                    d.Height == g_cfg.eye_height &&
                                    g_reacquire_count < 16) {
                                    g_reacquire_cands[g_reacquire_count].res = t.pResource;
                                    g_reacquire_cands[g_reacquire_count].state = t.StateAfter;
                                    g_reacquire_cands[g_reacquire_count].width = static_cast<uint32_t>(d.Width);
                                    g_reacquire_cands[g_reacquire_count].height = static_cast<uint32_t>(d.Height);
                                    g_reacquire_cands[g_reacquire_count].fmt = d.Format;
                                    g_reacquire_cands[g_reacquire_count].last_rt_seq = ++g_barrier_seq;
                                    g_reacquire_cands[g_reacquire_count].saw_coherent_generic = is_rt_to_coherent;
                                    g_reacquire_cands[g_reacquire_count].saw_mono_psr = is_rt_to_mono;
                                    ++g_reacquire_count;
                                }
                            }
                        }
                    }
                }
            }
            ReleaseSRWLockExclusive(&g_gpu_lock);
        }
    }
    g_orig_barrier(cl, count, barriers);

    if (snap_src && cl && cl->GetType() == D3D12_COMMAND_LIST_TYPE_DIRECT) {
        SpoofBypassGuard bypass;
        AcquireSRWLockExclusive(&g_snap_lock);
        ID3D12Device* dev = g_device;
        ComPtr<ID3D12Device> cl_dev;
        if (!dev && SUCCEEDED(cl->GetDevice(IID_PPV_ARGS(&cl_dev)))) {
            dev = cl_dev.Get();
        }
        if (dev && snap_src != g_ui_snap_tex.Get() &&
            ensure_ui_snap_tex(dev, g_cfg.eye_width, g_cfg.eye_height, snap_fmt)) {
            emit_transition(
                cl, g_ui_snap_tex.Get(),
                D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_COPY_DEST);
            const bool need_src_barrier = (snap_after & D3D12_RESOURCE_STATE_COPY_SOURCE) == 0;
            if (need_src_barrier) {
                emit_transition(cl, snap_src, snap_after, D3D12_RESOURCE_STATE_COPY_SOURCE);
            }
            cl->CopyResource(g_ui_snap_tex.Get(), snap_src);
            if (need_src_barrier) {
                emit_transition(cl, snap_src, D3D12_RESOURCE_STATE_COPY_SOURCE, snap_after);
            }
            emit_transition(
                cl, g_ui_snap_tex.Get(),
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);

            const uint64_t f = g_latest_pair_frame.load(std::memory_order_relaxed);
            g_ui_snap_frame.store(f, std::memory_order_release);
            g_ui_snap_last_src.store(snap_src, std::memory_order_relaxed);
            const uint64_t sc = g_ui_snap_count.fetch_add(1, std::memory_order_acq_rel) + 1;
            if (sc <= 6) {
                Logger::instance().write(
                    "[flat3d-sm2] ui-snap #%llu: copied src=%p -> snap=%p idx_draws=%u inst_draws=%u frame=%llu",
                    static_cast<unsigned long long>(sc),
                    snap_src,
                    g_ui_snap_tex.Get(),
                    snap_idx_draws,
                    snap_inst_draws,
                    static_cast<unsigned long long>(f));
            }
        }
        ReleaseSRWLockExclusive(&g_snap_lock);
    }
}

void STDMETHODCALLTYPE hk_execute_command_lists(
    ID3D12CommandQueue* queue,
    UINT count,
    ID3D12CommandList* const* lists) noexcept {
    if (!g_queue_captured.load(std::memory_order_acquire) &&
        g_active.load(std::memory_order_relaxed) && queue &&
        queue->GetDesc().Type == D3D12_COMMAND_LIST_TYPE_DIRECT) {
        AcquireSRWLockExclusive(&g_gpu_lock);
        if (!g_direct_queue) {
            // Confirm submission originates from the game module rather than an overlay helper.
            void* stack[16]{};
            const WORD frames = CaptureStackBackTrace(1, 16, stack, nullptr);
            bool from_game = (g_game_size == 0);
            for (WORD i = 0; i < frames; ++i) {
                const auto pc = reinterpret_cast<uintptr_t>(stack[i]);
                if (pc >= g_game_base && pc < g_game_base + g_game_size) {
                    from_game = true;
                    break;
                }
            }
            if (from_game) {
                g_direct_queue = queue;
                ComPtr<ID3D12Device> dev;
                if (SUCCEEDED(queue->GetDevice(IID_PPV_ARGS(&dev)))) {
                    g_device = dev.Get();
                }
                g_queue_captured.store(true, std::memory_order_release);
            }
        }
        ReleaseSRWLockExclusive(&g_gpu_lock);
    }
    g_orig_execute(queue, count, lists);
}

bool inspect_ui_alpha(
    ID3D12Device* dev,
    ID3D12CommandQueue* queue,
    ID3D12Resource* res,
    D3D12_RESOURCE_STATES state,
    uint32_t& out_nonopaque,
    uint32_t& out_nb) noexcept {
    out_nonopaque = 0;
    out_nb = 0;
    if (!dev || !queue || !res || !g_ring.ready) return false;
    const D3D12_RESOURCE_DESC desc = res->GetDesc();
    if (desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || desc.Width == 0 || desc.Height == 0) {
        return false;
    }
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT fp{};
    UINT64 total_bytes = 0;
    dev->GetCopyableFootprints(&desc, 0, 1, 0, &fp, nullptr, nullptr, &total_bytes);
    if (total_bytes == 0) return false;
    D3D12_HEAP_PROPERTIES hp{};
    hp.Type = D3D12_HEAP_TYPE_READBACK;
    D3D12_RESOURCE_DESC rb_desc{};
    rb_desc.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
    rb_desc.Width = total_bytes;
    rb_desc.Height = 1;
    rb_desc.DepthOrArraySize = 1;
    rb_desc.MipLevels = 1;
    rb_desc.SampleDesc.Count = 1;
    rb_desc.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    ComPtr<ID3D12Resource> rb;
    if (FAILED(dev->CreateCommittedResource(
            &hp, D3D12_HEAP_FLAG_NONE, &rb_desc,
            D3D12_RESOURCE_STATE_COPY_DEST, nullptr, IID_PPV_ARGS(&rb)))) {
        return false;
    }
    auto* cl = g_ring.begin();
    if (!cl) return false;
    emit_transition(cl, res, state, D3D12_RESOURCE_STATE_COPY_SOURCE);
    D3D12_TEXTURE_COPY_LOCATION d{}, s{};
    d.pResource = rb.Get();
    d.Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
    d.PlacedFootprint = fp;
    s.pResource = res;
    s.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    s.SubresourceIndex = 0;
    cl->CopyTextureRegion(&d, 0, 0, 0, &s, nullptr);
    emit_transition(cl, res, D3D12_RESOURCE_STATE_COPY_SOURCE, state);
    g_ring.submit(queue);
    g_ring.wait(g_ring.next_fence);
    void* mapped = nullptr;
    D3D12_RANGE rng{0, static_cast<SIZE_T>(total_bytes)};
    if (FAILED(rb->Map(0, &rng, &mapped)) || !mapped) return false;
    const auto* px_base = static_cast<const uint8_t*>(mapped) + fp.Offset;
    const uint32_t w = static_cast<uint32_t>(desc.Width);
    const uint32_t h = desc.Height;
    for (uint32_t y = 0; y < h; y += 8) {
        const auto* row = px_base + static_cast<size_t>(y) * fp.Footprint.RowPitch;
        for (uint32_t x = 0; x < w; x += 8) {
            const uint8_t r = row[x * 4 + 0];
            const uint8_t g = row[x * 4 + 1];
            const uint8_t b = row[x * 4 + 2];
            const uint8_t a = row[x * 4 + 3];
            // Count both fully transparent (a == 0) and semi-transparent scrim pixels (0 < a < 255):
            // full-screen menus (Pause, Select Profile, Quit modal, Map) dim the entire canvas with
            // 0 < a < 255 so a == 0 is zero even though the overlay is translucent.
            if (a < 255) ++out_nonopaque;
            if (r || g || b) ++out_nb;
        }
    }
    D3D12_RANGE written{0, 0};
    rb->Unmap(0, &written);
    return true;
}

bool draw_sbs_scaled(
    ID3D12Device* dev,
    ID3D12CommandQueue* queue,
    ID3D12Resource* backbuffer,
    UINT bb_idx,
    const D3D12_RESOURCE_DESC& bb_desc,
    UINT half_w,
    ID3D12Resource* left_tex,
    D3D12_RESOURCE_STATES st_l,
    ID3D12Resource* right_tex,
    D3D12_RESOURCE_STATES st_r,
    ID3D12Resource* ui_tex,
    D3D12_RESOURCE_STATES st_ui,
    bool right_eye_has_baked_ui = false) noexcept {
    if (!dev || !queue || !backbuffer || !left_tex || !right_tex || half_w == 0 || bb_desc.Height == 0) {
        return false;
    }
    if (!g_ui_blend.ensure(dev, bb_desc.Format)) {
        return false;
    }
    auto* cl = g_ring.begin();
    if (!cl) {
        return false;
    }
    const UINT rtv_slot = bb_idx % 4;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv_cpu = g_ui_blend.rtv_heap->GetCPUDescriptorHandleForHeapStart();
    rtv_cpu.ptr += static_cast<SIZE_T>(rtv_slot) * g_ui_blend.rtv_inc;
    if (g_ui_blend.rtv_bb[rtv_slot] != backbuffer) {
        D3D12_RENDER_TARGET_VIEW_DESC rtvd{};
        rtvd.Format = unorm_view_format(bb_desc.Format);
        rtvd.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D;
        dev->CreateRenderTargetView(backbuffer, &rtvd, rtv_cpu);
        g_ui_blend.rtv_bb[rtv_slot] = backbuffer;
    }

    if (!g_ui_blend.cached_valid ||
        g_ui_blend.cached_eye0 != left_tex ||
        g_ui_blend.cached_eye1 != right_tex ||
        g_ui_blend.cached_ui != ui_tex) {
        const D3D12_RESOURCE_DESC l_desc = left_tex->GetDesc();
        const D3D12_RESOURCE_DESC r_desc = right_tex->GetDesc();
        const DXGI_FORMAT ui_fmt = ui_tex ? ui_tex->GetDesc().Format : DXGI_FORMAT_R8G8B8A8_UNORM;
        auto make_srv = [&](UINT slot, ID3D12Resource* res, DXGI_FORMAT fmt) {
            D3D12_SHADER_RESOURCE_VIEW_DESC srvd{};
            srvd.Format = unorm_view_format(fmt);
            srvd.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D;
            srvd.Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
            srvd.Texture2D.MipLevels = 1;
            D3D12_CPU_DESCRIPTOR_HANDLE h = g_ui_blend.srv_heap->GetCPUDescriptorHandleForHeapStart();
            h.ptr += static_cast<SIZE_T>(slot) * g_ui_blend.srv_inc;
            dev->CreateShaderResourceView(res, &srvd, h);
        };
        make_srv(0, left_tex, l_desc.Format);
        make_srv(1, ui_tex, ui_fmt);
        make_srv(2, right_tex, r_desc.Format);
        make_srv(3, ui_tex, ui_fmt);
        g_ui_blend.cached_eye0 = left_tex;
        g_ui_blend.cached_eye1 = right_tex;
        g_ui_blend.cached_ui = ui_tex;
        g_ui_blend.cached_valid = true;
    }

    emit_transition(cl, left_tex, st_l, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    if (right_tex != left_tex) {
        emit_transition(cl, right_tex, st_r, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    }
    if (ui_tex) {
        emit_transition(cl, ui_tex, st_ui, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    }
    emit_transition(cl, backbuffer, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);

    ID3D12DescriptorHeap* heaps[] = {g_ui_blend.srv_heap.Get()};
    const bool blend_ui_left = (ui_tex != nullptr);
    const bool blend_ui_right = (ui_tex != nullptr) && !right_eye_has_baked_ui;
    auto pick_pso = [&](bool with_ui) -> ID3D12PipelineState* {
        if (g_cfg.compositor_fxaa) {
            return with_ui ? g_ui_blend.pso_fxaa.Get() : g_ui_blend.pso_fxaa_no_ui.Get();
        }
        return with_ui ? g_ui_blend.pso_fast.Get() : g_ui_blend.pso_fast_no_ui.Get();
    };
    ID3D12PipelineState* const pso_l = pick_pso(blend_ui_left);
    ID3D12PipelineState* const pso_r = pick_pso(blend_ui_right);
    cl->SetDescriptorHeaps(1, heaps);
    cl->SetGraphicsRootSignature(g_ui_blend.root_sig.Get());
    cl->SetPipelineState(pso_l);
    cl->IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    cl->OMSetRenderTargets(1, &rtv_cpu, FALSE, nullptr);

    const D3D12_GPU_DESCRIPTOR_HANDLE srv_gpu = g_ui_blend.srv_heap->GetGPUDescriptorHandleForHeapStart();

    D3D12_VIEWPORT vp_l{0.0f, 0.0f, static_cast<float>(half_w), static_cast<float>(bb_desc.Height), 0.0f, 1.0f};
    D3D12_RECT sc_l{0, 0, static_cast<LONG>(half_w), static_cast<LONG>(bb_desc.Height)};
    cl->RSSetViewports(1, &vp_l);
    cl->RSSetScissorRects(1, &sc_l);
    cl->SetGraphicsRootDescriptorTable(0, srv_gpu);
    cl->DrawInstanced(3, 1, 0, 0);

    if (pso_r != pso_l) {
        cl->SetPipelineState(pso_r);
    }
    D3D12_VIEWPORT vp_r{static_cast<float>(half_w), 0.0f, static_cast<float>(half_w), static_cast<float>(bb_desc.Height), 0.0f, 1.0f};
    D3D12_RECT sc_r{static_cast<LONG>(half_w), 0, static_cast<LONG>(half_w * 2), static_cast<LONG>(bb_desc.Height)};
    cl->RSSetViewports(1, &vp_r);
    cl->RSSetScissorRects(1, &sc_r);
    D3D12_GPU_DESCRIPTOR_HANDLE srv_gpu_r = srv_gpu;
    srv_gpu_r.ptr += static_cast<UINT64>(2) * g_ui_blend.srv_inc;
    cl->SetGraphicsRootDescriptorTable(0, srv_gpu_r);
    cl->DrawInstanced(3, 1, 0, 0);

    emit_transition(cl, backbuffer, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
    if (ui_tex) {
        emit_transition(cl, ui_tex, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, st_ui);
    }
    if (right_tex != left_tex) {
        emit_transition(cl, right_tex, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, st_r);
    }
    emit_transition(cl, left_tex, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, st_l);

    g_ring.submit(queue);
    return true;
}

HRESULT STDMETHODCALLTYPE hk_present(IDXGISwapChain* swap, UINT sync_interval, UINT flags) noexcept {
    static thread_local bool t_in_present = false;
    if (t_in_present || !g_active.load(std::memory_order_acquire) || !swap) {
        return g_orig_present(swap, sync_interval, flags);
    }
    if ((flags & DXGI_PRESENT_TEST) != 0) {
        return g_orig_present(swap, sync_interval, flags);
    }
    struct PresentScope {
        bool& flag;
        ~PresentScope() noexcept { flag = false; }
    } scope{(t_in_present = true, t_in_present)};

    attach_window_spoof(swap);
    sm2sbs::live::poll();

    const bool toggle_down = (GetAsyncKeyState(VK_F8) < 0) || is_gamepad_2d_combo_down();
    const bool prev_toggle = g_prev_toggle_down.exchange(toggle_down, std::memory_order_relaxed);
    if (toggle_down && !prev_toggle) {
        const bool was_2d = g_force_2d.load(std::memory_order_relaxed);
        const bool was_3d = g_force_3d.load(std::memory_order_relaxed);
        const bool next_2d = !was_2d && !was_3d;
        const bool next_3d = was_2d;
        g_force_2d.store(next_2d, std::memory_order_release);
        g_force_3d.store(next_3d, std::memory_order_release);
        Logger::instance().write("[flat3d-sm2] hotkey: F8/Back+LB -> %s",
                                 next_2d ? "force-2D" : (next_3d ? "force-3D" : "auto"));
    }

    const bool probe_down = (GetAsyncKeyState(VK_F9) < 0);
    const bool prev_probe = g_prev_probe_down.exchange(probe_down, std::memory_order_relaxed);
    bool file_probe = false;
    static uint32_t g_probe_file_div = 0;
    if ((++g_probe_file_div % 30u) == 0u) {
        const std::filesystem::path trig = probe_output_dir() / L"probe.trigger";
        if (GetFileAttributesW(trig.c_str()) != INVALID_FILE_ATTRIBUTES) {
            DeleteFileW(trig.c_str());
            file_probe = true;
        }
    }
    if ((probe_down && !prev_probe) || file_probe) {
        AcquireSRWLockExclusive(&g_gpu_lock);
        g_probe_active = true;
        g_probe_active_a.store(true, std::memory_order_release);
        g_probe_start_frame = g_latest_pair_frame.load(std::memory_order_relaxed);
        g_probe_count = 0;
        ++g_probe_seq;
        for (auto& c : g_probe_cands) c.res.Reset();
        ReleaseSRWLockExclusive(&g_gpu_lock);
        Logger::instance().write(
            "[flat3d-sm2] probe #%u triggered (%s)",
            g_probe_seq,
            file_probe ? "file" : "F9");
    }

    const bool menu_2d =
        sm2sbs::live::force_2d() ||
        g_force_2d.load(std::memory_order_acquire) ||
        (g_auto_2d_mode.load(std::memory_order_acquire) && !g_force_3d.load(std::memory_order_acquire));
    ComPtr<IDXGISwapChain3> swap3;
    if (SUCCEEDED(swap->QueryInterface(IID_PPV_ARGS(&swap3))) &&
        (menu_2d || g_latest_pair_frame.load(std::memory_order_acquire) > 0)) {
        ID3D12CommandQueue* queue = nullptr;
        ID3D12Device* dev = nullptr;
        ComPtr<ID3D12Resource> eye0;
        ComPtr<ID3D12Resource> eye1;
        ComPtr<ID3D12Resource> ui_tex;
        ComPtr<ID3D12Resource> mono_tex;
        D3D12_RESOURCE_STATES st_l = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
        D3D12_RESOURCE_STATES st_r = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
        D3D12_RESOURCE_STATES st_ui = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
        D3D12_RESOURCE_STATES st_mono = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;

        AcquireSRWLockExclusive(&g_gpu_lock);
        const bool has_coherent_tex = (g_coherent_ui_tex != nullptr);
        const uint64_t cur_frame = g_latest_pair_frame.load(std::memory_order_relaxed);
        const uint64_t last_touch = g_ui_touch_a.load(std::memory_order_relaxed);
        const uint64_t last_mono_touch = g_mono_touch_a.load(std::memory_order_relaxed);
        static uint32_t g_ui_rescan_tick = 0;
        ++g_ui_rescan_tick;
        if (menu_2d && !g_prev_menu_2d) {
            g_menu_2d_enter_frame = cur_frame;
        } else if (!menu_2d && g_prev_menu_2d) {
            // Expire any 2D menu snapshot when resuming 3D gameplay so Pause/Title menus never flash on frame 1 (#555).
            g_ui_snap_frame.store(0, std::memory_order_release);
        }
        g_prev_menu_2d = menu_2d;
        const uint64_t mono_ref_frame = std::max(last_mono_touch, g_menu_2d_enter_frame);
        if (menu_2d && g_mono_tex && cur_frame > mono_ref_frame + 30) {
            g_mono_tex.Reset();
            g_mono_ptr.store(nullptr, std::memory_order_relaxed);
            refresh_all_tracked();
        }
        const bool snap_ready = g_ui_snap_verified_a.load(std::memory_order_acquire);
        const bool stale_ui = !has_coherent_tex && !snap_ready && g_ui_tex && cur_frame > last_touch + 60;
        // Only scan for mono_tex while menu_2d is active so 3D gameplay never stalls on D3D12 readback (#555).
        const bool want_initial_ui =
            ((!g_ui_tex && !snap_ready) || (menu_2d && !g_mono_tex)) && (g_ui_rescan_tick % 30u) == 1u;
        const bool upgrade_scan = (!has_coherent_tex && !snap_ready && g_ui_tex && !g_ui_is_root) && (g_ui_rescan_tick % 120u) == 0u;
        if (!g_reacquire_ui && (stale_ui || want_initial_ui || upgrade_scan)) {
            g_reacquire_ui = true;
            g_reacquire_was_stale = stale_ui;
            g_reacquire_start_frame = g_ui_rescan_tick;
            g_reacquire_count = 0;
            for (auto& c : g_reacquire_cands) c = ReacquireCand{};
            refresh_all_tracked();
            if (stale_ui) {
                g_ui_is_root = false;
                Logger::instance().write("[flat3d-sm2] stale Coherent UI overlay check; non-destructive re-scan");
            }
        }
        bool ui_validated = g_ui_validated;
        bool ui_state_known = false;
        bool reacquire_was_stale = g_reacquire_was_stale;
        bool do_reacquire_scan = false;
        ReacquireCand snap_cands[16]{};
        size_t snap_count = 0;
        if (g_reacquire_ui && g_ui_rescan_tick >= g_reacquire_start_frame + 5) {
            if (g_reacquire_count > 0) {
                do_reacquire_scan = true;
                snap_count = g_reacquire_count;
                for (size_t k = 0; k < snap_count; ++k) {
                    snap_cands[k] = g_reacquire_cands[k];
                }
            } else {
                g_reacquire_ui = false;
                g_reacquire_was_stale = false;
                refresh_all_tracked();
            }
        }
        bool do_probe_dump = false;
        uint32_t probe_seq = g_probe_seq;
        ReacquireCand snap_probe[16]{};
        size_t snap_probe_count = 0;
        if (g_probe_active && cur_frame >= g_probe_start_frame + 10) {
            do_probe_dump = true;
            snap_probe_count = g_probe_count;
            for (size_t k = 0; k < snap_probe_count; ++k) {
                snap_probe[k] = g_probe_cands[k];
                g_probe_cands[k].res.Reset();
            }
            g_probe_count = 0;
            g_probe_active = false;
            g_probe_active_a.store(false, std::memory_order_release);
        }
        queue = g_direct_queue;
        dev = g_device;
        eye0 = g_eye_tex[0];
        eye1 = g_eye_tex[1];
        ui_tex = g_ui_tex;
        mono_tex = g_mono_tex;
        if (g_eye_state_known_a[0].load(std::memory_order_relaxed)) st_l = g_eye_state_a[0].load(std::memory_order_relaxed);
        if (g_eye_state_known_a[1].load(std::memory_order_relaxed)) st_r = g_eye_state_a[1].load(std::memory_order_relaxed);
        st_ui = g_ui_state_a.load(std::memory_order_relaxed);
        ui_state_known = g_ui_state_known_a.load(std::memory_order_relaxed);
        st_mono = g_mono_state_a.load(std::memory_order_relaxed);
        const bool need_coherent_diag =
            has_coherent_tex && !g_coherent_diag_logged && ui_state_known &&
            g_primary_rested.load(std::memory_order_relaxed) &&
            g_composited_frames.load(std::memory_order_relaxed) >= 60;
        if (need_coherent_diag) {
            g_coherent_diag_logged = true;
        }
        ReleaseSRWLockExclusive(&g_gpu_lock);

        if (queue && dev && (menu_2d || (eye0 && eye1))) {
            ComPtr<ID3D12Device> swap_dev;
            if (SUCCEEDED(swap3->GetDevice(IID_PPV_ARGS(&swap_dev))) && swap_dev.Get() == dev) {
                if (!g_ring.ready) {
                    g_ring.init(dev);
                }
                ComPtr<ID3D12Resource> ui_snap;
                uint64_t ui_snap_frame = 0;
                uint64_t ui_snap_count = 0;
                ID3D12Resource* ui_snap_src = nullptr;
                bool ui_snap_verified = false;
                {
                    AcquireSRWLockShared(&g_snap_lock);
                    ui_snap = g_ui_snap_tex;
                    ui_snap_frame = g_ui_snap_frame.load(std::memory_order_relaxed);
                    ui_snap_count = g_ui_snap_count.load(std::memory_order_relaxed);
                    ui_snap_src = g_ui_snap_last_src.load(std::memory_order_relaxed);
                    ui_snap_verified = g_ui_snap_verified;
                    ReleaseSRWLockShared(&g_snap_lock);
                }
                if (g_ring.ready && ui_snap && ui_snap_count > 0 && !ui_snap_verified) {
                    uint32_t nonopaque = 0, nb = 0;
                    if (inspect_ui_alpha(
                            dev, queue, ui_snap.Get(),
                            D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, nonopaque, nb)) {
                        if (nonopaque >= 16 && nb >= 4) {
                            AcquireSRWLockExclusive(&g_snap_lock);
                            if (g_ui_snap_tex.Get() == ui_snap.Get()) {
                                g_ui_snap_verified = true;
                                g_ui_snap_verified_a.store(true, std::memory_order_release);
                                ui_snap_verified = true;
                            }
                            ReleaseSRWLockExclusive(&g_snap_lock);
                            Logger::instance().write(
                                "[flat3d-sm2] ui-snap verified: snap=%p src=%p nonopaque=%u nb=%u snaps=%llu",
                                ui_snap.Get(), ui_snap_src, nonopaque, nb,
                                static_cast<unsigned long long>(ui_snap_count));
                        } else if (ui_snap_src) {
                            g_ui_snap_rejected.store(ui_snap_src, std::memory_order_relaxed);
                            AcquireSRWLockExclusive(&g_snap_lock);
                            g_ui_snap_count.store(0, std::memory_order_release);
                            ReleaseSRWLockExclusive(&g_snap_lock);
                            ui_snap_count = 0;
                            Logger::instance().write(
                                "[flat3d-sm2] ui-snap rejected opaque target src=%p (nonopaque=%u nb=%u)",
                                ui_snap_src, nonopaque, nb);
                        }
                    }
                }
                if (g_ring.ready && do_reacquire_scan) {
                    ID3D12Resource* winner = nullptr;
                    D3D12_RESOURCE_STATES winner_st = D3D12_RESOURCE_STATE_GENERIC_READ;
                    uint32_t win_nonopaque = 0, win_nb = 0;
                    uint64_t win_seq = 0, max_coherent_seq = 0;
                    uint32_t cur_ui_nb = 0;
                    uint64_t cur_ui_seq = 0;
                    bool cur_ui_seen = false;
                    for (size_t k = 0; k < snap_count; ++k) {
                        if (snap_cands[k].saw_coherent_generic && snap_cands[k].last_rt_seq > max_coherent_seq) {
                            max_coherent_seq = snap_cands[k].last_rt_seq;
                        }
                    }
                    for (size_t k = 0; k < snap_count; ++k) {
                        if (!snap_cands[k].res) continue;
                        uint32_t nonopaque = 0, nb = 0;
                        if (inspect_ui_alpha(dev, queue, snap_cands[k].res.Get(), snap_cands[k].state, nonopaque, nb)) {
                            if (ui_tex && snap_cands[k].res.Get() == ui_tex.Get()) {
                                cur_ui_seen = true;
                                cur_ui_nb = nb;
                                cur_ui_seq = snap_cands[k].last_rt_seq;
                            }
                            if (snap_cands[k].saw_mono_psr && !snap_cands[k].saw_coherent_generic && nonopaque == 0 && nb > 4000) {
                                if (!g_mono_tex) {
                                    AcquireSRWLockExclusive(&g_gpu_lock);
                                    if (!g_mono_tex) {
                                        g_mono_tex = snap_cands[k].res;
                                        g_mono_state = snap_cands[k].state;
                                        g_mono_last_touch_frame = cur_frame;
                                        g_mono_ptr.store(snap_cands[k].res.Get(), std::memory_order_relaxed);
                                        g_mono_state_a.store(snap_cands[k].state, std::memory_order_relaxed);
                                        g_mono_touch_a.store(cur_frame, std::memory_order_relaxed);
                                        mono_tex = g_mono_tex;
                                        st_mono = snap_cands[k].state;
                                        Logger::instance().write(
                                            "[flat3d-sm2] acquired 2D mono frame res=%p (nonopaque=0 nonblack=%u)",
                                            snap_cands[k].res.Get(), nb);
                                    }
                                    ReleaseSRWLockExclusive(&g_gpu_lock);
                                }
                            } else if ((snap_cands[k].saw_coherent_generic || snap_cands[k].saw_mono_psr) &&
                                       nonopaque >= 16 && nb >= 4) {
                                if (nb > win_nb || (nb == win_nb && snap_cands[k].last_rt_seq > win_seq)) {
                                    winner = snap_cands[k].res.Get();
                                    winner_st = snap_cands[k].state;
                                    win_nonopaque = nonopaque;
                                    win_nb = nb;
                                    win_seq = snap_cands[k].last_rt_seq;
                                }
                            }
                        }
                    }
                    AcquireSRWLockExclusive(&g_gpu_lock);
                    const bool allow_adopt =
                        !g_coherent_ui_tex &&
                        winner != nullptr &&
                        (!g_ui_tex ||
                         reacquire_was_stale ||
                         winner == g_ui_tex.Get() ||
                         !cur_ui_seen ||
                         win_nb > cur_ui_nb ||
                         (win_nb == cur_ui_nb && win_seq > cur_ui_seq));
                    if (allow_adopt) {
                        const bool changed = (g_ui_tex.Get() != winner);
                        g_ui_tex = winner;
                        g_ui_validated = true;
                        ui_validated = true;
                        if (win_seq == max_coherent_seq && max_coherent_seq > 0) {
                            g_ui_is_root = true;
                        }
                        g_ui_state = winner_st;
                        g_ui_state_known = true;
                        g_ui_last_touch_frame = g_latest_pair_frame.load(std::memory_order_relaxed);
                        g_ui_ptr.store(winner, std::memory_order_relaxed);
                        g_ui_state_a.store(winner_st, std::memory_order_relaxed);
                        g_ui_state_known_a.store(true, std::memory_order_relaxed);
                        ui_state_known = true;
                        g_ui_touch_a.store(g_ui_last_touch_frame, std::memory_order_relaxed);
                        g_reacquire_ui = false;
                        g_reacquire_was_stale = false;
                        g_reacquire_count = 0;
                        for (auto& c : g_reacquire_cands) c = ReacquireCand{};
                        refresh_all_tracked();
                        ui_tex = g_ui_tex;
                        st_ui = winner_st;
                        if (changed) {
                            Logger::instance().write(
                                "[flat3d-sm2] acquired Coherent UI overlay res=%p (nonopaque=%u nonblack=%u root=%d)",
                                winner, win_nonopaque, win_nb, g_ui_is_root ? 1 : 0);
                        }
                    } else {
                        if (g_ui_tex && cur_ui_seen && cur_ui_seq == max_coherent_seq && max_coherent_seq > 0) {
                            g_ui_is_root = true;
                        }
                        g_reacquire_ui = false;
                        g_reacquire_was_stale = false;
                        g_reacquire_count = 0;
                        for (auto& c : g_reacquire_cands) c = ReacquireCand{};
                        refresh_all_tracked();
                    }
                    ReleaseSRWLockExclusive(&g_gpu_lock);
                }
                const UINT bb_idx = swap3->GetCurrentBackBufferIndex();
                ComPtr<ID3D12Resource> backbuffer;
                if (g_ring.ready && SUCCEEDED(swap3->GetBuffer(bb_idx, IID_PPV_ARGS(&backbuffer)))) {
                    SpoofBypassGuard bypass;
                    const D3D12_RESOURCE_DESC bb_desc = backbuffer->GetDesc();
                    const bool bb_full_sbs =
                        bb_desc.Width >= g_cfg.sbs_width && bb_desc.Height >= g_cfg.sbs_height;
                    g_bb_full_sbs.store(bb_full_sbs, std::memory_order_release);
                    const UINT half_w = static_cast<UINT>(bb_desc.Width / 2);

                    if (do_probe_dump) {
                        ReacquireCand dump_list[16]{};
                        size_t dump_count = 0;
                        auto add_dump = [&](ID3D12Resource* res, D3D12_RESOURCE_STATES st) {
                            if (!res || dump_count >= 16) return;
                            for (size_t k = 0; k < dump_count; ++k) {
                                if (dump_list[k].res.Get() == res) return;
                            }
                            const D3D12_RESOURCE_DESC d = res->GetDesc();
                            dump_list[dump_count].res = res;
                            dump_list[dump_count].state = st;
                            dump_list[dump_count].width = static_cast<uint32_t>(d.Width);
                            dump_list[dump_count].height = static_cast<uint32_t>(d.Height);
                            dump_list[dump_count].fmt = d.Format;
                            ++dump_count;
                        };
                        add_dump(eye0.Get(), st_l);
                        add_dump(ui_snap.Get(), D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
                        add_dump(ui_tex.Get(), st_ui);
                        add_dump(backbuffer.Get(), D3D12_RESOURCE_STATE_PRESENT);
                        for (size_t k = 0; k < snap_probe_count; ++k) {
                            add_dump(snap_probe[k].res.Get(), snap_probe[k].state);
                        }
                        RECT real_cr{}, spoof_cr{};
                        if (g_hwnd) {
                            {
                                SpoofBypassGuard bypass;
                                GetClientRect(g_hwnd, &real_cr);
                            }
                            GetClientRect(g_hwnd, &spoof_cr);
                        }
                        Logger::instance().write(
                            "[flat3d-sm2] probe #%u summary: real_client=%ldx%ld spoof_client=%ldx%ld bb=%llux%u cands=%zu eye0=%p eye1=%p ui=%p mono=%p",
                            probe_seq,
                            real_cr.right - real_cr.left,
                            real_cr.bottom - real_cr.top,
                            spoof_cr.right - spoof_cr.left,
                            spoof_cr.bottom - spoof_cr.top,
                            static_cast<unsigned long long>(bb_desc.Width),
                            static_cast<unsigned>(bb_desc.Height),
                            dump_count,
                            eye0.Get(),
                            eye1.Get(),
                            ui_tex.Get(),
                            mono_tex.Get());
                        const std::filesystem::path out_dir = probe_output_dir();
                        for (size_t k = 0; k < dump_count; ++k) {
                            ID3D12Resource* res = dump_list[k].res.Get();
                            if (!res) continue;
                            const char* tag = "";
                            if (res == eye0.Get()) tag = "[eye0]";
                            else if (res == eye1.Get()) tag = "[eye1]";
                            else if (res == ui_snap.Get()) tag = "[ui_snap]";
                            else if (res == ui_tex.Get()) tag = "[ui]";
                            else if (res == mono_tex.Get()) tag = "[mono]";
                            else if (res == backbuffer.Get()) tag = "[bb]";
                            const D3D12_RESOURCE_DESC desc = res->GetDesc();
                            D3D12_PLACED_SUBRESOURCE_FOOTPRINT fp{};
                            UINT64 total_bytes = 0;
                            dev->GetCopyableFootprints(&desc, 0, 1, 0, &fp, nullptr, nullptr, &total_bytes);
                            if (total_bytes == 0) continue;
                            D3D12_HEAP_PROPERTIES hp{};
                            hp.Type = D3D12_HEAP_TYPE_READBACK;
                            D3D12_RESOURCE_DESC rb_desc{};
                            rb_desc.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
                            rb_desc.Width = total_bytes;
                            rb_desc.Height = 1;
                            rb_desc.DepthOrArraySize = 1;
                            rb_desc.MipLevels = 1;
                            rb_desc.SampleDesc.Count = 1;
                            rb_desc.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
                            ComPtr<ID3D12Resource> rb;
                            if (FAILED(dev->CreateCommittedResource(
                                    &hp, D3D12_HEAP_FLAG_NONE, &rb_desc,
                                    D3D12_RESOURCE_STATE_COPY_DEST, nullptr, IID_PPV_ARGS(&rb)))) {
                                continue;
                            }
                            if (auto* cl = g_ring.begin()) {
                                emit_transition(cl, res, dump_list[k].state, D3D12_RESOURCE_STATE_COPY_SOURCE);
                                D3D12_TEXTURE_COPY_LOCATION d{}, s{};
                                d.pResource = rb.Get();
                                d.Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
                                d.PlacedFootprint = fp;
                                s.pResource = res;
                                s.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
                                s.SubresourceIndex = 0;
                                cl->CopyTextureRegion(&d, 0, 0, 0, &s, nullptr);
                                emit_transition(cl, res, D3D12_RESOURCE_STATE_COPY_SOURCE, dump_list[k].state);
                                g_ring.submit(queue);
                                g_ring.wait(g_ring.next_fence);
                                void* mapped = nullptr;
                                D3D12_RANGE rng{0, static_cast<SIZE_T>(total_bytes)};
                                if (SUCCEEDED(rb->Map(0, &rng, &mapped)) && mapped) {
                                    const auto* px_base = static_cast<const uint8_t*>(mapped) + fp.Offset;
                                    uint32_t a0 = 0, amid = 0, a255 = 0, nb = 0;
                                    for (uint32_t y = 0; y < dump_list[k].height; y += 4) {
                                        const auto* row = px_base + static_cast<size_t>(y) * fp.Footprint.RowPitch;
                                        for (uint32_t x = 0; x < dump_list[k].width; x += 4) {
                                            const uint8_t r = row[x * 4 + 0];
                                            const uint8_t g = row[x * 4 + 1];
                                            const uint8_t b = row[x * 4 + 2];
                                            const uint8_t a = row[x * 4 + 3];
                                            if (a == 0) ++a0;
                                            else if (a == 255) ++a255;
                                            else ++amid;
                                            if (r || g || b) ++nb;
                                        }
                                    }
                                    char fname[96]{};
                                    std::snprintf(
                                        fname, sizeof(fname), "probe_%u_%zu_%ux%u.bmp",
                                        probe_seq, k, dump_list[k].width, dump_list[k].height);
                                    const std::filesystem::path bmp_path = out_dir / fname;
                                    write_probe_bmp(
                                        bmp_path, px_base, fp.Footprint.RowPitch,
                                        dump_list[k].width, dump_list[k].height,
                                        is_bgra_fmt(dump_list[k].fmt));
                                    D3D12_RANGE written{0, 0};
                                    rb->Unmap(0, &written);
                                    Logger::instance().write(
                                        "[flat3d-sm2] probe #%u cand[%zu]: res=%p %ux%u fmt=%u state=0x%x %s a0=%u amid=%u a255=%u nb=%u bmp=%s",
                                        probe_seq, k, res, dump_list[k].width, dump_list[k].height,
                                        static_cast<unsigned>(dump_list[k].fmt),
                                        static_cast<unsigned>(dump_list[k].state), tag,
                                        a0, amid, a255, nb, fname);
                                }
                            }
                        }
                    }

                    if (need_coherent_diag && g_ring.ready && ui_tex && ui_state_known) {
                        uint32_t nonopaque = 0, nb = 0;
                        if (inspect_ui_alpha(dev, queue, ui_tex.Get(), st_ui, nonopaque, nb)) {
                            Logger::instance().write(
                                "[flat3d-sm2] coherent-ui check: res=%p state=0x%x nonopaque=%u nb=%u rested=%d",
                                ui_tex.Get(),
                                static_cast<unsigned>(st_ui),
                                nonopaque,
                                nb,
                                g_primary_rested.load(std::memory_order_relaxed) ? 1 : 0);
                        }
                    }
                    if (bb_full_sbs && ui_tex && ui_state_known && !ui_validated) {
                        uint32_t nonopaque = 0, nb = 0;
                        if (inspect_ui_alpha(dev, queue, ui_tex.Get(), st_ui, nonopaque, nb) && nonopaque >= 16 && nb >= 4) {
                            AcquireSRWLockExclusive(&g_gpu_lock);
                            if (g_ui_tex.Get() == ui_tex.Get()) {
                                g_ui_validated = true;
                            }
                            ReleaseSRWLockExclusive(&g_gpu_lock);
                            ui_validated = true;
                            Logger::instance().write(
                                "[flat3d-sm2] validated Coherent UI overlay res=%p (nonopaque=%u nb=%u)",
                                ui_tex.Get(), nonopaque, nb);
                        }
                    }

                    if (!bb_full_sbs) {
                        static std::atomic<bool> logged_half{false};
                        if (!logged_half.exchange(true, std::memory_order_relaxed)) {
                            Logger::instance().write(
                                "[flat3d-sm2] compositor: backbuffer %llux%u < %ux%u (Game Mode: set Steam -> Settings -> Display -> Automatically Set Resolution OFF -> %ux%u@60); passing through flat",
                                static_cast<unsigned long long>(bb_desc.Width),
                                static_cast<unsigned>(bb_desc.Height),
                                g_cfg.sbs_width,
                                g_cfg.sbs_height,
                                g_cfg.sbs_width,
                                g_cfg.sbs_height);
                        }
                    } else if (menu_2d && mono_tex && bb_desc.Width >= 2 * half_w && half_w > 0 && bb_desc.Height > 0) {
                        // mono_tex already contains the game's 2D scene + Coherent UI composite; pass nullptr for ui_tex.
                        if (!draw_sbs_scaled(dev, queue, backbuffer.Get(), bb_idx, bb_desc, half_w,
                                             mono_tex.Get(), st_mono, mono_tex.Get(), st_mono,
                                             nullptr, st_ui)) {
                            const D3D12_RESOURCE_DESC m_desc = mono_tex->GetDesc();
                            const UINT copy_w = std::min<UINT>(half_w, static_cast<UINT>(m_desc.Width));
                            const UINT copy_h = std::min<UINT>(static_cast<UINT>(bb_desc.Height), m_desc.Height);
                            if (copy_w > 0 && copy_h > 0) {
                                if (auto* cl = g_ring.begin()) {
                                    emit_transition(cl, mono_tex.Get(), st_mono, D3D12_RESOURCE_STATE_COPY_SOURCE);
                                    emit_transition(cl, backbuffer.Get(), D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_DEST);
                                    copy_region(cl, backbuffer.Get(), 0, 0, mono_tex.Get(), copy_w, copy_h);
                                    copy_region(cl, backbuffer.Get(), half_w, 0, mono_tex.Get(), copy_w, copy_h);
                                    emit_transition(cl, backbuffer.Get(), D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PRESENT);
                                    emit_transition(cl, mono_tex.Get(), D3D12_RESOURCE_STATE_COPY_SOURCE, st_mono);
                                    g_ring.submit(queue);
                                }
                            }
                        }
                    } else if (menu_2d && bb_desc.Width >= 2 * half_w && half_w > 0 && bb_desc.Height > 0) {
                        const UINT src_w = std::min<UINT>(g_cfg.eye_width, static_cast<UINT>(bb_desc.Width));
                        const UINT src_h = std::min<UINT>(g_cfg.eye_height, static_cast<UINT>(bb_desc.Height));
                        if (src_w > 0 && src_h > 0 && ensure_menu_copy_tex(dev, src_w, src_h, bb_desc.Format)) {
                            static uint64_t g_last_menu_frame = UINT64_MAX;
                            static UINT g_last_menu_bb_idx = UINT32_MAX;
                            static uint32_t g_menu_dup_skips = 0;
                            static uint32_t g_menu_blit_logs = 0;
                            const uint64_t cur_frame = g_latest_pair_frame.load(std::memory_order_acquire);
                            if (cur_frame > 0 && cur_frame == g_last_menu_frame && bb_idx == g_last_menu_bb_idx) {
                                if (g_menu_dup_skips < 5) {
                                    ++g_menu_dup_skips;
                                    Logger::instance().write(
                                        "[flat3d-sm2] menu_2d: skipped duplicate Present frame=%llu bb=%u",
                                        static_cast<unsigned long long>(cur_frame),
                                        bb_idx);
                                }
                            } else {
                                g_last_menu_frame = cur_frame;
                                g_last_menu_bb_idx = bb_idx;
                                // When backbuffer == 3840x1080 without resource-desc spoofing, game centers 1920x1080;
                                // when backbuffer == 5760x1620 with 1920x1080 resource-desc spoofing, game renders at (0,0).
                                const UINT src_x = (bb_desc.Height == g_cfg.sbs_height && bb_desc.Width > src_w)
                                    ? static_cast<UINT>((bb_desc.Width - src_w) / 2)
                                    : 0u;
                                if (g_menu_blit_logs < 5) {
                                    ++g_menu_blit_logs;
                                    Logger::instance().write(
                                        "[flat3d-sm2] menu_2d: blit frame=%llu bb=%u src=(%u,0,%ux%u) swap=%p",
                                        static_cast<unsigned long long>(cur_frame),
                                        bb_idx,
                                        src_x,
                                        src_w,
                                        src_h,
                                        swap);
                                }
                                bool copied = false;
                                if (auto* cl = g_ring.begin()) {
                                    emit_transition(cl, backbuffer.Get(), D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_SOURCE);
                                    copy_subrect(cl, g_menu_copy_tex.Get(), 0, 0, backbuffer.Get(), src_x, 0, src_w, src_h);
                                    emit_transition(cl, backbuffer.Get(), D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT);
                                    g_ring.submit(queue);
                                    copied = true;
                                }
                                if (copied) {
                                    draw_sbs_scaled(
                                        dev, queue, backbuffer.Get(), bb_idx, bb_desc, half_w,
                                        g_menu_copy_tex.Get(), D3D12_RESOURCE_STATE_COPY_DEST,
                                        g_menu_copy_tex.Get(), D3D12_RESOURCE_STATE_COPY_DEST,
                                        nullptr, st_ui);
                                    g_ring.wait(g_ring.next_fence);
                                }
                            }
                        }
                    } else if (!menu_2d && eye0 && eye1) {
                    const D3D12_RESOURCE_DESC l_desc = eye0->GetDesc();
                    const D3D12_RESOURCE_DESC r_desc = eye1->GetDesc();

                    const UINT copy_w = std::min<UINT>({
                        half_w,
                        static_cast<UINT>(l_desc.Width),
                        static_cast<UINT>(r_desc.Width),
                    });
                    const UINT copy_h = std::min<UINT>({
                        bb_desc.Height,
                        l_desc.Height,
                        r_desc.Height,
                    });

                    if (copy_w > 0 && copy_h > 0 && bb_desc.Width >= 2 * copy_w) {
                        const bool primary_rested = g_primary_rested.load(std::memory_order_acquire);
                        const bool use_snap =
                            primary_rested &&
                            ui_snap_verified && ui_snap != nullptr && ui_snap_count > 0 &&
                            ui_snap_frame > 0 && cur_frame <= ui_snap_frame + 600;
                        ID3D12Resource* const active_ui = use_snap
                            ? ui_snap.Get()
                            : ((ui_validated && ui_state_known) ? ui_tex.Get() : nullptr);
                        const D3D12_RESOURCE_STATES active_ui_st = use_snap
                            ? D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE
                            : st_ui;
                        if (draw_sbs_scaled(dev, queue, backbuffer.Get(), bb_idx, bb_desc, half_w,
                                            eye0.Get(), st_l, eye1.Get(), st_r,
                                            active_ui, active_ui_st, primary_rested)) {
                            const uint64_t comp = g_composited_frames.fetch_add(1, std::memory_order_relaxed) + 1;
                            if (comp == 1) {
                                Logger::instance().write(
                                    "[flat3d-sm2] compositor: first 3D+UI SBS frame composited bb=%llux%u copy=%ux%u half_w=%u ui=%p snap=%d",
                                    static_cast<unsigned long long>(bb_desc.Width),
                                    static_cast<unsigned>(bb_desc.Height),
                                    copy_w,
                                    copy_h,
                                    half_w,
                                    active_ui,
                                    use_snap ? 1 : 0);
                            }
                            static LARGE_INTEGER perf_freq{};
                            static LARGE_INTEGER last_qpc{};
                            static uint64_t last_comp = 0;
                            static uint64_t last_stereo_frame = 0;
                            if (perf_freq.QuadPart == 0) {
                                QueryPerformanceFrequency(&perf_freq);
                                QueryPerformanceCounter(&last_qpc);
                                last_stereo_frame = cur_frame;
                            } else {
                                LARGE_INTEGER now_qpc{};
                                QueryPerformanceCounter(&now_qpc);
                                const double dt = static_cast<double>(now_qpc.QuadPart - last_qpc.QuadPart) /
                                                  static_cast<double>(perf_freq.QuadPart);
                                if (dt >= 5.0) {
                                    const double present_fps = static_cast<double>(comp - last_comp) / dt;
                                    const double stereo_fps = static_cast<double>(cur_frame - last_stereo_frame) / dt;
                                    Logger::instance().write(
                                        "[flat3d-sm2] perf: present_fps=%.1f stereo_fps=%.1f total_frames=%llu stereo_frames=%llu",
                                        present_fps,
                                        stereo_fps,
                                        static_cast<unsigned long long>(comp),
                                        static_cast<unsigned long long>(cur_frame));
                                    last_qpc = now_qpc;
                                    last_comp = comp;
                                    last_stereo_frame = cur_frame;
                                }
                            }
                        } else if (auto* cl = g_ring.begin()) {
                            emit_transition(cl, eye0.Get(), st_l, D3D12_RESOURCE_STATE_COPY_SOURCE);
                            emit_transition(cl, eye1.Get(), st_r, D3D12_RESOURCE_STATE_COPY_SOURCE);
                            emit_transition(cl, backbuffer.Get(), D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_DEST);

                            // Place Left eye into x=[0..half_w) and Right eye into x=[half_w..2*half_w).
                            copy_region(cl, backbuffer.Get(), 0, 0, eye0.Get(), copy_w, copy_h);
                            copy_region(cl, backbuffer.Get(), half_w, 0, eye1.Get(), copy_w, copy_h);

                            emit_transition(cl, backbuffer.Get(), D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PRESENT);
                            emit_transition(cl, eye1.Get(), D3D12_RESOURCE_STATE_COPY_SOURCE, st_r);
                            emit_transition(cl, eye0.Get(), D3D12_RESOURCE_STATE_COPY_SOURCE, st_l);

                            g_ring.submit(queue);
                            // Wait for CopyTextureRegion to finish before vkd3d-proton Present so
                            // Present never races ahead of the SBS blit and displays a flat frame.
                            g_ring.wait(g_ring.next_fence);
                            const uint64_t comp = g_composited_frames.fetch_add(1, std::memory_order_relaxed) + 1;
                            if (comp == 1) {
                                Logger::instance().write(
                                    "[flat3d-sm2] compositor: first SBS frame composited bb=%llux%u copy=%ux%u half_w=%u",
                                    static_cast<unsigned long long>(bb_desc.Width),
                                    static_cast<unsigned>(bb_desc.Height),
                                    copy_w,
                                    copy_h,
                                    half_w);
                            }
                        }
                    } else {
                        static std::atomic<bool> logged_dim{false};
                        if (!logged_dim.exchange(true, std::memory_order_relaxed)) {
                            Logger::instance().write(
                                "[flat3d-sm2] compositor: skip bb=%llux%u l=%llux%u r=%llux%u copy=%ux%u",
                                static_cast<unsigned long long>(bb_desc.Width),
                                static_cast<unsigned>(bb_desc.Height),
                                static_cast<unsigned long long>(l_desc.Width),
                                static_cast<unsigned>(l_desc.Height),
                                static_cast<unsigned long long>(r_desc.Width),
                                static_cast<unsigned>(r_desc.Height),
                                copy_w,
                                copy_h);
                        }
                    }
                    }
                }
            }
        } else {
            static std::atomic<bool> logged_missing{false};
            if (!logged_missing.exchange(true, std::memory_order_relaxed)) {
                Logger::instance().write(
                    "[flat3d-sm2] compositor: waiting q=%p dev=%p eye0=%p eye1=%p",
                    queue, dev, eye0.Get(), eye1.Get());
            }
        }
    }

    return g_orig_present(swap, sync_interval, flags);
}

} // namespace

SbsCompositor& SbsCompositor::instance() noexcept {
    static SbsCompositor comp;
    return comp;
}

void SbsCompositor::install_early_window_hooks(const Config& cfg) noexcept {
    g_cfg = cfg;
    g_self_pid = GetCurrentProcessId();
    if (g_early_window_spoof.exchange(true, std::memory_order_acq_rel)) {
        return;
    }
    HMODULE user32 = GetModuleHandleW(L"user32.dll");
    if (!user32) {
        user32 = LoadLibraryW(L"user32.dll");
    }
    if (!user32) {
        Logger::instance().write("[flat3d-sm2] early window spoof: user32.dll not found");
        return;
    }
    auto hook_u32 = [&](const char* name, void* hk, void** orig) {
        if (void* p = reinterpret_cast<void*>(GetProcAddress(user32, name))) {
            return detour::install_inline(p, hk, orig);
        }
        return false;
    };
    const bool ok_miw = hook_u32("GetMonitorInfoW", reinterpret_cast<void*>(&hk_get_monitor_info_w), reinterpret_cast<void**>(&g_orig_get_monitor_info_w));
    const bool ok_mia = hook_u32("GetMonitorInfoA", reinterpret_cast<void*>(&hk_get_monitor_info_a), reinterpret_cast<void**>(&g_orig_get_monitor_info_a));
    const bool ok_gcr = hook_u32("GetClientRect", reinterpret_cast<void*>(&hk_get_client_rect), reinterpret_cast<void**>(&g_orig_get_client_rect));
    const bool ok_gwr = hook_u32("GetWindowRect", reinterpret_cast<void*>(&hk_get_window_rect), reinterpret_cast<void**>(&g_orig_get_window_rect));
    const bool ok_gsm = hook_u32("GetSystemMetrics", reinterpret_cast<void*>(&hk_get_system_metrics), reinterpret_cast<void**>(&g_orig_get_system_metrics));
    const bool ok_edw = hook_u32("EnumDisplaySettingsW", reinterpret_cast<void*>(&hk_enum_disp_settings_w), reinterpret_cast<void**>(&g_orig_enum_disp_settings_w));
    const bool ok_ede = hook_u32("EnumDisplaySettingsExW", reinterpret_cast<void*>(&hk_enum_disp_settings_ex_w), reinterpret_cast<void**>(&g_orig_enum_disp_settings_ex));
    // The game's own import table: GetSystemMetrics (no inline detour under Wine) and
    // GetDeviceCaps (physical panel size, the source of the menu UI aspect).
    HMODULE game = GetModuleHandleW(nullptr);
    const bool iat_gsm = patch_iat(game, "USER32.dll", "GetSystemMetrics",
                                   reinterpret_cast<void*>(&hk_get_system_metrics),
                                   reinterpret_cast<void**>(&g_orig_get_system_metrics));
    const bool iat_gdc = patch_iat(game, "GDI32.dll", "GetDeviceCaps",
                                   reinterpret_cast<void*>(&hk_get_device_caps),
                                   reinterpret_cast<void**>(&g_orig_get_device_caps));
    Logger::instance().write(
        "[flat3d-sm2] early window spoof hooks: monW=%d monA=%d client=%d win=%d metrics=%d edsW=%d edsExW=%d iat_metrics=%d iat_devcaps=%d",
        ok_miw ? 1 : 0, ok_mia ? 1 : 0, ok_gcr ? 1 : 0, ok_gwr ? 1 : 0,
        ok_gsm ? 1 : 0, ok_edw ? 1 : 0, ok_ede ? 1 : 0, iat_gsm ? 1 : 0, iat_gdc ? 1 : 0);
}

bool SbsCompositor::start(const Config& cfg, uintptr_t game_base, size_t game_image_size) noexcept {
    if (g_active.load(std::memory_order_acquire)) {
        return true;
    }
    g_cfg = cfg;
    g_game_base = game_base;
    g_game_size = game_image_size;
    SpoofBypassGuard bypass;

    ComPtr<IDXGIFactory4> factory;
    if (FAILED(CreateDXGIFactory1(IID_PPV_ARGS(&factory)))) {
        Logger::instance().write("[flat3d-sm2] compositor: CreateDXGIFactory1 failed");
        return false;
    }
    ComPtr<ID3D12Device> probe_dev;
    if (FAILED(D3D12CreateDevice(nullptr, D3D_FEATURE_LEVEL_11_0, IID_PPV_ARGS(&probe_dev)))) {
        Logger::instance().write("[flat3d-sm2] compositor: D3D12CreateDevice failed");
        return false;
    }
    D3D12_COMMAND_QUEUE_DESC qd{};
    qd.Type = D3D12_COMMAND_LIST_TYPE_DIRECT;
    ComPtr<ID3D12CommandQueue> probe_q;
    HRESULT hr = probe_dev->CreateCommandQueue(&qd, IID_PPV_ARGS(&probe_q));
    if (FAILED(hr)) {
        Logger::instance().write("[flat3d-sm2] compositor: CreateCommandQueue failed hr=0x%08x",
                                 static_cast<unsigned>(hr));
        return false;
    }
    ComPtr<ID3D12CommandAllocator> probe_alloc;
    ComPtr<ID3D12GraphicsCommandList> probe_cl;
    hr = probe_dev->CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT, IID_PPV_ARGS(&probe_alloc));
    if (FAILED(hr)) {
        Logger::instance().write("[flat3d-sm2] compositor: CreateCommandAllocator failed hr=0x%08x",
                                 static_cast<unsigned>(hr));
        return false;
    }
    hr = probe_dev->CreateCommandList(
        0, D3D12_COMMAND_LIST_TYPE_DIRECT, probe_alloc.Get(), nullptr, IID_PPV_ARGS(&probe_cl));
    if (FAILED(hr)) {
        Logger::instance().write("[flat3d-sm2] compositor: CreateCommandList failed hr=0x%08x",
                                 static_cast<unsigned>(hr));
        return false;
    }
    probe_cl->Close();

    DXGI_SWAP_CHAIN_DESC1 sd{};
    sd.Width = 16;
    sd.Height = 16;
    sd.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    sd.SampleDesc.Count = 1;
    sd.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    sd.BufferCount = 2;
    sd.SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD;
    sd.AlphaMode = DXGI_ALPHA_MODE_IGNORE;

    // vkd3d-proton / DXVK DXGI has no composition swapchains; fall back to a hidden 16x16 HWND.
    ComPtr<IDXGISwapChain1> probe_swap;
    HWND dummy_hwnd = nullptr;
    hr = factory->CreateSwapChainForComposition(probe_q.Get(), &sd, nullptr, &probe_swap);
    if (FAILED(hr)) {
        const HINSTANCE hinst = GetModuleHandleW(nullptr);
        WNDCLASSEXW wc{sizeof(wc)};
        wc.lpfnWndProc = DefWindowProcW;
        wc.hInstance = hinst;
        wc.lpszClassName = L"Flat3dSm2SbsProbe";
        RegisterClassExW(&wc);
        dummy_hwnd = CreateWindowExW(
            0, wc.lpszClassName, L"", WS_OVERLAPPED, 0, 0, 16, 16, nullptr, nullptr, hinst, nullptr);
        if (!dummy_hwnd) {
            Logger::instance().write("[flat3d-sm2] compositor: CreateWindowExW failed err=%lu",
                                     static_cast<unsigned long>(GetLastError()));
            return false;
        }
        sd.AlphaMode = DXGI_ALPHA_MODE_UNSPECIFIED;
        hr = factory->CreateSwapChainForHwnd(probe_q.Get(), dummy_hwnd, &sd, nullptr, nullptr, &probe_swap);
        if (FAILED(hr)) {
            Logger::instance().write("[flat3d-sm2] compositor: CreateSwapChainForHwnd failed hr=0x%08x",
                                     static_cast<unsigned>(hr));
            DestroyWindow(dummy_hwnd);
            return false;
        }
    }

    g_orig_cl_reset = reinterpret_cast<ClResetFn>(
        detour::hook_vtable_slot(probe_cl.Get(), 10, reinterpret_cast<void*>(&hk_cl_reset)));
    g_orig_draw_instanced = reinterpret_cast<DrawInstancedFn>(
        detour::hook_vtable_slot(probe_cl.Get(), 12, reinterpret_cast<void*>(&hk_draw_instanced)));
    g_orig_draw_indexed_instanced = reinterpret_cast<DrawIndexedInstancedFn>(
        detour::hook_vtable_slot(probe_cl.Get(), 13, reinterpret_cast<void*>(&hk_draw_indexed_instanced)));
    g_orig_barrier = reinterpret_cast<BarrierFn>(
        detour::hook_vtable_slot(probe_cl.Get(), 26, reinterpret_cast<void*>(&hk_resource_barrier)));
    g_orig_clear_rtv = reinterpret_cast<ClearRtvFn>(
        detour::hook_vtable_slot(probe_cl.Get(), 48, reinterpret_cast<void*>(&hk_clear_rtv)));
    g_orig_execute = reinterpret_cast<ExecuteFn>(
        detour::hook_vtable_slot(probe_q.Get(), 10, reinterpret_cast<void*>(&hk_execute_command_lists)));
    g_orig_present = reinterpret_cast<PresentFn>(
        detour::hook_vtable_slot(probe_swap.Get(), 8, reinterpret_cast<void*>(&hk_present)));
    g_orig_get_desc = reinterpret_cast<GetDescFn>(
        detour::hook_vtable_slot(probe_swap.Get(), 12, reinterpret_cast<void*>(&hk_get_desc)));
    g_orig_resize_buffers = reinterpret_cast<ResizeBuffersFn>(
        detour::hook_vtable_slot(probe_swap.Get(), 13, reinterpret_cast<void*>(&hk_resize_buffers)));
    g_orig_get_desc1 = reinterpret_cast<GetDesc1Fn>(
        detour::hook_vtable_slot(probe_swap.Get(), 18, reinterpret_cast<void*>(&hk_get_desc1)));
    g_orig_create_swapchain_hwnd = reinterpret_cast<CreateSwapChainForHwndFn>(
        detour::hook_vtable_slot(factory.Get(), 15, reinterpret_cast<void*>(&hk_create_swapchain_hwnd)));

    ComPtr<IDXGIAdapter> probe_adapter;
    ComPtr<IDXGIOutput> probe_output;
    if (SUCCEEDED(factory->EnumAdapters(0, &probe_adapter)) &&
        SUCCEEDED(probe_adapter->EnumOutputs(0, &probe_output))) {
        g_orig_output_get_desc = reinterpret_cast<OutputGetDescFn>(
            detour::hook_vtable_slot(probe_output.Get(), 7, reinterpret_cast<void*>(&hk_output_get_desc)));
        g_orig_output_get_mode_list = reinterpret_cast<OutputGetModeListFn>(
            detour::hook_vtable_slot(probe_output.Get(), 8, reinterpret_cast<void*>(&hk_output_get_mode_list)));
        Logger::instance().write(
            "[flat3d-sm2] IDXGIOutput hooks: get_desc=%d mode_list=%d",
            g_orig_output_get_desc ? 1 : 0,
            g_orig_output_get_mode_list ? 1 : 0);
    } else {
        Logger::instance().write("[flat3d-sm2] IDXGIOutput hooks: skipped");
    }

    ComPtr<ID3D12Resource> probe_bb;
    if (SUCCEEDED(probe_swap->GetBuffer(0, IID_PPV_ARGS(&probe_bb)))) {
        g_orig_resource_get_desc = reinterpret_cast<ResourceGetDescFn>(
            detour::hook_vtable_slot(probe_bb.Get(), 10, reinterpret_cast<void*>(&hk_resource_get_desc)));
        Logger::instance().write(
            "[flat3d-sm2] ID3D12Resource::GetDesc hook: %s",
            g_orig_resource_get_desc ? "installed" : "failed");
    }

    probe_swap.Reset();
    if (dummy_hwnd) {
        DestroyWindow(dummy_hwnd);
    }

    if (!g_orig_present || !g_orig_execute || !g_orig_barrier ||
        !g_orig_cl_reset || !g_orig_draw_instanced || !g_orig_draw_indexed_instanced || !g_orig_clear_rtv) {
        Logger::instance().write("[flat3d-sm2] compositor: failed to hook D3D12/DXGI vtables");
        return false;
    }

    g_active.store(true, std::memory_order_release);
    Logger::instance().write(
        "[flat3d-sm2] DX12 Full-SBS compositor ready (target=%ux%u left=[0..%u) right=[%u..%u) halton_taa=%d)",
        g_cfg.sbs_width,
        g_cfg.sbs_height,
        g_cfg.eye_width,
        g_cfg.eye_width,
        g_cfg.sbs_width,
        g_cfg.halton_taa ? 1 : 0);
    return true;
}

void SbsCompositor::register_eye_texture(unsigned eye_index, ID3D12Resource* resource) noexcept {
    if (eye_index >= 2) {
        return;
    }
    AcquireSRWLockExclusive(&g_gpu_lock);
    if (g_eye_tex[eye_index].Get() != resource) {
        g_eye_tex[eye_index] = resource;
        g_eye_state_known[eye_index] = false;
        g_eye_ptr[eye_index].store(resource, std::memory_order_relaxed);
        g_eye_state_known_a[eye_index].store(false, std::memory_order_relaxed);
        Logger::instance().write("[flat3d-sm2] registered D3D12 eye[%u] resource=%p", eye_index, resource);
        refresh_all_tracked();
    }
    ReleaseSRWLockExclusive(&g_gpu_lock);
}

void SbsCompositor::register_coherent_ui_texture(ID3D12Resource* resource) noexcept {
    AcquireSRWLockExclusive(&g_gpu_lock);
    if (g_coherent_ui_tex.Get() != resource) {
        g_coherent_ui_tex = resource;
        g_coherent_ui_ptr.store(resource, std::memory_order_relaxed);
        g_ui_tex = resource;
        g_ui_validated = (resource != nullptr);
        g_ui_is_root = (resource != nullptr);
        g_ui_state_known = false;
        g_ui_ptr.store(resource, std::memory_order_relaxed);
        g_ui_state_known_a.store(false, std::memory_order_relaxed);
        g_coherent_diag_logged = false;
        if (resource) {
            SpoofBypassGuard bypass;
            const D3D12_RESOURCE_DESC d = resource->GetDesc();
            Logger::instance().write(
                "[flat3d-sm2] registered Coherent UI TextureResource res=%p (%llux%u fmt=%u)",
                resource,
                static_cast<unsigned long long>(d.Width),
                static_cast<unsigned>(d.Height),
                static_cast<unsigned>(d.Format));
        }
        refresh_all_tracked();
    }
    ReleaseSRWLockExclusive(&g_gpu_lock);
}

void SbsCompositor::set_primary_rested(bool rested) noexcept {
    g_primary_rested.store(rested, std::memory_order_release);
}

void SbsCompositor::notify_stereo_pair_submitted(uint64_t frame_number) noexcept {
    g_latest_pair_frame.store(frame_number, std::memory_order_release);
}

void SbsCompositor::set_auto_2d(bool enabled) noexcept {
    g_auto_2d_mode.store(enabled, std::memory_order_release);
}

bool SbsCompositor::showing_2d() const noexcept {
    return !g_bb_full_sbs.load(std::memory_order_acquire) ||
           sm2sbs::live::force_2d() ||
           g_force_2d.load(std::memory_order_acquire) ||
           (g_auto_2d_mode.load(std::memory_order_acquire) && !g_force_3d.load(std::memory_order_acquire));
}

void SbsCompositor::stop() noexcept {
    g_active.store(false, std::memory_order_release);
    if (g_hwnd && g_prev_wndproc) {
        SetWindowLongPtrW(g_hwnd, GWLP_WNDPROC, reinterpret_cast<LONG_PTR>(g_prev_wndproc));
        g_prev_wndproc = nullptr;
    }
    AcquireSRWLockExclusive(&g_snap_lock);
    g_ui_snap_tex.Reset();
    g_ui_snap_w = 0;
    g_ui_snap_h = 0;
    g_ui_snap_fmt = DXGI_FORMAT_UNKNOWN;
    g_ui_snap_frame.store(0, std::memory_order_relaxed);
    g_ui_snap_count.store(0, std::memory_order_relaxed);
    g_ui_snap_last_src.store(nullptr, std::memory_order_relaxed);
    g_ui_snap_rejected.store(nullptr, std::memory_order_relaxed);
    g_ui_snap_verified = false;
    g_ui_snap_verified_a.store(false, std::memory_order_relaxed);
    for (auto& s : g_cl_slots) {
        s.cl.store(nullptr, std::memory_order_relaxed);
        s.indexed_draws.store(0, std::memory_order_relaxed);
        s.instanced_draws.store(0, std::memory_order_relaxed);
    }
    ReleaseSRWLockExclusive(&g_snap_lock);
    AcquireSRWLockExclusive(&g_gpu_lock);
    g_ring.drain();
    g_ui_blend.reset();
    g_menu_copy_tex.Reset();
    g_coherent_ui_tex.Reset();
    g_coherent_ui_ptr.store(nullptr, std::memory_order_relaxed);
    g_ui_tex.Reset();
    g_ui_validated = false;
    g_ui_is_root = false;
    g_ui_state_known = false;
    g_ui_state_known_a.store(false, std::memory_order_relaxed);
    g_primary_rested.store(false, std::memory_order_release);
    g_coherent_diag_logged = false;
    g_mono_tex.Reset();
    for (auto& c : g_reacquire_cands) c = ReacquireCand{};
    g_eye_tex[0].Reset();
    g_eye_tex[1].Reset();
    ReleaseSRWLockExclusive(&g_gpu_lock);
}

uint64_t SbsCompositor::composited_frames() const noexcept {
    return g_composited_frames.load(std::memory_order_acquire);
}

} // namespace sm2sbs
