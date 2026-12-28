// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// zlib-backed deflate/inflate (flate2 equivalents) and CRC-32.
#include "core/compress.h"

#include <zlib.h>

#include <algorithm>
#include <deque>
#include <future>
#include <climits>
#include <cstring>
#include "core/fmt.h"
#include <vector>

#include "core/error.h"

namespace ipa::compress {

namespace {

constexpr size_t kBufferSize = 256 * 1024;

int window_bits(Format format, bool inflating) {
    switch (format) {
        case Format::Raw: return -MAX_WBITS;
        case Format::Zlib: return MAX_WBITS;
        case Format::Gzip: return MAX_WBITS + 16;
        case Format::Auto: return inflating ? MAX_WBITS + 32 : MAX_WBITS;
    }
    return -MAX_WBITS;
}

const char* format_name(Format format) {
    switch (format) {
        case Format::Raw: return "deflate";
        case Format::Zlib: return "zlib";
        case Format::Gzip: return "gzip";
        case Format::Auto: return "zlib/gzip";
    }
    return "deflate";
}

[[noreturn]] void zlib_failure(const char* what, Format format, int code, const z_stream& stream) {
    const char* detail = stream.msg ? stream.msg : nullptr;
    std::string reason;
    switch (code) {
        case Z_DATA_ERROR: reason = detail ? detail : "invalid data"; break;
        case Z_MEM_ERROR: reason = "out of memory"; break;
        case Z_BUF_ERROR: reason = "truncated input"; break;
        case Z_NEED_DICT: reason = "preset dictionary required"; break;
        case Z_STREAM_ERROR: reason = "stream error"; break;
        default: reason = detail ? detail : ipa::fmt("zlib error {}", code); break;
    }
    bail(ipa::fmt("corrupt {} stream: {} ({})", format_name(format), reason, what));
}

// zlib counts in uInt; feed and drain in chunks that fit.
constexpr size_t kMaxChunk = size_t(UINT_MAX) & ~size_t(0xFFFF);

}  // namespace

Bytes inflate(BytesView input, Format format, size_t limit) {
    z_stream stream{};
    int status = inflateInit2(&stream, window_bits(format, true));
    if (status != Z_OK) zlib_failure("init", format, status, stream);
    struct Guard {
        z_stream* stream;
        ~Guard() { inflateEnd(stream); }
    } guard{&stream};

    Bytes out;
    size_t consumed = 0;
    size_t estimate = std::min<size_t>(limit, std::max<size_t>(input.size() * 3, 1024));
    out.resize(estimate);
    size_t produced = 0;
    for (;;) {
        if (produced == out.size()) {
            if (out.size() >= limit) {
                // Output is full at the limit; anything more is an overflow.
                uint8_t probe;
                stream.next_out = &probe;
                stream.avail_out = 1;
                size_t chunk = std::min(input.size() - consumed, kMaxChunk);
                stream.next_in = const_cast<Bytef*>(input.data() + consumed);
                stream.avail_in = uInt(chunk);
                status = ::inflate(&stream, Z_NO_FLUSH);
                consumed += chunk - stream.avail_in;
                if (stream.avail_out == 0) {
                    bail(ipa::fmt("decompressed data exceeds its {} byte limit", limit));
                }
                if (status == Z_STREAM_END) break;
                if (status != Z_OK && status != Z_BUF_ERROR) zlib_failure("inflate", format, status, stream);
                if (consumed == input.size()) bail(ipa::fmt("truncated {} stream", format_name(format)));
                continue;
            }
            size_t grown = out.size() > limit / 2 ? limit : std::max<size_t>(out.size() * 2, 1024);
            out.resize(std::min(grown, limit));
        }
        size_t in_chunk = std::min(input.size() - consumed, kMaxChunk);
        size_t out_chunk = std::min(out.size() - produced, kMaxChunk);
        stream.next_in = const_cast<Bytef*>(input.data() + consumed);
        stream.avail_in = uInt(in_chunk);
        stream.next_out = out.data() + produced;
        stream.avail_out = uInt(out_chunk);
        status = ::inflate(&stream, Z_NO_FLUSH);
        consumed += in_chunk - stream.avail_in;
        produced += out_chunk - stream.avail_out;
        if (status == Z_STREAM_END) break;
        if (status == Z_BUF_ERROR || status == Z_OK) {
            bool no_progress = stream.avail_out != 0 && consumed == input.size();
            if (no_progress) bail(ipa::fmt("truncated {} stream", format_name(format)));
            continue;
        }
        zlib_failure("inflate", format, status, stream);
    }
    out.resize(produced);
    return out;
}

Bytes deflate(BytesView input, Format format, int level) {
    if (format == Format::Auto) format = Format::Zlib;
    z_stream stream{};
    int status = deflateInit2(&stream, std::clamp(level, 0, 9), Z_DEFLATED, window_bits(format, false), 8,
                              Z_DEFAULT_STRATEGY);
    if (status != Z_OK) zlib_failure("init", format, status, stream);
    struct Guard {
        z_stream* stream;
        ~Guard() { deflateEnd(stream); }
    } guard{&stream};

    Bytes out;
    size_t consumed = 0;
    size_t produced = 0;
    out.resize(std::max<size_t>(64, input.size() / 2 + 64));
    for (;;) {
        if (produced == out.size()) out.resize(out.size() * 2);
        size_t in_chunk = std::min(input.size() - consumed, kMaxChunk);
        size_t out_chunk = std::min(out.size() - produced, kMaxChunk);
        bool last = consumed + in_chunk == input.size();
        stream.next_in = const_cast<Bytef*>(input.data() + consumed);
        stream.avail_in = uInt(in_chunk);
        stream.next_out = out.data() + produced;
        stream.avail_out = uInt(out_chunk);
        status = ::deflate(&stream, last ? Z_FINISH : Z_NO_FLUSH);
        consumed += in_chunk - stream.avail_in;
        produced += out_chunk - stream.avail_out;
        if (status == Z_STREAM_END) break;
        if (status != Z_OK && status != Z_BUF_ERROR) zlib_failure("deflate", format, status, stream);
    }
    out.resize(produced);
    return out;
}

// ---------------------------------------------------------------------------

struct InflateReader::State {
    Reader& source;
    Format format;
    z_stream stream{};
    std::vector<uint8_t> input = std::vector<uint8_t>(kBufferSize);
    bool source_eof = false;
    bool finished = false;
    uint64_t total_in = 0;

