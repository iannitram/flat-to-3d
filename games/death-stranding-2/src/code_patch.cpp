// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) code writes with every other thread suspended
// (#446). The usual MinHook-style approach, made strict: suspend every other thread of the process
// until a fresh thread list finds none left running (`freeze::FreezeStable`), read every suspended
// thread's RIP, and write (`patch::ApplyAll`) only when none is inside a range being written.
// Any thread that cannot be listed, opened, suspended or read refuses the whole batch.
//
// While threads are suspended nothing here allocates from the heap, logs or takes a lock (a
// suspended thread may hold the heap lock or the log lock). That is why the thread list comes from
// `NtQuerySystemInformation` into a buffer reserved up front, not from Toolhelp: Wine's
// `CreateToolhelp32Snapshot` (the game runs under Proton) allocates from the process heap, and a
// second list is taken after the first threads are already suspended. Messages are built by the
// caller after every thread is resumed.

#include <windows.h>

#include <cstdarg>
#include <cstdio>
#include <cstring>

#include "ds2sbs/code_patch.hpp"
#include "ds2sbs/runtime.hpp"
#include "ds2sbs/thread_freeze.hpp"

namespace ds2sbs {
namespace {

constexpr std::size_t kAbsJmpBytes = 14;
constexpr int kSuspendAttempts = 8;
constexpr DWORD kRetrySleepMs = 15;
constexpr std::size_t kProcessListBytes = 8u << 20;
constexpr std::uint32_t kSystemProcessInformation = 5;
constexpr LONG kStatusSuccess = 0;

// x64 layout of the NtQuerySystemInformation(SystemProcessInformation) records (stable since
// Windows XP x64; Wine uses the same layout).
struct SysThreadInfo {
    std::uint8_t pad0[0x28];
    void* unique_process;  // ClientId.UniqueProcess
    void* unique_thread;   // ClientId.UniqueThread
    std::uint8_t pad1[0x50 - 0x38];
};
static_assert(sizeof(SysThreadInfo) == 0x50);
struct SysProcessInfo {
    ULONG next_entry_offset;  // +0x00
    ULONG number_of_threads;  // +0x04
    std::uint8_t pad0[0x50 - 0x08];
    void* unique_process_id;  // +0x50
    std::uint8_t pad1[0x100 - 0x58];
    // SysThreadInfo threads[number_of_threads] follows at +0x100
};
static_assert(sizeof(SysProcessInfo) == 0x100);

using NtQuerySystemInformationFn = LONG(NTAPI*)(ULONG, PVOID, ULONG, PULONG);

// Windows thread control over fixed tables; one instance, used only during install.
class WinThreadApi final : public freeze::ThreadApi {
public:
    bool Init() noexcept {
        pid_ = GetCurrentProcessId();
        if (query_ == nullptr) {
            HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
            query_ = ntdll != nullptr ? reinterpret_cast<NtQuerySystemInformationFn>(
                                            GetProcAddress(ntdll, "NtQuerySystemInformation"))
                                      : nullptr;
        }
        if (buffer_ == nullptr) {
            buffer_ = static_cast<std::uint8_t*>(
                VirtualAlloc(nullptr, kProcessListBytes, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE));
        }
        count_ = 0;
        return query_ != nullptr && buffer_ != nullptr;
    }

    bool Snapshot(freeze::ThreadIds& out) noexcept override {
        out.count = 0;
        ULONG needed = 0;
        if (query_(kSystemProcessInformation, buffer_, static_cast<ULONG>(kProcessListBytes),
                   &needed) != kStatusSuccess) {
            return false;  // includes a buffer too small: refuse rather than allocate now
        }
        std::size_t off = 0;
        for (;;) {
            if (off + sizeof(SysProcessInfo) > kProcessListBytes) return false;
            const auto* proc = reinterpret_cast<const SysProcessInfo*>(buffer_ + off);
            if (static_cast<DWORD>(reinterpret_cast<std::uintptr_t>(proc->unique_process_id)) == pid_) {
                const std::size_t end = off + sizeof(SysProcessInfo) +
                                        proc->number_of_threads * sizeof(SysThreadInfo);
                if (end > kProcessListBytes) return false;
                const auto* threads =
                    reinterpret_cast<const SysThreadInfo*>(buffer_ + off + sizeof(SysProcessInfo));
                for (ULONG i = 0; i < proc->number_of_threads; ++i) {
                    if (out.count == freeze::kMaxThreads) return false;
                    out.ids[out.count++] = static_cast<std::uint32_t>(
                        reinterpret_cast<std::uintptr_t>(threads[i].unique_thread));
                }
                return out.count != 0;  // this thread at least must be listed
            }
            if (proc->next_entry_offset == 0) return false;  // our process not listed
            off += proc->next_entry_offset;
        }
    }

    freeze::SuspendStatus Suspend(std::uint32_t id) noexcept override {
        if (count_ == freeze::kMaxThreads) return freeze::SuspendStatus::Failed;
        HANDLE h = OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT |
                                  THREAD_QUERY_LIMITED_INFORMATION | SYNCHRONIZE,
                              FALSE, id);
        if (h == nullptr) {
            // ERROR_INVALID_PARAMETER: no thread with this id any more. It exited between the
            // list and the open, so there is nothing left to suspend; skipping it is safe.
            return GetLastError() == ERROR_INVALID_PARAMETER ? freeze::SuspendStatus::Exited
                                                             : freeze::SuspendStatus::Failed;
        }
        if (SuspendThread(h) == static_cast<DWORD>(-1)) {
            const bool exited = WaitForSingleObject(h, 0) == WAIT_OBJECT_0;
            CloseHandle(h);
            return exited ? freeze::SuspendStatus::Exited : freeze::SuspendStatus::Failed;
        }
        handles_[count_++] = h;
        return freeze::SuspendStatus::Ok;
    }

