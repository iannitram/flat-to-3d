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
#include <d3dcompiler.h>
#include <dxgi1_4.h>
#include <wrl/client.h>

#include <atomic>
#include <cstdint>
#include <mutex>

#include "ds2sbs/runtime.hpp"

namespace ds2sbs {
namespace {

using Microsoft::WRL::ComPtr;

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
std::atomic<std::uint64_t> g_composite_epoch{0};
ComPtr<ID3D12CommandQueue> g_cmd_queue;
std::atomic<ID3D12Resource*> g_ui_res{nullptr};

DXGI_FORMAT ResolveViewFormat(DXGI_FORMAT fmt) noexcept {
    switch (fmt) {
        case DXGI_FORMAT_R8G8B8A8_TYPELESS: return DXGI_FORMAT_R8G8B8A8_UNORM;
        case DXGI_FORMAT_B8G8R8A8_TYPELESS: return DXGI_FORMAT_B8G8R8A8_UNORM;
        case DXGI_FORMAT_R10G10B10A2_TYPELESS: return DXGI_FORMAT_R10G10B10A2_UNORM;
        case DXGI_FORMAT_R16G16B16A16_TYPELESS: return DXGI_FORMAT_R16G16B16A16_FLOAT;
        default: return fmt;
    }
}

struct Ds2UiOverlayPass {
    static constexpr std::size_t kRingSize = 3;
    static constexpr std::size_t kSrvHeapCount = kRingSize + 1;  // 0..2 = UI ring, 3 = mono copy
    static constexpr std::size_t kMonoSrvSlot = kRingSize;
    static constexpr std::size_t kMaxBackBuffers = 4;

    ComPtr<ID3D12Device> device;
    ComPtr<ID3D12RootSignature> root_sig;
    ComPtr<ID3D12PipelineState> pso;
    ComPtr<ID3D12PipelineState> pso_mono_sbs;
    ComPtr<ID3D12PipelineState> pso_mono_full;
    ComPtr<ID3D12DescriptorHeap> srv_heap;
    ComPtr<ID3D12DescriptorHeap> rtv_heap;
    UINT srv_inc = 0;
    UINT rtv_inc = 0;
    ID3D12Resource* cached_srv_ui[kRingSize]{};
    DXGI_FORMAT cached_srv_fmt[kRingSize]{};
    ID3D12Resource* cached_rtv_bb[kMaxBackBuffers]{};
    ComPtr<ID3D12Resource> mono_tex;
    UINT64 mono_w = 0;
    UINT mono_h = 0;
    DXGI_FORMAT mono_fmt = DXGI_FORMAT_UNKNOWN;
    bool mono_valid = false;
    std::uint64_t last_mono_epoch = 0;
    UINT last_mono_bb_idx = UINT_MAX;
    ComPtr<ID3D12CommandAllocator> allocators[kRingSize];
    ComPtr<ID3D12GraphicsCommandList> cmd_list;
    ComPtr<ID3D12Fence> fence;
    HANDLE fence_event = nullptr;
    UINT64 fence_values[kRingSize]{};
    UINT64 next_fence = 1;
    std::size_t slot = 0;
    DXGI_FORMAT rtv_format = DXGI_FORMAT_UNKNOWN;
    bool failed = false;
    bool logged_draw = false;
    bool logged_mono = false;

    void InvalidateMonoCache() noexcept {
        mono_valid = false;
        last_mono_bb_idx = UINT_MAX;
    }

