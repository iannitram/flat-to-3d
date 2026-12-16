/**
 * @file sbs_present.cpp
 * @brief Loader-side `dxgi.dll` `CreateDXGIFactory` / `CreateDXGIFactory1` swapchain interception
 *        (zero exe RVA, matching Row 15 of `docs/hooks/3768760-007-first-light.md`), Direct3D 12
 *        `3840x1080` `[0..1920)` / `[1920..3840)` Full-SBS backbuffer composition, and
 *        `1920x1080` borderless client-rect aspect spoofing (`#295` F4, SPEC M31, rulings 56, 57,
 *        64, 66, 70).
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Architectural Credits:
 * - `OrfeasZ/ZKntSDK` (GPL-3.0-or-later): Loader-side `dxgi.dll` `CreateDXGIFactory*` swapchain
 *   wrapping without fragile executable RVAs (`docs/hooks/3768760-007-first-light.md`, Row 15).
 * - `AndrewGaspar/threshold` (`third_party/threshold-sbs/gpu.h`, `window.h`, MIT License,
 *   Copyright (c) 2026 Andrew Gaspar): Direct3D 12 4-slot command-list ring, `CopyTextureRegion`
 *   left/right half placement (`x = [0..1920)` and `x = [1920..3840)`), and borderless
 *   `3840x1080` -> `1920x1080` `WM_SIZE` / mouse-X aspect spoofing.
 */

#include <windows.h>
#include <windowsx.h>
#include <intrin.h>
#include <d3d12.h>
#include <dxgi1_4.h>
#include <wrl/client.h>

#include <cstdio>
#include <cstdlib>
#include <string>
#include <atomic>
#include <cstdint>
#include <mutex>
#include <algorithm>
#include <cmath>
#include <cstring>
#include <cwchar>
#include <utility>
#include <vector>

#include "glaciersbs/detour.hpp"
#include "glaciersbs/runtime.hpp"

namespace glaciersbs {
namespace {

using Microsoft::WRL::ComPtr;

// Standard COM vtable slot indices (`dxgi1_4.h` / `d3d12.h`).
constexpr std::size_t kIdxgiFactoryCreateSwapChain = 10;
constexpr std::size_t kIdxgiFactory2CreateSwapChainForHwnd = 15;
constexpr std::size_t kIdxgiSwapChainPresent = 8;
constexpr std::size_t kId3d12QueueExecuteCommandLists = 10;

using CreateDXGIFactoryFn = HRESULT(WINAPI*)(REFIID, void**);
using CreateDXGIFactory1Fn = HRESULT(WINAPI*)(REFIID, void**);
using CreateSwapChainFn = HRESULT(STDMETHODCALLTYPE*)(IDXGIFactory*,
                                                      IUnknown*,
                                                      DXGI_SWAP_CHAIN_DESC*,
                                                      IDXGISwapChain**);
using CreateSwapChainForHwndFn =
    HRESULT(STDMETHODCALLTYPE*)(IDXGIFactory2*,
                                IUnknown*,
                                HWND,
                                const DXGI_SWAP_CHAIN_DESC1*,
                                const DXGI_SWAP_CHAIN_FULLSCREEN_DESC*,
                                IDXGIOutput*,
                                IDXGISwapChain1**);
using PresentFn = HRESULT(STDMETHODCALLTYPE*)(IDXGISwapChain*, UINT, UINT);
using ExecuteCommandListsFn = void(STDMETHODCALLTYPE*)(ID3D12CommandQueue*,
                                                       UINT,
                                                       ID3D12CommandList* const*);

CreateDXGIFactoryFn g_orig_create_factory = nullptr;
CreateDXGIFactory1Fn g_orig_create_factory1 = nullptr;
CreateSwapChainFn g_orig_create_swapchain = nullptr;
CreateSwapChainForHwndFn g_orig_create_swapchain_hwnd = nullptr;
PresentFn g_orig_present = nullptr;
ExecuteCommandListsFn g_orig_execute_lists = nullptr;

std::mutex g_dxgi_mutex;
SRWLOCK g_sbs_lock = SRWLOCK_INIT;

std::atomic<bool> g_present_hooked{false};
std::atomic<std::uint64_t> g_present_count{0};
std::atomic<std::uint64_t> g_composited_count{0};

ID3D12Device* g_d3d12_device = nullptr;
ID3D12CommandQueue* g_direct_queue = nullptr;

ID3D12Resource* g_eye_surface[2]{nullptr, nullptr};
D3D12_RESOURCE_STATES g_eye_state[2]{
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
};

HWND g_game_hwnd = nullptr;
WNDPROC g_orig_wndproc = nullptr;

/**
 * @brief 4-slot Direct3D 12 command-allocator/list ring for `Present`-time `CopyTextureRegion`
 *        composition (`AndrewGaspar/threshold` `gpu.cpp`, MIT).
 */
struct SbsCommandRing {
    static constexpr std::size_t kSlots = 4;
    ComPtr<ID3D12CommandAllocator> alloc[kSlots];
    ComPtr<ID3D12GraphicsCommandList> list[kSlots];
    std::uint64_t fence_val[kSlots]{};
    ComPtr<ID3D12Fence> fence;
    HANDLE event = nullptr;
    std::uint64_t next_fence = 0;
    std::size_t cursor = 0;
    std::size_t active_slot = 0;
    bool ready = false;

    bool Init(ID3D12Device* dev) noexcept {
        if (ready) {
            return true;
        }
        if (dev == nullptr ||
            FAILED(dev->CreateFence(0, D3D12_FENCE_FLAG_NONE, IID_PPV_ARGS(&fence)))) {
            return false;
        }
        event = CreateEventW(nullptr, FALSE, FALSE, nullptr);
        if (event == nullptr) {
            return false;
        }
        for (std::size_t i = 0; i < kSlots; ++i) {
            if (FAILED(dev->CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT,
                                                   IID_PPV_ARGS(&alloc[i]))) ||
                FAILED(dev->CreateCommandList(0,
                                              D3D12_COMMAND_LIST_TYPE_DIRECT,
                                              alloc[i].Get(),
                                              nullptr,
                                              IID_PPV_ARGS(&list[i])))) {
                return false;
            }
            list[i]->Close();
        }
        ready = true;
        return true;
    }

    void Wait(std::uint64_t val) noexcept {
        if (!ready || val == 0 || fence->GetCompletedValue() >= val) {
            return;
        }
        if (SUCCEEDED(fence->SetEventOnCompletion(val, event))) {
            WaitForSingleObject(event, 1000);
        }
    }

    ID3D12GraphicsCommandList* Begin() noexcept {
        active_slot = cursor;
        cursor = (cursor + 1) % kSlots;
        Wait(fence_val[active_slot]);
        if (FAILED(alloc[active_slot]->Reset()) ||
            FAILED(list[active_slot]->Reset(alloc[active_slot].Get(), nullptr))) {
            return nullptr;
        }
        return list[active_slot].Get();
    }

    void Submit(ID3D12CommandQueue* queue) noexcept {
        auto* cl = list[active_slot].Get();
        if (FAILED(cl->Close())) {
            return;
        }
        ID3D12CommandList* raw = cl;
        if (g_orig_execute_lists != nullptr) {
            g_orig_execute_lists(queue, 1, &raw);
        } else {
            queue->ExecuteCommandLists(1, &raw);
        }
        const std::uint64_t sig = ++next_fence;
        queue->Signal(fence.Get(), sig);
        fence_val[active_slot] = sig;
    }
} g_ring;

void TransitionResource(ID3D12GraphicsCommandList* cl,
                        ID3D12Resource* res,
                        D3D12_RESOURCE_STATES before,
                        D3D12_RESOURCE_STATES after) noexcept {
    if (cl == nullptr || res == nullptr || before == after) {
        return;
    }
    D3D12_RESOURCE_BARRIER barrier{};
    barrier.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
    barrier.Transition.pResource = res;
    barrier.Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
    barrier.Transition.StateBefore = before;
    barrier.Transition.StateAfter = after;
    cl->ResourceBarrier(1, &barrier);
}

void CopyEyeHalf(ID3D12GraphicsCommandList* cl,
                 ID3D12Resource* dst_backbuffer,
                 UINT dst_x,
                 ID3D12Resource* src_eye,
                 UINT width,
                 UINT height) noexcept {
    D3D12_TEXTURE_COPY_LOCATION dst{};
    dst.pResource = dst_backbuffer;
    dst.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    dst.SubresourceIndex = 0;

    D3D12_TEXTURE_COPY_LOCATION src{};
    src.pResource = src_eye;
    src.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    src.SubresourceIndex = 0;

    const D3D12_BOX box{0U, 0U, 0U, width, height, 1U};
    cl->CopyTextureRegion(&dst, dst_x, 0U, 0U, &src, &box);
}

// ---------------------------------------------------------------------------
// `threshold`-style Borderless `3840x1080` -> `1920x1080` Window Aspect Spoof
// ---------------------------------------------------------------------------

// Test runs without focus (#294 live steps, ini `test_keep_focus=1`): the game pauses when it loses focus.
// Report it as foreground and drop the deactivate messages, so the scene keeps running unpaused.
HWND g_focus_hwnd = nullptr;
using GetForegroundWindowFn = HWND(WINAPI*)();
GetForegroundWindowFn g_orig_gfw = nullptr;
HWND WINAPI HkGetForegroundWindow() {
    return g_focus_hwnd != nullptr ? g_focus_hwnd : g_orig_gfw();
}

LRESULT CALLBACK SbsSpoofWndProc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    const GlacierConfig& cfg = ActiveConfig();
    if (cfg.test_keep_focus) {
        if ((msg == WM_ACTIVATEAPP && wparam == FALSE) || msg == WM_KILLFOCUS ||
            (msg == WM_ACTIVATE && LOWORD(wparam) == WA_INACTIVE) || (msg == WM_NCACTIVATE && wparam == FALSE)) {
            return 0;
        }
    }
    if (IsStereo3DActive()) {
        if (msg == WM_SIZE) {
            const UINT w = LOWORD(lparam);
            const UINT h = HIWORD(lparam);
            if (w == cfg.sbs_width && h == cfg.sbs_height) {
                // Report single-eye `1920x1080` client geometry to Glacier so 16:9 UI & camera
                // aspect ratios never stretch to 32:9 (`threshold` `window.cpp`).
                lparam = MAKELPARAM(cfg.eye_width, cfg.eye_height);
            }
        } else if (msg == WM_MOUSEMOVE || msg == WM_LBUTTONDOWN || msg == WM_LBUTTONUP ||
                   msg == WM_RBUTTONDOWN || msg == WM_RBUTTONUP) {
            const int x = GET_X_LPARAM(lparam);
            const int y = GET_Y_LPARAM(lparam);
            if (x >= static_cast<int>(cfg.eye_width) && cfg.eye_width > 0U) {
                lparam = MAKELPARAM(x % static_cast<int>(cfg.eye_width), y);
            }
        }
    }
    return CallWindowProcW(g_orig_wndproc, hwnd, msg, wparam, lparam);
}

