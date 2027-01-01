// SPDX-License-Identifier: MIT
#pragma once

#include "resources.hpp"

#include <cstring>
#include <mutex>

namespace oneios::arcturus {

// Standalone implementation of the engine interface; deliberately not its
// default factory. Importing an IOSurface is supported with an explicit
// provider; submitting shared-surface work is not enabled.
class HostedTransport final : public ::arcturus::engine::Transport {
public:
    static int open(std::unique_ptr<Link> link, std::unique_ptr<Transport>& out, SurfaceLookup lookup = nullptr) {
        if (!link || out)
            return EINVAL;
        auto device = std::unique_ptr<HostedTransport>(new HostedTransport(std::move(link), lookup));
        if (const int e = device->resources_.initialize(64))
            return e;
        out = std::move(device);
        return 0;
    }

    ~HostedTransport() override {
        // Let the owning user-client drain and release imported mappings
        // before dropping the use counts in the live resource table.
        link_.reset();
    }

    int call(uint32_t request, void* data, size_t size) override {
        namespace e = ::arcturus::engine;
        std::lock_guard<std::mutex> lock(lock_);
        switch (request) {
        case e::kGetParam:
            return apply<e::MsmParam>(data, size, [&](auto& a) {
                if (a.pipe != e::kPipe3D || a.len || a.pad)
                    return EINVAL;
                return conn_.get_param(a.param, a.value);
            });
        case e::kGemNew:
            return apply<e::MsmGemNew>(data, size, [&](auto& a) {
                if (a.flags & ~(e::kBoGpuReadOnly | e::kBoWriteCombined))
                    return ENOTSUP;
                return resources_.allocate(a.size, a.handle, (a.flags & e::kBoGpuReadOnly) != 0);
            });
        case e::kGemInfo:
            return apply<e::MsmGemInfo>(data, size, [&](auto& a) {
                if (a.info != e::kInfoGetIova || a.len || a.pad)
                    return ENOTSUP;
                return resources_.iova(a.handle, a.value);
            });
        case e::kGemClose:
            return apply<e::DrmGemClose>(data, size, [&](auto& a) {
                return a.pad ? EINVAL : resources_.release(a.handle, close_deadline());
            });
        case e::kSubmitQueueNew:
            return apply<e::MsmSubmitQueue>(data, size, [&](auto& a) {
                return a.flags ? ENOTSUP : resources_.create_queue(a.prio, a.id);
            });
        case e::kSubmitQueueClose:
            return apply<uint32_t>(data, size, [&](auto& a) {
                return resources_.close_queue(a, close_deadline());
            });
        case e::kGemSubmit:
            return apply<e::MsmGemSubmit>(data, size, [&](auto& a) {
                return resources_.submit(a);
            });
        case e::kWaitFence:
            return apply<e::MsmWaitFence>(data, size, [&](auto& a) {
                Resources::Deadline deadline;
                if (a.flags || !to_deadline(a.timeout, deadline))
                    return EINVAL;
                return resources_.wait(a.queueid, a.fence, deadline);
            });
        case e::kGemCpuPrep:
            return apply<e::MsmGemCpuPrep>(data, size, [&](auto& a) {
                Resources::Deadline deadline;
                if (!a.op || (a.op & ~3u) || !to_deadline(a.timeout, deadline))
                    return EINVAL;
                // HOST3D_GUEST is mapped cached coherent. No additional
                // cache operation is required after the host fence.
                return resources_.synchronize(a.handle, deadline);
            });
        case e::kGemCpuFini:
            return apply<e::MsmGemCpuFini>(data, size, [&](auto& a) {
                uint64_t ignored;
                return resources_.iova(a.handle, ignored);
            });
        case e::kHakiosSurface:
            return apply<e::HakiosSurface>(data, size, [&](auto& a) {
                return resources_.surface(a, lookup_);
            });
        default:
            return ENOTSUP;
        }
    }

    void* map(uint32_t handle, uint64_t size) override {
        std::lock_guard<std::mutex> lock(lock_);
        void* out = nullptr;
        return resources_.mapping(handle, size, out) == 0 ? out : nullptr;
    }

    // The IOKit mapping belongs to the resource, not a transient Bo wrapper.
    void unmap(uint32_t, void*) override {}

    int64_t nowNs() override {
        return std::chrono::duration_cast<std::chrono::nanoseconds>(
            Resources::Clock::now().time_since_epoch()).count();
    }

private:
    explicit HostedTransport(std::unique_ptr<Link> link, SurfaceLookup lookup)
        : link_(std::move(link)), conn_(*link_), resources_(conn_), lookup_(lookup) {}

    static Resources::Deadline close_deadline() {
        return Resources::Clock::now() + std::chrono::seconds(1);
    }

    static bool to_deadline(const ::arcturus::engine::MsmTimespec& ts, Resources::Deadline& out) {
        if (ts.seconds < 0 || ts.nanoseconds < 0 || ts.nanoseconds >= 1000000000 ||
            ts.seconds > (INT64_MAX - ts.nanoseconds) / 1000000000)
            return false;
        const auto ns = std::chrono::nanoseconds(ts.seconds * 1000000000 + ts.nanoseconds);
        out = Resources::Deadline(std::chrono::duration_cast<Resources::Clock::duration>(ns));
        return true;
    }

    template<typename T, typename Apply>
    static int apply(void* data, size_t size, Apply&& fn) {
        if (!data || size != sizeof(T))
            return EINVAL;
        T args;
        std::memcpy(&args, data, sizeof(T));
        if (const int e = fn(args))
            return e;
        std::memcpy(data, &args, sizeof(T));
        return 0;
    }

    std::mutex lock_;
    std::unique_ptr<Link> link_;
    VirtioConnection conn_;
    Resources resources_;
    SurfaceLookup lookup_;
};
} // namespace oneios::arcturus