    bool EnsureInit(ID3D12CommandQueue* queue, DXGI_FORMAT bb_fmt) noexcept {
        if (failed) return false;
        const DXGI_FORMAT resolved_rtv = ResolveViewFormat(bb_fmt);
        if (pso && pso_mono_sbs && pso_mono_full && rtv_format == resolved_rtv) return true;

        if (!device) {
            if (FAILED(queue->GetDevice(IID_PPV_ARGS(&device))) || !device) {
                failed = true;
                return false;
            }
        }
        if (!srv_heap) {
            D3D12_DESCRIPTOR_HEAP_DESC hd{};
            hd.NumDescriptors = static_cast<UINT>(kSrvHeapCount);
            hd.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
            hd.Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;
            if (FAILED(device->CreateDescriptorHeap(&hd, IID_PPV_ARGS(&srv_heap)))) {
                failed = true;
                return false;
            }
            srv_inc = device->GetDescriptorHandleIncrementSize(
                D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        }
        if (!rtv_heap) {
            D3D12_DESCRIPTOR_HEAP_DESC hd{};
            hd.NumDescriptors = static_cast<UINT>(kMaxBackBuffers);
            hd.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV;
            if (FAILED(device->CreateDescriptorHeap(&hd, IID_PPV_ARGS(&rtv_heap)))) {
                failed = true;
                return false;
            }
            rtv_inc = device->GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
        }
        if (!allocators[0]) {
            for (std::size_t i = 0; i < kRingSize; ++i) {
                if (FAILED(device->CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT,
                                                          IID_PPV_ARGS(&allocators[i])))) {
                    failed = true;
                    return false;
                }
            }
            if (FAILED(device->CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT,
                                                 allocators[0].Get(), nullptr,
                                                 IID_PPV_ARGS(&cmd_list)))) {
                failed = true;
                return false;
            }
            cmd_list->Close();
            if (FAILED(device->CreateFence(0, D3D12_FENCE_FLAG_NONE, IID_PPV_ARGS(&fence)))) {
                failed = true;
                return false;
            }
            fence_event = CreateEventW(nullptr, FALSE, FALSE, nullptr);
            if (!fence_event) {
                failed = true;
                return false;
            }
        }
        if (!root_sig) {
            D3D12_DESCRIPTOR_RANGE range{};
            range.RangeType = D3D12_DESCRIPTOR_RANGE_TYPE_SRV;
            range.NumDescriptors = 1;
            range.BaseShaderRegister = 0;
            range.OffsetInDescriptorsFromTableStart = 0;

            D3D12_ROOT_PARAMETER param{};
            param.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE;
            param.DescriptorTable.NumDescriptorRanges = 1;
            param.DescriptorTable.pDescriptorRanges = &range;
            param.ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL;

            D3D12_STATIC_SAMPLER_DESC samp{};
            samp.Filter = D3D12_FILTER_MIN_MAG_MIP_LINEAR;
            samp.AddressU = D3D12_TEXTURE_ADDRESS_MODE_CLAMP;
            samp.AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP;
            samp.AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP;
            samp.ComparisonFunc = D3D12_COMPARISON_FUNC_ALWAYS;
            samp.MaxLOD = D3D12_FLOAT32_MAX;
            samp.ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL;

            D3D12_ROOT_SIGNATURE_DESC rsd{};
            rsd.NumParameters = 1;
            rsd.pParameters = &param;
            rsd.NumStaticSamplers = 1;
            rsd.pStaticSamplers = &samp;
            rsd.Flags = D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT;

            ComPtr<ID3DBlob> sig_blob, err_blob;
            if (FAILED(D3D12SerializeRootSignature(&rsd, D3D_ROOT_SIGNATURE_VERSION_1,
                                                   &sig_blob, &err_blob)) ||
                FAILED(device->CreateRootSignature(0, sig_blob->GetBufferPointer(),
                                                   sig_blob->GetBufferSize(),
                                                   IID_PPV_ARGS(&root_sig)))) {
                failed = true;
                return false;
            }
        }

