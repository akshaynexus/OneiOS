// SPDX-License-Identifier: MIT
#include "../virtio_connection.hpp"

#include <array>
#include <cassert>

using namespace oneios::arcturus;

class ControlLink final : public Link {
public:
    ControlLink() { words[1] = 16; }

    int call(uint32_t op, const std::vector<uint8_t>& in, std::vector<uint8_t>& out) override {
        assert(out.size() >= 8);
        switch (op) {
        case 0: detail::put64(out, 0, 1); return 0;
        case 2: detail::put32(out, 0, 1); return 0;
        case 3:
            assert(in.size() == 32 && get32(in, 0) == 2 && get32(in, 4) == 1 &&
                   get32(in, 8) == 16384 && get32(in, 16) == 0 && get32(in, 24) == 0);
            detail::put32(out, 0, 11);
            detail::put32(out, 4, 12);
            return 0;
        case 4:
            assert(in.size() == 8 && get32(in, 0) == 11);
            detail::put64(out, 0, reinterpret_cast<uintptr_t>(words.data()));
            detail::put64(out, 8, sizeof(words));
            return 0;
        case 5: return execute(in);
        default: assert(false); return EINVAL;
        }
    }

    int execute(const std::vector<uint8_t>& in) {
        assert(get32(in, 0) == 0 && get32(in, 4) == 0 && get32(in, 8) == in.size() - 16);
        assert(get32(in, 16) == 2 && get32(in, 20) == in.size() - 16 && get32(in, 28) == 0);
        const auto seq = get32(in, 24);
        assert(seq == words[0] + 1 && words[5] == 1);
        const auto ioctl = get32(in, 32);
        words[5] = error;
        switch (ioctl) {
        case 0xc0186440: {
            assert(in.size() == 60 && words[4] == 32 && get32(in, 36) == 0x10);
            const auto param = get32(in, 40);
            assert(param == 0x0e || param == 0x0f);
            words[8] = param == 0x0e ? 0 : 0x10000000;
            words[9] = param == 0x0e ? 7 : 0;
            if (invalid_aperture)
                words[8] |= 1;
            break;
        }
        case 0xc00c644a:
            assert(in.size() == 48 && words[4] == 20 && get32(in, 40) == 1);
            words[8] = missing_queue ? 0 : 37;
            break;
        case 0x4004644b:
            assert(in.size() == 40 && words[4] == 8 && get32(in, 36) == 37);
            break;
        default: assert(false);
        }
        if (short_reply)
            words[4] = 4;
        words[0] = seq;
        return 0;
    }

    static uint32_t get32(const std::vector<uint8_t>& v, size_t i) {
        return uint32_t(v[i]) | (uint32_t(v[i + 1]) << 8) |
               (uint32_t(v[i + 2]) << 16) | (uint32_t(v[i + 3]) << 24);
    }

    std::array<uint32_t, 4096> words{};
    uint32_t error = 0;
    bool invalid_aperture = false;
    bool short_reply = false;
    bool missing_queue = false;
};

int main() {
    ControlLink link;
    VirtioConnection conn(link);
    assert(conn.open_control() == EINVAL);
    assert(conn.initialize(2) == 0 && conn.open_control() == 0);
    assert(conn.open_control() == EINVAL);
    uint64_t base = 0, bytes = 0;
    assert(conn.va_aperture(base, bytes) == 0 && base == 0x700000000ull && bytes == 0x10000000);
    link.invalid_aperture = true;
    assert(conn.va_aperture(base, bytes) == EPROTO && !base && !bytes);
    uint32_t queue = 0;
    link.error = 0u - uint32_t(ENOMEM);
    assert(conn.create_queue(1, queue) == ENOMEM && !queue);
    link.error = 0;
    assert(conn.create_queue(1, queue) == 0 && queue == 37);
    assert(conn.close_queue(queue) == 0);
    link.short_reply = true;
    assert(conn.va_aperture(base, bytes) == EPROTO && !base && !bytes);
    assert(conn.create_queue(1, queue) == EINVAL && !queue);

    ControlLink bad_offset;
    bad_offset.words[1] = 16384;
    VirtioConnection bad(bad_offset);
    assert(bad.initialize(2) == 0 && bad.open_control() == EPROTO);
    assert(bad.open_control() == EINVAL);

    ControlLink bad_queue;
    bad_queue.missing_queue = true;
    VirtioConnection missing(bad_queue);
    assert(missing.initialize(2) == 0 && missing.open_control() == 0);
    assert(missing.create_queue(1, queue) == EPROTO && !queue);
    assert(missing.create_queue(1, queue) == EINVAL);
}
