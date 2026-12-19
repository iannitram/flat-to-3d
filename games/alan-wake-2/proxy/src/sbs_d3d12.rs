//! Minimal raw Direct3D 12 COM Full-SBS Left-Eye capture and `Present` blit pass (`W4`, `#300`).
//!
//! Renders zero alternate-eye frames (ruling 78): both `Eye::Left` and `Eye::Right` render inside
//! the same frame into Northlight's `1920x1080` `m_pCreatedColorTarget` (`R11G11B10_FLOAT`).
//! Immediately after `Eye::Left` finishes, [`capture_left_eye`] records a GPU-only `CopyResource`
//! on Northlight's active `ID3D12GraphicsCommandList` into a private default-heap texture. After
//! `Eye::Right` and `endOfFrame` populate the right half `[1920..3840)` of the `3840x1080`
//! swapchain backbuffer, [`composite_left_eye`] blits the captured left eye into `[0..1920)` on
//! Northlight's active command list right before `Present`.

#![allow(non_snake_case)]

use std::ffi::c_void;
use std::ptr;
use std::sync::Mutex;

use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};

use crate::win_proxy::log_line;

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const IID_ID3D12_DEVICE: Guid = Guid {
    data1: 0x1898_19f1,
    data2: 0x1db6,
    data3: 0x4b57,
    data4: [0xbe, 0x54, 0x18, 0x21, 0x33, 0x9b, 0x85, 0xf7],
};
const IID_ID3D12_RESOURCE: Guid = Guid {
    data1: 0x6964_42be,
    data2: 0xa72e,
    data3: 0x4059,
    data4: [0xbc, 0x79, 0x5b, 0x5c, 0x98, 0x04, 0x0f, 0xad],
};
const IID_ID3D12_DESCRIPTOR_HEAP: Guid = Guid {
    data1: 0x8efb_471d,
    data2: 0x616c,
    data3: 0x4f49,
    data4: [0x90, 0xf7, 0x12, 0x7b, 0xb7, 0x63, 0xfa, 0x51],
};
const IID_ID3D12_ROOT_SIGNATURE: Guid = Guid {
    data1: 0xc54a_6b66,
    data2: 0x72df,
    data3: 0x4ee8,
    data4: [0x8b, 0xe5, 0xa9, 0x46, 0xa1, 0x42, 0x92, 0x14],
};
const IID_ID3D12_PIPELINE_STATE: Guid = Guid {
    data1: 0x765a_30f3,
    data2: 0xf624,
    data3: 0x4c6f,
    data4: [0xa8, 0x28, 0xac, 0xe9, 0x48, 0x62, 0x24, 0x45],
};

const D3D12_RESOURCE_STATE_RENDER_TARGET: u32 = 0x4;
const D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE: u32 = 0x80;
const D3D12_RESOURCE_STATE_COPY_DEST: u32 = 0x400;
const D3D12_RESOURCE_STATE_COPY_SOURCE: u32 = 0x800;
const D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES: u32 = 0xFFFF_FFFF;