    State(Reader& source, Format format) : source(source), format(format) {}
};

InflateReader::InflateReader(Reader& source, Format format)
    : state_(std::make_unique<State>(source, format)) {
    int status = inflateInit2(&state_->stream, window_bits(format, true));
    if (status != Z_OK) zlib_failure("init", format, status, state_->stream);
}

InflateReader::~InflateReader() { inflateEnd(&state_->stream); }

size_t InflateReader::read(uint8_t* buffer, size_t size) {
    State& s = *state_;
    if (s.finished || size == 0) return 0;
    size = std::min(size, kMaxChunk);
    for (;;) {
        if (s.stream.avail_in == 0 && !s.source_eof) {
            size_t count = s.source.read(s.input.data(), s.input.size());
            if (count == 0) {
                s.source_eof = true;
            } else {
                s.stream.next_in = s.input.data();
                s.stream.avail_in = uInt(count);
            }
        }
        uInt before_in = s.stream.avail_in;
        s.stream.next_out = buffer;
        s.stream.avail_out = uInt(size);
        int status = ::inflate(&s.stream, Z_NO_FLUSH);
        s.total_in += before_in - s.stream.avail_in;
        size_t produced = size - s.stream.avail_out;
        if (status == Z_STREAM_END) {
            s.finished = true;
            return produced;
        }
        if (status != Z_OK && status != Z_BUF_ERROR) zlib_failure("inflate", s.format, status, s.stream);
        if (produced > 0) return produced;
        if (s.stream.avail_in == 0 && s.source_eof) {
            bail(ipa::fmt("truncated {} stream", format_name(s.format)));
        }
    }
}

uint64_t InflateReader::total_in() const { return state_->total_in; }

// ---------------------------------------------------------------------------

struct DeflateWriter::State {
    Writer& sink;
    Format format;
    z_stream stream{};
    std::vector<uint8_t> output = std::vector<uint8_t>(kBufferSize);
    bool finished = false;
    uint64_t total_in = 0;
    uint64_t total_out = 0;

