// SPDX-License-Identifier: MIT
#pragma once

#include "submit_from_arcturus.hpp"
#include "surface_lease.hpp"
#include "surface_tickets.hpp"
#include "virtio_connection.hpp"

#include <map>

namespace oneios::arcturus {

// Serialized by the engine Transport that owns this native context. Resources
// remain resident until all their queue fences retire AND GEM_CLOSE succeeds.
class Resources {
public:
    using Clock = std::chrono::steady_clock;
    using Deadline = Clock::time_point;

    // Only an isolated, fully strict producer/consumer set may inject a negotiated
    // ticket client. The production transport never supplies one yet.
    explicit Resources(VirtioConnection& conn, SurfaceTickets* isolated_tickets = nullptr)
        : conn_(conn), tickets_(isolated_tickets && &isolated_tickets->link_ == &conn.link_
                                  ? isolated_tickets : nullptr) {}
    Resources(const Resources&) = delete;
    Resources& operator=(const Resources&) = delete;

    int initialize(uint32_t rings) {
        if (base_ || rings < 2 || rings > 64)
            return EINVAL;
        if (const int e = conn_.initialize(rings))
            return e;
        if (const int e = conn_.open_control())
            return e;
        uint64_t base = 0, bytes = 0, priorities = 0;
        if (const int e = conn_.va_aperture(base, bytes))
            return e;
        if (const int e = conn_.get_param(7, priorities))
            return e;
        if (!priorities || priorities >= rings)
            return ENOTSUP;
        priorities_ = static_cast<uint32_t>(priorities);
        base_ = base;
        limit_ = base + bytes;
        return 0;
    }

    int allocate(uint64_t bytes, uint32_t& handle, bool gpu_read_only = false) {
        return allocate_impl(bytes, handle, gpu_read_only, 0, {});
    }

    int surface(::arcturus::engine::HakiosSurface& args, SurfaceLookup lookup) {
        using ::arcturus::engine::kHakiosDescribe;
        if (failed_ || !base_ || !args.surface)
            return EINVAL;
        if (!lookup)
            return ENOTSUP;
        const bool describe = args.handle == kHakiosDescribe;
        if (args.handle && !describe)
            return EINVAL;
        const auto cached = surface_handles_.find(args.surface);
        if (cached != surface_handles_.end()) {
            describe_surface(args, bos_.at(cached->second).lease);
            if (!describe)
                args.handle = cached->second;
            return 0;
        }
        SurfaceLease lease;
        if (const int e = lookup(args.surface, lease))
            return e;
        if (!valid_surface(lease))
            return ENOTSUP;
        describe_surface(args, lease);
        if (describe)
            return 0;
        const uint64_t bytes = lease.bytes;
        return allocate_impl(bytes, args.handle, false, args.surface, std::move(lease));
    }

    int mapping(uint32_t handle, uint64_t bytes, void*& address) {
        address = nullptr;
        auto b = bos_.find(handle);
        if (failed_ || b == bos_.end() || !bytes || bytes > b->second.blob.bytes)
            return EINVAL;
        if (!b->second.mapping) {
            if (const int e = conn_.map(b->second.blob, b->second.mapping))
                return e;
        }
        address = b->second.mapping;
        return 0;
    }

    int iova(uint32_t handle, uint64_t& address) const {
        address = 0;
        const auto b = bos_.find(handle);
        if (failed_ || b == bos_.end())
            return ENOENT;
        address = b->second.iova;
        return 0;
    }

    int synchronize(uint32_t handle, Deadline deadline) {
        const auto b = bos_.find(handle);
        if (failed_ || b == bos_.end())
            return ENOENT;
        auto& pending = b->second.last;
        while (!pending.empty()) {
            auto p = pending.begin();
            if (const int e = wait(p->first, p->second, deadline))
                return e;
            pending.erase(p);
        }
        return 0;
    }

    int release(uint32_t handle, Deadline deadline) {
        auto b = bos_.find(handle);
        if (failed_ || b == bos_.end())
            return ENOENT;
        // The pinned guest kernel defers GEM_CLOSE while *any* context
        // submission remains pending, even if it did not use this BO.
        // Do not recycle the address on a deferred close acknowledgment.
        for (const auto& entry : queues_) {
            if (entry.second.issued == entry.second.retired)
                continue;
            if (const int e = wait(entry.first, entry.second.issued, deadline))
                return e;
        }
        if (const int e = conn_.close(b->second.blob)) {
            failed_ = true; // Close may have reached the host despite the error.
            return e;
        }
        addresses_.erase(b->second.iova);
        if (b->second.surface)
            surface_handles_.erase(b->second.surface);
        bos_.erase(b);
        return 0;
    }