const D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV: u32 = 0;
const D3D12_DESCRIPTOR_HEAP_TYPE_RTV: u32 = 2;
const D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12HeapProperties {
    typ: u32,
    cpu_page_property: u32,
    memory_pool_preference: u32,
    creation_node_mask: u32,
    visible_node_mask: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3d12ResourceDesc {
    pub dimension: u32,
    pub alignment: u64,
    pub width: u64,
    pub height: u32,
    pub depth_or_array_size: u16,
    pub mip_levels: u16,
    pub format: u32,
    pub sample_count: u32,
    pub sample_quality: u32,
    pub layout: u32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12ResourceTransitionBarrier {
    resource: *mut c_void,
    subresource: u32,
    state_before: u32,
    state_after: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12ResourceBarrier {
    typ: u32,
    flags: u32,
    transition: D3d12ResourceTransitionBarrier,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12DescriptorHeapDesc {
    typ: u32,
    num_descriptors: u32,
    flags: u32,
    node_mask: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12Viewport {
    top_left_x: f32,
    top_left_y: f32,
    width: f32,
    height: f32,
    min_depth: f32,
    max_depth: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12DescriptorRange {
    range_type: u32,
    num_descriptors: u32,
    base_shader_register: u32,
    register_space: u32,
    offset_in_descriptors_from_table_start: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12RootParameter {
    parameter_type: u32,
    _pad0: u32,
    // Union: either { num_ranges: u32, _pad: u32, p_ranges: *const _ } (table)
    // or { shader_reg: u32, reg_space: u32, num_32bit_values: u32, _pad: u32 } (constants)
    u0: u64,
    u1: u64,
    shader_visibility: u32,
    _pad1: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12StaticSamplerDesc {
    filter: u32,
    address_u: u32,
    address_v: u32,
    address_w: u32,
    mip_lod_bias: f32,
    max_anisotropy: u32,
    comparison_func: u32,
    border_color: u32,
    min_lod: f32,
    max_lod: f32,
    shader_register: u32,
    register_space: u32,
    shader_visibility: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12RootSignatureDesc {
    num_parameters: u32,
    p_parameters: *const D3d12RootParameter,
    num_static_samplers: u32,
    p_static_samplers: *const D3d12StaticSamplerDesc,
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12ShaderBytecode {
    bytecode: *const c_void,
    byte_length: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12StreamOutputDesc {
    so_decl: *const c_void,
    num_entries: u32,
    buffer_strides: *const u32,
    num_strides: u32,
    rasterized_stream: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12RenderTargetBlendDesc {
    blend_enable: i32,
    logic_op_enable: i32,
    src_blend: u32,
    dest_blend: u32,
    blend_op: u32,
    src_blend_alpha: u32,
    dest_blend_alpha: u32,
    blend_op_alpha: u32,
    logic_op: u32,
    render_target_write_mask: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12BlendDesc {
    alpha_to_coverage_enable: i32,
    independent_blend_enable: i32,
    render_target: [D3d12RenderTargetBlendDesc; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12RasterizerDesc {
    fill_mode: u32,
    cull_mode: u32,
    front_counter_clockwise: i32,
    depth_bias: i32,
    depth_bias_clamp: f32,
    slope_scaled_depth_bias: f32,
    depth_clip_enable: i32,
    multisample_enable: i32,
    antialiased_line_enable: i32,
    forced_sample_count: u32,
    conservative_raster: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12DepthStencilOpDesc {
    fail_op: u32,
    depth_fail_op: u32,
    pass_op: u32,
    func: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12DepthStencilDesc {
    depth_enable: i32,
    depth_write_mask: u32,
    depth_func: u32,
    stencil_enable: i32,
    stencil_read_mask: u8,
    stencil_write_mask: u8,
    front_face: D3d12DepthStencilOpDesc,
    back_face: D3d12DepthStencilOpDesc,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12InputLayoutDesc {
    elements: *const c_void,
    num_elements: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12SampleDesc {
    count: u32,
    quality: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12CachedPso {
    blob: *const c_void,
    size: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d12GraphicsPipelineStateDesc {
    root_signature: *mut c_void,
    vs: D3d12ShaderBytecode,
    ps: D3d12ShaderBytecode,
    ds: D3d12ShaderBytecode,
    hs: D3d12ShaderBytecode,
    gs: D3d12ShaderBytecode,
    stream_output: D3d12StreamOutputDesc,
    blend_state: D3d12BlendDesc,
    sample_mask: u32,
    rasterizer_state: D3d12RasterizerDesc,
    depth_stencil_state: D3d12DepthStencilDesc,
    input_layout: D3d12InputLayoutDesc,
    ib_strip_cut_value: u32,
    primitive_topology_type: u32,
    num_render_targets: u32,
    rtv_formats: [u32; 8],
    dsv_format: u32,
    sample_desc: D3d12SampleDesc,
    node_mask: u32,
    cached_pso: D3d12CachedPso,
    flags: u32,
}

const _: () = assert!(std::mem::size_of::<D3d12GraphicsPipelineStateDesc>() == 0x290);

const BLIT_HLSL: &[u8] = b"\
Texture2D srcTex : register(t0);\n\
SamplerState smp : register(s0);\n\
cbuffer Params : register(b0) { float inv_gamma; };\n\
struct VSOut { float4 pos : SV_Position; float2 uv : TEXCOORD0; };\n\
VSOut VSMain(uint id : SV_VertexID) {\n\
    VSOut o;\n\
    o.uv = float2((id << 1) & 2, id & 2);\n\
    o.pos = float4(o.uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);\n\
    return o;\n\
}\n\
float3 linear_to_srgb(float3 c) {\n\
    float3 lo = c * 12.92;\n\
    float3 hi = 1.055 * pow(max(c, 1e-10), 1.0 / 2.4) - 0.055;\n\
    return (c <= 0.0031308) ? lo : hi;\n\
}\n\
float4 PSMain(VSOut i) : SV_Target {\n\
    float3 c = max(srcTex.Sample(smp, i.uv).rgb, 0.0);\n\
    if (inv_gamma < 0.0) { c = linear_to_srgb(c); }\n\
    else if (inv_gamma > 0.0) { c = pow(c, inv_gamma); }\n\
    return float4(c, 1.0);\n\
}\n\0";

unsafe fn com_release(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }
    let vtbl = *(obj.cast::<*const usize>());
    type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
    let f: ReleaseFn = std::mem::transmute(*vtbl.add(2));
    let _ = f(obj);
}

unsafe fn blob_ptr_and_len(blob: *mut c_void) -> (*const c_void, usize) {
    let vtbl = *(blob.cast::<*const usize>());
    type GetPtrFn = unsafe extern "system" fn(*mut c_void) -> *const c_void;
    type GetSizeFn = unsafe extern "system" fn(*mut c_void) -> usize;
    let get_ptr: GetPtrFn = std::mem::transmute(*vtbl.add(3));
    let get_size: GetSizeFn = std::mem::transmute(*vtbl.add(4));
    (get_ptr(blob), get_size(blob))
}

unsafe fn resource_get_desc(res: *mut c_void) -> Option<D3d12ResourceDesc> {
    if res.is_null() {
        return None;
    }
    let vtbl = *(res.cast::<*const usize>());
    if vtbl.is_null() {
        return None;
    }
    type GetDescFn =
        unsafe extern "system" fn(*mut c_void, *mut D3d12ResourceDesc) -> *mut D3d12ResourceDesc;
    let f: GetDescFn = std::mem::transmute(*vtbl.add(10));
    let mut desc: D3d12ResourceDesc = std::mem::zeroed();
    let _ = f(res, &mut desc);
    Some(desc)
}

unsafe fn resource_get_device(res: *mut c_void) -> *mut c_void {
    if res.is_null() {
        return ptr::null_mut();
    }
    let vtbl = *(res.cast::<*const usize>());
    type GetDeviceFn = unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32;
    let f: GetDeviceFn = std::mem::transmute(*vtbl.add(7));
    let mut dev = ptr::null_mut();
    if f(res, &IID_ID3D12_DEVICE, &mut dev) >= 0 {
        dev
    } else {
        ptr::null_mut()
    }
}

unsafe fn heap_cpu_start(heap: *mut c_void) -> usize {
    let vtbl = *(heap.cast::<*const usize>());
    type FnTy = unsafe extern "system" fn(*mut c_void, *mut usize) -> *mut usize;
    let f: FnTy = std::mem::transmute(*vtbl.add(9));
    let mut handle = 0usize;
    let _ = f(heap, &mut handle);
    handle
}

unsafe fn heap_gpu_start(heap: *mut c_void) -> u64 {
    let vtbl = *(heap.cast::<*const usize>());
    type FnTy = unsafe extern "system" fn(*mut c_void, *mut u64) -> *mut u64;
    let f: FnTy = std::mem::transmute(*vtbl.add(10));
    let mut handle = 0u64;
    let _ = f(heap, &mut handle);
    handle
}

unsafe fn cmd_barrier(cmd_list: *mut c_void, barriers: &[D3d12ResourceBarrier]) {
    let vtbl = *(cmd_list.cast::<*const usize>());
    type FnTy = unsafe extern "system" fn(*mut c_void, u32, *const D3d12ResourceBarrier);
    let f: FnTy = std::mem::transmute(*vtbl.add(26));
    f(cmd_list, barriers.len() as u32, barriers.as_ptr());
}

unsafe fn cmd_copy_resource(cmd_list: *mut c_void, dst: *mut c_void, src: *mut c_void) {
    let vtbl = *(cmd_list.cast::<*const usize>());
    type FnTy = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void);
    let f: FnTy = std::mem::transmute(*vtbl.add(17));
    f(cmd_list, dst, src);
}

fn make_transition(res: *mut c_void, before: u32, after: u32) -> D3d12ResourceBarrier {
    D3d12ResourceBarrier {
        typ: 0,
        flags: 0,
        transition: D3d12ResourceTransitionBarrier {
            resource: res,
            subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
            state_before: before,
            state_after: after,
        },
    }
}

struct SbsGpuState {
    device: usize,
    left_tex: usize,
    left_w: u64,
    left_h: u32,
    left_fmt: u32,
    right_tex: usize,
    right_w: u64,
    right_h: u32,
    right_fmt: u32,
    srv_heap: usize,
    rtv_heap: usize,
    rtv_inc: u32,
    rtv_cache: [usize; 4],
    root_sig: usize,
    pso: usize,
    pso_rtv_fmt: u32,
    failed: bool,
    logged_ready: bool,
}

impl SbsGpuState {
    const fn new() -> Self {
        Self {
            device: 0,
            left_tex: 0,
            left_w: 0,
            left_h: 0,
            left_fmt: 0,
            right_tex: 0,
            right_w: 0,
            right_h: 0,
            right_fmt: 0,
            srv_heap: 0,
            rtv_heap: 0,
            rtv_inc: 0,
            rtv_cache: [0; 4],
            root_sig: 0,
            pso: 0,
            pso_rtv_fmt: 0,
            failed: false,
            logged_ready: false,
        }
    }

    unsafe fn ensure_left_tex(&mut self, dev: *mut c_void, w: u64, h: u32, fmt: u32) -> bool {
        if self.left_tex != 0 && self.left_w == w && self.left_h == h && self.left_fmt == fmt {
            return true;
        }
        let vtbl = *(dev.cast::<*const usize>());

        // Create shader-visible SRV heap once.
        if self.srv_heap == 0 {
            let desc = D3d12DescriptorHeapDesc {
                typ: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                num_descriptors: 1,
                flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                node_mask: 0,
            };
            type CreateHeapFn = unsafe extern "system" fn(
                *mut c_void,
                *const D3d12DescriptorHeapDesc,
                *const Guid,
                *mut *mut c_void,
            ) -> i32;
            let create_heap: CreateHeapFn = std::mem::transmute(*vtbl.add(14));
            let mut heap = ptr::null_mut();
            let hr = create_heap(dev, &desc, &IID_ID3D12_DESCRIPTOR_HEAP, &mut heap);
            if hr < 0 || heap.is_null() {
                log_line(&format!(
                    "flat3d-aw2-proxy: sbs CreateDescriptorHeap(SRV) failed hr=0x{hr:08x}"
                ));
                self.failed = true;
                return false;
            }
            self.srv_heap = heap as usize;
        }

        if self.left_tex != 0 {
            com_release(self.left_tex as *mut c_void);
            self.left_tex = 0;
        }

        let heap_props = D3d12HeapProperties {
            typ: 1, // DEFAULT
            cpu_page_property: 0,
            memory_pool_preference: 0,
            creation_node_mask: 1,
            visible_node_mask: 1,
        };
        let res_desc = D3d12ResourceDesc {
            dimension: 3, // TEXTURE2D
            alignment: 0,
            width: w,
            height: h,
            depth_or_array_size: 1,
            mip_levels: 1,
            format: fmt,
            sample_count: 1,
            sample_quality: 0,
            layout: 0,
            flags: 0,
        };
        type CreateCommittedFn = unsafe extern "system" fn(
            *mut c_void,
            *const D3d12HeapProperties,
            u32,
            *const D3d12ResourceDesc,
            u32,
            *const c_void,
            *const Guid,
            *mut *mut c_void,
        ) -> i32;
        let create_res: CreateCommittedFn = std::mem::transmute(*vtbl.add(27));
        let mut tex = ptr::null_mut();
        let hr = create_res(
            dev,
            &heap_props,
            0,
            &res_desc,
            D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
            ptr::null(),
            &IID_ID3D12_RESOURCE,
            &mut tex,
        );
        if hr < 0 || tex.is_null() {
            log_line(&format!(
                "flat3d-aw2-proxy: sbs CreateCommittedResource({w}x{h} fmt={fmt}) failed hr=0x{hr:08x}"
            ));
            self.failed = true;
            return false;
        }

        // Bind default SRV into slot 0 of srv_heap.
        let srv_cpu = heap_cpu_start(self.srv_heap as *mut c_void);
        type CreateSrvFn =
            unsafe extern "system" fn(*mut c_void, *mut c_void, *const c_void, usize);
        let create_srv: CreateSrvFn = std::mem::transmute(*vtbl.add(18));
        create_srv(dev, tex, ptr::null(), srv_cpu);

        self.left_tex = tex as usize;
        self.left_w = w;
        self.left_h = h;
        self.left_fmt = fmt;
        log_line(&format!(
            "flat3d-aw2-proxy: sbs allocated left_eye_tex 0x{:x} ({w}x{h} fmt={fmt})",
            self.left_tex
        ));
        true
    }

    unsafe fn ensure_right_tex(&mut self, dev: *mut c_void, w: u64, h: u32, fmt: u32) -> bool {
        if self.right_tex != 0 && self.right_w == w && self.right_h == h && self.right_fmt == fmt {
            return true;
        }
        let vtbl = *(dev.cast::<*const usize>());
        if self.right_tex != 0 {
            com_release(self.right_tex as *mut c_void);
            self.right_tex = 0;
        }
        let heap_props = D3d12HeapProperties {
            typ: 1, // DEFAULT
            cpu_page_property: 0,
            memory_pool_preference: 0,
            creation_node_mask: 1,
            visible_node_mask: 1,
        };
        let res_desc = D3d12ResourceDesc {
            dimension: 3, // TEXTURE2D
            alignment: 0,
            width: w,
            height: h,
            depth_or_array_size: 1,
            mip_levels: 1,
            format: fmt,
            sample_count: 1,
            sample_quality: 0,
            layout: 0,
            flags: 0,
        };
        type CreateCommittedFn = unsafe extern "system" fn(
            *mut c_void,
            *const D3d12HeapProperties,
            u32,
            *const D3d12ResourceDesc,
            u32,
            *const c_void,
            *const Guid,
            *mut *mut c_void,
        ) -> i32;
        let create_res: CreateCommittedFn = std::mem::transmute(*vtbl.add(27));
        let mut tex = ptr::null_mut();
        let hr = create_res(
            dev,
            &heap_props,
            0,
            &res_desc,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
            ptr::null(),
            &IID_ID3D12_RESOURCE,
            &mut tex,
        );
        if hr < 0 || tex.is_null() {
            log_line(&format!(
                "flat3d-aw2-proxy: sbs CreateCommittedResource(right {w}x{h} fmt={fmt}) failed hr=0x{hr:08x}"
            ));
            self.failed = true;
            return false;
        }
        self.right_tex = tex as usize;
        self.right_w = w;
        self.right_h = h;
        self.right_fmt = fmt;
        log_line(&format!(
            "flat3d-aw2-proxy: sbs allocated right_eye_tex 0x{:x} ({w}x{h} fmt={fmt})",
            self.right_tex
        ));
        true
    }

    unsafe fn ensure_pipeline(&mut self, dev: *mut c_void, rtv_fmt: u32) -> bool {
        if self.pso != 0 && self.pso_rtv_fmt == rtv_fmt {
            return true;
        }
        let vtbl = *(dev.cast::<*const usize>());

        // RTV heap (4 slots)
        if self.rtv_heap == 0 {
            let desc = D3d12DescriptorHeapDesc {
                typ: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                num_descriptors: 4,
                flags: 0,
                node_mask: 0,
            };
            type CreateHeapFn = unsafe extern "system" fn(
                *mut c_void,
                *const D3d12DescriptorHeapDesc,
                *const Guid,
                *mut *mut c_void,
            ) -> i32;
            let create_heap: CreateHeapFn = std::mem::transmute(*vtbl.add(14));
            let mut heap = ptr::null_mut();
            let hr = create_heap(dev, &desc, &IID_ID3D12_DESCRIPTOR_HEAP, &mut heap);
            if hr < 0 || heap.is_null() {
                log_line(&format!(
                    "flat3d-aw2-proxy: sbs CreateDescriptorHeap(RTV) failed hr=0x{hr:08x}"
                ));
                self.failed = true;
                return false;
            }
            type GetIncFn = unsafe extern "system" fn(*mut c_void, u32) -> u32;
            let get_inc: GetIncFn = std::mem::transmute(*vtbl.add(15));
            self.rtv_inc = get_inc(dev, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
            self.rtv_heap = heap as usize;
        }

        // Root signature: param 0 = SRV table (t0), param 1 = 1 root constant (b0), static linear clamp sampler (s0).
        if self.root_sig == 0 {
            let d3d12_name: Vec<u16> = "d3d12.dll\0".encode_utf16().collect();
            let d3d12_mod = GetModuleHandleW(d3d12_name.as_ptr());
            if d3d12_mod.is_null() {
                log_line("flat3d-aw2-proxy: sbs d3d12.dll not loaded");
                self.failed = true;
                return false;
            }
            let Some(ser_fn) =
                GetProcAddress(d3d12_mod, c"D3D12SerializeRootSignature".as_ptr().cast())
            else {
                log_line("flat3d-aw2-proxy: sbs D3D12SerializeRootSignature missing");
                self.failed = true;
                return false;
            };
            type SerializeRsFn = unsafe extern "system" fn(
                *const D3d12RootSignatureDesc,
                u32,
                *mut *mut c_void,
                *mut *mut c_void,
            ) -> i32;
            let serialize_rs: SerializeRsFn = std::mem::transmute(ser_fn);

            let range = D3d12DescriptorRange {
                range_type: 0, // SRV
                num_descriptors: 1,
                base_shader_register: 0,
                register_space: 0,
                offset_in_descriptors_from_table_start: 0,
            };
            let params = [
                D3d12RootParameter {
                    parameter_type: 0, // DESCRIPTOR_TABLE
                    _pad0: 0,
                    u0: 1, // NumDescriptorRanges = 1
                    u1: (&range as *const D3d12DescriptorRange) as u64,
                    shader_visibility: 5, // PIXEL
                    _pad1: 0,
                },
                D3d12RootParameter {
                    parameter_type: 1, // 32BIT_CONSTANTS
                    _pad0: 0,
                    u0: 0,                // ShaderRegister = 0 (b0), RegisterSpace = 0
                    u1: 1,                // Num32BitValues = 1
                    shader_visibility: 5, // PIXEL
                    _pad1: 0,
                },
            ];
            let sampler = D3d12StaticSamplerDesc {
                filter: 0x15, // MIN_MAG_MIP_LINEAR
                address_u: 3, // CLAMP
                address_v: 3,
                address_w: 3,
                mip_lod_bias: 0.0,
                max_anisotropy: 1,
                comparison_func: 1, // NEVER
                border_color: 0,
                min_lod: 0.0,
                max_lod: f32::MAX,
                shader_register: 0,
                register_space: 0,
                shader_visibility: 5, // PIXEL
            };
            let rs_desc = D3d12RootSignatureDesc {
                num_parameters: params.len() as u32,
                p_parameters: params.as_ptr(),
                num_static_samplers: 1,
                p_static_samplers: &sampler,
                flags: 0,
            };
            let mut sig_blob = ptr::null_mut();
            let mut err_blob = ptr::null_mut();
            let hr = serialize_rs(&rs_desc, 1, &mut sig_blob, &mut err_blob);
            if !err_blob.is_null() {
                com_release(err_blob);
            }
            if hr < 0 || sig_blob.is_null() {
                log_line(&format!(
                    "flat3d-aw2-proxy: sbs D3D12SerializeRootSignature failed hr=0x{hr:08x}"
                ));
                self.failed = true;
                return false;
            }
            let (sig_ptr, sig_len) = blob_ptr_and_len(sig_blob);
            type CreateRsFn = unsafe extern "system" fn(
                *mut c_void,
                u32,
                *const c_void,
                usize,
                *const Guid,
                *mut *mut c_void,
            ) -> i32;
            let create_rs: CreateRsFn = std::mem::transmute(*vtbl.add(16));
            let mut rs = ptr::null_mut();
            let hr2 = create_rs(
                dev,
                0,
                sig_ptr,
                sig_len,
                &IID_ID3D12_ROOT_SIGNATURE,
                &mut rs,
            );
            com_release(sig_blob);
            if hr2 < 0 || rs.is_null() {
                log_line(&format!(
                    "flat3d-aw2-proxy: sbs CreateRootSignature failed hr=0x{hr2:08x}"
                ));
                self.failed = true;
                return false;
            }
            self.root_sig = rs as usize;
        }

        // Compile VS and PS using d3dcompiler_47.dll!D3DCompile.
        let dc_name: Vec<u16> = "d3dcompiler_47.dll\0".encode_utf16().collect();
        let mut dc_mod = GetModuleHandleW(dc_name.as_ptr());
        if dc_mod.is_null() {
            dc_mod = LoadLibraryW(dc_name.as_ptr());
        }
        if dc_mod.is_null() {
            log_line("flat3d-aw2-proxy: sbs d3dcompiler_47.dll unavailable");
            self.failed = true;
            return false;
        }
        let Some(comp_fn) = GetProcAddress(dc_mod, c"D3DCompile".as_ptr().cast()) else {
            log_line("flat3d-aw2-proxy: sbs D3DCompile missing");
            self.failed = true;
            return false;
        };
        type D3dCompileFn = unsafe extern "system" fn(
            *const c_void,
            usize,
            *const u8,
            *const c_void,
            *const c_void,
            *const u8,
            *const u8,
            u32,
            u32,
            *mut *mut c_void,
            *mut *mut c_void,
        ) -> i32;
        let d3d_compile: D3dCompileFn = std::mem::transmute(comp_fn);

        let mut vs_blob = ptr::null_mut();
        let mut ps_blob = ptr::null_mut();
        let mut err_blob = ptr::null_mut();
        let hr_vs = d3d_compile(
            BLIT_HLSL.as_ptr().cast(),
            BLIT_HLSL.len() - 1,
            ptr::null(),
            ptr::null(),
            ptr::null(),
            c"VSMain".as_ptr().cast(),
            c"vs_5_0".as_ptr().cast(),
            0,
            0,
            &mut vs_blob,
            &mut err_blob,
        );
        if !err_blob.is_null() {
            com_release(err_blob);
            err_blob = ptr::null_mut();
        }
        if hr_vs < 0 || vs_blob.is_null() {
            log_line(&format!(
                "flat3d-aw2-proxy: sbs D3DCompile(VS) failed hr=0x{hr_vs:08x}"
            ));
            self.failed = true;
            return false;
        }

        let hr_ps = d3d_compile(
            BLIT_HLSL.as_ptr().cast(),
            BLIT_HLSL.len() - 1,
            ptr::null(),
            ptr::null(),
            ptr::null(),
            c"PSMain".as_ptr().cast(),
            c"ps_5_0".as_ptr().cast(),
            0,
            0,
            &mut ps_blob,
            &mut err_blob,
        );
        if !err_blob.is_null() {
            com_release(err_blob);
        }
        if hr_ps < 0 || ps_blob.is_null() {
            com_release(vs_blob);
            log_line(&format!(
                "flat3d-aw2-proxy: sbs D3DCompile(PS) failed hr=0x{hr_ps:08x}"
            ));
            self.failed = true;
            return false;
        }

        let (vs_ptr, vs_len) = blob_ptr_and_len(vs_blob);
        let (ps_ptr, ps_len) = blob_ptr_and_len(ps_blob);

        let mut pso_desc: D3d12GraphicsPipelineStateDesc = std::mem::zeroed();
        pso_desc.root_signature = self.root_sig as *mut c_void;
        pso_desc.vs = D3d12ShaderBytecode {
            bytecode: vs_ptr,
            byte_length: vs_len,
        };
        pso_desc.ps = D3d12ShaderBytecode {
            bytecode: ps_ptr,
            byte_length: ps_len,
        };
        pso_desc.blend_state.render_target[0] = D3d12RenderTargetBlendDesc {
            blend_enable: 0,
            logic_op_enable: 0,
            src_blend: 2,        // ONE
            dest_blend: 1,       // ZERO
            blend_op: 1,         // ADD
            src_blend_alpha: 2,  // ONE
            dest_blend_alpha: 1, // ZERO
            blend_op_alpha: 1,   // ADD
            logic_op: 4,         // NOOP
            render_target_write_mask: 0x0F,
        };
        pso_desc.sample_mask = u32::MAX;
        pso_desc.rasterizer_state = D3d12RasterizerDesc {
            fill_mode: 3, // SOLID
            cull_mode: 1, // NONE
            front_counter_clockwise: 0,
            depth_bias: 0,
            depth_bias_clamp: 0.0,
            slope_scaled_depth_bias: 0.0,
            depth_clip_enable: 1,
            multisample_enable: 0,
            antialiased_line_enable: 0,
            forced_sample_count: 0,
            conservative_raster: 0,
        };
        pso_desc.primitive_topology_type = 3; // TRIANGLE
        pso_desc.num_render_targets = 1;
        pso_desc.rtv_formats[0] = rtv_fmt;
        pso_desc.sample_desc = D3d12SampleDesc {
            count: 1,
            quality: 0,
        };

        type CreatePsoFn = unsafe extern "system" fn(
            *mut c_void,
            *const D3d12GraphicsPipelineStateDesc,
            *const Guid,
            *mut *mut c_void,
        ) -> i32;
        let create_pso: CreatePsoFn = std::mem::transmute(*vtbl.add(10));
        let mut pso = ptr::null_mut();
        let hr_pso = create_pso(dev, &pso_desc, &IID_ID3D12_PIPELINE_STATE, &mut pso);
        com_release(vs_blob);
        com_release(ps_blob);
        if hr_pso < 0 || pso.is_null() {
            log_line(&format!(
                "flat3d-aw2-proxy: sbs CreateGraphicsPipelineState(rtv_fmt={rtv_fmt}) failed hr=0x{hr_pso:08x}"
            ));
            self.failed = true;
            return false;
        }
        if self.pso != 0 {
            com_release(self.pso as *mut c_void);
        }
        self.pso = pso as usize;
        self.pso_rtv_fmt = rtv_fmt;
        true
    }

    unsafe fn rtv_for_backbuffer(
        &mut self,
        dev: *mut c_void,
        bb_res: *mut c_void,
    ) -> Option<usize> {
        let bb_addr = bb_res as usize;
        let base = heap_cpu_start(self.rtv_heap as *mut c_void);
        for (i, slot) in self.rtv_cache.iter().enumerate() {
            if *slot == bb_addr {
                return Some(base + i * (self.rtv_inc as usize));
            }
        }
        let slot_idx = self.rtv_cache.iter().position(|&s| s == 0).unwrap_or(0);
        let handle = base + slot_idx * (self.rtv_inc as usize);
        let vtbl = *(dev.cast::<*const usize>());
        type CreateRtvFn =
            unsafe extern "system" fn(*mut c_void, *mut c_void, *const c_void, usize);
        let create_rtv: CreateRtvFn = std::mem::transmute(*vtbl.add(20));
        create_rtv(dev, bb_res, ptr::null(), handle);
        self.rtv_cache[slot_idx] = bb_addr;
        Some(handle)
    }
}

static GPU_STATE: Mutex<SbsGpuState> = Mutex::new(SbsGpuState::new());

/// Copies Northlight's finished `Eye::Left` `m_pCreatedColorTarget` (`created_res`, currently in
/// `src_state`) into our private GPU texture on `cmd_list`.
pub unsafe fn capture_left_eye(
    cmd_list: *mut c_void,
    created_res: *mut c_void,
    src_state: u32,
) -> bool {
    if cmd_list.is_null() || created_res.is_null() {
        return false;
    }
    let Ok(mut st) = GPU_STATE.lock() else {
        return false;
    };
    if st.failed {
        return false;
    }
    let Some(desc) = resource_get_desc(created_res) else {
        return false;
    };
    if desc.width == 0 || desc.height == 0 {
        return false;
    }
    if st.device == 0 {
        let dev = resource_get_device(created_res);
        if dev.is_null() {
            log_line("flat3d-aw2-proxy: sbs GetDevice(created_res) failed");
            st.failed = true;
            return false;
        }
        st.device = dev as usize;
    }
    let dev = st.device as *mut c_void;
    if !st.ensure_left_tex(dev, desc.width, desc.height, desc.format) {
        return false;
    }
    let dst = st.left_tex as *mut c_void;

    let mut pre = [
        make_transition(created_res, src_state, D3D12_RESOURCE_STATE_COPY_SOURCE),
        make_transition(
            dst,
            D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
            D3D12_RESOURCE_STATE_COPY_DEST,
        ),
    ];
    if src_state == D3D12_RESOURCE_STATE_COPY_SOURCE {
        cmd_barrier(cmd_list, &pre[1..2]);
    } else {
        cmd_barrier(cmd_list, &pre);
    }
    cmd_copy_resource(cmd_list, dst, created_res);
    pre[0] = make_transition(created_res, D3D12_RESOURCE_STATE_COPY_SOURCE, src_state);
    pre[1] = make_transition(
        dst,
        D3D12_RESOURCE_STATE_COPY_DEST,
        D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
    );
    if src_state == D3D12_RESOURCE_STATE_COPY_SOURCE {
        cmd_barrier(cmd_list, &pre[1..2]);
    } else {
        cmd_barrier(cmd_list, &pre);
    }
    true
}

/// Before the Left-eye HUD pass (`#301`): saves `Eye::Right` from `created_res` into `right_tex`
/// and copies `left_tex` (`Eye::Left`, clean) into `created_res` so `renderHUD` draws the `0 px`
/// disparity HUD directly onto `Eye::Left`.
pub unsafe fn swap_in_left_eye_for_hud(
    cmd_list: *mut c_void,
    created_res: *mut c_void,
    src_state: u32,
) -> bool {
    if cmd_list.is_null() || created_res.is_null() {
        return false;
    }
    let Ok(mut st) = GPU_STATE.lock() else {
        return false;
    };
    if st.failed || st.device == 0 || st.left_tex == 0 {
        return false;
    }
    let Some(desc) = resource_get_desc(created_res) else {
        return false;
    };
    if desc.width != st.left_w || desc.height != st.left_h || desc.format != st.left_fmt {
        return false;
    }
    let dev = st.device as *mut c_void;
    if !st.ensure_right_tex(dev, desc.width, desc.height, desc.format) {
        return false;
    }
    let left = st.left_tex as *mut c_void;
    let right = st.right_tex as *mut c_void;

    // 1. Save Eye::Right (`created_res` -> `right`).
    let mut b1 = [
        make_transition(created_res, src_state, D3D12_RESOURCE_STATE_COPY_SOURCE),
        make_transition(
            right,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
            D3D12_RESOURCE_STATE_COPY_DEST,
        ),
    ];
    if src_state == D3D12_RESOURCE_STATE_COPY_SOURCE {
        cmd_barrier(cmd_list, &b1[1..2]);
    } else {
        cmd_barrier(cmd_list, &b1);
    }
    cmd_copy_resource(cmd_list, right, created_res);

    // 2. Copy Eye::Left (`left` -> `created_res`).
    b1[0] = make_transition(
        created_res,
        D3D12_RESOURCE_STATE_COPY_SOURCE,
        D3D12_RESOURCE_STATE_COPY_DEST,
    );
    b1[1] = make_transition(
        left,
        D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
        D3D12_RESOURCE_STATE_COPY_SOURCE,
    );
    let b_right_done = make_transition(
        right,
        D3D12_RESOURCE_STATE_COPY_DEST,
        D3D12_RESOURCE_STATE_COPY_SOURCE,
    );
    cmd_barrier(cmd_list, &[b1[0], b1[1], b_right_done]);
    cmd_copy_resource(cmd_list, created_res, left);

    // 3. Restore states (`created_res` -> `src_state`, `left` -> `PIXEL_SHADER_RESOURCE`).
    let restore = [
        make_transition(created_res, D3D12_RESOURCE_STATE_COPY_DEST, src_state),
        make_transition(
            left,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
            D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
        ),
    ];
    if src_state == D3D12_RESOURCE_STATE_COPY_DEST {
        cmd_barrier(cmd_list, &restore[1..2]);
    } else {
        cmd_barrier(cmd_list, &restore);
    }
    true
}

/// After the Left-eye HUD pass (`#301`): saves `Eye::Left + HUD` from `created_res` back into
/// `left_tex`, then restores clean `Eye::Right` from `right_tex` into `created_res` so the second
/// `renderHUD` call draws the identical HUD onto `Eye::Right`.
pub unsafe fn restore_right_eye_after_left_hud(
    cmd_list: *mut c_void,
    created_res: *mut c_void,
    src_state: u32,
) -> bool {
    if cmd_list.is_null() || created_res.is_null() {
        return false;
    }
    let Ok(st) = GPU_STATE.lock() else {
        return false;
    };
    if st.failed || st.device == 0 || st.left_tex == 0 || st.right_tex == 0 {
        return false;
    }
    let left = st.left_tex as *mut c_void;
    let right = st.right_tex as *mut c_void;

    // 1. Save Eye::Left + HUD (`created_res` -> `left`).
    let pre = [
        make_transition(created_res, src_state, D3D12_RESOURCE_STATE_COPY_SOURCE),
        make_transition(
            left,
            D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
            D3D12_RESOURCE_STATE_COPY_DEST,
        ),
    ];
    if src_state == D3D12_RESOURCE_STATE_COPY_SOURCE {
        cmd_barrier(cmd_list, &pre[1..2]);
    } else {
        cmd_barrier(cmd_list, &pre);
    }
    cmd_copy_resource(cmd_list, left, created_res);

    // 2. Restore clean Eye::Right (`right` [already COPY_SOURCE] -> `created_res`).
    let mid = [
        make_transition(
            created_res,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
            D3D12_RESOURCE_STATE_COPY_DEST,
        ),
        make_transition(
            left,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
        ),
    ];
    cmd_barrier(cmd_list, &mid);
    cmd_copy_resource(cmd_list, created_res, right);

    // 3. Restore `created_res` -> `src_state`.
    if src_state != D3D12_RESOURCE_STATE_COPY_DEST {
        let post = [make_transition(
            created_res,
            D3D12_RESOURCE_STATE_COPY_DEST,
            src_state,
        )];
        cmd_barrier(cmd_list, &post);
    }
    true
}

/// Blits the captured `Eye::Left` texture into `[0..bb_w/2, 0..bb_h)` of the swapchain backbuffer
/// (`bb_res`, currently in `bb_state`) on `cmd_list`, leaving `Eye::Right` in `[bb_w/2..bb_w)`
/// untouched.
pub unsafe fn composite_left_eye(
    cmd_list: *mut c_void,
    bb_res: *mut c_void,
    bb_state: u32,
    bb_w: u32,
    bb_h: u32,
    bb_fmt: u32,
    inv_gamma: f32,
) -> bool {
    if cmd_list.is_null() || bb_res.is_null() || bb_w < 2 || bb_h == 0 {
        return false;
    }
    let Ok(mut st) = GPU_STATE.lock() else {
        return false;
    };
    if st.failed || st.device == 0 || st.left_tex == 0 {
        return false;
    }
    let dev = st.device as *mut c_void;
    if !st.ensure_pipeline(dev, bb_fmt) {
        return false;
    }
    let Some(rtv_cpu) = st.rtv_for_backbuffer(dev, bb_res) else {
        return false;
    };

    let need_trans = bb_state != D3D12_RESOURCE_STATE_RENDER_TARGET;
    if need_trans {
        let b = [make_transition(
            bb_res,
            bb_state,
            D3D12_RESOURCE_STATE_RENDER_TARGET,
        )];
        cmd_barrier(cmd_list, &b);
    }

    let vtbl = *(cmd_list.cast::<*const usize>());
    let half_w = bb_w / 2;

    // OMSetRenderTargets (slot 46)
    type OmSetRtFn = unsafe extern "system" fn(*mut c_void, u32, *const usize, i32, *const usize);
    let om_set_rt: OmSetRtFn = std::mem::transmute(*vtbl.add(46));
    om_set_rt(cmd_list, 1, &rtv_cpu, 0, ptr::null());

    // RSSetViewports (slot 21)
    let vp = D3d12Viewport {
        top_left_x: 0.0,
        top_left_y: 0.0,
        width: half_w as f32,
        height: bb_h as f32,
        min_depth: 0.0,
        max_depth: 1.0,
    };
    type RsVpFn = unsafe extern "system" fn(*mut c_void, u32, *const D3d12Viewport);
    let rs_vp: RsVpFn = std::mem::transmute(*vtbl.add(21));
    rs_vp(cmd_list, 1, &vp);

    // RSSetScissorRects (slot 22)
    let sc = D3d12Rect {
        left: 0,
        top: 0,
        right: half_w as i32,
        bottom: bb_h as i32,
    };
    type RsScFn = unsafe extern "system" fn(*mut c_void, u32, *const D3d12Rect);
    let rs_sc: RsScFn = std::mem::transmute(*vtbl.add(22));
    rs_sc(cmd_list, 1, &sc);

    // SetGraphicsRootSignature (slot 30)
    type SetRsFn = unsafe extern "system" fn(*mut c_void, *mut c_void);
    let set_rs: SetRsFn = std::mem::transmute(*vtbl.add(30));
    set_rs(cmd_list, st.root_sig as *mut c_void);

    // SetPipelineState (slot 25)
    type SetPsoFn = unsafe extern "system" fn(*mut c_void, *mut c_void);
    let set_pso: SetPsoFn = std::mem::transmute(*vtbl.add(25));
    set_pso(cmd_list, st.pso as *mut c_void);

    // SetDescriptorHeaps (slot 28)
    let heap_ptr = st.srv_heap as *mut c_void;
    type SetHeapsFn = unsafe extern "system" fn(*mut c_void, u32, *const *mut c_void);
    let set_heaps: SetHeapsFn = std::mem::transmute(*vtbl.add(28));
    set_heaps(cmd_list, 1, &heap_ptr);

    // SetGraphicsRootDescriptorTable (slot 32)
    let srv_gpu = heap_gpu_start(heap_ptr);
    type SetTableFn = unsafe extern "system" fn(*mut c_void, u32, u64);
    let set_table: SetTableFn = std::mem::transmute(*vtbl.add(32));
    set_table(cmd_list, 0, srv_gpu);

    // SetGraphicsRoot32BitConstant (slot 34)
    type SetConstFn = unsafe extern "system" fn(*mut c_void, u32, u32, u32);
    let set_const: SetConstFn = std::mem::transmute(*vtbl.add(34));
    set_const(cmd_list, 1, inv_gamma.to_bits(), 0);

    // IASetPrimitiveTopology (slot 20): TRIANGLELIST = 4
    type SetTopoFn = unsafe extern "system" fn(*mut c_void, u32);
    let set_topo: SetTopoFn = std::mem::transmute(*vtbl.add(20));
    set_topo(cmd_list, 4);

    // DrawInstanced (slot 12): 3 vertices, 1 instance
    type DrawFn = unsafe extern "system" fn(*mut c_void, u32, u32, u32, u32);
    let draw: DrawFn = std::mem::transmute(*vtbl.add(12));
    draw(cmd_list, 3, 1, 0, 0);

    if need_trans {
        let b = [make_transition(
            bb_res,
            D3D12_RESOURCE_STATE_RENDER_TARGET,
            bb_state,
        )];
        cmd_barrier(cmd_list, &b);
    }

    if !st.logged_ready {
        st.logged_ready = true;
        log_line(&format!(
            "flat3d-aw2-proxy: W4 Full-SBS active: Left [0..{half_w}) blitted from {}x{} fmt={} + Right [{half_w}..{bb_w}) -> bb {}x{} fmt={} (inv_gamma={:.4})",
            st.left_w, st.left_h, st.left_fmt, bb_w, bb_h, bb_fmt, inv_gamma
        ));
    }
    true
}
