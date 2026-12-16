// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) pattern-scanned Decima `StreamingManager` /
// `IStreamingSystem` (`+0x578`) camera listener & Ruling-52 uniqueness gate (#444, #445).
//
// Derived from license-verified GPL-3.0 peer references:
// - `ahvonenj/ds2-arachnophobia-mod` (`third_party/ds2-decima/ds2_camera_hooks.cpp`, GPL-3.0,
//   credit: ahvonenj, built on `ShadelessFox/death-stranding-2-localizer`, GPL-3.0)
// - `ShadelessFox/odradek` (`third_party/ds2-decima/odradek_ds2_camera_types.json`, GPL-3.0,
//   credit: ShadelessFox)
// - `cauldronloader/cauldron` (`third_party/ds2-decima/decima_rtti_sys.rs` &
//   `pe_pattern_scan.rs`, GPL-3.0, credit: Pyrrha Wills and Cauldron contributors)

#include <windows.h>
#include <tlhelp32.h>
#include <intrin.h>

#include <algorithm>
#include <atomic>
#include <cstdio>
#include <cstring>
#include <mutex>
#include <vector>

#include "ds2sbs/decima_types.hpp"
#include "ds2sbs/pattern_scan.hpp"
#include "ds2sbs/runtime.hpp"

namespace ds2sbs {
namespace {

// Peer `.text` signatures from `third_party/ds2-decima/ds2_camera_hooks.cpp` (`DS2.exe` v1.10.89.0).
// Every signature MUST match uniquely (`count == 1`) inside `.text` at load time (Ruling 52).
constexpr const char* kSigStreamingManagerCtor =
    "48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 48 89 7C 24 20 41 56 48 83 EC 20 33 ED 48 8D 05";

// Notice `kSigStreamingManagerCtor` begins with four fixed 5-byte `mov [rsp+disp8], reg` stores
// (`4 * 5 = 20` bytes — zero RIP-relative operands in the first 20 bytes!), allowing a clean
// self-contained 14-byte x64 absolute jump trampoline without external Detours libraries when
// `gStreamingManager` is not yet constructed.
constexpr std::size_t kCtorPrologueCopyBytes = 20;
constexpr std::size_t kAbsJmpBytes = 14;

constexpr const char* kSigStreamingManagerStore =
    "48 89 05 ?? ?? ?? ?? E8 ?? ?? ?? ?? 33 D2 41 B8 F8 0A 00 00 48 8B C8 48 8B D8 E8";

// `CameraState::SetFromViewFrustumInfo(CameraState* dst, const ViewFrustumInfo* src)`
// Unique `.text` pattern (`count == 1` required by Ruling 52); first 16 bytes have zero
// RIP-relative operands (`mov [rsp+18h], rbx; push rsi; push rdi; push r14; sub rsp, 0F0h`).
constexpr const char* kSigCameraStateSetFromFrustum =
    "48 89 5C 24 18 56 57 41 56 48 81 EC F0 00 00 00 48 8B 05 ?? ?? ?? ?? 48 33 C4 48 89 84 24 E0 00 00 00 C5 FC 10 02";
constexpr std::size_t kCameraStatePrologueCopyBytes = 16;

std::uintptr_t g_module_base = 0;
std::uintptr_t g_module_end = 0;

struct TrackedFollowCamera {
    decima::RTTIRefObject* object = nullptr;
    float base_fov = 0.0f;
    float base_distance = 0.0f;
};

std::mutex g_camera_mutex;
std::vector<TrackedFollowCamera> g_follow_cameras;
std::vector<decima::RTTIRefObject*> g_camera_entities;
const decima::DecimaRTTI* g_ds_camera_param_rtti = nullptr;
const decima::DecimaRTTI* g_camera_entity_rtti = nullptr;
std::atomic<std::uint64_t> g_camera_updates{0};

[[nodiscard]] bool InMainModule(const void* ptr) noexcept {
    const auto addr = reinterpret_cast<std::uintptr_t>(ptr);
    return addr >= g_module_base && addr < g_module_end;
}

void WriteAbsJump64(std::uint8_t* dst, std::uintptr_t target) noexcept {
    // FF 25 00 00 00 00 <u64 target>  (jmp qword ptr [rip+0])
    dst[0] = 0xFF;
    dst[1] = 0x25;
    dst[2] = 0x00;
    dst[3] = 0x00;
    dst[4] = 0x00;
    dst[5] = 0x00;
    std::memcpy(dst + 6, &target, sizeof(target));
}

void TrackLoadedObject(decima::RTTIRefObject* object) {
    if (object == nullptr || !InMainModule(object->vftable) ||
        object->vftable->get_rtti == nullptr ||
        !InMainModule(reinterpret_cast<const void*>(object->vftable->get_rtti))) {
        return;
    }
    const decima::DecimaRTTI* rtti = object->vftable->get_rtti(object);
    if (!InMainModule(rtti) || rtti->kind != decima::DecimaRTTIKind::Compound) {
        return;
    }
    const auto* compound = reinterpret_cast<const decima::DecimaRTTICompound*>(rtti);
    if (!InMainModule(compound->type_name)) {
        return;
    }

    if (g_ds_camera_param_rtti == nullptr &&
        std::strcmp(compound->type_name, "DSCameraParameter") == 0) {
        if (compound->size < decima::offsets::kDSCameraParamMinExpectedSize) {
            Log("rtti: DSCameraParameter size %u < expected %u; skipping follow-camera tracking",
                compound->size, decima::offsets::kDSCameraParamMinExpectedSize);
            return;
        }
        g_ds_camera_param_rtti = rtti;
        Log("rtti: verified DSCameraParameter compound (size=%u)", compound->size);
    }

    if (g_camera_entity_rtti == nullptr &&
        std::strcmp(compound->type_name, "CameraEntity") == 0) {
        g_camera_entity_rtti = rtti;
        Log("rtti: verified CameraEntity compound (size=%u)", compound->size);
    }

    if (rtti == g_ds_camera_param_rtti) {
        const auto* bytes = reinterpret_cast<const std::uint8_t*>(object);
        const auto cam_type =
            static_cast<decima::EDSCameraType>(bytes[decima::offsets::kDSCameraParamType]);
        if (cam_type == decima::EDSCameraType::Around) {
            TrackedFollowCamera entry{};
            entry.object = object;
            std::memcpy(&entry.base_distance,
                        bytes + decima::offsets::kDSCameraParamDistance +
                            decima::offsets::kCameraParmVal,
                        sizeof(float));
            std::memcpy(&entry.base_fov,
                        bytes + decima::offsets::kDSCameraParamFov +
                            decima::offsets::kCameraParmVal,
                        sizeof(float));
            std::lock_guard<std::mutex> lock(g_camera_mutex);
            g_follow_cameras.push_back(entry);
            Log("camera: tracked Around DSCameraParameter=%p distance=%.2f fov=%.2f (total=%zu)",
                static_cast<void*>(object), entry.base_distance, entry.base_fov,
                g_follow_cameras.size());
        }
    } else if (rtti == g_camera_entity_rtti) {
        std::lock_guard<std::mutex> lock(g_camera_mutex);
        g_camera_entities.push_back(object);
        float fov = 0.0f;
        float near_p = 0.0f;
        float far_p = 0.0f;
        const auto* bytes = reinterpret_cast<const std::uint8_t*>(object);
        std::memcpy(&fov, bytes + decima::offsets::kCameraEntityFov, sizeof(float));
        std::memcpy(&near_p, bytes + decima::offsets::kCameraEntityNearPlane, sizeof(float));
        std::memcpy(&far_p, bytes + decima::offsets::kCameraEntityFarPlane, sizeof(float));
        Log("camera: tracked CameraEntity=%p fov=%.2f near=%.3f far=%.1f (total=%zu)",
            static_cast<void*>(object), fov, near_p, far_p, g_camera_entities.size());
    }
}

void UntrackUnloadingObjects(const decima::DecimaArray<decima::DecimaRef<decima::RTTIRefObject>>& objects) {
    std::lock_guard<std::mutex> lock(g_camera_mutex);
    if (g_follow_cameras.empty() && g_camera_entities.empty()) {
        return;
    }
    for (std::uint32_t i = 0; i < objects.count; ++i) {
        const decima::RTTIRefObject* obj = objects.items[i].ptr;
        if (obj == nullptr) continue;
        std::erase_if(g_follow_cameras,
                      [obj](const TrackedFollowCamera& e) { return e.object == obj; });
        std::erase_if(g_camera_entities,
                      [obj](const decima::RTTIRefObject* e) { return e == obj; });
    }
}

class StreamingCameraListener final : public decima::IStreamingSystemEvents {
public:
    void OnFinishLoadGroup(
        const decima::DecimaArray<decima::DecimaRef<decima::RTTIRefObject>>& objects) override {
        static std::atomic<long> group_counter{0};
        const long n = group_counter.fetch_add(1, std::memory_order_relaxed) + 1;
        if (n == 1) {
            Log("streaming: first Decima object group loaded (%u objects); listener is live",
                objects.count);
        }
        for (std::uint32_t i = 0; i < objects.count; ++i) {
            TrackLoadedObject(objects.items[i].ptr);
        }
    }

