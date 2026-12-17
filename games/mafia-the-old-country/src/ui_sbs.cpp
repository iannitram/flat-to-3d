// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Mafia: The Old Country (`steam:1941540`) D3D12 backbuffer UI dual-viewport pass (#500).
//
// Hooks IDXGIFactory2::CreateSwapChainForHwnd, IDXGISwapChain::Present/ResizeBuffers,
// ID3D12Device::CreateRenderTargetView, and ID3D12GraphicsCommandList::{Reset, OMSetRenderTargets,
// RSSetViewports, RSSetScissorRects, DrawInstanced, DrawIndexedInstanced} via COM vtable swaps
// (data writes only, zero exe .arch patches).
//
// When stereo is active on a 3840x1080 swapchain, full-width draws targeting a swapchain backbuffer
// RTV are replayed into the left [0..W/2) and right [W/2..W) halves so the 2D HUD/menu UI appears
// at screen depth in both eyes.

#include "ui_sbs.hpp"

#include <d3d12.h>
#include <dxgi1_4.h>
#include <windows.h>

#include <atomic>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <unordered_map>
#include <vector>

namespace mafia {
namespace {

constexpr std::size_t kIdxgiFactory2CreateSwapChainForHwnd = 15;
constexpr std::size_t kIdxgiSwapChainPresent = 8;
constexpr std::size_t kIdxgiSwapChainResizeBuffers = 13;
constexpr std::size_t kId3d12DeviceCreateRenderTargetView = 20;
constexpr std::size_t kId3d12CmdListReset = 10;
constexpr std::size_t kId3d12CmdListDrawInstanced = 12;
constexpr std::size_t kId3d12CmdListDrawIndexedInstanced = 13;
constexpr std::size_t kId3d12CmdListRSSetViewports = 21;
constexpr std::size_t kId3d12CmdListRSSetScissorRects = 22;
constexpr std::size_t kId3d12CmdListOMSetRenderTargets = 46;

LogFn g_log = nullptr;
std::atomic<bool> g_enabled{true};
std::atomic<bool> g_stereo_active{false};

std::atomic<UINT> g_width{0};
std::atomic<UINT> g_height{0};
std::atomic<std::uint64_t> g_frames{0};
std::atomic<std::uint64_t> g_ui_draws{0};
std::atomic<bool> g_logged_summary{false};
std::atomic<bool> g_logged_diag{false};
std::atomic<std::uint64_t> g_stereo_frames{0};
std::atomic<std::uint64_t> g_rtv_total{0};
std::atomic<std::uint64_t> g_bb_rtv_created{0};
std::atomic<std::uint64_t> g_om_calls{0};
std::atomic<std::uint64_t> g_om_bb_hits{0};
std::atomic<std::uint64_t> g_vp_calls{0};
std::atomic<std::uint64_t> g_vp_full_hits{0};
std::atomic<std::uint64_t> g_draw_calls{0};
std::atomic<std::uint64_t> g_draw_idx_calls{0};
std::atomic<std::uint64_t> g_draw_full_vp_hits{0};
std::atomic<std::uint64_t> g_vp_samples{0};

SRWLOCK g_bb_lock = SRWLOCK_INIT;
std::vector<ID3D12Resource*> g_backbuffers;
std::vector<std::size_t> g_backbuffer_rtvs;

struct CmdState {
    bool is_backbuffer_rtv = false;
    bool is_full_vp = false;
    bool has_scissor = false;
    D3D12_VIEWPORT vp{};
    D3D12_RECT scissor{};
};

SRWLOCK g_cmd_lock = SRWLOCK_INIT;
std::unordered_map<ID3D12GraphicsCommandList*, CmdState> g_cmd_states;

using CreateSwapChainForHwndFn = HRESULT(STDMETHODCALLTYPE*)(
    IDXGIFactory2*, IUnknown*, HWND, const DXGI_SWAP_CHAIN_DESC1*,
    const DXGI_SWAP_CHAIN_FULLSCREEN_DESC*, IDXGIOutput*, IDXGISwapChain1**);
using PresentFn = HRESULT(STDMETHODCALLTYPE*)(IDXGISwapChain*, UINT, UINT);
using ResizeBuffersFn = HRESULT(STDMETHODCALLTYPE*)(IDXGISwapChain*, UINT, UINT, UINT, DXGI_FORMAT, UINT);
using CreateRtvFn = void(STDMETHODCALLTYPE*)(ID3D12Device*, ID3D12Resource*, const D3D12_RENDER_TARGET_VIEW_DESC*, D3D12_CPU_DESCRIPTOR_HANDLE);
using CmdResetFn = HRESULT(STDMETHODCALLTYPE*)(ID3D12GraphicsCommandList*, ID3D12CommandAllocator*, ID3D12PipelineState*);
using CmdDrawInstancedFn = void(STDMETHODCALLTYPE*)(ID3D12GraphicsCommandList*, UINT, UINT, UINT, UINT);
using CmdDrawIndexedInstancedFn = void(STDMETHODCALLTYPE*)(ID3D12GraphicsCommandList*, UINT, UINT, UINT, INT, UINT);
using CmdSetViewportsFn = void(STDMETHODCALLTYPE*)(ID3D12GraphicsCommandList*, UINT, const D3D12_VIEWPORT*);
using CmdSetScissorRectsFn = void(STDMETHODCALLTYPE*)(ID3D12GraphicsCommandList*, UINT, const D3D12_RECT*);
using CmdOMSetRenderTargetsFn = void(STDMETHODCALLTYPE*)(ID3D12GraphicsCommandList*, UINT, const D3D12_CPU_DESCRIPTOR_HANDLE*, BOOL, const D3D12_CPU_DESCRIPTOR_HANDLE*);

CreateSwapChainForHwndFn g_orig_create_sc = nullptr;
PresentFn g_orig_present = nullptr;
ResizeBuffersFn g_orig_resize = nullptr;
CreateRtvFn g_orig_create_rtv = nullptr;
CmdResetFn g_orig_reset = nullptr;
CmdDrawInstancedFn g_orig_draw = nullptr;
CmdDrawIndexedInstancedFn g_orig_draw_indexed = nullptr;
CmdSetViewportsFn g_orig_set_vps = nullptr;
CmdSetScissorRectsFn g_orig_set_scs = nullptr;
CmdOMSetRenderTargetsFn g_orig_om_set_rts = nullptr;

template <typename Fn>
bool HookVtableSlot(void* iface, std::size_t slot, Fn hook, Fn* out_orig) {
    if (!iface) return false;
    void** vtbl = *reinterpret_cast<void***>(iface);
    if (!vtbl) return false;
    void* current = vtbl[slot];
    if (current == reinterpret_cast<void*>(hook)) return true;
    DWORD old_prot = 0;
    if (!VirtualProtect(&vtbl[slot], sizeof(void*), PAGE_EXECUTE_READWRITE, &old_prot)) return false;
    if (*out_orig == nullptr) *out_orig = reinterpret_cast<Fn>(current);
    vtbl[slot] = reinterpret_cast<void*>(hook);
    VirtualProtect(&vtbl[slot], sizeof(void*), old_prot, &old_prot);
    return true;
}

void RecordSwapChainBuffers(IDXGISwapChain* sc, UINT count, UINT w, UINT h) {
    const UINT prev_w = g_width.exchange(w, std::memory_order_acq_rel);
    const UINT prev_h = g_height.exchange(h, std::memory_order_acq_rel);
    std::vector<ID3D12Resource*> found;
    for (UINT i = 0; i < count; ++i) {
        ID3D12Resource* res = nullptr;
        if (SUCCEEDED(sc->GetBuffer(i, __uuidof(ID3D12Resource), reinterpret_cast<void**>(&res))) && res) {
            found.push_back(res);
            res->Release();
        }
    }
    AcquireSRWLockExclusive(&g_bb_lock);
    g_backbuffers = std::move(found);
    if (w != prev_w || h != prev_h) g_backbuffer_rtvs.clear();
    ReleaseSRWLockExclusive(&g_bb_lock);
    if (g_log) g_log("ui_sbs: swapchain %ux%u (%zu backbuffers)", w, h, g_backbuffers.size());
}

bool IsBackbufferResource(ID3D12Resource* res) {
    if (!res) return false;
    AcquireSRWLockShared(&g_bb_lock);
    bool hit = false;
    for (ID3D12Resource* bb : g_backbuffers) {
        if (bb == res) { hit = true; break; }
    }
    ReleaseSRWLockShared(&g_bb_lock);
    return hit;
}

bool IsBackbufferRtv(std::size_t ptr) {
    if (!ptr) return false;
    AcquireSRWLockShared(&g_bb_lock);
    bool hit = false;
    for (std::size_t r : g_backbuffer_rtvs) {
        if (r == ptr) { hit = true; break; }
    }
    ReleaseSRWLockShared(&g_bb_lock);
    return hit;
}

bool IsFullWidthColorTarget(ID3D12Resource* res) {
    if (!res) return false;
    const UINT w = g_width.load(std::memory_order_acquire);
    const UINT h = g_height.load(std::memory_order_acquire);
    if (w < 3000 || h == 0) return false;
    const D3D12_RESOURCE_DESC d = res->GetDesc();
    if (d.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || d.Width != w || d.Height != h) return false;
    switch (d.Format) {
        case DXGI_FORMAT_R8G8B8A8_UNORM:
        case DXGI_FORMAT_R8G8B8A8_UNORM_SRGB:
        case DXGI_FORMAT_B8G8R8A8_UNORM:
        case DXGI_FORMAT_B8G8R8A8_UNORM_SRGB:
        case DXGI_FORMAT_R10G10B10A2_UNORM:
        case DXGI_FORMAT_R16G16B16A16_FLOAT:
            return true;
        default:
            return false;
    }
}

void STDMETHODCALLTYPE HookedCreateRtv(
    ID3D12Device* dev, ID3D12Resource* res, const D3D12_RENDER_TARGET_VIEW_DESC* desc, D3D12_CPU_DESCRIPTOR_HANDLE dest) {
    g_orig_create_rtv(dev, res, desc, dest);
    g_rtv_total.fetch_add(1, std::memory_order_relaxed);
    if (IsBackbufferResource(res) || IsFullWidthColorTarget(res)) {
        g_bb_rtv_created.fetch_add(1, std::memory_order_relaxed);
        AcquireSRWLockExclusive(&g_bb_lock);
        bool exists = false;
        for (std::size_t r : g_backbuffer_rtvs) {
            if (r == dest.ptr) { exists = true; break; }
        }
        if (!exists) {
            if (g_backbuffer_rtvs.size() >= 64) g_backbuffer_rtvs.erase(g_backbuffer_rtvs.begin());
            g_backbuffer_rtvs.push_back(dest.ptr);
        }
        ReleaseSRWLockExclusive(&g_bb_lock);
    }
}

HRESULT STDMETHODCALLTYPE HookedCmdReset(
    ID3D12GraphicsCommandList* cl, ID3D12CommandAllocator* alloc, ID3D12PipelineState* pso) {
    AcquireSRWLockExclusive(&g_cmd_lock);
    g_cmd_states[cl] = CmdState{};
    ReleaseSRWLockExclusive(&g_cmd_lock);
    return g_orig_reset(cl, alloc, pso);
}

void STDMETHODCALLTYPE HookedOMSetRenderTargets(
    ID3D12GraphicsCommandList* cl, UINT num_rtvs, const D3D12_CPU_DESCRIPTOR_HANDLE* rtvs,
    BOOL single_handle, const D3D12_CPU_DESCRIPTOR_HANDLE* dsv) {
    const bool is_bb = (num_rtvs >= 1 && rtvs != nullptr && IsBackbufferRtv(rtvs[0].ptr));
    g_om_calls.fetch_add(1, std::memory_order_relaxed);
    if (is_bb) g_om_bb_hits.fetch_add(1, std::memory_order_relaxed);
    AcquireSRWLockExclusive(&g_cmd_lock);
    g_cmd_states[cl].is_backbuffer_rtv = is_bb;
    ReleaseSRWLockExclusive(&g_cmd_lock);
    g_orig_om_set_rts(cl, num_rtvs, rtvs, single_handle, dsv);
}

void STDMETHODCALLTYPE HookedRSSetViewports(
    ID3D12GraphicsCommandList* cl, UINT num, const D3D12_VIEWPORT* vps) {
    const UINT w = g_width.load(std::memory_order_acquire);
    const UINT h = g_height.load(std::memory_order_acquire);
    g_vp_calls.fetch_add(1, std::memory_order_relaxed);
    bool full = false;
    D3D12_VIEWPORT first{};
    if (num == 1 && vps != nullptr) {
        first = vps[0];
        full = (w >= 3000 && h > 0 &&
                std::fabs(first.Width - static_cast<float>(w)) < 2.0f &&
                std::fabs(first.Height - static_cast<float>(h)) < 2.0f &&
                std::fabs(first.TopLeftX) < 1.0f &&
                std::fabs(first.TopLeftY) < 1.0f);
        if (full) g_vp_full_hits.fetch_add(1, std::memory_order_relaxed);
        if (g_stereo_active.load(std::memory_order_relaxed) && first.Width >= 1900.0f) {
            if (g_vp_samples.fetch_add(1, std::memory_order_relaxed) < 8 && g_log) {
                g_log("ui_sbs vp: x=%.1f y=%.1f w=%.1f h=%.1f full=%d",
                      first.TopLeftX, first.TopLeftY, first.Width, first.Height, full ? 1 : 0);
            }
        }
    }
    AcquireSRWLockExclusive(&g_cmd_lock);
    auto& st = g_cmd_states[cl];
    st.is_full_vp = full;
    if (num == 1 && vps != nullptr) st.vp = first;
    ReleaseSRWLockExclusive(&g_cmd_lock);
    g_orig_set_vps(cl, num, vps);
}

void STDMETHODCALLTYPE HookedRSSetScissorRects(
    ID3D12GraphicsCommandList* cl, UINT num, const D3D12_RECT* rects) {
    AcquireSRWLockExclusive(&g_cmd_lock);
    auto& st = g_cmd_states[cl];
    st.has_scissor = (num >= 1 && rects != nullptr);
    if (st.has_scissor) st.scissor = rects[0];
    ReleaseSRWLockExclusive(&g_cmd_lock);
    g_orig_set_scs(cl, num, rects);
}

bool TryGetActiveBackbufferState(ID3D12GraphicsCommandList* cl, CmdState* out_state, UINT* out_w, UINT* out_h) {
    if (!g_enabled.load(std::memory_order_relaxed) || !g_stereo_active.load(std::memory_order_acquire)) return false;
    const UINT w = g_width.load(std::memory_order_acquire);
    const UINT h = g_height.load(std::memory_order_acquire);
    if (w < 3000 || h == 0) return false;
    AcquireSRWLockShared(&g_cmd_lock);
    auto it = g_cmd_states.find(cl);
    const bool full_vp = (it != g_cmd_states.end() && it->second.is_full_vp);
    const bool hit = (full_vp && it->second.is_backbuffer_rtv);
    if (hit) *out_state = it->second;
    ReleaseSRWLockShared(&g_cmd_lock);
    if (full_vp) g_draw_full_vp_hits.fetch_add(1, std::memory_order_relaxed);
    if (hit) { *out_w = w; *out_h = h; }
    return hit;
}

void MakeEyeHalves(const CmdState& st, UINT w, UINT h, D3D12_VIEWPORT* vp_l, D3D12_VIEWPORT* vp_r,
                   D3D12_RECT* sc_l, D3D12_RECT* sc_r) {
    const float half_w = static_cast<float>(w / 2);
    *vp_l = {0.0f, 0.0f, half_w, static_cast<float>(h), st.vp.MinDepth, st.vp.MaxDepth};
    *vp_r = {half_w, 0.0f, half_w, static_cast<float>(h), st.vp.MinDepth, st.vp.MaxDepth};
    const LONG hw = static_cast<LONG>(w / 2);
    if (st.has_scissor) {
        *sc_l = {st.scissor.left / 2, st.scissor.top, st.scissor.right / 2, st.scissor.bottom};
        *sc_r = {hw + st.scissor.left / 2, st.scissor.top, hw + st.scissor.right / 2, st.scissor.bottom};
    } else {
        *sc_l = {0, 0, hw, static_cast<LONG>(h)};
        *sc_r = {hw, 0, static_cast<LONG>(w), static_cast<LONG>(h)};
    }
}

void STDMETHODCALLTYPE HookedDrawInstanced(
    ID3D12GraphicsCommandList* cl, UINT vtx, UINT inst, UINT start_vtx, UINT start_inst) {
    g_draw_calls.fetch_add(1, std::memory_order_relaxed);
    g_orig_draw(cl, vtx, inst, start_vtx, start_inst);
}

void STDMETHODCALLTYPE HookedDrawIndexedInstanced(
    ID3D12GraphicsCommandList* cl, UINT idx, UINT inst, UINT start_idx, INT base_vtx, UINT start_inst) {
    g_draw_idx_calls.fetch_add(1, std::memory_order_relaxed);
    CmdState st{};
    UINT w = 0, h = 0;
    if (TryGetActiveBackbufferState(cl, &st, &w, &h)) {
        D3D12_VIEWPORT vp_l, vp_r;
        D3D12_RECT sc_l, sc_r;
        MakeEyeHalves(st, w, h, &vp_l, &vp_r, &sc_l, &sc_r);
        g_orig_set_vps(cl, 1, &vp_l);
        g_orig_set_scs(cl, 1, &sc_l);
        g_orig_draw_indexed(cl, idx, inst, start_idx, base_vtx, start_inst);
        g_orig_set_vps(cl, 1, &vp_r);
        g_orig_set_scs(cl, 1, &sc_r);
        g_orig_draw_indexed(cl, idx, inst, start_idx, base_vtx, start_inst);
        g_orig_set_vps(cl, 1, &st.vp);
        if (st.has_scissor) g_orig_set_scs(cl, 1, &st.scissor);
        g_ui_draws.fetch_add(1, std::memory_order_relaxed);
        return;
    }
    g_orig_draw_indexed(cl, idx, inst, start_idx, base_vtx, start_inst);
}

HRESULT STDMETHODCALLTYPE HookedPresent(IDXGISwapChain* sc, UINT sync, UINT flags) {
    const std::uint64_t f = g_frames.fetch_add(1, std::memory_order_relaxed) + 1;
    const std::uint64_t ui = g_ui_draws.load(std::memory_order_relaxed);
    if (g_stereo_active.load(std::memory_order_relaxed)) {
        const std::uint64_t sf = g_stereo_frames.fetch_add(1, std::memory_order_relaxed) + 1;
        if (sf == 30 && !g_logged_diag.exchange(true) && g_log) {
            AcquireSRWLockShared(&g_bb_lock);
            const std::size_t bb_n = g_backbuffers.size();
            ReleaseSRWLockShared(&g_bb_lock);
            g_log("ui_sbs diag: bb=%zu rtv_total=%llu bb_rtv=%llu om=%llu om_bb=%llu vp=%llu vp_full=%llu draw=%llu draw_idx=%llu draw_full_vp=%llu ui_dup=%llu",
                  bb_n,
                  static_cast<unsigned long long>(g_rtv_total.load()),
                  static_cast<unsigned long long>(g_bb_rtv_created.load()),
                  static_cast<unsigned long long>(g_om_calls.load()),
                  static_cast<unsigned long long>(g_om_bb_hits.load()),
                  static_cast<unsigned long long>(g_vp_calls.load()),
                  static_cast<unsigned long long>(g_vp_full_hits.load()),
                  static_cast<unsigned long long>(g_draw_calls.load()),
                  static_cast<unsigned long long>(g_draw_idx_calls.load()),
                  static_cast<unsigned long long>(g_draw_full_vp_hits.load()),
                  static_cast<unsigned long long>(ui));
        }
        if (ui > 0 && !g_logged_summary.exchange(true)) {
            if (g_log) g_log("ui_sbs: frame %llu active (%ux%u, duplicated ui_draws=%llu)",
                             static_cast<unsigned long long>(f), g_width.load(), g_height.load(),
                             static_cast<unsigned long long>(ui));
        }
    }
    return g_orig_present(sc, sync, flags);
}

HRESULT STDMETHODCALLTYPE HookedResizeBuffers(
    IDXGISwapChain* sc, UINT count, UINT w, UINT h, DXGI_FORMAT fmt, UINT flags) {
    const HRESULT hr = g_orig_resize(sc, count, w, h, fmt, flags);
    if (SUCCEEDED(hr)) {
        DXGI_SWAP_CHAIN_DESC desc{};
        if (SUCCEEDED(sc->GetDesc(&desc))) {
            RecordSwapChainBuffers(sc, desc.BufferCount, desc.BufferDesc.Width, desc.BufferDesc.Height);
        }
    }
    return hr;
}

void InstallDeviceAndCmdListHooks(IUnknown* queue_or_dev) {
    if (!queue_or_dev) return;
    ID3D12Device* dev = nullptr;
    ID3D12CommandQueue* q = nullptr;
    if (SUCCEEDED(queue_or_dev->QueryInterface(__uuidof(ID3D12CommandQueue), reinterpret_cast<void**>(&q))) && q) {
        q->GetDevice(__uuidof(ID3D12Device), reinterpret_cast<void**>(&dev));
        q->Release();
    } else {
        queue_or_dev->QueryInterface(__uuidof(ID3D12Device), reinterpret_cast<void**>(&dev));
    }
    if (!dev) return;
    const bool ok_rtv = HookVtableSlot(dev, kId3d12DeviceCreateRenderTargetView, &HookedCreateRtv, &g_orig_create_rtv);
    ID3D12CommandAllocator* alloc = nullptr;
    ID3D12GraphicsCommandList* cl = nullptr;
    bool ok_cl = false;
    if (SUCCEEDED(dev->CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT, __uuidof(ID3D12CommandAllocator), reinterpret_cast<void**>(&alloc))) && alloc) {
        if (SUCCEEDED(dev->CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, alloc, nullptr, __uuidof(ID3D12GraphicsCommandList), reinterpret_cast<void**>(&cl))) && cl) {
            ok_cl = HookVtableSlot(cl, kId3d12CmdListReset, &HookedCmdReset, &g_orig_reset) &&
                    HookVtableSlot(cl, kId3d12CmdListDrawInstanced, &HookedDrawInstanced, &g_orig_draw) &&
                    HookVtableSlot(cl, kId3d12CmdListDrawIndexedInstanced, &HookedDrawIndexedInstanced, &g_orig_draw_indexed) &&
                    HookVtableSlot(cl, kId3d12CmdListRSSetViewports, &HookedRSSetViewports, &g_orig_set_vps) &&
                    HookVtableSlot(cl, kId3d12CmdListRSSetScissorRects, &HookedRSSetScissorRects, &g_orig_set_scs) &&
                    HookVtableSlot(cl, kId3d12CmdListOMSetRenderTargets, &HookedOMSetRenderTargets, &g_orig_om_set_rts);
            cl->Release();
        }
        alloc->Release();
    }
    dev->Release();
    if (g_log) g_log("ui_sbs: D3D12 hooks rtv=%d cmdlist=%d", ok_rtv ? 1 : 0, ok_cl ? 1 : 0);
}

