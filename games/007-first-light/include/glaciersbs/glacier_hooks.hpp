/**
 * @file glacier_hooks.hpp
 * @brief Ruling-52 verified hook descriptors, `ZRenderVRDeviceDummy` vtable/field offsets,
 *        and RVA-first + unique `.text` masked byte-pattern resolver for *007 First Light*
 *        (`steam:3768760`, IO Interactive Glacier Engine, Direct3D 12).
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Architectural Credits & Provenance:
 * - **Glacier `Retail/dinput8.dll` pattern-hook design**: Adapted from `OrfeasZ/ZKntSDK`
 *   (GPL-3.0-or-later) and `OrfeasZ/ZHMModSDK` (GPL-3.0) by OrfeasZ & contributors.
 * - **Independent Binary Verification (`FR`, `#288`, Ruling 52)**: Every RVA, struct byte
 *   offset, vtable slot offset, and masked `.text` byte signature in this header comes
 *   strictly from the 17 `verified` rows in `docs/hooks/3768760-007-first-light.md`
 *   on `007FirstLight.exe` v`1.4.0.0` (Steam build `27297822`, `66,098,568` bytes,
 *   SHA-256 `1adc050b41b46e4c8ec7d31d1e48876b03d171853d1b52a77d14bede61a23f25`).
 *   Zero `lead` rows or unverified Hitman 3 peer offsets appear anywhere in active code.
 */

#pragma once

#include <array>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <optional>
#include <string_view>
#include <vector>