void EnsureBorderlessSbsWindow(HWND hwnd) noexcept {
    if (hwnd == nullptr || !IsWindow(hwnd)) {
        return;
    }

    if (g_game_hwnd != hwnd) {
        g_game_hwnd = hwnd;
        const LONG_PTR prev =
            SetWindowLongPtrW(hwnd, GWLP_WNDPROC, reinterpret_cast<LONG_PTR>(&SbsSpoofWndProc));
            if (ActiveConfig().test_keep_focus && g_focus_hwnd == nullptr) {
                g_focus_hwnd = hwnd;
                void* orig = nullptr;
                const bool ok = detour::HookModuleIat(GetModuleHandleW(nullptr), "USER32.dll", "GetForegroundWindow",
                                                      reinterpret_cast<void*>(&HkGetForegroundWindow), &orig);
                g_orig_gfw = reinterpret_cast<GetForegroundWindowFn>(orig);
                Log("keys: keep-focus test mode on (GetForegroundWindow hook=%d)", ok ? 1 : 0);
            }
        if (prev != 0) {
            g_orig_wndproc = reinterpret_cast<WNDPROC>(prev);
            Log("window: subclassed HWND=%p for 1920x1080 aspect spoofing on 3840x1080 Full-SBS",
                hwnd);
        }
    }

    if (!IsStereo3DActive()) {
        return;
    }

    const GlacierConfig& cfg = ActiveConfig();
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    if (!GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mi)) {
        return;
    }
    const int mon_w = mi.rcMonitor.right - mi.rcMonitor.left;
    const int mon_h = mi.rcMonitor.bottom - mi.rcMonitor.top;
    if (mon_w < static_cast<int>(cfg.sbs_width) || mon_h < static_cast<int>(cfg.sbs_height)) {
        return;
    }

    RECT cr{};
    if (!GetClientRect(hwnd, &cr)) {
        return;
    }
    if ((cr.right - cr.left) == static_cast<LONG>(cfg.sbs_width) &&
        (cr.bottom - cr.top) == static_cast<LONG>(cfg.sbs_height)) {
        return;
    }

    LONG_PTR style = GetWindowLongPtrW(hwnd, GWL_STYLE);
    style &= ~(static_cast<LONG_PTR>(WS_CAPTION | WS_THICKFRAME));
    style |= static_cast<LONG_PTR>(WS_POPUP);
    SetWindowLongPtrW(hwnd, GWL_STYLE, style);
    SetWindowPos(hwnd,
                 nullptr,
                 mi.rcMonitor.left,
                 mi.rcMonitor.top,
                 static_cast<int>(cfg.sbs_width),
                 static_cast<int>(cfg.sbs_height),
                 SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
}

// ---------------------------------------------------------------------------
// Direct3D 12 `IDXGISwapChain::Present` `3840x1080` Full-SBS Compositor
// ---------------------------------------------------------------------------

void CompositeEyesIntoBackbuffer(IDXGISwapChain* swap_chain) noexcept {
    if (!IsStereo3DActive()) {
        return;
    }

    ComPtr<IDXGISwapChain3> sc3;
    if (FAILED(swap_chain->QueryInterface(IID_PPV_ARGS(&sc3)))) {
        return;
    }

    DXGI_SWAP_CHAIN_DESC desc{};
    if (FAILED(sc3->GetDesc(&desc))) {
        return;
    }
    EnsureBorderlessSbsWindow(desc.OutputWindow);

    const GlacierConfig& cfg = ActiveConfig();
    if (desc.BufferDesc.Width < cfg.sbs_width || desc.BufferDesc.Height < cfg.eye_height) {
        return;
    }

    AcquireSRWLockExclusive(&g_sbs_lock);
    ID3D12Resource* left_eye = g_eye_surface[0];
    ID3D12Resource* right_eye = g_eye_surface[1];
    const D3D12_RESOURCE_STATES left_state = g_eye_state[0];
    const D3D12_RESOURCE_STATES right_state = g_eye_state[1];

    if (left_eye == nullptr || right_eye == nullptr || g_direct_queue == nullptr) {
        ReleaseSRWLockExclusive(&g_sbs_lock);
        return;
    }

    if (g_d3d12_device == nullptr) {
        ID3D12Device* dev = nullptr;
        if (SUCCEEDED(sc3->GetDevice(IID_PPV_ARGS(&dev)))) {
            g_d3d12_device = dev;
        }
    }
    if (g_d3d12_device == nullptr || !g_ring.Init(g_d3d12_device)) {
        ReleaseSRWLockExclusive(&g_sbs_lock);
        return;
    }

    const UINT back_idx = sc3->GetCurrentBackBufferIndex();
    ComPtr<ID3D12Resource> backbuffer;
    if (FAILED(sc3->GetBuffer(back_idx, IID_PPV_ARGS(&backbuffer))) || !backbuffer) {
        ReleaseSRWLockExclusive(&g_sbs_lock);
        return;
    }

    const D3D12_RESOURCE_DESC left_desc = left_eye->GetDesc();
    const D3D12_RESOURCE_DESC right_desc = right_eye->GetDesc();
    const UINT copy_w =
        static_cast<UINT>(left_desc.Width < cfg.eye_width ? left_desc.Width : cfg.eye_width);
    const UINT copy_h =
        static_cast<UINT>(left_desc.Height < cfg.eye_height ? left_desc.Height : cfg.eye_height);
    if (right_desc.Width < copy_w || right_desc.Height < copy_h ||
        left_desc.Format != desc.BufferDesc.Format ||
        right_desc.Format != desc.BufferDesc.Format) {
        ReleaseSRWLockExclusive(&g_sbs_lock);
        return;
    }

    ID3D12GraphicsCommandList* cl = g_ring.Begin();
    if (cl == nullptr) {
        ReleaseSRWLockExclusive(&g_sbs_lock);
        return;
    }

    TransitionResource(cl, backbuffer.Get(), D3D12_RESOURCE_STATE_PRESENT,
                       D3D12_RESOURCE_STATE_COPY_DEST);
    TransitionResource(cl, left_eye, left_state, D3D12_RESOURCE_STATE_COPY_SOURCE);
    if (right_eye != left_eye) {
        TransitionResource(cl, right_eye, right_state, D3D12_RESOURCE_STATE_COPY_SOURCE);
    }

    // Place left eye in `x = [0..1920)` and right eye in `x = [1920..3840)`.
    CopyEyeHalf(cl, backbuffer.Get(), 0U, left_eye, copy_w, copy_h);
    CopyEyeHalf(cl, backbuffer.Get(), cfg.eye_width, right_eye, copy_w, copy_h);

    if (right_eye != left_eye) {
        TransitionResource(cl, right_eye, D3D12_RESOURCE_STATE_COPY_SOURCE, right_state);
    }
    TransitionResource(cl, left_eye, D3D12_RESOURCE_STATE_COPY_SOURCE, left_state);
    TransitionResource(cl, backbuffer.Get(), D3D12_RESOURCE_STATE_COPY_DEST,
                       D3D12_RESOURCE_STATE_PRESENT);

    g_ring.Submit(g_direct_queue);
    g_composited_count.fetch_add(1, std::memory_order_relaxed);
    ReleaseSRWLockExclusive(&g_sbs_lock);
}

// Two-pass debug (#294 live gates step 3): copy the centre of the extra scene pass's texture over the right
// half of the backbuffer, so one screenshot shows the normal pass (left) and the extra pass (right).
ID3D12Resource* g_extra_res = nullptr;
void* g_extra_tex = nullptr;
std::atomic<std::uint32_t> g_extra_logs{0};

ID3D12Resource* FindD3dResourceInEngineTexture(void* tex, const void* resource_vtable) noexcept {
    __try {
        const auto* q = static_cast<void* const*>(tex);
        for (int i = 0; i < 64; ++i) {
            void* const p = q[i];
            if (p == nullptr || (reinterpret_cast<std::uintptr_t>(p) & 7U) != 0) continue;
            if (*static_cast<void* const*>(p) == resource_vtable) return static_cast<ID3D12Resource*>(p);
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
    }
    return nullptr;
}

void CompositeExtraPass(IDXGISwapChain* swap_chain) noexcept {
    void* const tex = DebugExtraPassTexture();
    if (tex == nullptr || g_direct_queue == nullptr) return;
    ComPtr<IDXGISwapChain3> sc3;
    if (FAILED(swap_chain->QueryInterface(IID_PPV_ARGS(&sc3)))) return;
    ComPtr<ID3D12Resource> backbuffer;
    if (FAILED(sc3->GetBuffer(sc3->GetCurrentBackBufferIndex(), IID_PPV_ARGS(&backbuffer))) || !backbuffer) return;
    AcquireSRWLockExclusive(&g_sbs_lock);
    if (tex != g_extra_tex) {
        g_extra_tex = tex;
        g_extra_res = FindD3dResourceInEngineTexture(tex, *reinterpret_cast<void* const*>(backbuffer.Get()));
        if (g_extra_res != nullptr) {
            const D3D12_RESOURCE_DESC d = g_extra_res->GetDesc();
            Log("two-pass: extra texture %p -> ID3D12Resource %p (%llux%u arr=%u fmt=%u)", tex,
                static_cast<void*>(g_extra_res), static_cast<unsigned long long>(d.Width), d.Height,
                static_cast<unsigned>(d.DepthOrArraySize), static_cast<unsigned>(d.Format));
        } else {
            Log("two-pass: no ID3D12Resource found in engine texture %p", tex);
        }
    }
    ID3D12Resource* const src = g_extra_res;
    if (src == nullptr || g_d3d12_device == nullptr || !g_ring.Init(g_d3d12_device)) {
        ReleaseSRWLockExclusive(&g_sbs_lock);
        return;
    }
    const D3D12_RESOURCE_DESC sd = src->GetDesc();
    const D3D12_RESOURCE_DESC bd = backbuffer->GetDesc();
    if (sd.Format != bd.Format) {
        ReleaseSRWLockExclusive(&g_sbs_lock);
        if (g_extra_logs.fetch_add(1) < 1U) Log("two-pass: format mismatch %u vs %u", sd.Format, bd.Format);
        return;
    }
    const UINT half_w = static_cast<UINT>(bd.Width / 2U);
    const UINT w = static_cast<UINT>(sd.Width) < half_w ? static_cast<UINT>(sd.Width) : half_w;
    const UINT h = sd.Height < bd.Height ? sd.Height : bd.Height;
    const UINT sx = (static_cast<UINT>(sd.Width) - w) / 2U;
    const UINT sy = (sd.Height - h) / 2U;
    ID3D12GraphicsCommandList* cl = g_ring.Begin();
    if (cl == nullptr) {
        ReleaseSRWLockExclusive(&g_sbs_lock);
        return;
    }
    const auto src_state = static_cast<D3D12_RESOURCE_STATES>(ActiveConfig().debug_src_state);
    TransitionResource(cl, backbuffer.Get(), D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_DEST);
    D3D12_RESOURCE_BARRIER b{};
    b.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
    b.Transition.pResource = src;
    b.Transition.Subresource = 0;  // slice 0, mip 0
    b.Transition.StateBefore = src_state;
    b.Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_SOURCE;
    if (src_state != D3D12_RESOURCE_STATE_COPY_SOURCE) cl->ResourceBarrier(1, &b);
    D3D12_TEXTURE_COPY_LOCATION dst{};
    dst.pResource = backbuffer.Get();
    dst.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    D3D12_TEXTURE_COPY_LOCATION srcl{};
    srcl.pResource = src;
    srcl.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    srcl.SubresourceIndex = 0;
    const D3D12_BOX box{sx, sy, 0U, sx + w, sy + h, 1U};
    cl->CopyTextureRegion(&dst, half_w, 0U, 0U, &srcl, &box);
    std::swap(b.Transition.StateBefore, b.Transition.StateAfter);
    if (src_state != D3D12_RESOURCE_STATE_COPY_SOURCE) cl->ResourceBarrier(1, &b);
    TransitionResource(cl, backbuffer.Get(), D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PRESENT);
    g_ring.Submit(g_direct_queue);
    ReleaseSRWLockExclusive(&g_sbs_lock);
    if (g_extra_logs.fetch_add(1) < 1U) {
        Log("two-pass: composited extra pass (src box %u,%u %ux%u, state %u) into backbuffer x=%u", sx, sy, w, h,
            static_cast<unsigned>(src_state), half_w);
    }
}

// Test input without window focus (#294 live steps): every 30 presents, read `Retail/flat3d-keys.txt`
// (virtual-key codes, one per line, decimal or 0x hex), delete it, and post each key to the game window:
// key down now, key up 8 presents later, the next key 20 presents after that.
struct PendingKey {
    UINT vk = 0;
    std::uint64_t down_at = 0;
};
PendingKey g_keys[16];
std::size_t g_key_count = 0;
std::size_t g_key_next = 0;
std::uint64_t g_turn_until = 0;
std::uint64_t g_mouse_until = 0;

void LogClearStats() noexcept;
void NoteDepthFrame() noexcept;
void SetHudDepthMask(std::uint32_t mask) noexcept;

// Present callers (return address as an exe offset) with counts, logged with the frame rate.
struct PresentCaller {
    std::uintptr_t rva = 0;
    std::uint32_t count = 0;
};
PresentCaller g_present_callers[4];

std::uint32_t g_quick_presents = 0;  // presents less than 2 ms after the previous one
std::uint64_t g_last_present_qpc = 0;

void NotePresentCaller(std::uintptr_t ret) noexcept {
    static const auto base = reinterpret_cast<std::uintptr_t>(GetModuleHandleW(nullptr));
    static bool named = false;
    if (!named) {
        named = true;
        HMODULE m = nullptr;
        wchar_t path[MAX_PATH]{};
        if (GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                               reinterpret_cast<LPCWSTR>(ret), &m) &&
            m != nullptr) {
            GetModuleFileNameW(m, path, MAX_PATH);
        }
        Log("dxgi: Present called from %ls +%llx", path,
            static_cast<unsigned long long>(ret - reinterpret_cast<std::uintptr_t>(m)));
    }
    LARGE_INTEGER c{};
    LARGE_INTEGER f{};
    QueryPerformanceCounter(&c);
    QueryPerformanceFrequency(&f);
    const auto now = static_cast<std::uint64_t>(c.QuadPart);
    if (g_last_present_qpc != 0 && (now - g_last_present_qpc) * 500U < static_cast<std::uint64_t>(f.QuadPart)) {
        ++g_quick_presents;
    }
    g_last_present_qpc = now;
    const std::uintptr_t rva = ret - base;
    for (PresentCaller& c : g_present_callers) {
        if (c.rva == rva || c.count == 0) {
            c.rva = rva;
            ++c.count;
            return;
        }
    }
}

