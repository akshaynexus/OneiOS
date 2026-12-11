// SPDX-License-Identifier: MIT
#include "iokit_link.hpp"

#include <IOKit/IOKitLib.h>
#include <mach/mach.h>
#include <algorithm>
#include <new>

namespace oneios::arcturus {
namespace {

int errno_for(kern_return_t kr) {
    switch (kr) {
    case KERN_SUCCESS: return 0;
    case kIOReturnNoMemory: return ENOMEM;
    case kIOReturnBadArgument: return EINVAL;
    case kIOReturnBusy: return EBUSY;
    case kIOReturnNoResources: return ENOSPC;
    case kIOReturnTimeout: return ETIMEDOUT;
    case kIOReturnNotPermitted: return EPERM;
    case kIOReturnUnsupported: return ENOTSUP;
    case kIOReturnNotFound: return ENOENT;
    default: return EIO;
    }
}

class IokitLink final : public Link {
public:
    IokitLink(io_connect_t connection, uint32_t selector) : connection_(connection), selector_(selector) {}
    ~IokitLink() override { IOServiceClose(connection_); }

    int call(uint32_t op, const std::vector<uint8_t>& input, std::vector<uint8_t>& reply) override {
        if ((op > 9 && op != 11) || input.size() > 65536 + 32)
            return EINVAL;
        std::vector<uint8_t> wire(8 + input.size());
        detail::put32(wire, 0, 0x4e544e4c);
        detail::put32(wire, 4, 0x7200 + op);
        std::copy(input.begin(), input.end(), wire.begin() + 8);
        size_t count = reply.size();
        kern_return_t kr = IOConnectCallStructMethod(connection_, selector_, wire.data(), wire.size(),
                                                      reply.empty() ? nullptr : reply.data(),
                                                      reply.empty() ? nullptr : &count);
        if (int e = errno_for(kr))
            return e;
        return count == reply.size() ? 0 : EPROTO;
    }

private:
    const io_connect_t connection_;
    const uint32_t selector_;
};

} // namespace

int open_iokit_link(uint32_t selector, std::unique_ptr<Link>& out) {
    if (out)
        return EINVAL;
    io_service_t service = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("IOAcceleratorES"));
    if (!service)
        return ENODEV;
    io_connect_t connection = 0;
    kern_return_t kr = IOServiceOpen(service, mach_task_self(), 0x4149, &connection);
    IOObjectRelease(service);
    if (int e = errno_for(kr))
        return e;
    auto* link = new (std::nothrow) IokitLink(connection, selector);
    if (!link) {
        IOServiceClose(connection);
        return ENOMEM;
    }
    out.reset(link);
    return 0;
}

} // namespace oneios::arcturus
