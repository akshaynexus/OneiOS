// SPDX-License-Identifier: MIT
#include "../hosted_transport.hpp"

#include <array>
#include <cassert>
#include <set>

using namespace oneios::arcturus;
namespace engine = ::arcturus::engine;

int owners = 0, lookups = 0;
bool link_gone = false, require_link_closed = false;

int test_surface(uint32_t id, SurfaceLease& v) {
    ++lookups;
    ++owners;
    v.owner = std::shared_ptr<void>(reinterpret_cast<void*>(1), [](void*) { assert(!require_link_closed || link_gone); --owners; });
    v.address = id == 42 ? 0x200000 : 0x200001;
    v.bytes = 16384;
    v.width = v.height = 32;
    v.row_bytes = 128;
    v.format = surface_bgra;
    return 0;
}

class Device final : public Link {
public:
    ~Device() override { link_gone = true; }
    int call(uint32_t op, const std::vector<uint8_t>& in, std::vector<uint8_t>& out) override {
        switch (op) {
        case 0: detail::put64(out, 0, 1); break;
        case 2: detail::put32(out, 0, 1); break;
        case 3:
            if (word(in, 0) == 2) {
                detail::put32(out, 0, 1);
                detail::put32(out, 4, 2);
            } else {
                next_address = wide(in, 48);
                detail::put32(out, 0, next_bo);
                detail::put32(out, 4, next_bo + 100);
                ++next_bo;
            }
            break;
        case 9:
            ++imports;
            assert(wide(in, 0) == 0x200000 && wide(in, 8) == 16384);
            assert(owners && word(in, 32) == 3);
            next_address = wide(in, 48);
            if (import_error)
                return import_error;
            detail::put32(out, 0, next_bo);
            detail::put32(out, 4, next_bo + 100);
            ++next_bo;
            break;
        case 4:
            if (word(in, 0) == 1)
                detail::put64(out, 0, uintptr_t(mailbox.data()));
            else {
                assert(word(in, 0) >= 10 && word(in, 0) < next_bo);
                ++maps;
                detail::put64(out, 0, uintptr_t(bo_memory.data()));
            }
            detail::put64(out, 8, sizeof(mailbox));
            break;
        case 5:
            if (word(in, 16) == 2) {
                mailbox[5] = 0;
                switch (word(in, 32)) {
                case 0xc0186440: {
                    const auto param = word(in, 40);
                    assert(param == 0x0e || param == 0x0f || param == 7);
                    mailbox[8] = param == 0x0e ? 0x100000 : param == 0x0f ? 65536 : 2;
                    mailbox[9] = 0;
                    break;
                }
                case 0xc00c644a: mailbox[8] = next_queue++; break;
                case 0x4004644b: ++queue_closes; break;
                default: assert(false);
                }
                mailbox[0] = word(in, 24);
                break;
            }
            assert(word(in, 16) == 7);
            assert(word(in, 4) == (word(in, 36) == 8 ? 1u : 2u));
            if (!drop_fence)
                detail::put64(out, 0, next_fence++);
            break;
        case 6:
            ++waits;
            return completed.count(wide(in, 8)) ? 0 : ETIMEDOUT;
        case 8: ++closes; return close_error;
        case 11: {
            const auto action = word(in, 12);
            uint64_t ticket = wide(in, 0);
            if (action == 3) {
                detail::put64(out, 0, 0x5375726641636332ull);
                break;
            }
            if (action == 4) {
                assert(!ticket && word(in, 8) == 1);
                assert(word(in, 16) == 42 && word(in, 20) == 1);
                ticket = ++last_ticket;
                live_tickets.insert(ticket);
            } else {
                assert(live_tickets.count(ticket) == 1);
                if (action == 5 && ticket_timeout)
                    return ETIMEDOUT;
                if (action == 6) {
                    live_tickets.erase(ticket);
                    ++ticket_ends;
                } else {
                    assert(action == 5);
                }
            }
            detail::put64(out, 0, ticket);
            break;
        }
        default: assert(false);
        }
        return 0;
    }

    static uint32_t word(const std::vector<uint8_t>& b, size_t at) {
        return uint32_t(b[at]) | uint32_t(b[at + 1]) << 8 |
               uint32_t(b[at + 2]) << 16 | uint32_t(b[at + 3]) << 24;
    }
    static uint64_t wide(const std::vector<uint8_t>& b, size_t at) {
        return word(b, at) | (uint64_t(word(b, at + 4)) << 32);
    }

    std::array<uint32_t, 4096> mailbox{0, 16}, bo_memory{};
    uint32_t next_bo = 10, next_queue = 8;
    uint64_t next_address = 0, next_fence = 0x100000001ull;
    std::set<uint64_t> completed;
    int waits = 0, maps = 0, closes = 0, queue_closes = 0, close_error = 0, imports = 0, import_error = 0;
    bool drop_fence = false;
    bool ticket_timeout = false;
    uint64_t last_ticket = 0;
    int ticket_ends = 0;
    std::set<uint64_t> live_tickets;
};

