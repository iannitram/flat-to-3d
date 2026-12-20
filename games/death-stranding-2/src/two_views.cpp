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
using UiCompositeFn = void (*)(std::uint64_t, std::uint64_t, std::uint64_t, std::uint64_t,
                               std::uint64_t, std::uint64_t, std::uint64_t, std::uint64_t);
using FinalTonemapFn = void (*)(void*, void*, void*, void*, void*);
using SetFromFrustumFn = bool (*)(decima::CameraState*, const decima::ViewFrustumInfo*);
using RecordFromCameraFn = void (*)(void*, const void*, const void*);

SourceSetFn g_orig_source_set = nullptr;
UiCompositeFn g_orig_ui_composite = nullptr;
FinalTonemapFn g_orig_final_tonemap = nullptr;
SetFromFrustumFn g_set_from_frustum = nullptr;      // the game's own function (not hooked)
RecordFromCameraFn g_record_from_camera = nullptr;  // the game's own function (not hooked)
std::uint8_t* const* g_view_mode_array = nullptr;   // global pointer to a per-view mode byte array
std::uint32_t* g_post_mask = nullptr;              // #511 diagnostic: PostProcessor feature bitmask

std::atomic<bool> g_hook_live{false};      // the jump is in place and the call targets resolved
std::atomic<bool> g_config_ready{false};   // the ini has been read
std::atomic<bool> g_active{false};
std::uint64_t g_single_view_frames = 0;  // render thread only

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
    std::uint8_t ui_hook_jump[64]{};
    std::uint8_t* ui_trampoline = nullptr;
    std::size_t ui_hook_index = 0;
    std::uint8_t tm_hook_jump[64]{};
    std::uint8_t* tm_trampoline = nullptr;
    std::size_t tm_hook_index = 0;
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
        if (!g_saved_render.saved) {
            std::memcpy(&g_saved_render.aa_mode, rs + two_views::kRenderSystemAaMode, 4);
            g_saved_render.drs_on = rs[two_views::kRenderSystemDrsOn];
            std::memcpy(&g_saved_render.drs_scale, rs + two_views::kRenderSystemDrsScale, 4);
            std::memcpy(&g_saved_render.drs_active_scale,
                        rs + two_views::kRenderSystemDrsActiveScale, 4);
            if (g_post_mask != nullptr) {
                g_saved_render.post_mask = *g_post_mask;
            }
            g_saved_render.saved = true;
        }
        const std::int32_t aa_off = 0;
        const float render_scale = GlobalRig().Params().render_scale;
        std::memcpy(rs + two_views::kRenderSystemAaMode, &aa_off, 4);
        rs[two_views::kRenderSystemDrsOn] = 0;
        std::memcpy(rs + two_views::kRenderSystemDrsScale, &render_scale, 4);
        std::memcpy(rs + two_views::kRenderSystemDrsActiveScale, &render_scale, 4);
        if (g_post_mask != nullptr) {
            // #511: clear bit 0x0004 (right-eye sky blowout) and bit 0x0002 (u=0.5 raindrop clamp).
            *g_post_mask = g_saved_render.post_mask & ~0x0006U;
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
        if (g_post_mask != nullptr) {
            *g_post_mask = g_saved_render.post_mask;
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
    }
    g_saved_render.saved = false;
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
            Log("two-views: steady full=%dx%d active_drs=%.2f", full.x1 - full.x0,
                full.y1 - full.y0, active_scale);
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
            // #530: Zero cb+0x38 ({-u0/(u1-u0), -v0/(v1-v0)}) for any view with x0 > 0 so
            // FinalTonemap samples View 1's own [x0..x1) pixels instead of shifting back onto View 0.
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
    FoundSite* ui_hook = nullptr;
    FoundSite* tm_hook = nullptr;
    for (std::size_t i = 0; i < kSiteCount; ++i) {
        const Site& site = kSites[i];
        FoundSite& f = rec.sites[i];
        const std::string_view name = site.name;
        if (name == "SourceSetConsumer") {
            hook = &f;
        } else if (name == "UiComposite") {
            ui_hook = &f;
        } else if (name == "FinalTonemap") {
            tm_hook = &f;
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
        }
    }
    if (hook == nullptr || ui_hook == nullptr || tm_hook == nullptr ||
        g_set_from_frustum == nullptr ||
        g_record_from_camera == nullptr || g_view_mode_array == nullptr ||
        hook->len > sizeof(rec.hook_jump) || ui_hook->len > sizeof(rec.ui_hook_jump) ||
        tm_hook->len > sizeof(rec.tm_hook_jump)) {
        rec.state = InstallState::NotResolved;
        return false;
    }

    // Build (do not publish) the trampolines and the batch; nothing is written here.
    rec.trampoline = BuildTrampoline(reinterpret_cast<std::uintptr_t>(hook->at), hook->len);
    rec.ui_trampoline = BuildTrampoline(reinterpret_cast<std::uintptr_t>(ui_hook->at), ui_hook->len);
    rec.tm_trampoline = BuildTrampoline(reinterpret_cast<std::uintptr_t>(tm_hook->at), tm_hook->len);
    if (rec.trampoline == nullptr || rec.ui_trampoline == nullptr || rec.tm_trampoline == nullptr ||
        !MakeHookJump(reinterpret_cast<void*>(&HookSourceSet), hook->len, rec.hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookUiComposite), ui_hook->len, rec.ui_hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookFinalTonemap), tm_hook->len, rec.tm_hook_jump)) {
        if (rec.trampoline != nullptr) VirtualFree(rec.trampoline, 0, MEM_RELEASE);
        if (rec.ui_trampoline != nullptr) VirtualFree(rec.ui_trampoline, 0, MEM_RELEASE);
        if (rec.tm_trampoline != nullptr) VirtualFree(rec.tm_trampoline, 0, MEM_RELEASE);
        rec.trampoline = nullptr;
        rec.ui_trampoline = nullptr;
        rec.tm_trampoline = nullptr;
        rec.state = InstallState::TrampolineFailed;
        return false;
    }
    rec.hook_index = static_cast<std::size_t>(hook - rec.sites);
    rec.ui_hook_index = static_cast<std::size_t>(ui_hook - rec.sites);
    rec.tm_hook_index = static_cast<std::size_t>(tm_hook - rec.sites);
    rec.state = InstallState::Prepared;
    return true;
}

