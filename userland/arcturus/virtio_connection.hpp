// SPDX-License-Identifier: MIT
#pragma once

#include "submit_wire.hpp"

#include <chrono>
#include <thread>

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

    // The host provides a single response mailbox per context (HOST3D
    // blob 0). Keep it mapped until the owning IOKit connection closes.
    int open_control() {
        if (failed_ || !rings_ || control_)
            return EINVAL;
        const int result = [this]() {
            std::vector<uint8_t> in(32), out(8);
            put32(in, 0, 2); // HOST3D
            put32(in, 4, 1); // MAPPABLE
            put64(in, 8, control_bytes);
            if (const int e = link_.call(3, in, out))
                return e;
            if (out.size() != 8 || !read32(out, 0) || !read32(out, 4))
                return EPROTO;
            const Blob mailbox{read32(out, 0), read32(out, 4), control_bytes};
            void* mapped = nullptr;
            if (const int e = map(mailbox, mapped))
                return e;
            const auto addr = reinterpret_cast<uintptr_t>(mapped);
            if ((addr & 3) || addr > UINTPTR_MAX - control_bytes)
                return EPROTO;
            auto* words = static_cast<uint32_t*>(mapped);
            const auto offset = __atomic_load_n(words + 1, __ATOMIC_ACQUIRE);
            if (offset < 12 || (offset & 3) || offset > control_bytes - 32)
                return EPROTO;
            control_ = words;
            async_error_ = __atomic_load_n(words + 2, __ATOMIC_ACQUIRE);
            response_ = words + offset / sizeof(uint32_t);
            return 0;
        }();
        if (result)
            failed_ = true; // Opening twice could lose the original mailbox.
        return result;
    }

    int get_param(uint32_t param, uint64_t& value) {
        value = 0;
        std::vector<uint8_t> fields(24);
        put32(fields, 0, 0x10); // Linux MSM_PIPE_3D0
        put32(fields, 4, param);
        const int e = control_ioctl(0xc0186440, fields, true);
        if (!e)
            value = read64(fields, 8);
        return e;
    }

    int va_aperture(uint64_t& base, uint64_t& bytes) {
        base = bytes = 0;
        uint64_t start = 0, size = 0;
        if (const int e = get_param(0x0e, start))
            return e;
        if (const int e = get_param(0x0f, size))
            return e;
        if (!start || !size || ((start | size) & 4095) || start > UINT64_MAX - size)
            return EPROTO;
        base = start;
        bytes = size;
        return 0;
    }

    int create_queue(uint32_t priority, uint32_t& queue) {
        queue = 0;
        std::vector<uint8_t> fields(12);
        put32(fields, 4, priority);
        const int e = control_ioctl(0xc00c644a, fields, true);
        if (e)
            return e;
        queue = read32(fields, 8);
        if (!queue) {
            failed_ = true;
            return EPROTO;
        }
        return 0;
    }

    // Queue ownership and outstanding GPU fences must already be checked.
    int close_queue(uint32_t queue) {
        if (!queue)
            return EINVAL;
        std::vector<uint8_t> fields(4);
        put32(fields, 0, queue);
        return control_ioctl(0x4004644b, fields, false);
    }

    // address == 0 creates guest pages. A nonzero address imports pages
    // already owned and retained by the caller (for example, an IOSurface).
    // The caller allocates this aligned IOVA from the context's real VA range.
    int create(uint64_t iova, uint64_t bytes, uintptr_t address, Blob& blob, bool gpu_read_only = false) {
        constexpr uint64_t max_blob = 256ull << 20;
        if (failed_ || !rings_ || blob.handle || !bytes || bytes > max_blob || !iova ||
            ((iova | bytes | address) & 4095) || iova > UINT64_MAX - bytes ||
            uint64_t(address) > UINTPTR_MAX - bytes)
            return EINVAL;
        if (next_blob_ > UINT32_MAX || sequence_ == UINT32_MAX)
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
        put32(in, args + 32, 0x80080000u | (gpu_read_only ? 2 : 0)); // GUEST_ALLOC, CACHED_COHERENT, optional GPU_READONLY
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
        if (failed_ || !control_ || ring == 0 || ring >= rings_ || command.size() < 36 || command.size() > 65536 ||
            command.size() % 4 || read32(command, 0) != 7 || read32(command, 4) != command.size())
            return EINVAL;
        if (sequence_ == UINT32_MAX)
            return EOVERFLOW;
        if (const int e = check_async_error())
            return e;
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
        if (failed_ || !control_ || ring == 0 || ring >= rings_ || !fence)
            return EINVAL;
        std::vector<uint8_t> in(24), out;
        put32(in, 0, ring);
        put64(in, 8, fence);
        put64(in, 16, timeout_ns);
        if (const int e = link_.call(6, in, out))
            return e;
        return check_async_error();
    }

