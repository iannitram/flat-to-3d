/**
 * @file addresses.hpp
 * @brief Verified Spider-Man 2 (`Spider-Man2.exe` v2.810.0.0, Steam build 24651585) RVA table,
 *        masked byte-signature verifier, and `.text` pattern-scan fallback (Ruling 52).
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * STRICT RULING 52 CONTRACT:
 * Every single RVA constant in this file (and across `games/spiderman2/`) is a `status = "verified"`
 * row in `games/spiderman2/map.toml` (mechanically enforced in CI by `tools/re/test_sm2_sbs.py`).
 * Zero `lead` or `pending` RVAs are ever compiled, hooked, or called.
 *
 * At startup:
 * 1. Each verified entry is checked against the live bytes at `module_base + rva` using its masked
 *    hex signature from `games/spiderman2/map.toml` (`??` wildcards mask rel32 / RIP displacements).
 * 2. If a game update shifted `.text`, `resolve_code_entry` scans the executable `.text` section for
 *    a unique match of `sig`.
 * 3. If any required entry fails verification or matches zero / multiple locations, `resolve_all`
 *    records the refusal reason and returns `false` so the game continues running flat cleanly.
 */

#pragma once

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <array>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <string_view>

namespace sm2sbs::rva {

/** @brief Entry classification matching `kind` in `games/spiderman2/map.toml`. */
enum class EntryKind : uint8_t {
    Hook,
    Call,
    Site,
    Check,
    Data,
};

/** @brief Compile-time verified RVA descriptor paired with its `map.toml` masked byte pattern. */
struct VerifiedEntry {
    const char* name;
    uint32_t rva;
    EntryKind kind;
    const char* sig;
    uint32_t sig_anchor_rva; /**< For `Data` rows, the referencing function RVA whose bytes match `sig`. */
};

// ---- Priority 1 & 2 verified RVAs from games/spiderman2/map.toml (v2.810.0.0, build 24651585) ----
inline constexpr uint32_t kViewDescriptorSubmit     = 0x2c95200;
inline constexpr uint32_t kLensCtor12               = 0x2c75560;
inline constexpr uint32_t kPoseSetter               = 0x2c76310;
inline constexpr uint32_t kFrameFn                  = 0x2afa730;
inline constexpr uint32_t kFrameToOffscreenSite     = 0x2afb395;
inline constexpr uint32_t kOffscreenRenderSetup     = 0x2d01600;
inline constexpr uint32_t kHistoryShift             = 0x2c9d4f0;
inline constexpr uint32_t kHistoryShiftPerView      = 0x2c9abf0;
inline constexpr uint32_t kViewMaintenance          = 0x2c9c780;
inline constexpr uint32_t kCreateOffscreenView      = 0x2c9c590;
inline constexpr uint32_t kViewContextManagerGlobal = 0xc2ca220;
inline constexpr uint32_t kViewPoolMask             = 0xc2ca228;
inline constexpr uint32_t kOffscreenSlots           = 0xc2ca250;
inline constexpr uint32_t kTemporalAaCmd            = 0x2c2dc60;
inline constexpr uint32_t kDisplaySetup             = 0x2d016d0;
inline constexpr uint32_t kEnqueueRenderCmd         = 0x2c77810;
inline constexpr uint32_t kSubmitScene              = 0x2d01b30;
inline constexpr uint32_t kFrameAllocate            = 0x2c6bc90;
inline constexpr uint32_t kRenderAllocRingCreate    = 0x2c6c110;
inline constexpr uint32_t kRingCreateCallSite       = 0x2c857b8;
inline constexpr uint32_t kRenderAllocRollover      = 0x2c6bf10;
inline constexpr uint32_t kRolloverCallSite         = 0x2c77d24;
inline constexpr uint32_t kRenderAllocGlobal        = 0xc15d780;
inline constexpr uint32_t kOcclusionBuilder         = 0x2c9b8e0;
inline constexpr uint32_t kOcclusionQueryPoolInit   = 0x2c8a810;
inline constexpr uint32_t kTimeScaleSystemUpdate    = 0x2db5e90;
inline constexpr uint32_t kFrameGameTimeGlobal      = 0xc323720;
inline constexpr uint32_t kPrepareSrgbOverlay       = 0x2c36a30;
inline constexpr uint32_t kGetUiTextureWrapper      = 0x2c892e0;
inline constexpr uint32_t kUiOverlayManagerGlobal   = 0xc2c7c10;
inline constexpr uint32_t kSubmitRenderPass         = 0x2c828b0;
inline constexpr uint32_t kClearRenderTarget        = 0x2cd0930;
inline constexpr uint32_t kQueryUiMode              = 0xcac280;
inline constexpr uint32_t kUiSingletonGlobal        = 0xb0f1170;
inline constexpr uint32_t kPauseMapDisplayerInit    = 0xd36460;

/** @brief Exhaustive table of verified RVAs and exact `map.toml` masked byte signatures. */
inline constexpr std::array<VerifiedEntry, 34> kVerifiedEntries = {{
    {"view_descriptor_submit", kViewDescriptorSubmit, EntryKind::Hook,
     "483bd10f84????????488bc141b808000000", kViewDescriptorSubmit},
    {"lens_ctor_12", kLensCtor12, EntryKind::Call,
     "488bc4488958084889781055488d68884881ec70010000c5f82970e8488bd9", kLensCtor12},
    {"pose_setter", kPoseSetter, EntryKind::Call,
     "48895c2408574883ec60c5fc1002c5fc1101", kPoseSetter},
    {"frame_fn", kFrameFn, EntryKind::Call,
     "488bc448894808555356574154415541564157488da8c8feffff", kFrameFn},
    {"frame_to_offscreen_site", kFrameToOffscreenSite, EntryKind::Site,
     "e8????????c78548010000ffffffff488d8d48010000e8????????", kFrameToOffscreenSite},
    {"offscreen_render_setup", kOffscreenRenderSetup, EntryKind::Hook,
     "48895c2408574883ec2033db488d3d????????33c94533c0", kOffscreenRenderSetup},
    {"history_shift", kHistoryShift, EntryKind::Call,
     "48895c240848896c24104889742418574883ec508b0d????????", kHistoryShift},
    {"history_shift_per_view", kHistoryShiftPerView, EntryKind::Check,
     "40574883ec208b05????????488bf93981900f0000", kHistoryShiftPerView},
    {"view_maintenance", kViewMaintenance, EntryKind::Hook,
     "48895c240848896c2410488974241848897c242041564883ec2033db488d7938", kViewMaintenance},
    {"create_offscreen_view", kCreateOffscreenView, EntryKind::Call,
     "48895c241048896c2418574883ec60488bea4889742470", kCreateOffscreenView},
    {"view_context_manager_global", kViewContextManagerGlobal, EntryKind::Data,
     "48895c240848896c24104889742418574883ec508b0d????????", kHistoryShift},
    {"view_pool_mask", kViewPoolMask, EntryKind::Data,
     "48895c240848896c24104889742418574883ec508b0d????????", kHistoryShift},
    {"offscreen_slots", kOffscreenSlots, EntryKind::Data,
     "48895c240848896c24104889742418574883ec508b0d????????", kHistoryShift},
    {"temporal_aa_cmd", kTemporalAaCmd, EntryKind::Check,
     "488bc4488958085556574154415541564157488da8e8feffff4881ece0010000c5f82970b8c5f82978a8", kTemporalAaCmd},
    {"display_setup", kDisplaySetup, EntryKind::Hook,
     "4d85c00f84????????488954241056", kDisplaySetup},
    {"enqueue_render_cmd", kEnqueueRenderCmd, EntryKind::Call,
     "48895c240848896c2410488974241857415641574883ec200fb7410c", kEnqueueRenderCmd},
    {"submit_scene", kSubmitScene, EntryKind::Hook,
     "488bc4488958104889701848897820554154415541564157488da8c8fdffff", kSubmitScene},
    {"frame_allocate", kFrameAllocate, EntryKind::Call,
     "4883ec284c8d523f4c8bc94983e2c0", kFrameAllocate},
    {"render_alloc_ring_create", kRenderAllocRingCreate, EntryKind::Hook,
     "48895c240848896c2410488974241857415641574883ec30488bd9e8????????84c0", kRenderAllocRingCreate},
    {"ring_create_call_site", kRingCreateCallSite, EntryKind::Site,
     "e8????????84c074ad448b0d????????", kRingCreateCallSite},
    {"render_alloc_rollover", kRenderAllocRollover, EntryKind::Hook,
     "48895c2408574883ec3083791800", kRenderAllocRollover},
    {"rollover_call_site", kRolloverCallSite, EntryKind::Site,
     "e8????????488d0d????????e8????????488d0d????????e8????????c7433801000000", kRolloverCallSite},
    {"occlusion_builder", kOcclusionBuilder, EntryKind::Call,
     "48895c24104889742418574883ec40488bf94883b9001a000000", kOcclusionBuilder},
    {"occlusion_query_pool_init", kOcclusionQueryPoolInit, EntryKind::Hook,
     "405341564883ec5833c04c89411048894118488bd9488901", kOcclusionQueryPoolInit},
    {"time_scale_system_update", kTimeScaleSystemUpdate, EntryKind::Hook,
     "488bc44889581855565741544155415641574881ecd0000000c5f82970b8488db968050000", kTimeScaleSystemUpdate},
    {"frame_game_time_global", kFrameGameTimeGlobal, EntryKind::Data,
     "488bc44889581855565741544155415641574881ecd0000000c5f82970b8488db968050000", kTimeScaleSystemUpdate},
    {"prepare_srgb_overlay", kPrepareSrgbOverlay, EntryKind::Check,
     "40574881ec80000000488b3d????????4885ff0f84df010000488d0d????????48899c2490000000e8????????488bd8", kPrepareSrgbOverlay},
    {"get_ui_texture_wrapper", kGetUiTextureWrapper, EntryKind::Call,
     "33d2488d81f80100003991c8030000480f44c2c3", kGetUiTextureWrapper},
    {"ui_overlay_manager_global", kUiOverlayManagerGlobal, EntryKind::Data,
     "40574881ec80000000488b3d????????4885ff0f84df010000488d0d????????48899c2490000000e8????????488bd8", kPrepareSrgbOverlay},
    {"submit_render_pass", kSubmitRenderPass, EntryKind::Hook,
     "48895c240848896c24104889742418574883ec204863f2498bf8baa0000000", kSubmitRenderPass},
    {"clear_render_target", kClearRenderTarget, EntryKind::Check,
     "488bc4415441564881ece80000004c8bf1448be2488b89700500004885c9", kClearRenderTarget},
    {"query_ui_mode", kQueryUiMode, EntryKind::Call,
     "4883ec28488d0d????????e8????????4885c0747a488b80080100004885c0", kQueryUiMode},
    {"ui_singleton_global", kUiSingletonGlobal, EntryKind::Data,
     "4883ec28488d0d????????e8????????4885c0747a488b80080100004885c0", kQueryUiMode},
    {"pause_map_displayer_init", kPauseMapDisplayerInit, EntryKind::Check,
     "48895c2408574883ec604c8b05????????488d05????????c644244800488bfa", kPauseMapDisplayerInit},
}};

/** @brief Resolved runtime virtual addresses for active Spider-Man 2 hooks, calls, and globals. */
struct ResolvedAddresses {
    uintptr_t module_base{};
    size_t image_size{};
    uintptr_t view_descriptor_submit{};
    uintptr_t lens_ctor_12{};
    uintptr_t pose_setter{};
    uintptr_t offscreen_render_setup{};
    uintptr_t history_shift{};
    uintptr_t history_shift_per_view{};
    uintptr_t view_maintenance{};
    uintptr_t create_offscreen_view{};
    uintptr_t view_context_manager_global{};
    uintptr_t view_pool_mask{};
    uintptr_t offscreen_slots{};
    uintptr_t display_setup{};
    uintptr_t submit_scene{};
    uintptr_t render_alloc_ring_create{};
    uintptr_t render_alloc_rollover{};
    uintptr_t render_alloc_global{};
    uintptr_t occlusion_builder{};
    uintptr_t occlusion_query_pool_init{};
    uintptr_t time_scale_system_update{};
    uintptr_t frame_game_time_global{};
    uintptr_t prepare_srgb_overlay{};
    uintptr_t get_ui_texture_wrapper{};
    uintptr_t ui_overlay_manager_global{};
    uintptr_t submit_render_pass{};
    uintptr_t clear_render_target{};
    uintptr_t query_ui_mode{};
    uintptr_t ui_singleton_global{};
    uintptr_t pause_map_displayer_init{};
    uint32_t pattern_fallbacks_used{};
};

/** @brief Decoded masked byte signature (`value[i]` compared only when `mask[i] != 0`). */
struct MaskedPattern {
    uint8_t bytes[64]{};
    uint8_t mask[64]{};
    size_t length{};
};

inline int hex_nibble(char c) noexcept {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return 10 + (c - 'a');
    if (c >= 'A' && c <= 'F') return 10 + (c - 'A');
    return -1;
}

/** @brief Parses a compact `map.toml` hex signature string (`483bd10f84????????...`) into bytes + mask. */
inline bool parse_masked_sig(const char* sig, MaskedPattern& out) noexcept {
    out = {};
    if (!sig) return false;
    const size_t n = std::strlen(sig);
    if (n == 0 || (n % 2) != 0 || (n / 2) > sizeof(out.bytes)) return false;
    out.length = n / 2;
    for (size_t i = 0; i < out.length; ++i) {
        const char hi = sig[2 * i];
        const char lo = sig[2 * i + 1];
        if (hi == '?' && lo == '?') {
            out.bytes[i] = 0;
            out.mask[i] = 0;
        } else {
            const int h = hex_nibble(hi);
            const int l = hex_nibble(lo);
            if (h < 0 || l < 0) return false;
            out.bytes[i] = static_cast<uint8_t>((h << 4) | l);
            out.mask[i] = 0xffu;
        }
    }
    return true;
}

/** @brief SEH-guarded memory copy without non-trivial C++ stack objects (`clang-cl` C2712 safe). */
inline bool safe_read_bytes(uintptr_t address, void* dst, size_t len) noexcept {
    if (address < 65536u || !dst || len == 0) {
        return false;
    }
    __try {
        std::memcpy(dst, reinterpret_cast<const void*>(address), len);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

/** @brief Checks whether `address` matches `pat` under SEH memory protection. */
inline bool matches_at(uintptr_t address, const MaskedPattern& pat) noexcept {
    uint8_t buf[64]{};
    if (pat.length == 0 || pat.length > sizeof(buf) || !safe_read_bytes(address, buf, pat.length)) {
        return false;
    }
    for (size_t i = 0; i < pat.length; ++i) {
        if ((buf[i] & pat.mask[i]) != (pat.bytes[i] & pat.mask[i])) {
            return false;
        }
    }
    return true;
}

/** @brief Locates the `.text` section range of a loaded PE64 module in memory. */
inline bool find_text_section(uintptr_t base, uintptr_t& text_start, size_t& text_len, size_t& image_size) noexcept {
    IMAGE_DOS_HEADER dos{};
    if (!safe_read_bytes(base, &dos, sizeof(dos)) || dos.e_magic != IMAGE_DOS_SIGNATURE) {
        return false;
    }
    IMAGE_NT_HEADERS64 nt{};
    if (!safe_read_bytes(base + static_cast<uintptr_t>(dos.e_lfanew), &nt, sizeof(nt)) ||
        nt.Signature != IMAGE_NT_SIGNATURE ||
        nt.FileHeader.Machine != IMAGE_FILE_MACHINE_AMD64) {
        return false;
    }
    image_size = nt.OptionalHeader.SizeOfImage;
    const uintptr_t sec_base = base + static_cast<uintptr_t>(dos.e_lfanew) +
                               offsetof(IMAGE_NT_HEADERS64, OptionalHeader) +
                               nt.FileHeader.SizeOfOptionalHeader;
    for (WORD i = 0; i < nt.FileHeader.NumberOfSections; ++i) {
        IMAGE_SECTION_HEADER sec{};
        if (!safe_read_bytes(sec_base + i * sizeof(IMAGE_SECTION_HEADER), &sec, sizeof(sec))) {
            return false;
        }
        if (std::memcmp(sec.Name, ".text", 5) == 0 ||
            (sec.Characteristics & IMAGE_SCN_MEM_EXECUTE) != 0) {
            text_start = base + sec.VirtualAddress;
            text_len = sec.Misc.VirtualSize ? sec.Misc.VirtualSize : sec.SizeOfRawData;
            return text_len > 0;
        }
    }
    return false;
}

/**
 * @brief Scans `[text_start, text_start + text_len)` for a unique match of `pat`.
 * @return Matching virtual address if and only if exactly one site matches; `0` otherwise.
 */
inline uintptr_t scan_unique_pattern(uintptr_t text_start, size_t text_len, const MaskedPattern& pat) noexcept {
    if (pat.length == 0 || text_len < pat.length) {
        return 0;
    }
    const auto* hay = reinterpret_cast<const uint8_t*>(text_start);
    const size_t limit = text_len - pat.length;
    uintptr_t hit = 0;
    __try {
        for (size_t off = 0; off <= limit; ++off) {
            bool ok = true;
            for (size_t j = 0; j < pat.length; ++j) {
                if ((hay[off + j] & pat.mask[j]) != (pat.bytes[j] & pat.mask[j])) {
                    ok = false;
                    break;
                }
            }
            if (ok) {
                if (hit != 0) {
                    return 0; // Ambiguous (>1 match): refuse rather than guess.
                }
                hit = text_start + off;
            }
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
    return hit;
}

/**
 * @brief Verifies every required RVA against its `map.toml` masked byte signature, falling back to
 *        a unique `.text` pattern scan for code hooks/calls if a small patch shifted offsets.
 */
inline bool resolve_verified_addresses(
    uintptr_t base,
    ResolvedAddresses& out,
    const char*& failed_entry) noexcept {
    out = {};
    failed_entry = nullptr;
    uintptr_t text_start = 0;
    size_t text_len = 0;
    if (!find_text_section(base, text_start, text_len, out.image_size)) {
        failed_entry = "pe_text_section";
        return false;
    }
    out.module_base = base;

    auto resolve_one = [&](const char* label, uint32_t target_rva, uint32_t anchor_rva,
                           const char* sig, bool is_data, uintptr_t& dst) -> bool {
        MaskedPattern pat{};
        if (!parse_masked_sig(sig, pat)) {
            failed_entry = label;
            return false;
        }
        if (matches_at(base + anchor_rva, pat)) {
            dst = base + target_rva;
            return true;
        }
        if (is_data) {
            // Data globals cannot be relocated safely without instruction-specific RIP decoding
            // unless the referencing anchor matches its pinned RVA.
            failed_entry = label;
            return false;
        }
        const uintptr_t scanned = scan_unique_pattern(text_start, text_len, pat);
        if (scanned == 0) {
            failed_entry = label;
            return false;
        }
        ++out.pattern_fallbacks_used;
        dst = scanned;
        return true;
    };

    for (const auto& entry : kVerifiedEntries) {
        uintptr_t resolved = 0;
        const bool is_data = (entry.kind == EntryKind::Data);
        if (!resolve_one(entry.name, entry.rva, entry.sig_anchor_rva, entry.sig, is_data, resolved)) {
            return false;
        }
        if (entry.rva == kViewDescriptorSubmit)          out.view_descriptor_submit = resolved;
        else if (entry.rva == kLensCtor12)               out.lens_ctor_12 = resolved;
        else if (entry.rva == kPoseSetter)               out.pose_setter = resolved;
        else if (entry.rva == kOffscreenRenderSetup)     out.offscreen_render_setup = resolved;
        else if (entry.rva == kHistoryShift)             out.history_shift = resolved;
        else if (entry.rva == kHistoryShiftPerView)      out.history_shift_per_view = resolved;
        else if (entry.rva == kViewMaintenance)          out.view_maintenance = resolved;
        else if (entry.rva == kCreateOffscreenView)      out.create_offscreen_view = resolved;
        else if (entry.rva == kViewContextManagerGlobal) out.view_context_manager_global = resolved;
        else if (entry.rva == kViewPoolMask)             out.view_pool_mask = resolved;
        else if (entry.rva == kOffscreenSlots)           out.offscreen_slots = resolved;
        else if (entry.rva == kDisplaySetup)             out.display_setup = resolved;
        else if (entry.rva == kSubmitScene)              out.submit_scene = resolved;
        else if (entry.rva == kRenderAllocRingCreate)    out.render_alloc_ring_create = resolved;
        else if (entry.rva == kRenderAllocRollover)      out.render_alloc_rollover = resolved;
        else if (entry.rva == kOcclusionBuilder)         out.occlusion_builder = resolved;
        else if (entry.rva == kOcclusionQueryPoolInit)   out.occlusion_query_pool_init = resolved;
        else if (entry.rva == kTimeScaleSystemUpdate)    out.time_scale_system_update = resolved;
        else if (entry.rva == kFrameGameTimeGlobal)      out.frame_game_time_global = resolved;
        else if (entry.rva == kPrepareSrgbOverlay)       out.prepare_srgb_overlay = resolved;
        else if (entry.rva == kGetUiTextureWrapper)      out.get_ui_texture_wrapper = resolved;
        else if (entry.rva == kUiOverlayManagerGlobal)   out.ui_overlay_manager_global = resolved;
        else if (entry.rva == kSubmitRenderPass)         out.submit_render_pass = resolved;
        else if (entry.rva == kClearRenderTarget)        out.clear_render_target = resolved;
        else if (entry.rva == kQueryUiMode)              out.query_ui_mode = resolved;
        else if (entry.rva == kUiSingletonGlobal)        out.ui_singleton_global = resolved;
        else if (entry.rva == kPauseMapDisplayerInit)    out.pause_map_displayer_init = resolved;
    }

    // Dynamic RIP-relative decode for `ui_singleton_global` (`0xb0f1170`) at `query_ui_mode + 0x04`
    // (`48 8d 0d <disp32>` -> `lea rcx, [rip + disp32]`).
    if (out.query_ui_mode != 0) {
        uint8_t op[3]{};
        int32_t disp = 0;
        if (safe_read_bytes(out.query_ui_mode + 0x04, op, sizeof(op)) &&
            op[0] == 0x48 && op[1] == 0x8d && op[2] == 0x0d &&
            safe_read_bytes(out.query_ui_mode + 0x07, &disp, sizeof(disp))) {
            out.ui_singleton_global = static_cast<uintptr_t>(
                static_cast<intptr_t>(out.query_ui_mode + 0x0b) + static_cast<intptr_t>(disp));
        }
    }

    // Dynamic RIP-relative fallback for `frame_game_time_global` inside `TimeScaleSystem::Update`:
    // `vmovss [rbx+0x10],xmm0; vcvtss2sd xmm0,xmm0,xmm0; vmovsd [rip+disp32],xmm0` (17 bytes).
    if (out.time_scale_system_update != 0) {
        MaskedPattern write_pat{};
        if (parse_masked_sig("c5fa114310c5fa5ac0c5fb1105????????", write_pat)) {
            const uintptr_t hit = scan_unique_pattern(out.time_scale_system_update, 0x600, write_pat);
            int32_t disp = 0;
            if (hit != 0 && safe_read_bytes(hit + 13, &disp, sizeof(disp))) {
                out.frame_game_time_global = static_cast<uintptr_t>(
                    static_cast<intptr_t>(hit + 17) + static_cast<intptr_t>(disp));
            }
        }
    }

    // Dynamic RIP-relative decode for `ui_overlay_manager_global` at `prepare_srgb_overlay + 0x19`
    // (`48 8d 0d <disp32>` -> `lea rcx, [rip + disp32]`).
    if (out.prepare_srgb_overlay != 0) {
        uint8_t op[3]{};
        int32_t disp = 0;
        if (safe_read_bytes(out.prepare_srgb_overlay + 0x19, op, sizeof(op)) &&
            op[0] == 0x48 && op[1] == 0x8d && op[2] == 0x0d &&
            safe_read_bytes(out.prepare_srgb_overlay + 0x1c, &disp, sizeof(disp))) {
            out.ui_overlay_manager_global = static_cast<uintptr_t>(
                static_cast<intptr_t>(out.prepare_srgb_overlay + 0x20) + static_cast<intptr_t>(disp));
        }
    }

    // Bind RenderAlloc global anchor (0xc15d780, paired with call sites 0x2c77d24 and 0x2c857b8).
    out.render_alloc_global = base + kRenderAllocGlobal;
    return true;
}

} // namespace sm2sbs::rva
