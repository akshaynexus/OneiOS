// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// zlib/deflate helpers (system zlib: Android NDK libz, macOS libz).
#pragma once

#include <cstdint>
#include <memory>

#include "core/bytes.h"
#include "core/io.h"

namespace ipa::compress {

enum class Format { Raw, Zlib, Gzip, Auto /* zlib or gzip by header */ };

// One-shot inflate. Throws when output would exceed `limit` or data is corrupt.
Bytes inflate(BytesView input, Format format = Format::Raw, size_t limit = SIZE_MAX);
// One-shot deflate (level 6 default, like flate2 Compression::default()).
Bytes deflate(BytesView input, Format format = Format::Raw, int level = 6);

// Streaming inflater reading compressed bytes from `source`.
class InflateReader final : public Reader {
public:
    InflateReader(Reader& source, Format format = Format::Raw);
    ~InflateReader() override;
    size_t read(uint8_t* buffer, size_t size) override;
    uint64_t total_in() const;

private:
    struct State;
    std::unique_ptr<State> state_;
};

// Streaming raw-deflate writer forwarding compressed bytes to `sink`.
class DeflateWriter final : public Writer {
public:
    explicit DeflateWriter(Writer& sink, int level = 6, Format format = Format::Raw);
    ~DeflateWriter() override;
    void write(const uint8_t* data, size_t size) override;
    using Writer::write;
    // Flushes remaining output; must be called before destruction.
    void finish();
    uint64_t total_in() const;
    uint64_t total_out() const;

private:
    struct State;
    std::unique_ptr<State> state_;
};

// Raw-deflate writer that compresses fixed-size blocks on worker threads
// (pigz-style): each block is primed with the previous 32 KiB of input as its
// dictionary and ends with a sync flush, the last with Z_FINISH, so the
// concatenation is one standard deflate stream with almost the serial ratio.
// Block boundaries do not depend on `threads`, so output is deterministic.
// Memory stays bounded: at most 2 * threads blocks are in flight.
class ParallelDeflateWriter final : public Writer {
public:
    static constexpr size_t kBlockSize = 1 << 20;
    ParallelDeflateWriter(Writer& sink, int level, unsigned threads);
    ~ParallelDeflateWriter() override;
    void write(const uint8_t* data, size_t size) override;
    using Writer::write;
    // Flushes remaining output; must be called before destruction.
    void finish();

private:
    struct State;
    std::unique_ptr<State> state_;
};

uint32_t crc32(uint32_t crc, const uint8_t* data, size_t size);
inline uint32_t crc32(BytesView data) { return crc32(0, data.data(), data.size()); }

}  // namespace ipa::compress