// Frame time: presents per 5 s window, logged with the gate stage.
std::uint64_t g_fps_window_start = 0;
std::uint64_t g_fps_window_presents = 0;
void LogFrameRate() noexcept {
    const std::uint64_t now = GetTickCount64();
    if (g_fps_window_start == 0) g_fps_window_start = now;
    ++g_fps_window_presents;
    if (now - g_fps_window_start >= 5000U) {
        const double secs = static_cast<double>(now - g_fps_window_start) / 1000.0;
        Log("perf: stage %u %.1f fps (%.2f ms/frame) over %.1f s; %u presents < 2 ms after the last; presents by caller "
            "%llx:%u %llx:%u %llx:%u",
            ActiveConfig().gate_stage, static_cast<double>(g_fps_window_presents) / secs,
            secs * 1000.0 / static_cast<double>(g_fps_window_presents), secs, g_quick_presents,
            static_cast<unsigned long long>(g_present_callers[0].rva), g_present_callers[0].count,
            static_cast<unsigned long long>(g_present_callers[1].rva), g_present_callers[1].count,
            static_cast<unsigned long long>(g_present_callers[2].rva), g_present_callers[2].count);
        for (PresentCaller& c : g_present_callers) c = PresentCaller{};
        g_quick_presents = 0;
        if (ActiveConfig().depth_clear_hooks) LogClearStats();
        g_fps_window_start = now;
        g_fps_window_presents = 0;
    }
}

void PumpTestKeys(HWND hwnd, std::uint64_t present_no) noexcept {
    if (hwnd == nullptr) return;
    if (g_mouse_until != 0 && present_no >= g_mouse_until) {
        g_mouse_until = 0;
        SetInjectedMouseTurn(0);
    }
    if (g_turn_until != 0 && present_no >= g_turn_until) {
        g_turn_until = 0;
        SetInjectedTurn(0);
        Log("keys: turning stopped");
    }
    if (g_key_next >= g_key_count && present_no % 30U == 0U) {
        const std::wstring path = RetailFilePath(L"flat3d-keys.txt");
        FILE* f = _wfopen(path.c_str(), L"rb");
        if (f != nullptr) {
            char line[64];
            g_key_count = 0;
            g_key_next = 0;
            while (g_key_count < 16 && std::fgets(line, sizeof(line), f) != nullptr) {
                if (line[0] == 'M') {  // "M <dx per read> <presents>": turn with the mouse
                    char* end = nullptr;
                    const long v = std::strtol(line + 1, &end, 10);
                    const long n = std::strtol(end, nullptr, 10);
                    g_mouse_until = present_no + static_cast<std::uint64_t>(n > 0 ? n : 300);
                    SetInjectedMouseTurn(static_cast<int>(v));
                    continue;
                }
                if (line[0] == 'D') {  // "D <mask>": hud_depth_mask (which same-size depth clears to replace)
                    SetHudDepthMask(static_cast<std::uint32_t>(std::strtoul(line + 1, nullptr, 0)));
                    continue;
                }
                if (line[0] == 'T') {  // "T <stick value> <presents>": turn with the right stick
                    char* end = nullptr;
                    const long v = std::strtol(line + 1, &end, 10);
                    const long n = std::strtol(end, nullptr, 10);
                    g_turn_until = present_no + static_cast<std::uint64_t>(n > 0 ? n : 300);
                    SetInjectedTurn(static_cast<int>(v));
                    Log("keys: turning rx=%ld for %ld presents", v, n);
                    continue;
                }
                const unsigned long vk = std::strtoul(line, nullptr, 0);
                if (vk > 0 && vk < 256) g_keys[g_key_count++] = PendingKey{static_cast<UINT>(vk), 0};
            }
            std::fclose(f);
            _wremove(path.c_str());
            Log("keys: %zu test keys queued for hwnd %p", g_key_count, static_cast<void*>(hwnd));
        }
    }
    if (g_key_next >= g_key_count) return;
    PendingKey& k = g_keys[g_key_next];
    const UINT scan = MapVirtualKeyW(k.vk, MAPVK_VK_TO_VSC);
    if (k.down_at == 0) {
        k.down_at = present_no;
        PostMessageW(hwnd, WM_KEYDOWN, k.vk, 1U | (static_cast<LPARAM>(scan) << 16));
        SetInjectedTestKey(k.vk);
        Log("keys: down vk=%u", k.vk);
    } else if (present_no == k.down_at + 8U) {
        PostMessageW(hwnd, WM_KEYUP, k.vk, 1U | (static_cast<LPARAM>(scan) << 16) | (3UL << 30));
        SetInjectedTestKey(0);
    } else if (present_no >= k.down_at + 28U) {
        ++g_key_next;
    }
}

// Stage 6: left eye texture into the left half, right eye texture into the right half of the backbuffer (1:1 copy;
// the eye targets are eye_width x eye_height = half the backbuffer, rendered with the full-view projection, so each
// half is a horizontally squeezed full view: half side-by-side).
void* g_eye_tex_seen[2]{nullptr, nullptr};
ID3D12Resource* g_eye_res[2]{nullptr, nullptr};
std::atomic<std::uint32_t> g_pair_logs{0};

bool ShaderCompositePair(ID3D12Resource* backbuffer, ID3D12Resource* eye_l, ID3D12Resource* eye_r) noexcept;