    void OnBeforeUnloadGroup(
        const decima::DecimaArray<decima::DecimaRef<decima::RTTIRefObject>>& objects) override {
        UntrackUnloadingObjects(objects);
    }
};

StreamingCameraListener g_listener{};

bool RegisterStreamingListener(void* manager, const char* source_label) {
    if (manager == nullptr) {
        return false;
    }
    auto* system_slot = reinterpret_cast<void**>(
        reinterpret_cast<std::uint8_t*>(manager) + decima::offsets::kStreamingSystemOffset);
    void* system = *system_slot;
    MEMORY_BASIC_INFORMATION mbi{};
    if (system == nullptr || VirtualQuery(system, &mbi, sizeof(mbi)) == 0 ||
        mbi.State != MEM_COMMIT) {
        Log("streaming: IStreamingSystem* %p at +0x578 is not committed (%s); aborting to flat",
            system, source_label);
        return false;
    }

    const auto* vtable = *reinterpret_cast<const decima::IStreamingSystemVTable* const*>(system);
    if (!InMainModule(vtable) ||
        !InMainModule(reinterpret_cast<const void*>(vtable->add_event_listener))) {
        Log("streaming: IStreamingSystem vtable %p lies outside DS2.exe (%s); aborting to flat",
            static_cast<const void*>(vtable), source_label);
        return false;
    }

    vtable->add_event_listener(system, &g_listener);
    Log("streaming: registered IStreamingSystem listener (%s) system=%p vtable_rva=+0x%llX",
        source_label,
        system,
        static_cast<unsigned long long>(reinterpret_cast<std::uintptr_t>(vtable) - g_module_base));
    return true;
}

using StreamingManagerCtorFn = void* (*)(void*);
StreamingManagerCtorFn g_orig_streaming_ctor = nullptr;

void* StreamingManagerCtorHook(void* manager) {
    void* result = g_orig_streaming_ctor(manager);
    RegisterStreamingListener(manager, "StreamingManager::StreamingManager hook");
    return result;
}

using CameraStateSetFromFrustumFn = bool (*)(decima::CameraState*, const decima::ViewFrustumInfo*);
CameraStateSetFromFrustumFn g_orig_camera_state_set_from_frustum = nullptr;
bool g_sbs_cam = false;  // #446: per-eye cameras live in the view records (no per-frame eye shift)
std::atomic<std::uint64_t> g_frustum_calls{0};
std::atomic<std::uint64_t> g_frustum_shifts{0};

// #446 view probe: which call sites run per frame (return address two levels up), main-perspective or not.
struct CallSiteStat { std::uintptr_t ret1, ret2; bool main; std::uint32_t n; float l, r, nearp; };
CallSiteStat g_site_stats[48]{};
std::mutex g_site_mutex;
std::uint64_t g_site_frame0 = 0;

void RecordCallSite(const decima::ViewFrustumInfo* src, bool is_main) {
    void* st[2]{};
    const USHORT got = RtlCaptureStackBackTrace(2, 2, st, nullptr);
    const auto rva = [](void* a) -> std::uintptr_t {
        const auto v = reinterpret_cast<std::uintptr_t>(a);
        return (v >= g_module_base && v < g_module_end) ? v - g_module_base : 0;
    };
    const std::uintptr_t r1 = got > 0 ? rva(st[0]) : 0, r2 = got > 1 ? rva(st[1]) : 0;
    if (r1 == 0x25FD615) {  // the scene camera (live probe 2026-12-15): log its whole call path once per caller
        static std::uintptr_t logged[4]{};
        bool seen = false;
        for (auto v : logged) seen = seen || v == r2;
        if (!seen) {
            for (auto& v : logged) { if (!v) { v = r2; break; } }
            void* deep[14]{};
            const USHORT dn = RtlCaptureStackBackTrace(2, 14, deep, nullptr);
            char line[640]; int at = 0;
            for (USHORT i = 0; i < dn && at < 600; ++i) {
                const auto v = reinterpret_cast<std::uintptr_t>(deep[i]);
                at += std::snprintf(line + at, sizeof(line) - at, " %s0x%llX", (v >= g_module_base && v < g_module_end) ? "+" : "abs:",
                                    static_cast<unsigned long long>((v >= g_module_base && v < g_module_end) ? v - g_module_base : v));
            }
            Log("view-probe stack (scene camera, thread %lu):%s", GetCurrentThreadId(), line);
        }
    }
    const std::uint64_t frame = GlobalRig().FrameIndex();
    std::lock_guard<std::mutex> lock(g_site_mutex);
    if (g_site_frame0 == 0) g_site_frame0 = frame;
    for (auto& s : g_site_stats) {
        if (s.n == 0 || (s.ret1 == r1 && s.ret2 == r2 && s.main == is_main)) {
            if (s.n == 0) { s.ret1 = r1; s.ret2 = r2; s.main = is_main; s.l = src->left; s.r = src->right; s.nearp = src->near_plane; }
            ++s.n;
            break;
        }
    }
    const std::uint64_t frames = frame - g_site_frame0;
    if (frames >= 1200) {  // about every 20 s in gameplay
        Log("view-probe: %llu frames", static_cast<unsigned long long>(frames));
        for (auto& s : g_site_stats) {
            if (s.n == 0) break;
            Log("view-probe   ret=+0x%llX <- +0x%llX main=%d calls/frame=%.2f L=%.4f R=%.4f near=%.3f",
                static_cast<unsigned long long>(s.ret1), static_cast<unsigned long long>(s.ret2), s.main ? 1 : 0,
                static_cast<double>(s.n) / static_cast<double>(frames), s.l, s.r, s.nearp);
            s = CallSiteStat{};
        }
        g_site_frame0 = frame;
    }
}

bool CameraStateSetFromFrustumHook(decima::CameraState* dst, const decima::ViewFrustumInfo* src) {
    if (dst == nullptr || src == nullptr) {
        return g_orig_camera_state_set_from_frustum(dst, src);
    }

    const std::uint64_t call_n = g_frustum_calls.fetch_add(1, std::memory_order_relaxed) + 1;
    if (call_n <= 8) {
        Log("frustum-probe[%llu]: mode=%u near=%.4f far=%.1f L=%.4f R=%.4f T=%.4f B=%.4f",
            static_cast<unsigned long long>(call_n),
            static_cast<unsigned>(src->projection_mode),
            src->near_plane,
            src->far_plane,
            src->left,
            src->right,
            src->top,
            src->bottom);
    }

    const bool is_main_perspective =
        static_cast<std::int32_t>(src->projection_mode) == 0 &&
        src->near_plane > 0.0f &&
        src->near_plane < 5.0f &&
        src->far_plane > 50.0f &&
        (src->right - src->left) > 0.01f;

    RecordCallSite(src, is_main_perspective);

    auto& rig = GlobalRig();
    if (g_sbs_cam) return g_orig_camera_state_set_from_frustum(dst, src);  // two real views: no per-frame eye shift
    if (is_main_perspective && rig.Mode() != stereo::DebugViewMode::FlatCenter) {
        const stereo::Eye eye = ActiveRenderEye();
        const float sign = rig.EyeSign(eye);
        const stereo::StereoParams& params = rig.Params();

        decima::ViewFrustumInfo shifted = *src;
        const double half_ipd = 0.5 * static_cast<double>(params.ipd_metres()) * static_cast<double>(sign);
        const auto& right_vec = shifted.world_transform.orientation.col0;
        shifted.world_transform.position.x += static_cast<double>(right_vec.x) * half_ipd;
        shifted.world_transform.position.y += static_cast<double>(right_vec.y) * half_ipd;
        shifted.world_transform.position.z += static_cast<double>(right_vec.z) * half_ipd;

        const float frustum_shift =
            -static_cast<float>(half_ipd) * (shifted.near_plane / params.convergence_m);
        shifted.left += frustum_shift;
        shifted.right += frustum_shift;

        const std::uint64_t shift_n = g_frustum_shifts.fetch_add(1, std::memory_order_relaxed) + 1;
        if (shift_n == 1 || (shift_n % 12000ULL) == 0ULL) {
            Log("camera-shift: shift_n=%llu mode=%s eye=%s dpos=(%.4f, %.4f, %.4f) fshift=%.5f near=%.3f far=%.1f",
                static_cast<unsigned long long>(shift_n),
                stereo::DebugViewModeName(rig.Mode()),
                eye == stereo::Eye::Left ? "L" : "R",
                shifted.world_transform.position.x - src->world_transform.position.x,
                shifted.world_transform.position.y - src->world_transform.position.y,
                shifted.world_transform.position.z - src->world_transform.position.z,
                frustum_shift,
                shifted.near_plane,
                shifted.far_plane);
        }
        return g_orig_camera_state_set_from_frustum(dst, &shifted);
    }

    return g_orig_camera_state_set_from_frustum(dst, src);
}

// Crash logger (probe builds): the first few access violations / illegal instructions in DS2.exe or our module, with
// the faulting RVA, the address touched, and a short stack, logged before the game's own crash handler runs.
// #446 two-view test, upstream (file ds2_two_views_src.flag beside DS2.exe). RenderSystem's source-set consumer
// 0x25d3150(rs, set) (called from RepresentationManagerGame at 0x6add74) takes a 0x18-byte view set
// {int32 count, int32 size, 0xA60-byte records back to back, int32 flagsOR at +0x10}. With count 1 we pass our own set
// of two records: the game's record 0 and a copy whose view index (+0x89c) is 1, flags ORed. 0x25d3540 then stages
// both, publishes RenderSystem+0x8f0 = 2 and builds SetViews' pair list itself (ChatGPT trace, ds2-view-pools.md).
// #446 per-eye camera (flag ds2_sbs_cam.flag): rebuild a view record's camera from a shifted ViewFrustumInfo with the game's own
// builders: CameraState::SetFromViewFrustumInfo 0x2731730 (the original, not our hook), then 0x263e310(record, camera, rect),
// which fills +0x20..+0x1ff, +0x2f0, +0x430 (the CamSnap the GPU reads), +0x570, +0x7f0. +0x4c0 (previous CamSnap) gets the
// current one for zero-motion bring-up. Parallel cameras, off-axis by shifting left/right; horizontal frustum halved because
// each eye gets half the width.
float g_sbs_eye_sign = 1.0f;  // flips which side gets +IPD/2 (verify live)
using RecFromCamFn = void (*)(void*, const void*, const void*);
bool RebuildEyeCamera(std::uint8_t* rec, float sign, double half_ipd_m, double conv_m) {
    __try {
        decima::ViewFrustumInfo vf;
        std::memcpy(&vf, rec + 0x20, sizeof(vf));
        const auto& r = vf.world_transform.orientation.col0;
        const double d = sign * half_ipd_m;
        vf.world_transform.position.x += static_cast<double>(r.x) * d;
        vf.world_transform.position.y += static_cast<double>(r.y) * d;
        vf.world_transform.position.z += static_cast<double>(r.z) * d;
        const float c = 0.5f * (vf.left + vf.right), hw = 0.25f * (vf.right - vf.left);
        const float shift = -static_cast<float>(d) * (vf.near_plane / static_cast<float>(conv_m));
        vf.left = c - hw + shift;
        vf.right = c + hw + shift;
        alignas(16) std::uint8_t cam[0x200]{};
        g_orig_camera_state_set_from_frustum(reinterpret_cast<decima::CameraState*>(cam), &vf);
        reinterpret_cast<RecFromCamFn>(g_module_base + 0x263E310)(rec, cam, rec + 0x200);
        std::memcpy(rec + 0x4c0, rec + 0x430, 0x90);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}


// #446 full-quality view 1 (flag ds2_sbs_full.flag): Decima treats every view below [0x6266858] (the last view) as a
// low-quality planar-mirror view. Byte-checked patches from the main-view-readers report (Neon, 2026-12-15, tiers 1-3)
// make those gates take the main-view path for all views. Probe only.
struct BytePatch { const char* name; std::uintptr_t rva; std::uint8_t old_bytes[6]; std::uint8_t new_bytes[6]; std::size_t len; };
void ApplyFullQualityPatches() {
    static const BytePatch kPatches[] = {
        {"WaterSurfaceDepth", 0x26013C6, {0x0F, 0x85, 0xED, 0x00, 0x00, 0x00}, {0x90, 0x90, 0x90, 0x90, 0x90, 0x90}, 6},
        {"VolumeLightAmount", 0x2601A00, {0x0F, 0x85, 0x19, 0x03, 0x00, 0x00}, {0x90, 0x90, 0x90, 0x90, 0x90, 0x90}, 6},
        {"LightCompose mirror skip", 0x2603429, {0x74, 0x19}, {0xEB, 0x19}, 2},
        {"LightCompose DDGI pass0", 0x2603569, {0x0F, 0x85, 0xB8, 0x00, 0x00, 0x00}, {0x90, 0x90, 0x90, 0x90, 0x90, 0x90}, 6},
        {"FullResCustomForward", 0x26043F6, {0x0F, 0x85, 0xC3, 0x01, 0x00, 0x00}, {0x90, 0x90, 0x90, 0x90, 0x90, 0x90}, 6},
        {"ForwardBgFg outline bg", 0x2604F95, {0x75, 0x76}, {0x90, 0x90}, 2},
        {"ForwardBgFg outline fg", 0x2604FD4, {0x75, 0x37}, {0x90, 0x90}, 2},
        {"GBufferFinalize mirror flag", 0x2601F2B, {0x74, 0x1A}, {0xEB, 0x1A}, 2},
        {"GBufferFinalize full", 0x2601FA1, {0x0F, 0x85, 0xF9, 0x01, 0x00, 0x00}, {0x90, 0x90, 0x90, 0x90, 0x90, 0x90}, 6},
        {"SSAO job", 0x2602486, {0x0F, 0x84, 0x88, 0x00, 0x00, 0x00}, {0xE9, 0x89, 0x00, 0x00, 0x00, 0x90}, 6},
        {"SSAO main path", 0x25F668D, {0x0F, 0x95, 0xC3}, {0x30, 0xDB, 0x90}, 3},
        {"Colorize volumetric fog", 0x258D440, {0x74, 0x03}, {0xEB, 0x03}, 2},
        {"Colorize real SRV", 0x258D68A, {0x74, 0x32}, {0xEB, 0x32}, 2},
        {"Compose main flag", 0x255BC26, {0x0F, 0x94, 0xC3}, {0xB3, 0x01, 0x90}, 3},
        {"Compose pipeline", 0x255D34B, {0x75, 0x1B}, {0x90, 0x90}, 2},
        {"Compose 0x255db50", 0x255D53D, {0x75, 0x0B}, {0x90, 0x90}, 2},
        {"Compose real texture", 0x255D5E3, {0x75, 0x14}, {0x90, 0x90}, 2},
        {"DDGI sampling", 0x2598A94, {0x75, 0x25}, {0x90, 0x90}, 2},
        {"Forward draw main path", 0x2545614, {0x75, 0x39}, {0x90, 0x90}, 2},
        {"Forward real SRV", 0x2543E3E, {0x74, 0x36}, {0xEB, 0x36}, 2},
        {"Forward mode", 0x2542FFA, {0x41, 0x0F, 0x44, 0xC7}, {0x44, 0x89, 0xF8, 0x90}, 4},
        {"Forward material bind", 0x25442C8, {0x0F, 0x85, 0xC0, 0x00, 0x00, 0x00}, {0x90, 0x90, 0x90, 0x90, 0x90, 0x90}, 6},
        {"Outline draw mode", 0x221457B, {0x0F, 0x44, 0xC1}, {0x31, 0xC0, 0x90}, 3},
        {"Outline prepare", 0x25FF4B6, {0x0F, 0x85, 0xB9, 0x02, 0x00, 0x00}, {0x90, 0x90, 0x90, 0x90, 0x90, 0x90}, 6},
        {"LightPrepare pingpong", 0x2608A83, {0x75, 0x2A}, {0x90, 0x90}, 2},
        {"Light worker mirror skip", 0x2606701, {0x74, 0x19}, {0xEB, 0x19}, 2},
        {"Light helper mirror skip", 0x24D7359, {0x74, 0x19}, {0xEB, 0x19}, 2},
        {"Light param main", 0x260CE45, {0x0F, 0x94, 0xC0}, {0xB0, 0x01, 0x90}, 3},
        {"Volumetric 0x260d490", 0x260D513, {0x0F, 0x85, 0xBD, 0x03, 0x00, 0x00}, {0x90, 0x90, 0x90, 0x90, 0x90, 0x90}, 6},
        {"Volumetric 0x260d900", 0x260D98C, {0x0F, 0x85, 0x03, 0x05, 0x00, 0x00}, {0x90, 0x90, 0x90, 0x90, 0x90, 0x90}, 6},
        {"Early return 0x260e480", 0x260E4A9, {0x74, 0x07}, {0xEB, 0x07}, 2},
        {"Secondary light 0x260e5c0", 0x260F100, {0x0F, 0x85, 0x3D, 0x03, 0x00, 0x00}, {0x90, 0x90, 0x90, 0x90, 0x90, 0x90}, 6},
        {"Sub-pass 0x2610330", 0x2610F89, {0x75, 0x69}, {0x90, 0x90}, 2},
        {"0x260a1d0 call", 0x2611B6C, {0x75, 0x15}, {0x90, 0x90}, 2},
        {"Volumetric sun", 0x2613A6F, {0x0F, 0x85, 0x05, 0x10, 0x00, 0x00}, {0x90, 0x90, 0x90, 0x90, 0x90, 0x90}, 6},
        {"Sun main branch", 0x2613AB5, {0x75, 0xBE}, {0x90, 0x90}, 2},
        {"Sun flag", 0x26140AD, {0x0F, 0x94, 0x44, 0x24, 0x50}, {0xC6, 0x44, 0x24, 0x50, 0x01}, 5},
        {"Secondary sun 0x2614bb0", 0x26153B8, {0x75, 0x2E}, {0x90, 0x90}, 2},
    };
    int ok = 0, bad = 0;
    for (const auto& p : kPatches) {
        auto* at = reinterpret_cast<std::uint8_t*>(g_module_base + p.rva);
        DWORD prot = 0;
        if (std::memcmp(at, p.old_bytes, p.len) == 0 && VirtualProtect(at, p.len, PAGE_EXECUTE_READWRITE, &prot)) {
            std::memcpy(at, p.new_bytes, p.len);
            VirtualProtect(at, p.len, prot, &prot);
            FlushInstructionCache(GetCurrentProcess(), at, p.len);
            ++ok;
        } else {
            Log("sbs full: NOT patched %s at +0x%llX (bytes differ)", p.name, static_cast<unsigned long long>(p.rva));
            ++bad;
        }
    }
    Log("sbs full: %d patches applied, %d skipped", ok, bad);
}

std::atomic<bool> g_two_view_armed{false};

// #446 HUD per eye (flag ds2_hud_sbs.flag; Neon HUD sub-rect report 2026-12-15). Detour of the UI composite call at
// 0x25d6dff (call 0x25d64f0: rs, ctx, sceneTex, uiTex, mode, scaledRect*, aaMode, flag): draw the UI texture squeezed into
// each half of the spare UI render target group, then composite with that texture instead. Probe only, fixed RVAs.
using U64 = std::uint64_t;
using UiCompositeFn = void (*)(U64, U64, U64, U64, U64, U64, U64, U64);
std::atomic<std::uint64_t> g_hud_calls{0};
void HudComposite(U64 rs_, U64 ctx_, U64 scene, U64 ui, U64 mode, U64 scaled, U64 aa, U64 flag) {
    auto* const rs = reinterpret_cast<std::uint8_t*>(rs_);
    auto* const ctx = reinterpret_cast<std::uint8_t*>(ctx_);
    const auto orig = reinterpret_cast<UiCompositeFn>(g_module_base + 0x25D64F0);
    const auto bind_rtg = reinterpret_cast<std::uint8_t (*)(void*, void*)>(g_module_base + 0x20CDF00);
    const auto clear_rtg = reinterpret_cast<void (*)(void*, const float* const*, std::uint8_t, float, std::uint8_t, std::uint8_t)>(g_module_base + 0x20CE400);
    const auto quad_state = reinterpret_cast<void (*)(void*)>(g_module_base + 0x25E03E0);
    const auto bind_tex = reinterpret_cast<void (*)(void*, U64, void*, U64, std::uint32_t, std::uint32_t, std::uint32_t, std::uint8_t, float, std::uint16_t)>(g_module_base + 0x20EB6D0);
    const auto draw_quad = reinterpret_cast<void (*)(void*, std::int32_t, std::int32_t, std::int32_t, std::int32_t, const float*, const float*)>(g_module_base + 0x25E0590);
    const auto set_blend = reinterpret_cast<void (*)(void*, const void*)>(g_module_base + 0x20CBDF0);
    const bool active_a = rs[0x2b4] != 0;
    auto* const spare_rtg = rs + (active_a ? 0x310 : 0x2b8);
    void** const bank = *reinterpret_cast<void***>(rs + 0xd0);
    void* const spare_rt = bank ? bank[active_a ? 1 : 0] : nullptr;
    void* const spare_tex = spare_rt ? *reinterpret_cast<void**>(static_cast<std::uint8_t*>(spare_rt) + 0x10) : nullptr;
    const std::int32_t W = *reinterpret_cast<std::int32_t*>(spare_rtg + 0), H = *reinterpret_cast<std::int32_t*>(spare_rtg + 4);
    const std::uint64_t n = g_hud_calls.fetch_add(1) + 1;
    if (n <= 2 || (n % 3000) == 0) Log("hud sbs: call %llu W=%d H=%d ui=%p spare=%p mode=%llu", static_cast<unsigned long long>(n), W, H, reinterpret_cast<void*>(ui), spare_tex, static_cast<unsigned long long>(mode));
    if (!ui || !spare_tex || W <= 1 || H <= 0 || !g_two_view_armed.load()) { orig(rs_, ctx_, scene, ui, mode, scaled, aa, flag); return; }
    std::uint8_t saved_blend[0x40], saved_ds[0x40];
    const std::uint32_t saved_ref = *reinterpret_cast<std::uint32_t*>(ctx + 0x1170);
    std::memcpy(saved_blend, ctx + 0x10c0, 0x40);
    std::memcpy(saved_ds, ctx + 0x1100, 0x40);
    bind_rtg(ctx, spare_rtg);
    static const float kZero[4] = {0, 0, 0, 0};
    const float* cols[8] = {kZero, nullptr, nullptr, nullptr, nullptr, nullptr, nullptr, nullptr};
    clear_rtg(ctx, cols, 0, 1.0f, 0, 0);
    quad_state(ctx);
    // The game's own UI copy (0x25DFE80): BlitTextureShader [RS+0x778], Texture +0x780, Sampler +0x788, GammaControl +0x790.
    void* const shader = *reinterpret_cast<void**>(rs + 0x778);
    bind_tex(shader, *reinterpret_cast<U64*>(rs + 0x780), reinterpret_cast<void*>(ui), *reinterpret_cast<U64*>(rs + 0x788), 3, 1, 1, 1, 0.0f,
             *reinterpret_cast<std::uint16_t*>(g_module_base + 0x41BDE54));
    {
        float g_a = 1.0f, g_b = 1.0f; std::uint8_t g_flag = 0;
        void* const gm = *reinterpret_cast<void**>(g_module_base + 0xA1BB5A0);
        if (gm) {
            using GammaFn = void (*)(void*, std::uint8_t*, float*, float*);
            reinterpret_cast<GammaFn>((*reinterpret_cast<void***>(gm))[0x48 / 8])(gm, &g_flag, &g_b, &g_a);
        }
        const U64 handle = *reinterpret_cast<U64*>(rs + 0x790);
        alignas(16) float gamma[4] = {g_a, 1.0f, 1.0f, g_b};
        void* slot[2] = {static_cast<std::uint8_t*>(shader) + (((handle >> 8) & 3) + 1) * 8, *reinterpret_cast<std::uint8_t**>(shader) + 0x70};
        reinterpret_cast<void (*)(void*, U64, std::uint32_t, const float*)>(g_module_base + 0x2119630)(slot, handle, 4, gamma);
    }
    if (*reinterpret_cast<void**>(ctx + 0xd48) != shader) {
        *reinterpret_cast<void**>(ctx + 0xd48) = shader;
        ctx[0xd50] = shader ? *reinterpret_cast<std::uint8_t*>(*reinterpret_cast<std::uintptr_t*>(shader) + 0x30) : 0;
    }
    static const float kWhite[4] = {1, 1, 1, 1};
    static const float kUv[4] = {0, 0, 1, 1};
    const std::int32_t half = W / 2;
    auto scissor = [&](std::int32_t a, std::int32_t b, std::int32_t c, std::int32_t d) {
        auto* sc = reinterpret_cast<std::int32_t*>(ctx + 0x1150);
        if (sc[0] != a || sc[1] != b || sc[2] != c || sc[3] != d) { *reinterpret_cast<std::uint32_t*>(ctx + 0x1180) |= 1u; sc[0] = a; sc[1] = b; sc[2] = c; sc[3] = d; }
    };
    scissor(0, 0, half, H); draw_quad(ctx, 0, 0, half, H, kWhite, kUv);
    scissor(half, 0, W, H); draw_quad(ctx, half, 0, W - half, H, kWhite, kUv);
    *reinterpret_cast<void**>(ctx + 0xd48) = nullptr; ctx[0xd50] = 0;
    set_blend(ctx, saved_blend);
    std::memcpy(ctx + 0x1100, saved_ds, 0x40);
    if (*reinterpret_cast<std::uint32_t*>(ctx + 0x1170) != saved_ref) { *reinterpret_cast<std::uint32_t*>(ctx + 0x1170) = saved_ref; *reinterpret_cast<std::uint32_t*>(ctx + 0x1180) |= 4u; }
    bind_rtg(ctx, nullptr);
    orig(rs_, ctx_, scene, reinterpret_cast<U64>(spare_tex), mode, scaled, aa, flag);
}

bool InstallHudCallDetour() {
    auto* const site = reinterpret_cast<std::uint8_t*>(g_module_base + 0x25D6DFF);
    static constexpr std::uint8_t kOld[5] = {0xE8, 0xEC, 0xF6, 0xFF, 0xFF};
    if (std::memcmp(site, kOld, 5) != 0) return false;
    // A stub within +-2 GB of the call site: mov rax, imm64; jmp rax.
    std::uint8_t* stub = nullptr;
    for (std::uintptr_t a = (g_module_base - 0x10000000) & ~static_cast<std::uintptr_t>(0xFFFF); a > g_module_base - 0x70000000 && !stub; a -= 0x100000) {
        stub = static_cast<std::uint8_t*>(VirtualAlloc(reinterpret_cast<void*>(a), 0x1000, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE));
    }
    if (!stub) return false;
    stub[0] = 0x48; stub[1] = 0xB8;
    const std::uint64_t target = reinterpret_cast<std::uint64_t>(&HudComposite);
    std::memcpy(stub + 2, &target, 8);
    stub[10] = 0xFF; stub[11] = 0xE0;
    FlushInstructionCache(GetCurrentProcess(), stub, 12);
    const std::int64_t rel = reinterpret_cast<std::int64_t>(stub) - reinterpret_cast<std::int64_t>(site + 5);
    if (rel > INT32_MAX || rel < INT32_MIN) return false;
    DWORD prot = 0;
    if (!VirtualProtect(site, 5, PAGE_EXECUTE_READWRITE, &prot)) return false;
    const std::int32_t r32 = static_cast<std::int32_t>(rel);
    std::memcpy(site + 1, &r32, 4);
    VirtualProtect(site, 5, prot, &prot);
    FlushInstructionCache(GetCurrentProcess(), site, 5);
    return true;
}


std::atomic<std::uint64_t> g_set_views_calls{0};
using SourceSetFn = std::uint64_t (*)(void*, void*, void*, void*, void*, void*, void*, void*);
SourceSetFn g_orig_source_set = nullptr;
std::uint64_t HookSourceSet(void* rs, void* set, void* a3, void* a4, void* a5, void* a6, void* a7, void* a8) {
    static const bool on = GetFileAttributesA("ds2_two_views_src.flag") != INVALID_FILE_ATTRIBUTES;
    struct ViewSet { std::int32_t count; std::int32_t size; std::uint8_t* records; std::int32_t flags; std::int32_t pad; };
    if (on && set != nullptr && g_set_views_calls.load(std::memory_order_relaxed) >= 300) {
        auto* game = static_cast<ViewSet*>(set);
        alignas(16) static std::uint8_t recs[2][0xA60]{};
        static ViewSet two{};
        bool ok = false;
        __try {
            if (game->count == 1 && game->records != nullptr) {
                std::memcpy(recs[0], game->records, 0xA60);
                std::memcpy(recs[1], game->records, 0xA60);
                *reinterpret_cast<std::int32_t*>(recs[1] + 0x89c) = 1;
                static const bool sbs = GetFileAttributesA("ds2_sbs.flag") != INVALID_FILE_ATTRIBUTES;
                if (sbs) {
                    // #446 side-by-side test (Neon view-1 report): both views share the targets and differ only by their
                    // rects. +0x200 current rect, +0x210 previous rect {x0,y0,x1,y1}; +0x18 size override {0,0} = derive.
                    auto* r0 = reinterpret_cast<std::int32_t*>(recs[0] + 0x200);
                    const std::int32_t x0 = r0[0], y0 = r0[1], x1 = r0[2], y1 = r0[3];
                    const std::int32_t half = ((x1 - x0) / 2) & ~7;
                    if (half > 64 && y1 > y0) {
                        const std::int32_t left[4] = {x0, y0, x0 + half, y1};
                        const std::int32_t right[4] = {x0 + half, y0, x1, y1};
                        std::memcpy(recs[0] + 0x200, left, 16); std::memcpy(recs[0] + 0x210, left, 16);
                        std::memcpy(recs[1] + 0x200, right, 16); std::memcpy(recs[1] + 0x210, right, 16);
                        std::memset(recs[0] + 0x18, 0, 8); std::memset(recs[1] + 0x18, 0, 8);
                    }
                    static const bool cam = GetFileAttributesA("ds2_sbs_cam.flag") != INVALID_FILE_ATTRIBUTES;
                    g_sbs_cam = cam;
                    if (cam) {
                        const auto& prm = GlobalRig().Params();
                        const double hi = 0.5 * static_cast<double>(prm.ipd_metres());
                        const bool ok0 = RebuildEyeCamera(recs[0], -g_sbs_eye_sign, hi, prm.convergence_m);
                        const bool ok1 = RebuildEyeCamera(recs[1], g_sbs_eye_sign, hi, prm.convergence_m);
                        static std::uint64_t said_cam = 0;
                        if ((said_cam++ % 3000) == 0) Log("sbs cam: rebuilt eye cameras ok0=%d ok1=%d half_ipd=%.4f conv=%.2f", ok0, ok1, hi, prm.convergence_m);
                    }
                    // Post-processing gate: view-mode array [0x6f38b30] defaults to {0, 3}; view 1 needs <= 1.
                    if (auto* modes = *reinterpret_cast<std::uint8_t**>(g_module_base + 0x6F38B30)) modes[1] = 1;
                    static std::uint64_t said = 0;
                    if ((said++ % 3000) == 0) {
                        Log("sbs test: rect0={%d,%d,%d,%d} -> L={%d,%d,%d,%d} R={%d,%d,%d,%d}", x0, y0, x1, y1, x0, y0, x0 + half, y1,
                            x0 + half, y0, x1, y1);
                    }
                }
                two.count = 2; two.size = 2; two.records = &recs[0][0];
                two.flags = *reinterpret_cast<std::int32_t*>(recs[0] + 0x898) | *reinterpret_cast<std::int32_t*>(recs[1] + 0x898);
                ok = true;
            }
        } __except (EXCEPTION_EXECUTE_HANDLER) { ok = false; }
        static std::uint64_t n = 0;
        if (ok) {
            g_two_view_armed.store(true, std::memory_order_relaxed);
            if ((n++ % 3000) == 0) {
                Log("two-view src test: set count 2 (game idx0=%d flags=0x%x) call %llu", *reinterpret_cast<std::int32_t*>(recs[0] + 0x89c),
                    two.flags, static_cast<unsigned long long>(n));
            }
            return g_orig_source_set(rs, &two, a3, a4, a5, a6, a7, a8);
        }
    }
    return g_orig_source_set(rs, set, a3, a4, a5, a6, a7, a8);
}

// #446 job-graph probe (probe builds). Every job JobSystem::ExecuteJob (0xcf830, rdx = JobHeaderCPU) runs for the
// scene renderer's frame graph is counted by type: the job function's RVA, or for the virtual trampoline 0xcc160 the
// vtable RVA of its argument ([job+0x10]). Graph jobs carry type byte [job+0x4b] == 1 and the frame's
// JobCompletionEvent at [job+0x18] (bound in JobGraph::CompileAndBind 0xcc770). An epoch starts at each
// CreateRenderSceneJobGraph call; the hang dump prints the last finished epoch beside the stuck one.
std::uintptr_t ReadPtrSafe(std::uintptr_t a);
std::int32_t ReadI32Safe(std::uintptr_t a);
struct JobTypeCount { std::uintptr_t key; std::uint32_t n; };
JobTypeCount g_jobs_cur[160]{}, g_jobs_prev[160]{};
std::mutex g_jobs_mutex;
std::atomic<std::uintptr_t> g_frame_event{0};   // &JobCompletionEvent seen at the 0x25abf8d wait
std::atomic<int> g_wait_site{0};                // 1: in the graph wait (0x25abf8d), 2: in the GPU-event wait (0x25abfad)
std::atomic<std::uintptr_t> g_wait_event{0};
std::atomic<std::uint64_t> g_job_epoch{0};
std::atomic<int> g_last_view_count{0};

void JobEpochStart() {
    std::lock_guard<std::mutex> lock(g_jobs_mutex);
    std::memcpy(g_jobs_prev, g_jobs_cur, sizeof(g_jobs_cur));
    std::memset(g_jobs_cur, 0, sizeof(g_jobs_cur));
    g_job_epoch.fetch_add(1, std::memory_order_relaxed);
}

using ExecJobFn = std::uint64_t (*)(void*, void*, void*, void*);
ExecJobFn g_orig_exec_job = nullptr;
std::uint64_t HookExecuteJob(void* js, void* job, void* a3, void* a4) {
    const std::uintptr_t ev = g_frame_event.load(std::memory_order_relaxed);
    if (job != nullptr && ev != 0) {
        std::uintptr_t key = 0;
        __try {
            const auto* j = static_cast<const std::uint8_t*>(job);
            if (j[0x4b] == 1 && *reinterpret_cast<const std::uintptr_t*>(j + 0x18) == ev) {
                key = *reinterpret_cast<const std::uintptr_t*>(j + 0x08);
                if (key == g_module_base + 0xCC160) {
                    const auto arg = *reinterpret_cast<const std::uintptr_t*>(j + 0x10);
                    key = arg ? *reinterpret_cast<const std::uintptr_t*>(arg) | 1 : 1;  // low bit: a vtable key
                }
            }
        } __except (EXCEPTION_EXECUTE_HANDLER) { key = 0; }
        if (key == ((g_module_base + 0x342FA00) | 1)) {  // PrioritizeLightsJob: its view block [job+0x68] = {count, ...}
            static std::atomic<int> said{0};
            const int k = said.fetch_add(1);
            if (k < 3 || (k % 2000) == 0) {
                const auto arg = ReadPtrSafe(reinterpret_cast<std::uintptr_t>(job) + 0x10);
                Log("lights-probe: PrioritizeLightsJob views=%d main-index=%d setviews count=%d", ReadI32Safe(arg + 0x68),
                    ReadI32Safe(g_module_base + 0x6266858), g_last_view_count.load());
            }
        }
        if (key != 0) {
            std::lock_guard<std::mutex> lock(g_jobs_mutex);
            for (auto& e : g_jobs_cur) { if (e.n == 0 || e.key == key) { e.key = key; ++e.n; break; } }
        }
    }
    return g_orig_exec_job(js, job, a3, a4);
}

using WaitEventFn = std::uint64_t (*)(void*, void*, void*, void*);
WaitEventFn g_orig_wait_event = nullptr;
std::uint64_t HookWaitForEvent(void* js, void* event, void* mode, void* a4) {
    const auto ret = reinterpret_cast<std::uintptr_t>(_ReturnAddress());
    const int site = ret == g_module_base + 0x25ABF92 ? 1 : ret == g_module_base + 0x25ABFB2 ? 2 : ret == g_module_base + 0x25D558A ? 3 : 0;
    if (site == 0) return g_orig_wait_event(js, event, mode, a4);
    if (site == 3) g_frame_event.store(reinterpret_cast<std::uintptr_t>(event), std::memory_order_relaxed);
    g_wait_event.store(reinterpret_cast<std::uintptr_t>(event), std::memory_order_relaxed);
    g_wait_site.store(site, std::memory_order_relaxed);
    const std::uint64_t r = g_orig_wait_event(js, event, mode, a4);
    g_wait_site.store(0, std::memory_order_relaxed);
    return r;
}

const char* JobKeyName(std::uintptr_t key, char* buf, std::size_t n) {
    const std::uintptr_t a = key & ~static_cast<std::uintptr_t>(1);
    const bool in = a >= g_module_base && a < g_module_end;
    std::snprintf(buf, n, "%s%s0x%llX", (key & 1) ? "vt" : "fn", in ? "+" : "abs:", static_cast<unsigned long long>(in ? a - g_module_base : a));
    return buf;
}

std::uintptr_t ReadPtrSafe(std::uintptr_t a) {
    if (a == 0) return 0;
    __try { return *reinterpret_cast<const std::uintptr_t*>(a); } __except (EXCEPTION_EXECUTE_HANDLER) { return 0; }
}

std::int32_t ReadI32Safe(std::uintptr_t a) {
    if (a == 0) return -1;
    __try { return *reinterpret_cast<const std::int32_t*>(a); } __except (EXCEPTION_EXECUTE_HANDLER) { return -1; }
}

void DumpJobGraphState() {
    const int site = g_wait_site.load();
    const std::uintptr_t ev = g_wait_event.load();
    const std::int32_t remaining = ReadI32Safe(ev);
    Log("HANG jobs: wait site=%d (%s) event=0x%llX remaining=%d epoch=%llu setviews count=%d", site,
        site == 1 ? "graph wait 0x25abf8d" : site == 2 ? "GPU wait 0x25abfad" : site == 3 ? "previous-frame wait 0x25d5585" : "not in a render wait",
        static_cast<unsigned long long>(ev), remaining, static_cast<unsigned long long>(g_job_epoch.load()), g_last_view_count.load());
    std::lock_guard<std::mutex> lock(g_jobs_mutex);
    char nb[48];
    std::uint32_t tp = 0, tc = 0;
    for (const auto& p : g_jobs_prev) {
        if (p.n == 0) break;
        std::uint32_t c = 0;
        for (const auto& e : g_jobs_cur) { if (e.n == 0) break; if (e.key == p.key) { c = e.n; break; } }
        tp += p.n;
        Log("HANG jobs   %-22s last=%3u stuck=%3u%s", JobKeyName(p.key, nb, sizeof(nb)), p.n, c, c < p.n ? "  <-- fewer" : c > p.n ? "  more" : "");
    }
    for (const auto& e : g_jobs_cur) {
        if (e.n == 0) break;
        tc += e.n;
        bool seen = false;
        for (const auto& p : g_jobs_prev) { if (p.n == 0) break; if (p.key == e.key) { seen = true; break; } }
        if (!seen) Log("HANG jobs   %-22s last=  0 stuck=%3u  new", JobKeyName(e.key, nb, sizeof(nb)), e.n);
    }
    Log("HANG jobs: totals last=%u stuck=%u", tp, tc);
}

bool UnwindLeafSafe(CONTEXT* c) {
    __try { c->Rip = *reinterpret_cast<const DWORD64*>(c->Rsp); c->Rsp += 8; return true; }
    __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

bool VirtualUnwindSafe(DWORD64 img, PRUNTIME_FUNCTION fe, CONTEXT* c, PVOID* hd, DWORD64* est) {
    __try { RtlVirtualUnwind(UNW_FLAG_NHANDLER, img, c->Rip, fe, c, hd, est, nullptr); return true; }
    __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

// Hang watchdog (probe builds): if no frame is presented for 3 s, log every game thread's RIP and the DS2.exe return
// addresses on its stack, once. Threads are suspended only while their context is read.
DWORD WINAPI HangWatchdog(void*) {
    std::uint64_t last = GlobalRig().FrameIndex();
    int still = 0;
    for (;;) {
        Sleep(500);
        const std::uint64_t now = GlobalRig().FrameIndex();
        if (now != last || now == 0 || !g_two_view_armed.load(std::memory_order_relaxed)) { last = now; still = 0; continue; }
        if (++still < 6) continue;
        Log("HANG: no frame for 3 s at frame %llu; thread dump:", static_cast<unsigned long long>(now));
        DumpJobGraphState();
        const DWORD pid = GetCurrentProcessId(), self = GetCurrentThreadId();
        HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        THREADENTRY32 te{}; te.dwSize = sizeof(te);
        int shown = 0;
        static CONTEXT saved[96]; static DWORD saved_id[96]; int nsaved = 0;
        for (BOOL ok = Thread32First(snap, &te); ok && shown < 48; ok = Thread32Next(snap, &te)) {
            if (te.th32OwnerProcessID != pid || te.th32ThreadID == self) continue;
            HANDLE th = OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, FALSE, te.th32ThreadID);
            if (!th) continue;
            if (SuspendThread(th) != static_cast<DWORD>(-1)) {
                CONTEXT ctx{}; ctx.ContextFlags = CONTEXT_CONTROL | CONTEXT_INTEGER;
                if (GetThreadContext(th, &ctx)) {
                    if (nsaved < 96) { saved[nsaved] = ctx; saved_id[nsaved] = te.th32ThreadID; ++nsaved; }
                }
                ResumeThread(th);
            }
            CloseHandle(th);
        }
        // True call stacks, unwound after every thread is resumed (the unwinder may take locks a suspended thread holds).
        for (int t = 0; t < nsaved; ++t) {
            char uw[640]; int uat = 0; int ds2 = 0;
            CONTEXT c = saved[t];
            for (int f = 0; f < 28 && uat < 600; ++f) {
                DWORD64 img = 0;
                PRUNTIME_FUNCTION fe = RtlLookupFunctionEntry(c.Rip, &img, nullptr);
                const bool in = c.Rip >= g_module_base && c.Rip < g_module_end;
                ds2 += in ? 1 : 0;
                uat += std::snprintf(uw + uat, sizeof(uw) - uat, " %s0x%llX", in ? "+" : "abs:", static_cast<unsigned long long>(in ? c.Rip - g_module_base : c.Rip));
                if (!fe) { if (!UnwindLeafSafe(&c)) break; }
                else { PVOID hd = nullptr; DWORD64 est = 0; if (!VirtualUnwindSafe(img, fe, &c, &hd, &est)) break; }
                if (c.Rip == 0) break;
            }
            if (ds2 > 0) { Log("HANG   thread %lu unwound:%s", saved_id[t], uw); ++shown; }
        }
        CloseHandle(snap);
        Log("HANG: dump done (%d threads with DS2.exe frames)", shown);
        return 0;
    }
}

LONG CALLBACK CrashLogger(EXCEPTION_POINTERS* info) {
    static std::atomic<int> logged{0};
    const DWORD code = info->ExceptionRecord->ExceptionCode;
    if (code != EXCEPTION_ACCESS_VIOLATION && code != EXCEPTION_ILLEGAL_INSTRUCTION && code != EXCEPTION_STACK_OVERFLOW) {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    const auto rip = static_cast<std::uintptr_t>(info->ContextRecord->Rip);
    if (rip < g_module_base || rip >= g_module_end || logged.fetch_add(1) >= 3) return EXCEPTION_CONTINUE_SEARCH;
    const auto touched = info->ExceptionRecord->NumberParameters >= 2 ? info->ExceptionRecord->ExceptionInformation[1] : 0;
    char line[512]; int at = 0;
    const auto* sp = reinterpret_cast<const std::uintptr_t*>(info->ContextRecord->Rsp);
    for (int i = 0; i < 64 && at < 480; ++i) {
        std::uintptr_t v = 0;
        __try { v = sp[i]; } __except (EXCEPTION_EXECUTE_HANDLER) { break; }
        if (v >= g_module_base && v < g_module_end) at += std::snprintf(line + at, sizeof(line) - at, " +0x%llX", static_cast<unsigned long long>(v - g_module_base));
    }
    Log("CRASH code=0x%08lX at DS2.exe+0x%llX touching 0x%llX rcx=0x%llX rdx=0x%llX r8=0x%llX thread %lu; stack-scan:%s", code,
        static_cast<unsigned long long>(rip - g_module_base), static_cast<unsigned long long>(touched),
        static_cast<unsigned long long>(info->ContextRecord->Rcx), static_cast<unsigned long long>(info->ContextRecord->Rdx),
        static_cast<unsigned long long>(info->ContextRecord->R8), GetCurrentThreadId(), line);
    return EXCEPTION_CONTINUE_SEARCH;
}

bool InstallPrologueTrampoline(std::uintptr_t target_fn, const std::uint8_t* expected_prefix, std::size_t copy_len,
                               void* hook_fn, void** out_orig_fn);

// #446 view probe: SceneRendererDeferred::CreateRenderSceneJobGraph (vtable 0x342fcf0 slot 5, RVA 0x25a8e80 in
// DS2.exe 1.10.89.0; found by RTTI: it builds every scene pass job). Log-only: who calls it, for which renderer,
// how often per frame. Eight integer arguments are passed through so stack arguments survive.
using GraphFn = std::uint64_t (*)(void*, void*, void*, void*, void*, void*, void*, void*);
GraphFn g_orig_graph = nullptr;
std::atomic<std::uint64_t> g_graph_calls{0};
std::uint64_t HookCreateRenderSceneJobGraph(void* self, void* a2, void* a3, void* a4, void* a5, void* a6, void* a7, void* a8) {
    static std::uint64_t frame0 = 0;
    static void* selves[8]{};
    const std::uint64_t n = g_graph_calls.fetch_add(1, std::memory_order_relaxed) + 1;
    JobEpochStart();
    if (g_job_epoch.load() == 600) {  // one sample of a normal frame's job mix, to check the filter
        std::lock_guard<std::mutex> lock(g_jobs_mutex);
        char nb[48]; std::uint32_t t = 0;
        for (const auto& p : g_jobs_prev) { if (p.n == 0) break; t += p.n; Log("jobs-probe   %-22s %3u", JobKeyName(p.key, nb, sizeof(nb)), p.n); }
        Log("jobs-probe: epoch 600 sample, %u graph jobs, setviews count %d", t, g_last_view_count.load());
    }
    bool known = false;
    for (auto& v : selves) { if (v == self) { known = true; break; } if (!v) { v = self; break; } }
    if (!known || n <= 4) {
        void* st[10]{};
        const USHORT dn = RtlCaptureStackBackTrace(1, 10, st, nullptr);
        char line[512]; int at = 0;
        for (USHORT i = 0; i < dn && at < 480; ++i) {
            const auto v = reinterpret_cast<std::uintptr_t>(st[i]);
            const bool in = v >= g_module_base && v < g_module_end;
            at += std::snprintf(line + at, sizeof(line) - at, " %s0x%llX", in ? "+" : "abs:", static_cast<unsigned long long>(in ? v - g_module_base : v));
        }
        Log("graph-probe: CreateRenderSceneJobGraph this=%p a2=%p a3=%p a4=%p vt=+0x%llX thread %lu stack:%s", self, a2, a3, a4,
            static_cast<unsigned long long>(*reinterpret_cast<std::uintptr_t*>(self) - g_module_base), GetCurrentThreadId(), line);
    }
    const std::uint64_t frame = GlobalRig().FrameIndex();
    if (frame0 == 0) frame0 = frame;
    if (frame - frame0 >= 1200) {
        Log("graph-probe: %.2f job graphs per frame over %llu frames", static_cast<double>(n) / static_cast<double>(frame - frame0),
            static_cast<unsigned long long>(frame - frame0));
        g_graph_calls.store(0, std::memory_order_relaxed);
        frame0 = frame;
    }
    return g_orig_graph(self, a2, a3, a4, a5, a6, a7, a8);
}

// #446 view probe: SceneRendererDeferred::SetViews (vtable 0x342fcf0 slot 3, RVA 0x25a7840): (this, views, count, ...).
// Log-only: the count, the caller and the first bytes of the views array, whenever they change.
GraphFn g_orig_set_views = nullptr;
std::uint64_t HookSetViews(void* self, void* views, void* count, void* a4, void* a5, void* a6, void* a7, void* a8) {
    static int last_count = -1;
    static void* last_views = nullptr;
    const int n = static_cast<int>(reinterpret_cast<std::uintptr_t>(count));
    g_last_view_count.store(n, std::memory_order_relaxed);
    const std::uint64_t calls = g_set_views_calls.fetch_add(1, std::memory_order_relaxed) + 1;
    if (n != last_count || views != last_views || calls <= 3 || (calls % 3000) == 0) {
        last_count = n; last_views = views;
        void* st[8]{};
        const USHORT dn = RtlCaptureStackBackTrace(1, 8, st, nullptr);
        char line[400]; int at = 0;
        for (USHORT i = 0; i < dn && at < 370; ++i) {
            const auto v = reinterpret_cast<std::uintptr_t>(st[i]);
            const bool in = v >= g_module_base && v < g_module_end;
            at += std::snprintf(line + at, sizeof(line) - at, " %s0x%llX", in ? "+" : "abs:", static_cast<unsigned long long>(in ? v - g_module_base : v));
        }
        char dump[3 * 96 + 1]{}; int dat = 0;
        if (views != nullptr) {
            __try {
                const auto* b = static_cast<const std::uint8_t*>(views);
                for (int i = 0; i < 96; ++i) dat += std::snprintf(dump + dat, sizeof(dump) - dat, "%02x%s", b[i], (i % 16 == 15) ? "|" : "");
            } __except (EXCEPTION_EXECUTE_HANDLER) { std::snprintf(dump, sizeof(dump), "unreadable"); }
        }
        Log("setviews-probe: call %llu this=%p count=%d views=%p a4=%p a5=%p thread %lu stack:%s", static_cast<unsigned long long>(calls),
            self, n, views, a4, a5, GetCurrentThreadId(), line);
        Log("setviews-probe:   views[0..96]=%s", dump);
        // The view object (entry 0): its vtable (for the RTTI class) and every field holding the screen size.
        static bool dumped_view = false;
        if (!dumped_view && views != nullptr && n >= 1) {
            __try {
                auto* const view = *static_cast<std::uint8_t* const*>(views);
                const auto vt = *reinterpret_cast<const std::uintptr_t*>(view);
                const bool vt_in = vt >= g_module_base && vt < g_module_end;
                Log("setviews-probe: view0=%p vtable=%s0x%llX", view, vt_in ? "+" : "abs:",
                    static_cast<unsigned long long>(vt_in ? vt - g_module_base : vt));
                int found = 0;
                for (int off = 0; off < 0x4000 && found < 40; off += 4) {
                    const std::int32_t iv = *reinterpret_cast<const std::int32_t*>(view + off);
                    const float fv = *reinterpret_cast<const float*>(view + off);
                    if (iv == 1920 || iv == 1200 || iv == 1080 || iv == 3840 || fv == 1920.0f || fv == 1200.0f || fv == 1080.0f || fv == 3840.0f) {
                        const std::int32_t* w = reinterpret_cast<const std::int32_t*>(view + off - (off >= 8 ? 8 : 0));
                        Log("setviews-probe:   view+0x%X = %s %d / %.1f  (from -8: %d %d %d %d %d)", off, fv == static_cast<float>(static_cast<int>(fv)) && fv > 100.0f ? "f" : "i", iv, fv,
                            w[0], w[1], w[2], w[3], w[4]);
                        ++found;
                    }
                }
                dumped_view = true;
            } __except (EXCEPTION_EXECUTE_HANDLER) { Log("setviews-probe: view dump faulted"); dumped_view = true; }
        }
    }
    // #446 two-view test (file ds2_two_views.flag beside DS2.exe). List entries are 16 bytes {RenderSystem*, view
    // record*} (built at 0x25d4060); each view needs its own 0xA60-byte record. View 1 gets a copy of the game's
    // record 0 (same camera and rect for this first test), count 2.
    static const bool two = GetFileAttributesA("ds2_two_views.flag") != INVALID_FILE_ATTRIBUTES;
    if (two && views != nullptr && n == 1) {
        struct Entry { void* rs; std::uint8_t* rec; };
        static Entry list2[2]{};
        alignas(16) static std::uint8_t rec1[0xA60]{};
        const Entry* game = static_cast<const Entry*>(views);
        bool ok = false;
        __try {
            std::memcpy(rec1, game[0].rec, sizeof(rec1));
            *reinterpret_cast<std::int32_t*>(rec1 + 0x89c) = 1;  // the record's own view index (ChatGPT trace): view 1
            list2[0] = game[0];
            list2[1] = Entry{game[0].rs, rec1};
            ok = true;
        } __except (EXCEPTION_EXECUTE_HANDLER) { ok = false; }
        static std::uint64_t said = 0;
        if (ok && (said++ % 3000) == 0) Log("two-view test: count 2 (rs=%p rec0=%p rec1=%p)", game[0].rs, static_cast<void*>(game[0].rec), static_cast<void*>(rec1));
        if (ok) return g_orig_set_views(self, list2, reinterpret_cast<void*>(static_cast<std::uintptr_t>(2)), a4, a5, a6, a7, a8);
    }
    // #446 shortcut test (file ds2_same_view_twice.flag beside DS2.exe): the same entry twice, count 2.
    static const bool twice = GetFileAttributesA("ds2_same_view_twice.flag") != INVALID_FILE_ATTRIBUTES;
    if (twice && views != nullptr && n == 1) {
        static void* list2[2]{};
        list2[0] = list2[1] = *static_cast<void**>(views);
        static bool said = false;
        if (!said) { said = true; Log("setviews-probe: TEST same view twice, count 2"); }
        return g_orig_set_views(self, list2, reinterpret_cast<void*>(static_cast<std::uintptr_t>(2)), a4, a5, a6, a7, a8);
    }
    return g_orig_set_views(self, views, count, a4, a5, a6, a7, a8);
}

bool InstallPrologueTrampoline(std::uintptr_t target_fn,
                               const std::uint8_t* expected_prefix,
                               std::size_t copy_len,
                               void* hook_fn,
                               void** out_orig_fn) {
    if (std::memcmp(reinterpret_cast<const void*>(target_fn), expected_prefix, copy_len) != 0) {
        return false;
    }
    auto* tramp = static_cast<std::uint8_t*>(
        VirtualAlloc(nullptr, copy_len + kAbsJmpBytes, MEM_COMMIT | MEM_RESERVE,
                     PAGE_EXECUTE_READWRITE));
    if (tramp == nullptr) {
        return false;
    }
    std::memcpy(tramp, reinterpret_cast<const void*>(target_fn), copy_len);
    WriteAbsJump64(tramp + copy_len, target_fn + copy_len);
    FlushInstructionCache(GetCurrentProcess(), tramp, copy_len + kAbsJmpBytes);

    DWORD old_prot = 0;
    if (!VirtualProtect(reinterpret_cast<void*>(target_fn), kAbsJmpBytes, PAGE_EXECUTE_READWRITE,
                        &old_prot)) {
        VirtualFree(tramp, 0, MEM_RELEASE);
        return false;
    }
    WriteAbsJump64(reinterpret_cast<std::uint8_t*>(target_fn),
                   reinterpret_cast<std::uintptr_t>(hook_fn));
    for (std::size_t i = kAbsJmpBytes; i < copy_len; ++i) {
        reinterpret_cast<std::uint8_t*>(target_fn)[i] = 0x90;  // NOP remaining instruction bytes
    }
    DWORD dummy = 0;
    VirtualProtect(reinterpret_cast<void*>(target_fn), kAbsJmpBytes, old_prot, &dummy);
    FlushInstructionCache(GetCurrentProcess(), reinterpret_cast<void*>(target_fn), copy_len);

    *out_orig_fn = tramp;
    return true;
}

}  // namespace

void OnDecimaCameraStateUpdate(decima::CameraState* state, stereo::Eye eye) {
    if (state == nullptr) {
        return;
    }
    auto& rig = GlobalRig();
    const decima::WorldPosition before_pos = state->frustum_info.world_transform.position;
    rig.ApplyToCameraState(*state, eye);
    const std::uint64_t n = g_camera_updates.fetch_add(1, std::memory_order_relaxed) + 1;
    if (n == 1 || (n % 600ULL) == 0ULL) {
        const decima::WorldPosition after_pos = state->frustum_info.world_transform.position;
        Log("camera-shift: frame=%llu mode=%s eye=%s dpos=(%.4f, %.4f, %.4f) near=%.3f far=%.1f",
            static_cast<unsigned long long>(rig.FrameIndex()),
            stereo::DebugViewModeName(rig.Mode()),
            eye == stereo::Eye::Left ? "L" : "R",
            after_pos.x - before_pos.x,
            after_pos.y - before_pos.y,
            after_pos.z - before_pos.z,
            state->frustum_info.near_plane,
            state->frustum_info.far_plane);
    }
}

bool InstallDecimaCameraHooks() {
    HMODULE exe_mod = GetModuleHandleW(nullptr);
    const auto text_span = pattern::FindModuleTextSection(exe_mod, &g_module_end);
    if (!text_span.has_value()) {
        Log("ruling-52: could not locate PE .text section in DS2.exe; aborting to flat");
        return false;
    }
    g_module_base = text_span->module_base;
    Log("pe: DS2.exe .text rva=+0x%llX size=0x%llX",
        static_cast<unsigned long long>(text_span->section_rva),
        static_cast<unsigned long long>(text_span->size));

    // Ruling 52 uniqueness gate: verify `StreamingManager::StreamingManager` matches `count == 1`.
    const pattern::UniqueMatch ctor_match =
        pattern::FindUniqueInSpan(*text_span, kSigStreamingManagerCtor);
    if (!ctor_match.ok()) {
        Log("ruling-52: StreamingManager ctor signature matched %zu time(s) (expected 1, status=%u); "
            "leaving DS2.exe unmodified flat",
            ctor_match.match_count, static_cast<unsigned>(ctor_match.status));
        return false;
    }
    Log("ruling-52: StreamingManager::StreamingManager unique match (1) at DS2.exe+0x%llX",
        static_cast<unsigned long long>(ctor_match.rva));

    // Check `gStreamingManager` singleton store (`count == 1` required before dereferencing).
    const pattern::UniqueMatch store_match =
        pattern::FindUniqueInSpan(*text_span, kSigStreamingManagerStore);
    if (!store_match.ok()) {
        Log("ruling-52: gStreamingManager store signature matched %zu time(s) (expected 1, status=%u); "
            "leaving DS2.exe unmodified flat",
            store_match.match_count, static_cast<unsigned>(store_match.status));
        return false;
    }
    const std::uintptr_t singleton_slot = pattern::ResolveRipRelative(store_match.address, 3, 7);
    if (!InMainModule(reinterpret_cast<const void*>(singleton_slot))) {
        Log("ruling-52: resolved gStreamingManager slot %p lies outside DS2.exe image; aborting to flat",
            reinterpret_cast<const void*>(singleton_slot));
        return false;
    }
    Log("ruling-52: gStreamingManager store unique match (1) at DS2.exe+0x%llX -> slot DS2.exe+0x%llX",
        static_cast<unsigned long long>(store_match.rva),
        static_cast<unsigned long long>(singleton_slot - g_module_base));

    void* existing_manager = *reinterpret_cast<void* const*>(singleton_slot);
    bool streaming_ok = false;
    if (existing_manager != nullptr) {
        Log("streaming: gStreamingManager already constructed (%p); registering directly",
            existing_manager);
        streaming_ok = RegisterStreamingListener(existing_manager, "existing gStreamingManager");
    } else {
        static constexpr std::uint8_t kExpectedPrologue[kCtorPrologueCopyBytes] = {
            0x48, 0x89, 0x5C, 0x24, 0x08,  // mov [rsp+08h], rbx
            0x48, 0x89, 0x6C, 0x24, 0x10,  // mov [rsp+10h], rbp
            0x48, 0x89, 0x74, 0x24, 0x18,  // mov [rsp+18h], rsi
            0x48, 0x89, 0x7C, 0x24, 0x20,  // mov [rsp+20h], rdi
        };
        if (!InstallPrologueTrampoline(ctor_match.address, kExpectedPrologue, kCtorPrologueCopyBytes,
                                       reinterpret_cast<void*>(&StreamingManagerCtorHook),
                                       reinterpret_cast<void**>(&g_orig_streaming_ctor))) {
            Log("streaming: failed to install StreamingManager ctor trampoline; aborting to flat");
            return false;
        }
        Log("streaming: installed StreamingManager ctor hook cleanly");
        streaming_ok = true;
    }

    if (streaming_ok) {
        const pattern::UniqueMatch cam_match =
            pattern::FindUniqueInSpan(*text_span, kSigCameraStateSetFromFrustum);
        if (!cam_match.ok()) {
            Log("ruling-52: CameraState::SetFromViewFrustumInfo signature matched %zu time(s) (expected 1, status=%u); camera shift disabled",
                cam_match.match_count, static_cast<unsigned>(cam_match.status));
        } else {
            Log("ruling-52: CameraState::SetFromViewFrustumInfo unique match (1) at DS2.exe+0x%llX",
                static_cast<unsigned long long>(cam_match.rva));
            static constexpr std::uint8_t kExpectedCameraPrologue[kCameraStatePrologueCopyBytes] = {
                0x48, 0x89, 0x5C, 0x24, 0x18,  // mov [rsp+18h], rbx
                0x56,                          // push rsi
                0x57,                          // push rdi
                0x41, 0x56,                    // push r14
                0x48, 0x81, 0xEC, 0xF0, 0x00, 0x00, 0x00,  // sub rsp, 0F0h
            };
            if (InstallPrologueTrampoline(
                    cam_match.address,
                    kExpectedCameraPrologue,
                    kCameraStatePrologueCopyBytes,
                    reinterpret_cast<void*>(&CameraStateSetFromFrustumHook),
                    reinterpret_cast<void**>(&g_orig_camera_state_set_from_frustum))) {
                Log("camera: installed CameraState::SetFromViewFrustumInfo hook cleanly");
                static constexpr std::uint8_t kGraphPrologue[] = {0x4C, 0x8B, 0xDC, 0x55, 0x53, 0x41, 0x54, 0x49, 0x8D, 0xAB, 0xC8, 0xFE, 0xFF, 0xFF};
                const std::uintptr_t graph = g_module_base + 0x25A8E80;  // probe only: fixed RVA for 1.10.89.0, prologue checked
                static constexpr std::uint8_t kSetViewsPrologue[] = {0x40, 0x55, 0x57, 0x41, 0x54, 0x41, 0x56, 0x41, 0x57, 0xB8, 0x00, 0x10, 0x00, 0x00};
                AddVectoredExceptionHandler(1, &CrashLogger);
                if (HANDLE wd = CreateThread(nullptr, 0, &HangWatchdog, nullptr, 0, nullptr)) CloseHandle(wd);
                static constexpr std::uint8_t kSourceSetPrologue[] = {0x48, 0x8B, 0xC4, 0x56, 0x41, 0x56, 0x48, 0x81, 0xEC, 0x48, 0x01, 0x00, 0x00,
                                                                     0x48, 0x83, 0xB9, 0xA8, 0x00, 0x00, 0x00, 0x00};
                Log("two-view src hook %s",
                    InstallPrologueTrampoline(g_module_base + 0x25D3150, kSourceSetPrologue, sizeof(kSourceSetPrologue),
                                              reinterpret_cast<void*>(&HookSourceSet), reinterpret_cast<void**>(&g_orig_source_set)) ? "installed" : "NOT installed (bytes differ)");
                Log("setviews-probe: hook %s",
                    InstallPrologueTrampoline(g_module_base + 0x25A7840, kSetViewsPrologue, sizeof(kSetViewsPrologue),
                                              reinterpret_cast<void*>(&HookSetViews), reinterpret_cast<void**>(&g_orig_set_views)) ? "installed" : "NOT installed (bytes differ)");
                static constexpr std::uint8_t kExecJobPrologue[] = {0x4C, 0x8B, 0xDC, 0x49, 0x89, 0x4B, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x70, 0x48, 0x8B, 0xFA};
                static constexpr std::uint8_t kWaitEventPrologue[] = {0x40, 0x53, 0x55, 0x41, 0x54, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x48, 0x8B, 0x02, 0x41, 0x8B, 0xE8};
                Log("jobs-probe: ExecuteJob hook %s",
                    InstallPrologueTrampoline(g_module_base + 0xCF830, kExecJobPrologue, sizeof(kExecJobPrologue),
                                              reinterpret_cast<void*>(&HookExecuteJob), reinterpret_cast<void**>(&g_orig_exec_job)) ? "installed" : "NOT installed (bytes differ)");
                Log("jobs-probe: WaitForEvent hook %s",
                    InstallPrologueTrampoline(g_module_base + 0xCEBA0, kWaitEventPrologue, sizeof(kWaitEventPrologue),
                                              reinterpret_cast<void*>(&HookWaitForEvent), reinterpret_cast<void**>(&g_orig_wait_event)) ? "installed" : "NOT installed (bytes differ)");
                // #446 fix test (flag ds2_lights_fix.flag): PrioritizeLights helper 0x2600ad0 loops views from the global
                // main-view index [0x6266858] (always 0), so view 1's light list (+0x9f68) is never built or signalled.
                // 0x2600af5: movsxd rsi,[rip+X] -> movsxd rsi,[rdx] (job view count); dec rsi; nop. Same result with 1 view.
                if (GetFileAttributesA("ds2_lights_fix.flag") != INVALID_FILE_ATTRIBUTES) {
                    auto* at = reinterpret_cast<std::uint8_t*>(g_module_base + 0x2600AF5);
                    static constexpr std::uint8_t kOld[7] = {0x48, 0x63, 0x35, 0x5C, 0x5D, 0xC6, 0x03};
                    static constexpr std::uint8_t kNew[7] = {0x48, 0x63, 0x32, 0x48, 0xFF, 0xCE, 0x90};
                    DWORD prot = 0;
                    if (std::memcmp(at, kOld, 7) == 0 && VirtualProtect(at, 7, PAGE_EXECUTE_READWRITE, &prot)) {
                        std::memcpy(at, kNew, 7);
                        VirtualProtect(at, 7, prot, &prot);
                        FlushInstructionCache(GetCurrentProcess(), at, 7);
                        Log("lights-fix: patched PrioritizeLights view loop at +0x2600AF5");
                    } else {
                        Log("lights-fix: NOT patched (bytes differ)");
                    }
                }
                // #446 side-by-side test (flag ds2_sbs.flag): ApplyColorizeJob gives non-main views only a raw copy
                // (jne at 0x2603978 skips the full Colorize 0x258d360); NOP it so view 1 gets the same grading.
                if (GetFileAttributesA("ds2_sbs.flag") != INVALID_FILE_ATTRIBUTES) {
                    auto* at = reinterpret_cast<std::uint8_t*>(g_module_base + 0x2603976);
                    static constexpr std::uint8_t kOld[4] = {0x3B, 0xF2, 0x75, 0x04};
                    DWORD prot = 0;
                    if (std::memcmp(at, kOld, 4) == 0 && VirtualProtect(at + 2, 2, PAGE_EXECUTE_READWRITE, &prot)) {
                        at[2] = 0x90; at[3] = 0x90;
                        VirtualProtect(at + 2, 2, prot, &prot);
                        FlushInstructionCache(GetCurrentProcess(), at + 2, 2);
                        Log("sbs test: patched ApplyColorize main-view branch at +0x2603978");
                    } else {
                        Log("sbs test: ApplyColorize NOT patched (bytes differ)");
                    }
                }
                if (GetFileAttributesA("ds2_sbs_full.flag") != INVALID_FILE_ATTRIBUTES) ApplyFullQualityPatches();
                if (GetFileAttributesA("ds2_hud_sbs.flag") != INVALID_FILE_ATTRIBUTES) Log("hud sbs: call detour %s", InstallHudCallDetour() ? "installed" : "NOT installed");
                Log("graph-probe: hook %s",
                    InstallPrologueTrampoline(graph, kGraphPrologue, sizeof(kGraphPrologue), reinterpret_cast<void*>(&HookCreateRenderSceneJobGraph),
                                              reinterpret_cast<void**>(&g_orig_graph)) ? "installed" : "NOT installed (bytes differ)");
            } else {
                Log("camera: failed to install CameraState::SetFromViewFrustumInfo trampoline; camera shift disabled");
            }
        }
    }
    return streaming_ok;
}

}  // namespace ds2sbs
