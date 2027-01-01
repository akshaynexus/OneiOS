// SPDX-License-Identifier: MIT
#include <cassert>
#include <cstdint>
#include <cstring>

using IOReturn = int;
enum { kIOReturnSuccess, kIOReturnBadArgument, kIOReturnNoResources,
       kIOReturnNotPermitted, kIOReturnTimeout, kIOReturnUnsupported };
constexpr uint32_t MaxSurfaceUses = 8, MaxSurfacesPerCall = 4;
constexpr unsigned kMillisecondScale = 1;
constexpr int THREAD_UNINT = 0, THREAD_TIMED_OUT = 1;
unsigned droidvm_surface_read_wait_ms = 10;
unsigned droidvm_surface_stats[4]{};
struct Client {};
struct IOLock {};
using Sleep = void (*)();
Sleep during_sleep = nullptr;
void IOLockLock(IOLock*) {}
void IOLockUnlock(IOLock*) {}
void IOLockWakeup(IOLock*, void*, bool) {}
void clock_interval_to_deadline(unsigned, unsigned, uint64_t* value) { *value = 1; }
int IOLockSleepDeadline(IOLock*, void*, uint64_t, int) {
    if (during_sleep) during_sleep();
    return THREAD_TIMED_OUT;
}
// ONEIOS_INSERT_GUEST_HANDLERS
int main() {
    IOLock lock;
    Client first, second, unrelated;
    gSurfaceLock = &lock;
    const auto call = [&](Client& c, uint32_t op, uint64_t ticket, uint32_t count,
                           const SurfaceRecord* records, uint64_t& reply) {
        return strictSurfaceAccess(&c, op, ticket, count, reinterpret_cast<const uint8_t*>(records), &lock, reply);
    };
    uint64_t reply = 0;
    assert(call(first, SurfaceAskStrict, 0, 0, nullptr, reply) == 0 && reply == SurfaceStrictAnswer);
    SurfaceRecord invalid[]{{1, 1}, {0, 0}};
    assert(call(first, SurfaceBeginStrict, 0, 2, invalid, reply) == kIOReturnBadArgument);
    SurfaceRecord duplicate[]{{1, 0}, {1, 1}};
    assert(call(first, SurfaceBeginStrict, 0, 2, duplicate, reply) == kIOReturnBadArgument);
    assert(gSurfaceUseCount == 0 && gStrictSurfaceUseCount == 0 && gSurfaceTickets == 0);
    SurfaceRecord write[]{{1, 1}};
    assert(call(first, SurfaceBeginStrict, 0, 1, write, reply) == 0);
    const uint64_t writer = reply;
    SurfaceRecord read[]{{1, 0}};
    assert(call(second, SurfaceBeginStrict, 0, 1, read, reply) == 0);
    const uint64_t reader = reply;
    assert(call(unrelated, SurfaceWaitStrict, reader, 0, nullptr, reply) == kIOReturnNotPermitted && !reply);
    assert(call(unrelated, SurfaceEndStrict, writer, 0, nullptr, reply) == kIOReturnNotPermitted && !reply);
    assert(call(second, SurfaceWaitStrict, reader, 0, nullptr, reply) == kIOReturnTimeout && !reply);
    assert(gSurfaceUseCount == 2);
    assert(call(first, SurfaceEndStrict, writer, 0, nullptr, reply) == 0 && reply == writer);
    assert(call(second, SurfaceWaitStrict, reader, 0, nullptr, reply) == 0 && reply == reader);
    assert(call(second, SurfaceEndStrict, reader, 0, nullptr, reply) == 0);
    assert(gSurfaceUseCount == 0 && gStrictSurfaceUseCount == 0);

    SurfaceRecord group[]{{1, 0}, {2, 0}, {3, 0}, {4, 0}};
    assert(call(first, SurfaceBeginStrict, 0, 4, group, reply) == 0);
    assert(call(second, SurfaceBeginStrict, 0, 3, group, reply) == 0);
    const uint64_t serial = gSurfaceTickets;
    assert(call(unrelated, SurfaceBeginStrict, 0, 2, group, reply) == kIOReturnNoResources && !reply);
    assert(gSurfaceUseCount == 7 && gStrictSurfaceUseCount == 7 && gSurfaceTickets == serial);
    assert(endSurfaceUses(&first, 0) == 4); // client teardown
    assert(gSurfaceUseCount == 3 && gStrictSurfaceUseCount == 3);
}
