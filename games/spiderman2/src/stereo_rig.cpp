/**
 * @file stereo_rig.cpp
 * @brief Fixed-screen converged off-screen stereo rig (`kind = 2` ViewContexts) and `< 3 s`
 *        RenderAlloc ring enlargement for Marvel's Spider-Man 2 (`Spider-Man2.exe` v2.810.0.0).
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Provenance & Credits:
 * - howesjamie5-code/SM2VR @ f5f99d102224ce16fe8d6cd281f20b3aed3a965d (GPL-3.0),
 *   ported from IlyaMez/SpidyVR by Ilya Mezerowsky:
 *   `ViewSettings` (`0x38` bytes), `maintain()` off-screen eye view lifecycle, converged
 *   fixed-screen `placeEyes()` placement (`±0.5 * ipd` lateral shift + asymmetric frustum
 *   convergence), and D3D12 texture wrapper traversal (`[*(view + 0x1e28) + 0x40] -> [+0x38]+8`).
 * - lecutis7of9/HEROVR @ 5d0fc4f78cc604095073ad359789a22977a298e9 (v0.0.83, GPL-3.0):
 *   zero-RVA 16-step Halton(2,3) sub-pixel lens jitter (`eye_taa.hpp`) and per-eye mono
 *   bloom/lens-flare suppression (`view_gates.hpp`).
 */

#include "sm2sbs/stereo_rig.hpp"
#include "sm2sbs/detour.hpp"
#include "sm2sbs/live_control.hpp"
#include "sm2sbs/sbs_compositor.hpp"

#include <wrl/client.h>
#include <array>
#include <atomic>
#include <cmath>
#include <cstring>
#include <mutex>