    void ResumeAll() noexcept override {
        for (std::size_t i = 0; i < count_; ++i) {
            ResumeThread(handles_[i]);
            CloseHandle(handles_[i]);
        }
        count_ = 0;
    }

    /// 1 = some thread is inside a range, 0 = none, -1 = a context could not be read.
    int AnyRipInside(const patch::CodeWrite* writes, std::size_t n) noexcept {
        for (std::size_t i = 0; i < count_; ++i) {
            alignas(16) CONTEXT ctx{};
            ctx.ContextFlags = CONTEXT_CONTROL;
            if (!GetThreadContext(handles_[i], &ctx)) return -1;
            for (std::size_t k = 0; k < n; ++k) {
                const auto lo = reinterpret_cast<DWORD64>(writes[k].at);
                if (ctx.Rip >= lo && ctx.Rip < lo + writes[k].len) return 1;
            }
        }
        return 0;
    }

private:
    NtQuerySystemInformationFn query_ = nullptr;
    std::uint8_t* buffer_ = nullptr;
    DWORD pid_ = 0;
    HANDLE handles_[freeze::kMaxThreads]{};
    std::size_t count_ = 0;
};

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

// Fixed tables for the install (single-threaded: install runs once, under std::call_once).
WinThreadApi g_threads;
freeze::ThreadIds g_list;
freeze::ThreadIds g_frozen;
freeze::ThreadIds g_exited;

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

SuspendedApply ApplyCodeWritesSuspended(const patch::CodeWrite* writes, std::size_t n,
                                        patch::ApplyResult& out, SuspendReport* report) {
    SuspendReport local{};
    SuspendReport& rep = report != nullptr ? *report : local;
    if (!g_threads.Init()) {
        rep.freeze = freeze::FreezeStatus::ListFailed;
        return SuspendedApply::ThreadListFailed;
    }
    WinMemory memory;
    const auto self = static_cast<std::uint32_t>(GetCurrentThreadId());
    for (int attempt = 0; attempt < kSuspendAttempts; ++attempt) {
        rep.attempts = attempt + 1;
        // From FreezeStable until ResumeAll: no heap, no logging, no locks.
        const freeze::FreezeResult fr =
            freeze::FreezeStable(g_threads, self, g_list, g_frozen, g_exited);
        rep.freeze = fr.status;
        rep.failed_thread = fr.failed_id;
        rep.rounds = fr.rounds;
        if (fr.status != freeze::FreezeStatus::Frozen) {
            return SuspendedApply::NotFrozen;  // FreezeStable already resumed everything
        }
        const int inside = g_threads.AnyRipInside(writes, n);
        if (inside == 0) {
            out = patch::ApplyAll(memory, writes, n);
        }
        g_threads.ResumeAll();
        if (inside < 0) {
            return SuspendedApply::ContextFailed;
        }
        if (inside == 0) {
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

const char* DescribeApplyFailure(SuspendedApply how, const SuspendReport& rep,
                                 const patch::ApplyResult& r, const patch::CodeWrite* writes,
                                 char* buf, std::size_t size) {
    auto append = [&](int at, const char* fmt, ...) {
        if (at < 0 || static_cast<std::size_t>(at) >= size) return at;
        va_list args;
        va_start(args, fmt);
        const int n = std::vsnprintf(buf + at, size - static_cast<std::size_t>(at), fmt, args);
        va_end(args);
        return n < 0 ? at : at + n;
    };
    int at = 0;
    switch (how) {
        case SuspendedApply::ThreadListFailed:
            append(0, "thread listing is unavailable; nothing written");
            return buf;
        case SuspendedApply::NotFrozen:
            append(0, "could not suspend a stable set of threads (%s, thread %u, %d list(s)); "
                      "nothing written",
                   rep.freeze == freeze::FreezeStatus::ListFailed       ? "thread list failed"
                   : rep.freeze == freeze::FreezeStatus::ThreadFailed   ? "a thread could not be opened or suspended"
                   : rep.freeze == freeze::FreezeStatus::TooManyThreads ? "too many threads"
                                                                         : "new threads kept appearing",
                   static_cast<unsigned>(rep.failed_thread), rep.rounds);
            return buf;
        case SuspendedApply::ContextFailed:
            append(0, "a suspended thread's context could not be read; nothing written");
            return buf;
        case SuspendedApply::Busy:
            append(0, "a thread stayed inside a range to be written after %d tries; nothing written",
                   kSuspendAttempts);
            return buf;
        case SuspendedApply::Done:
            break;
    }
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
    std::uint8_t jump[64]{};
    MakeHookJump(hook_fn, copy_len, jump);
    // Publish the trampoline before the jump exists, so the hook never sees a null original.
    *out_orig_fn = tramp;
    MemoryBarrier();
    const patch::CodeWrite write{"prologue", reinterpret_cast<std::uint8_t*>(target_fn), jump,
                                 expected_prefix, copy_len};
    patch::ApplyResult r{};
    SuspendReport rep{};
    const SuspendedApply how = ApplyCodeWritesSuspended(&write, 1, r, &rep);
    if (how == SuspendedApply::Done && r.ok) {
        return true;
    }
    char msg[512];
    Log("hook: %s", DescribeApplyFailure(how, rep, r, &write, msg, sizeof(msg)));
    if (!r.left_partly_patched()) {
        *out_orig_fn = nullptr;
        VirtualFree(tramp, 0, MEM_RELEASE);
    }
    return false;
}

}  // namespace ds2sbs
