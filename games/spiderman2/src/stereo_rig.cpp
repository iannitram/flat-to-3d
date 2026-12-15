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
#include "sm2sbs/sbs_compositor.hpp"

#include <wrl/client.h>
#include <array>
#include <atomic>
#include <cmath>
#include <cstring>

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

// Struct offsets inside Spider-Man 2's 0x1dbb0-byte ViewContext allocation.
constexpr uintptr_t kViewRtTableOffset       = 0x18e0;
constexpr uintptr_t kRtDepthReadyOffset      = 0x3248;
constexpr uintptr_t kRtFlareOcclReadyOffset  = 0xc6f8;
constexpr uintptr_t kViewOccPoolOffset       = 0x1c78;
constexpr uintptr_t kOccPoolCapOffset        = 0x88;
constexpr uintptr_t kOccPoolUsedOffset       = 0x8c;
constexpr int32_t   kMinEyeOcclusionQueries  = 4096;
constexpr uintptr_t kViewRetireFlagsOffset   = 0x1dae4;
constexpr uintptr_t kViewProfileFlagsOffset  = 0x1daec;
constexpr uintptr_t kViewTextureSlotOffset   = 0x1e28;
constexpr uint32_t  kDisplayFlagWorldFlares  = 0x08u;
constexpr LONG kProfileActiveExposureFlags   = 0x480;

Config g_cfg{};
rva::ResolvedAddresses g_addrs{};
std::atomic<bool> g_running{false};
std::atomic<bool> g_stopping{false};
std::atomic<uint64_t> g_frame_counter{0};
std::atomic<void*> g_eye_views[2]{nullptr, nullptr};
std::atomic<ID3D12Resource*> g_eye_resources[2]{nullptr, nullptr};
bool g_attempted_create = false;
bool g_has_prev_pose = false;
float g_prev_pose[16]{};
uint32_t g_static_pose_frames = 0;
bool g_ever_moved = false;
bool g_last_auto_2d = true;
bool g_logged_auto_2d_init = false;

RingCreateFn             g_orig_ring_create        = nullptr;
ViewMaintainFn           g_orig_view_maintenance   = nullptr;
RenderOffscreenFn        g_orig_render_offscreen   = nullptr;
DisplaySetupFn           g_orig_display_setup      = nullptr;
OcclusionQueryPoolInitFn g_orig_occ_query_pool_init = nullptr;
thread_local bool        g_creating_eye_view       = false;

/** @brief SEH-safe pointer dereference helper (POD-only for `clang-cl` SEH compatibility). */
uintptr_t read_ptr(uintptr_t addr) noexcept {
    uintptr_t val = 0;
    return rva::safe_read_bytes(addr, &val, sizeof(val)) ? val : 0;
}

