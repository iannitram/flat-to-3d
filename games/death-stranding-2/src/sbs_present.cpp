// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) DXGI swapchain `Present` / `ResizeBuffers` hook,
// D3D12 `3840x1080` `[0..1920)` / `[1920..3840)` Full-SBS AER compositor, and `VK_F8`/`VK_F9`
// hotkey polling (#445, #446, SPEC M37, rulings 44, 64, 66, 71).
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
constexpr std::size_t kIdxgiSwapChainResizeBuffers = 13;

using PresentFn = HRESULT(STDMETHODCALLTYPE*)(IDXGISwapChain*, UINT, UINT);
using ResizeBuffersFn = HRESULT(STDMETHODCALLTYPE*)(IDXGISwapChain*, UINT, UINT, UINT,
                                                    DXGI_FORMAT, UINT);
using CreateSwapChainFn = HRESULT(STDMETHODCALLTYPE*)(IDXGIFactory*, IUnknown*,
                                                      DXGI_SWAP_CHAIN_DESC*, IDXGISwapChain**);
using CreateSwapChainForHwndFn = HRESULT(STDMETHODCALLTYPE*)(
    IDXGIFactory2*, IUnknown*, HWND, const DXGI_SWAP_CHAIN_DESC1*,
    const DXGI_SWAP_CHAIN_FULLSCREEN_DESC*, IDXGIOutput*, IDXGISwapChain1**);

PresentFn g_orig_present = nullptr;
ResizeBuffersFn g_orig_resize_buffers = nullptr;
CreateSwapChainFn g_orig_create_swapchain = nullptr;
CreateSwapChainForHwndFn g_orig_create_swapchain_hwnd = nullptr;

std::mutex g_dxgi_mutex;
std::atomic<bool> g_present_hooked{false};
std::atomic<std::uint64_t> g_present_frames{0};
std::atomic<std::uint8_t> g_active_eye{0};
std::uint64_t g_fps_window_start_ms = 0;
std::uint64_t g_fps_window_frames = 0;

ID3D12CommandQueue* g_command_queue = nullptr;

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

class D3d12SbsCompositor {
public:
    void Reset() {
        std::lock_guard<std::mutex> lock(mutex_);
        ResetLocked();
    }