    int create_queue(uint32_t priority, uint32_t& id) {
        id = 0;
        if (failed_ || !priorities_ || priority >= priorities_)
            return EINVAL;
        uint32_t native = 0;
        if (const int e = conn_.create_queue(priority, native))
            return e;
        if (!queues_.emplace(native, Queue{priority + 1, 0, 0, {}}).second) {
            failed_ = true;
            return EPROTO;
        }
        id = native;
        return 0;
    }

    int close_queue(uint32_t id, Deadline deadline) {
        auto q = queues_.find(id);
        if (failed_ || q == queues_.end())
            return ENOENT;
        if (q->second.issued != q->second.retired) {
            if (const int e = wait(id, q->second.issued, deadline))
                return e;
        }
        if (const int e = conn_.close_queue(id)) {
            failed_ = true;
            return e;
        }
        for (auto& entry : bos_)
            entry.second.last.erase(id);
        queues_.erase(q);
        return 0;
    }

    int submit(::arcturus::engine::MsmGemSubmit& work) {
        work.fence = 0;
        auto q = queues_.find(work.queueid);
        if (failed_ || q == queues_.end())
            return ENOENT;
        auto& queue = q->second;
        if (queue.issued == UINT32_MAX || queue.pending.size() == max_pending)
            return EOVERFLOW;
        const uint32_t stamp = queue.issued + 1;
        std::vector<Buffer*> used;
        std::vector<uint8_t> wire;
        const auto resolve = [&](uint32_t handle, SubmitResource& r) {
            const auto b = bos_.find(handle);
            if (b == bos_.end())
                return false;
            r = {b->second.blob.resource, 0, b->second.iova, b->second.blob.bytes};
            used.push_back(&b->second);
            return true;
        };
        if (const int e = encode_arcturus_submit(work, 0, stamp, resolve, wire))
            return e;
        const auto* table = reinterpret_cast<const ::arcturus::engine::MsmSubmitBo*>(uintptr_t(work.bos));
        std::map<uint32_t, bool> surfaces;
        for (size_t i = 0; i < used.size(); ++i) {
            const bool write = (table[i].flags & 2) != 0;
            if (used[i]->surface && !tickets_)
                return ENOTSUP;
            if (used[i]->gpu_read_only && write)
                return EPERM;
            if (used[i]->surface)
                surfaces[used[i]->surface] |= write;
        }
        uint64_t ticket = 0;
        if (!surfaces.empty()) {
            if (const int e = begin_surfaces(surfaces, ticket))
                return e;
        }
        // Track before handing work to the host. An ambiguous submission keeps
        // both the ticket and the surface lease pinned for connection teardown.
        auto& token = queue.pending.emplace(stamp, Pending{0, ticket}).first->second.fence;
        for (auto* b : used)
            b->last[work.queueid] = stamp;
        if (const int e = conn_.submit(queue.ring, wire, token)) {
            failed_ = true;
            return e;
        }
        queue.issued = stamp;
        work.fence = stamp;
        return 0;
    }

