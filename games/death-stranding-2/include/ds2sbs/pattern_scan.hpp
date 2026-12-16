// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) masked PE `.text` pattern scanner (#444, #445).
//
// Pattern syntax & PE section bounds adapted from:
// - cauldronloader/cauldron (`crates/cauldron/src/mem/offset.rs`, GPL-3.0, Pyrrha Wills & contributors)
// - ahvonenj/ds2-arachnophobia-mod (`tools/check_patterns.py`, GPL-3.0, ahvonenj)
//
// Ruling 52 invariant:
// Zero hardcoded RVAs or fixed image-base addresses are permitted anywhere in this module.
// Every code signature MUST match uniquely (`count == 1`) inside the executable's `.text` section
// before any RIP-relative displacement is resolved or any hook is installed.

#pragma once

#include <cstddef>
#include <cstdint>
#include <cstring>
#include <optional>
#include <string_view>

#ifdef _WIN32
#include <windows.h>
#endif

namespace ds2sbs::pattern {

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

/// A parsed pattern in a fixed table, so parsing and scanning never allocate (the two-view install
/// runs in `DllMain` at process start).
inline constexpr std::size_t kMaxPatternBytes = 128;
struct ParsedPattern {
    MaskedByte bytes[kMaxPatternBytes]{};
    std::size_t count = 0;

    [[nodiscard]] std::size_t size() const noexcept { return count; }
    [[nodiscard]] const MaskedByte& operator[](std::size_t i) const noexcept { return bytes[i]; }
    [[nodiscard]] const MaskedByte* begin() const noexcept { return bytes; }
    [[nodiscard]] const MaskedByte* end() const noexcept { return bytes + count; }
};

/// Parses an IDA-style byte pattern accepting both single-`?` (`"48 89 05 ? ? ? ?"`) and
/// double-`??` (`"48 89 05 ?? ?? ?? ??"`) wildcard tokens separated by ASCII whitespace.
[[nodiscard]] inline std::optional<ParsedPattern> ParsePattern(std::string_view signature) noexcept {
    ParsedPattern out{};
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
        if (out.count == kMaxPatternBytes) {
            return std::nullopt;
        }
        const std::string_view tok = signature.substr(start, i - start);
        if (tok == "?" || tok == "??") {
            out.bytes[out.count++] = MaskedByte{0, true};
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
        out.bytes[out.count++] = MaskedByte{static_cast<std::uint8_t>((hi << 4) | lo), false};
    }
    if (out.count == 0) {
        return std::nullopt;
    }
    return out;
}

/// Scans `span` in full and succeeds ONLY when `signature` matches at exactly one byte position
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

/// Resolves a 32-bit signed RIP-relative displacement embedded inside an x86_64 instruction:
/// `target = instr_addr + next_rip_offset + *(int32_t*)(instr_addr + disp_offset)`.
[[nodiscard]] inline std::uintptr_t ResolveRipRelative(std::uintptr_t instr_addr,
                                                       std::size_t disp_offset,
                                                       std::size_t next_rip_offset) noexcept {
    std::int32_t disp = 0;
    std::memcpy(&disp, reinterpret_cast<const void*>(instr_addr + disp_offset), sizeof(disp));
    return static_cast<std::uintptr_t>(static_cast<std::intptr_t>(instr_addr + next_rip_offset) +
                                       static_cast<std::intptr_t>(disp));
}

#ifdef _WIN32
/// Locates the loaded `.text` section (and total image range) of `module_handle` directly from
/// `IMAGE_DOS_HEADER` / `IMAGE_NT_HEADERS64` in memory.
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

/// Scans the loaded `.text` section of `module_handle` and requires an exact unique match
/// (`count == 1`).
[[nodiscard]] inline UniqueMatch FindUniqueInModuleText(HMODULE module_handle,
                                                        std::string_view signature) {
    const auto span = FindModuleTextSection(module_handle);
    if (!span.has_value()) {
        UniqueMatch miss{};
        miss.status = ScanStatus::MissingSection;
        return miss;
    }
    return FindUniqueInSpan(*span, signature);
}
#endif

}  // namespace ds2sbs::pattern
