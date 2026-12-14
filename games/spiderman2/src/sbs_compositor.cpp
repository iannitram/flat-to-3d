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
#include "sm2sbs/stereo_math.hpp"

#include <d3dcompiler.h>
#include <wrl/client.h>
#include <algorithm>
#include <array>
#include <atomic>
#include <cstring>

namespace sm2sbs {
namespace {

using Microsoft::WRL::ComPtr;

using PresentFn = HRESULT(STDMETHODCALLTYPE*)(IDXGISwapChain*, UINT, UINT);
using ExecuteFn = void(STDMETHODCALLTYPE*)(ID3D12CommandQueue*, UINT, ID3D12CommandList* const*);
using BarrierFn = void(STDMETHODCALLTYPE*)(ID3D12GraphicsCommandList*, UINT, const D3D12_RESOURCE_BARRIER*);

PresentFn g_orig_present = nullptr;
ExecuteFn g_orig_execute = nullptr;
BarrierFn g_orig_barrier = nullptr;

Config g_cfg{};
uintptr_t g_game_base = 0;
size_t g_game_size = 0;
std::atomic<bool> g_active{false};
std::atomic<uint64_t> g_latest_pair_frame{0};
std::atomic<uint64_t> g_composited_frames{0};

SRWLOCK g_gpu_lock = SRWLOCK_INIT;
ID3D12Device* g_device = nullptr;
ID3D12CommandQueue* g_direct_queue = nullptr;
ID3D12Resource* g_eye_tex[2]{nullptr, nullptr};
D3D12_RESOURCE_STATES g_eye_state[2]{
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
};
bool g_eye_state_known[2]{false, false};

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

void ensure_borderless_sbs_window(HWND hwnd) noexcept {
    if (!hwnd) return;
    MONITORINFO mi{sizeof(mi)};
    if (!GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mi)) {
        return;
    }
    const int mon_w = mi.rcMonitor.right - mi.rcMonitor.left;
    const int mon_h = mi.rcMonitor.bottom - mi.rcMonitor.top;
    if (mon_w < static_cast<int>(g_cfg.sbs_width) || mon_h < static_cast<int>(g_cfg.sbs_height)) {
        return; // Monitor is not in 3840x1080 3D mode; do not force oversized window.
    }
    RECT cr{};
    GetClientRect(hwnd, &cr);
    if ((cr.right - cr.left) == static_cast<LONG>(g_cfg.sbs_width) &&
        (cr.bottom - cr.top) == static_cast<LONG>(g_cfg.sbs_height)) {
        return;
    }
    SetWindowPos(
        hwnd,
        nullptr,
        mi.rcMonitor.left,
        mi.rcMonitor.top,
        static_cast<int>(g_cfg.sbs_width),
        static_cast<int>(g_cfg.sbs_height),
        SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
}

LRESULT CALLBACK sbs_wndproc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) noexcept {
    if (g_msg_widen && msg == g_msg_widen) {
        ensure_borderless_sbs_window(hwnd);
        return 0;
    }
    if (msg == WM_SIZE && wp != SIZE_MINIMIZED) {
        const int real_w = LOWORD(lp);
        const int real_h = HIWORD(lp);
        if (real_w == static_cast<int>(g_cfg.sbs_width)) {
            // Report single-eye 1920x1080 (16:9) geometry so Coherent Gameface UI never stretches to 32:9.
            lp = MAKELPARAM(static_cast<WORD>(g_cfg.eye_width), static_cast<WORD>(real_h));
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
    if (FAILED(swap->GetDesc(&sd)) || !sd.OutputWindow) {
        return;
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

void STDMETHODCALLTYPE hk_resource_barrier(
    ID3D12GraphicsCommandList* cl,
    UINT count,
    const D3D12_RESOURCE_BARRIER* barriers) noexcept {
    if (g_active.load(std::memory_order_relaxed) && barriers) {
        if (TryAcquireSRWLockExclusive(&g_gpu_lock)) {
            for (UINT i = 0; i < count; ++i) {
                if (barriers[i].Type == D3D12_RESOURCE_BARRIER_TYPE_TRANSITION) {
                    const auto& t = barriers[i].Transition;
                    for (unsigned eye = 0; eye < 2; ++eye) {
                        if (g_eye_tex[eye] && t.pResource == g_eye_tex[eye]) {
                            g_eye_state[eye] = t.StateAfter;
                            g_eye_state_known[eye] = true;
                        }
                    }
                }
            }
            ReleaseSRWLockExclusive(&g_gpu_lock);
        }
    }
    g_orig_barrier(cl, count, barriers);
}

void STDMETHODCALLTYPE hk_execute_command_lists(
    ID3D12CommandQueue* queue,
    UINT count,
    ID3D12CommandList* const* lists) noexcept {
    if (g_active.load(std::memory_order_relaxed) && queue &&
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
            }
        }
        ReleaseSRWLockExclusive(&g_gpu_lock);
    }
    g_orig_execute(queue, count, lists);
}

HRESULT STDMETHODCALLTYPE hk_present(IDXGISwapChain* swap, UINT sync_interval, UINT flags) noexcept {
    if (!g_active.load(std::memory_order_acquire) || !swap) {
        return g_orig_present(swap, sync_interval, flags);
    }

    attach_window_spoof(swap);

    ComPtr<IDXGISwapChain3> swap3;
    if (SUCCEEDED(swap->QueryInterface(IID_PPV_ARGS(&swap3))) &&
        g_latest_pair_frame.load(std::memory_order_acquire) > 0) {
        AcquireSRWLockExclusive(&g_gpu_lock);
        if (g_direct_queue && g_device && g_eye_tex[0] && g_eye_tex[1]) {
            ComPtr<ID3D12Device> swap_dev;
            if (SUCCEEDED(swap3->GetDevice(IID_PPV_ARGS(&swap_dev))) && swap_dev.Get() == g_device) {
                if (!g_ring.ready) {
                    g_ring.init(g_device);
                }
                const UINT bb_idx = swap3->GetCurrentBackBufferIndex();
                ComPtr<ID3D12Resource> backbuffer;
                if (g_ring.ready && SUCCEEDED(swap3->GetBuffer(bb_idx, IID_PPV_ARGS(&backbuffer)))) {
                    const D3D12_RESOURCE_DESC bb_desc = backbuffer->GetDesc();
                    const D3D12_RESOURCE_DESC l_desc = g_eye_tex[0]->GetDesc();
                    const D3D12_RESOURCE_DESC r_desc = g_eye_tex[1]->GetDesc();

                    const UINT half_w = static_cast<UINT>(bb_desc.Width / 2);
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
                        if (auto* cl = g_ring.begin()) {
                            const D3D12_RESOURCE_STATES st_l =
                                g_eye_state_known[0] ? g_eye_state[0] : D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
                            const D3D12_RESOURCE_STATES st_r =
                                g_eye_state_known[1] ? g_eye_state[1] : D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;

                            emit_transition(cl, g_eye_tex[0], st_l, D3D12_RESOURCE_STATE_COPY_SOURCE);
                            emit_transition(cl, g_eye_tex[1], st_r, D3D12_RESOURCE_STATE_COPY_SOURCE);
                            emit_transition(cl, backbuffer.Get(), D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_DEST);

                            if (g_cfg.halton_taa &&
                                g_history.ensure(g_device, copy_w, copy_h, l_desc.Format)) {
                                for (unsigned i = 0; i < 2; ++i) {
                                    emit_transition(
                                        cl, g_history.accum[i].Get(),
                                        D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST);
                                    copy_region(cl, g_history.accum[i].Get(), 0, 0, g_eye_tex[i], copy_w, copy_h);
                                    emit_transition(
                                        cl, g_history.accum[i].Get(),
                                        D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
                                    g_history.seeded[i] = true;
                                }
                                // Place Left eye into x=[0..half_w) and Right eye into x=[half_w..2*half_w).
                                copy_region(cl, backbuffer.Get(), 0, 0, g_history.accum[0].Get(), copy_w, copy_h);
                                copy_region(cl, backbuffer.Get(), half_w, 0, g_history.accum[1].Get(), copy_w, copy_h);
                            } else {
                                copy_region(cl, backbuffer.Get(), 0, 0, g_eye_tex[0], copy_w, copy_h);
                                copy_region(cl, backbuffer.Get(), half_w, 0, g_eye_tex[1], copy_w, copy_h);
                            }

                            emit_transition(cl, backbuffer.Get(), D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PRESENT);
                            emit_transition(cl, g_eye_tex[1], D3D12_RESOURCE_STATE_COPY_SOURCE, st_r);
                            emit_transition(cl, g_eye_tex[0], D3D12_RESOURCE_STATE_COPY_SOURCE, st_l);

                            g_ring.submit(g_direct_queue);
                            g_composited_frames.fetch_add(1, std::memory_order_relaxed);
                        }
                    }
                }
            }
        }
        ReleaseSRWLockExclusive(&g_gpu_lock);
    }

    return g_orig_present(swap, sync_interval, flags);
}

} // namespace

SbsCompositor& SbsCompositor::instance() noexcept {
    static SbsCompositor comp;
    return comp;
}

bool SbsCompositor::start(const Config& cfg, uintptr_t game_base, size_t game_image_size) noexcept {
    if (g_active.load(std::memory_order_acquire)) {
        return true;
    }
    g_cfg = cfg;
    g_game_base = game_base;
    g_game_size = game_image_size;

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
    if (FAILED(probe_dev->CreateCommandQueue(&qd, IID_PPV_ARGS(&probe_q)))) {
        return false;
    }
    ComPtr<ID3D12CommandAllocator> probe_alloc;
    ComPtr<ID3D12GraphicsCommandList> probe_cl;
    if (FAILED(probe_dev->CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT, IID_PPV_ARGS(&probe_alloc))) ||
        FAILED(probe_dev->CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, probe_alloc.Get(), nullptr, IID_PPV_ARGS(&probe_cl)))) {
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
    HRESULT hr = factory->CreateSwapChainForComposition(probe_q.Get(), &sd, nullptr, &probe_swap);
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
            return false;
        }
        hr = factory->CreateSwapChainForHwnd(probe_q.Get(), dummy_hwnd, &sd, nullptr, nullptr, &probe_swap);
        if (FAILED(hr)) {
            DestroyWindow(dummy_hwnd);
            return false;
        }
    }

    g_orig_barrier = reinterpret_cast<BarrierFn>(
        detour::hook_vtable_slot(probe_cl.Get(), 26, reinterpret_cast<void*>(&hk_resource_barrier)));
    g_orig_execute = reinterpret_cast<ExecuteFn>(
        detour::hook_vtable_slot(probe_q.Get(), 10, reinterpret_cast<void*>(&hk_execute_command_lists)));
    g_orig_present = reinterpret_cast<PresentFn>(
        detour::hook_vtable_slot(probe_swap.Get(), 8, reinterpret_cast<void*>(&hk_present)));

    probe_swap.Reset();
    if (dummy_hwnd) {
        DestroyWindow(dummy_hwnd);
    }

    if (!g_orig_present || !g_orig_execute || !g_orig_barrier) {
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
    if (g_eye_tex[eye_index] != resource) {
        g_eye_tex[eye_index] = resource;
        g_eye_state_known[eye_index] = false;
        Logger::instance().write("[flat3d-sm2] registered D3D12 eye[%u] resource=%p", eye_index, resource);
    }
    ReleaseSRWLockExclusive(&g_gpu_lock);
}

void SbsCompositor::notify_stereo_pair_submitted(uint64_t frame_number) noexcept {
    g_latest_pair_frame.store(frame_number, std::memory_order_release);
}

void SbsCompositor::stop() noexcept {
    g_active.store(false, std::memory_order_release);
    if (g_hwnd && g_prev_wndproc) {
        SetWindowLongPtrW(g_hwnd, GWLP_WNDPROC, reinterpret_cast<LONG_PTR>(g_prev_wndproc));
        g_prev_wndproc = nullptr;
    }
    AcquireSRWLockExclusive(&g_gpu_lock);
    g_ring.drain();
    g_eye_tex[0] = nullptr;
    g_eye_tex[1] = nullptr;
    ReleaseSRWLockExclusive(&g_gpu_lock);
}

uint64_t SbsCompositor::composited_frames() const noexcept {
    return g_composited_frames.load(std::memory_order_acquire);
}

} // namespace sm2sbs
