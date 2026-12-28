// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// ZIP archives (zip crate equivalent): ZIP64-aware reader over RandomAccess and a
// seekable writer that patches local headers (no data descriptors), plus raw copy.
#pragma once

#include <cstdint>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

#include "core/bytes.h"
#include "core/fs.h"
#include "core/io.h"

namespace ipa::zip {

constexpr uint16_t kStored = 0;
constexpr uint16_t kDeflated = 8;

struct DosDateTime {
    uint16_t time = 0;           // MS-DOS time
    uint16_t date = (0 << 9) | (1 << 5) | 1;  // 1980-01-01 (zip crate DateTime::default)
    static DosDateTime now();    // local wall clock, like zip's DateTime::default_for_write
};

// One central-directory record.
struct Entry {
    std::string name;             // raw name bytes (not re-encoded)
    uint16_t version_made_by = 0;
    uint16_t version_needed = 0;
    uint16_t flags = 0;
    uint16_t method = 0;
    DosDateTime modified;
    uint32_t crc32 = 0;
    uint64_t compressed_size = 0;  // ZIP64-resolved
    uint64_t size = 0;             // ZIP64-resolved
    uint32_t disk_start = 0;
    uint16_t internal_attributes = 0;
    uint32_t external_attributes = 0;
    uint64_t header_start = 0;          // local header offset (ZIP64-resolved)
    uint64_t central_header_start = 0;  // offset of this central record
    Bytes central_extra;                // raw central extra field
    Bytes comment;
    bool is_dir() const { return !name.empty() && name.back() == '/'; }
    // Unix permission bits when made by Unix (version_made_by >> 8 == 3) or from
    // MS-DOS attributes like the zip crate (dirs 0o755/0o40755, files 0o644).
    std::optional<uint32_t> unix_mode() const;
};

class Archive {
public:
    // Parses the end-of-central-directory (ZIP64 aware) and every central record.
    // Throws ipa::Error("invalid ZIP archive: ...") on malformed input.
    explicit Archive(std::shared_ptr<RandomAccess> source);
    static Archive open_file(std::string_view path);

    size_t size() const { return entries_.size(); }
    const Entry& entry(size_t index) const { return entries_.at(index); }
    const std::vector<Entry>& entries() const { return entries_; }
    // First entry with exactly this raw name.
    std::optional<size_t> find(std::string_view name) const;
    uint64_t central_directory_start() const { return central_directory_start_; }
    uint64_t central_directory_size() const { return central_directory_size_; }
    uint64_t end_of_central_directory_offset() const { return eocd_offset_; }
    const Bytes& archive_comment() const { return comment_; }

    // Offset of the entry's file data (after its local header).
    uint64_t data_start(size_t index);
    // Raw local-header extra field.
    Bytes local_extra(size_t index);

    // Decompressed stream (Stored or Deflated); verifies CRC-32 and size at EOF.
    std::unique_ptr<Reader> open(size_t index);
    // Compressed bytes exactly as stored.
    std::unique_ptr<Reader> open_raw(size_t index);
    // Whole decompressed entry; throws if larger than `limit`.
    Bytes read(size_t index, size_t limit = SIZE_MAX);
    Bytes read(std::string_view name, size_t limit = SIZE_MAX);

    RandomAccess& source() { return *source_; }
    std::shared_ptr<RandomAccess> shared_source() const { return source_; }

private:
    std::shared_ptr<RandomAccess> source_;
    std::vector<Entry> entries_;
    uint64_t central_directory_start_ = 0;
    uint64_t central_directory_size_ = 0;
    uint64_t eocd_offset_ = 0;
    Bytes comment_;
    std::vector<int64_t> data_starts_;  // cache (-1 unknown)
};

struct FileOptions {
    uint16_t method = kDeflated;
    int level = 6;                       // deflate level
    uint32_t unix_mode = 0644;           // permission bits (file type bits added automatically)
    DosDateTime modified;                // default 1980-01-01 like SimpleFileOptions::default()
    bool large_file = false;             // force ZIP64 local header for this entry
    Bytes local_extra;                   // extra fields for local header (no ZIP64 field)
    Bytes central_extra;                 // extra fields only in the central header (appended)
    unsigned threads = 0;                // > 1: deflate this entry on worker threads (large entries)
};

// Writes a new archive to a seekable file. Local headers are rewritten with
// sizes/CRC after each entry (like the zip crate with a Seek writer). ZIP64
// records are emitted automatically when sizes/offsets/count require them.
class Writer {
public:
    explicit Writer(fs::File& file);  // starts at the file's current offset 0
    ~Writer();

    void start_file(std::string_view name, const FileOptions& options = {});
    void write(const uint8_t* data, size_t size);
    void write(BytesView data) { write(data.data(), data.size()); }
    // Adds a directory entry ("name/" is normalized to end with '/').
    void add_directory(std::string_view name, const FileOptions& options = {});
    // Copies entry `index` of `source` without recompression (local header,
    // data and central metadata preserved; offsets rewritten). Optional new name.
    void raw_copy(Archive& source, size_t index, std::optional<std::string_view> name = std::nullopt);
    // Writes the central directory and end records. Must be called once.
    void finish(std::string_view comment = {});
    uint64_t offset() const { return offset_; }

    // ipa::Writer adapter for the current entry (for streaming copies).
    ipa::Writer& entry_writer();

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
    uint64_t offset_ = 0;
};

}  // namespace ipa::zip
