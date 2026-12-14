// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — ACE COMBAT 7: SKIES UNKNOWN (`steam:502500`, Unreal Engine 4.18, DX11)
// Verified hook signatures, struct offsets, and masked PE `.text` pattern scanner (#286, #41).
//
// Ruling 52 & Ruling 70 invariants:
// - Every RVA, struct offset, and masked byte pattern in this file corresponds strictly to a
//   `verified` row in `docs/hooks/502500-ace-combat-7.md` (`Ace7Game.exe` v2.2.1.16, Steam build
//   9855922, SHA-256 `c7da97f5f8a807d4f1264adbb074146fcffe9bdc2ffa98791b822cd28e558f4f`).
// - Runtime installation never jumps to hardcoded RVAs: `GEngine` is resolved dynamically from
//   the unique RIP-relative `mov rcx, [rip + disp32]` match inside decrypted `.text`, gated by
//   unique (`match_count == 1`) call-site verification on `AdjustViewRect`,
//   `CalculateStereoViewOffset`, and `GetStereoProjectionMatrix`.
// - Clean-room GPL-3.0 implementation with zero external VR runtime or non-free peer code.

#pragma once

#include <cstddef>
#include <cstdint>
#include <cstring>
#include <optional>
#include <string_view>
#include <vector>

#ifdef _WIN32
#include <windows.h>
#endif

