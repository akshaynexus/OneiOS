// SPDX-License-Identifier: MIT
#include "../submit_from_arcturus.hpp"

#include <cassert>

int main() {
    namespace engine = arcturus::engine;
    using namespace oneios::arcturus;
    engine::MsmSubmitBo bos[]{{1, 4, 0x1000}, {2, 5, 0x4000}};
    engine::MsmSubmitCmd runs[]{{1, 0, 0, 16, 0, 0, 0}};
    engine::MsmGemSubmit submit{};
    submit.flags = engine::kPipe3D;
    submit.bos = uintptr_t(bos);
    submit.cmds = uintptr_t(runs);
    submit.nr_bos = 2;
    submit.nr_cmds = 1;
    submit.fence_fd = -1;
    submit.queueid = 1;
    auto resolve = [](uint32_t handle, SubmitResource& bo) {
        if (handle == 4) bo = {27, 0, 0x1000, 64};
        else if (handle == 5) bo = {49, 0, 0x4000, 4096};
        else return false;
        return true;
    };
    std::vector<uint8_t> wire;
    assert(encode_arcturus_submit(submit, 9, 17, resolve, wire) == 0);
    assert(wire.size() == 100 && wire[40] == 27 && wire[56] == 49 && wire[28] == 1);
    runs[0].nr_relocs = 1;
    assert(encode_arcturus_submit(submit, 9, 17, resolve, wire) == EINVAL && wire.empty());
    runs[0].nr_relocs = 0;
    bos[1].presumed = 0x8000;
    assert(encode_arcturus_submit(submit, 9, 17, resolve, wire) == EINVAL && wire.empty());
    bos[1].handle = 99;
    assert(encode_arcturus_submit(submit, 9, 17, resolve, wire) == ENOENT && wire.empty());
}