    int wait(uint32_t id, uint32_t stamp, Deadline deadline) {
        auto q = queues_.find(id);
        if (failed_ || q == queues_.end() || !stamp || stamp > q->second.issued)
            return EINVAL;
        auto& queue = q->second;
        if (stamp <= queue.retired)
            return 0;
        // Wait every outstanding transport token through the requested one.
        // Do not infer completion in another queue merely from its ring index.
        while (!queue.pending.empty() && queue.pending.begin()->first <= stamp) {
            const auto item = queue.pending.begin();
            const auto remaining = std::chrono::duration_cast<std::chrono::nanoseconds>(
                deadline - Clock::now()).count();
            if (const int e = conn_.wait(queue.ring, item->second.fence, remaining > 0 ? uint64_t(remaining) : 0))
                return e;
            if (item->second.surface_ticket) {
                if (const int e = tickets_->end(item->second.surface_ticket)) {
                    failed_ = true;
                    return e;
                }
            }
            queue.retired = item->first;
            queue.pending.erase(item);
        }
        return 0;
    }

private:
    int begin_surfaces(const std::map<uint32_t, bool>& uses, uint64_t& ticket) {
        if (uses.size() > 256)
            return EINVAL;
        // A strict wait cannot retire our own tickets. Drain earlier surface
        // work in this context first, keeping ordinary BO submissions unchanged.
        const auto deadline = Clock::now() + std::chrono::seconds(1);
        for (auto& entry : queues_) {
            uint32_t last_surface = 0;
            for (const auto& [stamp, pending] : entry.second.pending) {
                if (pending.surface_ticket)
                    last_surface = stamp;
            }
            if (last_surface) {
                if (const int e = wait(entry.first, last_surface, deadline))
                    return e;
            }
        }
        std::vector<SurfaceAccess> records;
        records.reserve(uses.size());
        for (const auto& [id, write] : uses)
            records.push_back({id, write});
        if (const int e = tickets_->register_uses(records, ticket)) {
            if (e != ENOSPC && e != EBUSY)
                failed_ = true;
            return e;
        }
        if (const int e = tickets_->wait(ticket)) {
            // No host submit has run yet, so abandoning this ticket is safe.
            if (tickets_->end(ticket))
                failed_ = true;
            return e;
        }
        return 0;
    }

    static void describe_surface(::arcturus::engine::HakiosSurface& args, const SurfaceLease& s) {
        args.size = s.bytes;
        args.offset = 0;
        args.rowBytes = s.row_bytes;
        args.width = s.width;
        args.height = s.height;
        args.pixelFormat = s.format;
        args.planes = s.planes;
    }

    int allocate_impl(uint64_t bytes, uint32_t& handle, bool gpu_read_only,
                      uint32_t surface, SurfaceLease lease) {
        handle = 0;
        if (failed_ || !base_ || !bytes || (bytes & (alignment - 1)) || bytes > 256ull << 20)
            return EINVAL;
        uint64_t iova = align_up(base_);
        if (!iova)
            return ENOMEM;
        for (const auto& entry : addresses_) {
            if (iova <= entry.first && bytes <= entry.first - iova)
                break;
            // Existing addresses and BO sizes are aligned and bounded by limit_.
            iova = entry.first + bos_.at(entry.second).blob.bytes;
        }
        if (!iova || iova > limit_ || bytes > limit_ - iova)
            return ENOMEM;
        Blob blob;
        if (const int e = conn_.create(iova, bytes, lease.address, blob, gpu_read_only)) {
            failed_surface_ = std::move(lease.owner);
            failed_ = true;
            return e;
        }
        if (bos_.count(blob.handle)) {
            failed_surface_ = std::move(lease.owner);
            failed_ = true; // A duplicated live handle cannot safely be closed.
            return EPROTO;
        }
        bos_.emplace(blob.handle, Buffer{blob, iova, nullptr, gpu_read_only, surface, std::move(lease), {}});
        if (surface)
            surface_handles_.emplace(surface, blob.handle);
        addresses_.emplace(iova, blob.handle);
        handle = blob.handle;
        return 0;
    }

    static constexpr uint64_t alignment = 16384;
    static constexpr size_t max_pending = 4096;

    static uint64_t align_up(uint64_t n) {
        return n > UINT64_MAX - (alignment - 1) ? 0 : (n + alignment - 1) & ~(alignment - 1);
    }

    struct Buffer {
        Blob blob;
        uint64_t iova;
        void* mapping;
        bool gpu_read_only;
        uint32_t surface;
        SurfaceLease lease;
        std::map<uint32_t, uint32_t> last;
    };
    struct Pending {
        uint64_t fence;
        uint64_t surface_ticket;
    };
    struct Queue {
        uint32_t ring;
        uint32_t issued;
        uint32_t retired;
        std::map<uint32_t, Pending> pending;
    };
    VirtioConnection& conn_;
    SurfaceTickets* const tickets_;
    uint64_t base_ = 0;
    uint64_t limit_ = 0;
    uint32_t priorities_ = 0;
    bool failed_ = false;
    std::map<uint32_t, Buffer> bos_;
    std::map<uint64_t, uint32_t> addresses_;
    std::map<uint32_t, uint32_t> surface_handles_;
    // A failed import may already have exposed the pages to the host.
    // The enclosing Transport closes the link before this is dropped.
    std::shared_ptr<void> failed_surface_;
    std::map<uint32_t, Queue> queues_;
};
} // namespace oneios::arcturus