namespace ac7sbs::addr {

// ---------------------------------------------------------------------------
// Verified UE 4.18 `UEngine` / `IStereoRendering` offsets & diagnostic RVAs
// (`docs/hooks/502500-ace-combat-7.md`, section "Stereo device")
// ---------------------------------------------------------------------------

/// `UEngine::StereoRenderingDevice` (`TSharedPtr<IStereoRendering>`, `{ Object*, SharedRef* }`).
inline constexpr std::size_t kUEngineStereoRenderingDeviceOffset = 0xAC8;

/// `UEngine::XRSystem` offset right after the 16-byte `TSharedPtr<IStereoRendering>` (`+0xAC8`).
inline constexpr std::size_t kUEngineXRSystemOffset = 0xAD8;

/// `AWorldSettings::WorldToMeters` float offset loaded into `xmm3` before slot 5 (`+0x470`).
inline constexpr std::size_t kWorldSettingsWorldToMetersOffset = 0x470;

/// Verified `IStereoRendering` vtable byte offsets invoked on `*(GEngine + 0xAC8)`.
inline constexpr std::size_t kVtblSlot0IsStereoEnabled = 0x00;
inline constexpr std::size_t kVtblSlot1IsStereoEnabledNextFrame = 0x08;
inline constexpr std::size_t kVtblSlot2EnableStereo = 0x10;
inline constexpr std::size_t kVtblSlot3AdjustViewRect = 0x18;
inline constexpr std::size_t kVtblSlot5CalculateStereoViewOffset = 0x28;
inline constexpr std::size_t kVtblSlot7GetStereoProjectionMatrix = 0x38;

/// Total virtual slots populated in our clean-room vtable (`0..23`, covering `+0x00..+0xB8`).
inline constexpr std::size_t kCleanRoomStereoVtableSlots = 24;

/// Verified RVAs on decrypted `Ace7Game.exe` v2.2.1.16 (used strictly for fast post-SteamStub
/// probe hints and diagnostic log cross-checks, never as unverified jump targets).
inline constexpr std::size_t kVerifiedVrEnableStereoHandlerRva = 0x118f3f0;
inline constexpr std::size_t kVerifiedGEnginePatternRva = 0x118f45c;
inline constexpr std::size_t kVerifiedIsStereoEnabledCallRva = 0x118f4c8;
inline constexpr std::size_t kVerifiedGEngineGlobalRva = 0x3cbbc28;

inline constexpr std::size_t kVerifiedSceneViewSetupFuncRva = 0x183c010;
inline constexpr std::size_t kVerifiedAdjustViewRectPatternRva = 0x183c2a1;
inline constexpr std::size_t kVerifiedAdjustViewRectCallRva = 0x183c2c2;
inline constexpr std::size_t kVerifiedCalcViewOffsetLoadRva = 0x183c468;
inline constexpr std::size_t kVerifiedCalcViewOffsetPatternRva = 0x183c495;
inline constexpr std::size_t kVerifiedCalcViewOffsetCallRva = 0x183c4af;
inline constexpr std::size_t kVerifiedGetProjMatrixPatternRva = 0x183ca58;
inline constexpr std::size_t kVerifiedGetProjMatrixCallRva = 0x183ca62;

/// Unique `.text` pattern inside `0x118f3f0` (`vr.bEnableStereo` console handler):
/// `48 8B 0D [disp32 -> GEngine] ... 48 83 B9 C8 0A 00 00 00` (`cmp qword ptr [rcx + 0xAC8], 0`).
inline constexpr std::string_view kSigGEngineStereoCheck =
    "48 8B 0D ?? ?? ?? ?? 0F B6 F8 48 85 C9 0F 84 ?? ?? ?? ?? 48 83 B9 C8 0A 00 00 00";

/// Byte offset of the 32-bit RIP-relative displacement inside `kSigGEngineStereoCheck`
/// (`48 8B 0D disp32`, next RIP at `+7`).
inline constexpr std::size_t kGEngineRipDispOffset = 3;
inline constexpr std::size_t kGEngineRipNextInstrOffset = 7;

/// Unique `.text` pattern at `0x183c2a1` calling `IStereoRendering::AdjustViewRect` (`vtbl+0x18`).
inline constexpr std::string_view kSigAdjustViewRectCallSite =
    "4C 8D 4C 24 3C 48 8D 54 24 38 48 89 54 24 20 4C 8D 44 24 34 48 8B 88 C8 0A 00 00 41 8B D5 48 8B 01 FF 50 18";

/// Unique `.text` pattern at `0x183c495` calling `IStereoRendering::CalculateStereoViewOffset`
/// (`vtbl+0x28`) with `WorldToMeters` from `[rax + 0x470]` in `xmm3`.
inline constexpr std::string_view kSigCalcViewOffsetCallSite =
    "41 8B D5 48 89 4C 24 20 4C 8D 85 FC 00 00 00 48 8B CF F3 0F 10 98 70 04 00 00 FF 53 28";

/// Device load sequence at `0x183c468` preceding `CalculateStereoViewOffset`.
inline constexpr std::string_view kSigCalcViewOffsetDeviceLoad =
    "48 8B B8 C8 0A 00 00 48 85 FF";

/// Unique `.text` pattern at `0x183ca58` calling `IStereoRendering::GetStereoProjectionMatrix`
/// (`vtbl+0x38`).
inline constexpr std::string_view kSigGetProjMatrixCallSite =
    "48 8B 88 C8 0A 00 00 48 8B 01 FF 50 38";

// ---------------------------------------------------------------------------
// Verified `Nimbus` reflection class descriptors (`docs/hooks/502500-ace-combat-7.md`)
// ---------------------------------------------------------------------------

inline constexpr std::size_t kVerifiedNimbusPlayerControllerStaticClassRva = 0x92dbd0;
inline constexpr std::size_t kVerifiedNimbusPlayerControllerUClassGlobalRva = 0x3a829a8;
inline constexpr std::string_view kSigNimbusPlayerControllerGetPrivateStaticClass =
    "4C 8B DC 48 83 EC 78 48 8B 05 ?? ?? ?? ?? 48 85 C0 0F 85 ?? ?? ?? ?? 88 44 24 68 "
    "4C 8D 0D ?? ?? ?? ?? 48 8D 05 ?? ?? ?? ?? 49 89 43 E8 4C 8D 05 ?? ?? ?? ?? "
    "48 8D 05 ?? ?? ?? ?? 49 89 43 E0 48 8D 15 ?? ?? ?? ?? 48 8D 05 ?? ?? ?? ?? "
    "49 89 43 D8 48 8D 0D ?? ?? ?? ?? 48 8D 05 ?? ?? ?? ?? 49 89 43 D0 "
    "48 8D 05 ?? ?? ?? ?? 49 89 43 C8 48 8D 05 ?? ?? ?? ?? 49 89 43 C0 "
    "49 C7 43 B8 00 00 00 00 C7 44 24 28 04 00 00 10 C7 44 24 20 E8 06 00 00";

inline constexpr std::size_t kVerifiedNimbusPlayerCameraManagerStaticClassRva = 0x92d4a0;
inline constexpr std::size_t kVerifiedNimbusPlayerCameraManagerUClassGlobalRva = 0x3a828f0;

inline constexpr std::size_t kVerifiedNimbusHudStaticClassRva = 0x925f60;
inline constexpr std::size_t kVerifiedNimbusHudUClassGlobalRva = 0x3a82318;

inline constexpr std::size_t kVerifiedCameraViewComponentStaticClassRva = 0x8bf660;
inline constexpr std::size_t kVerifiedCameraViewComponentUClassGlobalRva = 0x3a768b0;
inline constexpr std::size_t kVerifiedExecGetCurrentCameraViewTypeRva = 0x21d6b90;
inline constexpr std::size_t kVerifiedExecSwitchToCockpitViewRva = 0x8bfb70;
inline constexpr std::size_t kVerifiedExecSwitchToFirstPersonViewRva = 0x8bfb90;
inline constexpr std::size_t kVerifiedExecSwitchToThirdPersonViewRva = 0x8bfc30;

inline constexpr std::size_t kVerifiedMissionStaticClassRva = 0x8f11a0;
inline constexpr std::size_t kVerifiedMissionUClassGlobalRva = 0x3a7ccd0;
inline constexpr std::size_t kVerifiedExecMissionIsInIgcRva = 0x8f28e0;

// ---------------------------------------------------------------------------
// Portable masked byte-pattern scanner (testable on Linux host C++20 & Windows x64)
// ---------------------------------------------------------------------------

struct MaskedByte {
    std::uint8_t value = 0;
    bool wildcard = false;
};

struct SectionSpan {
    const std::uint8_t* data = nullptr;
    std::size_t size = 0;
    std::uintptr_t module_base = 0;
    std::size_t section_rva = 0;
};

enum class ScanStatus : std::uint8_t {
    UniqueMatch = 0,
    InvalidPattern = 1,
    MissingSection = 2,
    NotFound = 3,
    Ambiguous = 4,
};

struct UniqueMatch {
    ScanStatus status = ScanStatus::NotFound;
    std::uintptr_t address = 0;
    std::size_t rva = 0;
    std::size_t match_count = 0;

