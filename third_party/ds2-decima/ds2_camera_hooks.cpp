// Imported into flat-to-3d (GPL-3.0-only).
// Source: https://github.com/ahvonenj/ds2-arachnophobia-mod @ edc1cf3e41cea4a4864d89af1d4cb5ab5a9b2ecd
// Upstream path: src/main.cpp (lines 1-60, 270-355, 795-865, 987-996, 1060-1189)
// License: GPL-3.0
// Credit: ahvonenj (hook/RTTI helpers derived from ShadelessFox/death-stranding-2-localizer, GPL-3.0)
// Note: Extracted DS2.exe v1.10.89.0 StreamingManager pattern hook, RTTI streaming listener, vtable detour helper, and DSCameraParameter offsets; creature mesh/audio replacement code omitted.

// --- Excerpt 1: Headers & logging setup (lines 1-60) ---
// DS2 Arachnophobia Mod - replaces (or hides) the spider-like chiral creatures in DEATH STRANDING 2 (PC).
//
// This file is built on the hook technique, engine headers and helper code of
// ShadelessFox/death-stranding-2-localizer (GPL-3.0, https://github.com/ShadelessFox/death-stranding-2-localizer),
// which are used unchanged, and is itself licensed under GPL-3.0 (see LICENSE). It links Microsoft Detours (MIT).
//
// How it works (all at run time, no game file is modified):
//   1. Hook StreamingManager's constructor and register an IStreamingSystem::Events listener. The engine calls
//      OnFinishLoadGroup whenever a group of objects has been loaded; a few objects are found by UUID and a few
//      of their fields are changed (kPatches), and the creature sound bank is edited in memory (DS2ArachMod.bankpatch).
//   2. Hook DirectStorage (factory -> queue -> EnqueueRequest). When the game asks for an archive chunk that is
//      listed in DS2ArachMod.pack, the patched chunk is copied into the game's buffer instead.
// Object ids, offsets and the data files are specific to game version 1.10.89.0.

#include <Windows.h>
#include <guiddef.h>
#include <detours.h>

#include <cstdarg>
#include <cstdio>
#include <cstring>
#include <cwctype>
#include <algorithm>
#include <deque>
#include <mutex>
#include <string>
#include <string_view>
#include <vector>

#include "Decima/Core/RTTI.h"
#include "Decima/Core/RTTIRefObject.h"
#include "Decima/Core/IStreamingSystem.h"
#include "Decima/PCore/Array.h"
#include "Decima/PCore/Ref.h"
#include "Util/Offsets.h"
#include "Util/XUtil.h"

#define MOD_VERSION "1.0.0"

namespace {

// ---------------------------------------------------------------- logging

std::mutex gLogMutex;
std::wstring gDir; // folder of this .asi, with trailing backslash

void Log(const char *fmt, ...) {
    std::lock_guard lock(gLogMutex);
    FILE *f = _wfopen((gDir + L"DS2ArachMod.log").c_str(), L"a");
    if (!f) return;
    SYSTEMTIME t;
    GetLocalTime(&t);
    fprintf(f, "[%02d:%02d:%02d.%03d] ", t.wHour, t.wMinute, t.wSecond, t.wMilliseconds);
    va_list args;
    va_start(args, fmt);
    vfprintf(f, fmt, args);
    va_end(args);
    fputc('\n', f);
    fclose(f);
}

// --- Excerpt 2: DSCameraParameter RTTI discovery & offset writes (lines 270-355) ---
    else gNoticeThreadId = 0;
}

// ---------------------------------------------------------------- camera distance
// DSCameraParameter objects with Type == Around are the third-person follow cameras. We remember every
// loaded one together with its original distances and rescale them whenever the multiplier changes.

constexpr uint32_t kCamTypeOffset = 40;       // EDSCameraType (1 byte), Around = 12
constexpr uint8_t kCamTypeAround = 12;
constexpr uint32_t kCamDistanceOffsets[] = {152, 416, 440}; // Distance, DistanceAtRotXMin, DistanceAtRotXMax (CameraParmFloat)
constexpr uint32_t kParmValOffset = 16;       // CameraParmFloat.Val
constexpr uint32_t kCamMinSize = 464;

struct CameraEntry {
    RTTIRefObject *object;
    float original[3];
};

