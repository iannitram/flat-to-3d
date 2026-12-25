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

#include <algorithm>
#include <atomic>
#include <cstdint>
#include <mutex>

#include "ds2sbs/live_control.hpp"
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
std::atomic<bool> g_swapchain_full_sbs{false};
std::atomic<std::uint64_t> g_present_frames{0};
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
    static constexpr std::size_t kMaxBackBuffers = 4;

    ComPtr<ID3D12Device> device;
    ComPtr<ID3D12RootSignature> root_sig;
    ComPtr<ID3D12PipelineState> pso;
    ComPtr<ID3D12DescriptorHeap> srv_heap;
    ComPtr<ID3D12DescriptorHeap> rtv_heap;
    UINT srv_inc = 0;
    UINT rtv_inc = 0;
    ID3D12Resource* cached_srv_ui[kRingSize]{};
    DXGI_FORMAT cached_srv_fmt[kRingSize]{};
    ID3D12Resource* cached_rtv_bb[kMaxBackBuffers]{};
    ComPtr<ID3D12CommandAllocator> allocators[kRingSize];
    ComPtr<ID3D12GraphicsCommandList> cmd_list;
    ComPtr<ID3D12Fence> fence;
    HANDLE fence_event = nullptr;
    UINT64 fence_values[kRingSize]{};
    UINT64 next_fence = 1;
    std::size_t slot = 0;
    DXGI_FORMAT rtv_format = DXGI_FORMAT_UNKNOWN;
    ComPtr<ID3D12Resource> flat_copy_tex;
    UINT flat_copy_w = 0;
    UINT flat_copy_h = 0;
    DXGI_FORMAT flat_copy_fmt = DXGI_FORMAT_UNKNOWN;
    bool failed = false;
    bool logged_draw = false;

    bool EnsureFlatCopyTex(UINT w, UINT h, DXGI_FORMAT fmt) noexcept {
        if (!device || w == 0 || h == 0) return false;
        if (flat_copy_tex && flat_copy_w == w && flat_copy_h == h && flat_copy_fmt == fmt) {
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
        flat_copy_tex.Reset();
        if (FAILED(device->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &rd,
                                                   D3D12_RESOURCE_STATE_COPY_DEST, nullptr,
                                                   IID_PPV_ARGS(&flat_copy_tex)))) {
            return false;
        }
        flat_copy_w = w;
        flat_copy_h = h;
        flat_copy_fmt = fmt;
        return true;
    }

    bool EnsureInit(ID3D12CommandQueue* queue, DXGI_FORMAT bb_fmt) noexcept {
        if (failed) return false;
        const DXGI_FORMAT resolved_rtv = ResolveViewFormat(bb_fmt);
        if (pso && rtv_format == resolved_rtv) return true;

        if (!device) {
            if (FAILED(queue->GetDevice(IID_PPV_ARGS(&device))) || !device) {
                failed = true;
                return false;
            }
        }
        if (!srv_heap) {
            D3D12_DESCRIPTOR_HEAP_DESC hd{};
            hd.NumDescriptors = static_cast<UINT>(kRingSize);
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
            "}\n";
        ComPtr<ID3DBlob> vs, ps, err;
        if (FAILED(compile_fn(kHlsl, sizeof(kHlsl) - 1, nullptr, nullptr, nullptr, "vs_main",
                              "vs_5_0", 0, 0, &vs, &err)) ||
            FAILED(compile_fn(kHlsl, sizeof(kHlsl) - 1, nullptr, nullptr, nullptr, "ps_main",
                              "ps_5_0", 0, 0, &ps, &err))) {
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
        rtv_format = resolved_rtv;
        return true;
    }

    void Draw(IDXGISwapChain* sc, ID3D12CommandQueue* queue, ID3D12Resource* ui,
              bool duplicate_left_half) noexcept {
        if (!ui && !duplicate_left_half) return;
        ComPtr<IDXGISwapChain3> sc3;
        if (FAILED(sc->QueryInterface(IID_PPV_ARGS(&sc3))) || !sc3) return;
        const UINT bb_idx = sc3->GetCurrentBackBufferIndex();
        ComPtr<ID3D12Resource> bb;
        if (FAILED(sc3->GetBuffer(bb_idx, IID_PPV_ARGS(&bb))) || !bb) return;

        const D3D12_RESOURCE_DESC bb_desc = bb->GetDesc();
        if (bb_desc.Width < 128 || bb_desc.Height < 64) return;
        if (!EnsureInit(queue, bb_desc.Format)) return;

        if (fence_values[slot] != 0 && fence->GetCompletedValue() < fence_values[slot]) {
            fence->SetEventOnCompletion(fence_values[slot], fence_event);
            WaitForSingleObject(fence_event, 200);
        }
        if (FAILED(allocators[slot]->Reset())) return;
        if (FAILED(cmd_list->Reset(allocators[slot].Get(), pso.Get()))) return;

        const LONG half_w = static_cast<LONG>(bb_desc.Width / 2);
        const LONG full_w = static_cast<LONG>(bb_desc.Width);
        const LONG full_h = static_cast<LONG>(bb_desc.Height);
        D3D12_RESOURCE_STATES bb_state = D3D12_RESOURCE_STATE_PRESENT;

        if (duplicate_left_half && half_w > 0 && full_w > half_w && full_h > 0 &&
            EnsureFlatCopyTex(static_cast<UINT>(half_w), static_cast<UINT>(full_h),
                              bb_desc.Format)) {
            const UINT copy_w = static_cast<UINT>(std::min<LONG>(half_w, full_w - half_w));
            const UINT copy_h = static_cast<UINT>(full_h);

            D3D12_RESOURCE_BARRIER b_to_src{};
            b_to_src.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
            b_to_src.Transition.pResource = bb.Get();
            b_to_src.Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
            b_to_src.Transition.StateBefore = bb_state;
            b_to_src.Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_SOURCE;
            cmd_list->ResourceBarrier(1, &b_to_src);

            D3D12_TEXTURE_COPY_LOCATION dst_tmp{}, src_bb{};
            dst_tmp.pResource = flat_copy_tex.Get();
            dst_tmp.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
            src_bb.pResource = bb.Get();
            src_bb.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
            D3D12_BOX box_l{0U, 0U, 0U, copy_w, copy_h, 1U};
            cmd_list->CopyTextureRegion(&dst_tmp, 0, 0, 0, &src_bb, &box_l);

            D3D12_RESOURCE_BARRIER mid[2]{};
            mid[0].Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
            mid[0].Transition.pResource = bb.Get();
            mid[0].Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
            mid[0].Transition.StateBefore = D3D12_RESOURCE_STATE_COPY_SOURCE;
            mid[0].Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_DEST;
            mid[1].Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
            mid[1].Transition.pResource = flat_copy_tex.Get();
            mid[1].Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
            mid[1].Transition.StateBefore = D3D12_RESOURCE_STATE_COPY_DEST;
            mid[1].Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_SOURCE;
            cmd_list->ResourceBarrier(2, mid);

            D3D12_TEXTURE_COPY_LOCATION dst_bb{}, src_tmp{};
            dst_bb.pResource = bb.Get();
            dst_bb.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
            src_tmp.pResource = flat_copy_tex.Get();
            src_tmp.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
            cmd_list->CopyTextureRegion(&dst_bb, static_cast<UINT>(half_w), 0, 0, &src_tmp,
                                        &box_l);

            D3D12_RESOURCE_BARRIER tmp_back{};
            tmp_back.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
            tmp_back.Transition.pResource = flat_copy_tex.Get();
            tmp_back.Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
            tmp_back.Transition.StateBefore = D3D12_RESOURCE_STATE_COPY_SOURCE;
            tmp_back.Transition.StateAfter = D3D12_RESOURCE_STATE_COPY_DEST;
            cmd_list->ResourceBarrier(1, &tmp_back);
            bb_state = D3D12_RESOURCE_STATE_COPY_DEST;
        }

        if (ui) {
            const D3D12_RESOURCE_DESC ui_desc = ui->GetDesc();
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
            barriers[0].Transition.StateBefore = bb_state;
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

            barriers[0].Transition.StateBefore = D3D12_RESOURCE_STATE_RENDER_TARGET;
            barriers[0].Transition.StateAfter = D3D12_RESOURCE_STATE_PRESENT;
            barriers[1].Transition.StateBefore = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
            barriers[1].Transition.StateAfter = D3D12_RESOURCE_STATE_RENDER_TARGET;
            cmd_list->ResourceBarrier(2, barriers);
            bb_state = D3D12_RESOURCE_STATE_PRESENT;

            if (!logged_draw) {
                logged_draw = true;
                Log("ui: SBS overlay active bb=%llux%u fmt=%u ui=%llux%u fmt=%u",
                    static_cast<unsigned long long>(bb_desc.Width), bb_desc.Height,
                    static_cast<unsigned>(bb_desc.Format),
                    static_cast<unsigned long long>(ui_desc.Width), ui_desc.Height,
                    static_cast<unsigned>(ui_desc.Format));
            }
        } else if (bb_state != D3D12_RESOURCE_STATE_PRESENT) {
            D3D12_RESOURCE_BARRIER b_pres{};
            b_pres.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
            b_pres.Transition.pResource = bb.Get();
            b_pres.Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
            b_pres.Transition.StateBefore = bb_state;
            b_pres.Transition.StateAfter = D3D12_RESOURCE_STATE_PRESENT;
            cmd_list->ResourceBarrier(1, &b_pres);
        }

        if (SUCCEEDED(cmd_list->Close())) {
            ID3D12CommandList* lists[] = {cmd_list.Get()};
            queue->ExecuteCommandLists(1, lists);
            const UINT64 fv = next_fence++;
            if (SUCCEEDED(queue->Signal(fence.Get(), fv))) {
                fence_values[slot] = fv;
            }
            slot = (slot + 1) % kRingSize;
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
    live::Poll();
    PollStereoHotkeys();

    auto& rig = GlobalRig();
    const stereo::StereoParams& params = rig.Params();
    rig.AdvanceFrame();

    DXGI_SWAP_CHAIN_DESC sc_desc{};
    if (SUCCEEDED(swap_chain->GetDesc(&sc_desc))) {
        const UINT w = sc_desc.BufferDesc.Width;
        const UINT h = sc_desc.BufferDesc.Height;
        bool is_sbs = w >= 3200U && h > 0U &&
                      (static_cast<std::uint64_t>(w) * 9ULL >=
                       static_cast<std::uint64_t>(h) * 28ULL);
        if (is_sbs && sc_desc.OutputWindow) {
            MONITORINFO mi{sizeof(mi)};
            if (GetMonitorInfoW(
                    MonitorFromWindow(sc_desc.OutputWindow, MONITOR_DEFAULTTONEAREST), &mi)) {
                const LONG mw = mi.rcMonitor.right - mi.rcMonitor.left;
                const LONG mh = mi.rcMonitor.bottom - mi.rcMonitor.top;
                if (mw > 0 && mh > 0) {
                    is_sbs = (mw * 9L >= mh * 28L);
                }
            }
        }
        g_swapchain_full_sbs.store(is_sbs, std::memory_order_release);
    }

    const std::uint64_t n = g_present_frames.fetch_add(1, std::memory_order_relaxed) + 1;
    if (n == 1) {
        const SbsEyeViewport left_vp = MakeEyeViewport(stereo::Eye::Left, params);
        const SbsEyeViewport right_vp = MakeEyeViewport(stereo::Eye::Right, params);
        Log("dxgi: first Present backbuffer=%ux%u fmt=%u mode=%s "
            "L=[%.0f..%.0f) R=[%.0f..%.0f)",
            sc_desc.BufferDesc.Width,
            sc_desc.BufferDesc.Height,
            static_cast<unsigned>(sc_desc.BufferDesc.Format),
            stereo::DebugViewModeName(rig.Mode()),
            left_vp.viewport.TopLeftX,
            left_vp.viewport.TopLeftX + left_vp.viewport.Width,
            right_vp.viewport.TopLeftX,
            right_vp.viewport.TopLeftX + right_vp.viewport.Width);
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

    const bool dual = TwoViewsActive();
    const bool flat_sbs = !dual && FlatOnFullSbsActive();
    if ((flags & DXGI_PRESENT_TEST) == 0 && (dual || flat_sbs)) {
        ID3D12Resource* const ui = g_ui_res.load(std::memory_order_acquire);
        if (g_cmd_queue && (ui || flat_sbs)) {
            g_ui_pass.Draw(swap_chain, g_cmd_queue.Get(), ui, flat_sbs);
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

bool SwapchainIsFullSbs() noexcept {
    return g_swapchain_full_sbs.load(std::memory_order_acquire);
}

void PollStereoHotkeys() {
    const bool f8_down = (GetAsyncKeyState(VK_F8) & 0x8000) != 0;
    if (f8_down && !g_prev_f8_down) {
        const stereo::DebugViewMode next = GlobalRig().ToggleF8StereoSbs();
        live::OnHotkeyStereoToggle(next == stereo::DebugViewMode::StereoSbs);
        Log("hotkey: VK_F8 -> camera mode = %s (submission=dual)",
            stereo::DebugViewModeName(next));
    }
    g_prev_f8_down = f8_down;

    const bool f9_down = (GetAsyncKeyState(VK_F9) & 0x8000) != 0;
    if (f9_down && !g_prev_f9_down) {
        const stereo::DebugViewMode next = GlobalRig().CycleF9DebugShift();
        Log("hotkey: VK_F9 -> camera mode = %s (ipd_mm=%.2f, convergence_m=%.2f)",
            stereo::DebugViewModeName(next),
            GlobalRig().Params().ipd_mm,
            GlobalRig().Params().convergence_m);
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