    bool CompositeFrame(IDXGISwapChain* swap_chain, stereo::Eye rendered_eye) {
        if (swap_chain == nullptr) {
            return false;
        }
        std::lock_guard<std::mutex> lock(mutex_);

        ID3D12CommandQueue* queue = g_command_queue;
        if (queue == nullptr) {
            return false;
        }

        DXGI_SWAP_CHAIN_DESC desc{};
        if (FAILED(swap_chain->GetDesc(&desc))) {
            return false;
        }
        const UINT bb_w = desc.BufferDesc.Width;
        const UINT bb_h = desc.BufferDesc.Height;
        const DXGI_FORMAT fmt = desc.BufferDesc.Format;
        if (bb_w < 2U || bb_h < 2U || bb_w < bb_h * 2U) {
            return false;
        }

        if (!EnsureInitializedLocked(queue, bb_w, bb_h, fmt)) {
            return false;
        }

        IDXGISwapChain3* sc3 = nullptr;
        if (FAILED(swap_chain->QueryInterface(__uuidof(IDXGISwapChain3),
                                              reinterpret_cast<void**>(&sc3))) ||
            sc3 == nullptr) {
            return false;
        }
        const UINT bb_idx = sc3->GetCurrentBackBufferIndex();
        ID3D12Resource* bb = nullptr;
        const HRESULT buf_hr =
            sc3->GetBuffer(bb_idx, __uuidof(ID3D12Resource), reinterpret_cast<void**>(&bb));
        sc3->Release();
        if (FAILED(buf_hr) || bb == nullptr) {
            return false;
        }

        WaitForFenceLocked();

        if (FAILED(cmd_alloc_->Reset())) {
            bb->Release();
            return false;
        }
        if (FAILED(cmd_list_->Reset(cmd_alloc_, nullptr))) {
            bb->Release();
            return false;
        }

        const std::size_t eye_idx = rendered_eye == stereo::Eye::Left ? 0U : 1U;
        ID3D12Resource* eye_dst = eye_tex_[eye_idx];

        D3D12_RESOURCE_BARRIER pre_copy[2]{};
        pre_copy[0].Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
        pre_copy[0].Transition.pResource = bb;
        pre_copy[0].Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
        pre_copy[0].Transition.StateBefore = D3D12_RESOURCE_STATE_PRESENT;
        pre_copy[0].Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_SOURCE;

        pre_copy[1].Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
        pre_copy[1].Transition.pResource = eye_dst;
        pre_copy[1].Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
        pre_copy[1].Transition.StateBefore = D3D12_RESOURCE_STATE_COPY_SOURCE;
        pre_copy[1].Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_DEST;
        cmd_list_->ResourceBarrier(2, pre_copy);

        const UINT src_x = (bb_w - eye_w_) / 2U;
        D3D12_BOX src_box{};
        src_box.left = src_x;
        src_box.top = 0;
        src_box.front = 0;
        src_box.right = src_x + eye_w_;
        src_box.bottom = eye_h_;
        src_box.back = 1;

        D3D12_TEXTURE_COPY_LOCATION dst_loc{};
        dst_loc.pResource = eye_dst;
        dst_loc.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
        dst_loc.SubresourceIndex = 0;

        D3D12_TEXTURE_COPY_LOCATION src_loc{};
        src_loc.pResource = bb;
        src_loc.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
        src_loc.SubresourceIndex = 0;

        cmd_list_->CopyTextureRegion(&dst_loc, 0, 0, 0, &src_loc, &src_box);

        D3D12_RESOURCE_BARRIER mid_copy[2]{};
        mid_copy[0].Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
        mid_copy[0].Transition.pResource = eye_dst;
        mid_copy[0].Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
        mid_copy[0].Transition.StateBefore = D3D12_RESOURCE_STATE_COPY_DEST;
        mid_copy[0].Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_SOURCE;

        mid_copy[1].Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
        mid_copy[1].Transition.pResource = bb;
        mid_copy[1].Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
        mid_copy[1].Transition.StateBefore = D3D12_RESOURCE_STATE_COPY_SOURCE;
        mid_copy[1].Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_DEST;
        cmd_list_->ResourceBarrier(2, mid_copy);

        eye_valid_[eye_idx] = true;
        ID3D12Resource* left_src = eye_valid_[0] ? eye_tex_[0] : eye_dst;
        ID3D12Resource* right_src = eye_valid_[1] ? eye_tex_[1] : eye_dst;

        D3D12_BOX eye_box{};
        eye_box.left = 0;
        eye_box.top = 0;
        eye_box.front = 0;
        eye_box.right = eye_w_;
        eye_box.bottom = eye_h_;
        eye_box.back = 1;

        D3D12_TEXTURE_COPY_LOCATION bb_dst{};
        bb_dst.pResource = bb;
        bb_dst.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
        bb_dst.SubresourceIndex = 0;

        D3D12_TEXTURE_COPY_LOCATION left_loc{};
        left_loc.pResource = left_src;
        left_loc.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
        left_loc.SubresourceIndex = 0;
        cmd_list_->CopyTextureRegion(&bb_dst, 0, 0, 0, &left_loc, &eye_box);

        D3D12_TEXTURE_COPY_LOCATION right_loc{};
        right_loc.pResource = right_src;
        right_loc.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
        right_loc.SubresourceIndex = 0;
        cmd_list_->CopyTextureRegion(&bb_dst, eye_w_, 0, 0, &right_loc, &eye_box);

        D3D12_RESOURCE_BARRIER post_copy{};
        post_copy.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
        post_copy.Transition.pResource = bb;
        post_copy.Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
        post_copy.Transition.StateBefore = D3D12_RESOURCE_STATE_COPY_DEST;
        post_copy.Transition.StateAfter = D3D12_RESOURCE_STATE_PRESENT;
        cmd_list_->ResourceBarrier(1, &post_copy);

        if (FAILED(cmd_list_->Close())) {
            bb->Release();
            return false;
        }

        ID3D12CommandList* lists[1] = {cmd_list_};
        queue->ExecuteCommandLists(1, lists);
        ++fence_val_;
        if (SUCCEEDED(queue->Signal(fence_, fence_val_))) {
            WaitForFenceLocked();
        }
        bb->Release();

        if (!logged_active_) {
            logged_active_ = true;
            Log("dxgi: D3D12 Full-SBS compositor active (%ux%u -> L=[0..%u) R=[%u..%u), fmt=%u)",
                bb_w, bb_h, eye_w_, eye_w_, eye_w_ * 2U, static_cast<unsigned>(fmt));
        }
        return true;
    }

private:
    bool EnsureInitializedLocked(ID3D12CommandQueue* queue, UINT bb_w, UINT bb_h,
                                 DXGI_FORMAT fmt) {
        const UINT desired_eye_w = bb_w / 2U;
        if (initialized_ && eye_w_ == desired_eye_w && eye_h_ == bb_h && format_ == fmt) {
            return true;
        }
        ResetLocked();

        ID3D12Device* dev = nullptr;
        if (FAILED(queue->GetDevice(__uuidof(ID3D12Device), reinterpret_cast<void**>(&dev))) ||
            dev == nullptr) {
            Log("dxgi: failed to query ID3D12Device from command queue");
            return false;
        }

        D3D12_HEAP_PROPERTIES heap_props{};
        heap_props.Type = D3D12_HEAP_TYPE_DEFAULT;

        D3D12_RESOURCE_DESC tex_desc{};
        tex_desc.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D;
        tex_desc.Width = desired_eye_w;
        tex_desc.Height = bb_h;
        tex_desc.DepthOrArraySize = 1;
        tex_desc.MipLevels = 1;
        tex_desc.Format = fmt;
        tex_desc.SampleDesc.Count = 1;
        tex_desc.Layout = D3D12_TEXTURE_LAYOUT_UNKNOWN;

        for (int i = 0; i < 2; ++i) {
            if (FAILED(dev->CreateCommittedResource(&heap_props, D3D12_HEAP_FLAG_NONE, &tex_desc,
                                                    D3D12_RESOURCE_STATE_COPY_SOURCE, nullptr,
                                                    __uuidof(ID3D12Resource),
                                                    reinterpret_cast<void**>(&eye_tex_[i]))) ||
                eye_tex_[i] == nullptr) {
                Log("dxgi: CreateCommittedResource failed for eye_tex[%d] (%ux%u fmt=%u)",
                    i, desired_eye_w, bb_h, static_cast<unsigned>(fmt));
                dev->Release();
                ResetLocked();
                return false;
            }
        }

        if (FAILED(dev->CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT,
                                               __uuidof(ID3D12CommandAllocator),
                                               reinterpret_cast<void**>(&cmd_alloc_))) ||
            cmd_alloc_ == nullptr) {
            dev->Release();
            ResetLocked();
            return false;
        }