std::mutex gCameraMutex;
std::vector<CameraEntry> gCameras;
const RTTI *gCameraRtti = nullptr;

void ApplyCamera(const CameraEntry &entry, float multiplier) {
    for (int i = 0; i < 3; i++) {
        float value = entry.original[i] * multiplier;
        memcpy(reinterpret_cast<uint8_t *>(entry.object) + kCamDistanceOffsets[i] + kParmValOffset, &value, 4);
    }
}

// Called from the streaming listener for every loaded object.
void TrackCamera(RTTIRefObject *object, const RTTI *rtti) {
    if (gCameraRtti == nullptr) {
        if (rtti->mKind != RTTIKind::Compound) return;
        const auto *compound = rtti->AsCompound();
        if (strcmp(compound->mTypeName, "DSCameraParameter") != 0) return;
        if (compound->mSize < kCamMinSize) {
            Log("Camera: DSCameraParameter is smaller than expected (%u). Camera feature disabled.", compound->mSize);
            gSettings.cameraHotkeys = false;
            return;
        }
        gCameraRtti = rtti;
        Log("Camera: found DSCameraParameter type info (size %u).", compound->mSize);
    } else if (rtti != gCameraRtti) {
        return;
    }

    auto *bytes = reinterpret_cast<uint8_t *>(object);
    if (bytes[kCamTypeOffset] != kCamTypeAround) return;

    CameraEntry entry{object, {}};
    for (int i = 0; i < 3; i++) memcpy(&entry.original[i], bytes + kCamDistanceOffsets[i] + kParmValOffset, 4);

    std::lock_guard lock(gCameraMutex);
    gCameras.push_back(entry);
    if (gCameraMultiplier != 1.0f) ApplyCamera(entry, gCameraMultiplier);
}

void UntrackCameras(const Array<Ref<RTTIRefObject>> &objects) {
    std::lock_guard lock(gCameraMutex);
    if (gCameras.empty()) return;
    for (const auto &ref: objects) {
        const RTTIRefObject *object = &*ref;
        std::erase_if(gCameras, [object](const CameraEntry &e) { return e.object == object; });
    }
}

void SetCameraMultiplier(float multiplier) {
    if (multiplier < 0.5f) multiplier = 0.5f;
    if (multiplier > 3.0f) multiplier = 3.0f;
    multiplier = static_cast<float>(static_cast<int>(multiplier * 20.0f + 0.5f)) / 20.0f; // snap to 0.05
    size_t count;
    {
        std::lock_guard lock(gCameraMutex);
        gCameraMultiplier = multiplier;
        for (const auto &entry: gCameras) ApplyCamera(entry, multiplier);
        count = gCameras.size();
    }
    wchar_t text[96];
    swprintf(text, 96, L"Camera distance x%.2f", multiplier);
    Notify(NoticeKind::Info, text, true);
    wchar_t value[16];
    swprintf(value, 16, L"%.2f", multiplier);
    WritePrivateProfileStringW(L"DS2ArachMod", L"CameraDistanceMultiplier", value, (gDir + L"DS2ArachMod.ini").c_str());
    Log("Camera: multiplier set to %.2f (%zu camera presets updated)", multiplier, count);
}


// --- Excerpt 3: IStreamingSystem::Events listener callback (lines 795-865) ---
    }
}

class Listener final : public IStreamingSystem::Events {
public:
    void OnFinishLoadGroup(const Array<Ref<RTTIRefObject>> &inObjects) override {
        static long groups = 0;
        long n = InterlockedIncrement(&groups);
        if (n == 1) {
            Log("First group finished loading - the hook is live.");
            Notify(NoticeKind::Ok, L"Arachnophobia mod loaded");
        }
        if (gSettings.logAllGroups) Log("group #%ld with %zu objects", n, inObjects.size());

        for (const auto &ref: inObjects) {
            auto *object = const_cast<RTTIRefObject *>(&*ref);
            if (object == nullptr) continue;

            for (size_t i = 0; i < gPatchIds.size(); i++) {
                if (object->ObjectUUID == gPatchIds[i]) Apply(object, i);
            }

            if (gSettings.cameraFeature || !gBankEdits.empty()) {
                const RTTI *rtti = object->GetRTTI();
                if (InModule(rtti)) {
                    if (gSettings.cameraFeature) TrackCamera(object, rtti);
                    TrackBank(object, rtti);
                }
            }
        }
    }

