// SPDX-License-Identifier: MIT
#include "../surface_tickets.hpp"
#include <cassert>

using namespace oneios::arcturus;

class Fake final : public Link {
public:
    int call(uint32_t op, const std::vector<uint8_t>& in, std::vector<uint8_t>& out) override {
        assert(op == 11 && out.size() == 8 && in.size() >= 16);
        ++calls;
        switch (in[12]) {
        case 3:
            assert(!in[0] && !in[8]);
            detail::put64(out, 0, capable ? 0x5375726641636332ull : 1);
            return 0;
        case 4:
            assert(!in[0] && in[8] == 2 && in.size() == 32);
            assert(in[16] == 3 && in[20] == 1 && in[24] == 7 && in[28] == 0);
            if (full)
                return ENOSPC;
            detail::put64(out, 0, 0x100000000002ull);
            return 0;
        case 5:
        case 6:
            assert(in[0] == 2 && in[5] == 0x10 && !in[8]);
            if (in[12] == 5 && timed_out)
                return ETIMEDOUT;
            detail::put64(out, 0, bad_ack ? 0 : 0x100000000002ull);
            return 0;
        default: assert(false); return EPROTO;
        }
    }
    unsigned calls = 0;
    bool capable = true, full = false, timed_out = false, bad_ack = false;
};

int main() {
    const std::vector<SurfaceAccess> surfaces{{3, true}, {7, false}};
    Fake legacy;
    legacy.capable = false;
    SurfaceTickets past(legacy);
    uint64_t t = 1;
    assert(past.negotiate() == ENOTSUP && legacy.calls == 1);
    assert(past.register_uses(surfaces, t) == EINVAL && t == 0 && legacy.calls == 1);

    Fake link;
    SurfaceTickets sync(link);
    assert(sync.negotiate() == 0);
    assert(sync.register_uses({{3, true}, {3, false}}, t) == EINVAL && link.calls == 1);
    link.full = true;
    assert(sync.register_uses(surfaces, t) == ENOSPC && t == 0);
    link.full = false;
    assert(sync.register_uses(surfaces, t) == 0 && t == 0x100000000002ull);
    link.timed_out = true;
    assert(sync.wait(t) == ETIMEDOUT);
    link.timed_out = false;
    assert(sync.wait(t) == 0);
    link.bad_ack = true;
    assert(sync.end(t) == EPROTO);
    assert(sync.wait(t) == EINVAL);
}
