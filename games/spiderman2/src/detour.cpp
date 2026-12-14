/**
 * @file detour.cpp
 * @brief Standalone Windows x64 function detour & COM vtable hook engine with optional MinHook
 *        delegation.
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Supports all verified Spider-Man 2 x64 function prologues (`48 89 ...`, `48 8B C4`, `40 53/57`,
 * `4D 85 C0 0F 84 rel32`, `48 3B D1 0F 84 rel32`) without requiring external network downloads at
 * CMake configure time, while delegating seamlessly to MinHook when `SM2SBS_WITH_MINHOOK` is set.
 */

#include "sm2sbs/detour.hpp"

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#if defined(SM2SBS_WITH_MINHOOK)
#include <MinHook.h>
#endif

#include <array>
#include <cstring>

namespace sm2sbs::detour {
namespace {

struct VtablePatch {
    void** slot_addr{};
    void* original{};
};

struct InlinePatch {
    uint8_t* target{};
    uint8_t saved[24]{};
    size_t saved_len{};
};

SRWLOCK g_lock = SRWLOCK_INIT;
std::array<VtablePatch, 32> g_vtable_patches{};
size_t g_vtable_count = 0;

#if !defined(SM2SBS_WITH_MINHOOK)
uint8_t* g_trampoline_slab = nullptr;
size_t g_slab_used = 0;
constexpr size_t kSlabBytes = 65536;
std::array<InlinePatch, 32> g_inline_patches{};
size_t g_inline_count = 0;

/** @brief Writes a 14-byte absolute indirect jump `FF 25 00 00 00 00 <uint64_t dst>` at `dst_code`. */
void write_abs_jmp14(uint8_t* dst_code, uintptr_t target_addr) noexcept {
    dst_code[0] = 0xff;
    dst_code[1] = 0x25;
    dst_code[2] = 0x00;
    dst_code[3] = 0x00;
    dst_code[4] = 0x00;
    dst_code[5] = 0x00;
    std::memcpy(dst_code + 6, &target_addr, sizeof(target_addr));
}

/**
 * @brief Minimal x64 instruction length decoder covering standard MSVC / clang-cl prologues
 *        so at least 14 prologue bytes can be relocated cleanly into the executable trampoline.
 */
size_t decode_x64_insn_len(const uint8_t* p, bool& has_rel32, size_t& rel32_disp_off) noexcept {
    has_rel32 = false;
    rel32_disp_off = 0;
    size_t i = 0;

    // REX prefix (0x40..0x4F)
    if ((p[i] & 0xf0u) == 0x40u) {
        ++i;
    }
    const uint8_t op = p[i++];

    // Single-byte push/pop r64 (50..5F)
    if (op >= 0x50u && op <= 0x5fu) {
        return i;
    }
    // Near conditional jump `0F 80..8F rel32`
    if (op == 0x0fu && (p[i] & 0xf0u) == 0x80u) {
        ++i;
        has_rel32 = true;
        rel32_disp_off = i;
        return i + 4;
    }
    // `E8 rel32` or `E9 rel32`
    if (op == 0xe8u || op == 0xe9u) {
        has_rel32 = true;
        rel32_disp_off = i;
        return i + 4;
    }
    // `33 r, r/m` / `85 r/m, r` / `3B r, r/m` / `89 r/m, r` / `8B r, r/m` / `8D r, m`
    if (op == 0x33u || op == 0x85u || op == 0x3bu || op == 0x89u || op == 0x8bu || op == 0x8du ||
        op == 0x81u || op == 0x83u) {
        const uint8_t modrm = p[i++];
        const uint8_t mod = (modrm >> 6) & 3u;
        const uint8_t rm = modrm & 7u;
        if (mod != 3u && rm == 4u) {
            ++i; // SIB byte
        }
        if (mod == 0u && rm == 5u) {
            has_rel32 = true;
            rel32_disp_off = i;
            i += 4;
        } else if (mod == 1u) {
            i += 1;
        } else if (mod == 2u) {
            i += 4;
        }
        if (op == 0x83u) {
            i += 1;
        } else if (op == 0x81u) {
            i += 4;
        }
        return i;
    }
    // `B8..BF imm32` (mov reg, imm32)
    if (op >= 0xb8u && op <= 0xbfu) {
        return i + 4;
    }
    return 0;
}
#endif

/** @brief Allocates `kSlabBytes` RWX within ±1.5 GB of the main exe so RIP-relative `rel32` fits. */
uint8_t* alloc_slab_near_exe() noexcept {
    const uintptr_t base = reinterpret_cast<uintptr_t>(GetModuleHandleW(nullptr));
    if (base != 0) {
        constexpr uintptr_t kRange = 0x60000000ULL; // 1.5 GB
        constexpr uintptr_t kAlign = 0x10000ULL;    // 64 KB
        const uintptr_t lo = (base > kRange) ? ((base - kRange) & ~(kAlign - 1)) : kAlign;
        const uintptr_t hi = base + kRange;
        MEMORY_BASIC_INFORMATION mbi{};
        for (uintptr_t addr = lo; addr < hi;) {
            if (VirtualQuery(reinterpret_cast<LPCVOID>(addr), &mbi, sizeof(mbi)) == 0) {
                break;
            }
            if (mbi.State == MEM_FREE && mbi.RegionSize >= kSlabBytes) {
                const uintptr_t aligned =
                    (reinterpret_cast<uintptr_t>(mbi.BaseAddress) + kAlign - 1) & ~(kAlign - 1);
                const uintptr_t end =
                    reinterpret_cast<uintptr_t>(mbi.BaseAddress) + mbi.RegionSize;
                if (aligned + kSlabBytes <= end && aligned >= lo && aligned < hi) {
                    if (auto* p = static_cast<uint8_t*>(
                            VirtualAlloc(reinterpret_cast<LPVOID>(aligned), kSlabBytes,
                                         MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE))) {
                        return p;
                    }
                }
            }
            const uintptr_t next = reinterpret_cast<uintptr_t>(mbi.BaseAddress) + mbi.RegionSize;
            if (next <= addr) {
                break;
            }
            addr = next;
        }
    }
    return static_cast<uint8_t*>(
        VirtualAlloc(nullptr, kSlabBytes, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE));
}

} // namespace

bool initialize() noexcept {
    AcquireSRWLockExclusive(&g_lock);
    bool ok = true;
#if defined(SM2SBS_WITH_MINHOOK)
    const MH_STATUS st = MH_Initialize();
    ok = (st == MH_OK || st == MH_ERROR_ALREADY_INITIALIZED);
#else
    if (!g_trampoline_slab) {
        g_trampoline_slab = alloc_slab_near_exe();
        g_slab_used = 0;
        ok = (g_trampoline_slab != nullptr);
    }
#endif
    ReleaseSRWLockExclusive(&g_lock);
    return ok;
}

bool install_inline(void* target, void* replacement, void** original_out) noexcept {
    if (!target || !replacement || !original_out) {
        return false;
    }
#if defined(SM2SBS_WITH_MINHOOK)
    AcquireSRWLockExclusive(&g_lock);
    MH_STATUS st = MH_CreateHook(target, replacement, original_out);
    if (st == MH_OK) {
        st = MH_EnableHook(target);
    }
    ReleaseSRWLockExclusive(&g_lock);
    return st == MH_OK;
#else
    AcquireSRWLockExclusive(&g_lock);
    if (!g_trampoline_slab || g_inline_count >= g_inline_patches.size() ||
        g_slab_used + 96 > kSlabBytes) {
        ReleaseSRWLockExclusive(&g_lock);
        return false;
    }

    auto* src = static_cast<uint8_t*>(target);
    uint8_t* tramp = g_trampoline_slab + g_slab_used;
    size_t src_off = 0;
    size_t dst_off = 0;

    while (src_off < 14) {
        bool has_rel32 = false;
        size_t disp_off = 0;
        const size_t len = decode_x64_insn_len(src + src_off, has_rel32, disp_off);
        if (len == 0 || src_off + len > 24) {
            ReleaseSRWLockExclusive(&g_lock);
            return false;
        }
        if (has_rel32 && src[src_off] == 0x0fu && (src[src_off + 1] & 0xf0u) == 0x80u) {
            // Relocate `0F 8x rel32` into a short conditional jump over a 14-byte absolute jump.
            int32_t rel = 0;
            std::memcpy(&rel, src + src_off + disp_off, sizeof(rel));
            const uintptr_t branch_target =
                reinterpret_cast<uintptr_t>(src + src_off + len) + static_cast<intptr_t>(rel);
            const uint8_t cc = src[src_off + 1] & 0x0fu;
            tramp[dst_off + 0] = static_cast<uint8_t>(0x70u | (cc ^ 1u)); // inverted Jcc +14
            tramp[dst_off + 1] = 14;
            write_abs_jmp14(tramp + dst_off + 2, branch_target);
            dst_off += 16;
        } else if (has_rel32) {
            int32_t rel = 0;
            std::memcpy(&rel, src + src_off + disp_off, sizeof(rel));
            const uintptr_t abs_target =
                reinterpret_cast<uintptr_t>(src + src_off + len) + static_cast<intptr_t>(rel);
            const intptr_t new_rel =
                static_cast<intptr_t>(abs_target) -
                static_cast<intptr_t>(reinterpret_cast<uintptr_t>(tramp + dst_off + len));
            if (new_rel < INT32_MIN || new_rel > INT32_MAX) {
                // Fallback for `lea r64, [rip + disp32]`: rewrite as 10-byte `mov r64, imm64`.
                if ((src[src_off] == 0x48u || src[src_off] == 0x4cu) &&
                    src[src_off + 1] == 0x8du && (src[src_off + 2] & 0xc7u) == 0x05u) {
                    const uint8_t reg = (src[src_off + 2] >> 3) & 7u;
                    tramp[dst_off + 0] = (src[src_off] == 0x4cu) ? 0x49u : 0x48u;
                    tramp[dst_off + 1] = static_cast<uint8_t>(0xb8u | reg);
                    std::memcpy(tramp + dst_off + 2, &abs_target, sizeof(abs_target));
                    dst_off += 10;
                } else {
                    ReleaseSRWLockExclusive(&g_lock);
                    return false;
                }
            } else {
                std::memcpy(tramp + dst_off, src + src_off, len);
                const auto rel32 = static_cast<int32_t>(new_rel);
                std::memcpy(tramp + dst_off + disp_off, &rel32, sizeof(rel32));
                dst_off += len;
            }
        } else {
            std::memcpy(tramp + dst_off, src + src_off, len);
            dst_off += len;
        }
        src_off += len;
    }

    write_abs_jmp14(tramp + dst_off, reinterpret_cast<uintptr_t>(src + src_off));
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

    write_abs_jmp14(src, reinterpret_cast<uintptr_t>(replacement));
    for (size_t k = 14; k < src_off; ++k) {
        src[k] = 0x90u; // NOP padding
    }

    DWORD dummy = 0;
    VirtualProtect(src, src_off, old_prot, &dummy);
    FlushInstructionCache(GetCurrentProcess(), tramp, dst_off);
    FlushInstructionCache(GetCurrentProcess(), src, src_off);

    g_slab_used += (dst_off + 15u) & ~size_t{15u};
    *original_out = tramp;
    ReleaseSRWLockExclusive(&g_lock);
    return true;
#endif
}

void* hook_vtable_slot(void* com_object, size_t slot_index, void* replacement) noexcept {
    if (!com_object || !replacement) {
        return nullptr;
    }
    auto** vtbl_ptr = reinterpret_cast<void***>(com_object);
    if (!*vtbl_ptr) {
        return nullptr;
    }
    void** slot = &(*vtbl_ptr)[slot_index];

    AcquireSRWLockExclusive(&g_lock);
    for (size_t i = 0; i < g_vtable_count; ++i) {
        if (g_vtable_patches[i].slot_addr == slot) {
            void* orig = g_vtable_patches[i].original;
            ReleaseSRWLockExclusive(&g_lock);
            return orig;
        }
    }

    DWORD old_prot = 0;
    if (!VirtualProtect(slot, sizeof(void*), PAGE_READWRITE, &old_prot)) {
        ReleaseSRWLockExclusive(&g_lock);
        return nullptr;
    }
    void* original = *slot;
    *slot = replacement;
    DWORD dummy = 0;
    VirtualProtect(slot, sizeof(void*), old_prot, &dummy);

    if (g_vtable_count < g_vtable_patches.size()) {
        g_vtable_patches[g_vtable_count++] = {slot, original};
    }
    ReleaseSRWLockExclusive(&g_lock);
    return original;
}

void shutdown() noexcept {
    AcquireSRWLockExclusive(&g_lock);
    for (size_t i = g_vtable_count; i > 0; --i) {
        const auto& p = g_vtable_patches[i - 1];
        DWORD old_prot = 0;
        if (p.slot_addr && VirtualProtect(p.slot_addr, sizeof(void*), PAGE_READWRITE, &old_prot)) {
            *p.slot_addr = p.original;
            DWORD dummy = 0;
            VirtualProtect(p.slot_addr, sizeof(void*), old_prot, &dummy);
        }
    }
    g_vtable_count = 0;

#if defined(SM2SBS_WITH_MINHOOK)
    MH_DisableHook(MH_ALL_HOOKS);
    MH_Uninitialize();
#else
    for (size_t i = g_inline_count; i > 0; --i) {
        const auto& rec = g_inline_patches[i - 1];
        DWORD old_prot = 0;
        if (rec.target && VirtualProtect(rec.target, rec.saved_len, PAGE_EXECUTE_READWRITE, &old_prot)) {
            std::memcpy(rec.target, rec.saved, rec.saved_len);
            DWORD dummy = 0;
            VirtualProtect(rec.target, rec.saved_len, old_prot, &dummy);
            FlushInstructionCache(GetCurrentProcess(), rec.target, rec.saved_len);
        }
    }
    g_inline_count = 0;
#endif
    ReleaseSRWLockExclusive(&g_lock);
}

} // namespace sm2sbs::detour