private:
    friend class Resources;

    int check_async_error() {
        // MSM shmem word 2: a rejected draw can still retire its fence.
        // This is a context-wide counter, so fail closed rather than guess
        // which of several queued operations the host rejected.
        if (__atomic_load_n(control_ + 2, __ATOMIC_ACQUIRE) != async_error_) {
            failed_ = true;
            return EIO;
        }
        return 0;
    }

    int control_ioctl(uint32_t command, std::vector<uint8_t>& fields, bool copy_out) {
        if (failed_ || !control_)
            return EINVAL;
        if (sequence_ == UINT32_MAX)
            return EOVERFLOW; // Never accept a response from before a wrap.
        const uint32_t seq = ++sequence_;
        const uint32_t response_bytes = 8 + (copy_out ? static_cast<uint32_t>(fields.size()) : 0);
        std::vector<uint8_t> in(36 + fields.size()), out(8);
        put32(in, 8, static_cast<uint32_t>(in.size() - 16));
        put32(in, 16, 2); // MSM_CCMD_IOCTL_SIMPLE
        put32(in, 20, static_cast<uint32_t>(in.size() - 16));
        put32(in, 24, seq);
        put32(in, 32, command);
        for (size_t i = 0; i < fields.size(); ++i)
            in[36 + i] = fields[i];
        const auto abort = [this](int error) {
            failed_ = true; // Do not race a late write into the same mailbox.
            return error;
        };
        __atomic_store_n(response_ + 1, uint32_t(1), __ATOMIC_RELAXED); // invalid errno sentinel
        __atomic_store_n(response_, response_bytes, __ATOMIC_RELEASE);
        if (const int e = link_.call(5, in, out))
            return abort(e);
        if (out.size() != 8 || read64(out, 0))
            return abort(EPROTO); // This command did not request a fence.
        const auto until = std::chrono::steady_clock::now() + std::chrono::seconds(1);
        for (;;) {
            const auto seen = __atomic_load_n(control_, __ATOMIC_ACQUIRE);
            if (seen == seq)
                break;
            if (seen > seq)
                return abort(EPROTO);
            if (std::chrono::steady_clock::now() >= until)
                return abort(ETIMEDOUT);
            std::this_thread::sleep_for(std::chrono::microseconds(50));
        }
        if (__atomic_load_n(response_, __ATOMIC_RELAXED) != response_bytes)
            return abort(EPROTO);
        const uint32_t status = __atomic_load_n(response_ + 1, __ATOMIC_RELAXED);
        if (status) {
            const uint32_t error = 0u - status;
            return error <= 4095 ? int(error) : abort(EPROTO);
        }
        if (copy_out) {
            const volatile auto* payload = reinterpret_cast<const volatile uint8_t*>(response_ + 2);
            for (size_t i = 0; i < fields.size(); ++i)
                fields[i] = payload[i];
        }
        return 0;
    }

    using DetailBuffer = std::vector<uint8_t>;
    static void put32(DetailBuffer& b, size_t i, uint32_t v) { detail::put32(b, i, v); }
    static void put64(DetailBuffer& b, size_t i, uint64_t v) { detail::put64(b, i, v); }
    static uint32_t read32(const DetailBuffer& b, size_t i) {
        return uint32_t(b[i]) | (uint32_t(b[i + 1]) << 8) | (uint32_t(b[i + 2]) << 16) | (uint32_t(b[i + 3]) << 24);
    }
    static uint64_t read64(const DetailBuffer& b, size_t i) {
        return uint64_t(read32(b, i)) | (uint64_t(read32(b, i + 4)) << 32);
    }

    static constexpr uint64_t control_bytes = 16384;
    uint32_t async_error_ = 0;
    uint32_t* control_ = nullptr;
    uint32_t* response_ = nullptr;
    Link& link_;
    uint32_t rings_ = 0;
    bool failed_ = false;
    uint32_t sequence_ = 0;
    uint64_t next_blob_ = 1;
};
} // namespace oneios::arcturus
