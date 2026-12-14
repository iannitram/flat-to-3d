/**
 * @file detour.cpp
 * @brief Windows x64 function prologue detour, COM/C++ vtable slot hooker, and PE64 IAT patcher
 *        for *007 First Light* (`Retail/dinput8.dll`).
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Architectural Credits:
 * - `OrfeasZ/ZKntSDK` (GPL-3.0-or-later) & `OrfeasZ/ZHMModSDK` (GPL-3.0)
 * - `games/spiderman2/src/detour.cpp` (Flat to 3D, GPL-3.0-only)
 */

#include "glaciersbs/detour.hpp"

#include <windows.h>

#include <array>
#include <climits>
#include <cstring>

namespace glaciersbs::detour {
namespace {

struct VtablePatch {
    void** slot_addr = nullptr;
    void* original = nullptr;
};

struct IatPatch {
    void** thunk_addr = nullptr;
    void* original = nullptr;
};

struct InlinePatch {
    std::uint8_t* target = nullptr;
    std::uint8_t saved[24]{};
    std::size_t saved_len = 0;
};

SRWLOCK g_lock = SRWLOCK_INIT;
std::uint8_t* g_trampoline_slab = nullptr;
std::size_t g_slab_used = 0;
constexpr std::size_t kSlabBytes = 65536;

std::array<VtablePatch, 32> g_vtable_patches{};
std::size_t g_vtable_count = 0;

std::array<IatPatch, 16> g_iat_patches{};
std::size_t g_iat_count = 0;

std::array<InlinePatch, 16> g_inline_patches{};
std::size_t g_inline_count = 0;

/**
 * @brief Writes a 14-byte x64 absolute indirect jump `FF 25 00 00 00 00 <uint64_t target>`.
 */
void WriteAbsJmp14(std::uint8_t* dst, std::uintptr_t target_addr) noexcept {
    dst[0] = 0xffU;
    dst[1] = 0x25U;
    dst[2] = 0x00U;
    dst[3] = 0x00U;
    dst[4] = 0x00U;
    dst[5] = 0x00U;
    std::memcpy(dst + 6, &target_addr, sizeof(target_addr));
}

/**
 * @brief Decodes ModR/M (+ optional SIB + disp8/disp32) starting at `p[idx]`, recording whether
 *        RIP-relative addressing (`mod == 0 && rm == 5`) is present.
 */
std::size_t DecodeModRm(const std::uint8_t* p,
                        std::size_t idx,
                        bool& has_rel32,
                        std::size_t& rel32_disp_off) noexcept {
    const std::uint8_t modrm = p[idx++];
    const std::uint8_t mod = (modrm >> 6U) & 3U;
    const std::uint8_t rm = modrm & 7U;
    if (mod != 3U && rm == 4U) {
        ++idx;  // SIB byte
    }
    if (mod == 0U && rm == 5U) {
        has_rel32 = true;
        rel32_disp_off = idx;
        idx += 4;
    } else if (mod == 1U) {
        idx += 1;
    } else if (mod == 2U) {
        idx += 4;
    }
    return idx;
}

/**
 * @brief Minimal x64 instruction length decoder covering all verified Glacier prologues in
 *        `docs/hooks/3768760-007-first-light.md` (`40 53 ...`, `48 8B C4 ...`, `48 89 5C 24 08`,
 *        `0F B6 FA`, `80 3D rel32 imm8`, `E8/E9 rel32`, `0F 8x rel32`).
 */
std::size_t DecodeX64InsnLen(const std::uint8_t* p,
                             bool& has_rel32,
                             std::size_t& rel32_disp_off) noexcept {
    has_rel32 = false;
    rel32_disp_off = 0;
    std::size_t i = 0;

    // Optional REX prefix (0x40..0x4F)
    const bool rex_w = ((p[i] & 0xf8U) == 0x48U);
    if ((p[i] & 0xf0U) == 0x40U) {
        ++i;
    }
    const std::uint8_t op = p[i++];

    // Single-byte push / pop r64 (0x50..0x5F) or NOP (0x90)
    if ((op >= 0x50U && op <= 0x5fU) || op == 0x90U) {
        return i;
    }

    // Two-byte `0F xx` opcodes
    if (op == 0x0fU) {
        const std::uint8_t op2 = p[i++];
        // `0F 80..8F rel32` conditional near jump
        if ((op2 & 0xf0U) == 0x80U) {
            has_rel32 = true;
            rel32_disp_off = i;
            return i + 4;
        }
        // `0F B6 /r` or `0F B7 /r` (`movzx`)
        if (op2 == 0xb6U || op2 == 0xb7U) {
            return DecodeModRm(p, i, has_rel32, rel32_disp_off);
        }
        return 0;
    }

    // `E8 rel32` (`call`) or `E9 rel32` (`jmp`)
    if (op == 0xe8U || op == 0xe9U) {
        has_rel32 = true;
        rel32_disp_off = i;
        return i + 4;
    }

    // Standard ALU / MOV / LEA with ModR/M
    if (op == 0x33U || op == 0x85U || op == 0x3bU || op == 0x88U || op == 0x89U || op == 0x8aU ||
        op == 0x8bU || op == 0x8dU) {
        return DecodeModRm(p, i, has_rel32, rel32_disp_off);
    }

    // Immediate group 1 (`80 /r ib`, `81 /r id`, `83 /r ib`) or `C6 /0 ib`, `C7 /0 id`
    if (op == 0x80U || op == 0x83U || op == 0xc6U) {
        return DecodeModRm(p, i, has_rel32, rel32_disp_off) + 1;
    }
    if (op == 0x81U || op == 0xc7U) {
        return DecodeModRm(p, i, has_rel32, rel32_disp_off) + 4;
    }

    // `B8..BF` (`mov reg, imm32` or `mov reg64, imm64` under REX.W)
    if (op >= 0xb8U && op <= 0xbfU) {
        return i + (rex_w ? 8U : 4U);
    }

    return 0;
}

}  // namespace

bool Initialize() noexcept {
    AcquireSRWLockExclusive(&g_lock);
    if (g_trampoline_slab == nullptr) {
        g_trampoline_slab = static_cast<std::uint8_t*>(
            VirtualAlloc(nullptr, kSlabBytes, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE));
        g_slab_used = 0;
    }
    const bool ok = (g_trampoline_slab != nullptr);
    ReleaseSRWLockExclusive(&g_lock);
    return ok;
}

bool InstallInline(void* target, void* replacement, void** original_out) noexcept {
    if (target == nullptr || replacement == nullptr || original_out == nullptr) {
        return false;
    }

    AcquireSRWLockExclusive(&g_lock);
    if (g_trampoline_slab == nullptr) {
        g_trampoline_slab = static_cast<std::uint8_t*>(
            VirtualAlloc(nullptr, kSlabBytes, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE));
        g_slab_used = 0;
    }
    if (g_trampoline_slab == nullptr || g_inline_count >= g_inline_patches.size() ||
        g_slab_used + 96 > kSlabBytes) {
        ReleaseSRWLockExclusive(&g_lock);
        return false;
    }

    auto* src = static_cast<std::uint8_t*>(target);
    std::uint8_t* tramp = g_trampoline_slab + g_slab_used;
    std::size_t src_off = 0;
    std::size_t dst_off = 0;

    while (src_off < 14) {
        bool has_rel32 = false;
        std::size_t disp_off = 0;
        const std::size_t len = DecodeX64InsnLen(src + src_off, has_rel32, disp_off);
        if (len == 0 || src_off + len > 24) {
            ReleaseSRWLockExclusive(&g_lock);
            return false;
        }

        if (has_rel32 && src[src_off] == 0x0fU && (src[src_off + 1] & 0xf0U) == 0x80U) {
            std::int32_t rel = 0;
            std::memcpy(&rel, src + src_off + disp_off, sizeof(rel));
            const std::uintptr_t branch_target =
                reinterpret_cast<std::uintptr_t>(src + src_off + len) +
                static_cast<std::intptr_t>(rel);
            const std::uint8_t cc = src[src_off + 1] & 0x0fU;
            tramp[dst_off + 0] = static_cast<std::uint8_t>(0x70U | (cc ^ 1U));
            tramp[dst_off + 1] = 14U;
            WriteAbsJmp14(tramp + dst_off + 2, branch_target);
            dst_off += 16;
        } else if (has_rel32) {
            std::int32_t rel = 0;
            std::memcpy(&rel, src + src_off + disp_off, sizeof(rel));
            const std::uintptr_t abs_target =
                reinterpret_cast<std::uintptr_t>(src + src_off + len) +
                static_cast<std::intptr_t>(rel);
            const std::intptr_t new_rel =
                static_cast<std::intptr_t>(abs_target) -
                static_cast<std::intptr_t>(reinterpret_cast<std::uintptr_t>(tramp + dst_off + len));
            if (new_rel < INT32_MIN || new_rel > INT32_MAX) {
                ReleaseSRWLockExclusive(&g_lock);
                return false;
            }
            std::memcpy(tramp + dst_off, src + src_off, len);
            const auto rel32 = static_cast<std::int32_t>(new_rel);
            std::memcpy(tramp + dst_off + disp_off, &rel32, sizeof(rel32));
            dst_off += len;
        } else {
            std::memcpy(tramp + dst_off, src + src_off, len);
            dst_off += len;
        }
        src_off += len;
    }

    WriteAbsJmp14(tramp + dst_off, reinterpret_cast<std::uintptr_t>(src + src_off));
    dst_off += 14;

    DWORD old_prot = 0;
    if (!VirtualProtect(src, src_off, PAGE_EXECUTE_READWRITE, &old_prot)) {
        ReleaseSRWLockExclusive(&g_lock);
        return false;
    }

    InlinePatch& rec = g_inline_patches[g_inline_count++];
    rec.target = src;
    rec.saved_len = src_off;
    std::memcpy(rec.saved, src, src_off);

    WriteAbsJmp14(src, reinterpret_cast<std::uintptr_t>(replacement));
    for (std::size_t k = 14; k < src_off; ++k) {
        src[k] = 0x90U;
    }

    DWORD dummy = 0;
    VirtualProtect(src, src_off, old_prot, &dummy);
    FlushInstructionCache(GetCurrentProcess(), tramp, dst_off);
    FlushInstructionCache(GetCurrentProcess(), src, src_off);

    g_slab_used += (dst_off + 15U) & ~std::size_t{15U};
    *original_out = tramp;
    ReleaseSRWLockExclusive(&g_lock);
    return true;
}

bool SwapVtableSlot(void* com_object,
                    std::size_t slot_index,
                    void* replacement,
                    void** original_out) noexcept {
    if (com_object == nullptr || replacement == nullptr || original_out == nullptr) {
        return false;
    }
    auto** vtbl_ptr = reinterpret_cast<void***>(com_object);
    if (*vtbl_ptr == nullptr) {
        return false;
    }
    void** slot = &(*vtbl_ptr)[slot_index];

    AcquireSRWLockExclusive(&g_lock);
    for (std::size_t i = 0; i < g_vtable_count; ++i) {
        if (g_vtable_patches[i].slot_addr == slot) {
            if (*original_out == nullptr) {
                *original_out = g_vtable_patches[i].original;
            }
            ReleaseSRWLockExclusive(&g_lock);
            return true;
        }
    }

    if (*slot == replacement) {
        ReleaseSRWLockExclusive(&g_lock);
        return false;
    }

    DWORD old_prot = 0;
    if (!VirtualProtect(slot, sizeof(void*), PAGE_READWRITE, &old_prot)) {
        ReleaseSRWLockExclusive(&g_lock);
        return false;
    }
    void* prev = *slot;
    if (*original_out == nullptr) {
        *original_out = prev;
    }
    *slot = replacement;
    DWORD dummy = 0;
    VirtualProtect(slot, sizeof(void*), old_prot, &dummy);

    if (g_vtable_count < g_vtable_patches.size()) {
        g_vtable_patches[g_vtable_count++] = VtablePatch{slot, prev};
    }
    ReleaseSRWLockExclusive(&g_lock);
    return true;
}

bool HookModuleIat(HMODULE module_handle,
                   const char* dll_name,
                   const char* func_name,
                   void* replacement,
                   void** original_out) noexcept {
    if (module_handle == nullptr || dll_name == nullptr || func_name == nullptr ||
        replacement == nullptr || original_out == nullptr) {
        return false;
    }

    const auto base = reinterpret_cast<std::uintptr_t>(module_handle);
    const auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(base);
    if (dos->e_magic != IMAGE_DOS_SIGNATURE || dos->e_lfanew <= 0) {
        return false;
    }
    const auto* nt = reinterpret_cast<const IMAGE_NT_HEADERS64*>(
        base + static_cast<std::size_t>(dos->e_lfanew));
    if (nt->Signature != IMAGE_NT_SIGNATURE) {
        return false;
    }

    const IMAGE_DATA_DIRECTORY& dir =
        nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
    if (dir.VirtualAddress == 0 || dir.Size == 0) {
        return false;
    }

    const auto* desc =
        reinterpret_cast<const IMAGE_IMPORT_DESCRIPTOR*>(base + dir.VirtualAddress);
    for (; desc->Name != 0; ++desc) {
        const auto* imported_dll = reinterpret_cast<const char*>(base + desc->Name);
        if (_stricmp(imported_dll, dll_name) != 0) {
            continue;
        }
        if (desc->OriginalFirstThunk == 0 || desc->FirstThunk == 0) {
            continue;
        }

        const auto* orig_thunk =
            reinterpret_cast<const IMAGE_THUNK_DATA64*>(base + desc->OriginalFirstThunk);
        auto* iat_thunk = reinterpret_cast<IMAGE_THUNK_DATA64*>(base + desc->FirstThunk);

        for (; orig_thunk->u1.AddressOfData != 0; ++orig_thunk, ++iat_thunk) {
            if (IMAGE_SNAP_BY_ORDINAL64(orig_thunk->u1.Ordinal)) {
                continue;
            }
            const auto* import_by_name = reinterpret_cast<const IMAGE_IMPORT_BY_NAME*>(
                base + orig_thunk->u1.AddressOfData);
            if (std::strcmp(import_by_name->Name, func_name) != 0) {
                continue;
            }

            auto** slot = reinterpret_cast<void**>(&iat_thunk->u1.Function);
            AcquireSRWLockExclusive(&g_lock);
            for (std::size_t i = 0; i < g_iat_count; ++i) {
                if (g_iat_patches[i].thunk_addr == slot) {
                    if (*original_out == nullptr) {
                        *original_out = g_iat_patches[i].original;
                    }
                    ReleaseSRWLockExclusive(&g_lock);
                    return true;
                }
            }

            DWORD old_prot = 0;
            if (!VirtualProtect(slot, sizeof(void*), PAGE_READWRITE, &old_prot)) {
                ReleaseSRWLockExclusive(&g_lock);
                return false;
            }
            void* prev = *slot;
            if (*original_out == nullptr) {
                *original_out = prev;
            }
            *slot = replacement;
            DWORD dummy = 0;
            VirtualProtect(slot, sizeof(void*), old_prot, &dummy);

            if (g_iat_count < g_iat_patches.size()) {
                g_iat_patches[g_iat_count++] = IatPatch{slot, prev};
            }
            ReleaseSRWLockExclusive(&g_lock);
            return true;
        }
    }
    return false;
}

void Shutdown() noexcept {
    AcquireSRWLockExclusive(&g_lock);

    for (std::size_t i = g_iat_count; i > 0; --i) {
        const auto& p = g_iat_patches[i - 1];
        DWORD old_prot = 0;
        if (p.thunk_addr != nullptr &&
            VirtualProtect(p.thunk_addr, sizeof(void*), PAGE_READWRITE, &old_prot)) {
            *p.thunk_addr = p.original;
            DWORD dummy = 0;
            VirtualProtect(p.thunk_addr, sizeof(void*), old_prot, &dummy);
        }
    }
    g_iat_count = 0;

    for (std::size_t i = g_vtable_count; i > 0; --i) {
        const auto& p = g_vtable_patches[i - 1];
        DWORD old_prot = 0;
        if (p.slot_addr != nullptr &&
            VirtualProtect(p.slot_addr, sizeof(void*), PAGE_READWRITE, &old_prot)) {
            *p.slot_addr = p.original;
            DWORD dummy = 0;
            VirtualProtect(p.slot_addr, sizeof(void*), old_prot, &dummy);
        }
    }
    g_vtable_count = 0;

    for (std::size_t i = g_inline_count; i > 0; --i) {
        const auto& rec = g_inline_patches[i - 1];
        DWORD old_prot = 0;
        if (rec.target != nullptr &&
            VirtualProtect(rec.target, rec.saved_len, PAGE_EXECUTE_READWRITE, &old_prot)) {
            std::memcpy(rec.target, rec.saved, rec.saved_len);
            DWORD dummy = 0;
            VirtualProtect(rec.target, rec.saved_len, old_prot, &dummy);
            FlushInstructionCache(GetCurrentProcess(), rec.target, rec.saved_len);
        }
    }
    g_inline_count = 0;

    ReleaseSRWLockExclusive(&g_lock);
}

}  // namespace glaciersbs::detour