        HMODULE compiler = GetModuleHandleA("d3dcompiler_47.dll");
        if (!compiler) compiler = LoadLibraryA("d3dcompiler_47.dll");
        auto compile_fn = compiler
            ? reinterpret_cast<pD3DCompile>(GetProcAddress(compiler, "D3DCompile"))
            : nullptr;
        if (!compile_fn) {
            Log("ui: d3dcompiler_47.dll unavailable");
            failed = true;
            return false;
        }
        static constexpr char kHlsl[] =
            "struct VSOut { float4 pos : SV_Position; float2 uv : TEXCOORD0; };\n"
            "VSOut vs_main(uint id : SV_VertexID) {\n"
            "    VSOut o;\n"
            "    float2 uv = float2((id << 1) & 2, id & 2);\n"
            "    o.uv = uv;\n"
            "    o.pos = float4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);\n"
            "    return o;\n"
            "}\n"
            "Texture2D<float4> ui_tex : register(t0);\n"
            "SamplerState samp_lin : register(s0);\n"
            "float4 ps_main(VSOut i) : SV_Target {\n"
            "    float4 c = ui_tex.Sample(samp_lin, float2(0.25 + i.uv.x * 0.5, i.uv.y));\n"
            "    if (c.a < (1.0 / 255.0)) discard;\n"
            "    return c;\n"
            "}\n"
            "float4 ps_mono_sbs(VSOut i) : SV_Target {\n"
            "    float4 c = ui_tex.Sample(samp_lin, float2(0.25 + i.uv.x * 0.5, i.uv.y));\n"
            "    return float4(c.rgb, 1.0);\n"
            "}\n"
            "float4 ps_mono_full(VSOut i) : SV_Target {\n"
            "    float4 c = ui_tex.Sample(samp_lin, i.uv);\n"
            "    return float4(c.rgb, 1.0);\n"
            "}\n";
        ComPtr<ID3DBlob> vs, ps, ps_mono_center, ps_mono_all, err;
        if (FAILED(compile_fn(kHlsl, sizeof(kHlsl) - 1, nullptr, nullptr, nullptr, "vs_main",
                              "vs_5_0", 0, 0, &vs, &err)) ||
            FAILED(compile_fn(kHlsl, sizeof(kHlsl) - 1, nullptr, nullptr, nullptr, "ps_main",
                              "ps_5_0", 0, 0, &ps, &err)) ||
            FAILED(compile_fn(kHlsl, sizeof(kHlsl) - 1, nullptr, nullptr, nullptr, "ps_mono_sbs",
                              "ps_5_0", 0, 0, &ps_mono_center, &err)) ||
            FAILED(compile_fn(kHlsl, sizeof(kHlsl) - 1, nullptr, nullptr, nullptr, "ps_mono_full",
                              "ps_5_0", 0, 0, &ps_mono_all, &err))) {
            Log("ui: shader compile failed");
            failed = true;
            return false;
        }

        D3D12_GRAPHICS_PIPELINE_STATE_DESC pd{};
        pd.pRootSignature = root_sig.Get();
        pd.VS = {vs->GetBufferPointer(), vs->GetBufferSize()};
        pd.PS = {ps->GetBufferPointer(), ps->GetBufferSize()};
        pd.BlendState.RenderTarget[0].BlendEnable = TRUE;
        pd.BlendState.RenderTarget[0].SrcBlend = D3D12_BLEND_ONE;
        pd.BlendState.RenderTarget[0].DestBlend = D3D12_BLEND_INV_SRC_ALPHA;
        pd.BlendState.RenderTarget[0].BlendOp = D3D12_BLEND_OP_ADD;
        pd.BlendState.RenderTarget[0].SrcBlendAlpha = D3D12_BLEND_ZERO;
        pd.BlendState.RenderTarget[0].DestBlendAlpha = D3D12_BLEND_ONE;
        pd.BlendState.RenderTarget[0].BlendOpAlpha = D3D12_BLEND_OP_ADD;
        pd.BlendState.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL;
        pd.SampleMask = UINT_MAX;
        pd.RasterizerState.FillMode = D3D12_FILL_MODE_SOLID;
        pd.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
        pd.PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE;
        pd.NumRenderTargets = 1;
        pd.RTVFormats[0] = resolved_rtv;
        pd.SampleDesc.Count = 1;
        if (FAILED(device->CreateGraphicsPipelineState(&pd, IID_PPV_ARGS(&pso)))) {
            Log("ui: CreateGraphicsPipelineState failed (fmt=%u)",
                static_cast<unsigned>(resolved_rtv));
            failed = true;
            return false;
        }

