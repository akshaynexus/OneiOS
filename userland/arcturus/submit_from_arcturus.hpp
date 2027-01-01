// SPDX-License-Identifier: MIT
#pragma once

#include "arcturus-engine/gpu.hpp"
#include "submit_wire.hpp"

namespace oneios::arcturus {

// Called in the plug-in, over the in-process tables provided by Gpu::submit.
// The resolver must only return live BOs in the connection's own context.
template <typename Resolve>
int encode_arcturus_submit(const ::arcturus::engine::MsmGemSubmit& submit,
                           uint32_t seqno, uint32_t fence, Resolve&& resolve,
                           std::vector<uint8_t>& wire) {
    namespace engine = ::arcturus::engine;
    wire.clear();
    constexpr size_t max_wire = 65536, header = 36;
    if (submit.flags != engine::kPipe3D || submit.fence_fd != -1 || submit.nr_in_syncobjs ||
        submit.nr_out_syncobjs || submit.in_syncobjs || submit.out_syncobjs || !submit.bos || !submit.cmds ||
        !submit.nr_bos || !submit.nr_cmds || submit.nr_cmds > engine::Gpu::kMaxSubmitCmds)
        return EINVAL;
    if (submit.nr_bos > (max_wire - header - size_t(submit.nr_cmds) * sizeof(engine::MsmSubmitCmd)) /
                            sizeof(engine::MsmSubmitBo))
        return E2BIG;

    const auto* bos = reinterpret_cast<const engine::MsmSubmitBo*>(uintptr_t(submit.bos));
    const auto* cmds = reinterpret_cast<const engine::MsmSubmitCmd*>(uintptr_t(submit.cmds));
    std::vector<SubmitResource> resources;
    std::vector<SubmitRun> runs;
    resources.reserve(submit.nr_bos);
    runs.reserve(submit.nr_cmds);
    for (size_t i = 0; i < submit.nr_bos; ++i) {
        SubmitResource bo{};
        if (!resolve(bos[i].handle, bo))
            return ENOENT;
        if (bo.iova != bos[i].presumed)
            return EINVAL; // PM4 is already written for these GPU addresses.
        bo.access = bos[i].flags;
        resources.push_back(bo);
    }
    for (size_t i = 0; i < submit.nr_cmds; ++i) {
        const auto& cmd = cmds[i];
        if (cmd.type != engine::kSubmitCmdBuf || cmd.nr_relocs || cmd.relocs)
            return EINVAL;
        runs.push_back({cmd.submit_idx, cmd.submit_offset, cmd.size});
    }
    return encode_submit(seqno, submit.queueid, fence, resources, runs, wire);
}

} // namespace oneios::arcturus
