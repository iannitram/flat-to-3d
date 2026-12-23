// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) two real views in one frame (#446, ruling 78).
//
// Every site comes from `two_views::kSites` and must match exactly once in `.text` (ruling 52).
// All of them are found and written in `DllMain` of a static load: `DS2.exe` imports
// `version.dll`, so the loader attaches this DLL while it resolves the exe's imports, before the
// exe's entry point runs and before any game thread exists. Nothing else can be executing the
// code being written, so no thread suspension is needed. The install itself only reads PE
// headers, scans `.text` (fixed tables, no allocation), allocates the trampoline with
// `VirtualAlloc`, and writes with `VirtualProtect` / `memcpy` / `FlushInstructionCache`. Its
// results go into a static record and are logged on the first normal `version.dll` call.
//
// The hook passes the game's view set through unchanged until the ini has been read, and
// whenever `stereo_mode` is not `dual` or F9 has switched to flat.

#include <windows.h>
#include <d3d12.h>

#include <atomic>
#include <cstring>

#include "ds2sbs/code_patch.hpp"
#include "ds2sbs/pattern_scan.hpp"
#include "ds2sbs/runtime.hpp"
#include "ds2sbs/two_views.hpp"

namespace ds2sbs {
namespace {

using two_views::kSiteCount;
using two_views::kSites;
using two_views::Site;
using two_views::SiteKind;

using SourceSetFn = std::uint64_t (*)(void*, void*, void*, void*, void*, void*, void*, void*);
using CreateOrResizeTargetsFn = void (*)(void*, const void*);
using UiCompositeFn = void (*)(std::uint64_t, std::uint64_t, std::uint64_t, std::uint64_t,
                               std::uint64_t, std::uint64_t, std::uint64_t, std::uint64_t);
using FinalTonemapFn = void (*)(void*, void*, void*, void*, void*);
using AutoExposureFn = void (*)(void*, void*, const float*, void*, std::uint64_t, std::uint64_t,
                                std::uint64_t, std::uint64_t, std::uint64_t, std::uint64_t,
                                std::uint64_t, std::uint64_t);
using VolumetricFogResolveFn = void (*)(const void*);
using VolFogRecordViewFn = void (*)(void*, void*, const void*);
using VolumetricCloudsFn = std::uint8_t (*)(void*, const void*);
using VolumetricCloudsComputeFn = void (*)(const void*);
using VolCloudsRecordViewFn = void (*)(void*, void*, void*, const void*);
using SceneRefractionMipFn = std::uint8_t (*)(void*, const void*);
using RefractionRecordViewFn = void (*)(void*, std::uint64_t, void*, const void*, const void*,
                                        void*);
using AmdSpdSceneColorFn = void (*)(void*, void*, void*, void*, void*);
using ScreenSpaceShadowsFn = void* (*)(void*, void*, const void*, void*, void*, void*, void*,
                                       const void*, void*, const void*);
using ScreenSpaceShadowPartitionFn = void* (*)(float*, const float*, std::uint64_t,
                                               const two_views::ViewRect*, std::uint64_t);
using ScreenSpaceShadowCamMatrixFn = void* (*)(void*, const void*, std::uint64_t, std::uint64_t);
using BuildPerViewCbFn = void (*)(void*, const void*, const two_views::ViewRect*, const void*,
                                  std::uint64_t, std::uint64_t);
using StencilHighlightRenderFn = void (*)(void*, void*, const void*);
using StencilHighlightBlitFn = void (*)(void*, void*, const float*, const float*, const float*,
                                        std::uint64_t, const float*);
using SetFromFrustumFn = bool (*)(decima::CameraState*, const decima::ViewFrustumInfo*);
using RecordFromCameraFn = void (*)(void*, const void*, const void*);

SourceSetFn g_orig_source_set = nullptr;
CreateOrResizeTargetsFn g_orig_create_or_resize_targets = nullptr;
UiCompositeFn g_orig_ui_composite = nullptr;
FinalTonemapFn g_orig_final_tonemap = nullptr;
AutoExposureFn g_orig_auto_exposure = nullptr;
VolumetricFogResolveFn g_orig_volfog_resolve = nullptr;
VolFogRecordViewFn g_orig_volfog_record_view = nullptr;
VolumetricCloudsFn g_orig_volumetric_clouds = nullptr;
VolumetricCloudsComputeFn g_volclouds_compute = nullptr;  // game function called by VolumetricCloudsJob
VolCloudsRecordViewFn g_orig_volclouds_record_view = nullptr;
SceneRefractionMipFn g_orig_scene_refraction_mip = nullptr;
RefractionRecordViewFn g_orig_refract_record_view = nullptr;
AmdSpdSceneColorFn g_orig_amd_spd_scene_color = nullptr;
ScreenSpaceShadowsFn g_orig_screen_space_shadows = nullptr;
ScreenSpaceShadowPartitionFn g_orig_ss_shadow_partition = nullptr;
ScreenSpaceShadowCamMatrixFn g_orig_ss_shadow_cam_matrix = nullptr;
BuildPerViewCbFn g_orig_build_per_view_cb = nullptr;
StencilHighlightRenderFn g_orig_stencil_highlight_render = nullptr;
StencilHighlightBlitFn g_orig_stencil_highlight_blit = nullptr;
SetFromFrustumFn g_set_from_frustum = nullptr;      // the game's own function (not hooked)
RecordFromCameraFn g_record_from_camera = nullptr;  // the game's own function (not hooked)
std::uint8_t* const* g_view_mode_array = nullptr;   // global pointer to a per-view mode byte array
std::uint32_t* g_post_mask = nullptr;               // #511: PostProcessor feature bitmask
const std::int32_t* g_main_view_index = nullptr;    // #530: global main-view index (default 0)

std::atomic<bool> g_hook_live{false};      // the jump is in place and the call targets resolved
std::atomic<bool> g_config_ready{false};   // the ini has been read
std::atomic<bool> g_active{false};
std::uint64_t g_single_view_frames = 0;  // render thread only
std::atomic<std::uint32_t> g_volfog_hits{0};
std::atomic<std::uint32_t> g_vclouds_hits{0};
std::atomic<std::uint32_t> g_vcjob_hits{0};
std::atomic<std::uint32_t> g_refract_hits{0};
std::atomic<std::uint32_t> g_spd_hits{0};
std::atomic<std::uint32_t> g_ssp_hits{0};
std::atomic<std::uint32_t> g_shl_hits{0};
std::atomic<float> g_two_eye_width{0.0f};
const void* g_fog_job_views[2]{};
std::atomic<bool> g_fog_job_two_eyes{false};
const void* g_cloud_job_views[2]{};
std::atomic<bool> g_cloud_job_two_eyes{false};
constexpr std::size_t kRuntimeViewCopySize = 0x1300;
const void* g_refract_job_views[2]{};
std::atomic<bool> g_refract_job_two_eyes{false};
alignas(16) std::uint8_t g_refract_full_view[kRuntimeViewCopySize]{};
alignas(16) std::uint8_t g_cloud_eye_history[2][two_views::kVolCloudsHistorySize]{};
bool g_cloud_eye_valid[2]{false, false};

// The user's RenderSystem AA / DRS values, saved when two views turn on, put back when they stop.
struct SavedRenderState {
    bool saved = false;
    std::int32_t aa_mode = 0;
    std::uint8_t drs_on = 0;
    float drs_scale = 1.0f;
    float drs_active_scale = 1.0f;
    std::uint32_t post_mask = 0;
};
SavedRenderState g_saved_render{};  // render thread only

// The set passed instead of the game's. The consumer copies what it needs during the call.
alignas(16) std::uint8_t g_records[2][two_views::kRecordSize]{};
two_views::ViewSet g_two_set{};

// ---- Install record (written in DllMain, read when logging later) ----
enum class SiteState : std::uint8_t { NotScanned, Found, NotUnique, BytesDiffer, BadEntry };
constexpr std::size_t kMaxSiteBytes = 32;

struct FoundSite {
    SiteState state = SiteState::NotScanned;
    std::size_t matches = 0;
    std::size_t rva = 0;
    std::uint8_t* at = nullptr;
    std::uint8_t old_bytes[kMaxSiteBytes]{};
    std::uint8_t new_bytes[kMaxSiteBytes]{};
    std::size_t len = 0;
};

enum class InstallState : std::uint8_t {
    NotRun,
    NoTextSection,
    SitesMissing,
    NotResolved,
    TrampolineFailed,
    Blocked,   // another required site (StreamingManager) failed first; nothing written
    Prepared,  // all sites found, nothing written yet
    WriteFailed,
    Installed,
};

struct InstallRecord {
    InstallState state = InstallState::NotRun;
    FoundSite sites[kSiteCount]{};
    patch::CodeWrite writes[patch::kMaxWrites]{};
    std::size_t write_count = 0;
    patch::ApplyResult apply{};
    std::uint8_t hook_jump[64]{};
    std::uint8_t* trampoline = nullptr;
    std::size_t hook_index = 0;
    std::uint8_t crt_hook_jump[64]{};
    std::uint8_t* crt_trampoline = nullptr;
    std::size_t crt_hook_index = 0;
    std::uint8_t ui_hook_jump[64]{};
    std::uint8_t* ui_trampoline = nullptr;
    std::size_t ui_hook_index = 0;
    std::uint8_t tm_hook_jump[64]{};
    std::uint8_t* tm_trampoline = nullptr;
    std::size_t tm_hook_index = 0;
    std::uint8_t ae_hook_jump[64]{};
    std::uint8_t* ae_trampoline = nullptr;
    std::size_t ae_hook_index = 0;
    std::uint8_t vf_hook_jump[64]{};
    std::uint8_t* vf_trampoline = nullptr;
    std::size_t vf_hook_index = 0;
    std::uint8_t vfr_hook_jump[64]{};
    std::uint8_t* vfr_trampoline = nullptr;
    std::size_t vfr_hook_index = 0;
    std::uint8_t vc_hook_jump[64]{};
    std::uint8_t* vc_trampoline = nullptr;
    std::size_t vc_hook_index = 0;
    std::uint8_t vcj_hook_jump[64]{};
    std::size_t vcj_hook_index = 0;
    std::uint8_t vcr_hook_jump[64]{};
    std::uint8_t* vcr_trampoline = nullptr;
    std::size_t vcr_hook_index = 0;
    std::uint8_t srm_hook_jump[64]{};
    std::uint8_t* srm_trampoline = nullptr;
    std::size_t srm_hook_index = 0;
    std::uint8_t rrv_hook_jump[64]{};
    std::uint8_t* rrv_trampoline = nullptr;
    std::size_t rrv_hook_index = 0;
    std::uint8_t spd_hook_jump[64]{};
    std::uint8_t* spd_trampoline = nullptr;
    std::size_t spd_hook_index = 0;
    std::uint8_t sss_hook_jump[64]{};
    std::uint8_t* sss_trampoline = nullptr;
    std::size_t sss_hook_index = 0;
    std::uint8_t ssp_hook_jump[64]{};
    std::uint8_t* ssp_trampoline = nullptr;
    std::size_t ssp_hook_index = 0;
    std::uint8_t ssc_hook_jump[64]{};
    std::uint8_t* ssc_trampoline = nullptr;
    std::size_t ssc_hook_index = 0;
    std::uint8_t bvc_hook_jump[64]{};
    std::uint8_t* bvc_trampoline = nullptr;
    std::size_t bvc_hook_index = 0;
    std::uint8_t sh_hook_jump[64]{};
    std::uint8_t* sh_trampoline = nullptr;
    std::size_t sh_hook_index = 0;
    std::uint8_t shb_hook_jump[64]{};
    std::uint8_t* shb_trampoline = nullptr;
    std::size_t shb_hook_index = 0;
    std::size_t patch_count = 0;
    const char* blocked_reason = nullptr;
};
InstallRecord g_install{};

// Parses fixed hex bytes (no wildcards) into `out`; returns the count, or -1.
int ParseBytes(const char* hex, std::uint8_t* out, std::size_t cap) noexcept {
    if (hex == nullptr || hex[0] == '\0') {
        return 0;
    }
    const auto parsed = pattern::ParsePattern(hex);
    if (!parsed.has_value() || parsed->size() > cap) {
        return -1;
    }
    for (std::size_t i = 0; i < parsed->size(); ++i) {
        if ((*parsed)[i].wildcard) return -1;
        out[i] = (*parsed)[i].value;
    }
    return static_cast<int>(parsed->size());
}

// One eye's camera into a view record, with the game's own builders: the frustum is offset for the
// eye, CameraState::SetFromViewFrustumInfo builds the camera, RecordFromCamera fills the record's
// camera fields (including the CamSnap the GPU reads), and the previous CamSnap gets the current
// one so the eye has no motion against another eye's history.
bool RebuildEyeCamera(std::uint8_t* rec, double eye_offset_m, double convergence_m) {
    __try {
        decima::ViewFrustumInfo vf;
        std::memcpy(&vf, rec + two_views::kRecordFrustum, sizeof(vf));
        two_views::OffsetEyeFrustum(vf, eye_offset_m, convergence_m);
        alignas(16) std::uint8_t cam[two_views::kCameraStateBufferSize]{};
        if (!g_set_from_frustum(reinterpret_cast<decima::CameraState*>(cam), &vf)) return false;
        g_record_from_camera(rec, cam, rec + two_views::kRecordRect);
        std::memcpy(rec + two_views::kRecordPrevCamSnap, rec + two_views::kRecordCamSnap,
                    two_views::kCamSnapSize);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

// Builds the two-record set from the game's one-record set. False leaves the game's set in use.
bool BuildTwoViews(const two_views::ViewSet* game, double half_ipd_m, double convergence_m) {
    __try {
        if (game->count != 1 || game->records == nullptr) {
            return false;
        }
        std::memcpy(g_records[0], game->records, two_views::kRecordSize);
        std::memcpy(g_records[1], game->records, two_views::kRecordSize);
        *reinterpret_cast<std::int32_t*>(g_records[1] + two_views::kRecordViewIndex) = 1;

        two_views::ViewRect full{};
        std::memcpy(&full, g_records[0] + two_views::kRecordRect, sizeof(full));
        two_views::ViewRect left{};
        two_views::ViewRect right{};
        if (!two_views::SplitSideBySide(full, left, right)) {
            return false;
        }
        const two_views::ViewRect* rects[2] = {&left, &right};
        g_two_eye_width.store(static_cast<float>(right.x1 - right.x0), std::memory_order_relaxed);
        for (int i = 0; i < 2; ++i) {
            std::memcpy(g_records[i] + two_views::kRecordRect, rects[i], sizeof(left));
            std::memcpy(g_records[i] + two_views::kRecordPrevRect, rects[i], sizeof(left));
            std::memset(g_records[i] + two_views::kRecordSizeOverride, 0, 8);
        }

        // Record 0 is the left eye (minus along the camera's right vector), record 1 the right.
        if (!RebuildEyeCamera(g_records[0], -half_ipd_m, convergence_m) ||
            !RebuildEyeCamera(g_records[1], +half_ipd_m, convergence_m)) {
            return false;
        }

        // Post-processing gate: the view-mode array defaults to {0, 3}; view 1 needs <= 1.
        if (std::uint8_t* modes = *g_view_mode_array) {
            modes[1] = 1;
        }

        g_two_set.count = 2;
        g_two_set.size = 2;
        g_two_set.records = &g_records[0][0];
        g_two_set.flags =
            *reinterpret_cast<const std::int32_t*>(g_records[0] + two_views::kRecordFlags) |
            *reinterpret_cast<const std::int32_t*>(g_records[1] + two_views::kRecordFlags);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

// AA off for two views: both eyes would share one temporal history. Data writes on the
// RenderSystem the consumer receives, each frame before the original runs.
void ForceAntiAliasingOff(std::uint8_t* rs) noexcept {
    __try {
        std::int32_t cur_aa = 0;
        std::memcpy(&cur_aa, rs + two_views::kRenderSystemAaMode, 4);
        if (!g_saved_render.saved) {
            g_saved_render.aa_mode = cur_aa;
            g_saved_render.drs_on = rs[two_views::kRenderSystemDrsOn];
            std::memcpy(&g_saved_render.drs_scale, rs + two_views::kRenderSystemDrsScale, 4);
            std::memcpy(&g_saved_render.drs_active_scale,
                        rs + two_views::kRenderSystemDrsActiveScale, 4);
            if (g_saved_render.drs_scale <= 0.0f) g_saved_render.drs_scale = 1.0f;
            if (g_saved_render.drs_active_scale <= 0.0f) g_saved_render.drs_active_scale = 1.0f;
            if (g_post_mask != nullptr) {
                g_saved_render.post_mask = *g_post_mask;
            }
            g_saved_render.saved = true;
        } else if (cur_aa != 0) {
            // Capture user AA changes made through the live graphics settings applier so F9
            // restores the latest user choice when switching back to flat.
            g_saved_render.aa_mode = cur_aa;
        }
        const std::int32_t aa_off = 0;
        const float render_scale = GlobalRig().Params().render_scale;
        std::memcpy(rs + two_views::kRenderSystemAaMode, &aa_off, 4);
        rs[two_views::kRenderSystemDrsOn] = 0;
        std::memcpy(rs + two_views::kRenderSystemDrsScale, &render_scale, 4);
        std::memcpy(rs + two_views::kRenderSystemDrsActiveScale, &render_scale, 4);
        if (cur_aa != 0) {
            rs[two_views::kRenderSystemTargetsDirty] = 1;
        }
        if (g_post_mask != nullptr) {
            const std::uint32_t cur_mask = *g_post_mask;
            if (cur_mask != (g_saved_render.post_mask & ~two_views::kPostMaskStereoClearBits)) {
                g_saved_render.post_mask = cur_mask;
            }
            *g_post_mask = g_saved_render.post_mask & ~two_views::kPostMaskStereoClearBits;
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
    }
}

void RestoreAntiAliasing(std::uint8_t* rs) noexcept {
    if (!g_saved_render.saved) return;
    __try {
        std::memcpy(rs + two_views::kRenderSystemAaMode, &g_saved_render.aa_mode, 4);
        rs[two_views::kRenderSystemDrsOn] = g_saved_render.drs_on;
        std::memcpy(rs + two_views::kRenderSystemDrsScale, &g_saved_render.drs_scale, 4);
        std::memcpy(rs + two_views::kRenderSystemDrsActiveScale,
                    &g_saved_render.drs_active_scale, 4);
        if (g_saved_render.aa_mode != 0) {
            rs[two_views::kRenderSystemTargetsDirty] = 1;
        }
        if (g_post_mask != nullptr) {
            *g_post_mask = g_saved_render.post_mask;
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
    }
    g_saved_render.saved = false;
}

void HookCreateOrResizeTargets(void* rs, const void* cfg) {
    if (g_hook_live.load(std::memory_order_acquire) &&
        g_config_ready.load(std::memory_order_acquire) && rs != nullptr) {
        auto& rig = GlobalRig();
        if (rig.Params().two_views && rig.Mode() == stereo::DebugViewMode::StereoSbs) {
            auto* const rs_bytes = static_cast<std::uint8_t*>(rs);
            ForceAntiAliasingOff(rs_bytes);
            g_orig_create_or_resize_targets(rs, cfg);
            ForceAntiAliasingOff(rs_bytes);
            return;
        }
    }
    g_orig_create_or_resize_targets(rs, cfg);
}

std::int32_t ReadViewCount(const void* set) noexcept {
    __try {
        return static_cast<const two_views::ViewSet*>(set)->count;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return -1;
    }
}

void ReadRectAndDrs(const void* set, const void* rs, two_views::ViewRect& full,
                    float& active_scale) noexcept {
    __try {
        const auto* vs = static_cast<const two_views::ViewSet*>(set);
        if (vs->records != nullptr) {
            std::memcpy(&full, vs->records + two_views::kRecordRect, sizeof(full));
        }
        std::memcpy(&active_scale,
                    static_cast<const std::uint8_t*>(rs) +
                        two_views::kRenderSystemDrsActiveScale,
                    sizeof(active_scale));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
    }
}

std::uint64_t HookSourceSet(void* rs, void* set, void* a3, void* a4, void* a5, void* a6, void* a7,
                            void* a8) {
    static std::uint32_t g_dual_frames = 0;
    // Stereo only after a fully successful install and once the ini has been read. A hook whose
    // install failed (jump left in place by a failed rollback) passes everything through forever.
    if (!g_hook_live.load(std::memory_order_acquire) ||
        !g_config_ready.load(std::memory_order_acquire)) {
        return g_orig_source_set(rs, set, a3, a4, a5, a6, a7, a8);
    }
    // The process-start patches are neutral only while the game itself draws one view (index 0 is
    // then the main view). Say so once if the game ever sends more views on its own.
    static bool said_game_views = false;
    if (!said_game_views && set != nullptr) {
        const std::int32_t count = ReadViewCount(set);
        if (count > 1) {
            said_game_views = true;
            Log("two-views: the game itself sent %d views; the full-quality gate patches also "
                "apply to its non-main views",
                count);
        }
    }
    auto& rig = GlobalRig();
    const stereo::StereoParams& params = rig.Params();
    if (!params.two_views || rig.Mode() != stereo::DebugViewMode::StereoSbs || set == nullptr ||
        rs == nullptr) {
        // stereo_mode=flat, or F9 flat: the game's single view, the user's AA settings back, and
        // the warm-up starts over before two views return.
        if (g_active.exchange(false, std::memory_order_relaxed)) {
            Log("two-views: off (flat); the game's single view is used");
        }
        if (rs != nullptr) RestoreAntiAliasing(static_cast<std::uint8_t*>(rs));
        g_single_view_frames = 0;
        g_dual_frames = 0;
        return g_orig_source_set(rs, set, a3, a4, a5, a6, a7, a8);
    }
    // Force fixed DRS / AA off even during warmup frames so DRS ramp steps (e.g. 968x544, 1056x592)
    // never leave stale sub-rect borders in persistent buffers before two views turn on.
    ForceAntiAliasingOff(static_cast<std::uint8_t*>(rs));
    if (g_single_view_frames < two_views::kWarmupFrames) {
        ++g_single_view_frames;
        return g_orig_source_set(rs, set, a3, a4, a5, a6, a7, a8);
    }
    const double half_ipd_m = 0.5 * static_cast<double>(params.ipd_metres());
    const double convergence_m = static_cast<double>(params.convergence_m);
    if (BuildTwoViews(static_cast<const two_views::ViewSet*>(set), half_ipd_m, convergence_m)) {
        ForceAntiAliasingOff(static_cast<std::uint8_t*>(rs));
        ++g_dual_frames;
        if (!g_active.exchange(true, std::memory_order_relaxed)) {
            two_views::ViewRect full{};
            float active_scale = 0.0f;
            ReadRectAndDrs(set, rs, full, active_scale);
            Log("two-views: on; two views side by side (half_ipd=%.4f m, convergence=%.2f m), "
                "anti-aliasing and dynamic resolution off (render_scale=%.2f full=%dx%d "
                "active_drs=%.2f)",
                half_ipd_m, convergence_m, params.render_scale, full.x1 - full.x0,
                full.y1 - full.y0, active_scale);
        } else if (g_dual_frames == 10) {
            two_views::ViewRect full{};
            float active_scale = 0.0f;
            ReadRectAndDrs(set, rs, full, active_scale);
            Log("two-views: steady full=%dx%d active_drs=%.2f (volfog=%u clouds=%u cjob=%u "
                "refract=%u spd=%u ssp=%u shl=%u saved_mask=0x%08X)",
                full.x1 - full.x0, full.y1 - full.y0, active_scale,
                g_volfog_hits.load(std::memory_order_relaxed),
                g_vclouds_hits.load(std::memory_order_relaxed),
                g_vcjob_hits.load(std::memory_order_relaxed),
                g_refract_hits.load(std::memory_order_relaxed),
                g_spd_hits.load(std::memory_order_relaxed),
                g_ssp_hits.load(std::memory_order_relaxed),
                g_shl_hits.load(std::memory_order_relaxed), g_saved_render.post_mask);
        }
        return g_orig_source_set(rs, &g_two_set, a3, a4, a5, a6, a7, a8);
    }
    // Two views could not be built this frame: the same cleanup as going flat, and the warm-up
    // starts over before two views return.
    if (g_active.exchange(false, std::memory_order_relaxed)) {
        Log("two-views: could not build two views; off (flat), the game's single view is used");
    }
    RestoreAntiAliasing(static_cast<std::uint8_t*>(rs));
    g_single_view_frames = 0;
    g_dual_frames = 0;
    return g_orig_source_set(rs, set, a3, a4, a5, a6, a7, a8);
}

bool ExtractUiOverlayInfo(std::uint64_t rs, std::uint64_t ui, ID3D12Resource** out_res,
                          std::uint64_t* out_dummy) noexcept {
    __try {
        auto* const ui_ptr = reinterpret_cast<const std::uint8_t*>(ui);
        auto* const alt = *reinterpret_cast<const std::uint8_t* const*>(ui_ptr + 0x88);
        ID3D12Resource* res = alt ? *reinterpret_cast<ID3D12Resource* const*>(alt + 0x08)
                                  : *reinterpret_cast<ID3D12Resource* const*>(ui_ptr + 0x80);
        auto* const rs_ptr = reinterpret_cast<const std::uint8_t*>(rs);
        auto* const rs_b0 = *reinterpret_cast<const std::uint8_t* const*>(rs_ptr + 0xb0);
        auto* const sub_338 = rs_b0 ? *reinterpret_cast<const std::uint8_t* const*>(rs_b0 + 0x338) : nullptr;
        const std::uint64_t dummy = sub_338 ? *reinterpret_cast<const std::uint64_t*>(sub_338 + 0x20) : 0;
        *out_res = res;
        *out_dummy = dummy;
        return res != nullptr && dummy != 0;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

void HookUiComposite(std::uint64_t rs, std::uint64_t ctx, std::uint64_t scene, std::uint64_t ui,
                     std::uint64_t mode, std::uint64_t scaled, std::uint64_t aa, std::uint64_t flag) {
    if (g_hook_live.load(std::memory_order_acquire)) {
        NoteEngineCompositeFrame();
    }
    if (g_hook_live.load(std::memory_order_acquire) && g_active.load(std::memory_order_relaxed) &&
        rs != 0 && ui != 0) {
        ID3D12Resource* ui_res = nullptr;
        std::uint64_t dummy_ui = 0;
        if (ExtractUiOverlayInfo(rs, ui, &ui_res, &dummy_ui)) {
            static std::atomic<bool> logged_ui{false};
            if (!logged_ui.exchange(true, std::memory_order_relaxed)) {
                const D3D12_RESOURCE_DESC d = ui_res->GetDesc();
                Log("ui: captured Decima UI overlay res=%p %llux%u fmt=%u",
                    ui_res, static_cast<unsigned long long>(d.Width), d.Height,
                    static_cast<unsigned>(d.Format));
            }
            SetUiOverlayResource(ui_res);
            g_orig_ui_composite(rs, ctx, scene, dummy_ui, mode, scaled, aa, flag);
            return;
        }
    }
    SetUiOverlayResource(nullptr);
    g_orig_ui_composite(rs, ctx, scene, ui, mode, scaled, aa, flag);
}

void HookFinalTonemap(void* pp, void* size_opt, void* view_rec, void* a4, void* cb_1a0) {
    if (g_hook_live.load(std::memory_order_acquire) && g_active.load(std::memory_order_relaxed) &&
        view_rec != nullptr && cb_1a0 != nullptr) {
        __try {
            const auto* rec = static_cast<const std::uint8_t*>(view_rec);
            auto* cb = static_cast<std::uint8_t*>(cb_1a0);
            two_views::ViewRect vr_cur{};
            std::memcpy(&vr_cur, rec + two_views::kRecordRect, sizeof(vr_cur));
            if (vr_cur.x0 > 0) {
                const float z[2] = {0.0f, 0.0f};
                std::memcpy(cb + 0x38, z, sizeof(z));
            }
        } __except (EXCEPTION_EXECUTE_HANDLER) {
        }
    }
    g_orig_final_tonemap(pp, size_opt, view_rec, a4, cb_1a0);
}

void HookAutoExposure(void* pp_ae, void* ctx, const float* uv_rect, void* a4, std::uint64_t a5,
                      std::uint64_t a6, std::uint64_t a7, std::uint64_t a8, std::uint64_t a9,
                      std::uint64_t a10, std::uint64_t a11, std::uint64_t a12) {
    if (g_hook_live.load(std::memory_order_acquire) && g_active.load(std::memory_order_relaxed) &&
        uv_rect != nullptr) {
        __try {
            // #530: PostProcessor owns one shared GPU exposure buffer; skip View 1's second
            // adaptation step (u0 = x0 / W > 0) so both eyes tonemap at View 0's exact exposure.
            if (uv_rect[2] > 0.0f) {
                return;
            }
        } __except (EXCEPTION_EXECUTE_HANDLER) {
        }
    }
    g_orig_auto_exposure(pp_ae, ctx, uv_rect, a4, a5, a6, a7, a8, a9, a10, a11, a12);
}

struct CloudViewListArg {
    std::int32_t count;
    std::int32_t active_index;
    const void* views[2];
};

bool CopyCloudViewListArg(const void* view_list, CloudViewListArg& arg,
                          std::int32_t& main_idx) noexcept {
    main_idx = 0;
    if (g_main_view_index != nullptr) {
        __try {
            main_idx = *g_main_view_index;
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            main_idx = 0;
        }
    }
    __try {
        const auto* base = static_cast<const std::uint8_t*>(view_list);
        std::memcpy(&arg.count, base, sizeof(arg.count));
        const std::int32_t n = arg.count < 0 ? 0 : (arg.count > 2 ? 2 : arg.count);
        for (std::int32_t i = 0; i < n; ++i) {
            std::memcpy(&arg.views[i], base + 0x08 + static_cast<std::size_t>(i) * sizeof(void*),
                        sizeof(void*));
        }
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

void HookVolFogRecordView(void* mgr, void* cmd_list, const void* view) {
    if (g_fog_job_two_eyes.exchange(false, std::memory_order_acq_rel) &&
        g_fog_job_views[0] != nullptr && g_fog_job_views[1] != nullptr) {
        g_orig_volfog_record_view(mgr, cmd_list, g_fog_job_views[0]);
        g_orig_volfog_record_view(mgr, cmd_list, g_fog_job_views[1]);
        return;
    }
    g_orig_volfog_record_view(mgr, cmd_list, view);
}

void HookVolumetricFogResolve(const void* view_list) {
    if (view_list == nullptr) {
        g_orig_volfog_resolve(view_list);
        return;
    }
    CloudViewListArg arg{};
    std::int32_t main_idx = 0;
    if (g_hook_live.load(std::memory_order_acquire) && g_active.load(std::memory_order_relaxed) &&
        CopyCloudViewListArg(view_list, arg, main_idx) && arg.count >= 2 &&
        arg.views[0] != nullptr && arg.views[1] != nullptr) {
        g_volfog_hits.fetch_add(1, std::memory_order_relaxed);
        g_fog_job_views[0] = arg.views[0];
        g_fog_job_views[1] = arg.views[1];
        g_fog_job_two_eyes.store(true, std::memory_order_release);
        g_orig_volfog_resolve(view_list);
        g_fog_job_two_eyes.store(false, std::memory_order_release);
        return;
    }
    g_fog_job_two_eyes.store(false, std::memory_order_relaxed);
    g_orig_volfog_resolve(view_list);
}

std::uint8_t HookVolumetricClouds(void* job_self, const void* view_list) {
    if (view_list == nullptr) {
        return g_orig_volumetric_clouds(job_self, view_list);
    }
    CloudViewListArg arg{};
    std::int32_t main_idx = 0;
    if (!CopyCloudViewListArg(view_list, arg, main_idx)) {
        return g_orig_volumetric_clouds(job_self, view_list);
    }
    if (g_hook_live.load(std::memory_order_acquire) && g_active.load(std::memory_order_relaxed) &&
        arg.count >= 2) {
        g_vclouds_hits.fetch_add(1, std::memory_order_relaxed);
        const std::int32_t n = arg.count > 2 ? 2 : arg.count;
        std::uint8_t res = 1;
        for (std::int32_t i = 0; i < n; ++i) {
            arg.active_index = i;
            res = g_orig_volumetric_clouds(job_self, &arg);
        }
        return res;
    }
    arg.active_index = (main_idx >= 0 && main_idx < 2) ? main_idx : 0;
    return g_orig_volumetric_clouds(job_self, &arg);
}

void SwapVolCloudsHistoryIn(void* ctx, int eye) noexcept {
    __try {
        if (ctx == nullptr) return;
        auto* vcm = static_cast<std::uint8_t* const*>(ctx)[1];
        if (vcm == nullptr) return;
        if (g_cloud_eye_valid[eye]) {
            std::memcpy(vcm + two_views::kVolCloudsHistoryOffset, g_cloud_eye_history[eye],
                        two_views::kVolCloudsHistorySize);
        } else {
            std::memset(vcm + two_views::kVolCloudsHistoryOffset, 0,
                        two_views::kVolCloudsHistorySize);
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
    }
}

void SaveVolCloudsHistoryOut(void* ctx, int eye) noexcept {
    __try {
        if (ctx == nullptr) return;
        const auto* vcm = static_cast<const std::uint8_t* const*>(ctx)[1];
        if (vcm == nullptr) return;
        std::memcpy(g_cloud_eye_history[eye], vcm + two_views::kVolCloudsHistoryOffset,
                    two_views::kVolCloudsHistorySize);
        g_cloud_eye_valid[eye] = true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
    }
}

void HookVolCloudsRecordView(void* ctx, void* cmd_list, void* r8, const void* view) {
    if (g_cloud_job_two_eyes.exchange(false, std::memory_order_acq_rel) &&
        g_cloud_job_views[0] != nullptr && g_cloud_job_views[1] != nullptr) {
        for (int eye = 0; eye < 2; ++eye) {
            SwapVolCloudsHistoryIn(ctx, eye);
            g_orig_volclouds_record_view(ctx, cmd_list, r8, g_cloud_job_views[eye]);
            SaveVolCloudsHistoryOut(ctx, eye);
        }
        return;
    }
    if (!g_active.load(std::memory_order_relaxed)) {
        g_cloud_eye_valid[0] = false;
        g_cloud_eye_valid[1] = false;
    }
    g_orig_volclouds_record_view(ctx, cmd_list, r8, view);
}

std::uint8_t HookVolumetricCloudsJob(void* /*job_self*/, const void* view_list) {
    if (g_volclouds_compute == nullptr) {
        return 1;
    }
    if (view_list == nullptr) {
        g_volclouds_compute(view_list);
        return 1;
    }
    CloudViewListArg arg{};
    std::int32_t main_idx = 0;
    if (g_hook_live.load(std::memory_order_acquire) && g_active.load(std::memory_order_relaxed) &&
        CopyCloudViewListArg(view_list, arg, main_idx) && arg.count >= 2 &&
        arg.views[0] != nullptr && arg.views[1] != nullptr) {
        g_vcjob_hits.fetch_add(1, std::memory_order_relaxed);
        g_cloud_job_views[0] = arg.views[0];
        g_cloud_job_views[1] = arg.views[1];
        g_cloud_job_two_eyes.store(true, std::memory_order_release);
        g_volclouds_compute(view_list);
        g_cloud_job_two_eyes.store(false, std::memory_order_release);
        return 1;
    }
    g_cloud_job_two_eyes.store(false, std::memory_order_relaxed);
    g_volclouds_compute(view_list);
    return 1;
}

bool CopyViewPrefix(const std::uint8_t* src, std::size_t n) noexcept {
    __try {
        std::memcpy(g_refract_full_view, src, n);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

bool BuildFullAtlasRefractionView(const void* left_view, const void* right_view) noexcept {
    __try {
        const auto* const v0 = static_cast<const std::uint8_t*>(left_view);
        const auto* const v1 = static_cast<const std::uint8_t*>(right_view);
        if (!CopyViewPrefix(v0, kRuntimeViewCopySize) &&
            !CopyViewPrefix(v0, two_views::kRecordSize)) {
            return false;
        }
        two_views::ViewRect l_cur{};
        two_views::ViewRect r_cur{};
        two_views::ViewRect l_prev{};
        two_views::ViewRect r_prev{};
        std::memcpy(&l_cur, v0 + two_views::kRecordRect, sizeof(l_cur));
        std::memcpy(&r_cur, v1 + two_views::kRecordRect, sizeof(r_cur));
        std::memcpy(&l_prev, v0 + two_views::kRecordPrevRect, sizeof(l_prev));
        std::memcpy(&r_prev, v1 + two_views::kRecordPrevRect, sizeof(r_prev));
        if (r_cur.x1 <= l_cur.x0 || l_cur.y1 <= l_cur.y0) {
            return false;
        }
        const two_views::ViewRect full_cur{l_cur.x0, l_cur.y0, r_cur.x1, r_cur.y1};
        const two_views::ViewRect full_prev{l_prev.x0, l_prev.y0,
                                            r_prev.x1 > l_prev.x0 ? r_prev.x1 : r_cur.x1,
                                            r_prev.y1 > l_prev.y0 ? r_prev.y1 : r_cur.y1};
        std::memcpy(g_refract_full_view + two_views::kRecordRect, &full_cur, sizeof(full_cur));
        std::memcpy(g_refract_full_view + two_views::kRecordPrevRect, &full_prev,
                    sizeof(full_prev));
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

thread_local bool g_in_full_atlas_refract = false;

void HookRefractionRecordView(void* mgr, std::uint64_t dl_flag, void* cmd_list,
                              const void* view_r9, const void* view_s20, void* rs_ctx) {
    if (g_refract_job_two_eyes.exchange(false, std::memory_order_acq_rel) &&
        g_refract_job_views[0] != nullptr && g_refract_job_views[1] != nullptr) {
        if (BuildFullAtlasRefractionView(g_refract_job_views[0], g_refract_job_views[1])) {
            // Stereo two-view mode: AMDSSRConstantDesc has no viewport-origin field, so
            // running SSSR on a combined full-atlas rect with View 0's single-eye CamSnap
            // stretches View 0's frustum 2x horizontally across both eyes. Passing dl_flag = 0
            // selects the engine's built-in SSR fallback clear so both eyes fall back cleanly
            // to per-eye stereo-accurate sky-dome + cubemap probe reflections (1-view neutral).
            g_in_full_atlas_refract = true;
            g_orig_refract_record_view(mgr, 0, cmd_list, g_refract_full_view,
                                       g_refract_full_view, rs_ctx);
            g_in_full_atlas_refract = false;
            return;
        }
    }
    g_orig_refract_record_view(mgr, dl_flag, cmd_list, view_r9, view_s20, rs_ctx);
}

std::uint8_t HookSceneRefractionMip(void* job_self, const void* view_list) {
    if (view_list == nullptr) {
        return g_orig_scene_refraction_mip(job_self, view_list);
    }
    CloudViewListArg arg{};
    std::int32_t main_idx = 0;
    if (g_hook_live.load(std::memory_order_acquire) && g_active.load(std::memory_order_relaxed) &&
        CopyCloudViewListArg(view_list, arg, main_idx) && arg.count >= 2 &&
        arg.views[0] != nullptr && arg.views[1] != nullptr) {
        g_refract_hits.fetch_add(1, std::memory_order_relaxed);
        g_refract_job_views[0] = arg.views[0];
        g_refract_job_views[1] = arg.views[1];
        g_refract_job_two_eyes.store(true, std::memory_order_release);
        const std::uint8_t res = g_orig_scene_refraction_mip(job_self, view_list);
        g_refract_job_two_eyes.store(false, std::memory_order_release);
        return res;
    }
    g_refract_job_two_eyes.store(false, std::memory_order_relaxed);
    return g_orig_scene_refraction_mip(job_self, view_list);
}

void HookAmdSpdSceneColor(void* a1, void* ctx, void* a3, void* bundle, void* desc) {
    if (g_hook_live.load(std::memory_order_acquire) && g_active.load(std::memory_order_relaxed) &&
        !g_in_full_atlas_refract && desc != nullptr) {
        float saved_w = 0.0f;
        bool widened = false;
        auto* const bytes = static_cast<std::uint8_t*>(desc);
        const float eye_w = g_two_eye_width.load(std::memory_order_relaxed);
        __try {
            std::memcpy(&saved_w, bytes + two_views::kSsrDescWidthOffset, sizeof(saved_w));
            if (saved_w > 0.0f && (eye_w <= 0.0f || saved_w <= eye_w + 1.0f)) {
                const float full_w = saved_w * 2.0f;
                std::memcpy(bytes + two_views::kSsrDescWidthOffset, &full_w, sizeof(full_w));
                widened = true;
            }
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            widened = false;
        }
        g_orig_amd_spd_scene_color(a1, ctx, a3, bundle, desc);
        if (widened) {
            __try {
                std::memcpy(bytes + two_views::kSsrDescWidthOffset, &saved_w, sizeof(saved_w));
            } __except (EXCEPTION_EXECUTE_HANDLER) {
            }
            g_spd_hits.fetch_add(1, std::memory_order_relaxed);
        }
        return;
    }
    g_orig_amd_spd_scene_color(a1, ctx, a3, bundle, desc);
}

struct SssOriginContext {
    bool active = false;
    bool c4_patched = false;
    const void* view = nullptr;
    std::int32_t ox = 0;
    std::int32_t oy = 0;
};
thread_local SssOriginContext g_tls_sss{};

void* HookScreenSpaceShadows(void* bundle, void* cmd_ctx, const void* view, void* cam, void* light,
                             void* res_owner, void* a7, const void* depth_bounds, void* res_arg,
                             const void* clip_norm) {
    if (g_hook_live.load(std::memory_order_acquire) && g_active.load(std::memory_order_relaxed) &&
        view != nullptr) {
        two_views::ViewRect vr{};
        bool shifted = false;
        __try {
            std::memcpy(&vr, static_cast<const std::uint8_t*>(view) + two_views::kRecordRect,
                        sizeof(vr));
            shifted = (vr.x0 != 0 || vr.y0 != 0);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            shifted = false;
        }
        if (shifted) {
            const SssOriginContext prev = g_tls_sss;
            g_tls_sss = SssOriginContext{true, false, view, vr.x0, vr.y0};
            void* const ret =
                g_orig_screen_space_shadows(bundle, cmd_ctx, view, cam, light, res_owner, a7,
                                            depth_bounds, res_arg, clip_norm);
            g_tls_sss = prev;
            return ret;
        }
    }
    return g_orig_screen_space_shadows(bundle, cmd_ctx, view, cam, light, res_owner, a7,
                                       depth_bounds, res_arg, clip_norm);
}

void* HookScreenSpaceShadowPartition(float* out_srt, const float* sun_clip,
                                     std::uint64_t wh_packed, const two_views::ViewRect* rect,
                                     std::uint64_t tile_arg) {
    if (g_hook_live.load(std::memory_order_acquire) && g_active.load(std::memory_order_relaxed) &&
        out_srt != nullptr && rect != nullptr) {
        two_views::ViewRect src{};
        std::int32_t ox = 0;
        std::int32_t oy = 0;
        bool shifted = false;
        __try {
            src = *rect;
            ox = g_tls_sss.active ? g_tls_sss.ox : src.x0;
            oy = g_tls_sss.active ? g_tls_sss.oy : src.y0;
            shifted = (ox != 0 || oy != 0);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            shifted = false;
        }
        if (shifted) {
            // #548: Bend ScreenSpaceShadows writes floor(P) directly from L.xy + WaveOffset with
            // no ViewportOrigin added in the shader. Subtract full-view (ox, oy) from the clipped
            // rect so quadrant/diagonal splits partition locally, then translate only L.xy
            // (out_srt[0..1]) into atlas coordinates while keeping WaveOffset relative.
            g_ssp_hits.fetch_add(1, std::memory_order_relaxed);
            const two_views::ViewRect local{src.x0 - ox, src.y0 - oy, src.x1 - ox, src.y1 - oy};
            void* const ret =
                g_orig_ss_shadow_partition(out_srt, sun_clip, wh_packed, &local, tile_arg);
            __try {
                out_srt[0] += static_cast<float>(ox);
                out_srt[1] += static_cast<float>(oy);
            } __except (EXCEPTION_EXECUTE_HANDLER) {
            }
            return ret;
        }
    }
    return g_orig_ss_shadow_partition(out_srt, sun_clip, wh_packed, rect, tile_arg);
}

void* HookScreenSpaceShadowCamMatrix(void* out_mat, const void* cam_src, std::uint64_t mode,
                                     std::uint64_t a4) {
    void* const ret = g_orig_ss_shadow_cam_matrix(out_mat, cam_src, mode, a4);
    if (g_tls_sss.active && !g_tls_sss.c4_patched && out_mat != nullptr &&
        g_tls_sss.view != nullptr) {
        const auto* const expected_cam =
            static_cast<const std::uint8_t*>(g_tls_sss.view) +
            two_views::kScreenSpaceShadowViewCamOffset;
        if (cam_src == expected_cam) {
            __try {
                auto* const c4 = reinterpret_cast<float*>(
                    static_cast<std::uint8_t*>(out_mat) +
                    two_views::kScreenSpaceShadowC4FromMatOffset);
                const float ox = static_cast<float>(g_tls_sss.ox);
                const float oy = static_cast<float>(g_tls_sss.oy);
                c4[0] += ox;
                c4[1] += oy;
                c4[2] += ox;
                c4[3] += oy;
                g_tls_sss.c4_patched = true;
            } __except (EXCEPTION_EXECUTE_HANDLER) {
            }
        }
    }
    return ret;
}

void HookBuildPerViewCb(void* out_cb, const void* view_rec, const two_views::ViewRect* rect,
                        const void* full_size, std::uint64_t a5, std::uint64_t a6) {
    g_orig_build_per_view_cb(out_cb, view_rec, rect, full_size, a5, a6);
    if (g_hook_live.load(std::memory_order_acquire) && g_active.load(std::memory_order_relaxed) &&
        out_cb != nullptr && rect != nullptr) {
        __try {
            if (rect->x0 != 0 && rect->x1 > rect->x0) {
                // #540: Overwrite only CB+0x338 (C3[51].z) with rect.x1 so refractive shaders'
                // mirror(P'/D) fold bound covers View 1 [x0..x1), while keeping CB+0x330 (1/w).
                const float x1 = static_cast<float>(rect->x1);
                std::memcpy(static_cast<std::uint8_t*>(out_cb) + 0x338, &x1, sizeof(x1));
            }
        } __except (EXCEPTION_EXECUTE_HANDLER) {
        }
    }
}

struct StencilHighlightTls {
    bool active = false;
    bool applied = false;
    float uv[4]{};
};
thread_local StencilHighlightTls g_tls_stencil{};

void HookStencilHighlightRender(void* self, void* ctx, const void* view_rec) {
    if (g_hook_live.load(std::memory_order_acquire) && g_active.load(std::memory_order_relaxed) &&
        self != nullptr && view_rec != nullptr) {
        float uv[4]{};
        bool shifted = false;
        __try {
            two_views::ViewRect vr{};
            std::int32_t wa = 0;
            std::int32_t ha = 0;
            std::memcpy(&vr, static_cast<const std::uint8_t*>(view_rec) + two_views::kRecordRect,
                        sizeof(vr));
            std::memcpy(&wa,
                        static_cast<const std::uint8_t*>(self) +
                            two_views::kStencilHighlightAtlasWidthOffset,
                        sizeof(wa));
            std::memcpy(&ha,
                        static_cast<const std::uint8_t*>(self) +
                            two_views::kStencilHighlightAtlasHeightOffset,
                        sizeof(ha));
            if ((vr.x0 != 0 || vr.y0 != 0) && two_views::StencilHighlightAtlasUv(vr, wa, ha, uv)) {
                shifted = true;
            }
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            shifted = false;
        }
        if (shifted) {
            const StencilHighlightTls prev = g_tls_stencil;
            g_tls_stencil = StencilHighlightTls{true, false, {uv[0], uv[1], uv[2], uv[3]}};
            g_orig_stencil_highlight_render(self, ctx, view_rec);
            g_tls_stencil = prev;
            return;
        }
    }
    g_orig_stencil_highlight_render(self, ctx, view_rec);
}

void HookStencilHighlightBlit(void* ctx, void* src_tex, const float* uv_r8, const float* clamp_r9,
                              const float* dst_rect, std::uint64_t filter_flag,
                              const float* color) {
    if (g_tls_stencil.active && !g_tls_stencil.applied && uv_r8 != nullptr && uv_r8 == clamp_r9) {
        g_tls_stencil.applied = true;
        g_shl_hits.fetch_add(1, std::memory_order_relaxed);
        const float patched_uv[4] = {
            g_tls_stencil.uv[0],
            g_tls_stencil.uv[1],
            g_tls_stencil.uv[2],
            g_tls_stencil.uv[3],
        };
        g_orig_stencil_highlight_blit(ctx, src_tex, patched_uv, patched_uv, dst_rect, filter_flag,
                                      color);
        return;
    }
    g_orig_stencil_highlight_blit(ctx, src_tex, uv_r8, clamp_r9, dst_rect, filter_flag, color);
}

const char* KindName(SiteKind kind) {
    switch (kind) {
        case SiteKind::Hook:
            return "hook";
        case SiteKind::Function:
            return "function";
        case SiteKind::RipRead:
            return "rip-read";
        case SiteKind::Patch:
            return "patch";
    }
    return "?";
}

}  // namespace

bool TwoViewsActive() noexcept {
    return g_active.load(std::memory_order_relaxed);
}

bool PrepareTwoViewRoute(const pattern::SectionSpan& text, std::uintptr_t module_end) noexcept {
    InstallRecord& rec = g_install;

    // Phase 1: find and check every site. Nothing is written until all are good.
    bool all_found = true;
    for (std::size_t i = 0; i < kSiteCount; ++i) {
        const Site& site = kSites[i];
        FoundSite& f = rec.sites[i];
        const pattern::UniqueMatch m = pattern::FindUniqueInSpan(text, site.pattern);
        f.matches = m.match_count;
        if (!m.ok()) {
            f.state = SiteState::NotUnique;
            all_found = false;
            continue;
        }
        f.rva = m.rva + site.offset;
        f.at = reinterpret_cast<std::uint8_t*>(m.address + site.offset);
        const int old_len = ParseBytes(site.old_bytes, f.old_bytes, kMaxSiteBytes);
        const int new_len = ParseBytes(site.new_bytes, f.new_bytes, kMaxSiteBytes);
        if (old_len <= 0 || new_len < 0 ||
            (site.kind == SiteKind::Patch && new_len != old_len) ||
            reinterpret_cast<std::uintptr_t>(f.at) + static_cast<std::size_t>(old_len) >
                reinterpret_cast<std::uintptr_t>(text.data) + text.size) {
            f.state = SiteState::BadEntry;
            all_found = false;
            continue;
        }
        f.len = static_cast<std::size_t>(old_len);
        if (std::memcmp(f.at, f.old_bytes, f.len) != 0) {
            f.state = SiteState::BytesDiffer;
            all_found = false;
            continue;
        }
        f.state = SiteState::Found;
    }
    if (!all_found) {
        rec.state = InstallState::SitesMissing;
        return false;
    }

    // Resolve the calls and the view-mode array pointer.
    FoundSite* hook = nullptr;
    FoundSite* crt_hook = nullptr;
    FoundSite* ui_hook = nullptr;
    FoundSite* tm_hook = nullptr;
    FoundSite* ae_hook = nullptr;
    FoundSite* vf_hook = nullptr;
    FoundSite* vfr_hook = nullptr;
    FoundSite* vc_hook = nullptr;
    FoundSite* vcj_hook = nullptr;
    FoundSite* vcr_hook = nullptr;
    FoundSite* srm_hook = nullptr;
    FoundSite* rrv_hook = nullptr;
    FoundSite* spd_hook = nullptr;
    FoundSite* sss_hook = nullptr;
    FoundSite* ssp_hook = nullptr;
    FoundSite* ssc_hook = nullptr;
    FoundSite* bvc_hook = nullptr;
    FoundSite* sh_hook = nullptr;
    FoundSite* shb_hook = nullptr;
    for (std::size_t i = 0; i < kSiteCount; ++i) {
        const Site& site = kSites[i];
        FoundSite& f = rec.sites[i];
        const std::string_view name = site.name;
        if (name == "SourceSetConsumer") {
            hook = &f;
        } else if (name == "CreateOrResizeTargets") {
            crt_hook = &f;
        } else if (name == "UiComposite") {
            ui_hook = &f;
        } else if (name == "FinalTonemap") {
            tm_hook = &f;
        } else if (name == "AutoExposure") {
            ae_hook = &f;
        } else if (name == "VolumetricFogResolve") {
            vf_hook = &f;
        } else if (name == "VolFogRecordView") {
            vfr_hook = &f;
        } else if (name == "VolumetricClouds") {
            vc_hook = &f;
        } else if (name == "VolumetricCloudsJob") {
            vcj_hook = &f;
        } else if (name == "VolCloudsRecordView") {
            vcr_hook = &f;
        } else if (name == "SceneRefractionMip") {
            srm_hook = &f;
        } else if (name == "RefractionRecordView") {
            rrv_hook = &f;
        } else if (name == "AmdSpdSceneColor") {
            spd_hook = &f;
        } else if (name == "ScreenSpaceShadows") {
            sss_hook = &f;
        } else if (name == "ScreenSpaceShadowPartition") {
            ssp_hook = &f;
        } else if (name == "ScreenSpaceShadowCamMatrix") {
            ssc_hook = &f;
        } else if (name == "BuildPerViewCb") {
            bvc_hook = &f;
        } else if (name == "StencilHighlightRender") {
            sh_hook = &f;
        } else if (name == "StencilHighlightBlit") {
            shb_hook = &f;
        } else if (name == "VolumetricCloudsCompute") {
            g_volclouds_compute = reinterpret_cast<VolumetricCloudsComputeFn>(f.at);
        } else if (name == "CameraStateSetFromFrustum") {
            g_set_from_frustum = reinterpret_cast<SetFromFrustumFn>(f.at);
        } else if (name == "RecordFromCamera") {
            g_record_from_camera = reinterpret_cast<RecordFromCameraFn>(f.at);
        } else if (name == "ViewModeArrayRead") {
            const std::uintptr_t slot = pattern::ResolveRipRelative(
                reinterpret_cast<std::uintptr_t>(f.at), two_views::kRipReadDispOffset,
                two_views::kRipReadNextOffset);
            if (slot >= text.module_base && slot + sizeof(void*) <= module_end) {
                g_view_mode_array = reinterpret_cast<std::uint8_t* const*>(slot);
            }
        } else if (name == "PostProcMaskRead") {
            const std::uintptr_t slot = pattern::ResolveRipRelative(
                reinterpret_cast<std::uintptr_t>(f.at), 2, 6);
            if (slot >= text.module_base && slot + sizeof(std::uint32_t) <= module_end) {
                g_post_mask = reinterpret_cast<std::uint32_t*>(slot);
            }
        } else if (name == "MainViewIndexRead") {
            const std::uintptr_t slot = pattern::ResolveRipRelative(
                reinterpret_cast<std::uintptr_t>(f.at), two_views::kRipReadDispOffset,
                two_views::kRipReadNextOffset);
            if (slot >= text.module_base && slot + sizeof(std::int32_t) <= module_end) {
                g_main_view_index = reinterpret_cast<const std::int32_t*>(slot);
            }
        }
    }
    if (hook == nullptr || crt_hook == nullptr || ui_hook == nullptr || tm_hook == nullptr ||
        ae_hook == nullptr || vf_hook == nullptr || vfr_hook == nullptr || vc_hook == nullptr ||
        vcj_hook == nullptr || vcr_hook == nullptr || srm_hook == nullptr || rrv_hook == nullptr ||
        spd_hook == nullptr || sss_hook == nullptr || ssp_hook == nullptr || ssc_hook == nullptr ||
        bvc_hook == nullptr || sh_hook == nullptr || shb_hook == nullptr ||
        g_volclouds_compute == nullptr || g_set_from_frustum == nullptr ||
        g_record_from_camera == nullptr || g_view_mode_array == nullptr ||
        g_main_view_index == nullptr || hook->len > sizeof(rec.hook_jump) ||
        crt_hook->len > sizeof(rec.crt_hook_jump) ||
        ui_hook->len > sizeof(rec.ui_hook_jump) || tm_hook->len > sizeof(rec.tm_hook_jump) ||
        ae_hook->len > sizeof(rec.ae_hook_jump) || vf_hook->len > sizeof(rec.vf_hook_jump) ||
        vfr_hook->len > sizeof(rec.vfr_hook_jump) || vc_hook->len > sizeof(rec.vc_hook_jump) ||
        vcj_hook->len > sizeof(rec.vcj_hook_jump) || vcr_hook->len > sizeof(rec.vcr_hook_jump) ||
        srm_hook->len > sizeof(rec.srm_hook_jump) || rrv_hook->len > sizeof(rec.rrv_hook_jump) ||
        spd_hook->len > sizeof(rec.spd_hook_jump) || sss_hook->len > sizeof(rec.sss_hook_jump) ||
        ssp_hook->len > sizeof(rec.ssp_hook_jump) || ssc_hook->len > sizeof(rec.ssc_hook_jump) ||
        bvc_hook->len > sizeof(rec.bvc_hook_jump) || sh_hook->len > sizeof(rec.sh_hook_jump) ||
        shb_hook->len > sizeof(rec.shb_hook_jump)) {
        rec.state = InstallState::NotResolved;
        return false;
    }

    // Build (do not publish) the trampolines and the batch; nothing is written here.
    rec.trampoline = BuildTrampoline(reinterpret_cast<std::uintptr_t>(hook->at), hook->len);
    rec.crt_trampoline =
        BuildTrampoline(reinterpret_cast<std::uintptr_t>(crt_hook->at), crt_hook->len);
    rec.ui_trampoline = BuildTrampoline(reinterpret_cast<std::uintptr_t>(ui_hook->at), ui_hook->len);
    rec.tm_trampoline = BuildTrampoline(reinterpret_cast<std::uintptr_t>(tm_hook->at), tm_hook->len);
    rec.ae_trampoline = BuildTrampoline(reinterpret_cast<std::uintptr_t>(ae_hook->at), ae_hook->len);
    rec.vf_trampoline = BuildTrampoline(reinterpret_cast<std::uintptr_t>(vf_hook->at), vf_hook->len);
    rec.vfr_trampoline =
        BuildTrampoline(reinterpret_cast<std::uintptr_t>(vfr_hook->at), vfr_hook->len);
    rec.vc_trampoline = BuildTrampoline(reinterpret_cast<std::uintptr_t>(vc_hook->at), vc_hook->len);
    rec.vcr_trampoline =
        BuildTrampoline(reinterpret_cast<std::uintptr_t>(vcr_hook->at), vcr_hook->len);
    rec.srm_trampoline =
        BuildTrampoline(reinterpret_cast<std::uintptr_t>(srm_hook->at), srm_hook->len);
    rec.rrv_trampoline =
        BuildTrampoline(reinterpret_cast<std::uintptr_t>(rrv_hook->at), rrv_hook->len);
    rec.spd_trampoline =
        BuildTrampoline(reinterpret_cast<std::uintptr_t>(spd_hook->at), spd_hook->len);
    rec.sss_trampoline =
        BuildTrampoline(reinterpret_cast<std::uintptr_t>(sss_hook->at), sss_hook->len);
    rec.ssp_trampoline =
        BuildTrampoline(reinterpret_cast<std::uintptr_t>(ssp_hook->at), ssp_hook->len);
    rec.ssc_trampoline =
        BuildTrampoline(reinterpret_cast<std::uintptr_t>(ssc_hook->at), ssc_hook->len);
    rec.bvc_trampoline =
        BuildTrampoline(reinterpret_cast<std::uintptr_t>(bvc_hook->at), bvc_hook->len);
    rec.sh_trampoline =
        BuildTrampoline(reinterpret_cast<std::uintptr_t>(sh_hook->at), sh_hook->len);
    rec.shb_trampoline =
        BuildTrampoline(reinterpret_cast<std::uintptr_t>(shb_hook->at), shb_hook->len);
    if (rec.trampoline == nullptr || rec.crt_trampoline == nullptr ||
        rec.ui_trampoline == nullptr || rec.tm_trampoline == nullptr ||
        rec.ae_trampoline == nullptr || rec.vf_trampoline == nullptr ||
        rec.vfr_trampoline == nullptr || rec.vc_trampoline == nullptr ||
        rec.vcr_trampoline == nullptr || rec.srm_trampoline == nullptr ||
        rec.rrv_trampoline == nullptr || rec.spd_trampoline == nullptr ||
        rec.sss_trampoline == nullptr || rec.ssp_trampoline == nullptr ||
        rec.ssc_trampoline == nullptr || rec.bvc_trampoline == nullptr ||
        rec.sh_trampoline == nullptr || rec.shb_trampoline == nullptr ||
        !MakeHookJump(reinterpret_cast<void*>(&HookSourceSet), hook->len, rec.hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookCreateOrResizeTargets), crt_hook->len,
                      rec.crt_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookUiComposite), ui_hook->len, rec.ui_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookFinalTonemap), tm_hook->len, rec.tm_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookAutoExposure), ae_hook->len, rec.ae_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookVolumetricFogResolve), vf_hook->len,
                      rec.vf_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookVolFogRecordView), vfr_hook->len,
                      rec.vfr_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookVolumetricClouds), vc_hook->len,
                      rec.vc_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookVolumetricCloudsJob), vcj_hook->len,
                      rec.vcj_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookVolCloudsRecordView), vcr_hook->len,
                      rec.vcr_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookSceneRefractionMip), srm_hook->len,
                      rec.srm_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookRefractionRecordView), rrv_hook->len,
                      rec.rrv_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookAmdSpdSceneColor), spd_hook->len,
                      rec.spd_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookScreenSpaceShadows), sss_hook->len,
                      rec.sss_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookScreenSpaceShadowPartition), ssp_hook->len,
                      rec.ssp_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookScreenSpaceShadowCamMatrix), ssc_hook->len,
                      rec.ssc_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookBuildPerViewCb), bvc_hook->len,
                      rec.bvc_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookStencilHighlightRender), sh_hook->len,
                      rec.sh_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookStencilHighlightBlit), shb_hook->len,
                      rec.shb_hook_jump)) {
        if (rec.trampoline != nullptr) VirtualFree(rec.trampoline, 0, MEM_RELEASE);
        if (rec.crt_trampoline != nullptr) VirtualFree(rec.crt_trampoline, 0, MEM_RELEASE);
        if (rec.ui_trampoline != nullptr) VirtualFree(rec.ui_trampoline, 0, MEM_RELEASE);
        if (rec.tm_trampoline != nullptr) VirtualFree(rec.tm_trampoline, 0, MEM_RELEASE);
        if (rec.ae_trampoline != nullptr) VirtualFree(rec.ae_trampoline, 0, MEM_RELEASE);
        if (rec.vf_trampoline != nullptr) VirtualFree(rec.vf_trampoline, 0, MEM_RELEASE);
        if (rec.vfr_trampoline != nullptr) VirtualFree(rec.vfr_trampoline, 0, MEM_RELEASE);
        if (rec.vc_trampoline != nullptr) VirtualFree(rec.vc_trampoline, 0, MEM_RELEASE);
        if (rec.vcr_trampoline != nullptr) VirtualFree(rec.vcr_trampoline, 0, MEM_RELEASE);
        if (rec.srm_trampoline != nullptr) VirtualFree(rec.srm_trampoline, 0, MEM_RELEASE);
        if (rec.rrv_trampoline != nullptr) VirtualFree(rec.rrv_trampoline, 0, MEM_RELEASE);
        if (rec.spd_trampoline != nullptr) VirtualFree(rec.spd_trampoline, 0, MEM_RELEASE);
        if (rec.sss_trampoline != nullptr) VirtualFree(rec.sss_trampoline, 0, MEM_RELEASE);
        if (rec.ssp_trampoline != nullptr) VirtualFree(rec.ssp_trampoline, 0, MEM_RELEASE);
        if (rec.ssc_trampoline != nullptr) VirtualFree(rec.ssc_trampoline, 0, MEM_RELEASE);
        if (rec.bvc_trampoline != nullptr) VirtualFree(rec.bvc_trampoline, 0, MEM_RELEASE);
        if (rec.sh_trampoline != nullptr) VirtualFree(rec.sh_trampoline, 0, MEM_RELEASE);
        if (rec.shb_trampoline != nullptr) VirtualFree(rec.shb_trampoline, 0, MEM_RELEASE);
        rec.trampoline = nullptr;
        rec.crt_trampoline = nullptr;
        rec.ui_trampoline = nullptr;
        rec.tm_trampoline = nullptr;
        rec.ae_trampoline = nullptr;
        rec.vf_trampoline = nullptr;
        rec.vfr_trampoline = nullptr;
        rec.vc_trampoline = nullptr;
        rec.vcr_trampoline = nullptr;
        rec.srm_trampoline = nullptr;
        rec.rrv_trampoline = nullptr;
        rec.spd_trampoline = nullptr;
        rec.sss_trampoline = nullptr;
        rec.ssp_trampoline = nullptr;
        rec.ssc_trampoline = nullptr;
        rec.bvc_trampoline = nullptr;
        rec.sh_trampoline = nullptr;
        rec.shb_trampoline = nullptr;
        rec.state = InstallState::TrampolineFailed;
        return false;
    }
    rec.hook_index = static_cast<std::size_t>(hook - rec.sites);
    rec.crt_hook_index = static_cast<std::size_t>(crt_hook - rec.sites);
    rec.ui_hook_index = static_cast<std::size_t>(ui_hook - rec.sites);
    rec.tm_hook_index = static_cast<std::size_t>(tm_hook - rec.sites);
    rec.ae_hook_index = static_cast<std::size_t>(ae_hook - rec.sites);
    rec.vf_hook_index = static_cast<std::size_t>(vf_hook - rec.sites);
    rec.vfr_hook_index = static_cast<std::size_t>(vfr_hook - rec.sites);
    rec.vc_hook_index = static_cast<std::size_t>(vc_hook - rec.sites);
    rec.vcj_hook_index = static_cast<std::size_t>(vcj_hook - rec.sites);
    rec.vcr_hook_index = static_cast<std::size_t>(vcr_hook - rec.sites);
    rec.srm_hook_index = static_cast<std::size_t>(srm_hook - rec.sites);
    rec.rrv_hook_index = static_cast<std::size_t>(rrv_hook - rec.sites);
    rec.spd_hook_index = static_cast<std::size_t>(spd_hook - rec.sites);
    rec.sss_hook_index = static_cast<std::size_t>(sss_hook - rec.sites);
    rec.ssp_hook_index = static_cast<std::size_t>(ssp_hook - rec.sites);
    rec.ssc_hook_index = static_cast<std::size_t>(ssc_hook - rec.sites);
    rec.bvc_hook_index = static_cast<std::size_t>(bvc_hook - rec.sites);
    rec.sh_hook_index = static_cast<std::size_t>(sh_hook - rec.sites);
    rec.shb_hook_index = static_cast<std::size_t>(shb_hook - rec.sites);
    rec.state = InstallState::Prepared;
    return true;
}