        D3D12_GRAPHICS_PIPELINE_STATE_DESC mpd = pd;
        mpd.BlendState.RenderTarget[0].BlendEnable = FALSE;
        mpd.PS = {ps_mono_center->GetBufferPointer(), ps_mono_center->GetBufferSize()};
        if (FAILED(device->CreateGraphicsPipelineState(&mpd, IID_PPV_ARGS(&pso_mono_sbs)))) {
            Log("ui: CreateGraphicsPipelineState(pso_mono_sbs) failed");
            failed = true;
            return false;
        }
        mpd.PS = {ps_mono_all->GetBufferPointer(), ps_mono_all->GetBufferSize()};
        if (FAILED(device->CreateGraphicsPipelineState(&mpd, IID_PPV_ARGS(&pso_mono_full)))) {
            Log("ui: CreateGraphicsPipelineState(pso_mono_full) failed");
            failed = true;
            return false;
        }
        rtv_format = resolved_rtv;
        return true;
    }

    bool EnsureMonoTexture(const D3D12_RESOURCE_DESC& bb_desc) noexcept {
        if (mono_tex && mono_w == bb_desc.Width && mono_h == bb_desc.Height &&
            mono_fmt == bb_desc.Format) {
            return true;
        }
        if (mono_tex && fence && next_fence > 1) {
            const UINT64 latest = next_fence - 1;
            if (fence->GetCompletedValue() < latest) {
                fence->SetEventOnCompletion(latest, fence_event);
                WaitForSingleObject(fence_event, 200);
            }
        }
        mono_tex.Reset();
        InvalidateMonoCache();

        D3D12_HEAP_PROPERTIES hp{};
        hp.Type = D3D12_HEAP_TYPE_DEFAULT;
        D3D12_RESOURCE_DESC td{};
        td.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D;
        td.Width = bb_desc.Width;
        td.Height = bb_desc.Height;
        td.DepthOrArraySize = 1;
        td.MipLevels = 1;
        td.Format = bb_desc.Format;
        td.SampleDesc.Count = 1;
        td.Layout = D3D12_TEXTURE_LAYOUT_UNKNOWN;
        td.Flags = D3D12_RESOURCE_FLAG_NONE;
        if (FAILED(device->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &td,
                                                   D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                                                   nullptr, IID_PPV_ARGS(&mono_tex))) ||
            !mono_tex) {
            return false;
        }

        D3D12_CPU_DESCRIPTOR_HANDLE srv_cpu = srv_heap->GetCPUDescriptorHandleForHeapStart();
        srv_cpu.ptr += static_cast<SIZE_T>(kMonoSrvSlot) * srv_inc;
        D3D12_SHADER_RESOURCE_VIEW_DESC srvd{};
        srvd.Format = ResolveViewFormat(bb_desc.Format);
        srvd.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D;
        srvd.Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
        srvd.Texture2D.MipLevels = 1;
        device->CreateShaderResourceView(mono_tex.Get(), &srvd, srv_cpu);

        mono_w = bb_desc.Width;
        mono_h = bb_desc.Height;
        mono_fmt = bb_desc.Format;
        return true;
    }