namespace glaciersbs::hooks {

/**
 * @brief Target `007FirstLight.exe` binary metadata from `docs/hooks/3768760-007-first-light.md`.
 */
inline constexpr std::string_view kCheckedExeName = "007FirstLight.exe";
inline constexpr std::string_view kCheckedFileVersion = "1.4.0.0";
inline constexpr std::string_view kCheckedSteamBuildId = "27297822";
inline constexpr std::uint64_t kCheckedExeSizeBytes = 66098568ULL;
inline constexpr std::string_view kCheckedExeSha256 =
    "1adc050b41b46e4c8ec7d31d1e48876b03d171853d1b52a77d14bede61a23f25";

/** @brief Expected `.text` section RVA and virtual size on build `27297822`. */
inline constexpr std::size_t kCheckedTextRva = 0x1000;
inline constexpr std::size_t kCheckedTextSize = 0x2bc17fc;

// ---------------------------------------------------------------------------
// Verified RVAs (strictly from `verified` rows in docs/hooks/3768760-007-first-light.md)
// ---------------------------------------------------------------------------

/** @brief Row 1 (verified): `ZRenderVRDeviceDummy` `.rdata` vtable, COL, and RTTI type descriptor. */
inline constexpr std::size_t kRvaDummyVtable = 0x2e79748;
inline constexpr std::size_t kRvaDummyCol = 0x30aebe0;
inline constexpr std::size_t kRvaDummyTypeDesc = 0x3a16268;
inline constexpr std::string_view kDummyRttiName = ".?AVZRenderVRDeviceDummy@@";

/** @brief Row 1b (verified): `ZRenderVRDeviceBase` `.rdata` vtable and COL. */
inline constexpr std::size_t kRvaBaseVtable = 0x2e799b8;
inline constexpr std::size_t kRvaBaseCol = 0x316faa0;
inline constexpr std::string_view kBaseRttiName = ".?AVZRenderVRDeviceBase@@";

/** @brief Row 2 (verified): `ZRenderVRDeviceDummy::Activate` (vtable slot 44, `+0x160`). */
inline constexpr std::size_t kRvaDummyActivate = 0xf123d0;

/** @brief Row 3 (verified): `ZRenderVRDeviceDummy::Deactivate` (vtable slot 45, `+0x168`). */
inline constexpr std::size_t kRvaDummyDeactivate = 0xf12480;

/** @brief Row 4 (verified): `ZRenderVRDeviceDummy::SetMode` (vtable slot 12, `+0x60`). */
inline constexpr std::size_t kRvaDummySetMode = 0xf11090;

/** @brief Row 4 (verified): `ZRenderVRDeviceDummy::GetMode` (vtable slot 13, `+0x68`). */
inline constexpr std::size_t kRvaDummyGetMode = 0xf111b0;

/** @brief Row 2 & Row 4 (verified): `ZRenderVRDeviceDummy::GetViewCount` (vtable slot 14, `+0x70`). */
inline constexpr std::size_t kRvaDummyGetViewCount = 0xf111c0;

/** @brief Row 6 (verified): `ZRenderVRDeviceBase::GetIpd` (vtable slot 7, `+0x38`). */
inline constexpr std::size_t kRvaDummyGetIpd = 0xef99f0;

/** @brief Row 7 (verified): `ZRenderVRDeviceDummy::IsHmdPresent` (vtable slot 61, `+0x1e8`). */
inline constexpr std::size_t kRvaDummyIsHmdPresent = 0xf119d0;

/** @brief Row 9 (verified): `ZRenderDevice::GetVRDeviceDummy` (`mov rax, [rcx + 0x17cc8]; ret`). */
inline constexpr std::size_t kRvaRenderDeviceGetDummy = 0xe9eca0;

/** @brief Row 10 (verified): `ZRenderDevice` start-up creator of `ZRenderVRDeviceDummy`. */
inline constexpr std::size_t kRvaRenderDeviceCreateDummy = 0xe9de6b;

/** @brief Row 11 (verified): `ZRenderVRDeviceDummy` constructor. */
inline constexpr std::size_t kRvaDummyCtor = 0xf117d0;

/** @brief Row 11b (verified): `ZRenderVRDeviceBase` constructor. */
inline constexpr std::size_t kRvaBaseCtor = 0xf0d480;

/** @brief Row 12 (verified): VR device debug status formatter (vtable slot 42, `+0x150`). */
inline constexpr std::size_t kRvaDummyFormatLog = 0xf0e490;

/** @brief Row 13 (verified): `GetApplicationOptionBool(const ZString&, bool)`. */
inline constexpr std::size_t kRvaGetApplicationOptionBool = 0x3ca90;

/** @brief Row 14 (verified): `ZRenderDevice::Present` (engine-level D3D12 frame present). */
inline constexpr std::size_t kRvaRenderDevicePresent = 0xd3d0e0;

/** @brief Row 16 (verified): `SRenderCameraData` per-view camera constant receiver. */
inline constexpr std::size_t kRvaCameraDataReceiver = 0xfac130;

// ---------------------------------------------------------------------------
// Verified Object Field & Vtable Offsets (`docs/hooks/3768760-007-first-light.md`)
// ---------------------------------------------------------------------------

/** @brief Row 9 (verified): `ZRenderVRDeviceDummy*` qword inside `ZRenderDevice` (`+0x17cc8`). */
inline constexpr std::size_t kOffsetRenderDeviceDummyPtr = 0x17cc8;

/** @brief Row 10 (verified): Allocation size of `ZRenderVRDeviceDummy` (`0x790` bytes). */
inline constexpr std::size_t kDummyAllocationSize = 0x790;

/** @brief Row 6 (verified): Primary and secondary IPD floats in metres (`+0x10`, `+0x14`, default `0.0640f`). */
inline constexpr std::size_t kOffsetDummyIpdPrimaryM = 0x10;
inline constexpr std::size_t kOffsetDummyIpdSecondaryM = 0x14;
inline constexpr float kDefaultDummyIpdMetres = 0.0640f;

/** @brief Row 2 (verified): View-count dword (`+0x1e0`: `1` in flat/cinema, `2` in `stereo3d`). */
inline constexpr std::size_t kOffsetDummyViewCount = 0x1e0;

/** @brief Row 5 (verified): Rendering mode dword (`+0x298`: `0 = cinema`, `1 = stereo3d`). */
inline constexpr std::size_t kOffsetDummyMode = 0x298;
inline constexpr std::uint32_t kGlacierVrModeCinema = 0U;
inline constexpr std::uint32_t kGlacierVrModeStereo3D = 1U;

/** @brief Row 8 (verified): Active state byte (`+0x2ae`: set to `1` by `Activate`, `0` by `Deactivate`). */
inline constexpr std::size_t kOffsetDummyActiveByte = 0x2ae;

/** @brief Row 7 (verified): HMD-present gate byte (`+0x780`: must be `1` before calling `Activate`). */
inline constexpr std::size_t kOffsetDummyHmdPresentByte = 0x780;

/** @brief Verified `ZRenderVRDeviceDummy` vtable slot indices and byte offsets (`slot * 8`). */
inline constexpr std::size_t kVtableSlotGetIpd = 7;
inline constexpr std::size_t kVtableOffsetGetIpd = 0x38;

inline constexpr std::size_t kVtableSlotSetMode = 12;
inline constexpr std::size_t kVtableOffsetSetMode = 0x60;

inline constexpr std::size_t kVtableSlotGetMode = 13;
inline constexpr std::size_t kVtableOffsetGetMode = 0x68;

inline constexpr std::size_t kVtableSlotGetViewCount = 14;
inline constexpr std::size_t kVtableOffsetGetViewCount = 0x70;

inline constexpr std::size_t kVtableSlotFormatLog = 42;
inline constexpr std::size_t kVtableOffsetFormatLog = 0x150;

inline constexpr std::size_t kVtableSlotActivate = 44;
inline constexpr std::size_t kVtableOffsetActivate = 0x160;

inline constexpr std::size_t kVtableSlotDeactivate = 45;
inline constexpr std::size_t kVtableOffsetDeactivate = 0x168;

inline constexpr std::size_t kVtableSlotIsHmdPresent = 61;
inline constexpr std::size_t kVtableOffsetIsHmdPresent = 0x1e8;

static_assert(kVtableSlotGetIpd * 8 == kVtableOffsetGetIpd);
static_assert(kVtableSlotSetMode * 8 == kVtableOffsetSetMode);
static_assert(kVtableSlotGetMode * 8 == kVtableOffsetGetMode);
static_assert(kVtableSlotGetViewCount * 8 == kVtableOffsetGetViewCount);
static_assert(kVtableSlotFormatLog * 8 == kVtableOffsetFormatLog);
static_assert(kVtableSlotActivate * 8 == kVtableOffsetActivate);
static_assert(kVtableSlotDeactivate * 8 == kVtableOffsetDeactivate);
static_assert(kVtableSlotIsHmdPresent * 8 == kVtableOffsetIsHmdPresent);

/** @brief Row 16 (verified): Matrix/vector offsets read by `SRenderCameraData` receiver (`0xfac130`). */
inline constexpr std::size_t kOffsetCameraVec70 = 0x70;
inline constexpr std::size_t kOffsetCameraVec90 = 0x90;
inline constexpr std::size_t kOffsetCameraVecA0 = 0xa0;
inline constexpr std::size_t kOffsetCameraVecA8 = 0xa8;
inline constexpr std::size_t kOffsetCameraVecB0 = 0xb0;
inline constexpr std::size_t kOffsetCameraMatD0 = 0xd0;
inline constexpr std::size_t kOffsetCameraMatF0 = 0xf0;

// ---------------------------------------------------------------------------
// Verified Masked `.text` Byte Signatures (`count == 1` in `.text`)
// ---------------------------------------------------------------------------

/**
 * @brief Describes one verified executable signature and its expected RVA on build `27297822`.
 *
 * When `rva_matches_entry` is `true`, `pattern` describes the bytes directly at `rva` (so runtime
 * resolution checks `base + rva` first and falls back to a unique `.text` scan). When
 * `rva_matches_entry` is `false` (Row 1's `.rdata` vtable located via its unique RIP-relative
 * `lea rax, [rip + disp32]` store instruction inside `ZRenderVRDeviceDummy::ctor`), resolution
 * scans `.text` for `pattern` (`count == 1`) and resolves the RIP-relative target.
 */
struct HookSpec {
    std::string_view name;
    std::size_t rva;
    std::string_view pattern;
    bool rva_matches_entry;
};

/** @brief Row 1 (verified): Unique `.text` store of `ZRenderVRDeviceDummy` vtable (`lea rax, [rip+disp32]`). */
inline constexpr HookSpec kSpecDummyVtableStore{
    "ZRenderVRDeviceDummy::vtable_store",
    kRvaDummyVtable,
    "48 8D 05 ?? ?? ?? ?? C6 83 80 07 00 00 00 48 89 03",
    false,
};

/** @brief Row 2 (verified): `ZRenderVRDeviceDummy::Activate` (vtable slot 44). */
inline constexpr HookSpec kSpecDummyActivate{
    "ZRenderVRDeviceDummy::Activate",
    kRvaDummyActivate,
    "40 53 48 83 EC 20 48 8B 01 48 8B D9 FF 90 E8 01",
    true,
};

/** @brief Row 3 (verified): `ZRenderVRDeviceDummy::Deactivate` (vtable slot 45). */
inline constexpr HookSpec kSpecDummyDeactivate{
    "ZRenderVRDeviceDummy::Deactivate",
    kRvaDummyDeactivate,
    "40 53 48 83 EC 20 48 8B D9 E8 ?? ?? ?? ?? C6 83 AE",
    true,
};

/** @brief Row 4 (verified): `ZRenderVRDeviceDummy::SetMode` (vtable slot 12). */
inline constexpr HookSpec kSpecDummySetMode{
    "ZRenderVRDeviceDummy::SetMode",
    kRvaDummySetMode,
    "48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 57 48 83 EC 20 48 8B D9 41 0F B6 E8",
    true,
};

/** @brief Row 4 (verified): `ZRenderVRDeviceDummy::GetMode` (vtable slot 13). */
inline constexpr HookSpec kSpecDummyGetMode{
    "ZRenderVRDeviceDummy::GetMode",
    kRvaDummyGetMode,
    "8B 81 98 02 00 00 C3",
    true,
};

/** @brief Row 6 (verified): `ZRenderVRDeviceBase::GetIpd` (vtable slot 7). */
inline constexpr HookSpec kSpecDummyGetIpd{
    "ZRenderVRDeviceBase::GetIpd",
    kRvaDummyGetIpd,
    "C5 FA 10 41 10 C3",
    true,
};

/** @brief Row 7 (verified): `ZRenderVRDeviceDummy::IsHmdPresent` (vtable slot 61). */
inline constexpr HookSpec kSpecDummyIsHmdPresent{
    "ZRenderVRDeviceDummy::IsHmdPresent",
    kRvaDummyIsHmdPresent,
    "0F B6 81 80 07 00 00 C3",
    true,
};

/** @brief Row 9 (verified): `ZRenderDevice::GetVRDeviceDummy` (`+0x17cc8` getter). */
inline constexpr HookSpec kSpecRenderDeviceGetDummy{
    "ZRenderDevice::GetVRDeviceDummy",
    kRvaRenderDeviceGetDummy,
    "48 8B 81 C8 7C 01 00 C3",
    true,
};

/** @brief Row 10 (verified): `ZRenderDevice` creator of `ZRenderVRDeviceDummy`. */
inline constexpr HookSpec kSpecRenderDeviceCreateDummy{
    "ZRenderDevice::CreateVRDeviceDummy",
    kRvaRenderDeviceCreateDummy,
    "BA 90 07 00 00 48 8B 48 10 48 8B 01 FF 50 38",
    false,
};

/** @brief Row 11 (verified): `ZRenderVRDeviceDummy` constructor. */
inline constexpr HookSpec kSpecDummyCtor{
    "ZRenderVRDeviceDummy::ctor",
    kRvaDummyCtor,
    "48 89 5C 24 10 57 48 83 EC 40 48 8B D9 E8 ?? ?? ?? ?? 48 8D",
    true,
};

/** @brief Row 11b (verified): `ZRenderVRDeviceBase` constructor. */
inline constexpr HookSpec kSpecBaseCtor{
    "ZRenderVRDeviceBase::ctor",
    kRvaBaseCtor,
    "48 89 5C 24 10 48 89 74 24 18 48 89 7C 24 20 55 41 56 41 57 48 8B EC 48 81 EC 80 00 00 00 C7",
    true,
};

/** @brief Row 12 (verified): VR device status log formatter. */
inline constexpr HookSpec kSpecDummyFormatLog{
    "ZRenderVRDeviceBase::FormatLog",
    kRvaDummyFormatLog,
    "48 89 5C 24 08 48 89 74 24 10 48 89 7C 24 18 55 41 54 41 55 41 56 41 57 48 8D 6C 24 D0",
    true,
};

/** @brief Row 13 (verified): `GetApplicationOptionBool(const ZString&, bool)`. */
inline constexpr HookSpec kSpecGetApplicationOptionBool{
    "GetApplicationOptionBool",
    kRvaGetApplicationOptionBool,
    "48 89 5C 24 08 57 48 83 EC 30 0F B6 FA 48 8B D9 E8 ?? ?? ?? ?? 48 8B D3",
    true,
};

/** @brief Row 14 (verified): `ZRenderDevice::Present`. */
inline constexpr HookSpec kSpecRenderDevicePresent{
    "ZRenderDevice::Present",
    kRvaRenderDevicePresent,
    "40 53 56 57 41 54 41 55 41 57 48 81 EC B8",
    true,
};

/** @brief Row 16 (verified): `SRenderCameraData` per-view receiver. */
inline constexpr HookSpec kSpecCameraDataReceiver{
    "SRenderCameraData_Receiver",
    kRvaCameraDataReceiver,
    "48 8B C4 48 89 70 10 57 48 81 EC ?? ?? ?? ?? 80 3D",
    true,
};

// ---------------------------------------------------------------------------
// Portable Masked Byte-Pattern Scanner & RVA-First / `.text`-Fallback Resolver
// ---------------------------------------------------------------------------

/** @brief Single byte or `??` wildcard token in a masked `.text` pattern. */
struct MaskedByte {
    std::uint8_t value = 0;
    bool wildcard = false;
};

/** @brief Read-only view of a loaded PE64 module image and its `.text` section. */
struct ImageView {
    const std::uint8_t* image_base = nullptr;
    std::size_t image_size = 0;
    const std::uint8_t* text_data = nullptr;
    std::size_t text_rva = 0;
    std::size_t text_size = 0;
};

/** @brief Provenance classification for a resolved Glacier hook point. */
enum class ResolutionKind : std::uint8_t {
    Unmatched = 0,
    RvaVerified = 1,
    TextPatternScan = 2,
};

/** @brief Outcome of resolving one [`HookSpec`] against a loaded PE64 module image. */
struct ResolvedHook {
    ResolutionKind kind = ResolutionKind::Unmatched;
    std::uintptr_t address = 0;
    std::size_t rva = 0;
    std::size_t text_matches = 0;