namespace sm2sbs {
namespace {

using Microsoft::WRL::ComPtr;

// Verified Spider-Man 2 engine function signatures (all resolved via addresses.hpp / map.toml).
using RingCreateFn      = bool (*)(void* alloc_global);
using ViewMaintainFn    = void (*)(void* view_context_mgr);
using CreateOffscreenFn = void* (*)(void* view_context_mgr, const ViewSettings* settings);
using RenderOffscreenFn = uint8_t (*)();
using LensCtor12Fn      = void (*)(Descriptor*, float, float, float, float, float, float,
                                   float, float, float, float, bool, bool);
using PoseSetterFn      = void (*)(Descriptor*, const float*, uint64_t);
using ViewSubmitFn      = void (*)(void* view_ctx, const Descriptor*);
using DisplaySetupFn          = void (*)(void* view_ctx, void* arg1, void* view_desc,
                                         uint32_t flags, uint64_t arg4);
using OcclusionQueryPoolInitFn = bool (*)(void* pool, int32_t max_queries, void* view_ctx);
using GetUiTextureWrapperFn    = void* (*)(void* ui_overlay_mgr);
using QueryUiModeFn            = int32_t (*)();
using SubmitRenderPassFn       = void* (*)(
    void* view_ctx,
    int32_t pass_id,
    void* a3,
    void* a4,
    uint64_t a5,
    uint64_t a6,
    uint64_t a7,
    uint64_t a8,
    uint64_t a9);

// Struct offsets inside Spider-Man 2's 0x1dbb0-byte ViewContext allocation.
constexpr uintptr_t kViewOccPoolOffset       = 0x1c78;
constexpr int32_t   kMinEyeOcclusionQueries  = 4096;
constexpr uintptr_t kViewRetireFlagsOffset   = 0x1dae4;
constexpr uintptr_t kViewProfileFlagsOffset  = 0x1daec;
constexpr uintptr_t kViewKindOffset          = 0x1daf0;
constexpr uintptr_t kViewTextureSlotOffset   = 0x1e28;
constexpr uint32_t  kDisplayFlagWorldFlares  = 0x08u;
constexpr LONG kProfileActiveExposureFlags   = 0x480;
// Retain post/UI (0x0008), flip (0x0040), display_setup ToneMap/LocalToneMap (0x0400),
// CopyToDisplay (0x0800), and secondary-view bit (0x8000); strip all 3D scene/cull/shadow/light bits (#555).
constexpr uint64_t  kUiOnlySubmitFlagsMask   = 0x8c48ULL;

Config g_cfg{};
rva::ResolvedAddresses g_addrs{};
std::atomic<bool> g_running{false};
std::atomic<bool> g_stopping{false};
std::atomic<uint64_t> g_frame_counter{0};
std::atomic<void*> g_eye_views[2]{nullptr, nullptr};
std::atomic<ID3D12Resource*> g_eye_resources[2]{nullptr, nullptr};
std::atomic<ID3D12Resource*> g_coherent_ui_resource{nullptr};
bool g_attempted_create = false;
bool g_has_prev_pose = false;
float g_prev_pose[16]{};
bool g_ever_moved = false;
bool g_last_auto_2d = true;
bool g_logged_auto_2d_init = false;
bool g_last_game_paused = false;
int32_t g_last_ui_mode = -99;
bool g_last_world_map = false;
uint32_t g_paused_frames = 0;

RingCreateFn             g_orig_ring_create        = nullptr;
ViewMaintainFn           g_orig_view_maintenance   = nullptr;
RenderOffscreenFn        g_orig_render_offscreen   = nullptr;
DisplaySetupFn           g_orig_display_setup      = nullptr;
// #479, ported from SM2VR (howesjamie5-code/SM2VR f5f99d10, GPL-3.0, stereo_probe.cpp setupDisplay/tone):
// the game skips PrepareSrgbOverlay (cmd 0xaf, view bucket +0x1850) for negative view ids, so the eyes
// tonemapped the HUD with the scene's HDR gain (white blocks under every UI element). Enqueue it for our
// eyes. With it, the eyes carry no HUD of their own and the compositor's 0-disparity UI blend is the one UI.
// SM2VR also gives the eyes' tone jobs genericView = 0 and their own viewport: kept behind eye_tone_generic_fix.
using EnqueueCmdFn = void (*)(void* bucket, uint32_t cmd, uint64_t order, void* payload);
using ToneFn       = uint64_t (*)(void*, void*, void*, void* view, void*, uint64_t generic_view);
constexpr uintptr_t kEnqueueCmdRva = 0x2c77810;
constexpr uintptr_t kToneRva       = 0x2c32a70;
constexpr uintptr_t kViewOwnerOff  = 0x1dc8;
constexpr uintptr_t kViewIndexOff  = 0xf94;
constexpr uintptr_t kSrgbBucketOff = 0x1850;
constexpr uintptr_t kViewportOff   = 0x440;
EnqueueCmdFn g_enqueue_cmd = nullptr;
ToneFn       g_orig_tone   = nullptr;
std::atomic<uint64_t> g_eye_srgb_enqueued{0};
std::atomic<uint64_t> g_eye_tone_fixed{0};
OcclusionQueryPoolInitFn g_orig_occ_query_pool_init = nullptr;
thread_local bool        g_creating_eye_view       = false;

/** @brief SEH-safe pointer dereference helper (POD-only for `clang-cl` SEH compatibility). */
uintptr_t read_ptr(uintptr_t addr) noexcept {
    uintptr_t val = 0;
    return rva::safe_read_bytes(addr, &val, sizeof(val)) ? val : 0;
}

/** @brief Checks whether `eye_view` still resides in one of the 8 `offscreen_slots` (`mgr+0x30`). */
bool is_owned_offscreen_view(const void* eye_view) noexcept {
    if (!eye_view || !g_addrs.offscreen_slots) {
        return false;
    }
    const auto target = reinterpret_cast<uintptr_t>(eye_view);
    for (unsigned slot = 0; slot < 8; ++slot) {
        if (read_ptr(g_addrs.offscreen_slots + slot * sizeof(uintptr_t)) == target) {
            return true;
        }
    }
    return false;
}

bool is_non_module_heap_ptr(uintptr_t candidate) noexcept {
    if (candidate < 65536u) {
        return false;
    }
    if (g_addrs.module_base && g_addrs.image_size &&
        candidate >= g_addrs.module_base &&
        candidate < g_addrs.module_base + g_addrs.image_size) {
        return false;
    }
    return true;
}

ID3D12Resource* verify_d3d12_tex2d_candidate(uintptr_t raw_res) noexcept {
    if (!is_non_module_heap_ptr(raw_res)) {
        return nullptr;
    }
    ID3D12Resource* verified = nullptr;
    auto probe_qi = [](uintptr_t candidate, ID3D12Resource** out) noexcept -> bool {
        __try {
            auto* unk = reinterpret_cast<IUnknown*>(candidate);
            return SUCCEEDED(unk->QueryInterface(IID_PPV_ARGS(out))) && *out != nullptr;
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            return false;
        }
    };
    if (!probe_qi(raw_res, &verified)) {
        return nullptr;
    }
    const D3D12_RESOURCE_DESC desc = verified->GetDesc();
    verified->Release();
    if (desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D ||
        desc.Width < 64 || desc.Height < 64) {
        return nullptr;
    }
    return reinterpret_cast<ID3D12Resource*>(raw_res);
}

/**
 * @brief Unwraps an engine `0x1e8`-byte `TextureResource` wrapper (either outer `TextureResource*`
 *        such as `0xc2c7c10 + 0x1f8` `"Srgb Overlay Target"` via `+0x88 -> +0x38 -> +0x08`, or
 *        `*(view + 0x1e28) + 0x40` == `TextureResource + 0x88` via `*(slot) + 0x38 -> +0x08`)
 *        and verifies via COM `QueryInterface` that it yields a live 2D `ID3D12Resource*`.
 */
ID3D12Resource* try_unwrap_texture_wrapper_d3d12_resource(uintptr_t wrapper_or_slot_addr) noexcept {
    if (wrapper_or_slot_addr < 65536u) {
        return nullptr;
    }
    // 1. Outer `0x1e8`-byte TextureResource (`*( *( *(wrapper + 0x88) + 0x38 ) + 0x08 )`, live-verified #552/#555).
    if (const uintptr_t gpu_tex = read_ptr(wrapper_or_slot_addr + 0x88); is_non_module_heap_ptr(gpu_tex)) {
        if (const uintptr_t inner = read_ptr(gpu_tex + 0x38); is_non_module_heap_ptr(inner)) {
            if (ID3D12Resource* res = verify_d3d12_tex2d_candidate(read_ptr(inner + 0x08))) {
                return res;
            }
            if (ID3D12Resource* res = verify_d3d12_tex2d_candidate(inner)) {
                return res;
            }
        }
    }
    // 2. Direct inner GpuTexture (`wrapper + 0x38 -> inner + 0x08 -> ID3D12Resource*`).
    if (const uintptr_t inner = read_ptr(wrapper_or_slot_addr + 0x38); is_non_module_heap_ptr(inner)) {
        if (ID3D12Resource* res = verify_d3d12_tex2d_candidate(read_ptr(inner + 0x08))) {
            return res;
        }
        if (ID3D12Resource* res = verify_d3d12_tex2d_candidate(inner)) {
            return res;
        }
    }
    // 3. Pointer-to-GpuTexture slot (`*(slot) -> gpu_tex + 0x38 -> inner + 0x08 -> ID3D12Resource*`, e.g. `*(view+0x1e28)+0x40`).
    if (const uintptr_t wrapper = read_ptr(wrapper_or_slot_addr); is_non_module_heap_ptr(wrapper)) {
        if (const uintptr_t inner = read_ptr(wrapper + 0x38); is_non_module_heap_ptr(inner)) {
            if (ID3D12Resource* res = verify_d3d12_tex2d_candidate(read_ptr(inner + 0x08))) {
                return res;
            }
            if (ID3D12Resource* res = verify_d3d12_tex2d_candidate(inner)) {
                return res;
            }
        }
    }
    return nullptr;
}

/**
 * @brief Probes `*(view + 0x1e28) + 0x40 -> *[+0x38] + 8` and verifies via COM `QueryInterface`
 *        that the unwrapped pointer is a live `ID3D12Resource` matching `eye_width x eye_height`
 *        (requires zero hardcoded vtable RVAs, preserving strict Ruling 52 compliance).
 */
ID3D12Resource* try_unwrap_eye_d3d12_resource(uintptr_t view_addr) noexcept {
    const uintptr_t tex_slot = read_ptr(view_addr + kViewTextureSlotOffset);
    if (!tex_slot) return nullptr;
    return try_unwrap_texture_wrapper_d3d12_resource(tex_slot + 0x40);
}

/**
 * @brief Polls the verified Coherent Gameface UI Overlay Manager (`0xc2c7c10`) via
 *        `get_ui_texture_wrapper` (`0x2c892e0` -> `0xc2c7c10 + 0x1f8` when `[+0x3c8] != 0`)
 *        and registers its live `1920x1080` `ID3D12Resource*` with `SbsCompositor` (#552).
 */
void poll_coherent_ui_resource() noexcept {
    if (!g_addrs.ui_overlay_manager_global || !g_addrs.get_ui_texture_wrapper) {
        return;
    }
    uint32_t ui_w = 0;
    if (!rva::safe_read_bytes(g_addrs.ui_overlay_manager_global + 0x3c8, &ui_w, sizeof(ui_w)) || ui_w < 64u) {
        return;
    }
    auto get_wrapper = reinterpret_cast<GetUiTextureWrapperFn>(g_addrs.get_ui_texture_wrapper);
    void* wrapper = nullptr;
    __try {
        wrapper = get_wrapper(reinterpret_cast<void*>(g_addrs.ui_overlay_manager_global));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        wrapper = nullptr;
    }
    if (!wrapper) {
        return;
    }
    if (ID3D12Resource* res = try_unwrap_texture_wrapper_d3d12_resource(reinterpret_cast<uintptr_t>(wrapper))) {
        if (g_coherent_ui_resource.exchange(res, std::memory_order_acq_rel) != res) {
            SbsCompositor::instance().register_coherent_ui_texture(res);
        }
    }
}

/**
 * @brief Early `< 3 s` `RenderAlloc ring create` (`0x2c6c110`) hook enlarging the per-frame
 *        render command allocator ring from `512 MB` to `1024 MB` so three views (main + 2 eyes)
 *        never trigger `Render Allocator Overflow` in `frame allocate` (`0x2c6bc90`).
 */
bool hk_render_alloc_ring_create(void* alloc_global) noexcept {
    if (alloc_global && g_cfg.render_ring_mb > 512) {
        // Check common MB capacity fields in the RenderAlloc descriptor header (+0x10..+0x28)
        // where the default 512 MB reservation is configured prior to VirtualAlloc reservation.
        auto* words = static_cast<uint32_t*>(alloc_global);
        for (size_t idx = 0; idx < 12; ++idx) {
            uint32_t cur = 0;
            if (rva::safe_read_bytes(reinterpret_cast<uintptr_t>(&words[idx]), &cur, sizeof(cur)) &&
                cur == 512u) {
                words[idx] = g_cfg.render_ring_mb;
                Logger::instance().write(
                    "[flat3d-sm2] RenderAlloc ring enlarged 512 MB -> %u MB (field +%zu)",
                    g_cfg.render_ring_mb,
                    idx * sizeof(uint32_t));
            }
        }
    }
    return g_orig_ring_create(alloc_global);
}

/**
 * @brief Per-eye `display_setup` (`0x2d016d0`) hook zeroing mono-lens bloom, dirt, and flare
 *        fields on our two off-screen stereo views (`HEROVR` v0.0.83 `view_gates.hpp`),
 *        and optionally gating world flares per eye.
 */
// #483: rest the game's own view while both eyes are shown (ported from SM2VR's restGameView, GPL-3.0,
// f5f99d10). SubmitScene (0x2d01b30) leaves at once for a view whose +0x13f8 "renders" byte is clear, so the
// frame has no scene job for it; its camera, HUD, readbacks and video still run. Gameplay reads the view's
// list of drawn instances (+0x19e0, +0x19e8 entries) to know what is on screen (people, cars, yank targets):
// while it rests, the list is cleared each frame and the eyes' model jobs mark into it (setupModels 0x2b555e0,
// job context +0x340). Only while the compositor shows the eyes: auto-2D and force-2D need the game's frame.
constexpr uintptr_t kSetupModelsRva   = 0x2b555e0;
constexpr uintptr_t kViewRendersOff   = 0x13f8;
constexpr uintptr_t kViewDrawnOff     = 0x19e0;
constexpr uintptr_t kViewDrawnCountOff = 0x19e8;
constexpr uintptr_t kJobDrawnOff      = 0x340;
constexpr uintptr_t kRestComputePassRva       = 0x2dd8d20;
constexpr uintptr_t kViewSrvTableValidOff     = 0x1170;
constexpr uintptr_t kViewSubSrvPtrOff         = 0x18e0;
constexpr uintptr_t kSubSrvTableValidOff      = 0x3800;
constexpr uintptr_t kViewUiBucketOff          = 0x1800;  // #524: display_setup enqueue op 0xc6 bucket
constexpr uintptr_t kViewCoherentCtxOff       = 0x1a00;  // #524: display_setup Coherent UI ctx pointer
using SetupModelsFn = uint64_t (*)(void* context, void* job, void* third, uint64_t fourth, uint64_t fifth);
using RestComputePassFn = void (*)(void* cmd, uint32_t arg1);
using SubmitSceneFn = uint64_t (*)(void* view, uint64_t a2, uint64_t a3, uint64_t a4, uint64_t a5, uint64_t a6);
SetupModelsFn g_orig_setup_models = nullptr;
RestComputePassFn g_orig_rest_compute_pass = nullptr;
SubmitSceneFn g_orig_submit_scene = nullptr;
SubmitRenderPassFn g_orig_submit_render_pass = nullptr;
std::atomic<uintptr_t> g_rest_compute_view_global{0};
std::atomic<uintptr_t> g_rested{0};
std::atomic<uintptr_t> g_ui_only_primary{0};
std::atomic<bool> g_ui_only_hooks_ready{false};
std::atomic<uint64_t> g_rested_frames{0};
std::atomic<uint64_t> g_rest_pass_skipped{0};
std::atomic<uint64_t> g_rest_ui_enqueued{0};
std::atomic<uint64_t> g_ui_only_submits{0};
std::atomic<uint64_t> g_ui_only_passes_skipped{0};
thread_local bool t_in_ui_only_primary_submit = false;

bool write_byte_safe(uintptr_t p, uint8_t value) noexcept {
    __try {
        *reinterpret_cast<volatile uint8_t*>(p) = value;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

bool clear_drawn(uintptr_t view) noexcept {
    __try {
        auto* const drawn = *reinterpret_cast<uint8_t* volatile*>(view + kViewDrawnOff);
        const uint32_t count = *reinterpret_cast<volatile uint32_t*>(view + kViewDrawnCountOff);
        if (!drawn || !count || count >= (1u << 26)) return false;
        std::memset(drawn, 0, count);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

void rest_game_view(uintptr_t primary, bool rest) noexcept {
    if (g_ui_only_hooks_ready.load(std::memory_order_acquire)) {
        // #555: Keep primary + 0x13f8 == 1 so SubmitScene(primary) allocates its render job,
        // refreshes [primary + 0x18e0] SRV tables every frame, and runs display_setup (0x2d016d0)
        // + kind = 3 overlays (FNSM Phone, Visor HUD, World Map) while hk_submit_scene and
        // hk_submit_render_pass (0x2c828b0) strip 3D scene geometry, frustum culling, and shadows.
        if (const uintptr_t was = g_rested.load(std::memory_order_acquire); was != 0) {
            write_byte_safe(was + kViewRendersOff, 1);
            g_rested.store(0, std::memory_order_release);
        }
        g_ui_only_primary.store((rest && primary != 0) ? primary : 0, std::memory_order_release);
        SbsCompositor::instance().set_primary_rested(false);
        return;
    }
    g_ui_only_primary.store(0, std::memory_order_release);
    if (const uintptr_t was = g_rested.load(std::memory_order_acquire); was && (was != primary || !rest)) {
        if (was == primary) write_byte_safe(was + kViewRendersOff, 1);
        g_rested.store(0, std::memory_order_release);
    }
    uint8_t renders = 0;
    if (rest && primary && !g_rested.load(std::memory_order_acquire) &&
        rva::safe_read_bytes(primary + kViewRendersOff, &renders, 1) && renders == 1 &&
        write_byte_safe(primary + kViewRendersOff, 0)) {
        g_rested.store(primary, std::memory_order_release);
    }
    SbsCompositor::instance().set_primary_rested(g_rested.load(std::memory_order_acquire) != 0);
}

bool is_eye_or_eye_copy(uintptr_t view) noexcept {
    if (!view) return false;
    const auto e0 = reinterpret_cast<uintptr_t>(g_eye_views[0].load(std::memory_order_relaxed));
    const auto e1 = reinterpret_cast<uintptr_t>(g_eye_views[1].load(std::memory_order_relaxed));
    if (view == e0 || view == e1) return true;
    const uintptr_t owner = read_ptr(view + kViewOwnerOff);
    return owner && (owner == e0 || owner == e1);
}

uint64_t hk_setup_models(void* context, void* job, void* third, uint64_t fourth, uint64_t fifth) noexcept {
    const uint64_t result = g_orig_setup_models(context, job, third, fourth, fifth);
    uintptr_t resting = g_ui_only_primary.load(std::memory_order_relaxed);
    if (!resting) {
        resting = g_rested.load(std::memory_order_relaxed);
    }
    if (resting && context && is_eye_or_eye_copy(read_ptr(reinterpret_cast<uintptr_t>(context) + 8))) {
        auto* const marks = reinterpret_cast<uintptr_t*>(static_cast<uint8_t*>(context) + kJobDrawnOff);
        const uintptr_t drawn = read_ptr(resting + kViewDrawnOff);
        if (drawn && !*marks) *marks = drawn;
    }
    return result;
}

void hk_rest_compute_pass(void* cmd, uint32_t arg1) noexcept {
    // Always guard invalid/null SRV tables on the active compute view, including frames
    // immediately after un-resting the primary view (#532 0xc0000005 crash).
    const uintptr_t gva = g_rest_compute_view_global.load(std::memory_order_relaxed);
    const uintptr_t v = gva ? read_ptr(gva) : 0;
    if (v) {
        const uintptr_t sub = read_ptr(v + kViewSubSrvPtrOff);
        uint32_t ok1 = 0, ok2 = 0;
        if (sub) rva::safe_read_bytes(sub + kSubSrvTableValidOff, &ok1, sizeof(ok1));
        rva::safe_read_bytes(v + kViewSrvTableValidOff, &ok2, sizeof(ok2));
        if (!sub || ok1 == 0 || ok2 == 0) {
            g_rest_pass_skipped.fetch_add(1, std::memory_order_relaxed);
            return;
        }
    }
    g_orig_rest_compute_pass(cmd, arg1);
}

constexpr bool is_skippable_primary_3d_pass(int32_t pass_id) noexcept {
    switch (pass_id) {
    case 0x09: // ModelGBufferDepthBatch
    case 0x0a: // ModelGBufferBatchPacked
    case 0x0b: // ModelGBufferBatch
    case 0x0c: // TerrainGBufferBatch
    case 0x0d: // TerrainAlpha
    case 0x11: // ModelAlpha
    case 0x13: // ModelVelocityDepth
    case 0x16:
    case 0x17: // ModelSoftOutline
    case 0x18:
    case 0x1a:
    case 0x32:
    case 0x39:
        return true;
    default:
        // Retain 0x05 (+0x1460 ClipWindowInit), 0x1e (+0x15f0), 0x1f (+0x1600), and 0x43 (+0x1840 post/tonemap)
        // so paired commands always execute against a valid SetRenderTarget (cmd 0x82).
        return false;
    }
}

void* hk_submit_render_pass(
    void* view_ctx,
    int32_t pass_id,
    void* a3,
    void* a4,
    uint64_t a5,
    uint64_t a6,
    uint64_t a7,
    uint64_t a8,
    uint64_t a9) noexcept {
    if (t_in_ui_only_primary_submit &&
        reinterpret_cast<uintptr_t>(view_ctx) == g_ui_only_primary.load(std::memory_order_relaxed) &&
        is_skippable_primary_3d_pass(pass_id)) {
        g_ui_only_passes_skipped.fetch_add(1, std::memory_order_relaxed);
        return nullptr;
    }
    return g_orig_submit_render_pass(view_ctx, pass_id, a3, a4, a5, a6, a7, a8, a9);
}

// #555: UI-only SubmitScene(primary) (0x2d01b30). Strips 3D scene/cull/shadow/particle/decal/water/bloom
// bits from flags (r8d &= 0x8c48) and activates hk_submit_render_pass (0x2c828b0) 3D bucket skipping
// while preserving render_ctx initialization, [primary + 0x18e0] SRV table refresh, and display_setup (0x2d016d0).
uint64_t hk_submit_scene(void* view, uint64_t a2, uint64_t a3, uint64_t a4, uint64_t a5, uint64_t a6) noexcept {
    const uintptr_t ui_only_target = g_ui_only_primary.load(std::memory_order_acquire);
    if (ui_only_target != 0 &&
        reinterpret_cast<uintptr_t>(view) == ui_only_target &&
        g_running.load(std::memory_order_relaxed)) {
        struct UiOnlyScope {
            bool prev;
            UiOnlyScope() noexcept : prev(t_in_ui_only_primary_submit) {
                t_in_ui_only_primary_submit = true;
            }
            ~UiOnlyScope() noexcept { t_in_ui_only_primary_submit = prev; }
        } scope;
        g_ui_only_submits.fetch_add(1, std::memory_order_relaxed);
        return g_orig_submit_scene(view, a2, a3 & kUiOnlySubmitFlagsMask, a4, a5, a6);
    }
    const uint64_t ret = g_orig_submit_scene(view, a2, a3, a4, a5, a6);
    if (!g_enqueue_cmd || !view || !g_cfg.rest_main_view_ui ||
        !g_running.load(std::memory_order_relaxed)) {
        return ret;
    }
    const uintptr_t resting = g_rested.load(std::memory_order_acquire);
    const auto addr = reinterpret_cast<uintptr_t>(view);
    if (!resting || addr != resting) {
        return ret;
    }
    int32_t view_index = -1;
    if (rva::safe_read_bytes(addr + kViewIndexOff, &view_index, sizeof(view_index)) && view_index >= 0) {
        g_enqueue_cmd(reinterpret_cast<void*>(addr + kSrgbBucketOff), 0xaf, 0, nullptr);
        if (read_ptr(addr + kViewCoherentCtxOff) != 0) {
            g_enqueue_cmd(reinterpret_cast<void*>(addr + kViewUiBucketOff), 0xc6, 1, nullptr);
        }
        g_rest_ui_enqueued.fetch_add(1, std::memory_order_relaxed);
    }
    return ret;
}

// #479 view diagnostic (ini view_diag = true): every view through display_setup, dumped every ~2 s.
struct ViewSeen {
    void* ctx; uintptr_t owner; int32_t index; uint32_t flags;
    float pos[3]; float fwd[3]; float tan_l, tan_r, nz, fz;
};
ViewSeen g_view_ring[64]{};
std::atomic<uint32_t> g_view_ring_n{0};

void record_view(void* view_ctx, void* view_desc, uint32_t flags) noexcept {
    ViewSeen v{};
    v.ctx = view_ctx;
    v.flags = flags;
    const auto addr = reinterpret_cast<uintptr_t>(view_ctx);
    rva::safe_read_bytes(addr + kViewIndexOff, &v.index, sizeof(v.index));
    v.owner = read_ptr(addr + kViewOwnerOff);
    Descriptor d{};
    (void)view_desc;
    if (rva::safe_read_bytes(addr, &d, sizeof(d))) {
        const Mat4 m = d.pose();
        v.pos[0] = m[12]; v.pos[1] = m[13]; v.pos[2] = m[14];
        v.fwd[0] = m[8]; v.fwd[1] = m[9]; v.fwd[2] = m[10];
        v.tan_l = d.left_tan(); v.tan_r = d.right_tan(); v.nz = d.near_z(); v.fz = d.far_z();
    }
    g_view_ring[g_view_ring_n.fetch_add(1, std::memory_order_relaxed) % 64u] = v;
}

void dump_views(uintptr_t primary) noexcept {
    const uint32_t n = std::min<uint32_t>(g_view_ring_n.exchange(0, std::memory_order_relaxed), 64u);
    void* seen[64]{}; uint32_t ns = 0;
    Logger::instance().write("[flat3d-sm2] view-diag: %u setups, primary=%p eyes=%p,%p", n,
                             reinterpret_cast<void*>(primary),
                             g_eye_views[0].load(std::memory_order_relaxed), g_eye_views[1].load(std::memory_order_relaxed));
    for (uint32_t i = 0; i < n; ++i) {
        const ViewSeen& v = g_view_ring[i];
        bool dup = false;
        for (uint32_t j = 0; j < ns; ++j) dup = dup || seen[j] == v.ctx;
        if (dup || ns >= 64) continue;
        seen[ns++] = v.ctx;
        Logger::instance().write(
            "[flat3d-sm2] view-diag   ctx=%p idx=%d owner=%p flags=0x%x pos=(%.1f,%.1f,%.1f) fwd=(%.2f,%.2f,%.2f) tan=(%.3f,%.3f) nf=(%.2f,%.0f)",
            v.ctx, v.index, reinterpret_cast<void*>(v.owner), v.flags,
            static_cast<double>(v.pos[0]), static_cast<double>(v.pos[1]), static_cast<double>(v.pos[2]),
            static_cast<double>(v.fwd[0]), static_cast<double>(v.fwd[1]), static_cast<double>(v.fwd[2]),
            static_cast<double>(v.tan_l), static_cast<double>(v.tan_r), static_cast<double>(v.nz), static_cast<double>(v.fz));
    }
}

// #488 world map look. The map draws its city through its own offscreen view, named "PauseMapDisplayer"
// (view+0x1da90). That view carries a look ID at view+0x1e30 (u64; 0 on the primary and on our eyes); the ID is what
// gives the map its dark-blue style. While the map view is live, the eyes get the same ID, and it is cleared again
// once the map view stops being drawn. Found by a live view diff and memory write, 2026-12-15.
constexpr uintptr_t kViewNameOff = 0x1da90;
constexpr uintptr_t kViewLookOff = 0x1e30;
constexpr uint64_t  kMapLookStaleFrames = 4;  // cleared once the map view has not been seen for 4 stereo frames

// The map view's ID and the frame it was last seen, written by display_setup and read by place_eyes: one lock keeps
// the pair coherent (both run a few times per frame at most, so it is uncontended).
std::mutex g_map_look_mutex;
uint64_t g_map_look = 0;
uint64_t g_map_look_frame = 0;
// What place_eyes last wrote, per eye slot and for which eye view (a level load replaces the eye views). Guarded by
// g_look_write_mutex, which also covers the writes, so stop() cannot interleave with a frame placing the eyes.
std::mutex g_look_write_mutex;
void* g_look_eye[2]{};
uint64_t g_look_written[2]{};

bool view_named(uintptr_t view, const char* want) noexcept {
    const uintptr_t name = read_ptr(view + kViewNameOff);
    if (!name) return false;
    char buf[32]{};
    const size_t n = std::strlen(want);
    return n < sizeof(buf) && rva::safe_read_bytes(name, buf, n + 1) && std::memcmp(buf, want, n + 1) == 0;
}

void note_map_look(void* view_ctx) noexcept {
    if (!g_running.load(std::memory_order_acquire) || g_stopping.load(std::memory_order_acquire)) return;
    const auto addr = reinterpret_cast<uintptr_t>(view_ctx);
    if (view_ctx == g_eye_views[0].load(std::memory_order_acquire) || view_ctx == g_eye_views[1].load(std::memory_order_acquire)) return;
    int32_t idx = 0;
    if (!rva::safe_read_bytes(addr + kViewIndexOff, &idx, sizeof(idx)) || idx >= 0) return;
    uint64_t look = 0;
    if (!rva::safe_read_bytes(addr + kViewLookOff, &look, sizeof(look)) || look == 0) return;
    if (!view_named(addr, "PauseMapDisplayer")) return;
    std::lock_guard<std::mutex> lock(g_map_look_mutex);
    g_map_look = look;
    g_map_look_frame = g_frame_counter.load(std::memory_order_acquire);
}

bool write_eye_look(void* eye, uint64_t look) noexcept {
    if (!eye) return false;
    __try {
        *reinterpret_cast<volatile uint64_t*>(reinterpret_cast<uintptr_t>(eye) + kViewLookOff) = look;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

// Writes `want` into each eye view whose slot does not already hold it, or whose view was replaced by a level load.
void apply_eye_look(void* const eyes[2], uint64_t want) noexcept {
    std::lock_guard<std::mutex> lock(g_look_write_mutex);
    if (g_stopping.load(std::memory_order_acquire)) return;
    for (unsigned i = 0; i < 2; ++i) {
        if (!eyes[i] || (g_look_eye[i] == eyes[i] && g_look_written[i] == want)) continue;
        if (!write_eye_look(eyes[i], want)) continue;  // not cached: retried next frame
        const bool same_view = g_look_eye[i] == eyes[i];
        if (want != 0 || same_view) {
            Logger::instance().write("[flat3d-sm2] map look: eye %u %s (0x%llx)", i, want ? "set" : "cleared",
                                     static_cast<unsigned long long>(want ? want : g_look_written[i]));
        }
        g_look_eye[i] = eyes[i];
        g_look_written[i] = want;
    }
}

// Once per frame from place_eyes, with both eye views valid: give the eyes the map's look while the map view is
// live, clear it after.
void sync_eye_map_look(void* left_view, void* right_view) noexcept {
    if (!g_cfg.eye_map_look) return;
    const uint64_t now = g_frame_counter.load(std::memory_order_acquire);
    uint64_t look = 0, seen = 0;
    {
        std::lock_guard<std::mutex> lock(g_map_look_mutex);
        look = g_map_look;
        seen = g_map_look_frame;
    }
    const bool live = look != 0 && now - seen < kMapLookStaleFrames;
    void* const eyes[2] = {left_view, right_view};
    apply_eye_look(eyes, live ? look : 0);
}

// On stop: put the eyes back to no look and forget the map state.
void reset_eye_map_look() noexcept {
    {
        std::lock_guard<std::mutex> lock(g_look_write_mutex);  // waits for an in-flight apply_eye_look
        void* const eyes[2] = {g_eye_views[0].load(std::memory_order_acquire), g_eye_views[1].load(std::memory_order_acquire)};
        for (unsigned i = 0; i < 2; ++i) {
            if (eyes[i] && g_look_eye[i] == eyes[i] && g_look_written[i] != 0) write_eye_look(eyes[i], 0);
            g_look_eye[i] = nullptr;
            g_look_written[i] = 0;
        }
    }
    std::lock_guard<std::mutex> lock(g_map_look_mutex);
    g_map_look = 0;
    g_map_look_frame = 0;
}

// An eye slot was removed or recreated: forget what was written there, even if the new view reuses the address.
void forget_eye_look(unsigned slot) noexcept {
    if (slot >= 2) return;
    std::lock_guard<std::mutex> lock(g_look_write_mutex);
    g_look_eye[slot] = nullptr;
    g_look_written[slot] = 0;
}

void hk_display_setup(void* view_ctx, void* arg1, void* view_desc, uint32_t flags, uint64_t arg4) noexcept {
    if (g_cfg.view_diag && view_ctx) {
        record_view(view_ctx, view_desc, flags);
    }
    if (g_cfg.eye_map_look && view_ctx) {
        note_map_look(view_ctx);
    }
    if (g_running.load(std::memory_order_relaxed) && view_ctx) {
        void* eye0 = g_eye_views[0].load(std::memory_order_relaxed);
        void* eye1 = g_eye_views[1].load(std::memory_order_relaxed);
        if (view_ctx == eye0 || view_ctx == eye1) {
            if (g_cfg.suppress_eye_bloom && view_desc) {
                bloom_gates::suppress_mono_lens_fx(view_desc, sizeof(Descriptor));
            }
            if (g_cfg.disable_eye_flares) {
                flags &= ~kDisplayFlagWorldFlares;
            }
        }
    }
    g_orig_display_setup(view_ctx, arg1, view_desc, flags, arg4);
    if (g_enqueue_cmd && g_cfg.eye_srgb_overlay && view_ctx && view_desc && g_running.load(std::memory_order_relaxed)) {
        const auto addr = reinterpret_cast<uintptr_t>(view_ctx);
        int32_t view_index = 0;
        if (rva::safe_read_bytes(addr + kViewIndexOff, &view_index, sizeof(view_index)) && view_index < 0) {
            const uintptr_t owner = read_ptr(addr + kViewOwnerOff);
            for (unsigned eye = 0; eye < 2; ++eye) {
                void* const e = g_eye_views[eye].load(std::memory_order_relaxed);
                if (e && (view_ctx == e || owner == reinterpret_cast<uintptr_t>(e))) {
                    g_enqueue_cmd(reinterpret_cast<void*>(addr + kSrgbBucketOff), 0xaf, 0, nullptr);
                    g_eye_srgb_enqueued.fetch_add(1, std::memory_order_relaxed);
                    break;
                }
            }
        }
    }
}

uint64_t hk_tone(void* a, void* b, void* settings, void* view, void* e, uint64_t generic_view) noexcept {
    if (view && g_cfg.eye_tone_generic_fix && g_running.load(std::memory_order_relaxed)) {
        const uintptr_t owner = read_ptr(reinterpret_cast<uintptr_t>(view) + kViewOwnerOff);
        void* const e0 = g_eye_views[0].load(std::memory_order_relaxed);
        void* const e1 = g_eye_views[1].load(std::memory_order_relaxed);
        if (owner && (owner == reinterpret_cast<uintptr_t>(e0) || owner == reinterpret_cast<uintptr_t>(e1))) {
            generic_view = 0;
            if (view != reinterpret_cast<void*>(owner)) {
                uint8_t own[0x28];
                if (rva::safe_read_bytes(owner + kViewportOff, own, sizeof(own))) {
                    std::memcpy(static_cast<uint8_t*>(view) + kViewportOff, own, sizeof(own));
                }
            }
            g_eye_tone_fixed.fetch_add(1, std::memory_order_relaxed);
        }
    }
    return g_orig_tone(a, b, settings, view, e, generic_view);
}

/**
 * @brief Raises the `kind == 2` off-screen view occlusion-query pool cap (`0x100` -> `4096`)
 *        both during initial eye view creation and whenever settings/RT rebuilds re-initialize
 *        our stereo eye views so dense city light/flare queries don't overflow.
 */
bool hk_occlusion_query_pool_init(void* pool, int32_t max_queries, void* view_ctx) noexcept {
    void* eye0 = g_eye_views[0].load(std::memory_order_acquire);
    void* eye1 = g_eye_views[1].load(std::memory_order_acquire);
    const auto pool_addr = reinterpret_cast<uintptr_t>(pool);
    const bool matches_existing_eye =
        (view_ctx != nullptr && (view_ctx == eye0 || view_ctx == eye1)) ||
        (eye0 != nullptr && pool_addr == reinterpret_cast<uintptr_t>(eye0) + kViewOccPoolOffset) ||
        (eye1 != nullptr && pool_addr == reinterpret_cast<uintptr_t>(eye1) + kViewOccPoolOffset);
    const bool is_eye = g_creating_eye_view || matches_existing_eye;

    if (is_eye && max_queries > 0 && max_queries < kMinEyeOcclusionQueries) {
        Logger::instance().write(
            "[flat3d-sm2] occlusion_query_pool_init: raised eye query cap %d -> %d (view=%p reinit=%d)",
            max_queries,
            kMinEyeOcclusionQueries,
            view_ctx,
            matches_existing_eye ? 1 : 0);
        return g_orig_occ_query_pool_init(pool, kMinEyeOcclusionQueries, view_ctx);
    }
    return g_orig_occ_query_pool_init(pool, max_queries, view_ctx);
}

/**
 * @brief Converged fixed-screen stereo placement (`placeEyes`), invoked every frame from
 *        `offscreen_render_setup` (`0x2d01600`, called by `frame_fn` `0x2afa730` at `0x2afb395`).
 *
 * Head tracking is completely absent (rulings 69 & 70): camera rotation is identical to the game's
 * third-person/cutscene camera, shifted laterally by `±0.5 * ipd_m` with asymmetric horizontal
 * frustum convergence at `convergence_m`.
 */
constexpr float kMapCameraMinHeightM = 1500.0f;
constexpr float kMapCameraMaxForwardY = -0.7f;

/** @brief Queries the authoritative UI mode enum via `0xcac280` (`1`=Title, `2`=HUD, `3`=Pause, `4`=Modal, `-1`=uninit). */
int32_t query_ui_mode_safe() noexcept {
    if (!g_addrs.query_ui_mode) {
        return -1;
    }
    auto fn = reinterpret_cast<QueryUiModeFn>(g_addrs.query_ui_mode);
    __try {
        return fn();
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return -1;
    }
}

struct Kind3OverlayState {
    bool pause_map_open{false};
    uint32_t active_kind3_count{0};
};

/**
 * @brief Scans the 8 `offscreen_slots` (`0xc2ca250`) for active `kind == 3` (`+0x1daf0`) overlay
 *        views such as `PauseMapDisplayer` (`0xd36460`), detecting World Map open/close on the exact frame (#555).
 */
Kind3OverlayState scan_offscreen_kind3_overlays() noexcept {
    Kind3OverlayState st{};
    if (!g_addrs.offscreen_slots) {
        return st;
    }
    const auto e0 = reinterpret_cast<uintptr_t>(g_eye_views[0].load(std::memory_order_relaxed));
    const auto e1 = reinterpret_cast<uintptr_t>(g_eye_views[1].load(std::memory_order_relaxed));
    for (unsigned slot = 0; slot < 8; ++slot) {
        const uintptr_t view = read_ptr(g_addrs.offscreen_slots + slot * sizeof(uintptr_t));
        if (!view || view == e0 || view == e1) {
            continue;
        }
        uint32_t retire_flags = 0;
        uint32_t kind = 0;
        if (!rva::safe_read_bytes(view + kViewRetireFlagsOffset, &retire_flags, sizeof(retire_flags)) ||
            (retire_flags & 0x7u) != 0u ||
            !rva::safe_read_bytes(view + kViewKindOffset, &kind, sizeof(kind)) ||
            kind != 3u) {
            continue;
        }
        ++st.active_kind3_count;
        if (view_named(view, "PauseMapDisplayer")) {
            st.pause_map_open = true;
            if (g_cfg.eye_map_look) {
                note_map_look(reinterpret_cast<void*>(view));
            }
        }
    }
    return st;
}

/** @brief Reads `TimeScaleSystem` `frame_game_time_global` (`double` time-scale; fallback diagnostic for `0xcac280`). */
bool is_game_simulation_paused(double& out_dt) noexcept {
    out_dt = -1.0;
    if (!g_addrs.frame_game_time_global) {
        return false;
    }
    double dt = 0.0;
    if (!rva::safe_read_bytes(g_addrs.frame_game_time_global, &dt, sizeof(dt)) || !std::isfinite(dt)) {
        return false;
    }
    out_dt = dt;
    return dt <= 1.0e-7;
}

void place_eyes() noexcept {
    if (!g_running.load(std::memory_order_acquire) || g_stopping.load(std::memory_order_acquire)) {
        return;
    }
    poll_coherent_ui_resource();
    const uintptr_t primary_view = read_ptr(g_addrs.view_context_manager_global);
    Descriptor main_desc{};
    if (!primary_view || !rva::safe_read_bytes(primary_view, &main_desc, sizeof(main_desc)) ||
        !valid_descriptor(main_desc)) {
        return;
    }

    const Mat4 cur_pose = main_desc.pose();
    if (g_has_prev_pose && !g_ever_moved) {
        for (size_t i = 0; i < 16; ++i) {
            if (std::abs(cur_pose[i] - g_prev_pose[i]) >= 1.0e-3f) {
                g_ever_moved = true;
                break;
            }
        }
    }
    std::memcpy(g_prev_pose, cur_pose.data(), sizeof(g_prev_pose));
    g_has_prev_pose = true;
    // The world map (#479) swaps the primary camera to an overview about 3 km up looking
    // almost straight down (live: y = 2953 m, forward.y = -0.98; gameplay stays under
    // ~600 m). Stereo adds no depth at that range, and the eyes miss the map's own tint
    // pass, so show the game's mono view while it is up.
    {
        static uint32_t ovl_log = 0;
        if (g_enqueue_cmd && (++ovl_log % 600u) == 1u) {
            Logger::instance().write("[flat3d-sm2] eye sRGB overlay: enqueued=%llu tone_fixed=%llu",
                                     static_cast<unsigned long long>(g_eye_srgb_enqueued.load(std::memory_order_relaxed)),
                                     static_cast<unsigned long long>(g_eye_tone_fixed.load(std::memory_order_relaxed)));
        }
    }
    if (g_cfg.view_diag) {
        static uint32_t vd = 0;
        if ((++vd % 120u) == 0u) dump_views(primary_view);
    }
    const bool map_camera = cur_pose[13] > kMapCameraMinHeightM && cur_pose[9] < kMapCameraMaxForwardY;
    const int32_t ui_mode = query_ui_mode_safe();
    const Kind3OverlayState kind3 = scan_offscreen_kind3_overlays();
    const bool world_map = kind3.pause_map_open || map_camera;
    // Live query_ui_mode (0xcac280) session-phase values (#555):
    //  -1 = early boot / Bink splash / level-loading screen (no 3D world -> auto_2d)
    //   2 = 3D Title Screen (Brooklyn Bridge + CONTINUE GAME overlay in 0xc2c7c10 -> 3D + UI-only primary)
    //   3 = active 3D In-Game world (Gameplay HUD, Visor, FNSM Phone, Pause overlay -> 3D + UI-only primary)
    //   1, 4 = standalone non-world UI / modal screen (-> auto_2d)
    const bool ui_menu = (ui_mode == 1 || ui_mode == 4);
    const bool ui_loading = (ui_mode < 0);
    double game_dt = -1.0;
    const bool raw_dt_zero = is_game_simulation_paused(game_dt);
    // FNSM App Phone ('M') and gadget slow-mo wheel set TimeScaleSystem (0xc323720) to 0.02500 and render
    // the FNSM Phone as a diegetic 3D world-attached UI Actor into "Srgb Overlay Target" (0xc2c7c10).
    // Keep auto_2d = false (full 3D stereo scene) while temporarily running full SubmitScene(primary)
    // during 0.025x slow-mo so the holographic FNSM Phone renders live in both eyes (#555).
    const bool ui_slowmo_overlay = (game_dt > 0.0 && game_dt < 0.10);
    const bool raw_paused = g_ever_moved && raw_dt_zero;
    if (raw_paused) {
        if (g_paused_frames < 1000u) ++g_paused_frames;
    } else {
        g_paused_frames = 0;
    }
    const bool fallback_paused = g_paused_frames >= 2u;
    const bool game_paused = ui_loading || ui_menu || fallback_paused;
    const bool auto_2d = ui_loading || ui_menu || world_map || fallback_paused;
    SbsCompositor::instance().set_auto_2d(auto_2d);
    if (g_cfg.rest_main_view) {
        // Run UI-only SubmitScene(primary) whenever 3D stereo is active (!showing_2d() && !ui_loading && !ui_menu && !world_map)
        // except during 0.025x diegetic FNSM Phone slow-mo (ui_slowmo_overlay), keeping "Srgb Overlay Target" (0xc2c7c10)
        // live and uncleared at Present across Title Screen, Gameplay HUD, FNSM Phone, and Pause Menu (#555).
        const bool want_rest =
            !SbsCompositor::instance().showing_2d() && !ui_loading && !ui_menu && !world_map &&
            !ui_slowmo_overlay && !raw_paused && !fallback_paused;
        rest_game_view(primary_view, want_rest);
        uintptr_t active_primary = g_ui_only_primary.load(std::memory_order_acquire);
        if (!active_primary) {
            active_primary = g_rested.load(std::memory_order_acquire);
        }
        if (active_primary && (!g_cfg.rest_main_view_marks || clear_drawn(active_primary))) {
            g_rested_frames.fetch_add(1, std::memory_order_relaxed);
        }
        static uint32_t rl = 0;
        if ((++rl % 600u) == 1u) {
            Logger::instance().write(
                "[flat3d-sm2] rest main view: ui_only=%d resting=%d ui_mode=%d kind3=%u map=%d dt=%.5f frames=%llu ui_submits=%llu passes_skipped=%llu compute_skipped=%llu",
                g_ui_only_primary.load(std::memory_order_relaxed) ? 1 : 0,
                g_rested.load(std::memory_order_relaxed) ? 1 : 0,
                ui_mode,
                kind3.active_kind3_count,
                world_map ? 1 : 0,
                game_dt,
                static_cast<unsigned long long>(g_rested_frames.load(std::memory_order_relaxed)),
                static_cast<unsigned long long>(g_ui_only_submits.load(std::memory_order_relaxed)),
                static_cast<unsigned long long>(g_ui_only_passes_skipped.load(std::memory_order_relaxed)),
                static_cast<unsigned long long>(g_rest_pass_skipped.load(std::memory_order_relaxed)));
        }
    } else {
        g_ui_only_primary.store(0, std::memory_order_release);
        SbsCompositor::instance().set_primary_rested(false);
    }
    if (!g_logged_auto_2d_init || auto_2d != g_last_auto_2d || game_paused != g_last_game_paused ||
        ui_mode != g_last_ui_mode || world_map != g_last_world_map) {
        g_last_auto_2d = auto_2d;
        g_last_game_paused = game_paused;
        g_last_ui_mode = ui_mode;
        g_last_world_map = world_map;
        g_logged_auto_2d_init = true;
        Logger::instance().write(
            "[flat3d-sm2] auto_2d=%d ui_mode=%d paused=%d kind3=%u pause_map=%d map_camera=%d dt=%.5f ever_moved=%d pos=(%.2f,%.2f,%.2f)",
            auto_2d ? 1 : 0,
            ui_mode,
            game_paused ? 1 : 0,
            kind3.active_kind3_count,
            kind3.pause_map_open ? 1 : 0,
            map_camera ? 1 : 0,
            game_dt,
            g_ever_moved ? 1 : 0,
            static_cast<double>(cur_pose[12]),
            static_cast<double>(cur_pose[13]),
            static_cast<double>(cur_pose[14]));
    }

    void* left_view = g_eye_views[0].load(std::memory_order_acquire);
    void* right_view = g_eye_views[1].load(std::memory_order_acquire);
    if (!left_view || !right_view ||
        !is_owned_offscreen_view(left_view) || !is_owned_offscreen_view(right_view)) {
        return;
    }

    sync_eye_map_look(left_view, right_view);

    FrustumBounds base_bounds{
        main_desc.left_tan(),
        main_desc.right_tan(),
        main_desc.top_tan(),
        main_desc.bottom_tan(),
    };
    const float eye_h_tan = base_bounds.bottom - base_bounds.top;
    const float eye_w_tan = base_bounds.right - base_bounds.left;
    const float target_aspect =
        (g_cfg.eye_height > 0) ? (static_cast<float>(g_cfg.eye_width) / static_cast<float>(g_cfg.eye_height)) : (16.0f / 9.0f);
    if (eye_h_tan > 1e-6f && std::abs((eye_w_tan / eye_h_tan) - target_aspect) > 0.05f) {
        const float mid_x = 0.5f * (base_bounds.left + base_bounds.right);
        const float half_w = 0.5f * eye_h_tan * target_aspect;
        base_bounds.left = mid_x - half_w;
        base_bounds.right = mid_x + half_w;
    }
    const StereoParams params{
        live::effective_ipd_metres(),
        g_cfg.convergence_m,
    };
    const StereoEyePair stereo = compute_converged_eyes(main_desc.pose(), base_bounds, params);
    const uint64_t next_frame = g_frame_counter.load(std::memory_order_relaxed) + 1;

    float jx_tan = 0.0f;
    float jy_tan = 0.0f;
    if (g_cfg.halton_taa) {
        halton_taa::tangent_jitter(
            base_bounds, g_cfg.eye_width, g_cfg.eye_height, next_frame, jx_tan, jy_tan);
    }

    auto lens_ctor = reinterpret_cast<LensCtor12Fn>(g_addrs.lens_ctor_12);
    auto set_pose  = reinterpret_cast<PoseSetterFn>(g_addrs.pose_setter);
    auto submit    = reinterpret_cast<ViewSubmitFn>(g_addrs.view_descriptor_submit);

    void* views[2] = {left_view, right_view};
    bool eye_ok[2] = {false, false};

    for (unsigned idx = 0; idx < 2; ++idx) {
        Descriptor eye_desc = main_desc;
        const EyeFrustum& ef = stereo.eyes[idx];
        const float jitter_x = g_cfg.halton_taa ? jx_tan : 0.0f;
        const float jitter_y = g_cfg.halton_taa ? jy_tan : 0.0f;

        lens_ctor(
            &eye_desc,
            main_desc.near_z(),
            main_desc.far_z(),
            ef.bounds.left + (g_cfg.halton_taa ? jx_tan : 0.0f),
            ef.bounds.right + (g_cfg.halton_taa ? jx_tan : 0.0f),
            ef.bounds.top + (g_cfg.halton_taa ? jy_tan : 0.0f),
            ef.bounds.bottom + (g_cfg.halton_taa ? jy_tan : 0.0f),
            0.0f,
            0.0f,
            jitter_x,
            jitter_y,
            false,
            false);
        set_pose(&eye_desc, ef.pose.data(), 0);

        if (valid_descriptor(eye_desc)) {
            submit(views[idx], &eye_desc);
            eye_ok[idx] = true;
        }
    }

    if (eye_ok[0] && eye_ok[1]) {
        const uint64_t frame_num = g_frame_counter.fetch_add(1, std::memory_order_acq_rel) + 1;
        SbsCompositor::instance().notify_stereo_pair_submitted(frame_num);
        if (frame_num == 1) {
            const float w_tan = base_bounds.right - base_bounds.left;
            const float h_tan = base_bounds.bottom - base_bounds.top;
            const float aspect = (h_tan > 1e-6f) ? (w_tan / h_tan) : 0.0f;
            Logger::instance().write(
                "[flat3d-sm2] main_desc frustum l=%.4f r=%.4f t=%.4f b=%.4f aspect=%.3f",
                static_cast<double>(base_bounds.left),
                static_cast<double>(base_bounds.right),
                static_cast<double>(base_bounds.top),
                static_cast<double>(base_bounds.bottom),
                static_cast<double>(aspect));
        }
        if (frame_num <= 5 || (frame_num % 300) == 0) {
            Logger::instance().write(
                "[flat3d-sm2] frame=%llu left_eye=rendered right_eye=rendered ipd_mm=%.1f conv_m=%.2f sbs=%ux%u",
                static_cast<unsigned long long>(frame_num),
                static_cast<double>(g_cfg.ipd_mm),
                static_cast<double>(g_cfg.convergence_m),
                g_cfg.sbs_width,
                g_cfg.sbs_height);
        }
    }
}

/** @brief `offscreen_render_setup` (`0x2d01600`) hook placing both stereo eye views before jobs build. */
uint8_t hk_offscreen_render_setup() noexcept {
    place_eyes();
    return g_orig_render_offscreen();
}

/**
 * @brief `view_maintenance` (`0x2c9c780`) hook managing `1920x1080` off-screen eye view creation,
 *        pool-reload ownership checks, graceful retirement, and D3D12 color target registration.
 */
void hk_view_maintenance(void* manager) noexcept {
    const bool is_primary_mgr =
        (reinterpret_cast<uintptr_t>(manager) == g_addrs.view_context_manager_global);

    if (is_primary_mgr && g_running.load(std::memory_order_acquire)) {
        // Forget any eye view dropped across a level load / pool reset.
        for (unsigned i = 0; i < 2; ++i) {
            if (void* existing = g_eye_views[i].load(std::memory_order_acquire);
                existing && !is_owned_offscreen_view(existing)) {
                g_eye_views[i].store(nullptr, std::memory_order_release);
                forget_eye_look(i);
                g_eye_resources[i].store(nullptr, std::memory_order_release);
                SbsCompositor::instance().register_eye_texture(i, nullptr);
                g_attempted_create = false;
            }
        }

        const uintptr_t primary = read_ptr(g_addrs.view_context_manager_global);
        Descriptor main_desc{};
        const bool primary_ready =
            primary && rva::safe_read_bytes(primary, &main_desc, sizeof(main_desc)) &&
            valid_descriptor(main_desc);

        if (primary_ready && !g_stopping.load(std::memory_order_acquire) && !g_attempted_create) {
            g_attempted_create = true;
            static constexpr const char* kEyeNames[2] = {
                "flat3d sm2 left eye",
                "flat3d sm2 right eye",
            };
            auto create_view = reinterpret_cast<CreateOffscreenFn>(g_addrs.create_offscreen_view);
            // When ray_tracing_eyes is false (default), omit ray-tracing view bits and use stock
            // off-screen raster flags (28) with active post-processing profile flag (0x480).
            const uint32_t view_flags = g_cfg.ray_tracing_eyes ? 30u : 28u;

            for (unsigned i = 0; i < 2; ++i) {
                if (!g_eye_views[i].load(std::memory_order_relaxed)) {
                    ViewSettings settings{};
                    settings.name     = kEyeNames[i];
                    settings.near_z   = main_desc.near_z();
                    settings.far_z    = main_desc.far_z();
                    settings.fov_deg  = 90.0f;
                    settings.width    = g_cfg.eye_width;
                    settings.height   = g_cfg.eye_height;
                    settings.flags    = view_flags;
                    settings.owner    = nullptr;
                    settings.kind     = 2;
                    settings.index    = -1;

                    g_creating_eye_view = true;
                    void* created = create_view(manager, &settings);
                    g_creating_eye_view = false;
                    if (created) {
                        if (g_cfg.eye_occlusion && g_addrs.occlusion_builder) {
                            reinterpret_cast<void (*)(void*)>(g_addrs.occlusion_builder)(created);
                        }
                        InterlockedOr(
                            reinterpret_cast<volatile LONG*>(
                                reinterpret_cast<uintptr_t>(created) + kViewProfileFlagsOffset),
                            kProfileActiveExposureFlags);
                        g_eye_views[i].store(created, std::memory_order_release);
                        forget_eye_look(i);
                        Logger::instance().write(
                            "[flat3d-sm2] created offscreen eye[%u] %ux%u kind=%u view=%p occlusion=0x%llx",
                            i,
                            g_cfg.eye_width,
                            g_cfg.eye_height,
                            settings.kind,
                            created,
                            static_cast<unsigned long long>(
                                read_ptr(reinterpret_cast<uintptr_t>(created) + 0x1a00)));
                    } else {
                        Logger::instance().write(
                            "[flat3d-sm2] warning: create_offscreen_view returned null for eye[%u]",
                            i);
                    }
                }
            }
        }

        if (g_stopping.load(std::memory_order_acquire)) {
            for (unsigned i = 0; i < 2; ++i) {
                if (void* eye = g_eye_views[i].exchange(nullptr, std::memory_order_acq_rel)) {
                    if (is_owned_offscreen_view(eye)) {
                        InterlockedOr(
                            reinterpret_cast<volatile LONG*>(
                                reinterpret_cast<uintptr_t>(eye) + kViewRetireFlagsOffset),
                            1L);
                    }
                }
            }
        }
    }

    g_orig_view_maintenance(manager);

    if (!is_primary_mgr || !g_running.load(std::memory_order_acquire)) {
        return;
    }

    for (unsigned i = 0; i < 2; ++i) {
        void* eye = g_eye_views[i].load(std::memory_order_acquire);
        if (!eye || !is_owned_offscreen_view(eye)) {
            continue;
        }
        if (ID3D12Resource* res = try_unwrap_eye_d3d12_resource(reinterpret_cast<uintptr_t>(eye))) {
            if (g_eye_resources[i].exchange(res, std::memory_order_acq_rel) != res) {
                SbsCompositor::instance().register_eye_texture(i, res);
            }
        }
    }
    poll_coherent_ui_resource();
}

} // namespace

StereoRig& StereoRig::instance() noexcept {
    static StereoRig rig;
    return rig;
}

bool StereoRig::start(const Config& cfg, const rva::ResolvedAddresses& addrs) noexcept {
    if (g_running.load(std::memory_order_acquire)) {
        return true;
    }
    g_cfg = cfg;
    g_addrs = addrs;
    g_stopping.store(false, std::memory_order_release);
    g_attempted_create = false;

    if (!detour::install_inline(
            reinterpret_cast<void*>(g_addrs.render_alloc_ring_create),
            reinterpret_cast<void*>(&hk_render_alloc_ring_create),
            reinterpret_cast<void**>(&g_orig_ring_create))) {
        Logger::instance().write("[flat3d-sm2] refused: could not detour render_alloc_ring_create");
        return false;
    }
    if (!detour::install_inline(
            reinterpret_cast<void*>(g_addrs.view_maintenance),
            reinterpret_cast<void*>(&hk_view_maintenance),
            reinterpret_cast<void**>(&g_orig_view_maintenance))) {
        Logger::instance().write("[flat3d-sm2] refused: could not detour view_maintenance");
        return false;
    }
    if (!detour::install_inline(
            reinterpret_cast<void*>(g_addrs.offscreen_render_setup),
            reinterpret_cast<void*>(&hk_offscreen_render_setup),
            reinterpret_cast<void**>(&g_orig_render_offscreen))) {
        Logger::instance().write("[flat3d-sm2] refused: could not detour offscreen_render_setup");
        return false;
    }
    if (!detour::install_inline(
            reinterpret_cast<void*>(g_addrs.display_setup),
            reinterpret_cast<void*>(&hk_display_setup),
            reinterpret_cast<void**>(&g_orig_display_setup))) {
        Logger::instance().write("[flat3d-sm2] refused: could not detour display_setup");
        return false;
    }
    if (g_addrs.occlusion_query_pool_init &&
        !detour::install_inline(
            reinterpret_cast<void*>(g_addrs.occlusion_query_pool_init),
            reinterpret_cast<void*>(&hk_occlusion_query_pool_init),
            reinterpret_cast<void**>(&g_orig_occ_query_pool_init))) {
        Logger::instance().write("[flat3d-sm2] warning: could not detour occlusion_query_pool_init");
    }

    if (g_cfg.rest_main_view && g_cfg.rest_main_view_marks) {
        static constexpr uint8_t kSetupModelsEntry[] = {0x48, 0x89, 0x5c, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10,
                                                        0x57, 0x48, 0x83, 0xec, 0x30, 0x48, 0x8b, 0x02, 0x48, 0x8b,
                                                        0xf9, 0x48, 0x89, 0x01};
        auto* const sm = reinterpret_cast<uint8_t*>(g_addrs.module_base + kSetupModelsRva);
        const bool ok = std::memcmp(sm, kSetupModelsEntry, sizeof(kSetupModelsEntry)) == 0 &&
            detour::install_inline(sm, reinterpret_cast<void*>(&hk_setup_models),
                                   reinterpret_cast<void**>(&g_orig_setup_models));
        Logger::instance().write("[flat3d-sm2] rest main view: setupModels hook %s", ok ? "installed" : "refused");
    }
    if (g_cfg.rest_main_view) {
        static constexpr uint8_t kRestComputeEntry[] = {
            0x48, 0x89, 0x5c, 0x24, 0x08, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55,
            0x41, 0x56, 0x41, 0x57, 0x48, 0x8d, 0xac, 0x24, 0x10, 0xe9, 0xff, 0xff};
        auto* const rc = reinterpret_cast<uint8_t*>(g_addrs.module_base + kRestComputePassRva);
        bool ok = std::memcmp(rc, kRestComputeEntry, sizeof(kRestComputeEntry)) == 0 &&
            rc[0x33] == 0x48 && rc[0x34] == 0x8b && rc[0x35] == 0x1d;
        if (ok) {
            int32_t disp = 0;
            std::memcpy(&disp, rc + 0x36, sizeof(disp));
            const uintptr_t global_va = reinterpret_cast<uintptr_t>(rc + 0x3a) + static_cast<intptr_t>(disp);
            g_rest_compute_view_global.store(global_va, std::memory_order_release);
            ok = detour::install_inline(rc, reinterpret_cast<void*>(&hk_rest_compute_pass),
                                        reinterpret_cast<void**>(&g_orig_rest_compute_pass));
        }
        Logger::instance().write("[flat3d-sm2] rest main view: compute pass guard %s", ok ? "installed" : "refused");
        const bool ss_ok = g_addrs.submit_scene != 0 &&
            detour::install_inline(
                reinterpret_cast<void*>(g_addrs.submit_scene),
                reinterpret_cast<void*>(&hk_submit_scene),
                reinterpret_cast<void**>(&g_orig_submit_scene));
        const bool sp_ok = g_addrs.submit_render_pass != 0 &&
            detour::install_inline(
                reinterpret_cast<void*>(g_addrs.submit_render_pass),
                reinterpret_cast<void*>(&hk_submit_render_pass),
                reinterpret_cast<void**>(&g_orig_submit_render_pass));
        g_ui_only_hooks_ready.store(ss_ok && sp_ok, std::memory_order_release);
        Logger::instance().write(
            "[flat3d-sm2] rest main view: UI-only SubmitScene=%s submit_render_pass=%s query_ui_mode=%p",
            ss_ok ? "installed" : "refused",
            sp_ok ? "installed" : "refused",
            reinterpret_cast<void*>(g_addrs.query_ui_mode));
    }
    if (g_cfg.eye_srgb_overlay || g_cfg.eye_tone_generic_fix ||
        (g_cfg.rest_main_view && g_cfg.rest_main_view_ui)) {
        static constexpr uint8_t kEnqueueEntry[] = {0x48, 0x89, 0x5c, 0x24, 0x08, 0x48, 0x89, 0x6c, 0x24, 0x10};
        static constexpr uint8_t kToneEntry[] = {0x48, 0x8b, 0xc4, 0x48, 0x89, 0x50, 0x10};
        const auto* enq = reinterpret_cast<const uint8_t*>(g_addrs.module_base + kEnqueueCmdRva);
        const auto* tone = reinterpret_cast<const uint8_t*>(g_addrs.module_base + kToneRva);
        const bool enq_ok = std::memcmp(enq, kEnqueueEntry, sizeof(kEnqueueEntry)) == 0;
        // SM2VR's tone tweak (genericView = 0, eye viewport) is opt-in: on its own it left the white block; with
        // the enqueue it made the eyes bake the UI a second time, shifted, with or without the viewport copy, and
        // it does not fix the white 3D map ground (live tests 2026-12-15).
        const bool tone_ok = !g_cfg.eye_tone_generic_fix ||
            (std::memcmp(tone, kToneEntry, sizeof(kToneEntry)) == 0 &&
             detour::install_inline(const_cast<uint8_t*>(tone), reinterpret_cast<void*>(&hk_tone),
                                   reinterpret_cast<void**>(&g_orig_tone)));
        if (enq_ok && tone_ok) {
            g_enqueue_cmd = reinterpret_cast<EnqueueCmdFn>(const_cast<uint8_t*>(enq));
        }
        Logger::instance().write("[flat3d-sm2] eye sRGB overlay fix: enqueue=%d tone=%d (ini eye_srgb_overlay=%d eye_tone_generic_fix=%d)",
                                 enq_ok ? 1 : 0, tone_ok ? 1 : 0,
                                 g_cfg.eye_srgb_overlay ? 1 : 0, g_cfg.eye_tone_generic_fix ? 1 : 0);
    }

    g_running.store(true, std::memory_order_release);
    Logger::instance().write(
        "[flat3d-sm2] stereo rig armed (ipd_mm=%.1f conv_m=%.2f eye=%ux%u sbs=%ux%u fallbacks=%u)",
        static_cast<double>(g_cfg.ipd_mm),
        static_cast<double>(g_cfg.convergence_m),
        g_cfg.eye_width,
        g_cfg.eye_height,
        g_cfg.sbs_width,
        g_cfg.sbs_height,
        g_addrs.pattern_fallbacks_used);
    return true;
}

void StereoRig::stop() noexcept {
    g_ui_only_primary.store(0, std::memory_order_release);
    rest_game_view(0, false);
    g_coherent_ui_resource.store(nullptr, std::memory_order_release);
    g_stopping.store(true, std::memory_order_release);
    reset_eye_map_look();
    g_running.store(false, std::memory_order_release);
}

uint64_t StereoRig::rendered_frames() const noexcept {
    return g_frame_counter.load(std::memory_order_acquire);
}

ID3D12Resource* StereoRig::eye_resource(unsigned eye_index) const noexcept {
    return eye_index < 2 ? g_eye_resources[eye_index].load(std::memory_order_acquire) : nullptr;
}

} // namespace sm2sbs