void CompositeStereoPair(IDXGISwapChain* swap_chain) noexcept {
    if (!ActiveConfig().pair_composite) return;
    void* tex[2]{StereoEyeTexture(0), StereoEyeTexture(1)};
    if (tex[0] == nullptr || tex[1] == nullptr || g_direct_queue == nullptr) return;
    ComPtr<IDXGISwapChain3> sc3;
    if (FAILED(swap_chain->QueryInterface(IID_PPV_ARGS(&sc3)))) return;
    const UINT bb_index = sc3->GetCurrentBackBufferIndex();
    {
        // Builds 27297822 and 27382578 in gameplay: each frame calls Present twice on the same back buffer index (the game's own
        // call through sl.interposer.dll, then the FidelityFX frame-generation module's), and only the second one
        // follows the copy of the game's frame into the back buffer. At the first one the back buffer still holds an
        // older composite, so compositing there lays the old output over the eyes as the "HUD". With
        // composite_repeat_only, once a repeated index was seen, composite only on the repeat (live-gates-7).
        static UINT s_last_index = ~0U;
        static bool s_repeats_seen = false;
        const bool repeat = bb_index == s_last_index;
        s_last_index = bb_index;
        if (repeat) s_repeats_seen = true;
        if (ActiveConfig().composite_repeat_only && s_repeats_seen && !repeat) return;
    }
    ComPtr<ID3D12Resource> backbuffer;
    if (FAILED(sc3->GetBuffer(bb_index, IID_PPV_ARGS(&backbuffer))) || !backbuffer) return;
    AcquireSRWLockExclusive(&g_sbs_lock);
    for (int e = 0; e < 2; ++e) {
        if (tex[e] != g_eye_tex_seen[e]) {
            g_eye_tex_seen[e] = tex[e];
            g_eye_res[e] = FindD3dResourceInEngineTexture(tex[e], *reinterpret_cast<void* const*>(backbuffer.Get()));
            if (g_eye_res[e] != nullptr) {
                const D3D12_RESOURCE_DESC d = g_eye_res[e]->GetDesc();
                Log("stereo: eye %d texture %p -> ID3D12Resource %p (%llux%u arr=%u fmt=%u)", e, tex[e],
                    static_cast<void*>(g_eye_res[e]), static_cast<unsigned long long>(d.Width), d.Height,
                    static_cast<unsigned>(d.DepthOrArraySize), static_cast<unsigned>(d.Format));
            }
        }
    }
    if (g_eye_res[0] == nullptr || g_eye_res[1] == nullptr || g_eye_res[0] == g_eye_res[1] ||
        g_d3d12_device == nullptr || !g_ring.Init(g_d3d12_device)) {
        ReleaseSRWLockExclusive(&g_sbs_lock);
        return;
    }
    if (ActiveConfig().composite_shader && ShaderCompositePair(backbuffer.Get(), g_eye_res[0], g_eye_res[1])) {
        ReleaseSRWLockExclusive(&g_sbs_lock);
        if (g_pair_logs.fetch_add(1) < 1U) {
            Log("stereo: shader composite (HUD layer %s), convergence shift %d px per eye",
                ActiveConfig().skip_normal_scene ? "on" : "off", StereoConvergenceShiftPx());
        }
        return;
    }
    const D3D12_RESOURCE_DESC bd = backbuffer->GetDesc();
    const UINT half_w = static_cast<UINT>(bd.Width / 2U);
    ID3D12GraphicsCommandList* cl = g_ring.Begin();
    if (cl == nullptr) {
        ReleaseSRWLockExclusive(&g_sbs_lock);
        return;
    }
    const auto src_state = static_cast<D3D12_RESOURCE_STATES>(ActiveConfig().debug_src_state);
    TransitionResource(cl, backbuffer.Get(), D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_DEST);
    UINT used_w = 0;
    UINT used_h = 0;
    for (int e = 0; e < 2; ++e) {
        ID3D12Resource* const src = g_eye_res[e];
        const D3D12_RESOURCE_DESC sd = src->GetDesc();
        if (sd.Format != bd.Format) continue;
        const UINT w = static_cast<UINT>(sd.Width) < half_w ? static_cast<UINT>(sd.Width) : half_w;
        const UINT h = sd.Height < bd.Height ? sd.Height : bd.Height;
        used_w = w;
        used_h = h;
        D3D12_RESOURCE_BARRIER b{};
        b.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
        b.Transition.pResource = src;
        b.Transition.Subresource = 0;
        b.Transition.StateBefore = src_state;
        b.Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_SOURCE;
        if (src_state != D3D12_RESOURCE_STATE_COPY_SOURCE) cl->ResourceBarrier(1, &b);
        D3D12_TEXTURE_COPY_LOCATION dst{};
        dst.pResource = backbuffer.Get();
        dst.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
        D3D12_TEXTURE_COPY_LOCATION srcl{};
        srcl.pResource = src;
        srcl.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
        // Convergence: left eye image moves left by `shift` (drop its first columns), right eye moves right
        // (drawn `shift` columns in, its last columns dropped).
        const UINT shift = static_cast<UINT>(StereoConvergenceShiftPx()) < w / 4U ? static_cast<UINT>(StereoConvergenceShiftPx()) : 0U;
        const UINT src_x = e == 0 ? shift : 0U;
        const UINT dst_x = static_cast<UINT>(e) * half_w + (e == 0 ? 0U : shift);
        const D3D12_BOX box{src_x, 0U, 0U, src_x + (w - shift), h, 1U};
        cl->CopyTextureRegion(&dst, dst_x, (static_cast<UINT>(bd.Height) - h) / 2U, 0U, &srcl, &box);
        std::swap(b.Transition.StateBefore, b.Transition.StateAfter);
        if (src_state != D3D12_RESOURCE_STATE_COPY_SOURCE) cl->ResourceBarrier(1, &b);
    }
    TransitionResource(cl, backbuffer.Get(), D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PRESENT);
    g_ring.Submit(g_direct_queue);
    ReleaseSRWLockExclusive(&g_sbs_lock);
    if (g_pair_logs.fetch_add(1) < 1U) {
        Log("stereo: composited eye pair %ux%u into backbuffer halves (x=0 and x=%u), convergence shift %d px per eye",
            used_w, used_h, half_w, StereoConvergenceShiftPx());
    }
}

// Stage 6 shader composite (#294 live gates step 5): each half = its eye (with the convergence shift) and the
// game's HUD layer over it. With skip_normal_scene the game's own frame is only the HUD over black, so the HUD is
// taken from the backbuffer (copied first), squeezed into each half and laid over the eye with an alpha estimated
// from its brightness (screen depth: same position in both halves).
constexpr char kCompositeHlsl[] = R"(
Texture2DArray eyeL : register(t0);
Texture2DArray eyeR : register(t1);
Texture2D hud : register(t2);
SamplerState smp : register(s0);
cbuffer C : register(b0) { float shift_uv; float hud_on; float pad0; float pad1; };
struct V { float4 p : SV_Position; float2 uv : TEXCOORD0; };
V vs(uint id : SV_VertexID) {
    V o; float2 t = float2((id << 1) & 2, id & 2);
    o.uv = t; o.p = float4(t * float2(2, -2) + float2(-1, 1), 0, 1); return o;
}
float4 ps(V i) : SV_Target {
    float x = i.uv.x * 2.0; bool right = x >= 1.0; float u = right ? x - 1.0 : x;
    float ue = right ? u - shift_uv : u + shift_uv;
    float3 c = float3(0, 0, 0);
    if (ue >= 0.0 && ue <= 1.0) {
        c = right ? eyeR.SampleLevel(smp, float3(ue, i.uv.y, 0), 0).rgb : eyeL.SampleLevel(smp, float3(ue, i.uv.y, 0), 0).rgb;
    }
    float3 h = hud.SampleLevel(smp, float2(u, i.uv.y), 0).rgb * hud_on;
    float a = saturate(max(h.r, max(h.g, h.b)) * 1.5);
    return float4(c * (1.0 - a) + h, 1.0);
}
)";

using D3DCompileFn = HRESULT(WINAPI*)(const void*, SIZE_T, const char*, const void*, void*, const char*, const char*,
                                      UINT, UINT, ID3DBlob**, ID3DBlob**);
using SerializeRootSigFn = HRESULT(WINAPI*)(const D3D12_ROOT_SIGNATURE_DESC*, D3D_ROOT_SIGNATURE_VERSION, ID3DBlob**,
                                            ID3DBlob**);
struct ShaderComposite {
    bool tried = false;
    bool ready = false;
    ComPtr<ID3D12RootSignature> root;
    ComPtr<ID3D12PipelineState> pso;
    ComPtr<ID3D12DescriptorHeap> srv_heap;  // 4 ring slots x 3 SRVs
    ComPtr<ID3D12DescriptorHeap> rtv_heap;  // 4 ring slots x 1 RTV
    UINT srv_inc = 0;
    UINT rtv_inc = 0;
    ComPtr<ID3D12Resource> hud_tex;
    D3D12_RESOURCE_STATES hud_state = D3D12_RESOURCE_STATE_COPY_DEST;
    UINT64 hud_w = 0;
    UINT hud_h = 0;

    bool Init(ID3D12Device* dev, DXGI_FORMAT fmt) noexcept {
        if (tried) return ready;
        tried = true;
        HMODULE dc = LoadLibraryW(L"d3dcompiler_47.dll");
        HMODULE d12 = GetModuleHandleW(L"d3d12.dll");
        auto compile = dc != nullptr ? reinterpret_cast<D3DCompileFn>(GetProcAddress(dc, "D3DCompile")) : nullptr;
        auto serialize = d12 != nullptr ? reinterpret_cast<SerializeRootSigFn>(GetProcAddress(d12, "D3D12SerializeRootSignature")) : nullptr;
        if (compile == nullptr || serialize == nullptr) {
            Log("composite: D3DCompile=%p D3D12SerializeRootSignature=%p missing", reinterpret_cast<void*>(compile),
                reinterpret_cast<void*>(serialize));
            return false;
        }
        ComPtr<ID3DBlob> vs, ps, err;
        if (FAILED(compile(kCompositeHlsl, sizeof(kCompositeHlsl) - 1, "composite", nullptr, nullptr, "vs", "vs_5_0", 0, 0, &vs, &err)) ||
            FAILED(compile(kCompositeHlsl, sizeof(kCompositeHlsl) - 1, "composite", nullptr, nullptr, "ps", "ps_5_0", 0, 0, &ps, &err))) {
            Log("composite: shader compile failed: %s", err ? static_cast<const char*>(err->GetBufferPointer()) : "?");
            return false;
        }
        D3D12_DESCRIPTOR_RANGE range{D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 3, 0, 0, 0};
        D3D12_ROOT_PARAMETER params[2]{};
        params[0].ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE;
        params[0].DescriptorTable.NumDescriptorRanges = 1;
        params[0].DescriptorTable.pDescriptorRanges = &range;
        params[0].ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL;
        params[1].ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS;
        params[1].Constants.Num32BitValues = 4;
        params[1].ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL;
        D3D12_STATIC_SAMPLER_DESC samp{};
        samp.Filter = D3D12_FILTER_MIN_MAG_MIP_LINEAR;
        samp.AddressU = samp.AddressV = samp.AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP;
        samp.MaxLOD = D3D12_FLOAT32_MAX;
        samp.ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL;
        D3D12_ROOT_SIGNATURE_DESC rsd{2, params, 1, &samp, D3D12_ROOT_SIGNATURE_FLAG_NONE};
        ComPtr<ID3DBlob> rs_blob;
        if (FAILED(serialize(&rsd, D3D_ROOT_SIGNATURE_VERSION_1, &rs_blob, &err)) ||
            FAILED(dev->CreateRootSignature(0, rs_blob->GetBufferPointer(), rs_blob->GetBufferSize(), IID_PPV_ARGS(&root)))) {
            Log("composite: root signature failed");
            return false;
        }
        D3D12_GRAPHICS_PIPELINE_STATE_DESC pd{};
        pd.pRootSignature = root.Get();
        pd.VS = {vs->GetBufferPointer(), vs->GetBufferSize()};
        pd.PS = {ps->GetBufferPointer(), ps->GetBufferSize()};
        pd.BlendState.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL;
        pd.SampleMask = UINT_MAX;
        pd.RasterizerState.FillMode = D3D12_FILL_MODE_SOLID;
        pd.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
        pd.RasterizerState.DepthClipEnable = TRUE;
        pd.PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE;
        pd.NumRenderTargets = 1;
        pd.RTVFormats[0] = fmt;
        pd.SampleDesc.Count = 1;
        if (FAILED(dev->CreateGraphicsPipelineState(&pd, IID_PPV_ARGS(&pso)))) {
            Log("composite: pipeline state failed");
            return false;
        }
        D3D12_DESCRIPTOR_HEAP_DESC hd{D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 12, D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, 0};
        D3D12_DESCRIPTOR_HEAP_DESC rd{D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 4, D3D12_DESCRIPTOR_HEAP_FLAG_NONE, 0};
        if (FAILED(dev->CreateDescriptorHeap(&hd, IID_PPV_ARGS(&srv_heap))) ||
            FAILED(dev->CreateDescriptorHeap(&rd, IID_PPV_ARGS(&rtv_heap)))) {
            Log("composite: descriptor heaps failed");
            return false;
        }
        srv_inc = dev->GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        rtv_inc = dev->GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
        ready = true;
        Log("composite: shader composite ready");
        return true;
    }

    bool EnsureHud(ID3D12Device* dev, const D3D12_RESOURCE_DESC& bd) noexcept {
        if (hud_tex && hud_w == bd.Width && hud_h == bd.Height) return true;
        hud_tex.Reset();
        D3D12_HEAP_PROPERTIES hp{D3D12_HEAP_TYPE_DEFAULT, D3D12_CPU_PAGE_PROPERTY_UNKNOWN, D3D12_MEMORY_POOL_UNKNOWN, 0, 0};
        D3D12_RESOURCE_DESC d{};
        d.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D;
        d.Width = bd.Width;
        d.Height = bd.Height;
        d.DepthOrArraySize = 1;
        d.MipLevels = 1;
        d.Format = bd.Format;
        d.SampleDesc.Count = 1;
        if (FAILED(dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &d, D3D12_RESOURCE_STATE_COPY_DEST, nullptr,
                                                IID_PPV_ARGS(&hud_tex)))) {
            return false;
        }
        hud_state = D3D12_RESOURCE_STATE_COPY_DEST;
        hud_w = bd.Width;
        hud_h = bd.Height;
        return true;
    }
};
ShaderComposite g_shader_comp;