HRESULT STDMETHODCALLTYPE HookedCreateSwapChainForHwnd(
    IDXGIFactory2* factory, IUnknown* pDevice, HWND hWnd, const DXGI_SWAP_CHAIN_DESC1* pDesc,
    const DXGI_SWAP_CHAIN_FULLSCREEN_DESC* pFs, IDXGIOutput* pOut, IDXGISwapChain1** ppSwapChain) {
    const HRESULT hr = g_orig_create_sc(factory, pDevice, hWnd, pDesc, pFs, pOut, ppSwapChain);
    if (SUCCEEDED(hr) && ppSwapChain && *ppSwapChain && pDesc) {
        RecordSwapChainBuffers(*ppSwapChain, pDesc->BufferCount, pDesc->Width, pDesc->Height);
        InstallDeviceAndCmdListHooks(pDevice);
        HookVtableSlot<PresentFn>(*ppSwapChain, kIdxgiSwapChainPresent, &HookedPresent, &g_orig_present);
        HookVtableSlot<ResizeBuffersFn>(*ppSwapChain, kIdxgiSwapChainResizeBuffers, &HookedResizeBuffers, &g_orig_resize);
    }
    return hr;
}

}  // namespace

void InitUiSbs(LogFn log_fn, bool enabled) {
    g_log = log_fn;
    g_enabled.store(enabled, std::memory_order_release);
}

void SetStereoActive(bool active) {
    g_stereo_active.store(active, std::memory_order_release);
}

void OnFactoryCreated(void* factory) {
    if (!factory) return;
    IDXGIFactory2* f2 = nullptr;
    if (SUCCEEDED(static_cast<IUnknown*>(factory)->QueryInterface(__uuidof(IDXGIFactory2), reinterpret_cast<void**>(&f2))) && f2) {
        HookVtableSlot(f2, kIdxgiFactory2CreateSwapChainForHwnd, &HookedCreateSwapChainForHwnd, &g_orig_create_sc);
        f2->Release();
    }
}

}  // namespace mafia
