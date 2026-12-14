/**
 * @file detour.hpp
 * @brief Standalone Windows x64 function detour & COM vtable hook helper with optional MinHook
 *        delegation, enabling zero-network offline compilation (`cmake/clang-cl-xwin.cmake`).
 *
 * SPDX-License-Identifier: GPL-3.0-only
 */

#pragma once

#include <cstddef>
#include <cstdint>

namespace sm2sbs::detour {

/** @brief Initializes the detour subsystem (allocates executable trampoline slab or `MH_Initialize`). */
bool initialize() noexcept;

/**
 * @brief Installs and enables an x64 inline prologue detour at `target` redirecting to `replacement`,
 *        storing the callable trampoline in `*original_out`.
 */
bool install_inline(void* target, void* replacement, void** original_out) noexcept;

/**
 * @brief Atomically replaces slot `slot_index` of `com_object`'s virtual method table with
 *        `replacement` under `VirtualProtect(PAGE_READWRITE)`, returning the original method pointer.
 */
void* hook_vtable_slot(void* com_object, size_t slot_index, void* replacement) noexcept;

/** @brief Removes all installed inline and vtable hooks cleanly on process detach. */
void shutdown() noexcept;

} // namespace sm2sbs::detour