void Barrier(ID3D12GraphicsCommandList* cl, ID3D12Resource* r, UINT sub, D3D12_RESOURCE_STATES a,
             D3D12_RESOURCE_STATES b) noexcept {
    if (a == b) return;
    D3D12_RESOURCE_BARRIER x{};
    x.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
    x.Transition.pResource = r;
    x.Transition.Subresource = sub;
    x.Transition.StateBefore = a;
    x.Transition.StateAfter = b;
    cl->ResourceBarrier(1, &x);
}

// GPU capture for live checks (#294 gates 7): at Present, after the composite draw, copy eye L, eye R, the HUD layer
// (the game's own frame) and the composited output into a readback buffer. A worker thread waits for the copy, logs a
// line per capture (detail per eye, change since the last capture, left-right difference, eye passes since the last
// Present, camera), appends quarter-size eye images to small.raw, and writes full-size raw dumps every
// capture_full_every captures or when an eye's detail drops below capture_trigger x its recent median.
struct CaptureSlot {
    ComPtr<ID3D12Resource> buf;
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT fp[4]{};
    UINT rows[4]{};
    std::atomic<int> state{0};  // 0 free, 1 in flight, 2 processing
    std::uint64_t fence_value = 0;
    std::uint64_t seq = 0;
    std::uint64_t present_no = 0;
    double t_ms = 0.0;
    double frame_ms = 0.0;
    std::uint32_t eye_passes = 0;
    float cam[7]{};
};

constexpr int kCaptureSlots = 3;
constexpr UINT kSmallDiv = 4;

struct GpuCapture {
    bool tried = false;
    bool ready = false;
    CaptureSlot slot[kCaptureSlots];
    ComPtr<ID3D12Fence> fence;
    HANDLE wake = nullptr;
    std::atomic<std::uint64_t> fence_next{0};
    std::uint64_t seq = 0;
    int next_slot = 0;
    std::wstring dir;
    FILE* csv = nullptr;
    FILE* small_raw = nullptr;
    std::uint32_t full_written = 0;
    std::uint64_t last_qpc = 0;
    std::uint64_t composite_calls = 0;
    double qpc_ms = 0.0;
    std::uint64_t qpc0 = 0;
    // Worker-side history (per eye) for the trigger.
    float detail_hist[2][31]{};
    int hist_n = 0;
    std::vector<std::uint8_t> prev_small[2];
    std::uint32_t skipped_busy = 0;

    bool Init(ID3D12Device* dev, ID3D12Resource* eye, ID3D12Resource* backbuffer) noexcept;
    void Schedule(ID3D12GraphicsCommandList* cl, ID3D12Resource* eye_l, ID3D12Resource* eye_r, ID3D12Resource* hud,
                  ID3D12Resource* backbuffer, D3D12_RESOURCE_STATES eye_state) noexcept;
    void AfterSubmit() noexcept;
    void Process(CaptureSlot& s) noexcept;
};
GpuCapture g_capture;

DWORD WINAPI CaptureWorker(LPVOID) {
    for (;;) {
        WaitForSingleObject(g_capture.wake, 50);
        for (int i = 0; i < kCaptureSlots; ++i) {
            CaptureSlot& s = g_capture.slot[i];
            if (s.state.load(std::memory_order_acquire) != 1) continue;
            if (g_capture.fence->GetCompletedValue() < s.fence_value) continue;
            s.state.store(2, std::memory_order_release);
            g_capture.Process(s);
            s.state.store(0, std::memory_order_release);
        }
    }
}

bool GpuCapture::Init(ID3D12Device* dev, ID3D12Resource* eye, ID3D12Resource* backbuffer) noexcept {
    if (tried) return ready;
    tried = true;
    const GlacierConfig& cfg = ActiveConfig();
    if (cfg.capture_dir[0] != '\0') {
        wchar_t w[260]{};
        MultiByteToWideChar(CP_UTF8, 0, cfg.capture_dir, -1, w, 260);
        dir = w;
    } else {
        dir = RetailFilePath(L"flat3d-cap");
    }
    CreateDirectoryW(dir.c_str(), nullptr);
    csv = _wfopen((dir + L"\\capture.csv").c_str(), L"wb");
    small_raw = _wfopen((dir + L"\\small.raw").c_str(), L"wb");
    if (csv == nullptr || small_raw == nullptr || FAILED(dev->CreateFence(0, D3D12_FENCE_FLAG_NONE, IID_PPV_ARGS(&fence)))) {
        Log("capture: cannot open the output folder or fence");
        return false;
    }
    std::fprintf(csv, "seq,present,t_ms,frame_ms,eye_passes,detail_l,detail_r,change_l,change_r,lr_diff,luma_l,luma_r,"
                      "full,cam_x,cam_y,cam_z,q_x,q_y,q_z,q_w\n");
    const D3D12_RESOURCE_DESC ed = eye->GetDesc();
    const D3D12_RESOURCE_DESC bd = backbuffer->GetDesc();
    for (CaptureSlot& s : slot) {
        UINT64 offset = 0;
        for (int k = 0; k < 4; ++k) {
            D3D12_RESOURCE_DESC d = k < 2 ? ed : bd;
            d.DepthOrArraySize = 1;
            d.MipLevels = 1;
            UINT64 row_bytes = 0;
            UINT64 total = 0;
            dev->GetCopyableFootprints(&d, 0, 1, offset, &s.fp[k], &s.rows[k], &row_bytes, &total);
            offset += (total + D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT - 1) & ~static_cast<UINT64>(D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT - 1);
        }
        D3D12_HEAP_PROPERTIES hp{D3D12_HEAP_TYPE_READBACK, D3D12_CPU_PAGE_PROPERTY_UNKNOWN, D3D12_MEMORY_POOL_UNKNOWN, 0, 0};
        D3D12_RESOURCE_DESC bdsc{};
        bdsc.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
        bdsc.Width = offset;
        bdsc.Height = 1;
        bdsc.DepthOrArraySize = 1;
        bdsc.MipLevels = 1;
        bdsc.SampleDesc.Count = 1;
        bdsc.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
        if (FAILED(dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &bdsc, D3D12_RESOURCE_STATE_COPY_DEST, nullptr,
                                                IID_PPV_ARGS(&s.buf)))) {
            Log("capture: readback buffer (%llu bytes) failed", static_cast<unsigned long long>(offset));
            return false;
        }
    }
    LARGE_INTEGER f{};
    LARGE_INTEGER c{};
    QueryPerformanceFrequency(&f);
    QueryPerformanceCounter(&c);
    qpc_ms = 1000.0 / static_cast<double>(f.QuadPart);
    qpc0 = static_cast<std::uint64_t>(c.QuadPart);
    wake = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    HANDLE th = CreateThread(nullptr, 0, CaptureWorker, nullptr, 0, nullptr);
    if (th == nullptr) return false;
    CloseHandle(th);
    ready = true;
    Log("capture: every %u presents, full dumps every %u captures, trigger %.2f, eyes %llux%u, output %llux%u",
        cfg.capture_every, cfg.capture_full_every, cfg.capture_trigger, static_cast<unsigned long long>(ed.Width),
        ed.Height, static_cast<unsigned long long>(bd.Width), bd.Height);
    return true;
}

void GpuCapture::Schedule(ID3D12GraphicsCommandList* cl, ID3D12Resource* eye_l, ID3D12Resource* eye_r,
                          ID3D12Resource* hud, ID3D12Resource* backbuffer, D3D12_RESOURCE_STATES eye_state) noexcept {
    LARGE_INTEGER c{};
    QueryPerformanceCounter(&c);
    const auto now = static_cast<std::uint64_t>(c.QuadPart);
    const double frame_ms = last_qpc != 0 ? static_cast<double>(now - last_qpc) * qpc_ms : 0.0;
    last_qpc = now;
    float cam[7];
    const std::uint32_t passes = StereoFrameStats(cam);
    const std::uint32_t every = ActiveConfig().capture_every;
    const std::uint64_t present_no = g_present_count.load(std::memory_order_relaxed);
    // Count composited Presents, not all of them: with composite_repeat_only only every other Present gets here.
    const std::uint64_t composited = composite_calls++;
    if (every == 0U || composited % every != 0U) return;
    CaptureSlot& s = slot[next_slot];
    if (s.state.load(std::memory_order_acquire) != 0) {
        ++skipped_busy;
        return;
    }
    next_slot = (next_slot + 1) % kCaptureSlots;
    ID3D12Resource* src[4]{eye_l, eye_r, hud, backbuffer};
    const D3D12_RESOURCE_STATES before[4]{eye_state, eye_state, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                                          D3D12_RESOURCE_STATE_RENDER_TARGET};
    for (int k = 0; k < 4; ++k) {
        Barrier(cl, src[k], 0, before[k], D3D12_RESOURCE_STATE_COPY_SOURCE);
        D3D12_TEXTURE_COPY_LOCATION d{};
        d.pResource = s.buf.Get();
        d.Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
        d.PlacedFootprint = s.fp[k];
        D3D12_TEXTURE_COPY_LOCATION sl{};
        sl.pResource = src[k];
        sl.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
        sl.SubresourceIndex = 0;
        cl->CopyTextureRegion(&d, 0, 0, 0, &sl, nullptr);
        Barrier(cl, src[k], 0, D3D12_RESOURCE_STATE_COPY_SOURCE, before[k]);
    }
    s.seq = seq++;
    s.present_no = present_no;
    s.t_ms = static_cast<double>(now - qpc0) * qpc_ms;
    s.frame_ms = frame_ms;
    s.eye_passes = passes;
    std::memcpy(s.cam, cam, sizeof(cam));
    s.fence_value = 0;
    s.state.store(3, std::memory_order_release);  // recorded, waiting for the submit
}

void GpuCapture::AfterSubmit() noexcept {
    for (CaptureSlot& s : slot) {
        if (s.state.load(std::memory_order_acquire) != 3) continue;
        const std::uint64_t v = fence_next.fetch_add(1, std::memory_order_relaxed) + 1;
        g_direct_queue->Signal(fence.Get(), v);
        s.fence_value = v;
        s.state.store(1, std::memory_order_release);
        SetEvent(wake);
    }
}

