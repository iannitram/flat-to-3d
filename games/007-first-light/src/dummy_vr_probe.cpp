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
 *   `007FirstLight.exe` (v1.4.0.0, Steam build `27297822`) RVAs, struct offsets, and unique
 *   `.text` masked byte signatures.
 */

#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>

#include <atomic>
#include <cmath>
#include <cstdint>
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
        // Row 7: set HMD-present gate byte `+0x780 = 1` and `view_count (+0x1e0) = 2` before
        // calling `Activate` (slot 44) so it allocates dual 1920x1080 eye surfaces.
        WriteField<std::uint8_t>(dummy, hooks::kOffsetDummyHmdPresentByte, 1U);
        WriteField<std::uint32_t>(dummy, hooks::kOffsetDummyViewCount, 2U);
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
            (active_byte == 1U && view_count == 2U && mode_val == hooks::kGlacierVrModeStereo3D);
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
        WriteField<std::uint32_t>(dummy, hooks::kOffsetDummyViewCount, 1U);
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
        WriteField<std::uint32_t>(mut, hooks::kOffsetDummyViewCount, 2U);
    }
    return g_orig_dummy_slot61 != nullptr ? g_orig_dummy_slot61(dummy) : 0U;
}

bool WriteVtableSlot(void** entry, void* value) noexcept {
    DWORD old_protect = 0;
    if (VirtualProtect(entry, sizeof(void*), PAGE_READWRITE, &old_protect) == FALSE) return false;
    *entry = value;
    DWORD unused = 0;
    VirtualProtect(entry, sizeof(void*), old_protect, &unused);
    return true;
}

VtablePatchSet<4> g_vtable_patches;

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
        // Read-only gate probe (#294 plan, build 27297822): the renderer gate, the VR device flags and counts.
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

    g_orig_render_present(render_device);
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
            Log("camera-probe: SRenderCameraData(0xfac130) dual-eye active; |vec70(eye1)-vec70(eye0)|"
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
        Log("detour: ZRenderVRDeviceDummy vtable capture hooks [13=%d 14=%d 61=%d]",
            ok13 ? 1 : 0, ok14 ? 1 : 0, ok61 ? 1 : 0);
        if (!(ok13 && ok14 && ok61)) {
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
