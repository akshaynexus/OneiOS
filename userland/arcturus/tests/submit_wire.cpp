// SPDX-License-Identifier: MIT
#include "../submit_wire.hpp"

#include <cassert>

using namespace oneios::arcturus;

int main() {
    const std::vector<SubmitResource> resources{{42, 1, 0x1200004000ull, 64}, {91, 2, 0x1200008000ull, 4096}};
    const std::vector<SubmitRun> runs{{0, 8, 8}, {0, 24, 16}};
    std::vector<uint8_t> wire;
    assert(encode_submit(9, 1, 17, resources, runs, wire) == 0);
    const std::vector<uint8_t> expected{
        7,0,0,0, 132,0,0,0, 9,0,0,0, 0,0,0,0, 16,0,0,0, 1,0,0,0, 2,0,0,0, 2,0,0,0, 17,0,0,0,
        1,0,0,0, 42,0,0,0, 0,64,0,0, 18,0,0,0,
        2,0,0,0, 91,0,0,0, 0,128,0,0, 18,0,0,0,
        1,0,0,0, 0,0,0,0, 8,0,0,0, 8,0,0,0, 0,0,0,0, 0,0,0,0, 0,0,0,0, 0,0,0,0,
        1,0,0,0, 0,0,0,0, 24,0,0,0, 16,0,0,0, 0,0,0,0, 0,0,0,0, 0,0,0,0, 0,0,0,0,
    };
    assert(wire == expected);
    assert(encode_submit(9, 1, 17, resources, {{0, 60, 8}}, wire) == EINVAL && wire.empty());
    assert(encode_submit(9, 1, 17, resources, {{0, 2, 4}}, wire) == EINVAL && wire.empty());
    assert(encode_submit(9, 1, 17, resources, {{2, 0, 4}}, wire) == EINVAL && wire.empty());
    assert(encode_submit(9, 1, 17, resources, {{1, 0, 4}}, wire) == EINVAL && wire.empty());
    assert(encode_submit(9, 1, 0, resources, runs, wire) == EINVAL && wire.empty());
    assert(encode_submit(9, 1, 17, std::vector<SubmitResource>(4096), runs, wire) == E2BIG && wire.empty());
    assert(encode_submit(9, 1, 17, resources, std::vector<SubmitRun>(129), wire) == EINVAL && wire.empty());
}