void GpuCapture::Process(CaptureSlot& s) noexcept {
    std::uint8_t* base = nullptr;
    const D3D12_RANGE whole{0, static_cast<SIZE_T>(s.fp[3].Offset + static_cast<UINT64>(s.fp[3].Footprint.RowPitch) * s.rows[3])};
    if (FAILED(s.buf->Map(0, &whole, reinterpret_cast<void**>(&base))) || base == nullptr) return;
    const GlacierConfig& cfg = ActiveConfig();
    // Quarter-size RGB of each eye (box filter), detail = mean absolute luma gradient on it.
    float detail[2]{};
    float change[2]{};
    float luma[2]{};
    float lr = 0.0f;
    std::vector<std::uint8_t> sm[2];
    const UINT ew = s.fp[0].Footprint.Width;
    const UINT eh = s.fp[0].Footprint.Height;
    const UINT sw = ew / kSmallDiv;
    const UINT sh = eh / kSmallDiv;
    for (int e = 0; e < 2; ++e) {
        const std::uint8_t* img = base + s.fp[e].Offset;
        const UINT pitch = s.fp[e].Footprint.RowPitch;
        sm[e].resize(static_cast<std::size_t>(sw) * sh * 3U);
        for (UINT y = 0; y < sh; ++y) {
            for (UINT x = 0; x < sw; ++x) {
                unsigned acc[3]{};
                for (UINT dy = 0; dy < kSmallDiv; ++dy) {
                    const std::uint8_t* p = img + static_cast<std::size_t>(y * kSmallDiv + dy) * pitch + x * kSmallDiv * 4U;
                    for (UINT dx = 0; dx < kSmallDiv; ++dx) {
                        acc[0] += p[dx * 4U];
                        acc[1] += p[dx * 4U + 1U];
                        acc[2] += p[dx * 4U + 2U];
                    }
                }
                std::uint8_t* o = &sm[e][(static_cast<std::size_t>(y) * sw + x) * 3U];
                for (int c = 0; c < 3; ++c) o[c] = static_cast<std::uint8_t>(acc[c] / (kSmallDiv * kSmallDiv));
            }
        }
        double g = 0.0;
        double l = 0.0;
        double ch = 0.0;
        auto lum = [&](const std::vector<std::uint8_t>& v, UINT x, UINT y) {
            const std::uint8_t* p = &v[(static_cast<std::size_t>(y) * sw + x) * 3U];
            return 0.299f * p[0] + 0.587f * p[1] + 0.114f * p[2];
        };
        const bool have_prev = prev_small[e].size() == sm[e].size();
        for (UINT y = 0; y + 1 < sh; ++y) {
            for (UINT x = 0; x + 1 < sw; ++x) {
                const float c0 = lum(sm[e], x, y);
                g += std::fabs(c0 - lum(sm[e], x + 1, y)) + std::fabs(c0 - lum(sm[e], x, y + 1));
                l += c0;
                if (have_prev) ch += std::fabs(c0 - lum(prev_small[e], x, y));
            }
        }
        const double n = static_cast<double>(sw - 1) * static_cast<double>(sh - 1);
        detail[e] = static_cast<float>(g / n);
        luma[e] = static_cast<float>(l / n);
        change[e] = have_prev ? static_cast<float>(ch / n) : 0.0f;
    }
    {
        double d = 0.0;
        for (std::size_t i = 0; i < sm[0].size(); ++i) d += std::abs(static_cast<int>(sm[0][i]) - static_cast<int>(sm[1][i]));
        lr = static_cast<float>(d / static_cast<double>(sm[0].size()));
    }
    // Trigger: detail below capture_trigger x the median of the last 31 captures (either eye).
    bool trig = false;
    if (cfg.capture_trigger > 0.0f && hist_n >= 15) {
        for (int e = 0; e < 2; ++e) {
            float tmp[31];
            const int n = hist_n < 31 ? hist_n : 31;
            std::memcpy(tmp, detail_hist[e], sizeof(float) * static_cast<std::size_t>(n));
            std::nth_element(tmp, tmp + n / 2, tmp + n);
            if (detail[e] < cfg.capture_trigger * tmp[n / 2]) trig = true;
        }
    }
    for (int e = 0; e < 2; ++e) detail_hist[e][hist_n % 31] = detail[e];
    ++hist_n;
    const bool periodic = cfg.capture_full_every != 0U && s.seq % cfg.capture_full_every == 0U;
    const bool full = (trig || periodic) && full_written < cfg.capture_full_max;
    if (full) {
        static const wchar_t* const kNames[4]{L"L", L"R", L"H", L"O"};
        for (int k = 0; k < 4; ++k) {
            wchar_t name[64];
            std::swprintf(name, 64, L"\\full_%06llu_%ls_%ux%u.raw", static_cast<unsigned long long>(s.seq), kNames[k],
                          s.fp[k].Footprint.Width, s.fp[k].Footprint.Height);
            FILE* f = _wfopen((dir + name).c_str(), L"wb");
            if (f == nullptr) continue;
            const std::uint8_t* img = base + s.fp[k].Offset;
            for (UINT y = 0; y < s.fp[k].Footprint.Height; ++y) {
                std::fwrite(img + static_cast<std::size_t>(y) * s.fp[k].Footprint.RowPitch, 1,
                            static_cast<std::size_t>(s.fp[k].Footprint.Width) * 4U, f);
            }
            std::fclose(f);
        }
        ++full_written;
    }
    const D3D12_RANGE none{0, 0};
    s.buf->Unmap(0, &none);
    std::fwrite(sm[0].data(), 1, sm[0].size(), small_raw);
    std::fwrite(sm[1].data(), 1, sm[1].size(), small_raw);
    std::fprintf(csv, "%llu,%llu,%.2f,%.2f,%u,%.3f,%.3f,%.3f,%.3f,%.3f,%.2f,%.2f,%d,%.3f,%.3f,%.3f,%.4f,%.4f,%.4f,%.4f\n",
                 static_cast<unsigned long long>(s.seq), static_cast<unsigned long long>(s.present_no), s.t_ms,
                 s.frame_ms, s.eye_passes, detail[0], detail[1], change[0], change[1], lr, luma[0], luma[1],
                 full ? (trig ? 2 : 1) : 0, s.cam[0], s.cam[1], s.cam[2], s.cam[3], s.cam[4], s.cam[5], s.cam[6]);
    if ((s.seq % 64U) == 0U) {
        std::fflush(csv);
        std::fflush(small_raw);
    }
    prev_small[0] = std::move(sm[0]);
    prev_small[1] = std::move(sm[1]);
    if (trig && full) Log("capture: seq %llu detail L %.2f R %.2f below trigger, full dump written",
                          static_cast<unsigned long long>(s.seq), detail[0], detail[1]);
}