    // #549: Copies a single-view non-stereo frame (boot logos, warmup, menus, loading screens, and
    // pre-rendered Bink video cutscenes) into `mono_tex` once per engine composite epoch and draws
    // it identically into `[0..W/2)` and `[W/2..W)` at zero disparity.
    void DrawMonoSbs(IDXGISwapChain* sc, ID3D12CommandQueue* queue) noexcept {
        ComPtr<IDXGISwapChain3> sc3;
        if (FAILED(sc->QueryInterface(IID_PPV_ARGS(&sc3))) || !sc3) return;
        const UINT bb_idx = sc3->GetCurrentBackBufferIndex();
        ComPtr<ID3D12Resource> bb;
        if (FAILED(sc3->GetBuffer(bb_idx, IID_PPV_ARGS(&bb))) || !bb) return;

        const D3D12_RESOURCE_DESC bb_desc = bb->GetDesc();
        if (bb_desc.Width < 128 || bb_desc.Height < 64) return;
        if (!EnsureInit(queue, bb_desc.Format)) return;
        if (!EnsureMonoTexture(bb_desc)) return;

        if (fence_values[slot] != 0 && fence->GetCompletedValue() < fence_values[slot]) {
            fence->SetEventOnCompletion(fence_values[slot], fence_event);
            WaitForSingleObject(fence_event, 200);
        }

        // On a 32:9 Full-SBS swapchain (aspect >= 24:9), Decima centers 16:9 menus, splash logos,
        // Bink video, and the center 16:9 FOV of single-view 3D scenes in `u in [0.25, 0.75]`.
        const bool is_sbs_wide = (bb_desc.Width * 9ULL) >= (static_cast<UINT64>(bb_desc.Height) * 24ULL);
        ID3D12PipelineState* const active_pso =
            is_sbs_wide ? pso_mono_sbs.Get() : pso_mono_full.Get();
        if (FAILED(allocators[slot]->Reset())) return;
        if (FAILED(cmd_list->Reset(allocators[slot].Get(), active_pso))) return;

        const UINT rtv_slot = bb_idx % static_cast<UINT>(kMaxBackBuffers);
        D3D12_CPU_DESCRIPTOR_HANDLE rtv = rtv_heap->GetCPUDescriptorHandleForHeapStart();
        rtv.ptr += static_cast<SIZE_T>(rtv_slot) * rtv_inc;
        if (cached_rtv_bb[rtv_slot] != bb.Get()) {
            D3D12_RENDER_TARGET_VIEW_DESC rtvd{};
            rtvd.Format = rtv_format;
            rtvd.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D;
            device->CreateRenderTargetView(bb.Get(), &rtvd, rtv);
            cached_rtv_bb[rtv_slot] = bb.Get();
        }

        const std::uint64_t epoch = EngineCompositeEpoch();
        const bool fresh_frame =
            !mono_valid || (epoch > 0 ? (epoch != last_mono_epoch) : (bb_idx != last_mono_bb_idx));
        if (fresh_frame) {
            D3D12_RESOURCE_BARRIER to_copy[2]{};
            to_copy[0].Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
            to_copy[0].Transition.pResource = bb.Get();
            to_copy[0].Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
            to_copy[0].Transition.StateBefore = D3D12_RESOURCE_STATE_PRESENT;
            to_copy[0].Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_SOURCE;

            to_copy[1].Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
            to_copy[1].Transition.pResource = mono_tex.Get();
            to_copy[1].Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
            to_copy[1].Transition.StateBefore = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
            to_copy[1].Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_DEST;
            cmd_list->ResourceBarrier(2, to_copy);

            cmd_list->CopyResource(mono_tex.Get(), bb.Get());

            D3D12_RESOURCE_BARRIER to_draw[2]{};
            to_draw[0].Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
            to_draw[0].Transition.pResource = bb.Get();
            to_draw[0].Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
            to_draw[0].Transition.StateBefore = D3D12_RESOURCE_STATE_COPY_SOURCE;
            to_draw[0].Transition.StateAfter = D3D12_RESOURCE_STATE_RENDER_TARGET;

            to_draw[1].Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
            to_draw[1].Transition.pResource = mono_tex.Get();
            to_draw[1].Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
            to_draw[1].Transition.StateBefore = D3D12_RESOURCE_STATE_COPY_DEST;
            to_draw[1].Transition.StateAfter = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
            cmd_list->ResourceBarrier(2, to_draw);

            mono_valid = true;
            last_mono_epoch = epoch;
            last_mono_bb_idx = bb_idx;
        } else {
            D3D12_RESOURCE_BARRIER to_rt{};
            to_rt.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
            to_rt.Transition.pResource = bb.Get();
            to_rt.Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
            to_rt.Transition.StateBefore = D3D12_RESOURCE_STATE_PRESENT;
            to_rt.Transition.StateAfter = D3D12_RESOURCE_STATE_RENDER_TARGET;
            cmd_list->ResourceBarrier(1, &to_rt);
        }

        ID3D12DescriptorHeap* heaps[] = {srv_heap.Get()};
        cmd_list->SetDescriptorHeaps(1, heaps);
        cmd_list->SetGraphicsRootSignature(root_sig.Get());
        D3D12_GPU_DESCRIPTOR_HANDLE srv_gpu = srv_heap->GetGPUDescriptorHandleForHeapStart();
        srv_gpu.ptr += static_cast<UINT64>(kMonoSrvSlot) * srv_inc;
        cmd_list->SetGraphicsRootDescriptorTable(0, srv_gpu);
        cmd_list->OMSetRenderTargets(1, &rtv, FALSE, nullptr);
        cmd_list->IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

        const LONG half_w = static_cast<LONG>(bb_desc.Width / 2);
        const LONG full_w = static_cast<LONG>(bb_desc.Width);
        const LONG full_h = static_cast<LONG>(bb_desc.Height);

        const D3D12_VIEWPORT vp_l{0.0f, 0.0f, static_cast<float>(half_w),
                                  static_cast<float>(full_h), 0.0f, 1.0f};
        const D3D12_RECT sc_l{0, 0, half_w, full_h};
        cmd_list->RSSetViewports(1, &vp_l);
        cmd_list->RSSetScissorRects(1, &sc_l);
        cmd_list->DrawInstanced(3, 1, 0, 0);

        const D3D12_VIEWPORT vp_r{static_cast<float>(half_w), 0.0f,
                                  static_cast<float>(full_w - half_w),
                                  static_cast<float>(full_h), 0.0f, 1.0f};
        const D3D12_RECT sc_r{half_w, 0, full_w, full_h};
        cmd_list->RSSetViewports(1, &vp_r);
        cmd_list->RSSetScissorRects(1, &sc_r);
        cmd_list->DrawInstanced(3, 1, 0, 0);

        D3D12_RESOURCE_BARRIER to_present{};
        to_present.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
        to_present.Transition.pResource = bb.Get();
        to_present.Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
        to_present.Transition.StateBefore = D3D12_RESOURCE_STATE_RENDER_TARGET;
        to_present.Transition.StateAfter = D3D12_RESOURCE_STATE_PRESENT;
        cmd_list->ResourceBarrier(1, &to_present);

        if (SUCCEEDED(cmd_list->Close())) {
            ID3D12CommandList* lists[] = {cmd_list.Get()};
            queue->ExecuteCommandLists(1, lists);
            const UINT64 fv = next_fence++;
            if (SUCCEEDED(queue->Signal(fence.Get(), fv))) {
                fence_values[slot] = fv;
            }
            slot = (slot + 1) % kRingSize;
            if (!logged_mono) {
                logged_mono = true;
                Log("mono-sbs: presenting non-stereo frame side-by-side bb=%llux%u fmt=%u wide=%d",
                    static_cast<unsigned long long>(bb_desc.Width), bb_desc.Height,
                    static_cast<unsigned>(bb_desc.Format), is_sbs_wide ? 1 : 0);
            }
        }
    }