    State(Writer& sink, Format format) : sink(sink), format(format) {}

    void run(const uint8_t* data, size_t size, int flush) {
        do {
            size_t chunk = std::min(size, kMaxChunk);
            stream.next_in = const_cast<Bytef*>(data);
            stream.avail_in = uInt(chunk);
            for (;;) {
                stream.next_out = output.data();
                stream.avail_out = uInt(output.size());
                int mode = (flush == Z_FINISH && chunk == size) ? Z_FINISH : Z_NO_FLUSH;
                int status = ::deflate(&stream, mode);
                size_t produced = output.size() - stream.avail_out;
                if (produced) {
                    sink.write(output.data(), produced);
                    total_out += produced;
                }
                if (status == Z_STREAM_END) break;
                if (status != Z_OK && status != Z_BUF_ERROR) zlib_failure("deflate", format, status, stream);
                if (mode == Z_NO_FLUSH && stream.avail_in == 0 && stream.avail_out != 0) break;
            }
            total_in += chunk;
            data += chunk;
            size -= chunk;
        } while (size > 0);
    }
};

DeflateWriter::DeflateWriter(Writer& sink, int level, Format format) {
    if (format == Format::Auto) format = Format::Zlib;
    state_ = std::make_unique<State>(sink, format);
    int status = deflateInit2(&state_->stream, std::clamp(level, 0, 9), Z_DEFLATED, window_bits(format, false), 8,
                              Z_DEFAULT_STRATEGY);
    if (status != Z_OK) zlib_failure("init", format, status, state_->stream);
}

DeflateWriter::~DeflateWriter() { deflateEnd(&state_->stream); }

void DeflateWriter::write(const uint8_t* data, size_t size) {
    if (state_->finished) bail("write after deflate stream was finished");
    if (size == 0) return;
    state_->run(data, size, Z_NO_FLUSH);
}

void DeflateWriter::finish() {
    if (state_->finished) return;
    state_->run(nullptr, 0, Z_FINISH);
    state_->finished = true;
}

uint64_t DeflateWriter::total_in() const { return state_->total_in; }
uint64_t DeflateWriter::total_out() const { return state_->total_out; }

// ---------------------------------------------------------------------------
// ParallelDeflateWriter

namespace {

constexpr size_t kDictionarySize = 32 * 1024;

struct Block {
    Bytes input;
    Bytes dictionary;
    bool last = false;
};

Bytes compress_block(const Block& block, int level) {
    z_stream stream{};
    int status = deflateInit2(&stream, level, Z_DEFLATED, -15, 8, Z_DEFAULT_STRATEGY);
    if (status != Z_OK) zlib_failure("init", Format::Raw, status, stream);
    struct End {
        z_stream* stream;
        ~End() { deflateEnd(stream); }
    } end{&stream};
    if (!block.dictionary.empty()) {
        status = deflateSetDictionary(&stream, block.dictionary.data(), uInt(block.dictionary.size()));
        if (status != Z_OK) zlib_failure("deflate", Format::Raw, status, stream);
    }
    Bytes output(deflateBound(&stream, uLong(block.input.size())) + 16);
    stream.next_in = const_cast<Bytef*>(block.input.data());
    stream.avail_in = uInt(block.input.size());
    stream.next_out = output.data();
    stream.avail_out = uInt(output.size());
    int flush = block.last ? Z_FINISH : Z_SYNC_FLUSH;
    status = ::deflate(&stream, flush);
    bool done = block.last ? status == Z_STREAM_END
                           : (status == Z_OK && stream.avail_in == 0 && stream.avail_out > 0);
    if (!done) zlib_failure("deflate", Format::Raw, status, stream);
    output.resize(output.size() - stream.avail_out);
    return output;
}

}  // namespace

struct ParallelDeflateWriter::State {
    Writer& sink;
    int level;
    size_t max_in_flight;
    Bytes pending;      // filled block not yet known to be non-final
    bool has_pending = false;
    Bytes current;      // block being filled
    Bytes dictionary;   // last 32 KiB of the most recently dispatched input
    std::deque<std::future<Bytes>> in_flight;
    bool finished = false;