    void OnBeforeUnloadGroup(const Array<Ref<RTTIRefObject>> &inObjects) override {
        if (gSettings.cameraFeature) UntrackCameras(inObjects);
        for (const auto &ref: inObjects) {
            const RTTIRefObject *object = &*ref;
            if (object == nullptr) continue;
            std::lock_guard lock(gPatchMutex);
            for (size_t i = 0; i < kPatchCount; i++) {
                if (gPatchObjects[i] != object) continue;
                gPatchObjects[i] = nullptr;
                if (i == 0) Log("Swarm data unloaded.");
            }
        }
    }

private:
    static void Apply(RTTIRefObject *object, size_t index) {
        const Patch &patch = kPatches[index];
        const RTTI *rtti = object->GetRTTI();
        const char *problem = nullptr;
        char detail[160] = "";
        if (!InModule(rtti) || rtti->mKind != RTTIKind::Compound) {
            problem = "object has no valid type info";
        } else if (strcmp(rtti->AsCompound()->mTypeName, patch.type) != 0) {
            problem = "unexpected type";
            snprintf(detail, sizeof(detail), " ('%s', expected '%s')", rtti->AsCompound()->mTypeName, patch.type);
        } else if (patch.offset + 4 > rtti->AsCompound()->mSize) {
            problem = "offset is outside the object";
            snprintf(detail, sizeof(detail), " (offset %u, size %u)", patch.offset, rtti->AsCompound()->mSize);
        }
        const bool hidden = GroupHidden(patch.group);
        if (problem) {
            // Only a problem for what is on screen if the creature was supposed to be hidden by this patch.
            Log("SKIP %s: %s%s", patch.what, problem, detail);
            if (hidden) NoticeFor(patch.group, Outcome::Failed);
            return;
        }
        {
            std::lock_guard lock(gPatchMutex);
            gPatchObjects[index] = object;

// --- Excerpt 4: Vtable hook helper, StreamingManager signatures & DllMain DS2.exe guard (lines 987-996, 1060-1189) ---
bool HookVtableSlot(void *object, int slot, void **original, void *hook, const char *what) {
    void **vtable = *reinterpret_cast<void ***>(object);
    *original = vtable[slot];
    DetourTransactionBegin();
    DetourUpdateThread(GetCurrentThread());
    DetourAttach(original, hook);
    const LONG status = DetourTransactionCommit();
    Log("Inject: hooked %s (%s)", what, status == NO_ERROR ? "ok" : "FAILED");
    return status == NO_ERROR;
}

// ---------------------------------------------------------------- hook

// StreamingManager layout (from death-stranding-2-localizer): IStreamingSystem* at +0x578.
constexpr size_t kStreamingSystemOffset = 0x578;

// Without the streaming listener the mod can neither hide nor check anything.
void Fatal(const char *fmt, ...) {
    char text[400];
    va_list args;
    va_start(args, fmt);
    vsnprintf(text, sizeof(text), fmt, args);
    va_end(args);
    Log("ERROR: %s Mod disabled - the original creatures are visible.", text);
    NotifyFatal();
}

bool Register(void *manager, const char *how) {
    auto *system = *reinterpret_cast<IStreamingSystem **>(reinterpret_cast<uint8_t *>(manager) + kStreamingSystemOffset);
    MEMORY_BASIC_INFORMATION mbi{};
    if (system == nullptr || VirtualQuery(system, &mbi, sizeof(mbi)) == 0 || mbi.State != MEM_COMMIT) {
        Fatal("Streaming system pointer %p looks invalid (%s).", static_cast<void *>(system), how);
        return false;
    }
    void **vtable = *reinterpret_cast<void ***>(system);
    if (!InModule(vtable) || !InModule(vtable[3])) {
        Fatal("Streaming system vtable %p is not inside DS2.exe (%s). Layout changed?", static_cast<void *>(vtable), how);
        return false;
    }
    system->AddEventListener(&gListener);
    Log("Listener registered (%s). streamingSystem=%p vtable=DS2.exe+0x%llX", how, static_cast<void *>(system),
        static_cast<unsigned long long>(reinterpret_cast<uintptr_t>(vtable) - gModuleBase));
    return true;
}

void *(*StreamingManager_Constructor)(void *);

void *StreamingManager_Constructor_Hook(void *manager) {
    void *result = StreamingManager_Constructor(manager);
    Register(manager, "constructor hook");
    return result;
}

const char *kSigConstructor = "48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 48 89 7C 24 20 41 56 48 83 EC 20 33 ED 48 8D 05";
const char *kSigInstance = "48 89 05 ? ? ? ? E8 ? ? ? ? 33 D2 41 B8 F8 0A 00 00 48 8B C8 48 8B D8 E8";

void Attach() {
    Log("---- DS2 Arachnophobia Mod " MOD_VERSION " ----");
    LoadSettings();
    Log("Settings: HideSwarm=%d HideCameraForm=%d MuteSounds=%d InjectChunks=%d CameraFeature=%d", gSettings.hideSwarm,
        gSettings.hideCameraForm, gSettings.muteSounds, gSettings.injectChunks, gSettings.cameraFeature);

    auto [base, end] = Offsets::GetModule();
    gModuleBase = base;
    gModuleEnd = end;

    StartNotices();
    for (const auto &patch: kPatches) gPatchIds.push_back(GGUUID::Parse(std::string_view(patch.uuid)));

    // The data files are optional extras: whatever goes wrong with them must not keep the listener from being
    // installed, because the listener is what hides the creatures when the replacement is not available.
    try {
        StartInjection();
    } catch (const std::exception &e) {
        Log("Inject: %s - injection disabled.", e.what());
        gArchives.clear();
    }
    try {
        LoadBankPatch();
    } catch (const std::exception &e) {
        Log("Sound: %s - sounds are left as they are.", e.what());
        gBankEdits.clear();
    }

    auto ctors = XUtil::FindPatterns(base, end - base, kSigConstructor);
    if (ctors.size() != 1) {
        Fatal("StreamingManager constructor pattern matched %zu times (expected 1). This game version is not supported.",
              ctors.size());
        return;
    }
    Log("StreamingManager::StreamingManager at DS2.exe+0x%llX", static_cast<unsigned long long>(ctors[0] - base));

    // If the game already created the manager (the mod was loaded late), register directly. Objects that were
    // loaded before this point are not seen, so creatures already in memory stay as they are until they reload.
    auto stores = XUtil::FindPatterns(base, end - base, kSigInstance);
    if (stores.size() == 1) {
        int32_t rel;
        memcpy(&rel, reinterpret_cast<void *>(stores[0] + 3), 4);
        void *existing = *reinterpret_cast<void **>(stores[0] + 7 + rel);
        if (existing != nullptr) {
            Log("StreamingManager already exists; registering directly. Data loaded before now is not covered.");
            Register(existing, "existing instance");
            return;
        }
    }

    StreamingManager_Constructor = reinterpret_cast<decltype(StreamingManager_Constructor)>(ctors[0]);
    DetourTransactionBegin();
    DetourUpdateThread(GetCurrentThread());
    DetourAttach(reinterpret_cast<PVOID *>(&StreamingManager_Constructor), static_cast<PVOID>(StreamingManager_Constructor_Hook));
    const LONG status = DetourTransactionCommit();
    if (status != NO_ERROR) {
        Fatal("Constructor hook could not be installed (%ld).", status);
        return;
    }
    Log("Constructor hook installed.");
}

} // namespace

BOOL APIENTRY DllMain(HINSTANCE instance, DWORD reason, LPVOID) {
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(instance);
        wchar_t path[MAX_PATH];
        GetModuleFileNameW(instance, path, MAX_PATH);
        gDir = path;
        gDir.erase(gDir.find_last_of(L'\\') + 1);
        wchar_t exe[MAX_PATH];
        GetModuleFileNameW(nullptr, exe, MAX_PATH);
        const wchar_t *name = wcsrchr(exe, L'\\');
        if (_wcsicmp(name ? name + 1 : exe, L"DS2.exe") != 0) return TRUE; // e.g. the crash reporter
        gGameDir.assign(exe, name ? static_cast<size_t>(name + 1 - exe) : 0);
        DeleteFileW((gDir + L"DS2ArachMod.log").c_str());
        try {
            Attach();
        } catch (const std::exception &e) {
            Fatal("%s.", e.what());
        }
    }
    return TRUE;
}
