// SPDX-License-Identifier: MIT
// Wire encoder for the experimental hosted Arcturus transport. The caller
// resolves Arcturus GEM handles against its own virtio-GPU context first.
#pragma once

#include <cerrno>
#include <cstddef>
#include <cstdint>
#include <vector>

namespace oneios::arcturus {

struct SubmitResource {
    uint32_t resource_id; // virtio resource ID, not the guest's GEM handle
    uint32_t access;      // MSM_SUBMIT_BO_READ | MSM_SUBMIT_BO_WRITE
    uint64_t iova;
    uint64_t bytes;
};

struct SubmitRun {
    uint32_t resource_index;
    uint32_t offset_bytes;
    uint32_t length_bytes;
};

namespace detail {
inline void put32(std::vector<uint8_t>& wire, size_t at, uint32_t value) {
    for (size_t i = 0; i < 4; ++i)
        wire[at + i] = static_cast<uint8_t>(value >> (8 * i));
}

inline void put64(std::vector<uint8_t>& wire, size_t at, uint64_t value) {
    put32(wire, at, static_cast<uint32_t>(value));
    put32(wire, at + 4, static_cast<uint32_t>(value >> 32));
}
} // namespace detail

// drm/msm native-context GEM_SUBMIT: 36 bytes before the BO table, with no
// C++ struct alignment padding. See Mesa src/freedreno/common/msm_proto.h.
// Input order matters: command indices refer to this BO table. In particular,
// textures and IOSurfaces are resource dependencies, not executable buffers.
inline int encode_submit(uint32_t seqno, uint32_t queue_id, uint32_t fence,
                         const std::vector<SubmitResource>& resources,
                         const std::vector<SubmitRun>& runs, std::vector<uint8_t>& wire) {
    constexpr size_t header = 36, resource_size = 16, run_size = 32;
    constexpr size_t max_command = 65536, max_runs = 128;
    constexpr uint32_t max_ib_bytes = 4 * 0xfffff;
    constexpr uint32_t valid_access = 3;

    wire.clear();
    if (resources.empty() || runs.empty() || runs.size() > max_runs || fence == 0)
        return EINVAL;
    const auto run_bytes = runs.size() * run_size;
    if (resources.size() > (max_command - header - run_bytes) / resource_size)
        return E2BIG;

    for (const auto& bo : resources) {
        if (!bo.resource_id || !bo.bytes || !bo.iova || !bo.access || (bo.access & ~valid_access))
            return EINVAL;
    }
    for (const auto& run : runs) {
        if (run.resource_index >= resources.size() || !run.length_bytes || run.length_bytes > max_ib_bytes ||
            (run.offset_bytes | run.length_bytes) % 4)
            return EINVAL;
        const SubmitResource& bo = resources[run.resource_index];
        if (!(bo.access & 1) || uint64_t(run.offset_bytes) + run.length_bytes > bo.bytes)
            return EINVAL;
    }

    wire.resize(header + resources.size() * resource_size + run_bytes);
    using detail::put32;
    put32(wire, 0, 7); // MSM_CCMD_GEM_SUBMIT
    put32(wire, 4, static_cast<uint32_t>(wire.size()));
    put32(wire, 8, seqno);
    put32(wire, 16, 0x10); // MSM_PIPE_3D0
    put32(wire, 20, queue_id);
    put32(wire, 24, static_cast<uint32_t>(resources.size()));
    put32(wire, 28, static_cast<uint32_t>(runs.size()));
    put32(wire, 32, fence);

    size_t at = header;
    for (const auto& bo : resources) {
        put32(wire, at, bo.access);
        put32(wire, at + 4, bo.resource_id);
        detail::put64(wire, at + 8, bo.iova);
        at += resource_size;
    }
    for (const auto& run : runs) {
        put32(wire, at, 1); // MSM_SUBMIT_CMD_BUF; relocations not supported
        put32(wire, at + 4, run.resource_index);
        put32(wire, at + 8, run.offset_bytes);
        put32(wire, at + 12, run.length_bytes);
        at += run_size;
    }
    return 0;
}

} // namespace oneios::arcturus
