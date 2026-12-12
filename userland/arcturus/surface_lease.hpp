// SPDX-License-Identifier: MIT
#pragma once

#include <cstdint>
#include <memory>

namespace oneios::arcturus {

// The provider must retain an authorized IOSurface and pin its use count.
// The address/size describe the entire mapped allocation, not a plane pointer.
struct SurfaceLease {
    std::shared_ptr<void> owner;
    uintptr_t address = 0;
    uint64_t bytes = 0;
    uint32_t width = 0;
    uint32_t height = 0;
    uint32_t row_bytes = 0;
    uint32_t format = 0;
    uint32_t planes = 0;
};

using SurfaceLookup = int (*)(uint32_t id, SurfaceLease& out);

constexpr uint64_t surface_page = 16384;
constexpr uint64_t surface_max_bytes = 256ull << 20;
constexpr uint32_t surface_bgra = 0x42475241;

inline bool valid_surface(const SurfaceLease& s) {
    // The first backend only accepts packed BGRA (no row offset or planes).
    // Never page-round a pointer/range into memory outside the allocation.
    if (!s.owner || !s.address || !s.bytes || s.bytes > surface_max_bytes ||
        ((s.address | s.bytes) & (surface_page - 1)) || s.bytes > UINTPTR_MAX - s.address ||
        s.planes || s.format != surface_bgra || !s.width || !s.height || !s.row_bytes)
        return false;
    const auto row_payload = uint64_t(s.width) * 4;
    return s.row_bytes >= row_payload && uint64_t(s.height) <= s.bytes / s.row_bytes;
}

// Objective-C++ is not required. Linked against IOSurface and CoreFoundation
// only for an experimental Darwin build, not the stock renderer.
int lookup_iosurface(uint32_t id, SurfaceLease& out);
} // namespace oneios::arcturus