    State(Writer& sink, int level, unsigned threads)
        : sink(sink), level(std::clamp(level, 0, 9)), max_in_flight(std::max(2u, threads * 2)) {
        current.reserve(kBlockSize);
    }

    void drain(size_t keep) {
        while (in_flight.size() > keep) {
            Bytes output = in_flight.front().get();
            in_flight.pop_front();
            sink.write(output.data(), output.size());
        }
    }

    void dispatch(Bytes input, bool last) {
        drain(max_in_flight - 1);
        auto block = std::make_shared<Block>();
        block->dictionary = dictionary;
        size_t tail = std::min(input.size(), kDictionarySize);
        if (tail == kDictionarySize || dictionary.empty()) {
            dictionary.assign(input.end() - ptrdiff_t(tail), input.end());
        } else {
            // Short block: keep the newest 32 KiB across the boundary.
            dictionary.insert(dictionary.end(), input.end() - ptrdiff_t(tail), input.end());
            if (dictionary.size() > kDictionarySize)
                dictionary.erase(dictionary.begin(), dictionary.end() - ptrdiff_t(kDictionarySize));
        }
        block->input = std::move(input);
        block->last = last;
        int level_copy = level;
        in_flight.push_back(std::async(std::launch::async, [block, level_copy] { return compress_block(*block, level_copy); }));
    }
};

ParallelDeflateWriter::ParallelDeflateWriter(Writer& sink, int level, unsigned threads)
    : state_(std::make_unique<State>(sink, level, std::max(1u, threads))) {}

ParallelDeflateWriter::~ParallelDeflateWriter() {
    // Join outstanding work without emitting (an exception is unwinding or
    // finish() already drained everything).
    for (auto& future : state_->in_flight) {
        try {
            future.wait();
        } catch (...) {
        }
    }
}

void ParallelDeflateWriter::write(const uint8_t* data, size_t size) {
    State& s = *state_;
    if (s.finished) bail("write after deflate stream was finished");
    while (size > 0) {
        if (s.current.size() == kBlockSize) {
            // More input follows: the pending block is not the last one.
            if (s.has_pending) s.dispatch(std::move(s.pending), false);
            s.pending = std::move(s.current);
            s.has_pending = true;
            s.current = Bytes();
            s.current.reserve(kBlockSize);
        }
        size_t chunk = std::min(size, kBlockSize - s.current.size());
        s.current.insert(s.current.end(), data, data + chunk);
        data += chunk;
        size -= chunk;
    }
}

void ParallelDeflateWriter::finish() {
    State& s = *state_;
    if (s.finished) return;
    s.finished = true;
    if (s.has_pending) {
        if (s.current.empty()) {
            s.dispatch(std::move(s.pending), true);
        } else {
            s.dispatch(std::move(s.pending), false);
            s.dispatch(std::move(s.current), true);
        }
    } else {
        s.dispatch(std::move(s.current), true);  // possibly empty: a valid empty stream
    }
    s.has_pending = false;
    s.drain(0);
}

uint32_t crc32(uint32_t crc, const uint8_t* data, size_t size) {
    uLong value = crc;
    while (size > 0) {
        size_t chunk = std::min(size, kMaxChunk);
        value = ::crc32(value, data, uInt(chunk));
        data += chunk;
        size -= chunk;
    }
    return uint32_t(value);
}

}  // namespace ipa::compress
