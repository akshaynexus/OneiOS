// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Stream and random-access I/O interfaces (Rust Read / Write / Seek equivalents).
#pragma once

#include <cstdint>
#include <memory>
#include <string>

#include "core/bytes.h"

namespace ipa {

// Sequential input. read() returns 0 only at end of stream; throws on failure.
class Reader {
public:
    virtual ~Reader() = default;
    virtual size_t read(uint8_t* buffer, size_t size) = 0;
    // Reads exactly `size` bytes or throws "unexpected end of stream".
    void read_exact(uint8_t* buffer, size_t size);
    // Reads to the end, throwing when more than `limit` bytes are available.
    Bytes read_to_end(size_t limit = SIZE_MAX);
    // Skips `count` bytes (reads and discards).
    void skip(uint64_t count);
};

// Sequential output. write() writes all bytes or throws.
class Writer {
public:
    virtual ~Writer() = default;
    virtual void write(const uint8_t* data, size_t size) = 0;
    virtual void flush() {}
    void write(BytesView data) { write(data.data(), data.size()); }
    void write(std::string_view text) { write(reinterpret_cast<const uint8_t*>(text.data()), text.size()); }
};

// Positional input (files, memory, remote HTTP ranges, decrypted images).
class RandomAccess {
public:
    virtual ~RandomAccess() = default;
    virtual uint64_t size() const = 0;
    // Reads up to `size` bytes at `offset`; returns 0 at/after end. Throws on failure.
    virtual size_t read_at(uint64_t offset, uint8_t* buffer, size_t size) = 0;
    // Exactly `size` bytes or throws.
    void read_exact_at(uint64_t offset, uint8_t* buffer, size_t size);
    Bytes read_bytes_at(uint64_t offset, size_t size);
};

// Reader over a byte range of a RandomAccess (does not own the source).
class RangeReader final : public Reader {
public:
    RangeReader(RandomAccess& source, uint64_t offset, uint64_t length)
        : source_(source), position_(offset), end_(offset + length) {}
    size_t read(uint8_t* buffer, size_t size) override;
    uint64_t remaining() const { return end_ - position_; }

private:
    RandomAccess& source_;
    uint64_t position_;
    uint64_t end_;
};

class MemoryReader final : public Reader {
public:
    explicit MemoryReader(BytesView data) : data_(data) {}
    size_t read(uint8_t* buffer, size_t size) override;

private:
    BytesView data_;
    size_t position_ = 0;
};

class MemoryRandomAccess final : public RandomAccess {
public:
    explicit MemoryRandomAccess(Bytes data) : data_(std::move(data)) {}
    uint64_t size() const override { return data_.size(); }
    size_t read_at(uint64_t offset, uint8_t* buffer, size_t size) override;
    const Bytes& data() const { return data_; }

private:
    Bytes data_;
};

// Non-owning view over borrowed bytes.
class ViewRandomAccess final : public RandomAccess {
public:
    explicit ViewRandomAccess(BytesView data) : data_(data) {}
    uint64_t size() const override { return data_.size(); }
    size_t read_at(uint64_t offset, uint8_t* buffer, size_t size) override;

private:
    BytesView data_;
};

class VectorWriter final : public Writer {
public:
    explicit VectorWriter(Bytes& out) : out_(out) {}
    void write(const uint8_t* data, size_t size) override { out_.insert(out_.end(), data, data + size); }
    using Writer::write;

private:
    Bytes& out_;
};

// Copies with cancellation checks between 64 KiB buffers (operation::copy).
uint64_t copy(Reader& reader, Writer& writer);
// Copies at most `limit` bytes.
uint64_t copy_n(Reader& reader, Writer& writer, uint64_t limit);

}  // namespace ipa
