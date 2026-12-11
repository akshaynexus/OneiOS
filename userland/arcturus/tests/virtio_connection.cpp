// SPDX-License-Identifier: MIT
#include "../virtio_connection.hpp"
#include <cassert>

using namespace oneios::arcturus;

class FakeLink final : public Link {
public:
    int call(uint32_t op, const std::vector<uint8_t>& in, std::vector<uint8_t>& out) override {
        ++count;
        switch (op) {
        case 0:
            assert(in.size() == 8 && in[0] == 0 && in[1] == 1);
            out[0] = 1;
            return 0;
        case 2:
            assert(in.size() == 8 && in[0] == 6 && in[4] == 2);
            out[0] = 3;
            return 0;
        case 3:
        case 9:
            assert(in.size() == 72 && in[9] == 0x10);
            assert(in[32] == 3 && in[36] == 40 && in[48] == 0 && in[49] == 0x40);
            assert(in[64] == 0 && in[66] == 8 && in[67] == 128);
            if (op == 3)
                assert(in[0] == 3 && in[4] == 9 && in[24] == 40);
            else
                assert(in[1] == 0x80 && in[24] == 9 && in[28] == 40);
            out[0] = 23;
            out[4] = 71;
            return 0;
        case 4:
            assert(in.size() == 8 && in[0] == 23);
            out[1] = 0x80;
            out[9] = short_map ? 1 : 0x10;
            return 0;
        case 5:
            assert(in[0] == 1 && in[4] == 1 && in[8] == 84 && in[16] == 7 && in[24] == 3);
            if (!lost_fence) {
                out[0] = 23;
                out[6] = 1; // 64-bit virtio token, not the MSM 32-bit sequence.
            }
            return 0;
        case 6:
            assert(in.size() == 24 && in[0] == 1 && in[8] == 23 && in[14] == 1 && in[16] == 20);
            return ETIMEDOUT;
        case 8:
            assert(in.size() == 8 && in[0] == 23);
            return close_error;
        default: assert(false); return EINVAL;
        }
    }
    unsigned count = 0;
    bool short_map = false;
    bool lost_fence = false;
    int close_error = 0;
};

int main() {
    FakeLink link;
    VirtioConnection conn(link);
    assert(conn.initialize(1) == EINVAL && link.count == 0);
    assert(conn.initialize(2) == 0 && link.count == 2);
    assert(conn.initialize(2) == EINVAL && link.count == 2);

    Blob blob;
    assert(conn.create(0x4001, 4096, 0, blob) == EINVAL);
    assert(conn.create(0x4000, 4096, 0, blob) == 0);
    assert(blob.handle == 23 && blob.resource == 71);
    void* address = nullptr;
    assert(conn.map(blob, address) == 0 && address == reinterpret_cast<void*>(0x8000));
    link.short_map = true;
    assert(conn.map(blob, address) == EPROTO && !address);
    link.close_error = EBUSY;
    assert(conn.close(blob) == EBUSY && blob.handle == 23);
    link.close_error = 0;
    assert(conn.close(blob) == 0 && blob.handle == 0);
    assert(conn.create(0x4000, 4096, 0x8000, blob) == 0);

    std::vector<uint8_t> command;
    assert(encode_submit(1, 1, 1, {{blob.resource, 1, 0x4000, 4096}}, {{0, 0, 16}}, command) == 0);
    uint64_t fence = 0;
    assert(conn.submit(2, command, fence) == EINVAL);
    assert(conn.submit(1, command, fence) == 0 && fence == ((1ull << 48) | 23));
    assert(conn.wait(1, fence, 20) == ETIMEDOUT);
    // The fake expects the sequence of the previous request; use a second fresh connection for error paths.
    FakeLink lost;
    lost.lost_fence = true;
    VirtioConnection fail(lost);
    Blob stranded;
    assert(fail.initialize(2) == 0);
    assert(fail.create(0x4000, 4096, 0, stranded) == 0);
    Blob extra;
    assert(fail.create(0x4000, 4096, 0x8000, extra) == 0);
    assert(fail.submit(1, command, fence) == EPROTO && fence == 0);
    assert(fail.close(stranded) == EINVAL && stranded.handle);
}