    [[nodiscard]] constexpr bool ok() const noexcept {
        return kind != ResolutionKind::Unmatched && address != 0;
    }
};

/** @brief Resolved table of all runtime hook targets required by the Glacier stereo plugin. */
struct ResolvedGlacierHooks {
    ResolvedHook render_device_present{};
    ResolvedHook camera_data_receiver{};
    ResolvedHook get_app_option_bool{};
    ResolvedHook dummy_vtable{};
    ResolvedHook dummy_activate{};
    ResolvedHook dummy_deactivate{};
    ResolvedHook dummy_set_mode{};
    ResolvedHook dummy_get_mode{};
    ResolvedHook dummy_get_ipd{};
    ResolvedHook dummy_is_hmd_present{};
    ResolvedHook dummy_ctor{};
    ResolvedHook render_device_get_dummy{};
};

[[nodiscard]] constexpr int HexNibble(char c) noexcept {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return 10 + (c - 'a');
    if (c >= 'A' && c <= 'F') return 10 + (c - 'A');
    return -1;
}

/**
 * @brief Parses a space-delimited hex byte signature supporting `?` and `??` wildcards.
 */
[[nodiscard]] inline std::optional<std::vector<MaskedByte>> ParsePattern(
    std::string_view pattern) {
    std::vector<MaskedByte> out;
    std::size_t i = 0;
    while (i < pattern.size()) {
        while (i < pattern.size() &&
               (pattern[i] == ' ' || pattern[i] == '\t' || pattern[i] == '\r' ||
                pattern[i] == '\n')) {
            ++i;
        }
        if (i >= pattern.size()) break;

        const std::size_t start = i;
        while (i < pattern.size() && pattern[i] != ' ' && pattern[i] != '\t' &&
               pattern[i] != '\r' && pattern[i] != '\n') {
            ++i;
        }
        const std::string_view tok = pattern.substr(start, i - start);
        if (tok == "?" || tok == "??") {
            out.push_back(MaskedByte{0, true});
            continue;
        }
        if (tok.size() != 2) {
            return std::nullopt;
        }
        const int hi = HexNibble(tok[0]);
        const int lo = HexNibble(tok[1]);
        if (hi < 0 || lo < 0) {
            return std::nullopt;
        }
        out.push_back(MaskedByte{static_cast<std::uint8_t>((hi << 4) | lo), false});
    }
    if (out.empty()) {
        return std::nullopt;
    }
    return out;
}

/**
 * @brief Checks whether `bytes[0..pat.size())` matches `pat`.
 */
[[nodiscard]] inline bool MatchesAt(const std::uint8_t* bytes,
                                    const std::vector<MaskedByte>& pat) noexcept {
    for (std::size_t k = 0; k < pat.size(); ++k) {
        if (!pat[k].wildcard && bytes[k] != pat[k].value) {
            return false;
        }
    }
    return true;
}

/**
 * @brief Resolves a 32-bit signed RIP-relative target from an instruction at `instr_addr`:
 *        `target = instr_addr + next_rip_offset + *(int32_t*)(instr_addr + disp_offset)`.
 */
[[nodiscard]] inline std::uintptr_t ResolveRipRelative(std::uintptr_t instr_addr,
                                                       std::size_t disp_offset,
                                                       std::size_t next_rip_offset) noexcept {
    std::int32_t disp = 0;
    std::memcpy(&disp, reinterpret_cast<const void*>(instr_addr + disp_offset), sizeof(disp));
    return static_cast<std::uintptr_t>(static_cast<std::intptr_t>(instr_addr + next_rip_offset) +
                                       static_cast<std::intptr_t>(disp));
}

/**
 * @brief Resolves a [`HookSpec`] under Ruling 52:
 *        1. When `spec.rva_matches_entry` is true and `spec.rva` lies inside `.text`, checks the
 *           byte signature directly at `image.image_base + spec.rva` first (`RvaVerified`).
 *        2. Otherwise scans `image.text_data` in full and requires an exact unique match
 *           (`count == 1`, `TextPatternScan`).
 *        3. If `count != 1`, returns `ResolutionKind::Unmatched` so the plugin logs a refusal and
 *           leaves the game running flat.
 */
[[nodiscard]] inline ResolvedHook ResolveHookSpec(const ImageView& image, const HookSpec& spec) {
    ResolvedHook out{};
    const auto parsed = ParsePattern(spec.pattern);
    if (!parsed.has_value() || image.image_base == nullptr || image.text_data == nullptr ||
        image.text_size == 0) {
        return out;
    }
    const auto& pat = *parsed;

    if (spec.rva_matches_entry && spec.rva >= image.text_rva &&
        spec.rva + pat.size() <= image.text_rva + image.text_size &&
        spec.rva + pat.size() <= image.image_size) {
        const std::uint8_t* candidate = image.image_base + spec.rva;
        if (MatchesAt(candidate, pat)) {
            out.kind = ResolutionKind::RvaVerified;
            out.address = reinterpret_cast<std::uintptr_t>(candidate);
            out.rva = spec.rva;
            out.text_matches = 1;
            return out;
        }
    }

    if (pat.size() > image.text_size) {
        return out;
    }

    const std::size_t limit = image.text_size - pat.size();
    std::size_t first_pos = 0;
    std::size_t count = 0;
    for (std::size_t pos = 0; pos <= limit; ++pos) {
        if (MatchesAt(image.text_data + pos, pat)) {
            if (count == 0) {
                first_pos = pos;
            }
            ++count;
        }
    }

    out.text_matches = count;
    if (count != 1) {
        return out;
    }

    const std::uintptr_t match_addr = reinterpret_cast<std::uintptr_t>(image.text_data + first_pos);
    const std::size_t match_rva = image.text_rva + first_pos;

    if (&spec == &kSpecDummyVtableStore || spec.name == kSpecDummyVtableStore.name) {
        // `48 8D 05 <disp32>` (`lea rax, [rip + disp32]`): disp32 at +3, next RIP at +7.
        const std::uintptr_t vtbl_addr = ResolveRipRelative(match_addr, 3, 7);
        const auto base_addr = reinterpret_cast<std::uintptr_t>(image.image_base);
        if (vtbl_addr < base_addr || vtbl_addr >= base_addr + image.image_size) {
            return ResolvedHook{};
        }
        out.address = vtbl_addr;
        out.rva = static_cast<std::size_t>(vtbl_addr - base_addr);
        out.kind = (out.rva == spec.rva) ? ResolutionKind::RvaVerified
                                         : ResolutionKind::TextPatternScan;
        return out;
    }

    out.kind = ResolutionKind::TextPatternScan;
    out.address = match_addr;
    out.rva = match_rva;
    return out;
}

}  // namespace glaciersbs::hooks