// Returns true if it drew; false to fall back to the copy composite.
bool ShaderCompositePair(ID3D12Resource* backbuffer, ID3D12Resource* eye_l, ID3D12Resource* eye_r) noexcept {
    const D3D12_RESOURCE_DESC bd = backbuffer->GetDesc();
    if (!g_shader_comp.Init(g_d3d12_device, bd.Format) || !g_shader_comp.EnsureHud(g_d3d12_device, bd)) return false;
    ID3D12GraphicsCommandList* cl = g_ring.Begin();
    if (cl == nullptr) return false;
    const std::size_t slot = g_ring.active_slot;
    ShaderComposite& sc = g_shader_comp;
    const bool hud_on = ActiveConfig().skip_normal_scene;
    const auto eye_state = static_cast<D3D12_RESOURCE_STATES>(ActiveConfig().debug_src_state);

    // 1. HUD layer: copy the game's frame out of the backbuffer.
    Barrier(cl, sc.hud_tex.Get(), 0, sc.hud_state, D3D12_RESOURCE_STATE_COPY_DEST);
    Barrier(cl, backbuffer, 0, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_SOURCE);
    cl->CopyResource(sc.hud_tex.Get(), backbuffer);
    Barrier(cl, sc.hud_tex.Get(), 0, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    sc.hud_state = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
    Barrier(cl, backbuffer, 0, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
    Barrier(cl, eye_l, 0, eye_state, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    Barrier(cl, eye_r, 0, eye_state, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);

    // 2. Descriptors for this ring slot.
    D3D12_CPU_DESCRIPTOR_HANDLE cpu = sc.srv_heap->GetCPUDescriptorHandleForHeapStart();
    cpu.ptr += slot * 3U * sc.srv_inc;
    for (int e = 0; e < 2; ++e) {
        ID3D12Resource* r = e == 0 ? eye_l : eye_r;
        D3D12_SHADER_RESOURCE_VIEW_DESC v{};
        v.Format = r->GetDesc().Format;
        v.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2DARRAY;
        v.Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
        v.Texture2DArray.MipLevels = 1;
        v.Texture2DArray.ArraySize = 1;
        D3D12_CPU_DESCRIPTOR_HANDLE h{cpu.ptr + static_cast<SIZE_T>(e) * sc.srv_inc};
        g_d3d12_device->CreateShaderResourceView(r, &v, h);
    }
    {
        D3D12_SHADER_RESOURCE_VIEW_DESC v{};
        v.Format = bd.Format;
        v.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D;
        v.Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
        v.Texture2D.MipLevels = 1;
        D3D12_CPU_DESCRIPTOR_HANDLE h{cpu.ptr + 2U * sc.srv_inc};
        g_d3d12_device->CreateShaderResourceView(sc.hud_tex.Get(), &v, h);
    }
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = sc.rtv_heap->GetCPUDescriptorHandleForHeapStart();
    rtv.ptr += slot * sc.rtv_inc;
    g_d3d12_device->CreateRenderTargetView(backbuffer, nullptr, rtv);

    // 3. Draw.
    ID3D12DescriptorHeap* heaps[] = {sc.srv_heap.Get()};
    cl->SetDescriptorHeaps(1, heaps);
    cl->SetGraphicsRootSignature(sc.root.Get());
    D3D12_GPU_DESCRIPTOR_HANDLE gpu = sc.srv_heap->GetGPUDescriptorHandleForHeapStart();
    gpu.ptr += slot * 3U * sc.srv_inc;
    cl->SetGraphicsRootDescriptorTable(0, gpu);
    const D3D12_RESOURCE_DESC ed = eye_l->GetDesc();
    const float consts[4]{static_cast<float>(StereoConvergenceShiftPx()) / static_cast<float>(ed.Width),
                          hud_on ? 1.0f : 0.0f, 0.0f, 0.0f};
    cl->SetGraphicsRoot32BitConstants(1, 4, consts, 0);
    cl->SetPipelineState(sc.pso.Get());
    const D3D12_VIEWPORT vp{0.0f, 0.0f, static_cast<float>(bd.Width), static_cast<float>(bd.Height), 0.0f, 1.0f};
    const D3D12_RECT sr{0, 0, static_cast<LONG>(bd.Width), static_cast<LONG>(bd.Height)};
    cl->RSSetViewports(1, &vp);
    cl->RSSetScissorRects(1, &sr);
    cl->OMSetRenderTargets(1, &rtv, FALSE, nullptr);
    cl->IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    cl->DrawInstanced(3, 1, 0, 0);

    Barrier(cl, eye_l, 0, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, eye_state);
    Barrier(cl, eye_r, 0, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, eye_state);
    const bool capture = ActiveConfig().capture_every != 0U && g_capture.Init(g_d3d12_device, eye_l, backbuffer);
    if (capture) g_capture.Schedule(cl, eye_l, eye_r, sc.hud_tex.Get(), backbuffer, eye_state);
    Barrier(cl, backbuffer, 0, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
    g_ring.Submit(g_direct_queue);
    if (capture) g_capture.AfterSubmit();
    return true;
}

// Diagnostics: a few Presents now and then with their back buffer index, eye passes seen so far and call stack.
void LogPresentStack(IDXGISwapChain* swap_chain) noexcept {
    const std::uint64_t n = g_present_count.load(std::memory_order_relaxed);
    if (ActiveConfig().capture_every == 0U || n % 3000U >= 6U) return;
    ComPtr<IDXGISwapChain3> sc3;
    UINT idx = 99U;
    void* bb = nullptr;
    if (SUCCEEDED(swap_chain->QueryInterface(IID_PPV_ARGS(&sc3)))) {
        idx = sc3->GetCurrentBackBufferIndex();
        ComPtr<ID3D12Resource> r;
        if (SUCCEEDED(sc3->GetBuffer(idx, IID_PPV_ARGS(&r)))) bb = r.Get();
    }
    DXGI_SWAP_CHAIN_DESC sd{};
    (void)swap_chain->GetDesc(&sd);
    void* frames[12]{};
    const USHORT got = RtlCaptureStackBackTrace(1, 12, frames, nullptr);
    char line[640];
    int len = 0;
    for (USHORT i = 0; i < got && len < static_cast<int>(sizeof(line)) - 64; ++i) {
        HMODULE m = nullptr;
        wchar_t path[MAX_PATH]{};
        const wchar_t* name = L"?";
        if (GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                               reinterpret_cast<LPCWSTR>(frames[i]), &m) && m != nullptr) {
            GetModuleFileNameW(m, path, MAX_PATH);
            const wchar_t* slash = std::wcsrchr(path, L'\\');
            name = slash != nullptr ? slash + 1 : path;
        }
        len += std::snprintf(line + len, sizeof(line) - static_cast<std::size_t>(len), " %ls+%llx", name,
                             static_cast<unsigned long long>(reinterpret_cast<std::uintptr_t>(frames[i]) -
                                                             reinterpret_cast<std::uintptr_t>(m)));
    }
    Log("dxgi: present #%llu swapchain %p hwnd %p buffers %u buffer %u (%p) eye passes pending %u stack%s",
        static_cast<unsigned long long>(n), static_cast<void*>(swap_chain), static_cast<void*>(sd.OutputWindow),
        sd.BufferCount, idx, bb, StereoEyePassesPending(), line);
}

HRESULT STDMETHODCALLTYPE HookedPresent(IDXGISwapChain* swap_chain,
                                        UINT sync_interval,
                                        UINT flags) {
    NotePresentCaller(reinterpret_cast<std::uintptr_t>(_ReturnAddress()));
    NoteDepthFrame();
    LogPresentStack(swap_chain);
    PollGlacierHotkeys();
    CompositeEyesIntoBackbuffer(swap_chain);
    CompositeExtraPass(swap_chain);
    CompositeStereoPair(swap_chain);
    LogFrameRate();
    {
        DXGI_SWAP_CHAIN_DESC kd{};
        if (SUCCEEDED(swap_chain->GetDesc(&kd))) {
            PumpTestKeys(kd.OutputWindow, g_present_count.load(std::memory_order_relaxed));
        }
    }

    const std::uint64_t n = g_present_count.fetch_add(1, std::memory_order_relaxed) + 1;
    if (n == 1ULL) {
        DXGI_SWAP_CHAIN_DESC desc{};
        if (SUCCEEDED(swap_chain->GetDesc(&desc))) {
            EnsureBorderlessSbsWindow(desc.OutputWindow);
            const GlacierConfig& cfg = ActiveConfig();
            Log("dxgi: first IDXGISwapChain::Present backbuffer=%ux%u fmt=%u hwnd=%p "
                "target_sbs=%ux%u (L=[0..%u) R=[%u..%u))",
                desc.BufferDesc.Width,
                desc.BufferDesc.Height,
                static_cast<unsigned>(desc.BufferDesc.Format),
                desc.OutputWindow,
                cfg.sbs_width,
                cfg.sbs_height,
                cfg.eye_width,
                cfg.eye_width,
                cfg.sbs_width);
        }
    }

    return g_orig_present(swap_chain, sync_interval, flags);
}

void STDMETHODCALLTYPE HookedExecuteCommandLists(ID3D12CommandQueue* queue,
                                                 UINT num_lists,
                                                 ID3D12CommandList* const* lists) {
    if (g_direct_queue == nullptr && queue != nullptr) {
        const D3D12_COMMAND_QUEUE_DESC qdesc = queue->GetDesc();
        if (qdesc.Type == D3D12_COMMAND_LIST_TYPE_DIRECT) {
            AcquireSRWLockExclusive(&g_sbs_lock);
            if (g_direct_queue == nullptr) {
                g_direct_queue = queue;
            }
            ReleaseSRWLockExclusive(&g_sbs_lock);
        }
    }
    g_orig_execute_lists(queue, num_lists, lists);
}

// Depth clears (#294 gates 7): map depth-stencil views to their texture size, count clears per (size, value) for the
// frame-rate log, and with hud_depth_clear clear the depth target of the given size to hud_depth_value instead (the
// normal pass's depth when its scene is skipped, so depth-tested world draws it still makes fail).
constexpr std::size_t kId3d12DeviceCreateDepthStencilView = 21;
constexpr std::size_t kCmdListClearDepthStencilView = 47;
using CreateDsvFn = void(STDMETHODCALLTYPE*)(ID3D12Device*, ID3D12Resource*, const D3D12_DEPTH_STENCIL_VIEW_DESC*,
                                             D3D12_CPU_DESCRIPTOR_HANDLE);
using ClearDsvFn = void(STDMETHODCALLTYPE*)(ID3D12GraphicsCommandList*, D3D12_CPU_DESCRIPTOR_HANDLE, D3D12_CLEAR_FLAGS,
                                            FLOAT, UINT8, UINT, const D3D12_RECT*);
CreateDsvFn g_orig_create_dsv = nullptr;
ClearDsvFn g_orig_clear_dsv = nullptr;
struct DsvEntry {
    SIZE_T ptr = 0;
    std::uint32_t w = 0;
    std::uint32_t h = 0;
};
constexpr std::size_t kDsvSlots = 8192;
DsvEntry g_dsv[kDsvSlots];
SRWLOCK g_dsv_lock = SRWLOCK_INIT;
struct ClearStat {
    SIZE_T dsv = 0;
    std::uint32_t w = 0;
    std::uint32_t h = 0;
    float depth = 0.0f;
    std::uint32_t count = 0;
    std::uint32_t replaced = 0;
};
constexpr std::size_t kClearStats = 16;
ClearStat g_clear_stats[kClearStats];
SRWLOCK g_clear_lock = SRWLOCK_INIT;

std::size_t DsvSlot(SIZE_T ptr) noexcept {
    return static_cast<std::size_t>((ptr >> 4) * 2654435761ULL) % kDsvSlots;
}

std::atomic<std::uint32_t> g_depth_clear_index{0};
std::atomic<std::uint32_t> g_depth_mask{0};
std::atomic<std::uint32_t> g_depth_order_logs{0};  // frames left to log the clear order for

void STDMETHODCALLTYPE HookedCreateDsv(ID3D12Device* dev, ID3D12Resource* res, const D3D12_DEPTH_STENCIL_VIEW_DESC* desc,
                                       D3D12_CPU_DESCRIPTOR_HANDLE handle) {
    g_orig_create_dsv(dev, res, desc, handle);
    std::uint32_t w = 0;
    std::uint32_t h = 0;
    if (res != nullptr) {
        const D3D12_RESOURCE_DESC d = res->GetDesc();
        w = static_cast<std::uint32_t>(d.Width);
        h = d.Height;
    }
    AcquireSRWLockExclusive(&g_dsv_lock);
    std::size_t i = DsvSlot(handle.ptr);
    for (std::size_t n = 0; n < kDsvSlots; ++n, i = (i + 1) % kDsvSlots) {
        if (g_dsv[i].ptr == handle.ptr || g_dsv[i].ptr == 0) {
            g_dsv[i] = DsvEntry{handle.ptr, w, h};
            break;
        }
    }
    ReleaseSRWLockExclusive(&g_dsv_lock);
}

void STDMETHODCALLTYPE HookedClearDsv(ID3D12GraphicsCommandList* cl, D3D12_CPU_DESCRIPTOR_HANDLE dsv,
                                      D3D12_CLEAR_FLAGS flags, FLOAT depth, UINT8 stencil, UINT nrects,
                                      const D3D12_RECT* rects) {
    std::uint32_t w = 0;
    std::uint32_t h = 0;
    AcquireSRWLockShared(&g_dsv_lock);
    std::size_t i = DsvSlot(dsv.ptr);
    for (std::size_t n = 0; n < kDsvSlots; ++n, i = (i + 1) % kDsvSlots) {
        if (g_dsv[i].ptr == dsv.ptr) {
            w = g_dsv[i].w;
            h = g_dsv[i].h;
            break;
        }
        if (g_dsv[i].ptr == 0) break;
    }
    ReleaseSRWLockShared(&g_dsv_lock);
    const GlacierConfig& cfg = ActiveConfig();
    // Clears of the hud_depth_w x hud_depth_h size are numbered from 0 after each Present; hud_depth_mask picks the
    // ones to replace (bit n = the n-th such clear of the frame). The order is logged now and then with the thread.
    bool replace = false;
    if ((flags & D3D12_CLEAR_FLAG_DEPTH) != 0 && w == cfg.hud_depth_w && h == cfg.hud_depth_h) {
        const std::uint32_t idx = g_depth_clear_index.fetch_add(1, std::memory_order_relaxed);
        replace = cfg.hud_depth_clear && cfg.skip_normal_scene && idx < 32U &&
                  ((g_depth_mask.load(std::memory_order_relaxed) >> idx) & 1U) != 0U;
        if (g_depth_order_logs.load(std::memory_order_relaxed) > 0U) {
            Log("depth: clear #%u of the frame, dsv %llx, thread %lu%s", idx, static_cast<unsigned long long>(dsv.ptr),
                GetCurrentThreadId(), replace ? " (replaced)" : "");
        }
    }
    AcquireSRWLockExclusive(&g_clear_lock);
    for (ClearStat& c : g_clear_stats) {
        if ((c.dsv == dsv.ptr && c.depth == depth) || c.count == 0) {
            c.dsv = dsv.ptr;
            c.w = w;
            c.h = h;
            c.depth = depth;
            ++c.count;
            if (replace) ++c.replaced;
            break;
        }
    }
    ReleaseSRWLockExclusive(&g_clear_lock);
    g_orig_clear_dsv(cl, dsv, flags, replace ? cfg.hud_depth_value : depth, stencil, nrects, rects);
}

void NoteDepthFrame() noexcept {
    static bool init = false;
    if (!init) {
        init = true;
        g_depth_mask.store(ActiveConfig().hud_depth_mask, std::memory_order_relaxed);
    }
    const std::uint32_t n = g_depth_clear_index.exchange(0, std::memory_order_relaxed);
    const std::uint32_t left = g_depth_order_logs.load(std::memory_order_relaxed);
    if (left > 0U) {
        Log("depth: Present after %u clears of the chosen size", n);
        g_depth_order_logs.store(left - 1U, std::memory_order_relaxed);
    }
    if (ActiveConfig().depth_clear_hooks && g_present_count.load(std::memory_order_relaxed) % 3000U == 1500U) {
        g_depth_order_logs.store(4U, std::memory_order_relaxed);
    }
}

void SetHudDepthMask(std::uint32_t mask) noexcept {
    g_depth_mask.store(mask, std::memory_order_relaxed);
    Log("depth: hud depth mask now %x", mask);
}

void LogClearStats() noexcept {
    char line[1024];
    int n = 0;
    AcquireSRWLockExclusive(&g_clear_lock);
    for (ClearStat& c : g_clear_stats) {
        if (c.count == 0) continue;
        n += std::snprintf(line + n, sizeof(line) - static_cast<std::size_t>(n), " %llx=%ux%u@%.2f:%u/%u",
                           static_cast<unsigned long long>(c.dsv), c.w, c.h, c.depth, c.count, c.replaced);
        if (n >= static_cast<int>(sizeof(line)) - 64) break;
    }
    for (ClearStat& c : g_clear_stats) c = ClearStat{};
    ReleaseSRWLockExclusive(&g_clear_lock);
    if (n > 0) Log("perf: depth clears (size@value:count/replaced)%s", line);
}

void HookDepthClears(ID3D12Device* dev) noexcept {
    static bool done = false;
    if (done || dev == nullptr) return;
    done = true;
    ComPtr<ID3D12CommandAllocator> alloc;
    ComPtr<ID3D12GraphicsCommandList> list;
    if (FAILED(dev->CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT, IID_PPV_ARGS(&alloc))) ||
        FAILED(dev->CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, alloc.Get(), nullptr, IID_PPV_ARGS(&list)))) {
        return;
    }
    list->Close();
    const bool a = detour::SwapVtableSlot(dev, kId3d12DeviceCreateDepthStencilView,
                                          reinterpret_cast<void*>(&HookedCreateDsv),
                                          reinterpret_cast<void**>(&g_orig_create_dsv));
    const bool b = detour::SwapVtableSlot(list.Get(), kCmdListClearDepthStencilView,
                                          reinterpret_cast<void*>(&HookedClearDsv),
                                          reinterpret_cast<void**>(&g_orig_clear_dsv));
    Log("dxgi: depth view/clear hooks %d %d", a ? 1 : 0, b ? 1 : 0);
}

void CaptureDirectQueue(IUnknown* device_or_queue) noexcept {
    if (device_or_queue == nullptr) {
        return;
    }
    ComPtr<ID3D12CommandQueue> queue;
    if (SUCCEEDED(device_or_queue->QueryInterface(IID_PPV_ARGS(&queue))) && queue) {
        const D3D12_COMMAND_QUEUE_DESC qdesc = queue->GetDesc();
        if (qdesc.Type == D3D12_COMMAND_LIST_TYPE_DIRECT) {
            AcquireSRWLockExclusive(&g_sbs_lock);
            g_direct_queue = queue.Get();
            if (g_d3d12_device == nullptr) {
                ID3D12Device* dev = nullptr;
                if (SUCCEEDED(queue->GetDevice(IID_PPV_ARGS(&dev)))) {
                    g_d3d12_device = dev;
                }
            }
            ReleaseSRWLockExclusive(&g_sbs_lock);
            if (ActiveConfig().depth_clear_hooks) HookDepthClears(g_d3d12_device);

            (void)detour::SwapVtableSlot(queue.Get(),
                                         kId3d12QueueExecuteCommandLists,
                                         reinterpret_cast<void*>(&HookedExecuteCommandLists),
                                         reinterpret_cast<void**>(&g_orig_execute_lists));
        }
    }
}

void HookSwapChainInstance(IDXGISwapChain* swap_chain,
                           IUnknown* queue_or_device,
                           const char* label) noexcept {
    CaptureDirectQueue(queue_or_device);
    if (swap_chain == nullptr || g_present_hooked.load(std::memory_order_acquire)) {
        return;
    }
    std::lock_guard<std::mutex> lock(g_dxgi_mutex);
    if (g_present_hooked.load(std::memory_order_relaxed)) {
        return;
    }
    if (detour::SwapVtableSlot(swap_chain,
                               kIdxgiSwapChainPresent,
                               reinterpret_cast<void*>(&HookedPresent),
                               reinterpret_cast<void**>(&g_orig_present))) {
        g_present_hooked.store(true, std::memory_order_release);
        Log("dxgi: hooked IDXGISwapChain::Present via %s (zero exe RVA, Row 15)", label);
    }
}

HRESULT STDMETHODCALLTYPE HookedCreateSwapChain(IDXGIFactory* factory,
                                                IUnknown* device,
                                                DXGI_SWAP_CHAIN_DESC* desc,
                                                IDXGISwapChain** out_swap_chain) {
    DXGI_SWAP_CHAIN_DESC patched{};
    DXGI_SWAP_CHAIN_DESC* effective = desc;
    if (desc != nullptr && IsStereo3DActive()) {
        patched = *desc;
        const GlacierConfig& cfg = ActiveConfig();
        if (patched.BufferDesc.Width == cfg.eye_width &&
            patched.BufferDesc.Height == cfg.eye_height) {
            patched.BufferDesc.Width = cfg.sbs_width;
            patched.BufferDesc.Height = cfg.sbs_height;
            patched.Windowed = TRUE;
            effective = &patched;
        }
    }
    const HRESULT hr = g_orig_create_swapchain(factory, device, effective, out_swap_chain);
    if (SUCCEEDED(hr) && out_swap_chain != nullptr && *out_swap_chain != nullptr) {
        HookSwapChainInstance(*out_swap_chain, device, "IDXGIFactory::CreateSwapChain");
    }
    return hr;
}

HRESULT STDMETHODCALLTYPE HookedCreateSwapChainForHwnd(
    IDXGIFactory2* factory,
    IUnknown* device,
    HWND hwnd,
    const DXGI_SWAP_CHAIN_DESC1* desc,
    const DXGI_SWAP_CHAIN_FULLSCREEN_DESC* fullscreen_desc,
    IDXGIOutput* restrict_output,
    IDXGISwapChain1** out_swap_chain) {
    DXGI_SWAP_CHAIN_DESC1 patched{};
    const DXGI_SWAP_CHAIN_DESC1* effective = desc;
    const DXGI_SWAP_CHAIN_FULLSCREEN_DESC* effective_fs = fullscreen_desc;
    if (desc != nullptr && IsStereo3DActive()) {
        const GlacierConfig& cfg = ActiveConfig();
        if (desc->Width == cfg.eye_width &&
            (desc->Height == cfg.eye_height || desc->Height <= 1200U)) {
            patched = *desc;
            patched.Width = cfg.sbs_width;
            patched.Height = cfg.sbs_height;
            effective = &patched;
            effective_fs = nullptr;  // Force borderless windowed swapchain under vkd3d-proton.
        }
    }
    const HRESULT hr = g_orig_create_swapchain_hwnd(
        factory, device, hwnd, effective, effective_fs, restrict_output, out_swap_chain);
    if (SUCCEEDED(hr) && out_swap_chain != nullptr && *out_swap_chain != nullptr) {
        HookSwapChainInstance(*out_swap_chain, device, "IDXGIFactory2::CreateSwapChainForHwnd");
    }
    return hr;
}

void HookFactoryVtable(void* factory_obj) noexcept {
    if (factory_obj == nullptr) {
        return;
    }
    auto* unk = static_cast<IUnknown*>(factory_obj);
    ComPtr<IDXGIFactory> fac1;
    if (SUCCEEDED(unk->QueryInterface(IID_PPV_ARGS(&fac1))) && fac1) {
        (void)detour::SwapVtableSlot(fac1.Get(),
                                     kIdxgiFactoryCreateSwapChain,
                                     reinterpret_cast<void*>(&HookedCreateSwapChain),
                                     reinterpret_cast<void**>(&g_orig_create_swapchain));
    }
    ComPtr<IDXGIFactory2> fac2;
    if (SUCCEEDED(unk->QueryInterface(IID_PPV_ARGS(&fac2))) && fac2) {
        (void)detour::SwapVtableSlot(fac2.Get(),
                                     kIdxgiFactory2CreateSwapChainForHwnd,
                                     reinterpret_cast<void*>(&HookedCreateSwapChainForHwnd),
                                     reinterpret_cast<void**>(&g_orig_create_swapchain_hwnd));
    }
}

HRESULT WINAPI HookedCreateDXGIFactory(REFIID riid, void** ppFactory) {
    const HRESULT hr = g_orig_create_factory(riid, ppFactory);
    if (SUCCEEDED(hr) && ppFactory != nullptr && *ppFactory != nullptr) {
        HookFactoryVtable(*ppFactory);
    }
    return hr;
}

HRESULT WINAPI HookedCreateDXGIFactory1(REFIID riid, void** ppFactory) {
    const HRESULT hr = g_orig_create_factory1(riid, ppFactory);
    if (SUCCEEDED(hr) && ppFactory != nullptr && *ppFactory != nullptr) {
        HookFactoryVtable(*ppFactory);
    }
    return hr;
}

}  // namespace

