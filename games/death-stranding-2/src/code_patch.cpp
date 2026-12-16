// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) code writes with every other thread suspended
// (#446). The usual MinHook-style approach: list the process's threads, suspend all but this one,
// read each one's RIP, and write only when none is inside a range being written. While threads are
// suspended nothing here allocates, logs or takes a lock (a suspended thread may hold the heap or
// the log lock); messages are built by the caller after the threads are resumed.

#include <windows.h>
#include <tlhelp32.h>

#include <cstdio>
#include <cstring>
#include <vector>

#include "ds2sbs/code_patch.hpp"
#include "ds2sbs/runtime.hpp"

namespace ds2sbs {
namespace {

constexpr std::size_t kAbsJmpBytes = 14;
constexpr int kSuspendAttempts = 8;
constexpr DWORD kRetrySleepMs = 15;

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

// VirtualProtect, copy, restore the protection, flush; every result checked. No allocation.
class ProtectWriter final : public patch::CodeWriter {
public:
    patch::WriteStatus Write(std::uint8_t* at, const std::uint8_t* bytes,
                             std::size_t n) noexcept override {
        DWORD old_prot = 0;
        if (!VirtualProtect(at, n, PAGE_EXECUTE_READWRITE, &old_prot)) {
            return patch::WriteStatus::FailedUnchanged;
        }
        std::memcpy(at, bytes, n);
        DWORD unused = 0;
        const bool restored = VirtualProtect(at, n, old_prot, &unused) != 0;
        const bool flushed = FlushInstructionCache(GetCurrentProcess(), at, n) != 0;
        return restored && flushed ? patch::WriteStatus::Ok : patch::WriteStatus::FailedChanged;
    }
};

bool RipInsideWrites(DWORD64 rip, const patch::CodeWrite* writes, std::size_t n) noexcept {
    for (std::size_t i = 0; i < n; ++i) {
        const auto lo = reinterpret_cast<DWORD64>(writes[i].at);
        if (rip >= lo && rip < lo + writes[i].len) {
            return true;
        }
    }
    return false;
}

}  // namespace

SuspendedApply ApplyCodeWritesSuspended(const patch::CodeWrite* writes, std::size_t n,
                                        patch::ApplyResult& out) {
    const DWORD self = GetCurrentThreadId();
    const DWORD pid = GetCurrentProcessId();
    ProtectWriter writer;
    for (int attempt = 0; attempt < kSuspendAttempts; ++attempt) {
        // Everything that allocates happens here, before any thread is suspended.
        std::vector<HANDLE> threads;
        HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if (snap == INVALID_HANDLE_VALUE) {
            return SuspendedApply::ThreadListFailed;
        }
        THREADENTRY32 te{};
        te.dwSize = sizeof(te);
        for (BOOL more = Thread32First(snap, &te); more; more = Thread32Next(snap, &te)) {
            if (te.th32OwnerProcessID != pid || te.th32ThreadID == self) {
                continue;
            }
            HANDLE h = OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT |
                                      THREAD_QUERY_LIMITED_INFORMATION | SYNCHRONIZE,
                                  FALSE, te.th32ThreadID);
            if (h != nullptr) {
                threads.push_back(h);
            }
        }
        CloseHandle(snap);
        std::vector<std::uint8_t> suspended(threads.size(), 0);

        // From here until every thread is resumed: no allocation, no logging, no locks.
        bool busy = false;
        for (std::size_t i = 0; i < threads.size(); ++i) {
            if (SuspendThread(threads[i]) != static_cast<DWORD>(-1)) {
                suspended[i] = 1;
            } else if (WaitForSingleObject(threads[i], 0) == WAIT_TIMEOUT) {
                busy = true;  // alive but could not be suspended
            }
        }
        for (std::size_t i = 0; i < threads.size() && !busy; ++i) {
            if (suspended[i] == 0) {
                continue;
            }
            alignas(16) CONTEXT ctx{};
            ctx.ContextFlags = CONTEXT_CONTROL;
            if (!GetThreadContext(threads[i], &ctx) || RipInsideWrites(ctx.Rip, writes, n)) {
                busy = true;
            }
        }
        if (!busy) {
            out = patch::ApplyAll(writer, writes, n);
        }
        for (std::size_t i = 0; i < threads.size(); ++i) {
            if (suspended[i] != 0) {
                ResumeThread(threads[i]);
            }
            CloseHandle(threads[i]);
        }
        if (!busy) {
            return SuspendedApply::Done;
        }
        Sleep(kRetrySleepMs);
    }
    return SuspendedApply::Busy;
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

const char* DescribeApplyFailure(SuspendedApply how, const patch::ApplyResult& r,
                                 const patch::CodeWrite* writes, char* buf, std::size_t size) {
    if (how == SuspendedApply::ThreadListFailed) {
        std::snprintf(buf, size, "could not list the process's threads; nothing written");
    } else if (how == SuspendedApply::Busy) {
        std::snprintf(buf, size,
                      "a thread stayed inside a range to be written (or could not be suspended "
                      "or read) after %d tries; nothing written",
                      kSuspendAttempts);
    } else if (r.too_many) {
        std::snprintf(buf, size, "too many writes in one batch; nothing written");
    } else if (r.left_partly_patched()) {
        int at = std::snprintf(buf, size, "write %s failed and the game was left partly patched: sites",
                               writes[r.failed_index].name);
        for (std::size_t i = 0; i < r.restore_failed_count && at > 0 &&
                                static_cast<std::size_t>(at) < size;
             ++i) {
            at += std::snprintf(buf + at, size - static_cast<std::size_t>(at), " %s",
                                writes[r.restore_failed[i]].name);
        }
    } else {
        std::snprintf(buf, size, "write %s failed (%s); every earlier write was put back",
                      writes[r.failed_index].name,
                      r.failed_status == patch::WriteStatus::FailedChanged
                          ? "bytes written, protection or flush failed"
                          : "page could not be unprotected");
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
    std::uint8_t jump[64]{};
    MakeHookJump(hook_fn, copy_len, jump);
    // Publish the trampoline before the jump exists, so the hook never sees a null original.
    *out_orig_fn = tramp;
    MemoryBarrier();
    const patch::CodeWrite write{"prologue", reinterpret_cast<std::uint8_t*>(target_fn), jump,
                                 expected_prefix, copy_len};
    patch::ApplyResult r{};
    const SuspendedApply how = ApplyCodeWritesSuspended(&write, 1, r);
    if (how == SuspendedApply::Done && r.ok) {
        return true;
    }
    char msg[256];
    Log("hook: %s", DescribeApplyFailure(how, r, &write, msg, sizeof(msg)));
    if (!r.left_partly_patched()) {
        *out_orig_fn = nullptr;
        VirtualFree(tramp, 0, MEM_RELEASE);
    }
    return false;
}

}  // namespace ds2sbs