int main() {
    Device dev;
    VirtioConnection conn(dev);
    Resources r(conn);
    assert(r.initialize(3) == 0);
    uint32_t cmd = 0, pixels = 0, spare = 0, other = 0;
    assert(r.allocate(4096, cmd) == EINVAL);
    assert(r.allocate(16384, cmd) == 0 && dev.next_address == 0x100000);
    assert(r.allocate(16384, pixels) == 0 && dev.next_address == 0x104000);
    assert(r.allocate(16384, spare) == 0 && dev.next_address == 0x108000);
    assert(r.allocate(16384, other) == 0 && dev.next_address == 0x10c000);
    uint32_t first = 0, second = 0, unused = 0;
    assert(r.allocate(16384, unused) == ENOMEM && !unused);
    assert(r.create_queue(0, first) == 0 && first == 8);
    assert(r.create_queue(1, second) == 0 && second == 9);
    assert(r.create_queue(2, unused) == EINVAL && !unused);

    engine::MsmSubmitBo bos[]{{1, cmd, 0}, {2, pixels, 0}};
    assert(r.iova(cmd, bos[0].presumed) == 0);
    assert(r.iova(pixels, bos[1].presumed) == 0);
    engine::MsmSubmitCmd run{1, 0, 0, 16, 0, 0, 0};
    engine::MsmGemSubmit work{};
    work.flags = engine::kPipe3D;
    work.fence_fd = -1;
    work.bos = uintptr_t(bos);
    work.cmds = uintptr_t(&run);
    work.nr_bos = 2;
    work.nr_cmds = 1;
    work.queueid = first;
    assert(r.submit(work) == 0 && work.fence == 1);
    assert(r.submit(work) == 0 && work.fence == 2);
    work.queueid = second;
    assert(r.submit(work) == 0 && work.fence == 1);

    const auto poll = Resources::Clock::now();
    dev.completed.insert(0x100000003ull);
    assert(r.wait(second, 1, poll) == 0);
    assert(r.release(spare, poll) == ETIMEDOUT && dev.closes == 0); // unrelated work still holds the kernel close
    dev.completed.insert(0x100000002ull);
    assert(r.synchronize(pixels, poll) == ETIMEDOUT); // first token still pending
    dev.completed.insert(0x100000001ull);
    assert(r.synchronize(pixels, poll) == 0);
    assert(r.release(spare, poll) == 0 && dev.closes == 1);
    assert(r.allocate(16384, unused) == 0 && dev.next_address == 0x108000);
    assert(r.close_queue(first, poll) == 0 && dev.queue_closes == 1);
    assert(r.release(pixels, poll) == 0 && dev.closes == 2);

    // An ambiguous acknowledgment cannot release any address.
    dev.close_error = EIO;
    assert(r.release(other, poll) == EIO && dev.closes == 3);
    assert(r.release(other, poll) == ENOENT && dev.closes == 3);
    assert(r.allocate(16384, unused) == EINVAL);

    auto fake = std::make_unique<Device>();
    Device* wire = fake.get();
    std::unique_ptr<engine::Transport> transport;
    assert(HostedTransport::open(std::move(fake), transport) == 0);
    uint32_t handle = 0;
    engine::MsmGemNew args{16384, engine::kBoGpuReadOnly, 0};
    assert(transport->call(engine::kGemNew, &args, sizeof(args) - 1) == EINVAL);
    assert(transport->call(engine::kGemNew, &args, sizeof(args)) == 0);
    handle = args.handle;
    assert(transport->map(handle, 16385) == nullptr && wire->maps == 0);
    assert(transport->map(handle, 16384) == wire->bo_memory.data());
    assert(transport->map(handle, 16384) == wire->bo_memory.data() && wire->maps == 1);
    engine::MsmGemInfo info{handle, engine::kInfoGetIova, 0, 0, 0};
    assert(transport->call(engine::kGemInfo, &info, sizeof(info)) == 0 && info.value == 0x100000);
    engine::MsmSubmitQueue queue{0, 0, 0};
    assert(transport->call(engine::kSubmitQueueNew, &queue, sizeof(queue)) == 0);
    engine::MsmSubmitBo ro[]{{3, handle, info.value}};
    work.bos = uintptr_t(ro);
    work.nr_bos = 1;
    work.queueid = queue.id;
    assert(transport->call(engine::kGemSubmit, &work, sizeof(work)) == EPERM);
    ro[0].flags = 1;
    assert(transport->call(engine::kGemSubmit, &work, sizeof(work)) == 0 && work.fence == 1);
    engine::MsmWaitFence wait{};
    wait.fence = work.fence;
    wait.queueid = queue.id;
    assert(transport->call(engine::kWaitFence, &wait, sizeof(wait)) == ETIMEDOUT);
    wire->completed.insert(0x100000001ull);
    assert(transport->call(engine::kWaitFence, &wait, sizeof(wait)) == 0);
    engine::HakiosSurface surface{};
    surface.surface = 42;
    assert(transport->call(engine::kHakiosSurface, &surface, sizeof(surface)) == ENOTSUP);
    engine::DrmGemClose close{handle, 0};
    assert(transport->call(engine::kGemClose, &close, sizeof(close)) == 0);
    transport.reset();

    fake = std::make_unique<Device>();
    wire = fake.get();
    assert(HostedTransport::open(std::move(fake), transport, test_surface) == 0);
    surface.handle = engine::kHakiosDescribe;
    assert(transport->call(engine::kHakiosSurface, &surface, sizeof(surface)) == 0);
    assert(surface.handle == engine::kHakiosDescribe && surface.width == 32 && surface.rowBytes == 128);
    assert(lookups == 1 && !owners && !wire->imports);
    surface.surface = 41;
    surface.handle = 0;
    assert(transport->call(engine::kHakiosSurface, &surface, sizeof(surface)) == ENOTSUP);
    assert(!owners && !wire->imports);
    surface.surface = 42;
    assert(transport->call(engine::kHakiosSurface, &surface, sizeof(surface)) == 0);
    assert(surface.handle && wire->imports == 1 && owners == 1);
    const uint32_t imported = surface.handle;
    surface.handle = 0;
    assert(transport->call(engine::kHakiosSurface, &surface, sizeof(surface)) == 0);
    assert(surface.handle == imported && lookups == 3 && wire->imports == 1 && owners == 1);
    queue.id = 0;
    assert(transport->call(engine::kSubmitQueueNew, &queue, sizeof(queue)) == 0);
    info.handle = imported;
    assert(transport->call(engine::kGemInfo, &info, sizeof(info)) == 0);
    ro[0] = {1, imported, info.value};
    work.queueid = queue.id;
    assert(transport->call(engine::kGemSubmit, &work, sizeof(work)) == ENOTSUP); // writer synchronization not enabled
    close.handle = imported;
    assert(transport->call(engine::kGemClose, &close, sizeof(close)) == 0);
    assert(wire->closes == 1 && owners == 0);

    surface.handle = 0;
    wire->import_error = EIO;
    link_gone = false;
    assert(transport->call(engine::kHakiosSurface, &surface, sizeof(surface)) == EIO);
    assert(!surface.handle && owners == 1); // failed import remains retained until teardown
    require_link_closed = true;
    transport.reset();
    assert(link_gone && owners == 0);

    // This injection is only used by the host harness. Real shared rendering
    // stays disabled until all writers and CPU access honor strict ordering.
    require_link_closed = false;
    Device strict;
    VirtioConnection strict_conn(strict);
    SurfaceTickets tickets(strict);
    assert(tickets.negotiate() == 0);
    Resources guarded(strict_conn, &tickets);
    assert(guarded.initialize(3) == 0);
    assert(guarded.create_queue(0, first) == 0);
    assert(guarded.allocate(16384, cmd) == 0);
    surface.handle = 0;
    assert(guarded.surface(surface, test_surface) == 0);
    bos[0] = {1, cmd, 0};
    bos[1] = {2, surface.handle, 0};
    assert(guarded.iova(cmd, bos[0].presumed) == 0);
    assert(guarded.iova(surface.handle, bos[1].presumed) == 0);
    work.bos = uintptr_t(bos);
    work.nr_bos = 2;
    work.queueid = first;

    strict.ticket_timeout = true;
    assert(guarded.submit(work) == ETIMEDOUT && !work.fence);
    assert(strict.ticket_ends == 1 && strict.live_tickets.empty());
    assert(strict.next_fence == 0x100000001ull); // No host submit.
    strict.ticket_timeout = false;
    assert(guarded.submit(work) == 0 && work.fence == 1);
    assert(strict.live_tickets.size() == 1 && owners == 1);
    assert(guarded.wait(first, 1, poll) == ETIMEDOUT && strict.ticket_ends == 1);
    assert(guarded.submit(work) == ETIMEDOUT && !work.fence); // Prior ticket still owns the surface.
    assert(strict.live_tickets.size() == 1 && strict.last_ticket == 2);
    strict.completed.insert(0x100000001ull);
    assert(guarded.wait(first, 1, poll) == 0 && strict.ticket_ends == 2);
    assert(strict.live_tickets.empty() && owners == 1);

    strict.drop_fence = true;
    assert(guarded.submit(work) == EPROTO && !work.fence);
    assert(strict.live_tickets.size() == 1 && owners == 1);
    assert(guarded.release(surface.handle, poll) == ENOENT && strict.closes == 0);
}
