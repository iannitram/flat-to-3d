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

#include <algorithm>
#include <atomic>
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

constexpr const char* kSigStreamingManagerStore =
    "48 89 05 ?? ?? ?? ?? E8 ?? ?? ?? ?? 33 D2 41 B8 F8 0A 00 00 48 8B C8 48 8B D8 E8";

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
        NoteTwoViewNoTextSection();
        return false;
    }
    g_module_base = text_span->module_base;
    Log("pe: DS2.exe .text rva=+0x%llX size=0x%llX",
        static_cast<unsigned long long>(text_span->section_rva),
        static_cast<unsigned long long>(text_span->size));

    // Phase 1, nothing written yet: every site this DLL needs is found and checked first, the
    // StreamingManager signatures and every two-view site. Any miss leaves DS2.exe unmodified.
    const pattern::UniqueMatch ctor_match =
        pattern::FindUniqueInSpan(*text_span, kSigStreamingManagerCtor);
    if (!ctor_match.ok()) {
        Log("ruling-52: StreamingManager ctor signature matched %zu time(s) (expected 1, status=%u); "
            "leaving DS2.exe unmodified flat",
            ctor_match.match_count, static_cast<unsigned>(ctor_match.status));
        NoteTwoViewBlocked("StreamingManager ctor signature not unique");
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
        NoteTwoViewBlocked("gStreamingManager store signature not unique");
        return false;
    }
    const std::uintptr_t singleton_slot = pattern::ResolveRipRelative(store_match.address, 3, 7);
    if (!InMainModule(reinterpret_cast<const void*>(singleton_slot))) {
        Log("ruling-52: resolved gStreamingManager slot %p lies outside DS2.exe image; aborting to flat",
            reinterpret_cast<const void*>(singleton_slot));
        NoteTwoViewBlocked("gStreamingManager slot outside DS2.exe");
        return false;
    }
    Log("ruling-52: gStreamingManager store unique match (1) at DS2.exe+0x%llX -> slot DS2.exe+0x%llX",
        static_cast<unsigned long long>(store_match.rva),
        static_cast<unsigned long long>(singleton_slot - g_module_base));

    void* existing_manager = *reinterpret_cast<void* const*>(singleton_slot);
    static constexpr std::uint8_t kExpectedPrologue[kCtorPrologueCopyBytes] = {
        0x48, 0x89, 0x5C, 0x24, 0x08,  // mov [rsp+08h], rbx
        0x48, 0x89, 0x6C, 0x24, 0x10,  // mov [rsp+10h], rbp
        0x48, 0x89, 0x74, 0x24, 0x18,  // mov [rsp+18h], rsi
        0x48, 0x89, 0x7C, 0x24, 0x20,  // mov [rsp+20h], rdi
    };
    if (existing_manager == nullptr &&
        std::memcmp(reinterpret_cast<const void*>(ctor_match.address), kExpectedPrologue,
                    kCtorPrologueCopyBytes) != 0) {
        Log("ruling-52: StreamingManager ctor prologue bytes differ; leaving DS2.exe unmodified flat");
        NoteTwoViewBlocked("StreamingManager ctor prologue bytes differ");
        return false;
    }

    // Two real views (#446): every site found, checked and resolved; trampoline built, not yet
    // published; nothing written.
    if (!PrepareTwoViewRoute(*text_span, g_module_end)) {
        Log("two-views: a required site is missing; leaving DS2.exe unmodified flat (details follow "
            "on the first version.dll call)");
        return false;
    }

    // Phase 2: one transaction for every code write (the ctor hook jump, the 40 patches, the
    // source-set hook jump). Trampolines are published before their jumps are written.
    patch::CodeWrite extra{};
    std::size_t extra_count = 0;
    std::uint8_t* ctor_tramp = nullptr;
    static std::uint8_t ctor_jump[kCtorPrologueCopyBytes]{};
    if (existing_manager == nullptr) {
        ctor_tramp = BuildTrampoline(ctor_match.address, kCtorPrologueCopyBytes);
        if (ctor_tramp == nullptr ||
            !MakeHookJump(reinterpret_cast<void*>(&StreamingManagerCtorHook), kCtorPrologueCopyBytes,
                          ctor_jump)) {
            Log("streaming: could not build the StreamingManager ctor trampoline; leaving DS2.exe "
                "unmodified flat");
            NoteTwoViewBlocked("StreamingManager ctor trampoline could not be built");
            if (ctor_tramp != nullptr) VirtualFree(ctor_tramp, 0, MEM_RELEASE);
            return false;
        }
        g_orig_streaming_ctor = reinterpret_cast<StreamingManagerCtorFn>(ctor_tramp);
        MemoryBarrier();
        extra = patch::CodeWrite{"StreamingManagerCtor",
                                 reinterpret_cast<std::uint8_t*>(ctor_match.address), ctor_jump,
                                 kExpectedPrologue, kCtorPrologueCopyBytes};
        extra_count = 1;
    }
    const CommitOutcome outcome = CommitTwoViewRoute(&extra, extra_count);
    if (outcome != CommitOutcome::Installed) {
        if (ctor_tramp != nullptr && outcome == CommitOutcome::FailedNothingLeft) {
            g_orig_streaming_ctor = nullptr;
            VirtualFree(ctor_tramp, 0, MEM_RELEASE);
        }
        Log("streaming: process-start writes failed; see the two-views lines");
        return false;
    }
    if (existing_manager != nullptr) {
        Log("streaming: gStreamingManager already constructed (%p); registering directly",
            existing_manager);
        RegisterStreamingListener(existing_manager, "existing gStreamingManager");
    } else {
        Log("streaming: installed StreamingManager ctor hook cleanly");
    }
    return true;
}

}  // namespace ds2sbs
