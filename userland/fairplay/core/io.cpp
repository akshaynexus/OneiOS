// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "core/io.h"

#include <algorithm>
#include <cstring>
#include <memory>
#include "core/fmt.h"

#include "core/error.h"
#include "core/operation.h"

namespace ipa {

void Reader::read_exact(uint8_t* buffer, size_t size) {
    size_t total = 0;
    while (total < size) {
        size_t count = read(buffer + total, size - total);
        if (count == 0) bail("unexpected end of stream");
        total += count;
    }
}

Bytes Reader::read_to_end(size_t limit) {
    Bytes out;
    uint8_t buffer[64 * 1024];
    for (;;) {
        size_t count = read(buffer, sizeof buffer);
        if (count == 0) return out;
        if (count > limit - out.size()) bail(ipa::fmt("stream exceeds its {} byte limit", limit));
        out.insert(out.end(), buffer, buffer + count);
    }
}

void Reader::skip(uint64_t count) {
    uint8_t buffer[64 * 1024];
    while (count) {
        size_t chunk = size_t(std::min<uint64_t>(count, sizeof buffer));
        size_t read_count = read(buffer, chunk);
        if (read_count == 0) bail("unexpected end of stream");
        count -= read_count;
    }
}

void RandomAccess::read_exact_at(uint64_t offset, uint8_t* buffer, size_t size) {
    size_t total = 0;
    while (total < size) {
        size_t count = read_at(offset + total, buffer + total, size - total);
        if (count == 0) bail(ipa::fmt("short read at offset {}", offset + total));
        total += count;
    }
}

Bytes RandomAccess::read_bytes_at(uint64_t offset, size_t size) {
    Bytes out(size);
    read_exact_at(offset, out.data(), size);
    return out;
}

size_t RangeReader::read(uint8_t* buffer, size_t size) {
    if (position_ >= end_ || size == 0) return 0;
    size_t wanted = size_t(std::min<uint64_t>(size, end_ - position_));
    size_t count = source_.read_at(position_, buffer, wanted);
    position_ += count;
    return count;
}

size_t MemoryReader::read(uint8_t* buffer, size_t size) {
    size_t count = std::min(size, data_.size() - position_);
    if (count) std::memcpy(buffer, data_.data() + position_, count);
    position_ += count;
    return count;
}

size_t MemoryRandomAccess::read_at(uint64_t offset, uint8_t* buffer, size_t size) {
    if (offset >= data_.size()) return 0;
    size_t count = size_t(std::min<uint64_t>(size, data_.size() - offset));
    std::memcpy(buffer, data_.data() + offset, count);
    return count;
}

size_t ViewRandomAccess::read_at(uint64_t offset, uint8_t* buffer, size_t size) {
    if (offset >= data_.size()) return 0;
    size_t count = size_t(std::min<uint64_t>(size, data_.size() - offset));
    std::memcpy(buffer, data_.data() + offset, count);
    return count;
}

uint64_t copy(Reader& reader, Writer& writer) { return copy_n(reader, writer, UINT64_MAX); }

uint64_t copy_n(Reader& reader, Writer& writer, uint64_t limit) {
    uint64_t total = 0;
    constexpr size_t kStackBuf = 16 * 1024;
    constexpr size_t kHeapBuf = 256 * 1024;
    uint8_t stack_buf[kStackBuf];
    std::unique_ptr<uint8_t[]> heap_buf;
    uint8_t* buf = stack_buf;
    size_t buf_size = kStackBuf;
    if (limit > kStackBuf) {
        buf_size = size_t(std::min<uint64_t>(limit, kHeapBuf));
        heap_buf = std::make_unique<uint8_t[]>(buf_size);
        buf = heap_buf.get();
    }
    while (total < limit) {
        op::check();
        size_t chunk = size_t(std::min<uint64_t>(buf_size, limit - total));
        size_t count = reader.read(buf, chunk);
        if (count == 0) break;
        op::check();
        writer.write(buf, count);
        total += count;
    }
    return total;
}

}  // namespace ipa
