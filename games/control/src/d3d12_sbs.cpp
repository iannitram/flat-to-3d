// SPDX-License-Identifier: GPL-3.0-only AND MIT
// Flat to 3D — Control (`steam:870780`, Remedy Northlight, Direct3D 12) D3D12 command-list
// `[0..1920)` / `[1920..3840)` viewport/scissor halving, `+1920 px` CoherentUIGT 2D HUD draw
// replay, DXGI `Present` hook, `VK_F8` stereo toggle, and frame telemetry (#451).
//
// Derived from `AndrewGaspar/threshold` @ `4eb9c5b022dad251869c64a4b90aef1ba4e1ebac`
// (`third_party/threshold-sbs/gpu.cpp`):
//   MIT License — Copyright (c) 2026 Andrew Gaspar (`third_party/threshold-sbs/LICENSE`).

#include <windows.h>
#include <d3d12.h>
#include <dxgi1_4.h>

#include <atomic>
#include <cstdint>
#include <mutex>

#include "controlsbs/runtime.hpp"

namespace controlsbs {
namespace {

// Standard COM vtable slot indices (`dxgi1_4.h` and `d3d12.h`), matching `threshold-sbs/gpu.cpp`:
//   IDXGIFactory::CreateSwapChain                = 10
//   IDXGIFactory2::CreateSwapChainForHwnd        = 15
//   IDXGISwapChain::Present                      = 8
//   ID3D12GraphicsCommandList::DrawInstanced     = 12
//   ID3D12GraphicsCommandList::DrawIndexedInstanced = 13
//   ID3D12GraphicsCommandList::RSSetViewports    = 21
//   ID3D12GraphicsCommandList::RSSetScissorRects = 22
constexpr std::size_t kSlotFactoryCreateSwapChain = 10;
constexpr std::size_t kSlotFactory2CreateSwapChainForHwnd = 15;
constexpr std::size_t kSlotSwapChainPresent = 8;
constexpr std::size_t kSlotCmdListDrawInstanced = 12;
constexpr std::size_t kSlotCmdListDrawIndexedInstanced = 13;
constexpr std::size_t kSlotCmdListRSSetViewports = 21;
constexpr std::size_t kSlotCmdListRSSetScissorRects = 22;

using PresentFn = HRESULT(STDMETHODCALLTYPE*)(IDXGISwapChain*, UINT, UINT);
using CreateSwapChainFn = HRESULT(STDMETHODCALLTYPE*)(IDXGIFactory*, IUnknown*,
                                                      DXGI_SWAP_CHAIN_DESC*, IDXGISwapChain**);
using CreateSwapChainForHwndFn = HRESULT(STDMETHODCALLTYPE*)(
    IDXGIFactory2*, IUnknown*, HWND, const DXGI_SWAP_CHAIN_DESC1*,
    const DXGI_SWAP_CHAIN_FULLSCREEN_DESC*, IDXGIOutput*, IDXGISwapChain1**);

using RSSetViewportsFn = void(STDMETHODCALLTYPE*)(ID3D12GraphicsCommandList*, UINT,
                                                  const D3D12_VIEWPORT*);
using RSSetScissorRectsFn = void(STDMETHODCALLTYPE*)(ID3D12GraphicsCommandList*, UINT,
                                                     const D3D12_RECT*);
using DrawInstancedFn = void(STDMETHODCALLTYPE*)(ID3D12GraphicsCommandList*, UINT, UINT, UINT,
                                                 UINT);
using DrawIndexedInstancedFn = void(STDMETHODCALLTYPE*)(ID3D12GraphicsCommandList*, UINT, UINT,
                                                        UINT, INT, UINT);

PresentFn g_orig_present = nullptr;
CreateSwapChainFn g_orig_create_swapchain = nullptr;
CreateSwapChainForHwndFn g_orig_create_swapchain_hwnd = nullptr;

RSSetViewportsFn g_orig_set_viewports = nullptr;
RSSetScissorRectsFn g_orig_set_scissors = nullptr;
DrawInstancedFn g_orig_draw_instanced = nullptr;
DrawIndexedInstancedFn g_orig_draw_indexed_instanced = nullptr;

std::mutex g_hook_mutex;
std::atomic<bool> g_present_hooked{false};
std::atomic<bool> g_cmdlist_hooked{false};
std::atomic<DWORD> g_dup_thread_id{0};
std::atomic<std::int32_t> g_dup_dx{0};

bool g_prev_f8_down = false;

thread_local D3D12_VIEWPORT t_last_viewport{};
thread_local D3D12_RECT t_last_scissor{};
thread_local bool t_have_viewport = false;
thread_local bool t_have_scissor = false;

template <typename FnPtr>
bool PatchVtableSlot(void* com_obj, std::size_t slot, FnPtr detour, FnPtr* out_orig) noexcept {
    if (com_obj == nullptr) {
        return false;
    }
    void** vtable = *reinterpret_cast<void***>(com_obj);
    if (vtable == nullptr || vtable[slot] == reinterpret_cast<void*>(detour)) {
        return false;
    }
    DWORD old_prot = 0;
    if (!VirtualProtect(&vtable[slot], sizeof(void*), PAGE_READWRITE, &old_prot)) {
        return false;
    }
    if (*out_orig == nullptr) {
        *out_orig = reinterpret_cast<FnPtr>(vtable[slot]);
    }
    vtable[slot] = reinterpret_cast<void*>(detour);
    DWORD unused = 0;
    VirtualProtect(&vtable[slot], sizeof(void*), old_prot, &unused);
    return true;
}

bool IsHudDuplicationArmedOnThread() noexcept {
    const std::int32_t dx = g_dup_dx.load(std::memory_order_relaxed);
    return dx > 0 && Telemetry().stereo_active.load(std::memory_order_relaxed) &&
           GetCurrentThreadId() == g_dup_thread_id.load(std::memory_order_relaxed);
}

D3D12_RECT CurrentThreadScissor() noexcept {
    if (t_have_scissor) {
        return t_last_scissor;
    }
    return D3D12_RECT{
        static_cast<LONG>(t_last_viewport.TopLeftX),
        static_cast<LONG>(t_last_viewport.TopLeftY),
        static_cast<LONG>(t_last_viewport.TopLeftX + t_last_viewport.Width),
        static_cast<LONG>(t_last_viewport.TopLeftY + t_last_viewport.Height),
    };
}

void STDMETHODCALLTYPE HookedRSSetViewports(ID3D12GraphicsCommandList* cl, UINT count,
                                            const D3D12_VIEWPORT* viewports) {
    if (count >= 1 && viewports != nullptr) {
        t_last_viewport = viewports[0];
        t_have_viewport = true;
        Telemetry().viewport_sets.fetch_add(1, std::memory_order_relaxed);

        const int eye_idx = Telemetry().active_eye.load(std::memory_order_relaxed);
        if (Telemetry().stereo_active.load(std::memory_order_relaxed) &&
            (eye_idx == 0 || eye_idx == 1)) {
            const ControlIniValues& cfg = ActiveConfig();
            const ViewportRect mapped = MapViewportToEyeHalf(
                ViewportRect{viewports[0].TopLeftX,
                             viewports[0].TopLeftY,
                             viewports[0].Width,
                             viewports[0].Height,
                             viewports[0].MinDepth,
                             viewports[0].MaxDepth},
                eye_idx == 0 ? Eye::Left : Eye::Right,
                cfg.eye_width,
                cfg.eye_width);
            D3D12_VIEWPORT adjusted = viewports[0];
            adjusted.TopLeftX = mapped.x;
            adjusted.TopLeftY = mapped.y;
            adjusted.Width = mapped.w;
            adjusted.Height = mapped.h;
            g_orig_set_viewports(cl, 1, &adjusted);
            return;
        }
    }
    g_orig_set_viewports(cl, count, viewports);
}

void STDMETHODCALLTYPE HookedRSSetScissorRects(ID3D12GraphicsCommandList* cl, UINT count,
                                               const D3D12_RECT* rects) {
    if (count >= 1 && rects != nullptr) {
        t_last_scissor = rects[0];
        t_have_scissor = true;
        Telemetry().scissor_sets.fetch_add(1, std::memory_order_relaxed);

        const int eye_idx = Telemetry().active_eye.load(std::memory_order_relaxed);
        if (Telemetry().stereo_active.load(std::memory_order_relaxed) &&
            (eye_idx == 0 || eye_idx == 1)) {
            const ControlIniValues& cfg = ActiveConfig();
            const ScissorBox mapped = MapScissorToEyeHalf(
                ScissorBox{rects[0].left, rects[0].top, rects[0].right, rects[0].bottom},
                eye_idx == 0 ? Eye::Left : Eye::Right,
                cfg.eye_width,
                cfg.eye_width);
            const D3D12_RECT adjusted{mapped.left, mapped.top, mapped.right, mapped.bottom};
            g_orig_set_scissors(cl, 1, &adjusted);
            return;
        }
    }
    g_orig_set_scissors(cl, count, rects);
}

template <typename DrawCall>
void ReplayHudDrawIntoRightHalf(ID3D12GraphicsCommandList* cl, DrawCall&& draw_call) {
    draw_call();
    if (!t_have_viewport || !IsHudDuplicationArmedOnThread()) {
        return;
    }

    const std::int32_t dx = g_dup_dx.load(std::memory_order_relaxed);
    const D3D12_RECT sc0 = CurrentThreadScissor();
    const ShiftedDraw dup = ShiftAndClipHudDraw(
        ViewportRect{t_last_viewport.TopLeftX,
                     t_last_viewport.TopLeftY,
                     t_last_viewport.Width,
                     t_last_viewport.Height,
                     t_last_viewport.MinDepth,
                     t_last_viewport.MaxDepth},
        ScissorBox{sc0.left, sc0.top, sc0.right, sc0.bottom},
        static_cast<float>(dx),
        dx,
        2 * dx);

    if (!dup.visible) {
        return;
    }

    D3D12_VIEWPORT vp_right = t_last_viewport;
    vp_right.TopLeftX = dup.viewport.x;
    const D3D12_RECT sc_right{dup.scissor.left, dup.scissor.top, dup.scissor.right,
                              dup.scissor.bottom};

    g_orig_set_viewports(cl, 1, &vp_right);
    g_orig_set_scissors(cl, 1, &sc_right);
    draw_call();
    g_orig_set_viewports(cl, 1, &t_last_viewport);
    g_orig_set_scissors(cl, 1, &sc0);

    Telemetry().hud_dup_draws.fetch_add(1, std::memory_order_relaxed);
}

void STDMETHODCALLTYPE HookedDrawInstanced(ID3D12GraphicsCommandList* cl, UINT vtx_count,
                                           UINT inst_count, UINT start_vtx, UINT start_inst) {
    ReplayHudDrawIntoRightHalf(
        cl, [&]() { g_orig_draw_instanced(cl, vtx_count, inst_count, start_vtx, start_inst); });
}

void STDMETHODCALLTYPE HookedDrawIndexedInstanced(ID3D12GraphicsCommandList* cl, UINT idx_count,
                                                  UINT inst_count, UINT start_idx, INT base_vtx,
                                                  UINT start_inst) {
    ReplayHudDrawIntoRightHalf(cl, [&]() {
        g_orig_draw_indexed_instanced(cl, idx_count, inst_count, start_idx, base_vtx, start_inst);
    });
}

void EnsureCommandListVtableHooked(IDXGISwapChain* swap_chain) {
    if (g_cmdlist_hooked.load(std::memory_order_acquire) || swap_chain == nullptr) {
        return;
    }
    ID3D12Device* dev = nullptr;
    if (FAILED(swap_chain->GetDevice(__uuidof(ID3D12Device), reinterpret_cast<void**>(&dev))) ||
        dev == nullptr) {
        return;
    }

    ID3D12CommandAllocator* alloc = nullptr;
    ID3D12GraphicsCommandList* cl = nullptr;
    if (SUCCEEDED(dev->CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT,
                                              __uuidof(ID3D12CommandAllocator),
                                              reinterpret_cast<void**>(&alloc))) &&
        alloc != nullptr &&
        SUCCEEDED(dev->CreateCommandList(0,
                                         D3D12_COMMAND_LIST_TYPE_DIRECT,
                                         alloc,
                                         nullptr,
                                         __uuidof(ID3D12GraphicsCommandList),
                                         reinterpret_cast<void**>(&cl))) &&
        cl != nullptr) {
        cl->Close();
        const bool ok_vp = PatchVtableSlot(
            cl, kSlotCmdListRSSetViewports, &HookedRSSetViewports, &g_orig_set_viewports);
        const bool ok_sc = PatchVtableSlot(
            cl, kSlotCmdListRSSetScissorRects, &HookedRSSetScissorRects, &g_orig_set_scissors);
        const bool ok_dr = PatchVtableSlot(
            cl, kSlotCmdListDrawInstanced, &HookedDrawInstanced, &g_orig_draw_instanced);
        const bool ok_di = PatchVtableSlot(cl,
                                           kSlotCmdListDrawIndexedInstanced,
                                           &HookedDrawIndexedInstanced,
                                           &g_orig_draw_indexed_instanced);
        if (ok_vp && ok_sc && ok_dr && ok_di) {
            g_cmdlist_hooked.store(true, std::memory_order_release);
            Log("d3d12: hooked ID3D12GraphicsCommandList vtable "
                "(DrawInstanced[12], DrawIndexedInstanced[13], RSSetViewports[21], "
                "RSSetScissorRects[22])");
        }
    }
    if (cl != nullptr) cl->Release();
    if (alloc != nullptr) alloc->Release();
    dev->Release();
}

void PollVkF8StereoToggle() noexcept {
    const bool down = (GetAsyncKeyState(VK_F8) & 0x8000) != 0;
    if (down && !g_prev_f8_down) {
        const bool prev = Telemetry().stereo_active.load(std::memory_order_relaxed);
        const bool next = !prev;
        Telemetry().stereo_active.store(next, std::memory_order_release);
        if (!next) {
            ArmHudDrawDuplication(0);
            RestoreMonoEyeState();
        }
        Log("hotkey: VK_F8 -> stereo=%s (sbs=%ux%u eye=%ux%u history_mask=%d)",
            next ? "on (3840x1080 Full-SBS)" : "off (flat passthrough)",
            ActiveConfig().sbs_width,
            ActiveConfig().sbs_height,
            ActiveConfig().eye_width,
            ActiveConfig().eye_height,
            ActiveConfig().history_mask);
    }
    g_prev_f8_down = down;
}

HRESULT STDMETHODCALLTYPE HookedPresent(IDXGISwapChain* swap_chain, UINT sync_interval,
                                        UINT flags) {
    PollVkF8StereoToggle();
    EnsureCommandListVtableHooked(swap_chain);
    OnWindowPresent(swap_chain);

    auto& tel = Telemetry();
    const ControlIniValues& cfg = ActiveConfig();
    const bool stereo = tel.stereo_active.load(std::memory_order_acquire);
    const std::uint64_t frame =
        tel.presented_frames.fetch_add(1, std::memory_order_relaxed) + 1ULL;

    if (stereo) {
        // Record per-eye temporal history transition & CoherentUIGT HUD draw arming cycle.
        EnterEyeState(Eye::Left);
        LeaveEyeState(Eye::Left);
        EnterEyeState(Eye::Right);
        LeaveEyeState(Eye::Right);
        tel.stereo_frames.fetch_add(1, std::memory_order_relaxed);
    } else {
        RestoreMonoEyeState();
    }

    if (frame == 1ULL || (frame % 300ULL) == 0ULL) {
        DXGI_SWAP_CHAIN_DESC desc{};
        const bool have_desc = SUCCEEDED(swap_chain->GetDesc(&desc));
        const ViewportRect l_vp = MakeEyeViewport(Eye::Left, cfg.eye_width, cfg.eye_height);
        const ViewportRect r_vp = MakeEyeViewport(Eye::Right, cfg.eye_width, cfg.eye_height);
        Log("telemetry: frame=%llu stereo=%d backbuffer=%ux%u fmt=%u L=[%.0f..%.0f) "
            "R=[%.0f..%.0f) hud_dup_draws=%llu eyestate_swaps=%llu dlss_swaps=%llu "
            "shared_dxr=%llu widens=%u mouse_remaps=%u",
            static_cast<unsigned long long>(frame),
            stereo ? 1 : 0,
            have_desc ? desc.BufferDesc.Width : 0U,
            have_desc ? desc.BufferDesc.Height : 0U,
            have_desc ? static_cast<unsigned>(desc.BufferDesc.Format) : 0U,
            l_vp.x,
            l_vp.x + l_vp.w,
            r_vp.x,
            r_vp.x + r_vp.w,
            static_cast<unsigned long long>(tel.hud_dup_draws.load(std::memory_order_relaxed)),
            static_cast<unsigned long long>(tel.eyestate_swaps.load(std::memory_order_relaxed)),
            static_cast<unsigned long long>(tel.dlss_eye_swaps.load(std::memory_order_relaxed)),
            static_cast<unsigned long long>(tel.shared_dxr_reuses.load(std::memory_order_relaxed)),
            static_cast<unsigned>(tel.window_widens.load(std::memory_order_relaxed)),
            static_cast<unsigned>(tel.mouse_remaps.load(std::memory_order_relaxed)));
    }

    const UINT effective_sync = (stereo && cfg.disable_vsync) ? 0U : sync_interval;
    return g_orig_present(swap_chain, effective_sync, flags);
}

void HookSwapChainPresent(IDXGISwapChain* swap_chain, const char* caller) {
    if (swap_chain == nullptr || g_present_hooked.load(std::memory_order_acquire)) {
        return;
    }
    std::lock_guard<std::mutex> lock(g_hook_mutex);
    if (g_present_hooked.load(std::memory_order_relaxed)) {
        return;
    }
    if (PatchVtableSlot(swap_chain, kSlotSwapChainPresent, &HookedPresent, &g_orig_present)) {
        g_present_hooked.store(true, std::memory_order_release);
        Log("dxgi: hooked IDXGISwapChain::Present[8] via %s", caller);
    }
}

HRESULT STDMETHODCALLTYPE HookedCreateSwapChain(IDXGIFactory* factory, IUnknown* device,
                                                DXGI_SWAP_CHAIN_DESC* desc,
                                                IDXGISwapChain** out_swap_chain) {
    const HRESULT hr = g_orig_create_swapchain(factory, device, desc, out_swap_chain);
    if (SUCCEEDED(hr) && out_swap_chain != nullptr && *out_swap_chain != nullptr) {
        HookSwapChainPresent(*out_swap_chain, "IDXGIFactory::CreateSwapChain");
    }
    return hr;
}

HRESULT STDMETHODCALLTYPE HookedCreateSwapChainForHwnd(
    IDXGIFactory2* factory, IUnknown* device, HWND hwnd, const DXGI_SWAP_CHAIN_DESC1* desc,
    const DXGI_SWAP_CHAIN_FULLSCREEN_DESC* fs_desc, IDXGIOutput* restrict_output,
    IDXGISwapChain1** out_swap_chain) {
    const HRESULT hr = g_orig_create_swapchain_hwnd(
        factory, device, hwnd, desc, fs_desc, restrict_output, out_swap_chain);
    if (SUCCEEDED(hr) && out_swap_chain != nullptr && *out_swap_chain != nullptr) {
        HookSwapChainPresent(*out_swap_chain, "IDXGIFactory2::CreateSwapChainForHwnd");
    }
    return hr;
}

}  // namespace

