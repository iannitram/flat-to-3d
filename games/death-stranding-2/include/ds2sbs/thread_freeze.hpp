// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) a stable set of suspended threads (#446).
//
// `FreezeStable` suspends every other thread of the process and loops until a fresh thread list
// finds no thread it has not already suspended, so a thread created after the first list cannot
// escape. Any list error, or any thread that cannot be suspended, refuses the whole freeze. Fixed
// tables only: no allocation and no lock, because suspended threads may hold the heap. Plain C++
// so the host tests can drive it with fake thread lists.

#pragma once

#include <cstddef>
#include <cstdint>

namespace ds2sbs::freeze {

inline constexpr std::size_t kMaxThreads = 1024;
inline constexpr int kMaxRounds = 6;

struct ThreadIds {
    std::uint32_t ids[kMaxThreads]{};
    std::size_t count = 0;

    [[nodiscard]] bool Contains(std::uint32_t id) const noexcept {
        for (std::size_t i = 0; i < count; ++i) {
            if (ids[i] == id) return true;
        }
        return false;
    }
};

enum class SuspendStatus : std::uint8_t {
    Ok,
    Exited,  // the thread ended between the list and the open; nothing to suspend
    Failed,
};

class ThreadApi {
public:
    virtual ~ThreadApi() = default;
    /// All thread ids of this process; false on any enumeration error or overflow.
    virtual bool Snapshot(ThreadIds& out) noexcept = 0;
    /// Opens and suspends one thread; on Ok it joins the set `ReadRip` / `ResumeAll` work on.
    virtual SuspendStatus Suspend(std::uint32_t id) noexcept = 0;
    virtual void ResumeAll() noexcept = 0;
};

enum class FreezeStatus : std::uint8_t {
    Frozen,
    ListFailed,
    ThreadFailed,
    TooManyThreads,
    Unstable,  // new threads kept appearing for kMaxRounds lists
};

struct FreezeResult {
    FreezeStatus status = FreezeStatus::ListFailed;
    std::uint32_t failed_id = 0;
    int rounds = 0;
};

/// On anything but `Frozen`, every thread suspended so far has been resumed.
[[nodiscard]] inline FreezeResult FreezeStable(ThreadApi& api, std::uint32_t self, ThreadIds& list,
                                               ThreadIds& frozen, ThreadIds& exited) noexcept {
    FreezeResult r{};
    frozen.count = 0;
    exited.count = 0;
    for (int round = 0; round < kMaxRounds; ++round) {
        r.rounds = round + 1;
        if (!api.Snapshot(list)) {
            r.status = FreezeStatus::ListFailed;
            api.ResumeAll();
            return r;
        }
        bool found_new = false;
        for (std::size_t i = 0; i < list.count; ++i) {
            const std::uint32_t id = list.ids[i];
            if (id == self || frozen.Contains(id) || exited.Contains(id)) {
                continue;
            }
            found_new = true;
            const SuspendStatus s = api.Suspend(id);
            if (s == SuspendStatus::Ok) {
                if (frozen.count == kMaxThreads) {
                    r.status = FreezeStatus::TooManyThreads;
                    api.ResumeAll();
                    return r;
                }
                frozen.ids[frozen.count++] = id;
            } else if (s == SuspendStatus::Exited) {
                if (exited.count < kMaxThreads) exited.ids[exited.count++] = id;
            } else {
                r.status = FreezeStatus::ThreadFailed;
                r.failed_id = id;
                api.ResumeAll();
                return r;
            }
        }
        if (!found_new) {
            r.status = FreezeStatus::Frozen;
            return r;
        }
    }
    r.status = FreezeStatus::Unstable;
    api.ResumeAll();
    return r;
}

}  // namespace ds2sbs::freeze
