/**
 * @file detour.hpp
 * @brief Standalone Windows x64 inline prologue detour, COM/C++ vtable slot patcher, and PE64 IAT
 *        thunk hooker for *007 First Light* (`Retail/dinput8.dll`).
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Architectural Credits:
 * - `OrfeasZ/ZKntSDK` (GPL-3.0-or-later) & `OrfeasZ/ZHMModSDK` (GPL-3.0): Glacier x64 function
 *   detour and DXGI swapchain interception design.
 * - `games/spiderman2/src/detour.cpp` (Flat to 3D, GPL-3.0-only): zero-dependency x64 prologue
 *   relocator and COM vtable slot swapper.
 */

#pragma once

#include <cstddef>
#include <cstdint>

#ifdef _WIN32
#include <windows.h>
#endif

namespace glaciersbs::detour {

/**
 * @brief Allocates the executable trampoline slab for inline x64 function hooks.
 */
[[nodiscard]] bool Initialize() noexcept;

/**
 * @brief Installs a 14-byte x64 absolute indirect jump detour at `target`, relocating the
 *        overwritten prologue instructions into an executable trampoline stored at `*original_out`.
 */
[[nodiscard]] bool InstallInline(void* target, void* replacement, void** original_out) noexcept;

/**
 * @brief Atomically replaces `(*com_object)[slot_index]` with `replacement`, storing the original
 *        function pointer in `*original_out` (if not already populated).
 */
[[nodiscard]] bool SwapVtableSlot(void* com_object,
                                  std::size_t slot_index,
                                  void* replacement,
                                  void** original_out) noexcept;

#ifdef _WIN32
/**
 * @brief Hooks an imported function (`dll_name` -> `func_name`) inside `module_handle`'s PE64
 *        Import Address Table (IAT), storing the prior function pointer in `*original_out`.
 */
[[nodiscard]] bool HookModuleIat(HMODULE module_handle,
                                 const char* dll_name,
                                 const char* func_name,
                                 void* replacement,
                                 void** original_out) noexcept;
#endif

/**
 * @brief Restores all patched IAT entries, vtable slots, and inline function prologues in reverse
 *        order.
 */
void Shutdown() noexcept;

}  // namespace glaciersbs::detour