CommitOutcome CommitTwoViewRoute(const patch::CodeWrite* extra, std::size_t n_extra) noexcept {
    InstallRecord& rec = g_install;
    if (rec.state != InstallState::Prepared || n_extra > 4) {
        return CommitOutcome::NotPrepared;
    }
    const FoundSite& hook = rec.sites[rec.hook_index];
    const FoundSite& crt_hook = rec.sites[rec.crt_hook_index];
    const FoundSite& ui_hook = rec.sites[rec.ui_hook_index];
    const FoundSite& tm_hook = rec.sites[rec.tm_hook_index];
    const FoundSite& ae_hook = rec.sites[rec.ae_hook_index];
    const FoundSite& vf_hook = rec.sites[rec.vf_hook_index];
    const FoundSite& vfr_hook = rec.sites[rec.vfr_hook_index];
    const FoundSite& vc_hook = rec.sites[rec.vc_hook_index];
    const FoundSite& vcj_hook = rec.sites[rec.vcj_hook_index];
    const FoundSite& vcr_hook = rec.sites[rec.vcr_hook_index];
    const FoundSite& srm_hook = rec.sites[rec.srm_hook_index];
    const FoundSite& rrv_hook = rec.sites[rec.rrv_hook_index];
    const FoundSite& spd_hook = rec.sites[rec.spd_hook_index];
    const FoundSite& sss_hook = rec.sites[rec.sss_hook_index];
    const FoundSite& ssp_hook = rec.sites[rec.ssp_hook_index];
    const FoundSite& ssc_hook = rec.sites[rec.ssc_hook_index];
    const FoundSite& bvc_hook = rec.sites[rec.bvc_hook_index];
    const FoundSite& sh_hook = rec.sites[rec.sh_hook_index];
    const FoundSite& shb_hook = rec.sites[rec.shb_hook_index];
    rec.write_count = 0;
    for (std::size_t i = 0; i < n_extra; ++i) {
        rec.writes[rec.write_count++] = extra[i];
    }
    for (std::size_t i = 0; i < kSiteCount; ++i) {
        if (kSites[i].kind == SiteKind::Patch) {
            FoundSite& f = rec.sites[i];
            rec.writes[rec.write_count++] =
                patch::CodeWrite{kSites[i].name, f.at, f.new_bytes, f.old_bytes, f.len};
        }
    }
    rec.patch_count = rec.write_count - n_extra;
    rec.writes[rec.write_count++] = patch::CodeWrite{kSites[rec.hook_index].name, hook.at,
                                                     rec.hook_jump, hook.old_bytes, hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{
        kSites[rec.crt_hook_index].name, crt_hook.at, rec.crt_hook_jump, crt_hook.old_bytes,
        crt_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{kSites[rec.ui_hook_index].name, ui_hook.at,
                                                     rec.ui_hook_jump, ui_hook.old_bytes, ui_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{kSites[rec.tm_hook_index].name, tm_hook.at,
                                                     rec.tm_hook_jump, tm_hook.old_bytes, tm_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{kSites[rec.ae_hook_index].name, ae_hook.at,
                                                     rec.ae_hook_jump, ae_hook.old_bytes, ae_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{kSites[rec.vf_hook_index].name, vf_hook.at,
                                                     rec.vf_hook_jump, vf_hook.old_bytes, vf_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{
        kSites[rec.vfr_hook_index].name, vfr_hook.at, rec.vfr_hook_jump, vfr_hook.old_bytes,
        vfr_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{kSites[rec.vc_hook_index].name, vc_hook.at,
                                                     rec.vc_hook_jump, vc_hook.old_bytes, vc_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{
        kSites[rec.vcj_hook_index].name, vcj_hook.at, rec.vcj_hook_jump, vcj_hook.old_bytes,
        vcj_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{
        kSites[rec.vcr_hook_index].name, vcr_hook.at, rec.vcr_hook_jump, vcr_hook.old_bytes,
        vcr_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{
        kSites[rec.srm_hook_index].name, srm_hook.at, rec.srm_hook_jump, srm_hook.old_bytes,
        srm_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{
        kSites[rec.rrv_hook_index].name, rrv_hook.at, rec.rrv_hook_jump, rrv_hook.old_bytes,
        rrv_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{
        kSites[rec.spd_hook_index].name, spd_hook.at, rec.spd_hook_jump, spd_hook.old_bytes,
        spd_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{
        kSites[rec.sss_hook_index].name, sss_hook.at, rec.sss_hook_jump, sss_hook.old_bytes,
        sss_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{
        kSites[rec.ssp_hook_index].name, ssp_hook.at, rec.ssp_hook_jump, ssp_hook.old_bytes,
        ssp_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{
        kSites[rec.ssc_hook_index].name, ssc_hook.at, rec.ssc_hook_jump, ssc_hook.old_bytes,
        ssc_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{
        kSites[rec.bvc_hook_index].name, bvc_hook.at, rec.bvc_hook_jump, bvc_hook.old_bytes,
        bvc_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{
        kSites[rec.sh_hook_index].name, sh_hook.at, rec.sh_hook_jump, sh_hook.old_bytes,
        sh_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{
        kSites[rec.shb_hook_index].name, shb_hook.at, rec.shb_hook_jump, shb_hook.old_bytes,
        shb_hook.len};

    // Publish the trampolines before their jumps can exist. The hooks still do nothing but pass
    // through until `g_hook_live` is set below, after the whole batch succeeded.
    g_orig_source_set = reinterpret_cast<SourceSetFn>(rec.trampoline);
    g_orig_create_or_resize_targets =
        reinterpret_cast<CreateOrResizeTargetsFn>(rec.crt_trampoline);
    g_orig_ui_composite = reinterpret_cast<UiCompositeFn>(rec.ui_trampoline);
    g_orig_final_tonemap = reinterpret_cast<FinalTonemapFn>(rec.tm_trampoline);
    g_orig_auto_exposure = reinterpret_cast<AutoExposureFn>(rec.ae_trampoline);
    g_orig_volfog_resolve = reinterpret_cast<VolumetricFogResolveFn>(rec.vf_trampoline);
    g_orig_volfog_record_view = reinterpret_cast<VolFogRecordViewFn>(rec.vfr_trampoline);
    g_orig_volumetric_clouds = reinterpret_cast<VolumetricCloudsFn>(rec.vc_trampoline);
    g_orig_volclouds_record_view = reinterpret_cast<VolCloudsRecordViewFn>(rec.vcr_trampoline);
    g_orig_scene_refraction_mip = reinterpret_cast<SceneRefractionMipFn>(rec.srm_trampoline);
    g_orig_refract_record_view = reinterpret_cast<RefractionRecordViewFn>(rec.rrv_trampoline);
    g_orig_amd_spd_scene_color = reinterpret_cast<AmdSpdSceneColorFn>(rec.spd_trampoline);
    g_orig_screen_space_shadows = reinterpret_cast<ScreenSpaceShadowsFn>(rec.sss_trampoline);
    g_orig_ss_shadow_partition =
        reinterpret_cast<ScreenSpaceShadowPartitionFn>(rec.ssp_trampoline);
    g_orig_ss_shadow_cam_matrix =
        reinterpret_cast<ScreenSpaceShadowCamMatrixFn>(rec.ssc_trampoline);
    g_orig_build_per_view_cb = reinterpret_cast<BuildPerViewCbFn>(rec.bvc_trampoline);
    g_orig_stencil_highlight_render =
        reinterpret_cast<StencilHighlightRenderFn>(rec.sh_trampoline);
    g_orig_stencil_highlight_blit =
        reinterpret_cast<StencilHighlightBlitFn>(rec.shb_trampoline);
    MemoryBarrier();

    rec.apply = ApplyCodeWrites(rec.writes, rec.write_count);
    if (!rec.apply.ok) {
        rec.state = InstallState::WriteFailed;
        if (rec.apply.rollback_failures() == 0) {
            // Nothing is left changed: the jumps are not in place and the trampolines are unused.
            g_orig_source_set = nullptr;
            g_orig_create_or_resize_targets = nullptr;
            g_orig_ui_composite = nullptr;
            g_orig_final_tonemap = nullptr;
            g_orig_auto_exposure = nullptr;
            g_orig_volfog_resolve = nullptr;
            g_orig_volfog_record_view = nullptr;
            g_orig_volumetric_clouds = nullptr;
            g_orig_volclouds_record_view = nullptr;
            g_orig_scene_refraction_mip = nullptr;
            g_orig_refract_record_view = nullptr;
            g_orig_amd_spd_scene_color = nullptr;
            g_orig_screen_space_shadows = nullptr;
            g_orig_ss_shadow_partition = nullptr;
            g_orig_ss_shadow_cam_matrix = nullptr;
            g_orig_build_per_view_cb = nullptr;
            g_orig_stencil_highlight_render = nullptr;
            g_orig_stencil_highlight_blit = nullptr;
            VirtualFree(rec.trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.crt_trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.ui_trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.tm_trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.ae_trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.vf_trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.vfr_trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.vc_trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.vcr_trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.srm_trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.rrv_trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.spd_trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.sss_trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.ssp_trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.ssc_trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.bvc_trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.sh_trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.shb_trampoline, 0, MEM_RELEASE);
            rec.trampoline = nullptr;
            rec.crt_trampoline = nullptr;
            rec.ui_trampoline = nullptr;
            rec.tm_trampoline = nullptr;
            rec.ae_trampoline = nullptr;
            rec.vf_trampoline = nullptr;
            rec.vfr_trampoline = nullptr;
            rec.vc_trampoline = nullptr;
            rec.vcr_trampoline = nullptr;
            rec.srm_trampoline = nullptr;
            rec.rrv_trampoline = nullptr;
            rec.spd_trampoline = nullptr;
            rec.sss_trampoline = nullptr;
            rec.ssp_trampoline = nullptr;
            rec.ssc_trampoline = nullptr;
            rec.bvc_trampoline = nullptr;
            rec.sh_trampoline = nullptr;
            rec.shb_trampoline = nullptr;
            return CommitOutcome::FailedNothingLeft;
        }
        // Something could not be put back (possibly the jump): the trampolines stay published,
        // so the hooks pass every call through to the game, forever (`g_hook_live` stays false).
        return CommitOutcome::FailedLeftChanged;
    }
    rec.state = InstallState::Installed;
    g_hook_live.store(true, std::memory_order_release);
    return CommitOutcome::Installed;
}

void LogTwoViewInstall() {
    const InstallRecord& rec = g_install;
    switch (rec.state) {
        case InstallState::NotRun:
            Log("two-views: not installed (not a static load at process start); the game runs flat");
            return;
        case InstallState::NoTextSection:
            Log("two-views: DS2.exe .text not found; nothing changed, the game runs flat");
            return;
        case InstallState::Blocked:
            Log("two-views: not installed: %s; nothing changed, the game runs flat",
                rec.blocked_reason != nullptr ? rec.blocked_reason : "a required site failed");
            return;
        default:
            break;
    }
    for (std::size_t i = 0; i < kSiteCount; ++i) {
        const FoundSite& f = rec.sites[i];
        const char* what = f.state == SiteState::Found         ? "unique match"
                           : f.state == SiteState::NotUnique   ? "NOT unique"
                           : f.state == SiteState::BytesDiffer ? "bytes differ"
                           : f.state == SiteState::BadEntry    ? "bad table entry"
                                                               : "not scanned";
        Log("ruling-52: two-views site %s (%s) %s, %zu match(es), DS2.exe+0x%llX", kSites[i].name,
            KindName(kSites[i].kind), what, f.matches, static_cast<unsigned long long>(f.rva));
    }
    switch (rec.state) {
        case InstallState::SitesMissing:
            Log("two-views: a site is missing or not unique; nothing changed, the game runs flat");
            return;
        case InstallState::NotResolved:
            Log("two-views: a call target or the view-mode array did not resolve; nothing changed, "
                "the game runs flat");
            return;
        case InstallState::TrampolineFailed:
            Log("two-views: could not build the trampoline; nothing changed, the game runs flat");
            return;
        case InstallState::WriteFailed: {
            char msg[2048];
            Log("two-views: install refused: %s",
                DescribeApplyFailure(rec.apply, rec.writes, msg, sizeof(msg)));
            Log(rec.apply.rollback_failures() != 0
                    ? "two-views: not everything could be put back (see above); the hook stays "
                      "dormant and passes everything through; restart the game without the DLL "
                      "if it misbehaves"
                    : "two-views: nothing changed, the game runs flat");
            return;
        }
        case InstallState::Prepared:
            Log("two-views: sites found but never committed; nothing changed, the game runs flat");
            return;
        case InstallState::Installed:
            Log("two-views: installed at process start (static load, before the exe entry point): "
                "%zu sites, %zu patches and the source-set hook; two views start after %llu "
                "single-view frames when stereo_mode=dual",
                kSiteCount, rec.patch_count,
                static_cast<unsigned long long>(two_views::kWarmupFrames));
            return;
        default:
            return;
    }
}

void MarkTwoViewConfigReady() noexcept {
    g_config_ready.store(true, std::memory_order_release);
}

void NoteTwoViewNoTextSection() noexcept {
    g_install.state = InstallState::NoTextSection;
}

void NoteTwoViewBlocked(const char* reason) noexcept {
    g_install.state = InstallState::Blocked;
    g_install.blocked_reason = reason;
}

}  // namespace ds2sbs
