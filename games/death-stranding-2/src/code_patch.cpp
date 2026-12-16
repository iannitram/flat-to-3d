// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) code writes as one transaction (#446).
//
// Every code write of this DLL happens in `DllMain` of a static load, before the exe's entry point
// runs and before any game thread exists, so no other thread can be executing the bytes being
// written. `patch::ApplyAll` makes the batch all-or-nothing (original page protection restored,
// rollback reported). Nothing here logs or allocates from the heap; callers log the result later.

#include <windows.h>

#include <cstdarg>
#include <cstdio>
#include <cstring>

#include "ds2sbs/code_patch.hpp"
#include "ds2sbs/runtime.hpp"

namespace ds2sbs {
namespace {

constexpr std::size_t kAbsJmpBytes = 14;

// VirtualProtect / memcpy / FlushInstructionCache, every result reported. No allocation.
class WinMemory final : public patch::Memory {
public:
    WinMemory() noexcept {
        SYSTEM_INFO si{};
        GetSystemInfo(&si);
        page_size_ = si.dwPageSize != 0 ? si.dwPageSize : 0x1000;
    }
    std::size_t PageSize() const noexcept override { return page_size_; }
    bool Protect(std::uintptr_t page, std::uint32_t prot, std::uint32_t* old) noexcept override {
        DWORD previous = 0;
        if (!VirtualProtect(reinterpret_cast<void*>(page), page_size_, prot, &previous)) {
            return false;
        }
        if (old != nullptr) *old = previous;
        return true;
    }
    void Copy(std::uint8_t* at, const std::uint8_t* bytes, std::size_t n) noexcept override {
        std::memcpy(at, bytes, n);
    }
    bool Flush(const std::uint8_t* at, std::size_t n) noexcept override {
        return FlushInstructionCache(GetCurrentProcess(), at, n) != 0;
    }

private:
    std::size_t page_size_ = 0x1000;
};

void WriteAbsJump64(std::uint8_t* dst, std::uintptr_t target) noexcept {
    // FF 25 00 00 00 00 <u64 target>  (jmp qword ptr [rip+0])
    dst[0] = 0xFF;
    dst[1] = 0x25;
    dst[2] = 0x00;
    dst[3] = 0x00;
    dst[4] = 0x00;
    dst[5] = 0x00;
    std::memcpy(dst + 6, &target, sizeof(target));
}

}  // namespace

patch::ApplyResult ApplyCodeWrites(const patch::CodeWrite* writes, std::size_t n) noexcept {
    WinMemory memory;
    return patch::ApplyAll(memory, writes, n);
}

std::uint8_t* BuildTrampoline(std::uintptr_t target_fn, std::size_t copy_len) {
    auto* tramp = static_cast<std::uint8_t*>(VirtualAlloc(
        nullptr, copy_len + kAbsJmpBytes, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE));
    if (tramp == nullptr) {
        return nullptr;
    }
    std::memcpy(tramp, reinterpret_cast<const void*>(target_fn), copy_len);
    WriteAbsJump64(tramp + copy_len, target_fn + copy_len);
    if (!FlushInstructionCache(GetCurrentProcess(), tramp, copy_len + kAbsJmpBytes)) {
        VirtualFree(tramp, 0, MEM_RELEASE);
        return nullptr;
    }
    return tramp;
}

bool MakeHookJump(void* hook_fn, std::size_t copy_len, std::uint8_t* out) noexcept {
    if (copy_len < kAbsJmpBytes) {
        return false;
    }
    WriteAbsJump64(out, reinterpret_cast<std::uintptr_t>(hook_fn));
    for (std::size_t i = kAbsJmpBytes; i < copy_len; ++i) {
        out[i] = 0x90;  // NOP the rest of the overwritten instructions
    }
    return true;
}

const char* DescribeApplyFailure(const patch::ApplyResult& r, const patch::CodeWrite* writes,
                                 char* buf, std::size_t size) {
    auto append = [&](int at, const char* fmt, ...) {
        if (at < 0 || static_cast<std::size_t>(at) >= size) return at;
        va_list args;
        va_start(args, fmt);
        const int n = std::vsnprintf(buf + at, size - static_cast<std::size_t>(at), fmt, args);
        va_end(args);
        return n < 0 ? at : at + n;
    };
    buf[0] = '\0';
    int at = 0;
    if (r.failed_step == patch::FailStep::TooMany) {
        append(0, "too many writes or pages in one batch; nothing written");
        return buf;
    }
    if (r.failed_step == patch::FailStep::ProtectRestore) {
        at = append(at, "a page's original protection could not be restored, so every write was "
                        "rolled back");
    } else {
        at = append(at, "write %s failed (%s); every earlier write was rolled back",
                    r.failed_index != patch::kNoIndex ? writes[r.failed_index].name : "?",
                    r.failed_step == patch::FailStep::Flush ? "flush" : "unprotect");
    }
    if (r.left_partly_patched()) {
        at = append(at, "; the game was LEFT PARTLY PATCHED: sites");
        for (std::size_t i = 0; i < r.restore_failed_count; ++i) {
            at = append(at, " %s", writes[r.restore_failed[i]].name);
        }
    }
    if (r.protect_failed_count != 0) {
        at = append(at, "; pages left without their original protection:");
        for (std::size_t i = 0; i < r.protect_failed_count; ++i) {
            at = append(at, " %p", reinterpret_cast<void*>(r.protect_failed[i]));
        }
    }
    if (r.rollback_failures() == 0) {
        append(at, "; nothing left changed");
    }
    return buf;
}

bool InstallPrologueTrampoline(std::uintptr_t target_fn, const std::uint8_t* expected_prefix,
                               std::size_t copy_len, void* hook_fn, void** out_orig_fn) {
    if (copy_len < kAbsJmpBytes || copy_len > 64 ||
        std::memcmp(reinterpret_cast<const void*>(target_fn), expected_prefix, copy_len) != 0) {
        return false;
    }
    std::uint8_t* tramp = BuildTrampoline(target_fn, copy_len);
    if (tramp == nullptr) {
        return false;
    }
    static std::uint8_t jump[64]{};
    MakeHookJump(hook_fn, copy_len, jump);
    // Publish the trampoline before the jump exists, so the hook never sees a null original.
    *out_orig_fn = tramp;
    MemoryBarrier();
    const patch::CodeWrite write{"prologue", reinterpret_cast<std::uint8_t*>(target_fn), jump,
                                 expected_prefix, copy_len};
    const patch::ApplyResult r = ApplyCodeWrites(&write, 1);
    if (r.ok) {
        return true;
    }
    char msg[512];
    Log("hook: %s", DescribeApplyFailure(r, &write, msg, sizeof(msg)));
    if (!r.left_partly_patched()) {
        *out_orig_fn = nullptr;
        VirtualFree(tramp, 0, MEM_RELEASE);
    }
    return false;
}

}  // namespace ds2sbs
