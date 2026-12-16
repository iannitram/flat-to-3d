// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) DXGI swapchain `Present` hook, `3840x1080`
// `[0..1920)` / `[1920..3840)` Full-SBS viewport geometry (logging only), and `VK_F8`/`VK_F9`
// hotkey polling (#445, #446, SPEC M37, rulings 44, 64, 66, 71). With two views on, the game
// draws the side-by-side frame itself and `Present` passes it through unchanged.
//
// DX12 Full-SBS composition & viewport/window design derived from:
// - `AndrewGaspar/threshold` (`third_party/threshold-sbs/gpu.h`, `eyestate.h`, `window.h`,
//   MIT License, Copyright (c) 2026 Andrew Gaspar)

#include <windows.h>
#include <d3d12.h>
#include <dxgi1_4.h>

#include <atomic>
#include <cstdint>
#include <mutex>

#include "ds2sbs/runtime.hpp"

namespace ds2sbs {
namespace {

// Standard COM vtable slot indices (`dxgi1_4.h` / `d3d12.h`).
constexpr std::size_t kIdxgiFactoryCreateSwapChain = 10;
constexpr std::size_t kIdxgiFactory2CreateSwapChainForHwnd = 15;
constexpr std::size_t kIdxgiSwapChainPresent = 8;

using PresentFn = HRESULT(STDMETHODCALLTYPE*)(IDXGISwapChain*, UINT, UINT);
using CreateSwapChainFn = HRESULT(STDMETHODCALLTYPE*)(IDXGIFactory*, IUnknown*,
                                                      DXGI_SWAP_CHAIN_DESC*, IDXGISwapChain**);
using CreateSwapChainForHwndFn = HRESULT(STDMETHODCALLTYPE*)(
    IDXGIFactory2*, IUnknown*, HWND, const DXGI_SWAP_CHAIN_DESC1*,
    const DXGI_SWAP_CHAIN_FULLSCREEN_DESC*, IDXGIOutput*, IDXGISwapChain1**);

PresentFn g_orig_present = nullptr;
CreateSwapChainFn g_orig_create_swapchain = nullptr;
CreateSwapChainForHwndFn g_orig_create_swapchain_hwnd = nullptr;

std::mutex g_dxgi_mutex;
std::atomic<bool> g_present_hooked{false};
std::atomic<std::uint64_t> g_present_frames{0};

bool g_prev_f8_down = false;
bool g_prev_f9_down = false;

/// Computes the per-eye `D3D12_VIEWPORT` and `D3D12_RECT` scissor inside a `3840x1080` Full-SBS
/// backbuffer (`[0..1920)` left eye, `[1920..3840)` right eye, per `threshold-sbs/gpu.h`).
struct SbsEyeViewport {
    D3D12_VIEWPORT viewport{};
    D3D12_RECT scissor{};
};

[[nodiscard]] SbsEyeViewport MakeEyeViewport(stereo::Eye eye, const stereo::StereoParams& p) noexcept {
    const float x_offset = eye == stereo::Eye::Left ? 0.0f : static_cast<float>(p.eye_width);
    SbsEyeViewport out{};
    out.viewport.TopLeftX = x_offset;
    out.viewport.TopLeftY = 0.0f;
    out.viewport.Width = static_cast<float>(p.eye_width);
    out.viewport.Height = static_cast<float>(p.eye_height);
    out.viewport.MinDepth = 0.0f;
    out.viewport.MaxDepth = 1.0f;

    out.scissor.left = static_cast<LONG>(x_offset);
    out.scissor.top = 0;
    out.scissor.right = static_cast<LONG>(x_offset) + static_cast<LONG>(p.eye_width);
    out.scissor.bottom = static_cast<LONG>(p.eye_height);
    return out;
}

template <typename FnPtr>
bool SwapVtableSlot(void* com_obj, std::size_t slot, FnPtr replacement, FnPtr* out_original) {
    if (com_obj == nullptr) {
        return false;
    }
    void** vtable = *reinterpret_cast<void***>(com_obj);
    if (vtable == nullptr || vtable[slot] == reinterpret_cast<void*>(replacement)) {
        return false;
    }
    DWORD old_prot = 0;
    if (!VirtualProtect(&vtable[slot], sizeof(void*), PAGE_READWRITE, &old_prot)) {
        return false;
    }
    if (*out_original == nullptr) {
        *out_original = reinterpret_cast<FnPtr>(vtable[slot]);
    }
    vtable[slot] = reinterpret_cast<void*>(replacement);
    DWORD dummy = 0;
    VirtualProtect(&vtable[slot], sizeof(void*), old_prot, &dummy);
    return true;
}

HRESULT STDMETHODCALLTYPE HookedPresent(IDXGISwapChain* swap_chain, UINT sync_interval,
                                        UINT flags) {
    PollStereoHotkeys();

    auto& rig = GlobalRig();
    const stereo::StereoParams& params = rig.Params();
    rig.AdvanceFrame();

    const std::uint64_t n = g_present_frames.fetch_add(1, std::memory_order_relaxed) + 1;
    if (n == 1) {
        DXGI_SWAP_CHAIN_DESC desc{};
        if (SUCCEEDED(swap_chain->GetDesc(&desc))) {
            const SbsEyeViewport left_vp = MakeEyeViewport(stereo::Eye::Left, params);
            const SbsEyeViewport right_vp = MakeEyeViewport(stereo::Eye::Right, params);
            Log("dxgi: first Present backbuffer=%ux%u fmt=%u mode=%s "
                "L=[%.0f..%.0f) R=[%.0f..%.0f)",
                desc.BufferDesc.Width,
                desc.BufferDesc.Height,
                static_cast<unsigned>(desc.BufferDesc.Format),
                stereo::DebugViewModeName(rig.Mode()),
                left_vp.viewport.TopLeftX,
                left_vp.viewport.TopLeftX + left_vp.viewport.Width,
                right_vp.viewport.TopLeftX,
                right_vp.viewport.TopLeftX + right_vp.viewport.Width);
        }
    }

    // Two real views (#446): the game itself draws both eyes side by side in its own frame, so
    // that frame is presented unchanged. Nothing here re-splits, copies or alternates it.
    static std::atomic<bool> said_two_views{false};
    if (TwoViewsActive() && !said_two_views.exchange(true, std::memory_order_relaxed)) {
        Log("dxgi: two views active; presenting the game's side-by-side frame unchanged");
    }

    // Honor `vsync=0` in `flat3d-decima.ini` when stereo is active so swapchain submission never
    // locks dual-view rendering to a half-rate 30 Hz interval.
    const UINT effective_sync =
        (rig.Mode() != stereo::DebugViewMode::FlatCenter && params.disable_vsync) ? 0U
                                                                                  : sync_interval;
    return g_orig_present(swap_chain, effective_sync, flags);
}

void HookSwapChainInstance(IDXGISwapChain* swap_chain, const char* source_label) {
    if (swap_chain == nullptr || g_present_hooked.load(std::memory_order_acquire)) {
        return;
    }
    std::lock_guard<std::mutex> lock(g_dxgi_mutex);
    if (g_present_hooked.load(std::memory_order_relaxed)) {
        return;
    }
    if (SwapVtableSlot(swap_chain, kIdxgiSwapChainPresent, &HookedPresent, &g_orig_present)) {
        g_present_hooked.store(true, std::memory_order_release);
        Log("dxgi: hooked IDXGISwapChain::Present (%s)", source_label);
    }
}

HRESULT STDMETHODCALLTYPE HookedCreateSwapChain(IDXGIFactory* factory, IUnknown* device,
                                                DXGI_SWAP_CHAIN_DESC* desc,
                                                IDXGISwapChain** out_swap_chain) {
    const HRESULT hr = g_orig_create_swapchain(factory, device, desc, out_swap_chain);
    if (SUCCEEDED(hr) && out_swap_chain != nullptr && *out_swap_chain != nullptr) {
        HookSwapChainInstance(*out_swap_chain, "IDXGIFactory::CreateSwapChain");
    }
    return hr;
}

HRESULT STDMETHODCALLTYPE HookedCreateSwapChainForHwnd(
    IDXGIFactory2* factory, IUnknown* device, HWND hwnd, const DXGI_SWAP_CHAIN_DESC1* desc,
    const DXGI_SWAP_CHAIN_FULLSCREEN_DESC* fullscreen_desc, IDXGIOutput* restrict_output,
    IDXGISwapChain1** out_swap_chain) {
    const HRESULT hr = g_orig_create_swapchain_hwnd(factory, device, hwnd, desc, fullscreen_desc,
                                                    restrict_output, out_swap_chain);
    if (SUCCEEDED(hr) && out_swap_chain != nullptr && *out_swap_chain != nullptr) {
        HookSwapChainInstance(*out_swap_chain, "IDXGIFactory2::CreateSwapChainForHwnd");
    }
    return hr;
}

}  // namespace

void PollStereoHotkeys() {
    const bool f8_down = (GetAsyncKeyState(VK_F8) & 0x8000) != 0;
    if (f8_down && !g_prev_f8_down) {
        const stereo::DebugViewMode next = GlobalRig().CycleF8DebugShift();
        Log("hotkey: VK_F8 -> camera mode = %s (ipd_mm=%.2f, convergence_m=%.2f)",
            stereo::DebugViewModeName(next),
            GlobalRig().Params().ipd_mm,
            GlobalRig().Params().convergence_m);
    }
    g_prev_f8_down = f8_down;

    const bool f9_down = (GetAsyncKeyState(VK_F9) & 0x8000) != 0;
    if (f9_down && !g_prev_f9_down) {
        const stereo::DebugViewMode next = GlobalRig().ToggleF9StereoSbs();
        Log("hotkey: VK_F9 -> camera mode = %s (submission=dual)",
            stereo::DebugViewModeName(next));
    }
    g_prev_f9_down = f9_down;
}

bool InstallDxgiSbsHooks() {
    HMODULE dxgi_mod = GetModuleHandleW(L"dxgi.dll");
    if (dxgi_mod == nullptr) {
        dxgi_mod = LoadLibraryW(L"dxgi.dll");
    }
    if (dxgi_mod == nullptr) {
        Log("dxgi: dxgi.dll unavailable; swapchain hook deferred");
        return false;
    }

    using CreateDXGIFactory1Fn = HRESULT(WINAPI*)(REFIID, void**);
    const auto create_factory1 = reinterpret_cast<CreateDXGIFactory1Fn>(
        GetProcAddress(dxgi_mod, "CreateDXGIFactory1"));
    if (create_factory1 == nullptr) {
        Log("dxgi: CreateDXGIFactory1 export not found in dxgi.dll");
        return false;
    }

    IDXGIFactory2* factory2 = nullptr;
    if (FAILED(create_factory1(__uuidof(IDXGIFactory2), reinterpret_cast<void**>(&factory2))) ||
        factory2 == nullptr) {
        Log("dxgi: CreateDXGIFactory1(IDXGIFactory2) failed");
        return false;
    }

    const bool ok1 = SwapVtableSlot<CreateSwapChainFn>(
        factory2, kIdxgiFactoryCreateSwapChain, &HookedCreateSwapChain, &g_orig_create_swapchain);
    const bool ok2 = SwapVtableSlot<CreateSwapChainForHwndFn>(
        factory2, kIdxgiFactory2CreateSwapChainForHwnd, &HookedCreateSwapChainForHwnd,
        &g_orig_create_swapchain_hwnd);
    factory2->Release();

    Log("dxgi: factory swapchain creation hooks installed (CreateSwapChain=%d CreateSwapChainForHwnd=%d)",
        ok1 ? 1 : 0, ok2 ? 1 : 0);
    return ok1 || ok2;
}

}  // namespace ds2sbs