    void Draw(IDXGISwapChain* sc, ID3D12CommandQueue* queue, ID3D12Resource* ui) noexcept {
        ComPtr<IDXGISwapChain3> sc3;
        if (FAILED(sc->QueryInterface(IID_PPV_ARGS(&sc3))) || !sc3) return;
        const UINT bb_idx = sc3->GetCurrentBackBufferIndex();
        ComPtr<ID3D12Resource> bb;
        if (FAILED(sc3->GetBuffer(bb_idx, IID_PPV_ARGS(&bb))) || !bb) return;

        const D3D12_RESOURCE_DESC bb_desc = bb->GetDesc();
        const D3D12_RESOURCE_DESC ui_desc = ui->GetDesc();
        if (bb_desc.Width < 128 || bb_desc.Height < 64) return;
        if (!EnsureInit(queue, bb_desc.Format)) return;

        if (fence_values[slot] != 0 && fence->GetCompletedValue() < fence_values[slot]) {
            fence->SetEventOnCompletion(fence_values[slot], fence_event);
            WaitForSingleObject(fence_event, 200);
        }
        if (FAILED(allocators[slot]->Reset())) return;
        if (FAILED(cmd_list->Reset(allocators[slot].Get(), pso.Get()))) return;

        const DXGI_FORMAT srv_fmt = ResolveViewFormat(ui_desc.Format);
        D3D12_CPU_DESCRIPTOR_HANDLE srv_cpu = srv_heap->GetCPUDescriptorHandleForHeapStart();
        srv_cpu.ptr += static_cast<SIZE_T>(slot) * srv_inc;
        if (cached_srv_ui[slot] != ui || cached_srv_fmt[slot] != srv_fmt) {
            D3D12_SHADER_RESOURCE_VIEW_DESC srvd{};
            srvd.Format = srv_fmt;
            srvd.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D;
            srvd.Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
            srvd.Texture2D.MipLevels = 1;
            device->CreateShaderResourceView(ui, &srvd, srv_cpu);
            cached_srv_ui[slot] = ui;
            cached_srv_fmt[slot] = srv_fmt;
        }

        const UINT rtv_slot = bb_idx % static_cast<UINT>(kMaxBackBuffers);
        D3D12_CPU_DESCRIPTOR_HANDLE rtv = rtv_heap->GetCPUDescriptorHandleForHeapStart();
        rtv.ptr += static_cast<SIZE_T>(rtv_slot) * rtv_inc;
        if (cached_rtv_bb[rtv_slot] != bb.Get()) {
            D3D12_RENDER_TARGET_VIEW_DESC rtvd{};
            rtvd.Format = rtv_format;
            rtvd.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D;
            device->CreateRenderTargetView(bb.Get(), &rtvd, rtv);
            cached_rtv_bb[rtv_slot] = bb.Get();
        }

        D3D12_RESOURCE_BARRIER barriers[2]{};
        barriers[0].Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
        barriers[0].Transition.pResource = bb.Get();
        barriers[0].Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
        barriers[0].Transition.StateBefore = D3D12_RESOURCE_STATE_PRESENT;
        barriers[0].Transition.StateAfter = D3D12_RESOURCE_STATE_RENDER_TARGET;

        barriers[1].Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
        barriers[1].Transition.pResource = ui;
        barriers[1].Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
        barriers[1].Transition.StateBefore = D3D12_RESOURCE_STATE_RENDER_TARGET;
        barriers[1].Transition.StateAfter = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
        cmd_list->ResourceBarrier(2, barriers);

        ID3D12DescriptorHeap* heaps[] = {srv_heap.Get()};
        cmd_list->SetDescriptorHeaps(1, heaps);
        cmd_list->SetGraphicsRootSignature(root_sig.Get());
        D3D12_GPU_DESCRIPTOR_HANDLE srv_gpu = srv_heap->GetGPUDescriptorHandleForHeapStart();
        srv_gpu.ptr += static_cast<UINT64>(slot) * srv_inc;
        cmd_list->SetGraphicsRootDescriptorTable(0, srv_gpu);
        cmd_list->OMSetRenderTargets(1, &rtv, FALSE, nullptr);
        cmd_list->IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

        const LONG half_w = static_cast<LONG>(bb_desc.Width / 2);
        const LONG full_w = static_cast<LONG>(bb_desc.Width);
        const LONG full_h = static_cast<LONG>(bb_desc.Height);

        const D3D12_VIEWPORT vp_l{0.0f, 0.0f, static_cast<float>(half_w),
                                  static_cast<float>(full_h), 0.0f, 1.0f};
        const D3D12_RECT sc_l{0, 0, half_w, full_h};
        cmd_list->RSSetViewports(1, &vp_l);
        cmd_list->RSSetScissorRects(1, &sc_l);
        cmd_list->DrawInstanced(3, 1, 0, 0);

        const D3D12_VIEWPORT vp_r{static_cast<float>(half_w), 0.0f,
                                  static_cast<float>(full_w - half_w),
                                  static_cast<float>(full_h), 0.0f, 1.0f};
        const D3D12_RECT sc_r{half_w, 0, full_w, full_h};
        cmd_list->RSSetViewports(1, &vp_r);
        cmd_list->RSSetScissorRects(1, &sc_r);
        cmd_list->DrawInstanced(3, 1, 0, 0);

        std::swap(barriers[0].Transition.StateBefore, barriers[0].Transition.StateAfter);
        std::swap(barriers[1].Transition.StateBefore, barriers[1].Transition.StateAfter);
        cmd_list->ResourceBarrier(2, barriers);

        if (SUCCEEDED(cmd_list->Close())) {
            ID3D12CommandList* lists[] = {cmd_list.Get()};
            queue->ExecuteCommandLists(1, lists);
            const UINT64 fv = next_fence++;
            if (SUCCEEDED(queue->Signal(fence.Get(), fv))) {
                fence_values[slot] = fv;
            }
            slot = (slot + 1) % kRingSize;
            if (!logged_draw) {
                logged_draw = true;
                Log("ui: SBS overlay active bb=%llux%u fmt=%u ui=%llux%u fmt=%u",
                    static_cast<unsigned long long>(bb_desc.Width), bb_desc.Height,
                    static_cast<unsigned>(bb_desc.Format),
                    static_cast<unsigned long long>(ui_desc.Width), ui_desc.Height,
                    static_cast<unsigned>(ui_desc.Format));
            }
        }
    }
};

