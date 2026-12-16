/**
 * @file dummy_vr_probe.cpp
 * @brief Glacier `ZRenderVRDeviceDummy` Ruling-52 signature verifier, `stereo3d` activator,
 *        identity-locked virtual HMD pose & flat game-logic guard, per-frame `SRenderCameraData`
 *        eye-invocation counter, `VK_F8` toggle, and WinSock non-loopback offline guard
 *        (`#290`, `#294` F3, `#296` F5, SPEC M31, rulings 7, 52, 64, 67, 70).
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Architectural Credits:
 * - `OrfeasZ/ZKntSDK` (GPL-3.0-or-later) & `OrfeasZ/ZHMModSDK` (GPL-3.0): Glacier `ZString`,
 *   `GetApplicationOptionBool`, `ZRenderDevice::Present`, and `SRenderCameraData` hook design.
 * - `docs/hooks/3768760-007-first-light.md` (`FR`, `#288`): All 17 independently verified
 *   `007FirstLight.exe` (v1.4.1.0, Steam build `27382578`) RVAs, struct offsets, and unique
 *   `.text` masked byte signatures.
 */

#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <tlhelp32.h>

#include <intrin.h>

#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <string_view>

#include "glaciersbs/detour.hpp"
#include "glaciersbs/glacier_hooks.hpp"
#include "glaciersbs/runtime.hpp"
#include "glaciersbs/vtable_patch.hpp"

namespace glaciersbs {
namespace {

/**
 * @brief Glacier `ZString` layout (`uint32_t m_nLength`, `uint32_t m_nFlags`, `const char* m_pChars`),
 *        matching `OrfeasZ/ZHMModSDK` / `ZKntSDK` (GPL-3.0).
 */
struct GlacierZString {
    std::uint32_t length = 0;
    std::uint32_t flags = 0;
    const char* chars = nullptr;