        if (FAILED(dev->CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, cmd_alloc_, nullptr,
                                          __uuidof(ID3D12GraphicsCommandList),
                                          reinterpret_cast<void**>(&cmd_list_))) ||
            cmd_list_ == nullptr) {
            dev->Release();
            ResetLocked();
            return false;
        }
        cmd_list_->Close();

        if (FAILED(dev->CreateFence(0, D3D12_FENCE_FLAG_NONE, __uuidof(ID3D12Fence),
                                    reinterpret_cast<void**>(&fence_))) ||
            fence_ == nullptr) {
            dev->Release();
            ResetLocked();
            return false;
        }
        fence_event_ = CreateEventW(nullptr, FALSE, FALSE, nullptr);
        dev->Release();

        eye_w_ = desired_eye_w;
        eye_h_ = bb_h;
        format_ = fmt;
        eye_valid_[0] = false;
        eye_valid_[1] = false;
        fence_val_ = 0;
        initialized_ = true;
        return true;
    }

    void WaitForFenceLocked() {
        if (fence_ != nullptr && fence_val_ > 0 && fence_->GetCompletedValue() < fence_val_) {
            if (fence_event_ != nullptr) {
                fence_->SetEventOnCompletion(fence_val_, fence_event_);
                WaitForSingleObject(fence_event_, INFINITE);
            }
        }
    }

    void ResetLocked() {
        WaitForFenceLocked();
        for (int i = 0; i < 2; ++i) {
            if (eye_tex_[i] != nullptr) {
                eye_tex_[i]->Release();
                eye_tex_[i] = nullptr;
            }
            eye_valid_[i] = false;
        }
        if (cmd_list_ != nullptr) {
            cmd_list_->Release();
            cmd_list_ = nullptr;
        }
        if (cmd_alloc_ != nullptr) {
            cmd_alloc_->Release();
            cmd_alloc_ = nullptr;
        }
        if (fence_ != nullptr) {
            fence_->Release();
            fence_ = nullptr;
        }
        if (fence_event_ != nullptr) {
            CloseHandle(fence_event_);
            fence_event_ = nullptr;
        }
        eye_w_ = 0;
        eye_h_ = 0;
        format_ = DXGI_FORMAT_UNKNOWN;
        fence_val_ = 0;
        initialized_ = false;
    }

    std::mutex mutex_;
    ID3D12Resource* eye_tex_[2] = {nullptr, nullptr};
    bool eye_valid_[2] = {false, false};
    ID3D12CommandAllocator* cmd_alloc_ = nullptr;
    ID3D12GraphicsCommandList* cmd_list_ = nullptr;
    ID3D12Fence* fence_ = nullptr;
    HANDLE fence_event_ = nullptr;
    std::uint64_t fence_val_ = 0;
    UINT eye_w_ = 0;
    UINT eye_h_ = 0;
    DXGI_FORMAT format_ = DXGI_FORMAT_UNKNOWN;
    bool initialized_ = false;
    bool logged_active_ = false;
};