Ds2UiOverlayPass g_ui_pass;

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

    if ((flags & DXGI_PRESENT_TEST) == 0) {
        static LARGE_INTEGER s_freq{};
        static LARGE_INTEGER s_last{};
        static std::uint64_t s_last_frames = 0;
        if (s_freq.QuadPart == 0) {
            QueryPerformanceFrequency(&s_freq);
            QueryPerformanceCounter(&s_last);
            s_last_frames = n;
        } else if (s_freq.QuadPart > 0) {
            LARGE_INTEGER now{};
            QueryPerformanceCounter(&now);
            const double dt = static_cast<double>(now.QuadPart - s_last.QuadPart) /
                              static_cast<double>(s_freq.QuadPart);
            if (dt >= 5.0) {
                const double fps = static_cast<double>(n - s_last_frames) / dt;
                Log("perf: present_fps=%.1f total_frames=%llu dual=%d",
                    fps,
                    static_cast<unsigned long long>(n),
                    TwoViewsActive() ? 1 : 0);
                s_last = now;
                s_last_frames = n;
            }
        }
    }

    if ((flags & DXGI_PRESENT_TEST) == 0) {
        if (TwoViewsActive()) {
            g_ui_pass.InvalidateMonoCache();
            ID3D12Resource* const ui = g_ui_res.load(std::memory_order_acquire);
            if (ui && g_cmd_queue) {
                g_ui_pass.Draw(swap_chain, g_cmd_queue.Get(), ui);
            }
        } else if (rig.Mode() == stereo::DebugViewMode::StereoSbs) {
            if (g_cmd_queue) {
                g_ui_pass.DrawMonoSbs(swap_chain, g_cmd_queue.Get());
            }
        } else {
            g_ui_pass.InvalidateMonoCache();
        }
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
        if (device && !g_cmd_queue) {
            device->QueryInterface(IID_PPV_ARGS(&g_cmd_queue));
        }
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
        if (device && !g_cmd_queue) {
            device->QueryInterface(IID_PPV_ARGS(&g_cmd_queue));
        }
        HookSwapChainInstance(*out_swap_chain, "IDXGIFactory2::CreateSwapChainForHwnd");
    }
    return hr;
}

}  // namespace

void SetUiOverlayResource(ID3D12Resource* res) noexcept {
    g_ui_res.store(res, std::memory_order_release);
}

void NoteEngineCompositeFrame() noexcept {
    g_composite_epoch.fetch_add(1, std::memory_order_release);
}

std::uint64_t EngineCompositeEpoch() noexcept {
    return g_composite_epoch.load(std::memory_order_acquire);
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
