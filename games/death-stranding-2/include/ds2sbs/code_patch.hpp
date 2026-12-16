// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) all-or-nothing code writes with rollback (#446).
//
// `ApplyAll` writes a batch of code changes through a `CodeWriter`. If write k fails, writes
// 0..k-1 (and k itself if it changed bytes before failing) are put back in reverse order, and
// every restore that fails is reported by index, so the caller can say exactly which sites were
// left patched. It allocates nothing and takes no lock: the Windows caller runs it while every
// other thread in the process is suspended. Plain C++ so the host tests can inject failures.

#pragma once

#include <cstddef>
#include <cstdint>

namespace ds2sbs::patch {

enum class WriteStatus : std::uint8_t {
    Ok,
    FailedUnchanged,  // nothing was written (e.g. the page could not be unprotected)
    FailedChanged,    // the bytes were written, then a later step failed (restore protection, flush)
};

class CodeWriter {
public:
    virtual ~CodeWriter() = default;
    virtual WriteStatus Write(std::uint8_t* at, const std::uint8_t* bytes, std::size_t n) noexcept = 0;
};

struct CodeWrite {
    const char* name;
    std::uint8_t* at;
    const std::uint8_t* new_bytes;
    const std::uint8_t* old_bytes;
    std::size_t len;
};

inline constexpr std::size_t kMaxWrites = 64;
inline constexpr std::size_t kNoIndex = static_cast<std::size_t>(-1);

struct ApplyResult {
    bool ok = false;
    bool too_many = false;                    // more than kMaxWrites; nothing written
    std::size_t failed_index = kNoIndex;      // the write that failed
    WriteStatus failed_status = WriteStatus::Ok;
    std::size_t restore_failed[kMaxWrites]{};  // indices whose original bytes could not be put back
    std::size_t restore_failed_count = 0;

    [[nodiscard]] constexpr bool left_partly_patched() const noexcept {
        return restore_failed_count != 0;
    }
};

[[nodiscard]] inline ApplyResult ApplyAll(CodeWriter& writer, const CodeWrite* writes,
                                          std::size_t n) noexcept {
    ApplyResult r{};
    if (n > kMaxWrites) {
        r.too_many = true;
        return r;
    }
    for (std::size_t i = 0; i < n; ++i) {
        const WriteStatus s = writer.Write(writes[i].at, writes[i].new_bytes, writes[i].len);
        if (s == WriteStatus::Ok) {
            continue;
        }
        r.failed_index = i;
        r.failed_status = s;
        std::size_t undo = s == WriteStatus::FailedChanged ? i + 1 : i;
        while (undo > 0) {
            --undo;
            if (writer.Write(writes[undo].at, writes[undo].old_bytes, writes[undo].len) !=
                WriteStatus::Ok) {
                r.restore_failed[r.restore_failed_count++] = undo;
            }
        }
        return r;
    }
    r.ok = true;
    return r;
}

}  // namespace ds2sbs::patch
