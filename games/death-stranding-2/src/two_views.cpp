// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) two real views in one frame (#446, ruling 78).
//
// Ported from the live probe of 2026-12-15 (DS2.exe 1.10.89.0): with these hooks and patches,
// gameplay renders both eyes side by side in one frame, each with its own camera, at about 34 fps.
// Every site comes from `two_views::kSites` and must match exactly once in `.text` (ruling 52).

#include <windows.h>

#include <atomic>
#include <cstring>
#include <optional>
#include <string_view>
#include <vector>

#include "ds2sbs/pattern_scan.hpp"
#include "ds2sbs/runtime.hpp"
#include "ds2sbs/two_views.hpp"

namespace ds2sbs {
namespace {

using two_views::kSites;
using two_views::Site;
using two_views::SiteGroup;
using two_views::SiteKind;

using SourceSetFn = std::uint64_t (*)(void*, void*, void*, void*, void*, void*, void*, void*);
using SetFromFrustumFn = bool (*)(decima::CameraState*, const decima::ViewFrustumInfo*);
using RecordFromCameraFn = void (*)(void*, const void*, const void*);

SourceSetFn g_orig_source_set = nullptr;
SetFromFrustumFn g_set_from_frustum = nullptr;      // the game's own function (not hooked)
RecordFromCameraFn g_record_from_camera = nullptr;  // the game's own function (not hooked)
std::uint8_t* const* g_view_mode_array = nullptr;   // global pointer to a per-view mode byte array

std::atomic<bool> g_active{false};
std::uint64_t g_single_view_frames = 0;  // render thread only

// The set passed instead of the game's. The consumer copies what it needs during the call.
alignas(16) std::uint8_t g_records[2][two_views::kRecordSize]{};
two_views::ViewSet g_two_set{};

std::optional<std::vector<std::uint8_t>> ParseBytes(const char* hex) {
    if (hex == nullptr || hex[0] == '\0') {
        return std::vector<std::uint8_t>{};
    }
    const auto parsed = pattern::ParsePattern(hex);
    if (!parsed.has_value()) {
        return std::nullopt;
    }
    std::vector<std::uint8_t> out;
    out.reserve(parsed->size());
    for (const auto& b : *parsed) {
        if (b.wildcard) {
            return std::nullopt;
        }
        out.push_back(b.value);
    }
    return out;
}

struct FoundSite {
    const Site* site = nullptr;
    std::uint8_t* at = nullptr;
    std::vector<std::uint8_t> old_bytes;
    std::vector<std::uint8_t> new_bytes;
};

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
        g_set_from_frustum(reinterpret_cast<decima::CameraState*>(cam), &vf);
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

std::uint64_t HookSourceSet(void* rs, void* set, void* a3, void* a4, void* a5, void* a6, void* a7,
                            void* a8) {
    auto& rig = GlobalRig();
    if (rig.Mode() != stereo::DebugViewMode::StereoSbs || set == nullptr) {
        // F9 flat: one view again, and the warm-up starts over before two views return.
        if (g_active.exchange(false, std::memory_order_relaxed)) {
            Log("two-views: off (flat); the game's single view is used");
        }
        g_single_view_frames = 0;
        return g_orig_source_set(rs, set, a3, a4, a5, a6, a7, a8);
    }
    if (g_single_view_frames < two_views::kWarmupFrames) {
        ++g_single_view_frames;
        return g_orig_source_set(rs, set, a3, a4, a5, a6, a7, a8);
    }
    const stereo::StereoParams& params = rig.Params();
    const double half_ipd_m = 0.5 * static_cast<double>(params.ipd_metres());
    const double convergence_m = static_cast<double>(params.convergence_m);
    if (BuildTwoViews(static_cast<const two_views::ViewSet*>(set), half_ipd_m, convergence_m)) {
        if (!g_active.exchange(true, std::memory_order_relaxed)) {
            Log("two-views: on; two views side by side (half_ipd=%.4f m, convergence=%.2f m)",
                half_ipd_m, convergence_m);
        }
        return g_orig_source_set(rs, &g_two_set, a3, a4, a5, a6, a7, a8);
    }
    return g_orig_source_set(rs, set, a3, a4, a5, a6, a7, a8);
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

bool InstallTwoViewRoute(const pattern::SectionSpan& text, std::uintptr_t module_end) {
    const stereo::StereoParams& params = GlobalRig().Params();
    if (!params.two_views) {
        Log("two-views: stereo_mode is not dual; leaving the game's single view alone");
        return false;
    }
    // The two views share one temporal history (TAA / DRS jitter), so anti-aliasing must stay off
    // until each eye has its own history. `ds2_aa_off=0` is overridden, not honoured.
    if (!params.aa_off) {
        Log("two-views: ds2_aa_off=0 overridden; anti-aliasing is forced off with two views (no "
            "per-eye temporal history yet)");
    }
    const bool aa_off = true;

    // Phase 1: find and check every site. Nothing is written until all are good.
    std::vector<FoundSite> found;
    found.reserve(two_views::kSiteCount);
    int missing = 0;
    for (const Site& site : kSites) {
        if (site.group == SiteGroup::AntiAliasOff && !aa_off) {
            continue;
        }
        const pattern::UniqueMatch m = pattern::FindUniqueInSpan(text, site.pattern);
        if (!m.ok()) {
            Log("ruling-52: two-views site %s (%s) matched %zu time(s), expected 1", site.name,
                KindName(site.kind), m.match_count);
            ++missing;
            continue;
        }
        FoundSite f{};
        f.site = &site;
        f.at = reinterpret_cast<std::uint8_t*>(m.address + site.offset);
        const auto old_bytes = ParseBytes(site.old_bytes);
        const auto new_bytes = ParseBytes(site.new_bytes);
        if (!old_bytes || !new_bytes || old_bytes->empty() ||
            (site.kind == SiteKind::Patch && new_bytes->size() != old_bytes->size()) ||
            reinterpret_cast<std::uintptr_t>(f.at) + old_bytes->size() >
                reinterpret_cast<std::uintptr_t>(text.data) + text.size) {
            Log("ruling-52: two-views site %s has a bad table entry", site.name);
            ++missing;
            continue;
        }
        if (std::memcmp(f.at, old_bytes->data(), old_bytes->size()) != 0) {
            Log("ruling-52: two-views site %s at DS2.exe+0x%llX: bytes differ", site.name,
                static_cast<unsigned long long>(m.rva + site.offset));
            ++missing;
            continue;
        }
        f.old_bytes = *old_bytes;
        f.new_bytes = *new_bytes;
        Log("ruling-52: two-views site %s (%s) unique match at DS2.exe+0x%llX", site.name,
            KindName(site.kind), static_cast<unsigned long long>(m.rva + site.offset));
        found.push_back(std::move(f));
    }
    if (missing != 0) {
        Log("two-views: %d site(s) missing or not unique; nothing changed, the game runs flat",
            missing);
        return false;
    }

    // Resolve the calls and the view-mode array pointer.
    FoundSite* hook = nullptr;
    for (FoundSite& f : found) {
        const std::string_view name = f.site->name;
        if (f.site->kind == SiteKind::Hook) {
            hook = &f;
        } else if (name == "CameraStateSetFromFrustum") {
            g_set_from_frustum = reinterpret_cast<SetFromFrustumFn>(f.at);
        } else if (name == "RecordFromCamera") {
            g_record_from_camera = reinterpret_cast<RecordFromCameraFn>(f.at);
        } else if (f.site->kind == SiteKind::RipRead) {
            const std::uintptr_t slot = pattern::ResolveRipRelative(
                reinterpret_cast<std::uintptr_t>(f.at), two_views::kRipReadDispOffset,
                two_views::kRipReadNextOffset);
            if (slot >= text.module_base && slot + sizeof(void*) <= module_end) {
                g_view_mode_array = reinterpret_cast<std::uint8_t* const*>(slot);
            }
        }
    }
    if (hook == nullptr || g_set_from_frustum == nullptr || g_record_from_camera == nullptr ||
        g_view_mode_array == nullptr) {
        Log("two-views: a call target or the view-mode array did not resolve; nothing changed, "
            "the game runs flat");
        return false;
    }

    // Phase 2: every patch, then the hook jump last, in one batch with all other threads
    // suspended. The trampoline is built and published before its jump is written.
    std::uint8_t* tramp = BuildTrampoline(reinterpret_cast<std::uintptr_t>(hook->at),
                                          hook->old_bytes.size());
    static std::uint8_t hook_jump[64]{};
    if (tramp == nullptr || hook->old_bytes.size() > sizeof(hook_jump) ||
        !MakeHookJump(reinterpret_cast<void*>(&HookSourceSet), hook->old_bytes.size(), hook_jump)) {
        Log("two-views: could not build the %s trampoline; nothing changed, the game runs flat",
            hook->site->name);
        if (tramp != nullptr) {
            VirtualFree(tramp, 0, MEM_RELEASE);
        }
        return false;
    }
    g_orig_source_set = reinterpret_cast<SourceSetFn>(tramp);
    MemoryBarrier();

    std::vector<patch::CodeWrite> writes;
    writes.reserve(found.size());
    for (const FoundSite& f : found) {
        if (f.site->kind == SiteKind::Patch) {
            writes.push_back(patch::CodeWrite{f.site->name, f.at, f.new_bytes.data(),
                                              f.old_bytes.data(), f.new_bytes.size()});
        }
    }
    const std::size_t patch_count = writes.size();
    writes.push_back(patch::CodeWrite{hook->site->name, hook->at, hook_jump,
                                      hook->old_bytes.data(), hook->old_bytes.size()});

    patch::ApplyResult result{};
    SuspendReport report{};
    const SuspendedApply how =
        ApplyCodeWritesSuspended(writes.data(), writes.size(), result, &report);
    if (how != SuspendedApply::Done || !result.ok) {
        char msg[2048];
        Log("two-views: install refused: %s",
            DescribeApplyFailure(how, report, result, writes.data(), msg, sizeof(msg)));
        if (result.rollback_failures() != 0) {
            Log("two-views: not everything could be put back (see above); restart the game without the "
                "DLL if it misbehaves");
        } else {
            Log("two-views: nothing changed, the game runs flat");
            g_orig_source_set = nullptr;
            VirtualFree(tramp, 0, MEM_RELEASE);
        }
        return false;
    }
    Log("two-views: armed (%zu sites, %zu patches, anti-aliasing off); two views start after %llu "
        "single-view frames",
        found.size(), patch_count, static_cast<unsigned long long>(two_views::kWarmupFrames));
    return true;
}

}  // namespace ds2sbs