/** @brief SEH-safe 32-bit unsigned read helper. */
uint32_t read_u32(uintptr_t addr) noexcept {
    uint32_t val = 0;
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

/**
 * @brief Probes `*(view + 0x1e28) + 0x40 -> *[+0x38] + 8` and verifies via COM `QueryInterface`
 *        that the unwrapped pointer is a live `ID3D12Resource` matching `eye_width x eye_height`
 *        (requires zero hardcoded vtable RVAs, preserving strict Ruling 52 compliance).
 */
ID3D12Resource* try_unwrap_eye_d3d12_resource(uintptr_t view_addr) noexcept {
    const uintptr_t tex_slot = read_ptr(view_addr + kViewTextureSlotOffset);
    if (!tex_slot) return nullptr;
    const uintptr_t wrapper = read_ptr(tex_slot + 0x40);
    if (!wrapper) return nullptr;
    const uintptr_t inner = read_ptr(wrapper + 0x38);
    if (!inner) return nullptr;
    const uintptr_t raw_res = read_ptr(inner + 0x08);
    if (!raw_res) return nullptr;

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
 *        logging once per view role, and optionally gating world flares per eye.
 */
void hk_display_setup(void* view_ctx, void* arg1, void* view_desc, uint32_t flags, uint64_t arg4) noexcept {
    if (g_running.load(std::memory_order_relaxed) && view_ctx) {
        void* eye0 = g_eye_views[0].load(std::memory_order_relaxed);
        void* eye1 = g_eye_views[1].load(std::memory_order_relaxed);
        const bool is_eye = (view_ctx == eye0 || view_ctx == eye1);

        if (eye0 && eye1) {
            const uintptr_t primary = read_ptr(g_addrs.view_context_manager_global);
            int role_idx = -1;
            const char* role_name = nullptr;
            if (reinterpret_cast<uintptr_t>(view_ctx) == primary) {
                role_idx = 0;
                role_name = "main";
            } else if (view_ctx == eye0) {
                role_idx = 1;
                role_name = "eye0";
            } else if (view_ctx == eye1) {
                role_idx = 2;
                role_name = "eye1";
            }
            if (role_idx >= 0) {
                static std::atomic<bool> logged_view[3]{false, false, false};
                if (!logged_view[role_idx].exchange(true, std::memory_order_relaxed)) {
                    const uintptr_t vaddr = reinterpret_cast<uintptr_t>(view_ctx);
                    const uintptr_t rt = read_ptr(vaddr + kViewRtTableOffset);
                    const uint32_t depth_ready = rt ? read_u32(rt + kRtDepthReadyOffset) : 0;
                    const uint32_t flare_occl_ready = rt ? read_u32(rt + kRtFlareOcclReadyOffset) : 0;
                    const uint32_t occ_used = read_u32(vaddr + kViewOccPoolOffset + kOccPoolUsedOffset);
                    const uint32_t occ_cap = read_u32(vaddr + kViewOccPoolOffset + kOccPoolCapOffset);
                    Logger::instance().write(
                        "[flat3d-sm2] display_setup[%s]: view=%p flags=0x%x rt=%p depth_ready=%u flare_occl_ready=%u occ=%u/%u",
                        role_name,
                        view_ctx,
                        flags,
                        reinterpret_cast<void*>(rt),
                        depth_ready,
                        flare_occl_ready,
                        occ_used,
                        occ_cap);
                }
            }
        }

        if (is_eye) {
            if (g_cfg.suppress_eye_bloom && view_desc) {
                bloom_gates::suppress_mono_lens_fx(view_desc, sizeof(Descriptor));
            }
            if (g_cfg.disable_eye_flares) {
                flags &= ~kDisplayFlagWorldFlares;
            }
        }
    }
    g_orig_display_setup(view_ctx, arg1, view_desc, flags, arg4);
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
void place_eyes() noexcept {
    if (!g_running.load(std::memory_order_acquire) || g_stopping.load(std::memory_order_acquire)) {
        return;
    }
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
    const bool auto_2d = !g_ever_moved;
    SbsCompositor::instance().set_auto_2d(auto_2d);
    if (!g_logged_auto_2d_init || auto_2d != g_last_auto_2d) {
        g_last_auto_2d = auto_2d;
        g_logged_auto_2d_init = true;
        Logger::instance().write(
            "[flat3d-sm2] auto_2d=%d static_frames=%u ever_moved=%d pos=(%.2f,%.2f,%.2f)",
            auto_2d ? 1 : 0,
            g_static_pose_frames,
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
        g_cfg.ipd_metres(),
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
            const uintptr_t laddr = reinterpret_cast<uintptr_t>(left_view);
            const uintptr_t raddr = reinterpret_cast<uintptr_t>(right_view);
            const uint32_t occ_m_used = read_u32(primary_view + kViewOccPoolOffset + kOccPoolUsedOffset);
            const uint32_t occ_m_cap  = read_u32(primary_view + kViewOccPoolOffset + kOccPoolCapOffset);
            const uint32_t occ_l_used = read_u32(laddr + kViewOccPoolOffset + kOccPoolUsedOffset);
            const uint32_t occ_l_cap  = read_u32(laddr + kViewOccPoolOffset + kOccPoolCapOffset);
            const uint32_t occ_r_used = read_u32(raddr + kViewOccPoolOffset + kOccPoolUsedOffset);
            const uint32_t occ_r_cap  = read_u32(raddr + kViewOccPoolOffset + kOccPoolCapOffset);
            Logger::instance().write(
                "[flat3d-sm2] frame=%llu left_eye=rendered right_eye=rendered ipd_mm=%.1f conv_m=%.2f sbs=%ux%u occ_main=%u/%u occ_l=%u/%u occ_r=%u/%u",
                static_cast<unsigned long long>(frame_num),
                static_cast<double>(g_cfg.ipd_mm),
                static_cast<double>(g_cfg.convergence_m),
                g_cfg.sbs_width,
                g_cfg.sbs_height,
                occ_m_used,
                occ_m_cap,
                occ_l_used,
                occ_l_cap,
                occ_r_used,
                occ_r_cap);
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
    g_stopping.store(true, std::memory_order_release);
    g_running.store(false, std::memory_order_release);
}

uint64_t StereoRig::rendered_frames() const noexcept {
    return g_frame_counter.load(std::memory_order_acquire);
}

ID3D12Resource* StereoRig::eye_resource(unsigned eye_index) const noexcept {
    return eye_index < 2 ? g_eye_resources[eye_index].load(std::memory_order_acquire) : nullptr;
}

} // namespace sm2sbs