void RegisterEyeRenderTarget(std::uint32_t eye_index,
                             ID3D12Resource* resource,
                             D3D12_RESOURCE_STATES state) noexcept {
    if (eye_index >= 2U || resource == nullptr) {
        return;
    }
    AcquireSRWLockExclusive(&g_sbs_lock);
    if (g_eye_surface[eye_index] != resource) {
        if (g_eye_surface[eye_index] != nullptr) {
            g_eye_surface[eye_index]->Release();
        }
        resource->AddRef();
        g_eye_surface[eye_index] = resource;
    }
    g_eye_state[eye_index] = state;
    ReleaseSRWLockExclusive(&g_sbs_lock);
}

ID3D12Device* CapturedD3D12Device() noexcept {
    AcquireSRWLockShared(&g_sbs_lock);
    ID3D12Device* const dev = g_d3d12_device;
    ReleaseSRWLockShared(&g_sbs_lock);
    return dev;
}

bool InstallDxgiSbsHooks() noexcept {
    HMODULE exe_mod = GetModuleHandleW(nullptr);
    bool iat_fac0 = false;
    bool iat_fac1 = false;
    if (exe_mod != nullptr) {
        iat_fac0 = detour::HookModuleIat(exe_mod,
                                         "dxgi.dll",
                                         "CreateDXGIFactory",
                                         reinterpret_cast<void*>(&HookedCreateDXGIFactory),
                                         reinterpret_cast<void**>(&g_orig_create_factory));
        iat_fac1 = detour::HookModuleIat(exe_mod,
                                         "dxgi.dll",
                                         "CreateDXGIFactory1",
                                         reinterpret_cast<void*>(&HookedCreateDXGIFactory1),
                                         reinterpret_cast<void**>(&g_orig_create_factory1));
    }

    HMODULE dxgi_mod = GetModuleHandleW(L"dxgi.dll");
    if (dxgi_mod == nullptr) {
        dxgi_mod = LoadLibraryW(L"dxgi.dll");
    }
    bool vtbl_hooked = false;
    if (dxgi_mod != nullptr) {
        const auto create_fac1 = reinterpret_cast<CreateDXGIFactory1Fn>(
            GetProcAddress(dxgi_mod, "CreateDXGIFactory1"));
        if (create_fac1 != nullptr) {
            ComPtr<IDXGIFactory2> fac2;
            if (SUCCEEDED(create_fac1(IID_PPV_ARGS(&fac2))) && fac2) {
                HookFactoryVtable(fac2.Get());
                vtbl_hooked = (g_orig_create_swapchain != nullptr ||
                               g_orig_create_swapchain_hwnd != nullptr);
            }
        }
    }

    Log("dxgi: loader-side factory hooks armed (IAT CreateDXGIFactory=%d CreateDXGIFactory1=%d, "
        "IDXGIFactory2 vtable=%d)",
        iat_fac0 ? 1 : 0,
        iat_fac1 ? 1 : 0,
        vtbl_hooked ? 1 : 0);
    return iat_fac0 || iat_fac1 || vtbl_hooked;
}

}  // namespace glaciersbs
