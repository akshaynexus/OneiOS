// SPDX-License-Identifier: MIT
#include "surface_lease.hpp"

#include <IOSurface/IOSurface.h>
#include <cerrno>

namespace oneios::arcturus {

int lookup_iosurface(uint32_t id, SurfaceLease& out) {
    if (!id || out.owner)
        return EINVAL;
    IOSurfaceRef surface = IOSurfaceLookup(id);
    if (!surface)
        return ENOENT;
    // IOSurfaceLookup already retains the object. A use count separately
    // tells surface pools not to recycle it while our buffer owns it.
    IOSurfaceIncrementUseCount(surface);
    const auto release = [surface](void*) {
        IOSurfaceDecrementUseCount(surface);
        CFRelease(surface);
    };
    SurfaceLease s;
    s.owner = std::shared_ptr<void>(const_cast<void*>(static_cast<const void*>(surface)), release);
    if (IOSurfaceGetID(surface) != id)
        return EPROTO;
    const auto width = IOSurfaceGetWidth(surface);
    const auto height = IOSurfaceGetHeight(surface);
    const auto stride = IOSurfaceGetBytesPerRow(surface);
    if (width > UINT32_MAX || height > UINT32_MAX || stride > UINT32_MAX ||
        IOSurfaceGetPlaneCount(surface) != 0 || IOSurfaceGetBytesPerElement(surface) != 4)
        return ENOTSUP;
    s.address = reinterpret_cast<uintptr_t>(IOSurfaceGetBaseAddress(surface));
    s.bytes = IOSurfaceGetAllocSize(surface);
    s.width = static_cast<uint32_t>(width);
    s.height = static_cast<uint32_t>(height);
    s.row_bytes = static_cast<uint32_t>(stride);
    s.format = IOSurfaceGetPixelFormat(surface);
    if (!valid_surface(s))
        return ENOTSUP;
    out = std::move(s);
    return 0;
}

} // namespace oneios::arcturus
