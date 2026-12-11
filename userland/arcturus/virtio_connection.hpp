// SPDX-License-Identifier: MIT
#pragma once

#include "submit_wire.hpp"

namespace oneios::arcturus {

// One link owns one IOKit connection; all commands are serialized by its
// owner. The guest transport remains the sole owner of the wired pages.
// Link implementations must return errno and not invent replies on failure.
class Link {
public:
    virtual ~Link() = default;
    virtual int call(uint32_t op, const std::vector<uint8_t>& input, std::vector<uint8_t>& reply) = 0;
};

struct Blob {
    uint32_t handle = 0; // MAP and GEM_CLOSE
    uint32_t resource = 0; // DRM GEM_SUBMIT BO table
    uint64_t bytes = 0;
};

class VirtioConnection {
public:
    explicit VirtioConnection(Link& link) : link_(link) {}
    VirtioConnection(const VirtioConnection&) = delete;
    VirtioConnection& operator=(const VirtioConnection&) = delete;

    int initialize(uint32_t rings) {
        if (failed_ || rings_ != 0 || rings < 2 || rings > 64)
            return EINVAL;
        std::vector<uint8_t> query(8), reply(8);
        put32(query, 0, 0x100); // DROIDVM_VIRTGPU_PARAM_ABI_VERSION
        if (int e = link_.call(0, query, reply))
            return e;
        if (reply.size() != 8 || read64(reply, 0) != 1)
            return EPROTONOSUPPORT;
        std::vector<uint8_t> init(8);
        put32(init, 0, 6); // DRM capset
        put32(init, 4, rings);
        if (int e = link_.call(2, init, reply)) {
            failed_ = true;
            return e;
        }
        if (reply.size() != 8 || read32(reply, 0) == 0) {
            failed_ = true;
            return EPROTO;
        }
        rings_ = rings;
        return 0;
    }

    // address == 0 creates guest pages. A nonzero address imports pages
    // already owned and retained by the caller (for example, an IOSurface).
    // The caller allocates this aligned IOVA from the context's real VA range.
    int create(uint64_t iova, uint64_t bytes, uintptr_t address, Blob& blob) {
        constexpr uint64_t max_blob = 256ull << 20;
        if (failed_ || !rings_ || blob.handle || !bytes || bytes > max_blob || !iova ||
            ((iova | bytes | address) & 4095) || iova > UINT64_MAX - bytes ||
            uint64_t(address) > UINTPTR_MAX - bytes)
            return EINVAL;
        if (next_blob_ > UINT32_MAX)
            return EOVERFLOW;
        constexpr size_t args = 32, gem = 40;
        const uint32_t id = static_cast<uint32_t>(next_blob_++);
        std::vector<uint8_t> in(args + gem), out(8);
        if (address) {
            put64(in, 0, address);
            put64(in, 8, bytes);
            put64(in, 16, id);
            put32(in, 24, 9); // MAPPABLE | CREATE_GUEST_HANDLE
            put32(in, 28, gem);
        } else {
            put32(in, 0, 3); // HOST3D_GUEST
            put32(in, 4, 9);
            put64(in, 8, bytes);
            put64(in, 16, id);
            put32(in, 24, gem);
        }
        put32(in, args, 3); // MSM_CCMD_GEM_NEW
        put32(in, args + 4, gem);
        put32(in, args + 8, ++sequence_);
        put64(in, args + 16, iova);
        put64(in, args + 24, bytes);
        put32(in, args + 32, 0x80080000u); // GUEST_ALLOC | CACHED_COHERENT
        put32(in, args + 36, id);
        if (int e = link_.call(address ? 9 : 3, in, out)) {
            failed_ = true;
            return e;
        }
        if (out.size() != 8 || !read32(out, 0) || !read32(out, 4)) {
            failed_ = true; // Recover ambiguous allocations by closing the connection.
            return EPROTO;
        }
        blob = {read32(out, 0), read32(out, 4), bytes};
        return 0;
    }

    int map(const Blob& blob, void*& address) {
        address = nullptr;
        if (failed_ || !rings_ || !blob.handle || !blob.bytes)
            return EINVAL;
        std::vector<uint8_t> in(8), reply(16);
        put32(in, 0, blob.handle);
        if (int e = link_.call(4, in, reply))
            return e;
        if (reply.size() != 16 || !read64(reply, 0) || read64(reply, 0) > UINTPTR_MAX ||
            read64(reply, 8) < blob.bytes)
            return EPROTO;
        address = reinterpret_cast<void*>(uintptr_t(read64(reply, 0)));
        return 0;
    }

    // Only close after the caller has synchronized GPU access to the object.
    // On error keep ownership; never reuse its VA or release a retained surface.
    int close(Blob& blob) {
        if (failed_ || !rings_ || !blob.handle)
            return EINVAL;
        std::vector<uint8_t> in(8), out;
        put32(in, 0, blob.handle);
        if (int e = link_.call(8, in, out))
            return e;
        blob = {};
        return 0;
    }

    int submit(uint32_t ring, const std::vector<uint8_t>& command, uint64_t& fence) {
        fence = 0;
        if (failed_ || ring == 0 || ring >= rings_ || command.size() < 36 || command.size() > 65536 ||
            command.size() % 4 || read32(command, 0) != 7 || read32(command, 4) != command.size())
            return EINVAL;
        std::vector<uint8_t> in(16 + command.size()), out(8);
        put32(in, 0, 1); // Return a real virtio fence.
        put32(in, 4, ring);
        put32(in, 8, static_cast<uint32_t>(command.size()));
        for (size_t i = 0; i < command.size(); ++i)
            in[16 + i] = command[i];
        put32(in, 16 + 8, ++sequence_);
        if (int e = link_.call(5, in, out)) {
            failed_ = true;
            return e;
        }
        if (out.size() != 8 || read64(out, 0) == 0) {
            failed_ = true; // No fence means we cannot safely reuse referenced resources.
            return EPROTO;
        }
        fence = read64(out, 0);
        return 0;
    }

    int wait(uint32_t ring, uint64_t fence, uint64_t timeout_ns) {
        if (failed_ || ring == 0 || ring >= rings_ || !fence)
            return EINVAL;
        std::vector<uint8_t> in(24), out;
        put32(in, 0, ring);
        put64(in, 8, fence);
        put64(in, 16, timeout_ns);
        return link_.call(6, in, out);
    }

private:
    using DetailBuffer = std::vector<uint8_t>;
    static void put32(DetailBuffer& b, size_t i, uint32_t v) { detail::put32(b, i, v); }
    static void put64(DetailBuffer& b, size_t i, uint64_t v) { detail::put64(b, i, v); }
    static uint32_t read32(const DetailBuffer& b, size_t i) {
        return uint32_t(b[i]) | (uint32_t(b[i + 1]) << 8) | (uint32_t(b[i + 2]) << 16) | (uint32_t(b[i + 3]) << 24);
    }
    static uint64_t read64(const DetailBuffer& b, size_t i) {
        return uint64_t(read32(b, i)) | (uint64_t(read32(b, i + 4)) << 32);
    }

    Link& link_;
    uint32_t rings_ = 0;
    bool failed_ = false;
    uint32_t sequence_ = 0;
    uint64_t next_blob_ = 1;
};
} // namespace oneios::arcturus
