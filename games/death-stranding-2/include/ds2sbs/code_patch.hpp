// SPDX-License-Identifier: GPL-3.0-only
// Flat to 3D — Death Stranding 2 (`steam:3280350`) all-or-nothing code writes with rollback (#446).
//
// `ApplyAll` writes a batch of code changes through a `Memory` interface as one transaction:
// - each page's ORIGINAL protection is recorded on its first unprotect in the transaction and is
//   never re-captured (a later write to the same page would only see RWX);
// - if a write fails, every write already made is put back in reverse order, and the pages get
//   their original protection back;
// - on success every page gets its original protection back; if that fails the whole batch is
//   rolled back, so success is never reported while a page is still RWX;
// - every byte restore and every page protection that could not be put back is reported.
// It allocates nothing and takes no lock: the Windows caller runs it while every other thread in
// the process is suspended. Plain C++ so the host tests can inject failures.

#pragma once

#include <cstddef>
#include <cstdint>

namespace ds2sbs::patch {

inline constexpr std::uint32_t kProtExecuteReadWrite = 0x40;  // PAGE_EXECUTE_READWRITE

class Memory {
public:
    virtual ~Memory() = default;
    [[nodiscard]] virtual std::size_t PageSize() const noexcept = 0;
    /// Sets the protection of one page; `old` (may be null) receives the previous one.
    virtual bool Protect(std::uintptr_t page, std::uint32_t prot, std::uint32_t* old) noexcept = 0;
    virtual void Copy(std::uint8_t* at, const std::uint8_t* bytes, std::size_t n) noexcept = 0;
    virtual bool Flush(const std::uint8_t* at, std::size_t n) noexcept = 0;
};

struct CodeWrite {
    const char* name;
    std::uint8_t* at;
    const std::uint8_t* new_bytes;
    const std::uint8_t* old_bytes;
    std::size_t len;
};

inline constexpr std::size_t kMaxWrites = 64;
inline constexpr std::size_t kMaxPages = 2 * kMaxWrites;
inline constexpr std::size_t kNoIndex = static_cast<std::size_t>(-1);

enum class FailStep : std::uint8_t {
    None,
    Unprotect,         // a page of write `failed_index` could not be made writable
    Flush,             // write `failed_index` was made but its flush failed
    ProtectRestore,    // all writes made, a page's original protection could not be restored
    TooMany,           // more writes or pages than the fixed tables hold; nothing written
};

struct ApplyResult {
    bool ok = false;
    FailStep failed_step = FailStep::None;
    std::size_t failed_index = kNoIndex;
    std::size_t restore_failed[kMaxWrites]{};  // writes whose original bytes could not be put back
    std::size_t restore_failed_count = 0;
    std::uintptr_t protect_failed[kMaxPages]{};  // pages left without their original protection
    std::size_t protect_failed_count = 0;

    [[nodiscard]] constexpr bool left_partly_patched() const noexcept {
        return restore_failed_count != 0;
    }
    [[nodiscard]] constexpr std::size_t rollback_failures() const noexcept {
        return restore_failed_count + protect_failed_count;
    }
};

namespace detail {

struct PageState {
    std::uintptr_t page;
    std::uint32_t original;  // captured once, on the first unprotect
    bool writable;           // currently RWX (or state unknown after a failed restore)
};

struct PageTable {
    PageState pages[kMaxPages]{};
    std::size_t count = 0;

    PageState* Find(std::uintptr_t page) noexcept {
        for (std::size_t i = 0; i < count; ++i) {
            if (pages[i].page == page) return &pages[i];
        }
        return nullptr;
    }
};

}  // namespace detail

[[nodiscard]] inline ApplyResult ApplyAll(Memory& mem, const CodeWrite* writes,
                                          std::size_t n) noexcept {
    ApplyResult r{};
    if (n > kMaxWrites) {
        r.failed_step = FailStep::TooMany;
        return r;
    }
    const std::uintptr_t page_size = mem.PageSize();
    detail::PageTable table;
    std::size_t written = 0;  // writes whose bytes may have changed

    auto first_page = [&](const CodeWrite& w) {
        return reinterpret_cast<std::uintptr_t>(w.at) & ~(page_size - 1);
    };
    auto last_page = [&](const CodeWrite& w) {
        return (reinterpret_cast<std::uintptr_t>(w.at) + w.len - 1) & ~(page_size - 1);
    };

    bool failed = false;
    for (std::size_t i = 0; i < n && !failed; ++i) {
        const CodeWrite& w = writes[i];
        for (std::uintptr_t p = first_page(w); p <= last_page(w); p += page_size) {
            detail::PageState* ps = table.Find(p);
            if (ps != nullptr) {
                if (!ps->writable) {  // cannot happen before the success path; be safe
                    if (!mem.Protect(p, kProtExecuteReadWrite, nullptr)) {
                        failed = true;
                        break;
                    }
                    ps->writable = true;
                }
                continue;
            }
            if (table.count == kMaxPages) {
                r.failed_step = FailStep::TooMany;
                failed = true;
                break;
            }
            std::uint32_t original = 0;
            if (!mem.Protect(p, kProtExecuteReadWrite, &original)) {
                failed = true;
                break;
            }
            table.pages[table.count++] = detail::PageState{p, original, true};
        }
        if (failed) {
            if (r.failed_step == FailStep::None) r.failed_step = FailStep::Unprotect;
            r.failed_index = i;
            break;
        }
        mem.Copy(w.at, w.new_bytes, w.len);
        written = i + 1;
        if (!mem.Flush(w.at, w.len)) {
            r.failed_step = FailStep::Flush;
            r.failed_index = i;
            failed = true;
        }
    }

    if (!failed) {
        // Success path: every page back to its original protection, or roll everything back.
        for (std::size_t k = 0; k < table.count; ++k) {
            detail::PageState& ps = table.pages[k];
            if (mem.Protect(ps.page, ps.original, nullptr)) {
                ps.writable = false;
            } else if (!failed) {
                r.failed_step = FailStep::ProtectRestore;
                failed = true;  // keep going: the remaining pages still get their protection back
            }
        }
        if (!failed) {
            r.ok = true;
            return r;
        }
    }

    // Rollback: put back every write made, newest first.
    while (written > 0) {
        --written;
        const CodeWrite& w = writes[written];
        bool can_write = true;
        for (std::uintptr_t p = first_page(w); p <= last_page(w); p += page_size) {
            detail::PageState* ps = table.Find(p);
            if (ps == nullptr) {
                can_write = false;  // never unprotected, so never written
                break;
            }
            if (!ps->writable) {
                if (mem.Protect(p, kProtExecuteReadWrite, nullptr)) {  // old value not re-captured
                    ps->writable = true;
                } else {
                    can_write = false;
                    break;
                }
            }
        }
        if (!can_write) {
            r.restore_failed[r.restore_failed_count++] = written;
            continue;
        }
        mem.Copy(w.at, w.old_bytes, w.len);
        if (!mem.Flush(w.at, w.len)) {
            r.restore_failed[r.restore_failed_count++] = written;
        }
    }
    for (std::size_t k = 0; k < table.count; ++k) {
        detail::PageState& ps = table.pages[k];
        if (!ps.writable) continue;
        if (mem.Protect(ps.page, ps.original, nullptr)) {
            ps.writable = false;
        } else {
            r.protect_failed[r.protect_failed_count++] = ps.page;
        }
    }
    return r;
}

}  // namespace ds2sbs::patch