CommitOutcome CommitTwoViewRoute(const patch::CodeWrite* extra, std::size_t n_extra) noexcept {
    InstallRecord& rec = g_install;
    if (rec.state != InstallState::Prepared || n_extra > 4) {
        return CommitOutcome::NotPrepared;
    }
    const FoundSite& hook = rec.sites[rec.hook_index];
    const FoundSite& ui_hook = rec.sites[rec.ui_hook_index];
    const FoundSite& tm_hook = rec.sites[rec.tm_hook_index];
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
    rec.writes[rec.write_count++] = patch::CodeWrite{kSites[rec.ui_hook_index].name, ui_hook.at,
                                                     rec.ui_hook_jump, ui_hook.old_bytes, ui_hook.len};
    rec.writes[rec.write_count++] = patch::CodeWrite{kSites[rec.tm_hook_index].name, tm_hook.at,
                                                     rec.tm_hook_jump, tm_hook.old_bytes, tm_hook.len};

    // Publish the trampolines before their jumps can exist. The hooks still do nothing but pass
    // through until `g_hook_live` is set below, after the whole batch succeeded.
    g_orig_source_set = reinterpret_cast<SourceSetFn>(rec.trampoline);
    g_orig_ui_composite = reinterpret_cast<UiCompositeFn>(rec.ui_trampoline);
    g_orig_final_tonemap = reinterpret_cast<FinalTonemapFn>(rec.tm_trampoline);
    MemoryBarrier();

    rec.apply = ApplyCodeWrites(rec.writes, rec.write_count);
    if (!rec.apply.ok) {
        rec.state = InstallState::WriteFailed;
        if (rec.apply.rollback_failures() == 0) {
            // Nothing is left changed: the jumps are not in place and the trampolines are unused.
            g_orig_source_set = nullptr;
            g_orig_ui_composite = nullptr;
            g_orig_final_tonemap = nullptr;
            VirtualFree(rec.trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.ui_trampoline, 0, MEM_RELEASE);
            VirtualFree(rec.tm_trampoline, 0, MEM_RELEASE);
            rec.trampoline = nullptr;
            rec.ui_trampoline = nullptr;
            rec.tm_trampoline = nullptr;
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
