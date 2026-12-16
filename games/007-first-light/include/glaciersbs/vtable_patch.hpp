/**
 * @file vtable_patch.hpp
 * @brief A small record of vtable slots this DLL replaced, so they can be put back (#294).
 *
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Header-only and free of Windows headers: the page-protection step is passed in as a callable
 * `bool(void** entry, void* value)` that writes one slot and returns whether it succeeded. The DLL
 * passes a VirtualProtect-based writer; `tools/re/test_007_glacier.py` builds a host test with a fake
 * one to cover the failure paths.
 */

#pragma once

#include <cstddef>

namespace glaciersbs {

template <std::size_t Capacity>
class VtablePatchSet {
public:
    /** @brief Replaces `entry` with `hook` through `write` and records the old value. */
    template <typename Writer>
    bool Patch(void** entry, void* hook, void** out_original, Writer&& write) noexcept {
        if (count_ >= Capacity || entry == nullptr) return false;
        void* const original = *entry;
        // Publish the original first: once `write` lands, the game may call the hook at once.
        if (out_original != nullptr) *out_original = original;
        if (!write(entry, hook)) {
            if (out_original != nullptr) *out_original = nullptr;
            return false;
        }
        records_[count_++] = {entry, original};
        return true;
    }

    /**
     * @brief Puts back every recorded slot, newest first. A record is dropped only after its slot
     *        was written back; one that fails stays recorded, and the result is false.
     */
    template <typename Writer>
    bool RestoreAll(Writer&& write) noexcept {
        std::size_t kept = 0;
        Record failed[Capacity]{};
        while (count_ > 0) {
            const Record r = records_[--count_];
            if (!write(r.entry, r.original)) failed[kept++] = r;
        }
        for (std::size_t i = 0; i < kept; ++i) records_[count_++] = failed[kept - 1 - i];
        return count_ == 0;
    }

    [[nodiscard]] std::size_t Count() const noexcept { return count_; }

private:
    struct Record {
        void** entry = nullptr;
        void* original = nullptr;
    };
    Record records_[Capacity]{};
    std::size_t count_ = 0;
};

}  // namespace glaciersbs