D3d12SbsCompositor g_compositor;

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
    const stereo::Eye rendered_eye = ActiveRenderEye();
    rig.BeginFrame();

    const std::uint64_t n = g_present_frames.fetch_add(1, std::memory_order_relaxed) + 1;
    if (n == 1) {
        DXGI_SWAP_CHAIN_DESC desc{};
        if (SUCCEEDED(swap_chain->GetDesc(&desc))) {
            const SbsEyeViewport left_vp = MakeEyeViewport(stereo::Eye::Left, params);
            const SbsEyeViewport right_vp = MakeEyeViewport(stereo::Eye::Right, params);
            Log("dxgi: first Present backbuffer=%ux%u fmt=%u mode=%s aer_eye=%s "
                "L=[%.0f..%.0f) R=[%.0f..%.0f)",
                desc.BufferDesc.Width,
                desc.BufferDesc.Height,
                static_cast<unsigned>(desc.BufferDesc.Format),
                stereo::DebugViewModeName(rig.Mode()),
                rendered_eye == stereo::Eye::Left ? "L" : "R",
                left_vp.viewport.TopLeftX,
                left_vp.viewport.TopLeftX + left_vp.viewport.Width,
                right_vp.viewport.TopLeftX,
                right_vp.viewport.TopLeftX + right_vp.viewport.Width);
        }
    }

    if (rig.Mode() == stereo::DebugViewMode::StereoSbs) {
        // Decima's CPU camera update runs 1 frame ahead of GPU Present, so the backbuffer arriving
        // here was rendered with the previous frame's eye; capture it under `presented_eye`, then
        // flip `ActiveRenderEye` to `presented_eye` for the next CPU frame.
        const stereo::Eye presented_eye =
            rendered_eye == stereo::Eye::Left ? stereo::Eye::Right : stereo::Eye::Left;
        g_compositor.CompositeFrame(swap_chain, presented_eye);
        SetActiveRenderEye(presented_eye);
    }

    const std::uint64_t now_ms = GetTickCount64();
    if (g_fps_window_start_ms == 0) {
        g_fps_window_start_ms = now_ms;
    }
    ++g_fps_window_frames;
    const std::uint64_t dt_ms = now_ms - g_fps_window_start_ms;
    if (dt_ms >= 2000ULL) {
        const double total_fps =
            (static_cast<double>(g_fps_window_frames) * 1000.0) / static_cast<double>(dt_ms);
        const double per_eye_fps =
            (rig.Mode() == stereo::DebugViewMode::StereoSbs) ? (total_fps * 0.5) : total_fps;
        Log("fps: total=%.1f per_eye=%.1f mode=%s frames=%llu dt_ms=%llu",
            total_fps,
            per_eye_fps,
            stereo::DebugViewModeName(rig.Mode()),
            static_cast<unsigned long long>(g_fps_window_frames),
            static_cast<unsigned long long>(dt_ms));
        g_fps_window_start_ms = now_ms;
        g_fps_window_frames = 0;
    }

    // Honor `vsync=0` in `flat3d-decima.ini` when stereo is active so swapchain submission never
    // locks dual-view or 60-fps AER rendering to a half-rate 30 Hz interval.
    const UINT effective_sync =
        (rig.Mode() != stereo::DebugViewMode::FlatCenter && params.disable_vsync) ? 0U
                                                                                  : sync_interval;
    return g_orig_present(swap_chain, effective_sync, flags);
}