    [[nodiscard]] std::string_view view() const noexcept {
        const std::uint32_t n = length & 1073741823U;
        if (chars == nullptr || n == 0 || n > 4096U) {
            return {};
        }
        return std::string_view(chars, n);
    }
};

// Glacier engine function pointer signatures (verified in docs/hooks/3768760-007-first-light.md).
using RenderDevicePresentFn = void(__fastcall*)(void* render_device);
using CameraDataReceiverFn = void(__fastcall*)(const void* camera_data, std::uint32_t view_index);
using GetAppOptionBoolFn = bool(__fastcall*)(const GlacierZString* option_name, bool default_value);

// ZRenderVRDeviceDummy vtable method signatures (verified in Rows 2, 3, 4, 6, 7).
using DummyGetIpdFn = float(__fastcall*)(const void* dummy);
using DummySetModeFn = void(__fastcall*)(void* dummy, std::uint32_t mode, std::uint8_t flag);
using DummyGetModeFn = std::uint32_t(__fastcall*)(const void* dummy);
using DummyGetViewCountFn = std::uint32_t(__fastcall*)(const void* dummy);
using DummyActivateFn = bool(__fastcall*)(void* dummy);
using DummyDeactivateFn = void(__fastcall*)(void* dummy);
using DummyIsHmdPresentFn = std::uint8_t(__fastcall*)(const void* dummy);

// WinSock function signatures (`ws2_32.dll`).
using WinsockConnectFn = int(WSAAPI*)(SOCKET s, const sockaddr* name, int namelen);
using WinsockWsaConnectFn = int(WSAAPI*)(SOCKET s,
                                         const sockaddr* name,
                                         int namelen,
                                         LPWSABUF lpCallerData,
                                         LPWSABUF lpCalleeData,
                                         LPQOS lpSQOS,
                                         LPQOS lpGQOS);

hooks::ResolvedGlacierHooks g_resolved{};

RenderDevicePresentFn g_orig_render_present = nullptr;
CameraDataReceiverFn g_orig_camera_receiver = nullptr;
GetAppOptionBoolFn g_orig_get_option_bool = nullptr;
DummyGetModeFn g_orig_dummy_slot13 = nullptr;
DummyGetViewCountFn g_orig_dummy_slot14 = nullptr;
DummyIsHmdPresentFn g_orig_dummy_slot61 = nullptr;
std::atomic<std::uint32_t> g_vr_option_log_count{0};

WinsockConnectFn g_orig_connect = nullptr;
WinsockWsaConnectFn g_orig_wsaconnect = nullptr;

std::atomic<void*> g_captured_dummy{nullptr};
std::atomic<bool> g_dummy_initialized{false};
std::atomic<bool> g_toggle_requested{false};
std::atomic<bool> g_desired_stereo3d{true};
// Set only after every hook is in. Until then the hooks observe but never write to the device or activate it,
// so a failed install leaves the game exactly as it was.
std::atomic<bool> g_install_complete{false};
std::atomic<std::uint64_t> g_engine_frame{0};
std::atomic<std::uint32_t> g_blocked_net_calls{0};

std::atomic<std::uint32_t> g_cur_eye_calls[3]{0, 0, 0};
std::atomic<std::uint32_t> g_last_eye_calls[2]{0, 0};

float g_eye0_vec70[3]{0.0f, 0.0f, 0.0f};
bool g_eye0_sampled = false;
bool g_baseline_logged = false;
bool g_prev_f8_down = false;

template <typename T>
[[nodiscard]] T ReadField(const void* obj, std::size_t byte_offset) noexcept {
    T out{};
    std::memcpy(&out, static_cast<const std::uint8_t*>(obj) + byte_offset, sizeof(T));
    return out;
}

template <typename T>
void WriteField(void* obj, std::size_t byte_offset, T value) noexcept {
    std::memcpy(static_cast<std::uint8_t*>(obj) + byte_offset, &value, sizeof(T));
}

template <typename FnPtr>
[[nodiscard]] FnPtr VtableEntry(const void* obj, std::size_t slot_index) noexcept {
    const auto* const* vtable = *reinterpret_cast<const void* const* const*>(obj);
    return reinterpret_cast<FnPtr>(const_cast<void*>(vtable[slot_index]));
}

[[nodiscard]] const char* ResolutionKindName(hooks::ResolutionKind kind) noexcept {
    switch (kind) {
        case hooks::ResolutionKind::RvaVerified:
            return "rva-verified";
        case hooks::ResolutionKind::TextPatternScan:
            return "text-pattern-scan";
        case hooks::ResolutionKind::Unmatched:
        default:
            return "unmatched";
    }
}

[[nodiscard]] bool BuildExeImageView(HMODULE exe_mod, hooks::ImageView& out) noexcept {
    if (exe_mod == nullptr) {
        return false;
    }
    const auto base = reinterpret_cast<std::uintptr_t>(exe_mod);
    const auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(base);
    if (dos->e_magic != IMAGE_DOS_SIGNATURE || dos->e_lfanew <= 0) {
        return false;
    }
    const auto* nt = reinterpret_cast<const IMAGE_NT_HEADERS64*>(
        base + static_cast<std::size_t>(dos->e_lfanew));
    if (nt->Signature != IMAGE_NT_SIGNATURE) {
        return false;
    }

    const std::size_t image_size = nt->OptionalHeader.SizeOfImage;
    const IMAGE_SECTION_HEADER* sec = IMAGE_FIRST_SECTION(nt);
    for (WORD i = 0; i < nt->FileHeader.NumberOfSections; ++i) {
        if (std::memcmp(sec[i].Name, ".text", 5) == 0) {
            const std::size_t rva = sec[i].VirtualAddress;
            const std::size_t vsize =
                sec[i].Misc.VirtualSize != 0 ? sec[i].Misc.VirtualSize : sec[i].SizeOfRawData;
            if (rva >= image_size || vsize == 0 || rva + vsize > image_size) {
                return false;
            }
            out.image_base = reinterpret_cast<const std::uint8_t*>(base);
            out.image_size = image_size;
            out.text_data = reinterpret_cast<const std::uint8_t*>(base + rva);
            out.text_rva = rva;
            out.text_size = vsize;
            return true;
        }
    }
    return false;
}

[[nodiscard]] bool ResolveAndLog(const hooks::ImageView& img,
                                 const hooks::HookSpec& spec,
                                 hooks::ResolvedHook& dst) {
    dst = hooks::ResolveHookSpec(img, spec);
    if (!dst.ok()) {
        Log("ruling-52: REFUSED — %.*s failed verification (expected rva=0x%zx, text_matches=%zu)",
            static_cast<int>(spec.name.size()),
            spec.name.data(),
            spec.rva,
            dst.text_matches);
        return false;
    }
    Log("ruling-52: verified %.*s -> rva=0x%zx (%s)",
        static_cast<int>(spec.name.size()),
        spec.name.data(),
        dst.rva,
        ResolutionKindName(dst.kind));
    return true;
}

// ---------------------------------------------------------------------------
// WinSock Offline Guard (`#290` test 1: block non-loopback outbound sockets)
// ---------------------------------------------------------------------------

[[nodiscard]] bool IsLoopbackEndpoint(const sockaddr* addr, int namelen) noexcept {
    if (addr == nullptr || namelen <= 0) {
        return true;
    }
    if (addr->sa_family == AF_INET && namelen >= static_cast<int>(sizeof(sockaddr_in))) {
        const auto* sin = reinterpret_cast<const sockaddr_in*>(addr);
        // 127.0.0.0/8 IPv4 loopback (`s_b1 == 127`) or 0.0.0.0 unspecified local bind.
        return sin->sin_addr.S_un.S_un_b.s_b1 == 127U || sin->sin_addr.S_un.S_addr == 0U;
    }
    if (addr->sa_family == AF_INET6 && namelen >= static_cast<int>(sizeof(sockaddr_in6))) {
        const auto* sin6 = reinterpret_cast<const sockaddr_in6*>(addr);
        return IN6_IS_ADDR_LOOPBACK(&sin6->sin6_addr) != 0 ||
               IN6_IS_ADDR_UNSPECIFIED(&sin6->sin6_addr) != 0;
    }
    // Leave local Unix/IPC address families untouched so Wine/Steam IPC continues running.
    return true;
}

int WSAAPI HookedConnect(SOCKET s, const sockaddr* name, int namelen) {
    if (!IsLoopbackEndpoint(name, namelen)) {
        const std::uint32_t n = g_blocked_net_calls.fetch_add(1, std::memory_order_relaxed) + 1;
        if (n <= 4U) {
            Log("offline-guard: refused outbound connect #%u (family=%d) -> WSAECONNREFUSED",
                n,
                name != nullptr ? static_cast<int>(name->sa_family) : -1);
        }
        WSASetLastError(WSAECONNREFUSED);
        return SOCKET_ERROR;
    }
    return g_orig_connect(s, name, namelen);
}

int WSAAPI HookedWSAConnect(SOCKET s,
                            const sockaddr* name,
                            int namelen,
                            LPWSABUF lpCallerData,
                            LPWSABUF lpCalleeData,
                            LPQOS lpSQOS,
                            LPQOS lpGQOS) {
    if (!IsLoopbackEndpoint(name, namelen)) {
        const std::uint32_t n = g_blocked_net_calls.fetch_add(1, std::memory_order_relaxed) + 1;
        if (n <= 4U) {
            Log("offline-guard: refused outbound WSAConnect #%u (family=%d) -> WSAECONNREFUSED",
                n,
                name != nullptr ? static_cast<int>(name->sa_family) : -1);
        }
        WSASetLastError(WSAECONNREFUSED);
        return SOCKET_ERROR;
    }
    return g_orig_wsaconnect(s, name, namelen, lpCallerData, lpCalleeData, lpSQOS, lpGQOS);
}

// ---------------------------------------------------------------------------
// Glacier Application Option & Identity HMD Pose Filter (`#296` F5, ruling 67)
// ---------------------------------------------------------------------------

bool __fastcall HookedGetApplicationOptionBool(const GlacierZString* option_name,
                                               bool default_value) {
    if (option_name != nullptr) {
        const std::string_view key = option_name->view();
        if ((key.find("VR") != std::string_view::npos ||
             key.find("vr") != std::string_view::npos ||
             key.find("Stereo") != std::string_view::npos) &&
            g_vr_option_log_count.fetch_add(1, std::memory_order_relaxed) < 5U) {
            Log("option-bool: key=%.*s default=%d",
                static_cast<int>(key.size()),
                key.data(),
                default_value ? 1 : 0);
        }
        // Ruling 67 & F5 (#296): keep the virtual HMD pose locked to identity (no mouse-button-4
        // head rotation from `VRDummyInputControl`, and force offline mode if the engine queries
        // `FORCE_OFFLINE_MODE` / `ENABLE_ONLINE_MODE` while `offline = 1`).
        if (key == "VRDummyKBMMouseActivateRotation") {
            return false;
        }
        if (ActiveConfig().offline) {
            if (key == "FORCE_OFFLINE_MODE") {
                return true;
            }
            if (key == "ENABLE_ONLINE_MODE") {
                return false;
            }
        }
    }
    return g_orig_get_option_bool(option_name, default_value);
}

// ---------------------------------------------------------------------------
// `ZRenderVRDeviceDummy` State Inspection, Activation & `VK_F8` Mode Toggle
// ---------------------------------------------------------------------------

void ApplyDummyMode(void* dummy, bool enable_stereo3d) {
    const float ipd_m = ActiveConfig().ipd_metres();
    WriteField<float>(dummy, hooks::kOffsetDummyIpdPrimaryM, ipd_m);
    WriteField<float>(dummy, hooks::kOffsetDummyIpdSecondaryM, ipd_m);

    const auto set_mode = VtableEntry<DummySetModeFn>(dummy, hooks::kVtableSlotSetMode);
    const auto activate = VtableEntry<DummyActivateFn>(dummy, hooks::kVtableSlotActivate);
    const auto deactivate = VtableEntry<DummyDeactivateFn>(dummy, hooks::kVtableSlotDeactivate);
    const auto get_mode = VtableEntry<DummyGetModeFn>(dummy, hooks::kVtableSlotGetMode);
    const auto get_views = VtableEntry<DummyGetViewCountFn>(dummy, hooks::kVtableSlotGetViewCount);
    const auto get_ipd = VtableEntry<DummyGetIpdFn>(dummy, hooks::kVtableSlotGetIpd);
    const auto is_hmd = VtableEntry<DummyIsHmdPresentFn>(dummy, hooks::kVtableSlotIsHmdPresent);

    if (enable_stereo3d) {
        // Row 7: set HMD-present gate byte `+0x780 = 1` and the render-thread mode `+0x1e0 = 1` (stereo3d)
        // before calling `Activate` (slot 44): slot 55 then creates the 2-slice swapchain. (`+0x1e0` is the
        // render-thread copy of the mode, not a view count; 2 made slot 55 build a 1-slice target.)
        WriteField<std::uint8_t>(dummy, hooks::kOffsetDummyHmdPresentByte, 1U);
        WriteField<std::uint32_t>(dummy, hooks::kOffsetDummyViewCount, hooks::kGlacierVrModeStereo3D);
        set_mode(dummy, hooks::kGlacierVrModeStereo3D, 0U);

        bool act_ret = true;
        if (ReadField<std::uint8_t>(dummy, hooks::kOffsetDummyActiveByte) == 0U) {
            act_ret = activate(dummy);
        }

        const std::uint8_t active_byte =
            ReadField<std::uint8_t>(dummy, hooks::kOffsetDummyActiveByte);
        const std::uint32_t mode_val = get_mode(dummy);
        const std::uint32_t view_count = get_views(dummy);
        const float read_ipd = get_ipd(dummy);
        const std::uint8_t hmd_present = is_hmd(dummy);

        const bool verified_active =
            (active_byte == 1U && view_count == hooks::kGlacierVrModeStereo3D &&
             mode_val == hooks::kGlacierVrModeStereo3D);
        SetStereo3DActive(verified_active);

        Log("dummy-vr: Activate(stereo3d) ret=%d active(+0x2ae)=%u view_count(slot14/+0x1e0)=%u "
            "mode(slot13/+0x298)=%u ipd(slot7/+0x10)=%.4f hmd_present(slot61/+0x780)=%u "
            "pose=identity(gamepad-locked)",
            act_ret ? 1 : 0,
            static_cast<unsigned>(active_byte),
            view_count,
            mode_val,
            read_ipd,
            static_cast<unsigned>(hmd_present));
    } else {
        set_mode(dummy, hooks::kGlacierVrModeCinema, 0U);
        WriteField<std::uint32_t>(dummy, hooks::kOffsetDummyViewCount, hooks::kGlacierVrModeCinema);
        if (ReadField<std::uint8_t>(dummy, hooks::kOffsetDummyActiveByte) != 0U) {
            deactivate(dummy);
        }
        SetStereo3DActive(false);

        const std::uint8_t active_byte =
            ReadField<std::uint8_t>(dummy, hooks::kOffsetDummyActiveByte);
        const std::uint32_t mode_val = get_mode(dummy);
        const std::uint32_t view_count = get_views(dummy);
        Log("dummy-vr: switched to cinema/flat -> active(+0x2ae)=%u mode=%u view_count=%u",
            static_cast<unsigned>(active_byte),
            mode_val,
            view_count);
    }
}

void CaptureDummyFromSlot(const void* dummy, std::size_t slot) noexcept {
    if (dummy != nullptr &&
        g_captured_dummy.exchange(const_cast<void*>(dummy), std::memory_order_acq_rel) == nullptr) {
        Log("dummy-vr: captured via vtable[%zu] dummy=%p", slot, dummy);
    }
}

std::uint32_t __fastcall HookedDummySlot13(const void* dummy) {
    CaptureDummyFromSlot(dummy, 13);
    return g_orig_dummy_slot13 != nullptr ? g_orig_dummy_slot13(dummy) : 0U;
}

std::uint32_t __fastcall HookedDummySlot14(const void* dummy) {
    CaptureDummyFromSlot(dummy, 14);
    return g_orig_dummy_slot14 != nullptr ? g_orig_dummy_slot14(dummy) : 1U;
}

std::uint8_t __fastcall HookedDummySlot61(const void* dummy) {
    CaptureDummyFromSlot(dummy, 61);
    if (dummy != nullptr && g_install_complete.load(std::memory_order_acquire) &&
        g_desired_stereo3d.load(std::memory_order_relaxed)) {
        auto* mut = const_cast<void*>(dummy);
        WriteField<std::uint8_t>(mut, hooks::kOffsetDummyHmdPresentByte, 1U);
        WriteField<std::uint32_t>(mut, hooks::kOffsetDummyViewCount, hooks::kGlacierVrModeStereo3D);
    }
    return g_orig_dummy_slot61 != nullptr ? g_orig_dummy_slot61(dummy) : 0U;
}

// Stage 6: the dummy swapchain's description setter (vtable slot 10, copies a 0x30-byte desc to +0x70); the
// first two dwords are width and height. Make the eye textures eye_width x eye_height (half the backbuffer here).
using SwapChainSetDescFn = void(__fastcall*)(void* sc, const void* desc);
SwapChainSetDescFn g_orig_sc_set_desc = nullptr;
void __fastcall HookedSwapChainSetDesc(void* sc, const void* desc) {
    if (desc != nullptr && ActiveConfig().gate_stage >= 6U) {
        std::uint8_t d[0x30];
        std::memcpy(d, desc, sizeof(d));
        const std::uint32_t w0 = ReadField<std::uint32_t>(d, 0);
        const std::uint32_t h0 = ReadField<std::uint32_t>(d, 4);
        WriteField<std::uint32_t>(d, 0, ActiveConfig().eye_width);
        WriteField<std::uint32_t>(d, 4, ActiveConfig().eye_height);
        Log("stereo: dummy swapchain desc %ux%u -> %ux%u", w0, h0, ActiveConfig().eye_width, ActiveConfig().eye_height);
        g_orig_sc_set_desc(sc, d);
        return;
    }
    g_orig_sc_set_desc(sc, desc);
}

bool WriteVtableSlot(void** entry, void* value) noexcept {
    DWORD old_protect = 0;
    if (VirtualProtect(entry, sizeof(void*), PAGE_READWRITE, &old_protect) == FALSE) return false;
    *entry = value;
    DWORD unused = 0;
    VirtualProtect(entry, sizeof(void*), old_protect, &unused);
    return true;
}

VtablePatchSet<8> g_vtable_patches;

}  // namespace

// Puts back every dummy vtable slot this DLL changed. Called on rollback and on DLL unload.
// Returns false if a slot could not be written back; that record is kept.
bool RestoreDummyVtableHooks() noexcept {
    return g_vtable_patches.RestoreAll(&WriteVtableSlot);
}

namespace {

void PinThisModule() noexcept {
    HMODULE self = nullptr;
    GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                       reinterpret_cast<LPCWSTR>(&WriteVtableSlot), &self);
}

bool HookDummyVtableSlot(void** vtable,
                         std::size_t slot,
                         void* hook_fn,
                         void** out_orig) noexcept {
    return g_vtable_patches.Patch(&vtable[slot], hook_fn, out_orig, &WriteVtableSlot);
}

void InspectAndDriveDummyDevice(void* render_device) {
    void* dummy = g_captured_dummy.load(std::memory_order_acquire);
    if (dummy == nullptr) {
        return;
    }

    const auto vtable_addr = *reinterpret_cast<const std::uintptr_t*>(dummy);
    if (g_resolved.dummy_vtable.ok() && vtable_addr != g_resolved.dummy_vtable.address) {
        if (!g_dummy_initialized.exchange(true, std::memory_order_acq_rel)) {
            Log("ruling-52: REFUSED — object at [ZRenderDevice+0x17cc8] has unexpected vtable "
                "0x%llx (expected 0x%llx); leaving game flat",
                static_cast<unsigned long long>(vtable_addr),
                static_cast<unsigned long long>(g_resolved.dummy_vtable.address));
        }
        return;
    }

    if (!g_dummy_initialized.exchange(true, std::memory_order_acq_rel)) {
        const std::uint32_t init_mode = ReadField<std::uint32_t>(dummy, hooks::kOffsetDummyMode);
        const float init_ipd0 = ReadField<float>(dummy, hooks::kOffsetDummyIpdPrimaryM);
        const float init_ipd1 = ReadField<float>(dummy, hooks::kOffsetDummyIpdSecondaryM);
        const std::uint32_t init_views =
            ReadField<std::uint32_t>(dummy, hooks::kOffsetDummyViewCount);
        const std::uint8_t init_hmd =
            ReadField<std::uint8_t>(dummy, hooks::kOffsetDummyHmdPresentByte);
        const std::uint8_t init_active =
            ReadField<std::uint8_t>(dummy, hooks::kOffsetDummyActiveByte);

        Log("dummy-vr: captured ZRenderDevice=%p ZRenderVRDeviceDummy=%p (initial: mode=%u "
            "ipd=[%.4f, %.4f] view_count=%u +0x780=%u +0x2ae=%u)",
            render_device,
            dummy,
            init_mode,
            init_ipd0,
            init_ipd1,
            init_views,
            static_cast<unsigned>(init_hmd),
            static_cast<unsigned>(init_active));

        ApplyDummyMode(dummy, true);
        return;
    }

    if (g_toggle_requested.exchange(false, std::memory_order_acq_rel)) {
        const bool next_stereo = !g_desired_stereo3d.load(std::memory_order_relaxed);
        g_desired_stereo3d.store(next_stereo, std::memory_order_release);
        ApplyDummyMode(dummy, next_stereo);
        return;
    }

    // Keep IPD and HMD-present gate pinned while stereo3d is active (`#294`, `#296`).
    if (g_desired_stereo3d.load(std::memory_order_relaxed)) {
        const float ipd_m = ActiveConfig().ipd_metres();
        WriteField<float>(dummy, hooks::kOffsetDummyIpdPrimaryM, ipd_m);
        WriteField<float>(dummy, hooks::kOffsetDummyIpdSecondaryM, ipd_m);
        if (ReadField<std::uint8_t>(dummy, hooks::kOffsetDummyHmdPresentByte) == 0U) {
            WriteField<std::uint8_t>(dummy, hooks::kOffsetDummyHmdPresentByte, 1U);
        }
    }
}

// ---------------------------------------------------------------------------
// Stereo render gates (#294 live gates step). The engine's own single-pass instanced stereo path:
// layer 1 only (render device gate, render-thread mode), never `+0x2a9` or the ZVRManager globals.
// ---------------------------------------------------------------------------

using RenderViewportsFn = std::uintptr_t(__fastcall*)(void* render_manager, void* arg2);
using SceneViewSetupFn = void*(__fastcall*)(void* out_rect, void* arg2, void* viewport, void* camera,
                                            std::uint64_t arg5, void* render_view, std::uint64_t flags,
                                            std::uint64_t arg8, std::uint64_t bind_dest, std::uint64_t arg10);
using ViewCbBuildFn = std::uintptr_t(__fastcall*)(void* render_view, void* arg2, void* arg3, void* arg4);
using ViewMatricesFn = std::uintptr_t(__fastcall*)(void* render_view, void* camera, void* arg3, void* arg4);
using SceneTraverseFn = std::uintptr_t(__fastcall*)(void* arg1, void* arg2, void* camera, void* arg4, void* render_view);
using FrameGraphExecuteFn = std::uintptr_t(__fastcall*)(void* a1, void* a2, void* a3, void* a4);
using RenderMirrorFn = std::uintptr_t(__fastcall*)(void* vr, void* ctx, void* rtv, std::uint64_t flag, std::uint64_t a5);
using VrSlot33Fn = void*(__fastcall*)(const void* vr_device, int eye);

std::uintptr_t g_exe_base = 0;
RenderViewportsFn g_orig_render_viewports = nullptr;
SceneViewSetupFn g_orig_scene_view_setup = nullptr;
ViewCbBuildFn g_orig_view_cb_build = nullptr;
VrSlot33Fn g_orig_vr_slot33 = nullptr;
ViewMatricesFn g_orig_view_matrices = nullptr;
SceneTraverseFn g_orig_scene_traverse = nullptr;
FrameGraphExecuteFn g_orig_frame_graph_execute = nullptr;
FrameGraphExecuteFn g_orig_frame_graph_step2 = nullptr;
RenderMirrorFn g_orig_render_mirror = nullptr;
std::uintptr_t g_ret_scene_traverse = 0;  // return address of the scene view setup's call to the scene traversal
thread_local bool t_scene_setup_ours = false;
// Two-pass route (stages 4 and 5): 1 = the extra pass (into the dummy swapchain texture), 2 = the normal pass.
thread_local int t_two_pass = 0;
thread_local int t_eye = 0;
// Per-eye ZRenderView clones (eye_view_clone). 0x1600 bytes covers every view offset seen (highest +0x154a).
constexpr std::size_t kViewCloneBytes = 0x1600;
void* g_eye_view[2]{nullptr, nullptr};
bool g_eye_view_init[2]{false, false};
thread_local void* t_pass_view = nullptr;  // the ZRenderView of the extra pass in flight
// Frame stats for the Present-side capture log: eye passes run since the last read, and the left eye's camera
// (position xyz, quaternion xyzw) before its offset.
std::atomic<std::uint32_t> g_eye_passes{0};
SRWLOCK g_frame_stats_lock = SRWLOCK_INIT;
float g_frame_cam[7]{};
std::atomic<std::uint32_t> g_proj_logs{0};
std::atomic<float> g_eye_m00{0.0f};  // stage 6: 0 = left eye pass, 1 = right eye pass
std::atomic<void*> g_eye_tex[2]{nullptr, nullptr};
std::atomic<void*> g_extra_pass_tex{nullptr};
std::atomic<std::uint32_t> g_two_pass_frames{0};
std::atomic<std::uint32_t> g_two_pass_logs{0};
const std::uint8_t* const* g_spatial_table = nullptr;
std::uintptr_t g_ret_view_matrices_rv = 0;  // return address of RenderViewports' call to the view-matrix function
std::atomic<std::uint32_t> g_vm_debug_logs{0};
std::atomic<std::uint32_t> g_trace_logs{0};

std::atomic<std::uint32_t> g_vm_stereo_preset{0};

std::uintptr_t g_ret_slot33_first = 0;   // return address of RenderViewports' first slot 33 call
std::uintptr_t g_ret_scene_setup = 0;    // return address of RenderViewports' call to the scene view setup
std::uintptr_t g_ret_cb_build = 0;       // return address of the view-matrix function's call to the CB builder
std::uint32_t* g_subframe_count = nullptr;
void* const* g_render_device_global = nullptr;
void* const* g_vr_device_global = nullptr;

std::atomic<bool> g_gates_on{false};
std::atomic<void*> g_cam0{nullptr};
std::atomic<std::uint64_t> g_rv_calls{0};
std::atomic<std::uint32_t> g_slot33_captures{0};
std::atomic<std::uint32_t> g_slot33_null_cam{0};
std::atomic<std::uint32_t> g_scene_binds{0};
std::atomic<std::uint32_t> g_cb_stereo{0};
std::atomic<std::uint32_t> g_cb_mono{0};
bool g_bind_logged = false;
std::atomic<void*> g_bound_view{nullptr};
std::atomic<std::uint32_t> g_cb_debug_logs{0};
bool g_matrices_logged = false;
bool g_gates_logged_open = false;
// First stereo frames only: marks how far the frame got (to find where a silent exit happens).
void Trace(const char* where) noexcept {
    if (g_scene_binds.load(std::memory_order_relaxed) > 0U && g_trace_logs.fetch_add(1, std::memory_order_relaxed) < 40U) {
        ULONG_PTR lo = 0;
        ULONG_PTR hi = 0;
        GetCurrentThreadStackLimits(&lo, &hi);
        const auto sp = reinterpret_cast<std::uintptr_t>(&lo);
        Log("trace: %s (binds=%u) thread=%lu stack free=%llu KiB of %llu KiB", where,
            g_scene_binds.load(std::memory_order_relaxed), GetCurrentThreadId(),
            static_cast<unsigned long long>((sp - lo) / 1024U), static_cast<unsigned long long>((hi - lo) / 1024U));
    }
}

[[nodiscard]] std::uint32_t GateStage() noexcept { return ActiveConfig().gate_stage; }

template <typename T>
[[nodiscard]] T Rd(std::uintptr_t addr) noexcept {
    T out{};
    std::memcpy(&out, reinterpret_cast<const void*>(addr), sizeof(T));
    return out;
}

void LogGateState(void* render_manager, const char* tag) noexcept {
    const auto mgr = reinterpret_cast<std::uintptr_t>(render_manager);
    __try {
        const auto rd = Rd<std::uintptr_t>(mgr + hooks::kOffsetRenderManagerRenderDevice);
        const auto vr = Rd<std::uintptr_t>(mgr + hooks::kOffsetRenderDeviceDummyPtr);
        const auto rd_g = g_render_device_global != nullptr ? reinterpret_cast<std::uintptr_t>(*g_render_device_global) : 0;
        const auto vr_g = g_vr_device_global != nullptr ? reinterpret_cast<std::uintptr_t>(*g_vr_device_global) : 0;
        Log("gate[%s] rv#%llu mgr=base+%llx rd=%p [global]=%p | vr=%p [global]=%p captured=%p | rd+0x4c=%u "
            "+0x1e0=%u +0x298=%u +0x2a9=%u +0x2ab=%u +0x2ae=%u +0x464=%u +0x468=%u subframes=%u",
            tag, static_cast<unsigned long long>(g_rv_calls.load()),
            static_cast<unsigned long long>(mgr - g_exe_base), reinterpret_cast<void*>(rd),
            reinterpret_cast<void*>(rd_g), reinterpret_cast<void*>(vr), reinterpret_cast<void*>(vr_g),
            g_captured_dummy.load(), rd != 0 ? Rd<std::uint8_t>(rd + hooks::kOffsetRenderDeviceStereoGate) : 0U,
            vr != 0 ? Rd<std::uint32_t>(vr + hooks::kOffsetDummyViewCount) : 0U,
            vr != 0 ? Rd<std::uint32_t>(vr + hooks::kOffsetDummyMode) : 0U,
            vr != 0 ? Rd<std::uint8_t>(vr + 0x2a9) : 0U,
            vr != 0 ? Rd<std::uint8_t>(vr + hooks::kOffsetVrMultiViewQuad) : 0U,
            vr != 0 ? Rd<std::uint8_t>(vr + hooks::kOffsetDummyActiveByte) : 0U,
            vr != 0 ? Rd<std::uint32_t>(vr + hooks::kOffsetVrDeviceType) : 0U,
            vr != 0 ? Rd<std::uint32_t>(vr + hooks::kOffsetVrStateMachine) : 0U,
            g_subframe_count != nullptr ? *g_subframe_count : 0U);
        if (vr == 0) return;
        const auto sc = Rd<std::uintptr_t>(vr + hooks::kOffsetVrSwapChain);
        const auto idx = Rd<std::uint32_t>(vr + hooks::kOffsetVrSwapChainIndex);
        const auto cam_n0 = Rd<std::uintptr_t>(vr + hooks::kOffsetVrCameraNodes);
        const auto cam_n1 = Rd<std::uintptr_t>(vr + hooks::kOffsetVrCameraNodes + 8);
        Log("gate[%s] swapchain=%p idx=%u vr cam nodes [%p %p] cam0(probe)=%p slot33 captures=%u null=%u "
            "scene binds=%u cb stereo=%u mono=%u vm preset=%u gates_on=%d",
            tag, reinterpret_cast<void*>(sc), idx, reinterpret_cast<void*>(cam_n0),
            reinterpret_cast<void*>(cam_n1), g_cam0.load(), g_slot33_captures.load(), g_slot33_null_cam.load(),
            g_scene_binds.load(), g_cb_stereo.load(), g_cb_mono.load(), g_vm_stereo_preset.load(),
            g_gates_on.load() ? 1 : 0);
        if (sc == 0) return;
        for (std::uint32_t i = 0; i < 2; ++i) {
            const auto tex = Rd<std::uintptr_t>(sc + hooks::kOffsetSwapChainTextures + i * 8);
            const auto rtv = Rd<std::uintptr_t>(sc + hooks::kOffsetSwapChainArrayRtvs + i * 8);
            const auto srv = Rd<std::uintptr_t>(sc + hooks::kOffsetSwapChainArraySrvs + i * 8);
            const auto srv1 = Rd<std::uintptr_t>(sc + hooks::kOffsetSwapChainSlice1Srvs + i * 8);
            const auto rtv_tex = rtv != 0 ? Rd<std::uintptr_t>(rtv + hooks::kOffsetViewTexture) : 0;
            Log("gate[%s]  sc[%u] tex=%p rtv=%p (rtv->tex=%p) srv=%p slice1_srv=%p tex %ux%u arraySize=%u",
                tag, i, reinterpret_cast<void*>(tex), reinterpret_cast<void*>(rtv),
                reinterpret_cast<void*>(rtv_tex), reinterpret_cast<void*>(srv), reinterpret_cast<void*>(srv1),
                tex != 0 ? Rd<std::uint32_t>(tex + hooks::kOffsetTextureWidth) : 0U,
                tex != 0 ? Rd<std::uint32_t>(tex + hooks::kOffsetTextureHeight) : 0U,
                tex != 0 ? static_cast<unsigned>(Rd<std::uint16_t>(tex + hooks::kOffsetTextureArraySize)) : 0U);
        }
        const auto cam0 = reinterpret_cast<std::uintptr_t>(g_cam0.load());
        if (cam0 != 0) {
            Log("gate[%s]  cam0=%p kind(+0x2e)=%u flags(+0x2cc)=%08x", tag, reinterpret_cast<void*>(cam0),
                Rd<std::uint8_t>(cam0 + hooks::kOffsetCameraKind), Rd<std::uint32_t>(cam0 + hooks::kOffsetCameraStereoFlags));
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        Log("gate[%s] read faulted", tag);
    }
}

// Layer-1 writes, on the render thread at the start of RenderViewports (after RenderFrame set the
// sub-frame count to 2). Only when the dummy is active and its swapchain exists.
constexpr std::uint64_t kGateOpenAfterFrames = 120ULL;
constexpr std::uint64_t kMonoCreateLogFirst = 60ULL;
constexpr std::uint64_t kMonoCreateLogLast = 63ULL;

void ApplyLayer1Gates(void* render_manager) noexcept {
    if (g_rv_calls.load(std::memory_order_relaxed) < kGateOpenAfterFrames) return;
    const auto mgr = reinterpret_cast<std::uintptr_t>(render_manager);
    const auto rd = Rd<std::uintptr_t>(mgr + hooks::kOffsetRenderManagerRenderDevice);
    const auto vr = Rd<std::uintptr_t>(mgr + hooks::kOffsetRenderDeviceDummyPtr);
    if (rd == 0 || vr == 0 || reinterpret_cast<void*>(vr) != g_captured_dummy.load(std::memory_order_acquire) ||
        !g_desired_stereo3d.load(std::memory_order_relaxed) ||
        Rd<std::uint8_t>(vr + hooks::kOffsetDummyActiveByte) == 0U ||
        Rd<std::uintptr_t>(vr + hooks::kOffsetVrSwapChain) == 0) {
        g_gates_on.store(false, std::memory_order_release);
        return;
    }
    auto* v = reinterpret_cast<void*>(vr);
    WriteField<std::uint32_t>(v, hooks::kOffsetDummyViewCount, hooks::kGlacierVrModeStereo3D);
    WriteField<std::uint32_t>(v, hooks::kOffsetDummyMode, hooks::kGlacierVrModeStereo3D);
    WriteField<std::uint8_t>(v, hooks::kOffsetVrMultiViewQuad, 0U);
    WriteField<std::uint32_t>(v, hooks::kOffsetVrStateMachine, 3U);
    if (g_subframe_count != nullptr) *g_subframe_count = 1U;
    WriteField<std::uint8_t>(reinterpret_cast<void*>(rd), hooks::kOffsetRenderDeviceStereoGate, 1U);
    g_gates_on.store(true, std::memory_order_release);
    if (!g_gates_logged_open) {
        g_gates_logged_open = true;
        Log("gate: layer-1 gates opened (stage %u): rd+0x4c=1 +0x1e0=1 +0x298=1 +0x2ab=0 +0x468=3 subframes=1",
            GateStage());
    }
}

// ---- D3D12 creation log (gate step 3 debugging): a mono window and the first stereo frame ----
std::atomic<bool> g_create_log_on{false};
std::atomic<std::uint32_t> g_create_logs{0};
std::atomic<bool> g_d3d_hooks_in{false};
const char* g_create_window = "none";

using CreateCommittedFn = HRESULT(STDMETHODCALLTYPE*)(ID3D12Device*, const D3D12_HEAP_PROPERTIES*, D3D12_HEAP_FLAGS,
                                                      const D3D12_RESOURCE_DESC*, D3D12_RESOURCE_STATES,
                                                      const D3D12_CLEAR_VALUE*, REFIID, void**);
using CreatePlacedFn = HRESULT(STDMETHODCALLTYPE*)(ID3D12Device*, ID3D12Heap*, UINT64, const D3D12_RESOURCE_DESC*,
                                                   D3D12_RESOURCE_STATES, const D3D12_CLEAR_VALUE*, REFIID, void**);
using CreateReservedFn = HRESULT(STDMETHODCALLTYPE*)(ID3D12Device*, const D3D12_RESOURCE_DESC*, D3D12_RESOURCE_STATES,
                                                     const D3D12_CLEAR_VALUE*, REFIID, void**);
using CreateCommitted1Fn = HRESULT(STDMETHODCALLTYPE*)(ID3D12Device*, const D3D12_HEAP_PROPERTIES*, D3D12_HEAP_FLAGS,
                                                       const D3D12_RESOURCE_DESC*, D3D12_RESOURCE_STATES,
                                                       const D3D12_CLEAR_VALUE*, void*, REFIID, void**);
using CreatePlaced1Fn = CreatePlacedFn;  // DESC1 starts with the DESC fields
using CreateCommitted3Fn = HRESULT(STDMETHODCALLTYPE*)(ID3D12Device*, const D3D12_HEAP_PROPERTIES*, D3D12_HEAP_FLAGS,
                                                       const D3D12_RESOURCE_DESC*, UINT, const D3D12_CLEAR_VALUE*,
                                                       void*, UINT32, const DXGI_FORMAT*, REFIID, void**);
using CreatePlaced2Fn = HRESULT(STDMETHODCALLTYPE*)(ID3D12Device*, ID3D12Heap*, UINT64, const D3D12_RESOURCE_DESC*, UINT,
                                                    const D3D12_CLEAR_VALUE*, UINT32, const DXGI_FORMAT*, REFIID,
                                                    void**);
using CreateViewFn = void(STDMETHODCALLTYPE*)(ID3D12Device*, ID3D12Resource*, const void*, D3D12_CPU_DESCRIPTOR_HANDLE);

CreateCommittedFn g_orig_cc = nullptr;
CreatePlacedFn g_orig_cp = nullptr;
CreateReservedFn g_orig_cr = nullptr;
CreateCommitted1Fn g_orig_cc1 = nullptr;
CreateCommitted1Fn g_orig_cc2 = nullptr;
CreatePlaced1Fn g_orig_cp1 = nullptr;
CreateCommitted3Fn g_orig_cc3 = nullptr;
CreatePlaced2Fn g_orig_cp2 = nullptr;
CreateViewFn g_orig_rtv = nullptr;
CreateViewFn g_orig_dsv = nullptr;
CreateViewFn g_orig_srv = nullptr;

[[nodiscard]] bool CreateLogAllowed() noexcept {
    return g_create_log_on.load(std::memory_order_acquire) && g_create_logs.fetch_add(1, std::memory_order_relaxed) < 160U;
}

void LogResDesc(const char* api, const D3D12_RESOURCE_DESC* d, HRESULT hr, std::uintptr_t ret) noexcept {
    if (d == nullptr) {
        Log("d3d[%s] %s desc=null hr=%08lx", g_create_window, api, static_cast<unsigned long>(hr));
        return;
    }
    Log("d3d[%s] %s dim=%u %llux%u arr=%u mips=%u fmt=%u samples=%u flags=%x hr=%08lx caller=exe+%llx", g_create_window,
        api, static_cast<unsigned>(d->Dimension), static_cast<unsigned long long>(d->Width), d->Height,
        static_cast<unsigned>(d->DepthOrArraySize), static_cast<unsigned>(d->MipLevels), static_cast<unsigned>(d->Format),
        d->SampleDesc.Count, static_cast<unsigned>(d->Flags), static_cast<unsigned long>(hr),
        static_cast<unsigned long long>(ret - g_exe_base));
}

HRESULT STDMETHODCALLTYPE HkCC(ID3D12Device* dev, const D3D12_HEAP_PROPERTIES* hp, D3D12_HEAP_FLAGS hf,
                               const D3D12_RESOURCE_DESC* d, D3D12_RESOURCE_STATES st, const D3D12_CLEAR_VALUE* cv,
                               REFIID iid, void** out) {
    const HRESULT hr = g_orig_cc(dev, hp, hf, d, st, cv, iid, out);
    if (CreateLogAllowed()) LogResDesc("CreateCommittedResource", d, hr, reinterpret_cast<std::uintptr_t>(_ReturnAddress()));
    return hr;
}
HRESULT STDMETHODCALLTYPE HkCP(ID3D12Device* dev, ID3D12Heap* h, UINT64 off, const D3D12_RESOURCE_DESC* d,
                               D3D12_RESOURCE_STATES st, const D3D12_CLEAR_VALUE* cv, REFIID iid, void** out) {
    const HRESULT hr = g_orig_cp(dev, h, off, d, st, cv, iid, out);
    if (CreateLogAllowed()) LogResDesc("CreatePlacedResource", d, hr, reinterpret_cast<std::uintptr_t>(_ReturnAddress()));
    return hr;
}
HRESULT STDMETHODCALLTYPE HkCR(ID3D12Device* dev, const D3D12_RESOURCE_DESC* d, D3D12_RESOURCE_STATES st,
                               const D3D12_CLEAR_VALUE* cv, REFIID iid, void** out) {
    const HRESULT hr = g_orig_cr(dev, d, st, cv, iid, out);
    if (CreateLogAllowed()) LogResDesc("CreateReservedResource", d, hr, reinterpret_cast<std::uintptr_t>(_ReturnAddress()));
    return hr;
}
HRESULT STDMETHODCALLTYPE HkCC1(ID3D12Device* dev, const D3D12_HEAP_PROPERTIES* hp, D3D12_HEAP_FLAGS hf,
                                const D3D12_RESOURCE_DESC* d, D3D12_RESOURCE_STATES st, const D3D12_CLEAR_VALUE* cv,
                                void* sess, REFIID iid, void** out) {
    const HRESULT hr = g_orig_cc1(dev, hp, hf, d, st, cv, sess, iid, out);
    if (CreateLogAllowed()) LogResDesc("CreateCommittedResource1", d, hr, reinterpret_cast<std::uintptr_t>(_ReturnAddress()));
    return hr;
}
HRESULT STDMETHODCALLTYPE HkCC2(ID3D12Device* dev, const D3D12_HEAP_PROPERTIES* hp, D3D12_HEAP_FLAGS hf,
                                const D3D12_RESOURCE_DESC* d, D3D12_RESOURCE_STATES st, const D3D12_CLEAR_VALUE* cv,
                                void* sess, REFIID iid, void** out) {
    const HRESULT hr = g_orig_cc2(dev, hp, hf, d, st, cv, sess, iid, out);
    if (CreateLogAllowed()) LogResDesc("CreateCommittedResource2", d, hr, reinterpret_cast<std::uintptr_t>(_ReturnAddress()));
    return hr;
}
HRESULT STDMETHODCALLTYPE HkCP1(ID3D12Device* dev, ID3D12Heap* h, UINT64 off, const D3D12_RESOURCE_DESC* d,
                                D3D12_RESOURCE_STATES st, const D3D12_CLEAR_VALUE* cv, REFIID iid, void** out) {
    const HRESULT hr = g_orig_cp1(dev, h, off, d, st, cv, iid, out);
    if (CreateLogAllowed()) LogResDesc("CreatePlacedResource1", d, hr, reinterpret_cast<std::uintptr_t>(_ReturnAddress()));
    return hr;
}
HRESULT STDMETHODCALLTYPE HkCC3(ID3D12Device* dev, const D3D12_HEAP_PROPERTIES* hp, D3D12_HEAP_FLAGS hf,
                                const D3D12_RESOURCE_DESC* d, UINT layout, const D3D12_CLEAR_VALUE* cv, void* sess,
                                UINT32 nf, const DXGI_FORMAT* fmts, REFIID iid, void** out) {
    const HRESULT hr = g_orig_cc3(dev, hp, hf, d, layout, cv, sess, nf, fmts, iid, out);
    if (CreateLogAllowed()) LogResDesc("CreateCommittedResource3", d, hr, reinterpret_cast<std::uintptr_t>(_ReturnAddress()));
    return hr;
}
HRESULT STDMETHODCALLTYPE HkCP2(ID3D12Device* dev, ID3D12Heap* h, UINT64 off, const D3D12_RESOURCE_DESC* d, UINT layout,
                                const D3D12_CLEAR_VALUE* cv, UINT32 nf, const DXGI_FORMAT* fmts, REFIID iid, void** out) {
    const HRESULT hr = g_orig_cp2(dev, h, off, d, layout, cv, nf, fmts, iid, out);
    if (CreateLogAllowed()) LogResDesc("CreatePlacedResource2", d, hr, reinterpret_cast<std::uintptr_t>(_ReturnAddress()));
    return hr;
}

void LogView(const char* api, ID3D12Resource* res, const void* desc, std::uintptr_t ret) noexcept {
    // RTV/DSV/SRV descs all start with Format then ViewDimension; for the 2D-array dimensions the
    // union starts with MipSlice (or MostDetailedMip+MipLevels for SRVs), FirstArraySlice, ArraySize.
    unsigned fmt = 0;
    unsigned dimv = 0;
    std::uint32_t u[4]{};
    if (desc != nullptr) {
        std::memcpy(&fmt, desc, 4);
        std::memcpy(&dimv, static_cast<const std::uint8_t*>(desc) + 4, 4);
        std::memcpy(u, static_cast<const std::uint8_t*>(desc) + 8, sizeof(u));
    }
    D3D12_RESOURCE_DESC rd{};
    if (res != nullptr) rd = res->GetDesc();
    Log("d3d[%s] %s res=%p (%llux%u arr=%u fmt=%u) view fmt=%u dim=%u u=[%u %u %u %u] caller=exe+%llx", g_create_window,
        api, static_cast<void*>(res), static_cast<unsigned long long>(rd.Width), rd.Height,
        static_cast<unsigned>(rd.DepthOrArraySize), static_cast<unsigned>(rd.Format), fmt, dimv, u[0], u[1], u[2], u[3],
        static_cast<unsigned long long>(ret - g_exe_base));
}
void STDMETHODCALLTYPE HkRTV(ID3D12Device* dev, ID3D12Resource* r, const void* d, D3D12_CPU_DESCRIPTOR_HANDLE h) {
    if (CreateLogAllowed()) LogView("CreateRenderTargetView", r, d, reinterpret_cast<std::uintptr_t>(_ReturnAddress()));
    g_orig_rtv(dev, r, d, h);
}
void STDMETHODCALLTYPE HkDSV(ID3D12Device* dev, ID3D12Resource* r, const void* d, D3D12_CPU_DESCRIPTOR_HANDLE h) {
    if (CreateLogAllowed()) LogView("CreateDepthStencilView", r, d, reinterpret_cast<std::uintptr_t>(_ReturnAddress()));
    g_orig_dsv(dev, r, d, h);
}
void STDMETHODCALLTYPE HkSRV(ID3D12Device* dev, ID3D12Resource* r, const void* d, D3D12_CPU_DESCRIPTOR_HANDLE h) {
    if (CreateLogAllowed()) LogView("CreateShaderResourceView", r, d, reinterpret_cast<std::uintptr_t>(_ReturnAddress()));
    g_orig_srv(dev, r, d, h);
}

// ID3D12Device vtable slots: 18 SRV, 20 RTV, 21 DSV, 27 CreateCommittedResource, 29 CreatePlacedResource,
// 30 CreateReservedResource; Device4 53 CreateCommittedResource1; Device8 69 CreateCommittedResource2,
// 70 CreatePlacedResource1; Device10 76 CreateCommittedResource3, 77 CreatePlacedResource2.
void InstallD3dCreateLog() noexcept {
    if (g_d3d_hooks_in.load(std::memory_order_acquire)) return;
    ID3D12Device* const dev = CapturedD3D12Device();
    if (dev == nullptr) return;
    g_d3d_hooks_in.store(true, std::memory_order_release);
    auto swap = [dev](std::size_t slot, void* fn, void** orig) {
        return detour::SwapVtableSlot(dev, slot, fn, orig) ? 1 : 0;
    };
    int n = 0;
    n += swap(18, reinterpret_cast<void*>(&HkSRV), reinterpret_cast<void**>(&g_orig_srv));
    n += swap(20, reinterpret_cast<void*>(&HkRTV), reinterpret_cast<void**>(&g_orig_rtv));
    n += swap(21, reinterpret_cast<void*>(&HkDSV), reinterpret_cast<void**>(&g_orig_dsv));
    n += swap(27, reinterpret_cast<void*>(&HkCC), reinterpret_cast<void**>(&g_orig_cc));
    n += swap(29, reinterpret_cast<void*>(&HkCP), reinterpret_cast<void**>(&g_orig_cp));
    n += swap(30, reinterpret_cast<void*>(&HkCR), reinterpret_cast<void**>(&g_orig_cr));
    IUnknown* probe = nullptr;
    int v = 0;
    if (SUCCEEDED(dev->QueryInterface(__uuidof(ID3D12Device4), reinterpret_cast<void**>(&probe)))) {
        probe->Release();
        v = 4;
        n += swap(53, reinterpret_cast<void*>(&HkCC1), reinterpret_cast<void**>(&g_orig_cc1));
    }
    if (SUCCEEDED(dev->QueryInterface(__uuidof(ID3D12Device8), reinterpret_cast<void**>(&probe)))) {
        probe->Release();
        v = 8;
        n += swap(69, reinterpret_cast<void*>(&HkCC2), reinterpret_cast<void**>(&g_orig_cc2));
        n += swap(70, reinterpret_cast<void*>(&HkCP1), reinterpret_cast<void**>(&g_orig_cp1));
    }
    if (SUCCEEDED(dev->QueryInterface(__uuidof(ID3D12Device10), reinterpret_cast<void**>(&probe)))) {
        probe->Release();
        v = 10;
        n += swap(76, reinterpret_cast<void*>(&HkCC3), reinterpret_cast<void**>(&g_orig_cc3));
        n += swap(77, reinterpret_cast<void*>(&HkCP2), reinterpret_cast<void**>(&g_orig_cp2));
    }
    Log("gate: D3D12 create log hooks in (%d slots, device interface level %d)", n, v);
}

std::uintptr_t __fastcall HookedRenderViewports(void* render_manager, void* arg2) {
    const std::uint64_t n = g_rv_calls.fetch_add(1, std::memory_order_relaxed) + 1;
    if (g_install_complete.load(std::memory_order_acquire) && GateStage() >= 2U) {
        InstallD3dCreateLog();
        if (n == kMonoCreateLogFirst) {
            g_create_window = "mono";
            g_create_log_on.store(true, std::memory_order_release);
            Log("gate: create log on (mono window, rv %llu..%llu)", static_cast<unsigned long long>(kMonoCreateLogFirst),
                static_cast<unsigned long long>(kMonoCreateLogLast));
        } else if (n == kMonoCreateLogLast) {
            g_create_log_on.store(false, std::memory_order_release);
            Log("gate: create log off (mono window logged %u)", g_create_logs.exchange(0));
        }
    }
    if (g_install_complete.load(std::memory_order_acquire)) {
        if (GateStage() >= 1U && GateStage() <= 3U) {
            __try {
                ApplyLayer1Gates(render_manager);
            } __except (EXCEPTION_EXECUTE_HANDLER) {
                g_gates_on.store(false, std::memory_order_release);
                Log("gate: layer-1 write faulted; gates off");
            }
        }
        if (n <= 3ULL || (n % 300ULL) == 0ULL) {
            LogGateState(render_manager, "rv");
        }
    }
    const std::uintptr_t r = g_orig_render_viewports(render_manager, arg2);
    Trace("RenderViewports returned");
    return r;
}

// Slot 33 (`GetRenderCameraNode(eye)`) through a stub that passes the return address and the
// caller's r14. At RenderViewports' first slot 33 call, r14 holds the viewport's flat camera node.
void* __fastcall VrSlot33Impl(const void* vr_device, int eye, std::uintptr_t ret, void* caller_r14) {
    if (g_gates_on.load(std::memory_order_acquire) && GateStage() >= 2U) {
        if (ret == g_ret_slot33_first) {
            if (caller_r14 != nullptr) {
                __try {
                    auto* flags = static_cast<std::uint8_t*>(caller_r14) + hooks::kOffsetCameraStereoFlags;
                    *flags = static_cast<std::uint8_t>(*flags | 2U);
                    g_cam0.store(caller_r14, std::memory_order_release);
                    g_slot33_captures.fetch_add(1, std::memory_order_relaxed);
                } __except (EXCEPTION_EXECUTE_HANDLER) {
                    g_cam0.store(nullptr, std::memory_order_release);
                }
            } else {
                g_cam0.store(nullptr, std::memory_order_release);
                g_slot33_null_cam.fetch_add(1, std::memory_order_relaxed);
            }
        }
        void* const cam = g_cam0.load(std::memory_order_acquire);
        if (cam != nullptr && (eye == 0 || eye == 1)) return cam;
    }
    return g_orig_vr_slot33(vr_device, eye);
}

void BindViewToSwapChain(void* render_view) noexcept {
    const auto vr = reinterpret_cast<std::uintptr_t>(g_captured_dummy.load(std::memory_order_acquire));
    const auto view = reinterpret_cast<std::uintptr_t>(render_view);
    if (vr == 0 || view == 0) return;
    const auto sc = Rd<std::uintptr_t>(vr + hooks::kOffsetVrSwapChain);
    if (sc == 0) return;
    const std::uint32_t idx = Rd<std::uint32_t>(vr + hooks::kOffsetVrSwapChainIndex) & 1U;
    const auto rtv = Rd<std::uintptr_t>(sc + hooks::kOffsetSwapChainArrayRtvs + idx * 8);
    const auto tex = rtv != 0 ? Rd<std::uintptr_t>(rtv + hooks::kOffsetViewTexture) : 0;
    if (tex == 0) return;
    const std::uint32_t w = Rd<std::uint32_t>(tex + hooks::kOffsetTextureWidth);
    const std::uint32_t h = Rd<std::uint32_t>(tex + hooks::kOffsetTextureHeight);
    const std::uint32_t slices = Rd<std::uint16_t>(tex + hooks::kOffsetTextureArraySize);
    if (!g_bind_logged) {
        g_bind_logged = true;
        Log("gate: scene view %p before bind: dest=%p %ux%u views=%u -> swapchain rtv=%p %ux%u slices=%u",
            render_view, Rd<void*>(view + hooks::kOffsetRenderViewDestRtv),
            Rd<std::uint32_t>(view + hooks::kOffsetRenderViewWidth),
            Rd<std::uint32_t>(view + hooks::kOffsetRenderViewHeight),
            Rd<std::uint32_t>(view + hooks::kOffsetRenderViewViewCount), reinterpret_cast<void*>(rtv), w, h, slices);
    }
    WriteField<std::uintptr_t>(render_view, hooks::kOffsetRenderViewDestRtv, rtv);
    WriteField<std::uint32_t>(render_view, hooks::kOffsetRenderViewWidth, w);
    WriteField<std::uint32_t>(render_view, hooks::kOffsetRenderViewHeight, h);
    WriteField<std::uint32_t>(render_view, hooks::kOffsetRenderViewViewCount, slices);
    g_bound_view.store(render_view, std::memory_order_release);
    if (g_scene_binds.load(std::memory_order_relaxed) == 0U) {
        Log("gate: swapchain rtv fmt(+0x10)=%u; view +0x78=%p +0x80=%p", Rd<std::uint16_t>(rtv + 0x10),
            Rd<void*>(view + 0x78), Rd<void*>(view + 0x80));
    }
    if (g_scene_binds.load(std::memory_order_relaxed) == 0U) {
        g_create_window = "stereo";
        g_create_logs.store(0, std::memory_order_relaxed);
        g_create_log_on.store(true, std::memory_order_release);
        Log("gate: create log on (first stereo frame)");
    }
    g_scene_binds.fetch_add(1, std::memory_order_relaxed);
}

void* __fastcall HookedSceneViewSetup(void* out_rect, void* arg2, void* viewport, void* camera, std::uint64_t arg5,
                                      void* render_view, std::uint64_t flags, std::uint64_t arg8,
                                      std::uint64_t bind_dest, std::uint64_t arg10) {
    const auto ret = reinterpret_cast<std::uintptr_t>(_ReturnAddress());
    const bool ours = g_gates_on.load(std::memory_order_acquire) && GateStage() >= 2U && ret == g_ret_scene_setup;
    if (ours) {
        bind_dest = 1U;  // trap 4: device type 0 cleared the bind flag
        if (camera != nullptr) {
            __try {
                auto* f = static_cast<std::uint8_t*>(camera) + hooks::kOffsetCameraStereoFlags;
                *f = static_cast<std::uint8_t>(*f | 2U);
            } __except (EXCEPTION_EXECUTE_HANDLER) {
            }
        }
    }
    if (!ours && GateStage() >= 4U && ret == g_ret_scene_setup && g_install_complete.load(std::memory_order_acquire) &&
        g_rv_calls.load(std::memory_order_relaxed) >= kGateOpenAfterFrames && camera != nullptr) {
        // Two mono scene passes in this one RenderViewports call: the extra pass first (its view fields are
        // overwritten by the normal pass, which runs last so RenderViewports sees the usual state afterwards).
        const std::uint32_t frame = g_two_pass_frames.fetch_add(1, std::memory_order_relaxed);
        if (frame < 2U) Log("two-pass: frame %u extra pass start", frame);
        void* r2 = nullptr;
        if (GateStage() >= 6U) {
            // Stereo pair: left eye, right eye (both extra passes into the swapchain's two textures), then the
            // game's normal pass last (it still feeds the HUD and post on the main destination).
            // main_is_left: the game's own (normal) pass is the left eye, so only the right eye is an extra pass.
            for (int eye = ActiveConfig().main_is_left ? 1 : 0; eye < 2; ++eye) {
                t_two_pass = 1;
                t_eye = eye;
                void* eye_view = render_view;
                // eye_view_clone: each eye renders with its own persistent copy of the ZRenderView, so anything the
                // engine keeps per view (temporal history, previous-frame state) stays per eye.
                // 1 = copy the main view into the clone every frame; 2 = copy once, then keep the clone's own state.
                // Mode 2 crashes after a level load (the view holds per-level pointers); mode 1 is stable.
                const std::uint32_t mode = ActiveConfig().eye_view_clone;
                if (mode != 0U) {
                    if (g_eye_view[eye] == nullptr) {
                        g_eye_view[eye] = VirtualAlloc(nullptr, kViewCloneBytes, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
                        g_eye_view_init[eye] = false;
                        Log("stereo: eye %d view clone %p (copy of %p, 0x%zx bytes, mode %u)", eye, g_eye_view[eye],
                            render_view, kViewCloneBytes, mode);
                    }
                    if (g_eye_view[eye] != nullptr) {
                        if (mode == 1U || !g_eye_view_init[eye]) {
                            std::memcpy(g_eye_view[eye], render_view, kViewCloneBytes);
                            g_eye_view_init[eye] = true;
                        }
                        eye_view = g_eye_view[eye];
                    }
                }
                g_orig_scene_view_setup(out_rect, arg2, viewport, camera, arg5, eye_view, flags, arg8, bind_dest,
                                        arg10);
            }
            t_two_pass = 2;
            r2 = g_orig_scene_view_setup(out_rect, arg2, viewport, camera, arg5, render_view, flags, arg8, bind_dest,
                                         arg10);
        } else if (ActiveConfig().two_pass_order == 0U) {
            t_two_pass = 1;
            g_orig_scene_view_setup(out_rect, arg2, viewport, camera, arg5, render_view, flags, arg8, bind_dest, arg10);
            if (frame < 2U) Log("two-pass: frame %u extra pass returned; normal pass start", frame);
            t_two_pass = 2;
            r2 = g_orig_scene_view_setup(out_rect, arg2, viewport, camera, arg5, render_view, flags, arg8, bind_dest,
                                         arg10);
        } else {
            // Normal pass first; keep its view fields and rect, run the extra pass, then put them back.
            t_two_pass = 2;
            r2 = g_orig_scene_view_setup(out_rect, arg2, viewport, camera, arg5, render_view, flags, arg8, bind_dest,
                                         arg10);
            std::uint8_t saved_view[0x40];
            std::uint8_t saved_rect[0x18];
            std::memcpy(saved_view, static_cast<std::uint8_t*>(render_view) + hooks::kOffsetRenderViewDestRtv, sizeof(saved_view));
            std::memcpy(saved_rect, out_rect, sizeof(saved_rect));
            if (frame < 2U) Log("two-pass: frame %u normal pass returned; extra pass start", frame);
            t_two_pass = 1;
            g_orig_scene_view_setup(out_rect, arg2, viewport, camera, arg5, render_view, flags, arg8, bind_dest, arg10);
            std::memcpy(static_cast<std::uint8_t*>(render_view) + hooks::kOffsetRenderViewDestRtv, saved_view, sizeof(saved_view));
            std::memcpy(out_rect, saved_rect, sizeof(saved_rect));
        }
        t_two_pass = 0;
        if (frame < 2U) Log("two-pass: frame %u normal pass returned", frame);
        return r2;
    }
    t_scene_setup_ours = ours;
    void* const r = g_orig_scene_view_setup(out_rect, arg2, viewport, camera, arg5, render_view, flags, arg8,
                                            bind_dest, arg10);
    t_scene_setup_ours = false;
    if (ours) Trace("scene view setup returned");
    return r;
}

// The scene view setup calls the traversal right after writing the view's dest fields; bind the view to the
// 2-slice swapchain here, before RenderTraverseCamera and its view-matrix call read them.
// The extra pass: render the same view into the dummy swapchain texture (slice 0, its own size); stage 5 also moves
// the camera sideways by the IPD for this pass only, through its spatial entry (restored right after).
std::uintptr_t ExtraPassTraverse(void* arg1, void* arg2, void* camera, void* arg4, void* render_view) {
    const auto vr = reinterpret_cast<std::uintptr_t>(g_captured_dummy.load(std::memory_order_acquire));
    const auto view = reinterpret_cast<std::uintptr_t>(render_view);
    std::uintptr_t rtv = 0;
    std::uintptr_t tex = 0;
    if (vr != 0) {
        const auto sc = Rd<std::uintptr_t>(vr + hooks::kOffsetVrSwapChain);
        if (sc != 0) {
            const std::uintptr_t which = GateStage() >= 6U ? static_cast<std::uintptr_t>(t_eye) : 0U;
            rtv = Rd<std::uintptr_t>(sc + hooks::kOffsetSwapChainArrayRtvs + which * 8U);
            tex = rtv != 0 ? Rd<std::uintptr_t>(rtv + hooks::kOffsetViewTexture) : 0;
        }
    }
    if (tex == 0 || view == 0) return g_orig_scene_traverse(arg1, arg2, camera, arg4, render_view);
    const std::uint32_t pass_no = g_two_pass_logs.fetch_add(1, std::memory_order_relaxed);
    const bool log = pass_no < 4U || (pass_no % 1200U) < 2U;
    if (log) {
        Log("two-pass: extra pass view=%p normal dest=%p %ux%u views=%u -> dest=%p %ux%u", render_view,
            Rd<void*>(view + hooks::kOffsetRenderViewDestRtv), Rd<std::uint32_t>(view + hooks::kOffsetRenderViewWidth),
            Rd<std::uint32_t>(view + hooks::kOffsetRenderViewHeight),
            Rd<std::uint32_t>(view + hooks::kOffsetRenderViewViewCount), reinterpret_cast<void*>(rtv),
            Rd<std::uint32_t>(tex + hooks::kOffsetTextureWidth), Rd<std::uint32_t>(tex + hooks::kOffsetTextureHeight));
    }
    WriteField<std::uintptr_t>(render_view, hooks::kOffsetRenderViewDestRtv, rtv);
    WriteField<std::uint32_t>(render_view, hooks::kOffsetRenderViewWidth, Rd<std::uint32_t>(tex + hooks::kOffsetTextureWidth));
    WriteField<std::uint32_t>(render_view, hooks::kOffsetRenderViewHeight, Rd<std::uint32_t>(tex + hooks::kOffsetTextureHeight));
    g_extra_pass_tex.store(reinterpret_cast<void*>(tex), std::memory_order_release);
    if (GateStage() >= 6U) g_eye_tex[t_eye & 1].store(reinterpret_cast<void*>(tex), std::memory_order_release);

    float* pos = nullptr;
    float saved[3]{};
    if (GateStage() >= 5U && camera != nullptr && g_spatial_table != nullptr && *g_spatial_table != nullptr) {
        const auto idx = static_cast<std::int64_t>(Rd<std::int32_t>(reinterpret_cast<std::uintptr_t>(camera) +
                                                                    hooks::kOffsetCameraSpatialIndex));
        const std::uint8_t* entry = *g_spatial_table + idx * 64;
        float q[4];
        std::memcpy(q, entry + hooks::kOffsetSpatialQuat, sizeof(q));
        // The camera's local +X (right) rotated to world by the quaternion (x, y, z, w). Live check 2026-12-16:
        // in gameplay this gives a horizontal vector (z ~ 0); the transposed form gave a mostly vertical one.
        const float rx = 1.0f - 2.0f * (q[1] * q[1] + q[2] * q[2]);
        const float ry = 2.0f * (q[0] * q[1] - q[3] * q[2]);
        const float rz = 2.0f * (q[0] * q[2] + q[3] * q[1]);
        // Stage 5: one sideways move by smoke_shift_m. Stage 6: left eye -IPD/2, right eye +IPD/2.
        const float half_ipd = ActiveConfig().ipd_metres() * 0.5f;
        const float d = GateStage() >= 6U ? (t_eye == 0 ? -half_ipd : half_ipd) : ActiveConfig().smoke_shift_m;
        pos = reinterpret_cast<float*>(const_cast<std::uint8_t*>(entry) + hooks::kOffsetSpatialPos);
        std::memcpy(saved, pos, sizeof(saved));
        if (t_eye == 0) {
            AcquireSRWLockExclusive(&g_frame_stats_lock);
            std::memcpy(g_frame_cam, saved, sizeof(saved));
            std::memcpy(g_frame_cam + 3, q, sizeof(q));
            ReleaseSRWLockExclusive(&g_frame_stats_lock);
        }
        g_eye_passes.fetch_add(1, std::memory_order_relaxed);
        pos[0] = saved[0] + d * rx;
        pos[1] = saved[1] + d * ry;
        pos[2] = saved[2] + d * rz;
        if (log) {
            Log("two-pass: extra-pass camera idx=%lld q=(%.3f %.3f %.3f %.3f) pos=(%.3f %.3f %.3f) right=(%.3f %.3f %.3f) "
                "moved by %.3f m", static_cast<long long>(idx), q[0], q[1], q[2], q[3], saved[0], saved[1], saved[2], rx,
                ry, rz, d);
        }
    }
    // Stage 6: off-axis projection for convergence. The pass reads the camera's projection at camera +0x30
    // (row-vector 4x4; m00 at +0x30, m20 at +0x50). Zero disparity at convergence_m: m20 += -e * m00 / C, where e
    // is this eye's signed offset along camera right. Restored after the pass.
    float* proj = nullptr;
    float saved_proj[16]{};
    if (GateStage() >= 6U && camera != nullptr) {
        const float half_ipd = ActiveConfig().ipd_metres() * 0.5f;
        const float e = t_eye == 0 ? -half_ipd : half_ipd;
        const float c = ActiveConfig().convergence_m;
        proj = reinterpret_cast<float*>(static_cast<std::uint8_t*>(camera) + hooks::kOffsetCameraProjection);
        std::memcpy(saved_proj, proj, sizeof(saved_proj));
        g_eye_m00.store(saved_proj[0], std::memory_order_relaxed);
        // Live 2026-12-16: changing camera +0x30 has no effect on the pass (disparity unchanged); the shift is
        // applied to the view's projection in the constant-buffer pre-hook instead (see HookedViewCbBuild).
        (void)c;
        if (log) {
            Log("stereo: eye %d offset %.4f m, m00=%.4f m20 %.5f -> %.5f (convergence %.2f m)", t_eye, e, saved_proj[0],
                saved_proj[8], proj[8], c);
        }
    }
    // Stage 6 TAA test (ini eye_view_reset=1): set the view's byte +0xab for the eye pass (when set, the view-matrix
    // function takes the previous-frame world from its own current values instead of camera +0x210; candidate
    // "history reset" flag). Restored after the pass. (Ruled out first: camera +0x210 is not a matrix on this camera.)
    std::uint8_t* reset_flag = nullptr;
    std::uint8_t saved_flag = 0;
    if (GateStage() >= 6U && ActiveConfig().eye_view_reset && render_view != nullptr) {
        reset_flag = static_cast<std::uint8_t*>(render_view) + hooks::kOffsetRenderViewAb;
        saved_flag = *reset_flag;
        *reset_flag = 1U;
    }
    t_pass_view = render_view;
    const std::uintptr_t r = g_orig_scene_traverse(arg1, arg2, camera, arg4, render_view);
    t_pass_view = nullptr;
    if (reset_flag != nullptr) *reset_flag = saved_flag;
    if (proj != nullptr) std::memcpy(proj, saved_proj, sizeof(saved_proj));
    if (pos != nullptr) std::memcpy(pos, saved, sizeof(saved));
    return r;
}

std::uintptr_t __fastcall HookedSceneTraverse(void* arg1, void* arg2, void* camera, void* arg4, void* render_view) {
    const auto ret = reinterpret_cast<std::uintptr_t>(_ReturnAddress());
    if (t_two_pass == 1 && ret == g_ret_scene_traverse) {
        return ExtraPassTraverse(arg1, arg2, camera, arg4, render_view);
    }
    if (t_two_pass == 2 && ret == g_ret_scene_traverse && GateStage() >= 6U && ActiveConfig().main_is_left &&
        camera != nullptr && g_spatial_table != nullptr && *g_spatial_table != nullptr) {
        // The normal pass renders the left eye: its camera moves by -IPD/2 along camera right for this traversal
        // only. Everything the game derives from its main view (world-space UI, visibility) stays the game's own.
        const auto idx = static_cast<std::int64_t>(Rd<std::int32_t>(reinterpret_cast<std::uintptr_t>(camera) +
                                                                    hooks::kOffsetCameraSpatialIndex));
        const std::uint8_t* entry = *g_spatial_table + idx * 64;
        float q[4];
        std::memcpy(q, entry + hooks::kOffsetSpatialQuat, sizeof(q));
        const float rx = 1.0f - 2.0f * (q[1] * q[1] + q[2] * q[2]);
        const float ry = 2.0f * (q[0] * q[1] - q[3] * q[2]);
        const float rz = 2.0f * (q[0] * q[2] + q[3] * q[1]);
        const float d = -ActiveConfig().ipd_metres() * 0.5f;
        auto* pos = reinterpret_cast<float*>(const_cast<std::uint8_t*>(entry) + hooks::kOffsetSpatialPos);
        float saved[3];
        std::memcpy(saved, pos, sizeof(saved));
        pos[0] = saved[0] + d * rx;
        pos[1] = saved[1] + d * ry;
        pos[2] = saved[2] + d * rz;
        const std::uintptr_t r = g_orig_scene_traverse(arg1, arg2, camera, arg4, render_view);
        std::memcpy(pos, saved, sizeof(saved));
        return r;
    }
    if (t_two_pass == 2 && ret == g_ret_scene_traverse && GateStage() >= 6U) {
        // The normal pass: either run it (and keep its 0x18-byte result for later) or, with skip_normal_scene,
        // skip its scene traversal and hand back the last result.
        static std::uint8_t s_last_rect[0x18];
        static bool s_have_rect = false;
        if (ActiveConfig().skip_normal_scene && ActiveConfig().normal_lift_m != 0.0f && camera != nullptr &&
            g_spatial_table != nullptr && *g_spatial_table != nullptr) {
            // Instead of skipping it, run the normal pass with its camera lifted far above the level (world z is
            // up): the traversal then finds nothing to draw, and draws made outside it (the wavy bands seen with
            // the skip) use this far view too. Restored after the pass.
            const auto idx = static_cast<std::int64_t>(Rd<std::int32_t>(reinterpret_cast<std::uintptr_t>(camera) +
                                                                        hooks::kOffsetCameraSpatialIndex));
            auto* pos = reinterpret_cast<float*>(const_cast<std::uint8_t*>(*g_spatial_table + idx * 64) +
                                                 hooks::kOffsetSpatialPos);
            const float saved_z = pos[2];
            pos[2] = saved_z + ActiveConfig().normal_lift_m;
            const std::uintptr_t r = g_orig_scene_traverse(arg1, arg2, camera, arg4, render_view);
            pos[2] = saved_z;
            return r;
        }
        if (ActiveConfig().skip_normal_scene && ActiveConfig().skip_rect_zero && arg1 != nullptr) {
            // The scene view setup's own "nothing to draw" path returns a zeroed 0x18-byte result (row 29).
            std::memset(arg1, 0, sizeof(s_last_rect));
            return reinterpret_cast<std::uintptr_t>(arg1);
        }
        if (ActiveConfig().skip_normal_scene && s_have_rect && arg1 != nullptr) {
            std::memcpy(arg1, s_last_rect, sizeof(s_last_rect));
            return reinterpret_cast<std::uintptr_t>(arg1);
        }
        const std::uintptr_t r = g_orig_scene_traverse(arg1, arg2, camera, arg4, render_view);
        if (r != 0) {
            std::memcpy(s_last_rect, reinterpret_cast<const void*>(r), sizeof(s_last_rect));
            s_have_rect = true;
        }
        return r;
    }
    if (t_scene_setup_ours && ret == g_ret_scene_traverse && render_view != nullptr) {
        __try {
            BindViewToSwapChain(render_view);
            static std::atomic<std::uint32_t> s_logs{0};
            if (s_logs.fetch_add(1, std::memory_order_relaxed) < 2U) {
                const auto v = reinterpret_cast<std::uintptr_t>(render_view);
                Log("gate: traversal pre-hook view=%p after bind: dest=%p %ux%u views=%u",
                    render_view, Rd<void*>(v + hooks::kOffsetRenderViewDestRtv),
                    Rd<std::uint32_t>(v + hooks::kOffsetRenderViewWidth),
                    Rd<std::uint32_t>(v + hooks::kOffsetRenderViewHeight),
                    Rd<std::uint32_t>(v + hooks::kOffsetRenderViewViewCount));
            }
            if (camera != nullptr) {
                auto* f = static_cast<std::uint8_t*>(camera) + hooks::kOffsetCameraStereoFlags;
                *f = static_cast<std::uint8_t>(*f | 2U);
            }
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            Log("gate: scene view bind faulted");
        }
    }
    const bool traced = t_scene_setup_ours;
    const std::uintptr_t r = g_orig_scene_traverse(arg1, arg2, camera, arg4, render_view);
    if (traced) Trace("scene traversal returned");
    return r;
}

void LogMatrix(const char* name, std::uintptr_t m) noexcept {
    float f[16];
    std::memcpy(f, reinterpret_cast<const void*>(m), sizeof(f));
    Log("gate:   %s [%.3f %.3f %.3f %.3f | %.3f %.3f %.3f %.3f | %.3f %.3f %.3f %.3f | %.3f %.3f %.3f %.3f]", name,
        f[0], f[1], f[2], f[3], f[4], f[5], f[6], f[7], f[8], f[9], f[10], f[11], f[12], f[13], f[14], f[15]);
}

void LogViewMatrices(std::uintptr_t v, const char* when) noexcept {
    Log("gate: view %p matrices (%s), views=%u", reinterpret_cast<void*>(v), when,
        Rd<std::uint32_t>(v + hooks::kOffsetRenderViewViewCount));
    LogMatrix("world0", v + hooks::kOffsetRenderViewWorldEye0);
    LogMatrix("world1", v + hooks::kOffsetRenderViewWorldEye1);
    LogMatrix("m_e70 ", v + hooks::kOffsetRenderViewMatE70);
    LogMatrix("m_eb0 ", v + hooks::kOffsetRenderViewMatEb0);
    LogMatrix("view0 ", v + hooks::kOffsetRenderViewViewEye0);
    LogMatrix("view1 ", v + hooks::kOffsetRenderViewViewEye1);
    LogMatrix("m_f70 ", v + hooks::kOffsetRenderViewMatF70);
    LogMatrix("m_fb0 ", v + hooks::kOffsetRenderViewMatFb0);
    LogMatrix("proj0 ", v + hooks::kOffsetRenderViewProjEye0);
    LogMatrix("proj1 ", v + hooks::kOffsetRenderViewProjEye1);
}

// Smoke test only: move eye 1 sideways by `d` metres (row-vector layout: row 0 = right, row 3 = position).
void ShiftEye1(std::uintptr_t v, float d) noexcept {
    float w[16];
    float vm[16];
    std::memcpy(w, reinterpret_cast<const void*>(v + hooks::kOffsetRenderViewWorldEye1), sizeof(w));
    std::memcpy(vm, reinterpret_cast<const void*>(v + hooks::kOffsetRenderViewViewEye1), sizeof(vm));
    w[12] += d * w[0];
    w[13] += d * w[1];
    w[14] += d * w[2];
    vm[12] -= d;
    std::memcpy(reinterpret_cast<void*>(v + hooks::kOffsetRenderViewWorldEye1), w, sizeof(w));
    std::memcpy(reinterpret_cast<void*>(v + hooks::kOffsetRenderViewViewEye1), vm, sizeof(vm));
}

std::uintptr_t __fastcall HookedViewCbBuild(void* render_view, void* arg2, void* arg3, void* arg4) {
    const auto ret = reinterpret_cast<std::uintptr_t>(_ReturnAddress());
    if (t_two_pass == 1 && GateStage() >= 6U && render_view != nullptr && render_view == t_pass_view &&
        g_proj_logs.fetch_add(1, std::memory_order_relaxed) < 12U) {
        // Read only. Live 2026-12-16: patching m20 here (or at camera +0x30) does not move the image: the pass
        // rebuilds its constants about ten times per traversal (several callers), m20/m21 carry the
        // temporal jitter, and the temporal upscale takes the jitter back out. Convergence is applied as an image
        // shift in the Present composite instead (StereoConvergenceShiftPx).
        const auto* p = reinterpret_cast<const float*>(static_cast<std::uint8_t*>(render_view) + hooks::kOffsetRenderViewProjEye0);
        Log("stereo: CB build eye %d caller=base+%llx view proj m00=%.4f m11=%.4f m20=%.5f m21=%.5f", t_eye,
            static_cast<unsigned long long>(ret - g_exe_base), p[0], p[5], p[8], p[9]);
    }
    if (render_view != nullptr && ret == g_ret_cb_build && g_gates_on.load(std::memory_order_acquire) &&
        GateStage() >= 2U) {
        __try {
            const auto v = reinterpret_cast<std::uintptr_t>(render_view);
            if (g_cb_debug_logs.fetch_add(1, std::memory_order_relaxed) < 6U) {
                Log("gate: CB build view=%p (bound view=%p) views=%u dest=%p cam0 flags=%02x",
                    render_view, g_bound_view.load(), Rd<std::uint32_t>(v + hooks::kOffsetRenderViewViewCount),
                    Rd<void*>(v + hooks::kOffsetRenderViewDestRtv),
                    g_cam0.load() != nullptr ? Rd<std::uint8_t>(reinterpret_cast<std::uintptr_t>(g_cam0.load()) +
                                                                hooks::kOffsetCameraStereoFlags)
                                             : 0U);
            }
            if (Rd<std::uint32_t>(v + hooks::kOffsetRenderViewViewCount) > 1U) {
                g_cb_stereo.fetch_add(1, std::memory_order_relaxed);
                const bool first = !g_matrices_logged;
                if (first) LogViewMatrices(v, "engine");
                if (GateStage() >= 3U) {
                    ShiftEye1(v, ActiveConfig().smoke_shift_m);
                    if (first) LogViewMatrices(v, "after eye-1 shift");
                }
                g_matrices_logged = true;
            } else {
                g_cb_mono.fetch_add(1, std::memory_order_relaxed);
            }
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            Log("gate: view CB hook read faulted");
        }
    }
    const std::uintptr_t r = g_orig_view_cb_build(render_view, arg2, arg3, arg4);
    Trace("view CB build returned");
    return r;
}

// RenderViewports builds the view constants (eye 0 and eye 1) here, before the scene view setup sets the view count:
// set the view count to the swapchain slice count and the camera's stereo bit first.
std::uintptr_t __fastcall HookedViewMatrices(void* render_view, void* camera, void* arg3, void* arg4) {
    const auto ret = reinterpret_cast<std::uintptr_t>(_ReturnAddress());
    if (render_view != nullptr && g_gates_on.load(std::memory_order_acquire) && GateStage() >= 2U) {
        __try {
            const auto v = reinterpret_cast<std::uintptr_t>(render_view);
            if (g_vm_debug_logs.fetch_add(1, std::memory_order_relaxed) < 6U) {
                Log("gate: view matrices caller=base+%llx view=%p cam=%p views=%u dest=%p",
                    static_cast<unsigned long long>(ret - g_exe_base), render_view, camera,
                    Rd<std::uint32_t>(v + hooks::kOffsetRenderViewViewCount),
                    Rd<void*>(v + hooks::kOffsetRenderViewDestRtv));
            }
            if (ret == g_ret_view_matrices_rv && camera != nullptr) {
                auto* f = static_cast<std::uint8_t*>(camera) + hooks::kOffsetCameraStereoFlags;
                *f = static_cast<std::uint8_t>(*f | 2U);
                g_vm_stereo_preset.fetch_add(1, std::memory_order_relaxed);
            }
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            Log("gate: view matrices pre-hook faulted");
        }
    }
    return g_orig_view_matrices(render_view, camera, arg3, arg4);
}

std::uintptr_t __fastcall HookedFrameGraphExecute(void* a1, void* a2, void* a3, void* a4) {
    Trace("frame graph execute entry");
    const std::uintptr_t r = g_orig_frame_graph_execute(a1, a2, a3, a4);
    Trace("frame graph execute returned");
    return r;
}

std::uintptr_t __fastcall HookedFrameGraphStep2(void* a1, void* a2, void* a3, void* a4) {
    Trace("frame graph step 2 (0xe1d180) entry");
    const std::uintptr_t r = g_orig_frame_graph_step2(a1, a2, a3, a4);
    Trace("frame graph step 2 (0xe1d180) returned");
    return r;
}

std::uintptr_t __fastcall HookedRenderMirror(void* vr, void* ctx, void* rtv, std::uint64_t flag, std::uint64_t a5) {
    Trace("RenderMirrorTexture entry");
    if (g_create_log_on.exchange(false)) Log("gate: create log off at RenderMirrorTexture");
    const std::uintptr_t r = g_orig_render_mirror(vr, ctx, rtv, flag, a5);
    Trace("RenderMirrorTexture returned");
    return r;
}

// mov r8, [rsp]; mov r9, r14; mov rax, imm64; jmp rax
void* BuildSlot33Stub() noexcept {
    auto* mem = static_cast<std::uint8_t*>(
        VirtualAlloc(nullptr, 64, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE));
    if (mem == nullptr) return nullptr;
    const std::uint8_t head[] = {0x4C, 0x8B, 0x04, 0x24, 0x4D, 0x8B, 0xCE, 0x48, 0xB8};
    std::memcpy(mem, head, sizeof(head));
    const auto impl = reinterpret_cast<std::uint64_t>(&VrSlot33Impl);
    std::memcpy(mem + sizeof(head), &impl, sizeof(impl));
    mem[sizeof(head) + 8] = 0xFF;
    mem[sizeof(head) + 9] = 0xE0;
    FlushInstructionCache(GetCurrentProcess(), mem, 64);
    return mem;
}

[[nodiscard]] bool CallTargets(std::uintptr_t ret, std::uintptr_t target) noexcept {
    const auto* p = reinterpret_cast<const std::uint8_t*>(ret - 5);
    if (p[0] != 0xE8U) return false;
    std::int32_t rel = 0;
    std::memcpy(&rel, p + 1, sizeof(rel));
    return ret + static_cast<std::intptr_t>(rel) == target;
}

[[nodiscard]] std::uintptr_t RipTarget(std::uintptr_t insn, std::size_t disp_off, std::size_t len) noexcept {
    std::int32_t rel = 0;
    std::memcpy(&rel, reinterpret_cast<const void*>(insn + disp_off), sizeof(rel));
    return insn + len + static_cast<std::intptr_t>(rel);
}

// Crash finder for the gate steps: logs the first few access violations / fatal exceptions with the
// faulting address, registers and the exe return addresses found on the stack.
std::atomic<std::uint32_t> g_veh_logs{0};
constexpr unsigned long MS_VC_EXCEPTION_THREAD_NAME = 1080890248UL;  // the documented SetThreadName code

using TerminateProcessFn = BOOL(WINAPI*)(HANDLE process, UINT exit_code);
using ExitProcessFn = void(WINAPI*)(UINT exit_code);
TerminateProcessFn g_orig_terminate_process = nullptr;
ExitProcessFn g_orig_exit_process = nullptr;

BOOL WINAPI HookedTerminateProcess(HANDLE process, UINT exit_code);
void WINAPI HookedExitProcess(UINT exit_code);

void LogExitCaller(const char* what, UINT exit_code, std::uintptr_t ret) noexcept {
    HMODULE caller_mod = nullptr;
    wchar_t name[MAX_PATH]{};
    GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                       reinterpret_cast<LPCWSTR>(ret), &caller_mod);
    if (caller_mod != nullptr) GetModuleFileNameW(caller_mod, name, MAX_PATH);
    Log("exit: %s(code=%u) called from %p (%ls +%llx) thread=%lu", what, exit_code, reinterpret_cast<void*>(ret), name,
        static_cast<unsigned long long>(ret - reinterpret_cast<std::uintptr_t>(caller_mod)), GetCurrentThreadId());
    char buf[600];
    int n = 0;
    int found = 0;
    const auto* sp = reinterpret_cast<const std::uintptr_t*>(&name[0]);
    __try {
        for (int i = 0; i < 8192 && found < 20; ++i) {
            const std::uintptr_t v = sp[i];
            if (v >= g_exe_base + hooks::kCheckedTextRva && v < g_exe_base + hooks::kCheckedTextRva + hooks::kCheckedTextSize) {
                n += std::snprintf(buf + n, sizeof(buf) - n, " %llx", static_cast<unsigned long long>(v - g_exe_base));
                ++found;
            }
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
    }
    if (found > 0) Log("exit: exe values on stack:%s", buf);
}

void HookExitInAllModules() noexcept {
    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, GetCurrentProcessId());
    if (snap == INVALID_HANDLE_VALUE) return;
    MODULEENTRY32W me{};
    me.dwSize = sizeof(me);
    int hooked = 0;
    const char* const dlls[] = {"KERNEL32.dll", "api-ms-win-core-processthreads-l1-1-0.dll",
                                "api-ms-win-core-processthreads-l1-1-1.dll", "KERNELBASE.dll"};
    for (BOOL ok = Module32FirstW(snap, &me); ok; ok = Module32NextW(snap, &me)) {
        for (const char* dll : dlls) {
            void* orig = nullptr;
            if (detour::HookModuleIat(me.hModule, dll, "TerminateProcess",
                                      reinterpret_cast<void*>(&HookedTerminateProcess), &orig)) {
                if (g_orig_terminate_process == nullptr) g_orig_terminate_process = reinterpret_cast<TerminateProcessFn>(orig);
                ++hooked;
            }
            orig = nullptr;
            if (detour::HookModuleIat(me.hModule, dll, "ExitProcess",
                                      reinterpret_cast<void*>(&HookedExitProcess), &orig)) {
                if (g_orig_exit_process == nullptr) g_orig_exit_process = reinterpret_cast<ExitProcessFn>(orig);
                ++hooked;
            }
        }
    }
    CloseHandle(snap);
    Log("gate: exit hooks in %d import tables", hooked);
}

BOOL WINAPI HookedTerminateProcess(HANDLE process, UINT exit_code) {
    LogExitCaller("TerminateProcess", exit_code, reinterpret_cast<std::uintptr_t>(_ReturnAddress()));
    return g_orig_terminate_process(process, exit_code);
}

void WINAPI HookedExitProcess(UINT exit_code) {
    LogExitCaller("ExitProcess", exit_code, reinterpret_cast<std::uintptr_t>(_ReturnAddress()));
    g_orig_exit_process(exit_code);
}
LONG CALLBACK GateCrashLogger(EXCEPTION_POINTERS* info) {
    const DWORD code = info->ExceptionRecord->ExceptionCode;
    // Skip the benign ones: debug strings, thread names, breakpoints.
    if (code == DBG_PRINTEXCEPTION_C || code == DBG_PRINTEXCEPTION_WIDE_C ||
        code == static_cast<DWORD>(MS_VC_EXCEPTION_THREAD_NAME)) {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    if (code == EXCEPTION_BREAKPOINT) {
        const std::uintptr_t rip = info->ContextRecord->Rip;
        if (rip < g_exe_base + hooks::kCheckedTextRva ||
            rip >= g_exe_base + hooks::kCheckedTextRva + hooks::kCheckedTextSize) {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        if (rip - g_exe_base == hooks::kRvaRtLayoutAssert) {
            // Render-target layout lookup failed: r9 = key (7 bits per slot: depth format, then RT0..RT7 formats),
            // r11 = the bound-target state (RTV views at +0x20..+0x58, DSV view at +0x60; view word +0x10 = format).
            const CONTEXT* c = info->ContextRecord;
            Log("crash: render-target layout assert key=%llx (depth fmt=%llu rt0=%llu rt1=%llu rt2=%llu rt3=%llu)",
                c->R9, c->R9 & 127ULL, (c->R9 >> 7) & 127ULL, (c->R9 >> 14) & 127ULL, (c->R9 >> 21) & 127ULL,
                (c->R9 >> 28) & 127ULL);
            __try {
                for (int i = 0; i < 9; ++i) {
                    const auto v = Rd<std::uintptr_t>(c->R11 + 0x20 + static_cast<std::uintptr_t>(i) * 8);
                    if (v == 0) continue;
                    const auto tex = Rd<std::uintptr_t>(v + hooks::kOffsetViewTexture);
                    Log("crash:   slot %d view=%p fmt=%u tex=%p %ux%u arr=%u", i, reinterpret_cast<void*>(v),
                        Rd<std::uint16_t>(v + 0x10), reinterpret_cast<void*>(tex),
                        tex != 0 ? Rd<std::uint32_t>(tex + hooks::kOffsetTextureWidth) : 0U,
                        tex != 0 ? Rd<std::uint32_t>(tex + hooks::kOffsetTextureHeight) : 0U,
                        tex != 0 ? static_cast<unsigned>(Rd<std::uint16_t>(tex + hooks::kOffsetTextureArraySize)) : 0U);
                }
            } __except (EXCEPTION_EXECUTE_HANDLER) {
            }
        }
    }
    if (g_veh_logs.fetch_add(1, std::memory_order_relaxed) >= 16U) return EXCEPTION_CONTINUE_SEARCH;
    const CONTEXT* c = info->ContextRecord;
    const auto in_exe = [](std::uintptr_t a) {
        return a >= g_exe_base + hooks::kCheckedTextRva &&
               a < g_exe_base + hooks::kCheckedTextRva + hooks::kCheckedTextSize;
    };
    Log("crash: code=%08lx rip=%p (exe+%llx) fault_addr=%p write=%llu", code, reinterpret_cast<void*>(c->Rip),
        in_exe(c->Rip) ? static_cast<unsigned long long>(c->Rip - g_exe_base) : 0ULL,
        info->ExceptionRecord->NumberParameters >= 2 ? reinterpret_cast<void*>(info->ExceptionRecord->ExceptionInformation[1]) : nullptr,
        info->ExceptionRecord->NumberParameters >= 1 ? static_cast<unsigned long long>(info->ExceptionRecord->ExceptionInformation[0]) : 0ULL);
    Log("crash: rax=%llx rbx=%llx rcx=%llx rdx=%llx rsi=%llx rdi=%llx rbp=%llx rsp=%llx",
        c->Rax, c->Rbx, c->Rcx, c->Rdx, c->Rsi, c->Rdi, c->Rbp, c->Rsp);
    Log("crash: r8=%llx r9=%llx r10=%llx r11=%llx r12=%llx r13=%llx r14=%llx r15=%llx",
        c->R8, c->R9, c->R10, c->R11, c->R12, c->R13, c->R14, c->R15);
    __try {
        char buf[512];
        int n = 0;
        const auto* sp = reinterpret_cast<const std::uintptr_t*>(c->Rsp);
        int found = 0;
        for (int i = 0; i < 2048 && found < 14; ++i) {
            if (in_exe(sp[i])) {
                n += std::snprintf(buf + n, sizeof(buf) - n, " %llx", static_cast<unsigned long long>(sp[i] - g_exe_base));
                ++found;
            }
        }
        Log("crash: exe values on stack:%s", found > 0 ? buf : " none");
    } __except (EXCEPTION_EXECUTE_HANDLER) {
    }
    return EXCEPTION_CONTINUE_SEARCH;
}

LONG WINAPI GateUnhandledFilter(EXCEPTION_POINTERS* info) {
    Log("crash: unhandled-exception filter reached code=%08lx rip=%p",
        info->ExceptionRecord->ExceptionCode, reinterpret_cast<void*>(info->ContextRecord->Rip));
    return EXCEPTION_CONTINUE_SEARCH;
}

struct GateHooks {
    hooks::ResolvedHook viewports, cam_check, trap, scene_setup, cb_build, subframe, eye1_gate, slot33, view_matrices,
        scene_traverse, frame_graph_execute, render_mirror, frame_graph_step2, camera_world;
};
GateHooks g_gate{};

// Resolves the gate sites (each pattern once in .text) and the return addresses / globals they give.
[[nodiscard]] bool ResolveGateSites(const hooks::ImageView& img) {
    g_exe_base = reinterpret_cast<std::uintptr_t>(img.image_base);
    if (!(ResolveAndLog(img, hooks::kSpecRenderViewports, g_gate.viewports) &&
          ResolveAndLog(img, hooks::kSpecRvStereoCamCheck, g_gate.cam_check) &&
          ResolveAndLog(img, hooks::kSpecRvDeviceTypeTrap, g_gate.trap) &&
          ResolveAndLog(img, hooks::kSpecSceneViewSetup, g_gate.scene_setup) &&
          ResolveAndLog(img, hooks::kSpecViewCbBuild, g_gate.cb_build) &&
          ResolveAndLog(img, hooks::kSpecSubFrameCountRead, g_gate.subframe) &&
          ResolveAndLog(img, hooks::kSpecEye1ViewGate, g_gate.eye1_gate) &&
          ResolveAndLog(img, hooks::kSpecVrSlot33, g_gate.slot33) &&
          ResolveAndLog(img, hooks::kSpecViewMatrices, g_gate.view_matrices) &&
          ResolveAndLog(img, hooks::kSpecSceneTraverse, g_gate.scene_traverse) &&
          ResolveAndLog(img, hooks::kSpecFrameGraphExecute, g_gate.frame_graph_execute) &&
          ResolveAndLog(img, hooks::kSpecRenderMirrorTexture, g_gate.render_mirror) &&
          ResolveAndLog(img, hooks::kSpecFrameGraphStep2, g_gate.frame_graph_step2) &&
          ResolveAndLog(img, hooks::kSpecCameraWorldTransform, g_gate.camera_world))) {
        return false;
    }
    g_ret_slot33_first = g_gate.cam_check.address + (hooks::kRvaRvSlot33FirstCallRet - hooks::kRvaRvStereoCamCheck);
    g_ret_scene_setup = g_gate.trap.address + (hooks::kRvaRvSceneSetupCallRet - hooks::kRvaRvDeviceTypeTrap);
    g_ret_cb_build = g_gate.eye1_gate.address + (hooks::kRvaViewCbBuildRetInViewMatrices - hooks::kRvaEye1ViewGate);
    const std::uint8_t slot33_call[] = {0xFF, 0x90, 0x08, 0x01, 0x00, 0x00};  // call [rax + slot 33]
    const bool ok_slot33_site = std::memcmp(reinterpret_cast<const void*>(g_ret_slot33_first - 6), slot33_call, 6) == 0;
    const bool ok_scene_call = CallTargets(g_ret_scene_setup, g_gate.scene_setup.address);
    g_ret_view_matrices_rv =
        g_gate.cam_check.address + (hooks::kRvaRvViewMatricesCallRet - hooks::kRvaRvStereoCamCheck);
    const bool ok_cb_call = CallTargets(g_ret_cb_build, g_gate.cb_build.address) &&
                            CallTargets(g_ret_view_matrices_rv, g_gate.view_matrices.address);
    g_ret_scene_traverse =
        g_gate.scene_setup.address + (hooks::kRvaSceneTraverseCallRet - hooks::kRvaSceneViewSetup);
    const bool ok_traverse_call = CallTargets(g_ret_scene_traverse, g_gate.scene_traverse.address);
    const std::uintptr_t subframe = RipTarget(g_gate.subframe.address, 2, 6);
    const std::uintptr_t rd_global = RipTarget(g_gate.eye1_gate.address, 3, 7);
    const bool ok_globals = subframe - g_exe_base == hooks::kRvaSubFrameCountGlobal &&
                            rd_global - g_exe_base == hooks::kRvaRenderDeviceGlobal;
    Log("gate: sites slot33-ret=%d scene-call=%d cb-call=%d globals=%d (subframes=base+%llx rd=base+%llx)",
        ok_slot33_site ? 1 : 0, ok_scene_call ? 1 : 0, ok_cb_call ? 1 : 0, ok_globals ? 1 : 0,
        static_cast<unsigned long long>(subframe - g_exe_base),
        static_cast<unsigned long long>(rd_global - g_exe_base));
    if (!(ok_slot33_site && ok_scene_call && ok_cb_call && ok_traverse_call && ok_globals)) return false;
    g_subframe_count = reinterpret_cast<std::uint32_t*>(subframe);
    const std::uintptr_t spatial = RipTarget(g_gate.camera_world.address + 10, 3, 7);  // mov rax, [rip+disp32]
    if (spatial - g_exe_base != hooks::kRvaSpatialTablePtr) {
        Log("gate: spatial table pointer at base+%llx, expected base+%llx", static_cast<unsigned long long>(spatial - g_exe_base),
            static_cast<unsigned long long>(hooks::kRvaSpatialTablePtr));
        return false;
    }
    g_spatial_table = reinterpret_cast<const std::uint8_t* const*>(spatial);
    g_render_device_global = reinterpret_cast<void* const*>(rd_global);
    g_vr_device_global = reinterpret_cast<void* const*>(g_exe_base + hooks::kRvaVrDeviceGlobal);
    return true;
}

void __fastcall HookedRenderDevicePresent(void* render_device) {
    if (g_install_complete.load(std::memory_order_acquire)) {
        PollGlacierHotkeys();
        InspectAndDriveDummyDevice(render_device);
    }

    const std::uint32_t eye0 = g_cur_eye_calls[0].exchange(0, std::memory_order_acq_rel);
    const std::uint32_t eye1 = g_cur_eye_calls[1].exchange(0, std::memory_order_acq_rel);
    const std::uint32_t other = g_cur_eye_calls[2].exchange(0, std::memory_order_acq_rel);
    g_last_eye_calls[0].store(eye0, std::memory_order_release);
    g_last_eye_calls[1].store(eye1, std::memory_order_release);
    g_eye0_sampled = false;

    const std::uint64_t frame = g_engine_frame.fetch_add(1, std::memory_order_relaxed) + 1;
    if (frame <= 5ULL || (frame % 300ULL) == 0ULL) {
        Log("frame #%llu: stereo3d=%d SRenderCameraData_calls=[eye0:%u eye1:%u aux:%u]",
            static_cast<unsigned long long>(frame),
            IsStereo3DActive() ? 1 : 0,
            eye0,
            eye1,
            other);
        // Read-only gate probe (#294 plan, build 27382578): the renderer gate, the VR device flags and counts.
        void* const dummy = g_captured_dummy.load(std::memory_order_acquire);
        __try {
            const auto* rd = static_cast<const std::uint8_t*>(render_device);
            const auto* vd = static_cast<const std::uint8_t*>(dummy);
            if (vd != nullptr) {
                Log("gates: rd=%p rd+0x4c=%08x | vr=%p +0x1e0 views=%u +0x298 mode=%u +0x2a9=%u +0x2aa=%u +0x2ab=%u +0x2ad=%u "
                    "+0x2ae=%u +0x2af=%u +0x2cc=%08x +0x468=%u +0x780=%u",
                    render_device, *reinterpret_cast<const std::uint32_t*>(rd + 0x4c), dummy,
                    *reinterpret_cast<const std::uint32_t*>(vd + 0x1e0), *reinterpret_cast<const std::uint32_t*>(vd + 0x298),
                    vd[0x2a9], vd[0x2aa], vd[0x2ab], vd[0x2ad], vd[0x2ae], vd[0x2af],
                    *reinterpret_cast<const std::uint32_t*>(vd + 0x2cc), *reinterpret_cast<const std::uint32_t*>(vd + 0x468),
                    vd[0x780]);
            } else {
                Log("gates: rd=%p rd+0x4c=%08x | no VR device captured yet", render_device,
                    *reinterpret_cast<const std::uint32_t*>(rd + 0x4c));
            }
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            Log("gates: read faulted");
        }
    }

    Trace("ZRenderDevice::Present entry");
    g_orig_render_present(render_device);
    Trace("ZRenderDevice::Present returned");
}

void __fastcall HookedCameraDataReceiver(const void* camera_data, std::uint32_t view_index) {
    if (view_index == 0U) {
        g_cur_eye_calls[0].fetch_add(1, std::memory_order_relaxed);
        if (camera_data != nullptr && IsStereo3DActive() && !g_baseline_logged) {
            std::memcpy(
                g_eye0_vec70,
                static_cast<const std::uint8_t*>(camera_data) + hooks::kOffsetCameraVec70,
                sizeof(g_eye0_vec70));
            g_eye0_sampled = true;
        }
    } else if (view_index == 1U) {
        g_cur_eye_calls[1].fetch_add(1, std::memory_order_relaxed);
        if (camera_data != nullptr && g_eye0_sampled && !g_baseline_logged) {
            float eye1_vec70[3]{0.0f, 0.0f, 0.0f};
            float eye1_right[3]{0.0f, 0.0f, 0.0f};
            std::memcpy(
                eye1_vec70,
                static_cast<const std::uint8_t*>(camera_data) + hooks::kOffsetCameraVec70,
                sizeof(eye1_vec70));
            std::memcpy(
                eye1_right,
                static_cast<const std::uint8_t*>(camera_data) + hooks::kOffsetCameraVec90,
                sizeof(eye1_right));
            const float dx = eye1_vec70[0] - g_eye0_vec70[0];
            const float dy = eye1_vec70[1] - g_eye0_vec70[1];
            const float dz = eye1_vec70[2] - g_eye0_vec70[2];
            const float dist = std::sqrt(dx * dx + dy * dy + dz * dz);
            g_baseline_logged = true;
            Log("camera-probe: SRenderCameraData(0xfac760) dual-eye active; |vec70(eye1)-vec70(eye0)|"
                "=%.4f m vec90=(%.3f,%.3f,%.3f)",
                dist,
                eye1_right[0],
                eye1_right[1],
                eye1_right[2]);
        }
    } else {
        g_cur_eye_calls[2].fetch_add(1, std::memory_order_relaxed);
    }

    g_orig_camera_receiver(camera_data, view_index);
}

}  // namespace

void* DebugExtraPassTexture() noexcept {
    return GateStage() >= 4U && GateStage() <= 5U ? g_extra_pass_tex.load(std::memory_order_acquire) : nullptr;
}

std::uint32_t StereoEyePassesPending() noexcept {
    return g_eye_passes.load(std::memory_order_relaxed);
}

std::uint32_t StereoFrameStats(float cam[7]) noexcept {
    AcquireSRWLockShared(&g_frame_stats_lock);
    std::memcpy(cam, g_frame_cam, sizeof(g_frame_cam));
    ReleaseSRWLockShared(&g_frame_stats_lock);
    return g_eye_passes.exchange(0, std::memory_order_relaxed);
}

int StereoConvergenceShiftPx() noexcept {
    // Off-axis shift as an image shift: a point at convergence_m gets zero disparity when each eye's image moves
    // by m00 * (IPD/2) / C in NDC, i.e. that times half the eye width in pixels (right eye right, left eye left).
    const float c = ActiveConfig().convergence_m;
    const float m00 = g_eye_m00.load(std::memory_order_relaxed);
    if (c <= 0.0f || m00 <= 0.0f) return 0;
    const float ndc = m00 * (ActiveConfig().ipd_metres() * 0.5f) / c;
    return static_cast<int>(ndc * static_cast<float>(ActiveConfig().eye_width) * 0.5f + 0.5f);
}

void* StereoEyeTexture(std::uint32_t eye) noexcept {
    return GateStage() >= 6U && eye < 2U ? g_eye_tex[eye].load(std::memory_order_acquire) : nullptr;
}

std::uint32_t LastFrameEyeCameraCount(std::uint32_t eye_idx) noexcept {
    if (eye_idx >= 2U) {
        return 0U;
    }
    return g_last_eye_calls[eye_idx].load(std::memory_order_acquire);
}

void RequestStereoModeToggle() noexcept {
    g_toggle_requested.store(true, std::memory_order_release);
}

void PollGlacierHotkeys() noexcept {
    const bool f8_down = GetAsyncKeyState(VK_F8) < 0;
    if (f8_down && !g_prev_f8_down) {
        Log("hotkey: VK_F8 pressed -> toggling ZRenderVRDeviceDummy stereo3d <-> cinema/flat");
        RequestStereoModeToggle();
    }
    g_prev_f8_down = f8_down;
}

bool InstallWinsockOfflineGuard() noexcept {
    HMODULE exe_mod = GetModuleHandleW(nullptr);
    if (exe_mod == nullptr) {
        return false;
    }
    const bool ok_connect = detour::HookModuleIat(exe_mod,
                                                  "WS2_32.dll",
                                                  "connect",
                                                  reinterpret_cast<void*>(&HookedConnect),
                                                  reinterpret_cast<void**>(&g_orig_connect));
    const bool ok_wsa = detour::HookModuleIat(exe_mod,
                                              "WS2_32.dll",
                                              "WSAConnect",
                                              reinterpret_cast<void*>(&HookedWSAConnect),
                                              reinterpret_cast<void**>(&g_orig_wsaconnect));
    Log("offline-guard: WinSock IAT hooks armed (connect=%d WSAConnect=%d; loopback allowed)",
        ok_connect ? 1 : 0,
        ok_wsa ? 1 : 0);
    return ok_connect || ok_wsa;
}

bool VerifyAndInstallGlacierHooks() noexcept {
    HMODULE exe_mod = GetModuleHandleW(nullptr);
    hooks::ImageView img{};
    if (!BuildExeImageView(exe_mod, img)) {
        Log("ruling-52: REFUSED — unable to locate PE64 .text section on 007FirstLight.exe");
        return false;
    }

    Log("ruling-52: verifying Glacier signatures against .text [rva=0x%zx, size=0x%zx]",
        img.text_rva,
        img.text_size);

    // Strictly verify EVERY required hook descriptor from `docs/hooks/3768760-007-first-light.md`
    // BEFORE modifying a single byte of executable memory (Ruling 52).
    const bool all_verified =
        ResolveAndLog(img, hooks::kSpecDummyVtableStore, g_resolved.dummy_vtable) &&
        ResolveAndLog(img, hooks::kSpecDummyActivate, g_resolved.dummy_activate) &&
        ResolveAndLog(img, hooks::kSpecDummyDeactivate, g_resolved.dummy_deactivate) &&
        ResolveAndLog(img, hooks::kSpecDummySetMode, g_resolved.dummy_set_mode) &&
        ResolveAndLog(img, hooks::kSpecDummyGetMode, g_resolved.dummy_get_mode) &&
        ResolveAndLog(img, hooks::kSpecDummyGetIpd, g_resolved.dummy_get_ipd) &&
        ResolveAndLog(img, hooks::kSpecDummyIsHmdPresent, g_resolved.dummy_is_hmd_present) &&
        ResolveAndLog(img, hooks::kSpecDummyCtor, g_resolved.dummy_ctor) &&
        ResolveAndLog(img, hooks::kSpecRenderDeviceGetDummy, g_resolved.render_device_get_dummy) &&
        ResolveAndLog(img, hooks::kSpecGetApplicationOptionBool, g_resolved.get_app_option_bool) &&
        ResolveAndLog(img, hooks::kSpecRenderDevicePresent, g_resolved.render_device_present) &&
        ResolveAndLog(img, hooks::kSpecCameraDataReceiver, g_resolved.camera_data_receiver);

    if (!all_verified) {
        return false;
    }

    if (!detour::InstallInline(reinterpret_cast<void*>(g_resolved.get_app_option_bool.address),
                               reinterpret_cast<void*>(&HookedGetApplicationOptionBool),
                               reinterpret_cast<void**>(&g_orig_get_option_bool))) {
        Log("detour: failed to hook GetApplicationOptionBool; rolling back to flat");
        detour::Shutdown();
        return false;
    }

    if (!detour::InstallInline(reinterpret_cast<void*>(g_resolved.camera_data_receiver.address),
                               reinterpret_cast<void*>(&HookedCameraDataReceiver),
                               reinterpret_cast<void**>(&g_orig_camera_receiver))) {
        Log("detour: failed to hook SRenderCameraData receiver; rolling back to flat");
        detour::Shutdown();
        return false;
    }

    if (!detour::InstallInline(reinterpret_cast<void*>(g_resolved.render_device_present.address),
                               reinterpret_cast<void*>(&HookedRenderDevicePresent),
                               reinterpret_cast<void**>(&g_orig_render_present))) {
        Log("detour: failed to hook ZRenderDevice::Present; rolling back to flat");
        detour::Shutdown();
        return false;
    }

    // Stereo gate hooks (#294 live gates step). RenderViewports is hooked at every stage (stage 0 only logs);
    // the scene view setup, CB builder and slot 33 only from stage 2.
    const std::uint32_t stage = GateStage();
    const bool gate_sites = ResolveGateSites(img);
    if (!gate_sites) {
        Log("gate: gate sites not verified; gate steps disabled (stage %u ignored)", stage);
    } else {
        bool ok = detour::InstallInline(reinterpret_cast<void*>(g_gate.viewports.address),
                                        reinterpret_cast<void*>(&HookedRenderViewports),
                                        reinterpret_cast<void**>(&g_orig_render_viewports));
        if (ok && stage >= 2U) {
            ok = detour::InstallInline(reinterpret_cast<void*>(g_gate.scene_setup.address),
                                       reinterpret_cast<void*>(&HookedSceneViewSetup),
                                       reinterpret_cast<void**>(&g_orig_scene_view_setup)) &&
                 detour::InstallInline(reinterpret_cast<void*>(g_gate.cb_build.address),
                                       reinterpret_cast<void*>(&HookedViewCbBuild),
                                       reinterpret_cast<void**>(&g_orig_view_cb_build)) &&
                 detour::InstallInline(reinterpret_cast<void*>(g_gate.view_matrices.address),
                                       reinterpret_cast<void*>(&HookedViewMatrices),
                                       reinterpret_cast<void**>(&g_orig_view_matrices)) &&
                 detour::InstallInline(reinterpret_cast<void*>(g_gate.scene_traverse.address),
                                       reinterpret_cast<void*>(&HookedSceneTraverse),
                                       reinterpret_cast<void**>(&g_orig_scene_traverse)) &&
                 detour::InstallInline(reinterpret_cast<void*>(g_gate.frame_graph_execute.address),
                                       reinterpret_cast<void*>(&HookedFrameGraphExecute),
                                       reinterpret_cast<void**>(&g_orig_frame_graph_execute)) &&
                 detour::InstallInline(reinterpret_cast<void*>(g_gate.frame_graph_step2.address),
                                       reinterpret_cast<void*>(&HookedFrameGraphStep2),
                                       reinterpret_cast<void**>(&g_orig_frame_graph_step2)) &&
                 detour::InstallInline(reinterpret_cast<void*>(g_gate.render_mirror.address),
                                       reinterpret_cast<void*>(&HookedRenderMirror),
                                       reinterpret_cast<void**>(&g_orig_render_mirror));
        }
        if (!ok) {
            Log("detour: failed to hook a stereo gate site; rolling back to flat");
            detour::Shutdown();
            return false;
        }
        if (stage >= 1U) {
            AddVectoredExceptionHandler(1, &GateCrashLogger);  // first in the chain
            SetUnhandledExceptionFilter(&GateUnhandledFilter);
            HookExitInAllModules();
        }
        Log("gate: stage %u hooks in (RenderViewports%s)", stage,
            stage >= 2U ? ", scene view setup, scene traversal, view CB builder, view matrices" : "");
    }

    // Vtable capture hooks go in last, after every inline hook succeeded, so no later failure can leave them behind.
    if (g_resolved.dummy_vtable.ok()) {
        auto** vtable = reinterpret_cast<void**>(g_resolved.dummy_vtable.address);
        const bool ok13 = HookDummyVtableSlot(
            vtable, 13, reinterpret_cast<void*>(&HookedDummySlot13),
            reinterpret_cast<void**>(&g_orig_dummy_slot13));
        const bool ok14 = HookDummyVtableSlot(
            vtable, 14, reinterpret_cast<void*>(&HookedDummySlot14),
            reinterpret_cast<void**>(&g_orig_dummy_slot14));
        const bool ok61 = HookDummyVtableSlot(
            vtable, 61, reinterpret_cast<void*>(&HookedDummySlot61),
            reinterpret_cast<void**>(&g_orig_dummy_slot61));
        bool ok33 = true;
        if (gate_sites && stage >= 2U) {
            void* const stub = BuildSlot33Stub();
            ok33 = stub != nullptr &&
                   reinterpret_cast<std::uintptr_t>(vtable[hooks::kVtableSlotRenderCameraNode]) == g_gate.slot33.address &&
                   HookDummyVtableSlot(vtable, hooks::kVtableSlotRenderCameraNode, stub,
                                       reinterpret_cast<void**>(&g_orig_vr_slot33));
        }
        bool ok_sc = true;
        if (GateStage() >= 6U) {
            auto** sc_vtable = reinterpret_cast<void**>(g_exe_base + hooks::kRvaDummySwapChainVtable);
            ok_sc = reinterpret_cast<std::uintptr_t>(sc_vtable[hooks::kVtableSlotSwapChainSetDesc]) ==
                        g_exe_base + hooks::kRvaSwapChainSetDesc &&
                    HookDummyVtableSlot(sc_vtable, hooks::kVtableSlotSwapChainSetDesc,
                                        reinterpret_cast<void*>(&HookedSwapChainSetDesc),
                                        reinterpret_cast<void**>(&g_orig_sc_set_desc));
            Log("stereo: ZDummySwapChain desc hook=%d", ok_sc ? 1 : 0);
        }
        ok33 = ok33 && ok_sc;
        Log("detour: ZRenderVRDeviceDummy vtable capture hooks [13=%d 14=%d 61=%d 33=%d]",
            ok13 ? 1 : 0, ok14 ? 1 : 0, ok61 ? 1 : 0, (gate_sites && stage >= 2U) ? (ok33 ? 1 : 0) : -1);
        if (!(ok13 && ok14 && ok61 && ok33)) {
            // Roll the whole install back: vtable slots, inline hooks and captured state.
            const bool restored = RestoreDummyVtableHooks();
            detour::Shutdown();
            g_captured_dummy.store(nullptr, std::memory_order_release);
            g_desired_stereo3d.store(false, std::memory_order_release);
            Log("detour: a ZRenderVRDeviceDummy vtable slot could not be patched; rolled back to flat (slots restored=%d)",
                restored ? 1 : 0);
            if (!restored) PinThisModule();
            return false;
        }
        // A patched vtable points into this DLL: keep the DLL loaded for the life of the process.
        PinThisModule();
    }

    g_install_complete.store(true, std::memory_order_release);
    Log("ruling-52: all 11 Glacier hook specs verified and 3 inline hooks installed cleanly");
    return true;
}

}  // namespace glaciersbs