    [[nodiscard]] constexpr bool ok() const noexcept {
        return status == ScanStatus::UniqueMatch && match_count == 1 && address != 0;
    }
};

[[nodiscard]] constexpr int HexNibble(char c) noexcept {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return 10 + (c - 'a');
    if (c >= 'A' && c <= 'F') return 10 + (c - 'A');
    return -1;
}

[[nodiscard]] inline std::optional<std::vector<MaskedByte>> ParsePattern(
    std::string_view signature) {
    std::vector<MaskedByte> out;
    std::size_t i = 0;
    while (i < signature.size()) {
        while (i < signature.size() &&
               (signature[i] == ' ' || signature[i] == '\t' || signature[i] == '\r' ||
                signature[i] == '\n')) {
            ++i;
        }
        if (i >= signature.size()) break;

        const std::size_t start = i;
        while (i < signature.size() && signature[i] != ' ' && signature[i] != '\t' &&
               signature[i] != '\r' && signature[i] != '\n') {
            ++i;
        }
        const std::string_view tok = signature.substr(start, i - start);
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

/// Fast O(M) check at a known RVA hint (used while polling for SteamStub 3.1 `.text` unpack
/// completion before running the full-section Ruling 52 uniqueness scan).
[[nodiscard]] inline bool MatchesAtRvaHint(const SectionSpan& span,
                                           std::size_t target_rva,
                                           const std::vector<MaskedByte>& pat) noexcept {
    if (span.data == nullptr || pat.empty() || target_rva < span.section_rva) {
        return false;
    }
    const std::size_t offset = target_rva - span.section_rva;
    if (offset + pat.size() > span.size) {
        return false;
    }
    for (std::size_t k = 0; k < pat.size(); ++k) {
        if (!pat[k].wildcard && span.data[offset + k] != pat[k].value) {
            return false;
        }
    }
    return true;
}

/// Scans `span` completely and succeeds ONLY when `signature` matches at exactly one offset
/// (`match_count == 1`), enforcing Ruling 52 load-time uniqueness.
[[nodiscard]] inline UniqueMatch FindUniqueInSpan(const SectionSpan& span,
                                                  std::string_view signature) {
    UniqueMatch res{};
    if (span.data == nullptr || span.size == 0) {
        res.status = ScanStatus::MissingSection;
        return res;
    }
    const auto parsed = ParsePattern(signature);
    if (!parsed.has_value()) {
        res.status = ScanStatus::InvalidPattern;
        return res;
    }
    const auto& pat = *parsed;
    if (pat.size() > span.size) {
        res.status = ScanStatus::NotFound;
        return res;
    }

    const std::size_t limit = span.size - pat.size();
    std::size_t first_offset = 0;
    for (std::size_t pos = 0; pos <= limit; ++pos) {
        bool hit = true;
        for (std::size_t k = 0; k < pat.size(); ++k) {
            if (!pat[k].wildcard && span.data[pos + k] != pat[k].value) {
                hit = false;
                break;
            }
        }
        if (hit) {
            if (res.match_count == 0) {
                first_offset = pos;
            }
            ++res.match_count;
        }
    }

    if (res.match_count == 0) {
        res.status = ScanStatus::NotFound;
        return res;
    }
    if (res.match_count > 1) {
        res.status = ScanStatus::Ambiguous;
        res.rva = span.section_rva + first_offset;
        return res;
    }

    res.status = ScanStatus::UniqueMatch;
    res.rva = span.section_rva + first_offset;
    res.address = reinterpret_cast<std::uintptr_t>(span.data + first_offset);
    return res;
}

/// Resolves a signed 32-bit RIP-relative displacement inside an x86_64 instruction:
/// `target = instr_addr + next_rip_offset + *(int32_t*)(instr_addr + disp_offset)`.
[[nodiscard]] inline std::uintptr_t ResolveRipRelative(std::uintptr_t instr_addr,
                                                       std::size_t disp_offset,
                                                       std::size_t next_rip_offset) noexcept {
    std::int32_t disp = 0;
    std::memcpy(&disp, reinterpret_cast<const void*>(instr_addr + disp_offset), sizeof(disp));
    return static_cast<std::uintptr_t>(static_cast<std::intptr_t>(instr_addr + next_rip_offset) +
                                       static_cast<std::intptr_t>(disp));
}

struct VerifiedStereoSites {
    std::uintptr_t gengine_global_addr = 0;
    std::size_t gengine_pattern_rva = 0;
    std::size_t adjust_view_rect_rva = 0;
    std::size_t calc_view_offset_rva = 0;
    std::size_t get_proj_matrix_rva = 0;
};

/// Verifies all four core Ruling 52 `.text` signatures uniquely inside decrypted `.text` and
/// resolves the live `GEngine` global address (`UEngine**`) via RIP-relative displacement.
[[nodiscard]] inline bool VerifyAndResolveStereoSites(const SectionSpan& text_span,
                                                      std::uintptr_t module_end,
                                                      VerifiedStereoSites& out,
                                                      const char*& failed_sig) {
    const UniqueMatch gengine_hit = FindUniqueInSpan(text_span, kSigGEngineStereoCheck);
    if (!gengine_hit.ok()) {
        failed_sig = "GEngine+0xAC8 (vr.bEnableStereo)";
        return false;
    }

    const UniqueMatch rect_hit = FindUniqueInSpan(text_span, kSigAdjustViewRectCallSite);
    if (!rect_hit.ok()) {
        failed_sig = "IStereoRendering::AdjustViewRect (vtbl+0x18)";
        return false;
    }

    const UniqueMatch offset_hit = FindUniqueInSpan(text_span, kSigCalcViewOffsetCallSite);
    if (!offset_hit.ok()) {
        failed_sig = "IStereoRendering::CalculateStereoViewOffset (vtbl+0x28)";
        return false;
    }

    const UniqueMatch proj_hit = FindUniqueInSpan(text_span, kSigGetProjMatrixCallSite);
    if (!proj_hit.ok()) {
        failed_sig = "IStereoRendering::GetStereoProjectionMatrix (vtbl+0x38)";
        return false;
    }

    const std::uintptr_t resolved_gengine = ResolveRipRelative(
        gengine_hit.address, kGEngineRipDispOffset, kGEngineRipNextInstrOffset);
    if (resolved_gengine <= text_span.module_base ||
        (module_end != 0 && resolved_gengine + sizeof(void*) > module_end)) {
        failed_sig = "GEngine RIP-relative bounds";
        return false;
    }

    out.gengine_global_addr = resolved_gengine;
    out.gengine_pattern_rva = gengine_hit.rva;
    out.adjust_view_rect_rva = rect_hit.rva;
    out.calc_view_offset_rva = offset_hit.rva;
    out.get_proj_matrix_rva = proj_hit.rva;
    failed_sig = nullptr;
    return true;
}

#ifdef _WIN32
/// Locates the loaded `.text` section and module end address of `module_handle` from its in-memory
/// PE64 headers (`IMAGE_DOS_HEADER` / `IMAGE_NT_HEADERS64`).
[[nodiscard]] inline std::optional<SectionSpan> FindModuleTextSection(
    HMODULE module_handle,
    std::uintptr_t* out_module_end = nullptr) noexcept {
    if (module_handle == nullptr) {
        return std::nullopt;
    }
    const auto base = reinterpret_cast<std::uintptr_t>(module_handle);
    const auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(base);
    if (dos->e_magic != IMAGE_DOS_SIGNATURE || dos->e_lfanew <= 0) {
        return std::nullopt;
    }
    const auto* nt = reinterpret_cast<const IMAGE_NT_HEADERS64*>(
        base + static_cast<std::size_t>(dos->e_lfanew));
    if (nt->Signature != IMAGE_NT_SIGNATURE) {
        return std::nullopt;
    }
    const std::size_t image_size = nt->OptionalHeader.SizeOfImage;
    if (out_module_end != nullptr) {
        *out_module_end = base + image_size;
    }

    const IMAGE_SECTION_HEADER* sec = IMAGE_FIRST_SECTION(nt);
    for (WORD i = 0; i < nt->FileHeader.NumberOfSections; ++i) {
        if (std::memcmp(sec[i].Name, ".text", 5) == 0) {
            const std::size_t rva = sec[i].VirtualAddress;
            const std::size_t vsize = sec[i].Misc.VirtualSize != 0 ? sec[i].Misc.VirtualSize
                                                                   : sec[i].SizeOfRawData;
            if (rva >= image_size || vsize == 0 || rva + vsize > image_size) {
                return std::nullopt;
            }
            return SectionSpan{
                reinterpret_cast<const std::uint8_t*>(base + rva),
                vsize,
                base,
                rva,
            };
        }
    }
    return std::nullopt;
}
#endif

}  // namespace ac7sbs::addr
