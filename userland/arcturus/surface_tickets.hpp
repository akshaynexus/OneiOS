// SPDX-License-Identifier: MIT
#pragma once

#include "virtio_connection.hpp"

#include <algorithm>

namespace oneios::arcturus {

struct SurfaceAccess {
    uint32_t id;
    bool write;
};

// V2 is opt-in and must respond with the expected magic. Neither absence of
// the capability nor a failed wait authorizes an IOSurface GPU submission.
class SurfaceTickets {
public:
    explicit SurfaceTickets(Link& link) : link_(link) {}
    SurfaceTickets(const SurfaceTickets&) = delete;
    SurfaceTickets& operator=(const SurfaceTickets&) = delete;

    int negotiate() {
        if (ready_ || failed_)
            return EINVAL;
        uint64_t reply = 0;
        if (const int e = request(ask, 0, {}, reply))
            return fail(e);
        if (reply != 0x5375726641636332ull) {
            // V1 may allocate an empty ticket for an unknown operation.
            // No surface was registered; do not opt in.
            return fail(ENOTSUP);
        }
        ready_ = true;
        return 0;
    }

    int register_uses(const std::vector<SurfaceAccess>& surfaces, uint64_t& ticket) {
        ticket = 0;
        if (!ready_ || failed_ || surfaces.empty() || surfaces.size() > 256)
            return EINVAL;
        std::vector<uint32_t> ids;
        ids.reserve(surfaces.size());
        for (const auto& s : surfaces) {
            if (!s.id)
                return EINVAL;
            ids.push_back(s.id);
        }
        std::sort(ids.begin(), ids.end());
        if (std::adjacent_find(ids.begin(), ids.end()) != ids.end())
            return EINVAL;
        uint64_t reply = 0;
        if (const int e = request(begin, 0, surfaces, reply))
            return e == ENOSPC || e == EBUSY ? e : fail(e);
        if (!reply || reply <= last_ticket_)
            return fail(EPROTO);
        last_ticket_ = reply;
        ticket = reply;
        return 0;
    }

    int wait(uint64_t ticket) { return finish_op(wait_op, ticket); }

    // The caller must keep the ticket active until a real GPU fence retires,
    // or abandon it before submitting. Ambiguous execution requires teardown.
    int end(uint64_t ticket) { return finish_op(end_op, ticket); }

private:
    friend class Resources;

    static constexpr uint32_t ask = 3, begin = 4, wait_op = 5, end_op = 6;

    int fail(int e) {
        failed_ = true;
        return e;
    }

    int finish_op(uint32_t op, uint64_t ticket) {
        if (!ready_ || failed_ || !ticket || ticket > last_ticket_)
            return EINVAL;
        uint64_t reply = 0;
        if (const int e = request(op, ticket, {}, reply))
            return e == EPERM || (op == wait_op && e == ETIMEDOUT) ? e : fail(e);
        return reply == ticket ? 0 : fail(EPROTO);
    }

    int request(uint32_t op, uint64_t ticket, const std::vector<SurfaceAccess>& surfaces, uint64_t& reply) {
        std::vector<uint8_t> in(16 + surfaces.size() * 8), out(8);
        detail::put64(in, 0, ticket);
        detail::put32(in, 8, static_cast<uint32_t>(surfaces.size()));
        detail::put32(in, 12, op);
        for (size_t i = 0; i < surfaces.size(); ++i) {
            detail::put32(in, 16 + 8 * i, surfaces[i].id);
            detail::put32(in, 20 + 8 * i, surfaces[i].write ? 1u : 0u);
        }
        if (const int e = link_.call(11, in, out))
            return e;
        if (out.size() != 8)
            return EPROTO;
        reply = 0;
        for (size_t i = 0; i < out.size(); ++i)
            reply |= uint64_t(out[i]) << (8 * i);
        return 0;
    }

    Link& link_;
    uint64_t last_ticket_ = 0;
    bool ready_ = false;
    bool failed_ = false;
};

} // namespace oneios::arcturus