void ArmHudDrawDuplication(std::int32_t offset_px) noexcept {
    g_dup_thread_id.store(GetCurrentThreadId(), std::memory_order_relaxed);
    g_dup_dx.store(offset_px, std::memory_order_release);
    Telemetry().hud_dup_armed.store(offset_px > 0, std::memory_order_release);
}

bool InstallD3d12SbsHooks() {
    // GR #287 row H10: `d3d_rmdwin10_f.dll` imports `d3d12.dll` and `dxgi.dll`
    // (`CreateDXGIFactory1`).
    HMODULE dxgi_mod = GetModuleHandleW(L"dxgi.dll");
    if (dxgi_mod == nullptr) {
        dxgi_mod = LoadLibraryW(L"dxgi.dll");
    }
    if (dxgi_mod == nullptr) {
        Log("dxgi: dxgi.dll not loaded; swapchain hooks unavailable");
        return false;
    }

    using CreateDXGIFactory1Fn = HRESULT(WINAPI*)(REFIID, void**);
    const auto create_factory1 = reinterpret_cast<CreateDXGIFactory1Fn>(
        GetProcAddress(dxgi_mod, "CreateDXGIFactory1"));
    if (create_factory1 == nullptr) {
        Log("dxgi: CreateDXGIFactory1 missing from dxgi.dll");
        return false;
    }

    IDXGIFactory2* factory2 = nullptr;
    if (FAILED(create_factory1(__uuidof(IDXGIFactory2), reinterpret_cast<void**>(&factory2))) ||
        factory2 == nullptr) {
        Log("dxgi: CreateDXGIFactory1(IDXGIFactory2) failed");
        return false;
    }

    const bool ok_sc = PatchVtableSlot<CreateSwapChainFn>(
        factory2, kSlotFactoryCreateSwapChain, &HookedCreateSwapChain, &g_orig_create_swapchain);
    const bool ok_hwnd = PatchVtableSlot<CreateSwapChainForHwndFn>(
        factory2,
        kSlotFactory2CreateSwapChainForHwnd,
        &HookedCreateSwapChainForHwnd,
        &g_orig_create_swapchain_hwnd);
    factory2->Release();

    const HMODULE coherent_mod = GetModuleHandleW(kCoherentUiDllName);
    if (coherent_mod != nullptr) {
        ArmHudDrawDuplication(ActiveConfig().hud_dup_offset_px);
    }

    Log("dxgi: CreateDXGIFactory1 swapchain hooks armed (CreateSwapChain=%d "
        "CreateSwapChainForHwnd=%d CoherentUIGT_loaded=%d hud_dup=+%dpx)",
        ok_sc ? 1 : 0,
        ok_hwnd ? 1 : 0,
        coherent_mod != nullptr ? 1 : 0,
        static_cast<int>(ActiveConfig().hud_dup_offset_px));
    return ok_sc || ok_hwnd;
}

}  // namespace controlsbs