HRESULT STDMETHODCALLTYPE HookedResizeBuffers(IDXGISwapChain* swap_chain, UINT buffer_count,
                                              UINT width, UINT height, DXGI_FORMAT new_format,
                                              UINT swap_chain_flags) {
    g_compositor.Reset();
    return g_orig_resize_buffers(swap_chain, buffer_count, width, height, new_format,
                                 swap_chain_flags);
}

void CaptureCommandQueue(IUnknown* device_or_queue) {
    if (device_or_queue == nullptr) {
        return;
    }
    ID3D12CommandQueue* queue = nullptr;
    if (SUCCEEDED(device_or_queue->QueryInterface(__uuidof(ID3D12CommandQueue),
                                                  reinterpret_cast<void**>(&queue))) &&
        queue != nullptr) {
        std::lock_guard<std::mutex> lock(g_dxgi_mutex);
        if (g_command_queue != nullptr && g_command_queue != queue) {
            g_command_queue->Release();
        }
        g_command_queue = queue;
        Log("dxgi: captured ID3D12CommandQueue=%p", static_cast<void*>(queue));
    }
}

void HookSwapChainInstance(IDXGISwapChain* swap_chain, const char* source_label) {
    if (swap_chain == nullptr || g_present_hooked.load(std::memory_order_acquire)) {
        return;
    }
    std::lock_guard<std::mutex> lock(g_dxgi_mutex);
    if (g_present_hooked.load(std::memory_order_relaxed)) {
        return;
    }
    const bool p_ok =
        SwapVtableSlot(swap_chain, kIdxgiSwapChainPresent, &HookedPresent, &g_orig_present);
    const bool r_ok = SwapVtableSlot(swap_chain, kIdxgiSwapChainResizeBuffers,
                                     &HookedResizeBuffers, &g_orig_resize_buffers);
    if (p_ok) {
        g_present_hooked.store(true, std::memory_order_release);
        Log("dxgi: hooked IDXGISwapChain::Present (%s, ResizeBuffers=%d)", source_label,
            r_ok ? 1 : 0);
    }
}

HRESULT STDMETHODCALLTYPE HookedCreateSwapChain(IDXGIFactory* factory, IUnknown* device,
                                                DXGI_SWAP_CHAIN_DESC* desc,
                                                IDXGISwapChain** out_swap_chain) {
    CaptureCommandQueue(device);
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
    CaptureCommandQueue(device);
    const HRESULT hr = g_orig_create_swapchain_hwnd(factory, device, hwnd, desc, fullscreen_desc,
                                                    restrict_output, out_swap_chain);
    if (SUCCEEDED(hr) && out_swap_chain != nullptr && *out_swap_chain != nullptr) {
        HookSwapChainInstance(*out_swap_chain, "IDXGIFactory2::CreateSwapChainForHwnd");
    }
    return hr;
}

}  // namespace

stereo::Eye ActiveRenderEye() noexcept {
    return g_active_eye.load(std::memory_order_acquire) == 0 ? stereo::Eye::Left
                                                             : stereo::Eye::Right;
}

void SetActiveRenderEye(stereo::Eye eye) noexcept {
    g_active_eye.store(eye == stereo::Eye::Left ? 0U : 1U, std::memory_order_release);
}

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
        Log("hotkey: VK_F9 -> camera mode = %s (submission=%s)",
            stereo::DebugViewModeName(next),
            GlobalRig().Params().submission == stereo::SubmissionMode::Aer ? "aer" : "dual");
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
