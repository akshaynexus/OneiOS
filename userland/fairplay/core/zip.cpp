// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// ZIP reader/writer modelled on the zip crate 9.1.2 as used by ipatool-rs.
//
// Reader: EOCD search (with archive comment), ZIP64 locator/record, central
// records with ZIP64 extra resolution (APPNOTE 4.5.3 sentinel rules), lazy local
// header parsing, streaming Stored/Deflated readers that verify CRC-32 and size.
// Writer: local header at start_file, data (raw deflate or stored), then the
// local header is patched with CRC/sizes (no data descriptors); ZIP64 extra
// fields follow the zip crate (local: when large_file or sizes overflow;
// central: sizes when large_file/overflow, offset when >= 0xFFFFFFFF); raw_copy
// keeps the local header and central metadata of the source entry.
#include "core/zip.h"

#include <algorithm>
#include <cstring>
#include "core/fmt.h"
#include <unordered_set>

#include "core/compress.h"
#include "core/error.h"
#include "core/operation.h"
#include "core/timeutil.h"

namespace ipa::zip {

namespace {

constexpr uint32_t kLocalSignature = 0x04034b50;
constexpr uint32_t kCentralSignature = 0x02014b50;
constexpr uint32_t kEndSignature = 0x06054b50;
constexpr uint32_t kEnd64Signature = 0x06064b50;
constexpr uint32_t kLocator64Signature = 0x07064b50;
constexpr uint16_t kZip64ExtraId = 0x0001;
constexpr uint64_t kZip64BytesThreshold = 0xFFFFFFFFull;
constexpr uint64_t kZip64EntryThreshold = 0xFFFF;
constexpr size_t kLocalHeaderSize = 30;
constexpr size_t kCentralHeaderSize = 46;
constexpr size_t kEndSize = 22;
constexpr size_t kLocatorSize = 20;
constexpr size_t kEnd64MinSize = 56;
constexpr uint16_t kFlagEncrypted = 1u << 0;
constexpr uint16_t kFlagDataDescriptor = 1u << 3;
constexpr uint16_t kFlagLanguageEncoding = 1u << 11;
constexpr uint32_t kIfReg = 0100000;
constexpr uint32_t kIfDir = 0040000;
constexpr size_t kIoBuffer = 1024 * 1024;

[[noreturn]] void invalid(std::string_view message) { bail(ipa::fmt("invalid ZIP archive: {}", message)); }

bool is_utf8_non_ascii(std::string_view name) {
    bool ascii = std::all_of(name.begin(), name.end(), [](char c) { return static_cast<unsigned char>(c) < 0x80; });
    if (ascii) return false;
    size_t i = 0;
    while (i < name.size()) {
        unsigned char c = static_cast<unsigned char>(name[i]);
        size_t length;
        uint32_t cp;
        if (c < 0x80) { ++i; continue; }
        if (c >= 0xC2 && c <= 0xDF) { length = 2; cp = c & 0x1F; }
        else if (c >= 0xE0 && c <= 0xEF) { length = 3; cp = c & 0x0F; }
        else if (c >= 0xF0 && c <= 0xF4) { length = 4; cp = c & 0x07; }
        else return false;
        if (i + length > name.size()) return false;
        for (size_t k = 1; k < length; ++k) {
            unsigned char next = static_cast<unsigned char>(name[i + k]);
            if ((next & 0xC0) != 0x80) return false;
            cp = cp << 6 | (next & 0x3F);
        }
        if ((length == 3 && (cp < 0x800 || (cp >= 0xD800 && cp <= 0xDFFF))) ||
            (length == 4 && (cp < 0x10000 || cp > 0x10FFFF))) {
            return false;
        }
        i += length;
    }
    return true;
}

// Drops ZIP64 (0x0001) fields; malformed trailing bytes are kept verbatim.
Bytes without_zip64(BytesView extra) {
    Bytes result;
    result.reserve(extra.size());
    size_t cursor = 0;
    while (cursor < extra.size()) {
        if (extra.size() - cursor < 4) break;
        uint16_t id = le16(extra.data() + cursor);
        size_t end = cursor + 4 + le16(extra.data() + cursor + 2);
        if (end > extra.size()) break;
        if (id != kZip64ExtraId) result.insert(result.end(), extra.begin() + long(cursor), extra.begin() + long(end));
        cursor = end;
    }
    result.insert(result.end(), extra.begin() + long(cursor), extra.end());
    return result;
}

// zip crate Zip64ExtendedInformation::central_header.
struct Zip64Central {
    bool sizes = false;
    bool offset = false;
    bool any() const { return sizes || offset; }
};

Zip64Central central_zip64(bool large_file, uint64_t uncompressed, uint64_t compressed, uint64_t header_start) {
    Zip64Central z;
    z.sizes = large_file || uncompressed >= kZip64BytesThreshold || compressed >= kZip64BytesThreshold;
    z.offset = header_start != 0 && header_start >= kZip64BytesThreshold;
    return z;
}

void put_zip64_field(Bytes& out, const Zip64Central& z, uint64_t uncompressed, uint64_t compressed,
                     uint64_t header_start) {
    put_le16(out, kZip64ExtraId);
    put_le16(out, uint16_t((z.sizes ? 16 : 0) + (z.offset ? 8 : 0)));
    if (z.sizes) {
        put_le64(out, uncompressed);
        put_le64(out, compressed);
    }
    if (z.offset) put_le64(out, header_start);
}

void put_local_zip64_field(Bytes& out, uint64_t uncompressed, uint64_t compressed) {
    put_le16(out, kZip64ExtraId);
    put_le16(out, 16);
    put_le64(out, uncompressed);
    put_le64(out, compressed);
}

uint16_t at_least_version(uint16_t value, uint8_t minimum) {
    return uint16_t((value & 0xFF00) | std::max<uint16_t>(value & 0xFF, minimum));
}

// Streaming entry reader: Stored or Deflated data, CRC-32 and size verified at EOF.
class EntryReader final : public Reader {
public:
    EntryReader(std::shared_ptr<RandomAccess> source, uint64_t data_start, const Entry& entry)
        : source_(std::move(source)),
          range_(*source_, data_start, entry.compressed_size),
          expected_crc_(entry.crc32),
          expected_size_(entry.size) {
        // An empty Deflated entry may store no bytes at all (decodes to nothing).
        if (entry.method == kDeflated && entry.compressed_size != 0) {
            inflater_ = std::make_unique<compress::InflateReader>(range_);
        }
    }

    size_t read(uint8_t* buffer, size_t size) override {
        if (size == 0) return 0;
        if (done_) return 0;
        size_t count = inflater_ ? inflater_->read(buffer, size) : range_.read(buffer, size);
        if (count == 0) {
            if (!inflater_ && range_.remaining() != 0) bail("unexpected end of ZIP entry data");
            done_ = true;
            if (produced_ != expected_size_) bail("File is smaller than its declared uncompressed size");
            if (crc_ != expected_crc_) bail("Invalid checksum");
            return 0;
        }
        produced_ += count;
        if (produced_ > expected_size_) bail("File is larger than its declared uncompressed size");
        crc_ = compress::crc32(crc_, buffer, count);
        return count;
    }

private:
    std::shared_ptr<RandomAccess> source_;
    RangeReader range_;
    std::unique_ptr<compress::InflateReader> inflater_;
    uint32_t expected_crc_;
    uint64_t expected_size_;
    uint32_t crc_ = 0;
    uint64_t produced_ = 0;
    bool done_ = false;
};

class RawEntryReader final : public Reader {
public:
    RawEntryReader(std::shared_ptr<RandomAccess> source, uint64_t data_start, uint64_t length)
        : source_(std::move(source)), range_(*source_, data_start, length) {}
    size_t read(uint8_t* buffer, size_t size) override {
        size_t count = range_.read(buffer, size);
        if (count == 0 && size != 0 && range_.remaining() != 0) bail("unexpected end of ZIP entry data");
        return count;
    }

private:
    std::shared_ptr<RandomAccess> source_;
    RangeReader range_;
};

struct EndRecord {
    uint64_t offset = 0;
    uint16_t disk = 0, cd_disk = 0;
    uint64_t entries_on_disk = 0, entries = 0;
    uint64_t cd_size = 0, cd_offset = 0;
    Bytes comment;
};

}  // namespace

// ---------------------------------------------------------------------------
// DosDateTime / Entry

DosDateTime DosDateTime::now() {
    auto civil = timeutil::to_civil(timeutil::now_unix());
    DosDateTime result;
    if (civil.year < 1980 || civil.year > 2107) return result;
    result.time = uint16_t(civil.hour << 11 | civil.minute << 5 | civil.second / 2);
    result.date = uint16_t((civil.year - 1980) << 9 | civil.month << 5 | civil.day);
    return result;
}

std::optional<uint32_t> Entry::unix_mode() const {
    // zip crate get_unix_mode(system, external_attributes).
    if (external_attributes == 0) return std::nullopt;
    uint32_t mode = external_attributes >> 16;
    uint8_t system = uint8_t(version_made_by >> 8);
    if (system == 3) return mode & ~uint32_t(07000);  // Unix: clear setuid/setgid/sticky
    if (system == 0) {                                 // MS-DOS
        uint8_t dos = uint8_t(external_attributes & 0xFF);
        uint32_t result = (dos & 0x10) ? (kIfDir | 0775) : (kIfReg | 0664);
        if (dos & 0x01) result &= ~uint32_t(0222);
        return result;
    }
    // Systems the zip crate does not know map to System::Unknown, which uses the
    // high bits when present; known non-Unix/non-DOS systems return None.
    bool known = system <= 19;
    if (!known && mode != 0) return mode & ~uint32_t(07000);
    return std::nullopt;
}

// ---------------------------------------------------------------------------
// Archive

Archive::Archive(std::shared_ptr<RandomAccess> source) : source_(std::move(source)) {
    if (!source_) invalid("missing source");
    const uint64_t file_len = source_->size();
    if (file_len < kEndSize) invalid("Could not find EOCD");

    // Read the tail that may contain the EOCD (22 bytes + up to 64 KiB comment).
    uint64_t tail_len = std::min<uint64_t>(file_len, kEndSize + 0xFFFF);
    uint64_t tail_start = file_len - tail_len;
    Bytes tail = source_->read_bytes_at(tail_start, size_t(tail_len));

    std::string parsing_error;
    bool found = false;
    EndRecord end;
    uint64_t archive_offset = 0;
    uint64_t cd_limit = 0;  // central directory must end before this offset

    for (size_t pos = tail.size() - kEndSize + 1; pos-- > 0;) {
        if (le32(&tail[pos]) != kEndSignature) continue;
        const uint8_t* p = &tail[pos];
        uint64_t eocd_offset = tail_start + pos;
        EndRecord eocd;
        eocd.offset = eocd_offset;
        eocd.disk = le16(p + 4);
        eocd.cd_disk = le16(p + 6);
        eocd.entries_on_disk = le16(p + 8);
        eocd.entries = le16(p + 10);
        eocd.cd_size = le32(p + 12);
        eocd.cd_offset = le32(p + 16);
        uint16_t comment_len = le16(p + 20);
        if (eocd_offset + kEndSize + comment_len > file_len) {
            if (parsing_error.empty()) parsing_error = "Invalid EOCD comment length";
            continue;
        }
        eocd.comment.assign(p + kEndSize, p + kEndSize + comment_len);

        bool may_be_zip64 = eocd.entries == 0xFFFF || eocd.cd_size == 0xFFFFFFFF || eocd.cd_offset == 0xFFFFFFFF;
        bool have_locator = false;
        uint64_t locator_offset = 0;
        uint64_t end64_offset = 0;
        uint32_t locator_disks = 0;
        if (may_be_zip64 && eocd_offset >= kLocatorSize) {
            locator_offset = eocd_offset - kLocatorSize;
            uint8_t locator[kLocatorSize];
            source_->read_exact_at(locator_offset, locator, sizeof locator);
            if (le32(locator) == kLocator64Signature) {
                have_locator = true;
                end64_offset = le64(locator + 8);
                locator_disks = le32(locator + 16);
            }
        }

        if (!have_locator) {
            if (eocd.disk != 0 || eocd.cd_disk != 0 || eocd.entries_on_disk != eocd.entries) {
                parsing_error = "Multi-disk ZIP files are not supported";
                continue;
            }
            if (eocd.entries == 0) {
                if (eocd.cd_offset > eocd_offset) {
                    parsing_error = "Invalid CDFH offset in EOCD";
                    continue;
                }
                end = std::move(eocd);
                archive_offset = 0;  // an empty archive has no records to relocate
                cd_limit = eocd_offset;
                found = true;
                break;
            }
            if (eocd.cd_offset >= eocd_offset) {
                parsing_error = "Invalid CDFH offset in EOCD";
                continue;
            }
            // Prefer the CD start implied by the CD size (handles prepended data),
            // then the recorded offset.
            std::optional<uint64_t> cd_start;
            auto has_cdfh = [&](uint64_t offset) {
                if (offset + 4 > eocd_offset) return false;
                uint8_t sig[4];
                source_->read_exact_at(offset, sig, 4);
                return le32(sig) == kCentralSignature;
            };
            if (eocd.cd_size <= eocd_offset) {
                uint64_t abutting = eocd_offset - eocd.cd_size;
                if (abutting >= eocd.cd_offset && has_cdfh(abutting)) cd_start = abutting;
            }
            if (!cd_start && has_cdfh(eocd.cd_offset)) cd_start = eocd.cd_offset;
            if (!cd_start) {
                parsing_error = "No CDFH found";
                continue;
            }
            archive_offset = *cd_start - eocd.cd_offset;
            end = std::move(eocd);
            cd_limit = eocd_offset;
            found = true;
            break;
        }

        // ZIP64 end of central directory.
        if (end64_offset >= locator_offset) {
            parsing_error = "Invalid EOCD64 Locator CD offset";
            continue;
        }
        if (locator_disks > 1) {
            parsing_error = "Multi-disk ZIP files are not supported";
            continue;
        }
        if (locator_offset - end64_offset < kEnd64MinSize) {
            parsing_error = "EOCD64 extends beyond EOCD64 locator";
            continue;
        }
        // The record normally sits at the recorded offset; with prepended data
        // (self-extracting stubs) it directly precedes the locator instead.
        std::vector<uint64_t> candidates{end64_offset};
        if (locator_offset - kEnd64MinSize != end64_offset) candidates.push_back(locator_offset - kEnd64MinSize);
        for (uint64_t candidate : candidates) {
            uint8_t record[kEnd64MinSize];
            source_->read_exact_at(candidate, record, sizeof record);
            if (le32(record) != kEnd64Signature) {
                parsing_error = "Could not find EOCD64";
                continue;
            }
            uint64_t record_size = le64(record + 4);
            if (record_size < 44) {
                parsing_error = "Low EOCD64 record size";
                continue;
            }
            if (record_size + 12 > locator_offset - candidate) {
                parsing_error = "EOCD64 extends beyond EOCD64 locator";
                continue;
            }
            uint32_t disk = le32(record + 16);
            uint64_t on_disk = le64(record + 24);
            uint64_t total = le64(record + 32);
            if (disk != 0 || on_disk != total) {
                parsing_error = "Multi-disk ZIP files are not supported";
                continue;
            }
            uint64_t shift = candidate - end64_offset;
            uint64_t cd_size = le64(record + 40);
            uint64_t cd_offset = le64(record + 48);
            if (cd_offset > end64_offset || cd_size > end64_offset - cd_offset ||
                total > (end64_offset - cd_offset) / kCentralHeaderSize) {
                parsing_error = "Invalid EOCD64: inconsistent number of files";
                continue;
            }
            end = eocd;
            end.entries = total;
            end.entries_on_disk = on_disk;
            end.cd_size = cd_size;
            end.cd_offset = cd_offset;
            archive_offset = shift;
            cd_limit = candidate;
            found = true;
            break;
        }
        if (found) break;
    }
    if (!found) invalid(parsing_error.empty() ? "Could not find EOCD" : parsing_error);

    eocd_offset_ = end.offset;
    comment_ = std::move(end.comment);
    central_directory_start_ = end.cd_offset + archive_offset;
    central_directory_size_ = end.cd_size;

    if (end.entries == 0) return;
    if (central_directory_start_ > cd_limit) invalid("Invalid central directory size or offset");
    uint64_t region = cd_limit - central_directory_start_;
    if (end.entries > region / kCentralHeaderSize) invalid("Oversized central directory");
    if (region > SIZE_MAX) invalid("Oversized central directory");
    Bytes cd(static_cast<size_t>(region));
    source_->read_exact_at(central_directory_start_, cd.data(), cd.size());

    entries_.reserve(size_t(end.entries));
    size_t cursor = 0;
    for (uint64_t index = 0; index < end.entries; ++index) {
        if (cd.size() - cursor < kCentralHeaderSize || le32(&cd[cursor]) != kCentralSignature) {
            invalid("Invalid Central Directory header");
        }
        const uint8_t* p = &cd[cursor];
        Entry entry;
        entry.version_made_by = le16(p + 4);
        entry.version_needed = le16(p + 6);
        entry.flags = le16(p + 8);
        entry.method = le16(p + 10);
        entry.modified.time = le16(p + 12);
        entry.modified.date = le16(p + 14);
        entry.crc32 = le32(p + 16);
        uint32_t compressed32 = le32(p + 20);
        uint32_t size32 = le32(p + 24);
        uint16_t name_len = le16(p + 28);
        uint16_t extra_len = le16(p + 30);
        uint16_t comment_len = le16(p + 32);
        uint16_t disk16 = le16(p + 34);
        entry.internal_attributes = le16(p + 36);
        entry.external_attributes = le32(p + 38);
        uint32_t offset32 = le32(p + 42);
        size_t record_len = kCentralHeaderSize + size_t(name_len) + extra_len + comment_len;
        if (cd.size() - cursor < record_len) invalid("Invalid Central Directory header");
        const uint8_t* name = p + kCentralHeaderSize;
        entry.name.assign(reinterpret_cast<const char*>(name), name_len);
        entry.central_extra.assign(name + name_len, name + name_len + extra_len);
        entry.comment.assign(name + name_len + extra_len, name + name_len + extra_len + comment_len);
        entry.compressed_size = compressed32;
        entry.size = size32;
        entry.header_start = offset32;
        entry.disk_start = disk16;

        // ZIP64 extended information: only values whose field holds the sentinel.
        size_t x = 0;
        const Bytes& extra = entry.central_extra;
        while (x + 4 <= extra.size()) {
            uint16_t id = le16(&extra[x]);
            size_t len = le16(&extra[x + 2]);
            if (x + 4 + len > extra.size()) invalid("Extra field extends beyond file boundary");
            if (id == kZip64ExtraId) {
                size_t consumed = 0;
                const uint8_t* field = &extra[x + 4];
                auto take64 = [&](uint64_t& value) {
                    if (consumed + 8 > len) invalid("ZIP64 extra field truncated");
                    value = le64(field + consumed);
                    consumed += 8;
                };
                if (size32 == 0xFFFFFFFF) take64(entry.size);
                if (compressed32 == 0xFFFFFFFF) take64(entry.compressed_size);
                if (offset32 == 0xFFFFFFFF) take64(entry.header_start);
                if (disk16 == 0xFFFF) {
                    if (consumed + 4 > len) invalid("ZIP64 extra field truncated");
                    entry.disk_start = le32(field + consumed);
                }
                break;
            }
            x += 4 + len;
        }
        entry.header_start += archive_offset;
        entry.central_header_start = central_directory_start_ + cursor;
        if (entry.header_start > file_len || entry.compressed_size > file_len) {
            invalid("Invalid central directory size or offset");
        }
        entries_.push_back(std::move(entry));
        cursor += record_len;
    }
    data_starts_.assign(entries_.size(), -1);
}

Archive Archive::open_file(std::string_view path) {
    return Archive(std::make_shared<fs::FileRandomAccess>(path));
}

std::optional<size_t> Archive::find(std::string_view name) const {
    for (size_t i = 0; i < entries_.size(); ++i) {
        if (entries_[i].name == name) return i;
    }
    return std::nullopt;
}

uint64_t Archive::data_start(size_t index) {
    const Entry& entry = entries_.at(index);
    if (data_starts_[index] >= 0) return uint64_t(data_starts_[index]);
    uint8_t header[kLocalHeaderSize];
    if (entry.header_start + kLocalHeaderSize > source_->size()) invalid("Invalid local file header");
    source_->read_exact_at(entry.header_start, header, sizeof header);
    if (le32(header) != kLocalSignature) invalid("Invalid local file header");
    uint64_t start = entry.header_start + kLocalHeaderSize + le16(header + 26) + le16(header + 28);
    if (start > source_->size() || entry.compressed_size > source_->size() - start) {
        invalid("File data extends beyond file boundary");
    }
    data_starts_[index] = int64_t(start);
    return start;
}

Bytes Archive::local_extra(size_t index) {
    const Entry& entry = entries_.at(index);
    data_start(index);  // validates the local header
    uint8_t header[kLocalHeaderSize];
    source_->read_exact_at(entry.header_start, header, sizeof header);
    uint16_t name_len = le16(header + 26);
    uint16_t extra_len = le16(header + 28);
    return source_->read_bytes_at(entry.header_start + kLocalHeaderSize + name_len, extra_len);
}

std::unique_ptr<Reader> Archive::open(size_t index) {
    const Entry& entry = entries_.at(index);
    if (entry.flags & kFlagEncrypted) bail("unsupported ZIP archive: Password required to decrypt file");
    if (entry.method != kStored && entry.method != kDeflated) {
        bail(ipa::fmt("unsupported ZIP archive: Compression method not supported: {}", entry.method));
    }
    uint64_t start = data_start(index);
    return std::make_unique<EntryReader>(source_, start, entry);
}

std::unique_ptr<Reader> Archive::open_raw(size_t index) {
    const Entry& entry = entries_.at(index);
    uint64_t start = data_start(index);
    return std::make_unique<RawEntryReader>(source_, start, entry.compressed_size);
}

Bytes Archive::read(size_t index, size_t limit) {
    const Entry& entry = entries_.at(index);
    if (entry.size > limit) {
        bail(ipa::fmt("ZIP entry {} exceeds its {} byte limit", entry.name, limit));
    }
    auto reader = open(index);
    Bytes out;
    out.reserve(size_t(std::min<uint64_t>(entry.size, 64ull * 1024 * 1024)));
    out.resize(size_t(std::min<uint64_t>(entry.size, 64ull * 1024 * 1024)));
    size_t filled = 0;
    for (;;) {
        if (filled == out.size()) {
            if (out.size() >= limit) {
                uint8_t probe;
                if (reader->read(&probe, 1) != 0) {
                    bail(ipa::fmt("ZIP entry {} exceeds its {} byte limit", entry.name, limit));
                }
                break;
            }
            size_t grow = std::min(limit - out.size(), std::max<size_t>(out.size(), 64 * 1024));
            out.resize(out.size() + grow);
        }
        size_t count = reader->read(out.data() + filled, out.size() - filled);
        if (count == 0) break;
        filled += count;
    }
    out.resize(filled);
    return out;
}

Bytes Archive::read(std::string_view name, size_t limit) {
    auto index = find(name);
    if (!index) bail(ipa::fmt("specified file not found in archive: {}", name));
    return read(*index, limit);
}

// ---------------------------------------------------------------------------
// Writer

namespace {

struct WrittenEntry {
    std::string name;
    uint16_t version_made_by = 0;  // full field (system << 8 | version)
    uint16_t version_needed = 0;
    uint16_t flags = 0;
    uint16_t method = 0;
    DosDateTime modified;
    uint32_t crc32 = 0;
    uint64_t compressed_size = 0;
    uint64_t size = 0;
    uint16_t internal_attributes = 0;
    uint32_t external_attributes = 0;
    uint64_t header_start = 0;
    bool large_file = false;
    bool raw_copy = false;
    Bytes central_extra;  // without ZIP64
    Bytes comment;
};

}  // namespace

struct Writer::Impl {
    struct EntrySink final : ipa::Writer {
        zip::Writer* owner = nullptr;
        void write(const uint8_t* data, size_t size) override { owner->write(data, size); }
        using ipa::Writer::write;
    };
    // Compressed bytes of the current entry go here (counts and buffers them).
    struct DataSink final : ipa::Writer {
        Impl* impl = nullptr;
        void write(const uint8_t* data, size_t size) override { impl->emit(data, size); }
        using ipa::Writer::write;
    };

    fs::File& file;
    uint64_t base = 0;
    uint64_t offset = 0;  // absolute file offset of the next byte
    std::vector<uint8_t> buffer;
    Bytes copy_buf;
    uint64_t buffer_start = 0;
    std::vector<WrittenEntry> entries;
    std::unordered_set<std::string> names;
    bool writing = false;  // an entry accepting data is open
    bool finished = false;
    // Current entry state.
    WrittenEntry current;
    uint64_t data_start = 0;
    uint64_t bytes_written = 0;
    uint32_t crc = 0;
    std::unique_ptr<compress::DeflateWriter> deflater;
    std::unique_ptr<compress::ParallelDeflateWriter> parallel_deflater;
    EntrySink entry_sink;
    DataSink data_sink;

    explicit Impl(fs::File& file) : file(file) {
        base = file.seek(0, SEEK_CUR);
        offset = base;
        buffer_start = base;
        buffer.reserve(kIoBuffer);
        data_sink.impl = this;
    }

    void flush() {
        if (buffer.empty()) return;
        op::check();
        file.pwrite_all(buffer.data(), buffer.size(), buffer_start);
        buffer_start += buffer.size();
        buffer.clear();
    }

    void emit(const uint8_t* data, size_t size) {
        while (size > 0) {
            if (buffer.empty() && size >= kIoBuffer) {
                op::check();
                file.pwrite_all(data, size, offset);
                offset += size;
                buffer_start = offset;
                return;
            }
            size_t room = kIoBuffer - buffer.size();
            size_t chunk = std::min(room, size);
            buffer.insert(buffer.end(), data, data + chunk);
            offset += chunk;
            data += chunk;
            size -= chunk;
            if (buffer.size() == kIoBuffer) flush();
        }
    }
    void emit(BytesView bytes) { emit(bytes.data(), bytes.size()); }

    // Overwrites already emitted bytes (local header fix-ups).
    void patch(uint64_t at, BytesView bytes) {
        if (at >= buffer_start) {
            std::memcpy(buffer.data() + (at - buffer_start), bytes.data(), bytes.size());
            return;
        }
        uint64_t end = at + bytes.size();
        if (end > buffer_start) {
            size_t direct = size_t(buffer_start - at);
            file.pwrite_all(bytes.data(), direct, at);
            std::memcpy(buffer.data(), bytes.data() + direct, bytes.size() - direct);
            return;
        }
        file.pwrite_all(bytes.data(), bytes.size(), at);
    }

    void check_open() const {
        if (finished) bail("ZIP writer is already finished");
    }

    void claim_name(const std::string& name) {
        if (name.size() > 0xFFFF) bail("ZIP entry name is too long");
        if (!names.insert(name).second) bail(ipa::fmt("invalid ZIP archive: Duplicate filename: {}", name));
    }

    void write_entry_data(const uint8_t* data, size_t size) {
        if (!writing) bail("No file has been started");
        if (size == 0) return;
        bytes_written += size;
        if (!current.large_file && bytes_written > kZip64BytesThreshold) {
            bail("Large file option has not been set");
        }
        crc = compress::crc32(crc, data, size);
        if (parallel_deflater) parallel_deflater->write(data, size);
        else if (deflater) deflater->write(data, size);
        else emit(data, size);
    }

    // Writes the local header for `entry` (with ZIP64 placeholder when large).
    void write_local_header(const WrittenEntry& entry, BytesView local_extra) {
        Bytes header;
        size_t extra_len = local_extra.size() + (entry.large_file ? 20 : 0);
        if (kLocalHeaderSize + entry.name.size() + extra_len >= 0xFFFF) {
            bail("ZipLocalBlock + filename + extra fields must be less than 64KiB when combined");
        }
        header.reserve(kLocalHeaderSize + entry.name.size() + extra_len);
        put_le32(header, kLocalSignature);
        put_le16(header, entry.version_needed);
        put_le16(header, entry.flags);
        put_le16(header, entry.method);
        put_le16(header, entry.modified.time);
        put_le16(header, entry.modified.date);
        put_le32(header, entry.crc32);
        uint32_t compressed32 = entry.large_file ? 0xFFFFFFFF : uint32_t(entry.compressed_size);
        uint32_t size32 = entry.large_file ? 0xFFFFFFFF : uint32_t(entry.size);
        put_le32(header, compressed32);
        put_le32(header, size32);
        put_le16(header, uint16_t(entry.name.size()));
        put_le16(header, uint16_t(extra_len));
        append(header, entry.name);
        if (entry.large_file) put_local_zip64_field(header, entry.size, entry.compressed_size);
        append(header, local_extra);
        emit(header);
    }

    void finish_entry() {
        if (!writing) return;
        if (deflater) {
            deflater->finish();
            deflater.reset();
        }
        if (parallel_deflater) {
            parallel_deflater->finish();
            parallel_deflater.reset();
        }
        writing = false;
        current.crc32 = crc;
        current.size = bytes_written;
        current.compressed_size = offset - data_start;
        if (!current.large_file &&
            (current.compressed_size >= kZip64BytesThreshold || current.size >= kZip64BytesThreshold)) {
            bail("large_file(true) option has not been set");
        }
        Bytes fix;
        put_le32(fix, current.crc32);
        if (current.large_file) {
            put_le32(fix, 0xFFFFFFFF);
            put_le32(fix, 0xFFFFFFFF);
        } else {
            put_le32(fix, uint32_t(current.compressed_size));
            put_le32(fix, uint32_t(current.size));
        }
        patch(current.header_start + 14, fix);
        if (current.large_file) {
            Bytes sizes;
            put_le64(sizes, current.size);
            put_le64(sizes, current.compressed_size);
            patch(current.header_start + kLocalHeaderSize + current.name.size() + 4, sizes);
        }
        entries.push_back(std::move(current));
        current = WrittenEntry{};
    }

    // Shared by start_file and add_directory (zip crate start_entry).
    void start_entry(std::string name, const FileOptions& options, uint32_t permissions, uint16_t method) {
        check_open();
        finish_entry();
        claim_name(name);
        WrittenEntry entry;
        entry.name = std::move(name);
        entry.method = method;
        entry.modified = options.modified;
        entry.large_file = options.large_file;
        entry.external_attributes = permissions << 16;
        uint16_t compression_version = method == kStored ? 10 : 20;
        uint16_t misc_version = options.large_file ? 45 : ((permissions & kIfDir) == kIfDir ? 20 : 10);
        entry.version_needed = std::max(compression_version, misc_version);
        entry.version_made_by = uint16_t(3 << 8 | entry.version_needed);
        if (is_utf8_non_ascii(entry.name)) entry.flags |= kFlagLanguageEncoding;
        entry.header_start = offset;
        entry.central_extra = options.local_extra;
        append(entry.central_extra, options.central_extra);
        write_local_header(entry, options.local_extra);
        current = std::move(entry);
        data_start = offset;
        bytes_written = 0;
        crc = 0;
        writing = true;
    }

    void write_central(const WrittenEntry& entry) {
        Zip64Central z = central_zip64(entry.large_file, entry.size, entry.compressed_size, entry.header_start);
        Bytes extra;
        if (z.any()) put_zip64_field(extra, z, entry.size, entry.compressed_size, entry.header_start);
        append(extra, entry.central_extra);
        if (extra.size() > 0xFFFF) bail("Extra field length in central directory exceeds 64KiB");
        if (entry.comment.size() > 0xFFFF) bail("File comment must be less than 64KiB");
        // New entries keep the zip crate's version (45 only with large_file); raw
        // copies are raised to 4.5 when they gain a ZIP64 field.
        uint16_t version_needed =
            entry.raw_copy && z.any() ? at_least_version(entry.version_needed, 45) : entry.version_needed;
        uint16_t made_by = uint16_t((entry.version_made_by & 0xFF00) |
                                    std::max<uint16_t>(entry.version_made_by & 0xFF, version_needed & 0xFF));
        Bytes header;
        header.reserve(kCentralHeaderSize + entry.name.size() + extra.size() + entry.comment.size());
        put_le32(header, kCentralSignature);
        put_le16(header, made_by);
        put_le16(header, version_needed);
        put_le16(header, entry.flags);
        put_le16(header, entry.method);
        put_le16(header, entry.modified.time);
        put_le16(header, entry.modified.date);
        put_le32(header, entry.crc32);
        put_le32(header, z.sizes ? 0xFFFFFFFF : uint32_t(entry.compressed_size));
        put_le32(header, z.sizes ? 0xFFFFFFFF : uint32_t(entry.size));
        put_le16(header, uint16_t(entry.name.size()));
        put_le16(header, uint16_t(extra.size()));
        put_le16(header, uint16_t(entry.comment.size()));
        put_le16(header, 0);  // disk number start
        put_le16(header, entry.internal_attributes);
        put_le32(header, entry.external_attributes);
        put_le32(header, uint32_t(std::min(entry.header_start, kZip64BytesThreshold)));
        append(header, entry.name);
        append(header, extra);
        append(header, entry.comment);
        emit(header);
    }
};

Writer::Writer(fs::File& file) : impl_(std::make_unique<Impl>(file)) {
    impl_->entry_sink.owner = this;
    offset_ = impl_->offset;
}

Writer::~Writer() = default;

void Writer::start_file(std::string_view name, const FileOptions& options) {
    if (options.method != kStored && options.method != kDeflated) {
        bail(ipa::fmt("unsupported ZIP compression method {}", options.method));
    }
    // zip crate: unix_permissions(mode) keeps 0o777, normalize() adds S_IFREG.
    uint32_t permissions = (options.unix_mode & 0777) | kIfReg;
    impl_->start_entry(std::string(name), options, permissions, options.method);
    if (options.method == kDeflated) {
        if (options.threads > 1) {
            impl_->parallel_deflater =
                std::make_unique<compress::ParallelDeflateWriter>(impl_->data_sink, options.level, options.threads);
        } else {
            impl_->deflater = std::make_unique<compress::DeflateWriter>(impl_->data_sink, options.level);
        }
    }
    offset_ = impl_->offset;
}

void Writer::write(const uint8_t* data, size_t size) {
    impl_->write_entry_data(data, size);
    offset_ = impl_->offset;
}

ipa::Writer& Writer::entry_writer() { return impl_->entry_sink; }

void Writer::add_directory(std::string_view name, const FileOptions& options) {
    std::string directory(name);
    if (directory.empty() || (directory.back() != '/' && directory.back() != '\\')) directory.push_back('/');
    uint32_t permissions = (options.unix_mode & 0777) | kIfDir;
    impl_->start_entry(std::move(directory), options, permissions, kStored);
    // No data: the local header already holds CRC 0 and sizes 0.
    impl_->writing = false;
    impl_->current.crc32 = 0;
    impl_->current.size = 0;
    impl_->current.compressed_size = 0;
    impl_->entries.push_back(std::move(impl_->current));
    impl_->current = WrittenEntry{};
    offset_ = impl_->offset;
}

void Writer::raw_copy(Archive& source, size_t index, std::optional<std::string_view> name) {
    Impl& w = *impl_;
    w.check_open();
    w.finish_entry();
    const Entry& entry = source.entry(index);
    uint64_t data_start = source.data_start(index);
    uint8_t local[kLocalHeaderSize];
    source.source().read_exact_at(entry.header_start, local, sizeof local);
    if (le32(local) != kLocalSignature) invalid("Invalid local file header");
    uint16_t local_name_len = le16(local + 26);
    uint16_t local_extra_len = le16(local + 28);
    Bytes local_extra = source.source().read_bytes_at(entry.header_start + kLocalHeaderSize + local_name_len,
                                                      local_extra_len);

    WrittenEntry out;
    out.name = name ? std::string(*name) : entry.name;
    w.claim_name(out.name);
    bool renamed = name.has_value() && *name != entry.name;
    auto fix_flags = [&](uint16_t flags) {
        flags &= uint16_t(~kFlagDataDescriptor);
        if (renamed) {
            flags &= uint16_t(~kFlagLanguageEncoding);
            if (is_utf8_non_ascii(out.name)) flags |= kFlagLanguageEncoding;
        }
        return flags;
    };
    out.raw_copy = true;
    out.version_made_by = entry.version_made_by;
    out.version_needed = entry.version_needed;
    out.flags = fix_flags(entry.flags);
    out.method = entry.method;
    out.modified = entry.modified;
    out.crc32 = entry.crc32;
    out.compressed_size = entry.compressed_size;
    out.size = entry.size;
    out.internal_attributes = entry.internal_attributes;
    out.external_attributes = entry.external_attributes;
    out.large_file = entry.size >= kZip64BytesThreshold || entry.compressed_size >= kZip64BytesThreshold;
    out.central_extra = without_zip64(entry.central_extra);
    out.comment = entry.comment;
    out.header_start = w.offset;

    // Local header: the source's own fields, with sizes/CRC filled in.
    Bytes kept_extra = without_zip64(local_extra);
    size_t extra_len = kept_extra.size() + (out.large_file ? 20 : 0);
    if (kLocalHeaderSize + out.name.size() + extra_len >= 0xFFFF) {
        bail("ZipLocalBlock + filename + extra fields must be less than 64KiB when combined");
    }
    Bytes header;
    put_le32(header, kLocalSignature);
    uint16_t local_version = le16(local + 4);
    put_le16(header, out.large_file ? at_least_version(local_version, 45) : local_version);
    put_le16(header, fix_flags(le16(local + 6)));
    put_le16(header, le16(local + 8));   // method
    put_le16(header, le16(local + 10));  // time
    put_le16(header, le16(local + 12));  // date
    put_le32(header, out.crc32);
    put_le32(header, out.large_file ? 0xFFFFFFFF : uint32_t(out.compressed_size));
    put_le32(header, out.large_file ? 0xFFFFFFFF : uint32_t(out.size));
    put_le16(header, uint16_t(out.name.size()));
    put_le16(header, uint16_t(extra_len));
    append(header, out.name);
    if (out.large_file) put_local_zip64_field(header, out.size, out.compressed_size);
    append(header, kept_extra);
    w.emit(header);

    // Compressed data, unchanged.
    size_t want = size_t(std::min<uint64_t>(kIoBuffer, std::max<uint64_t>(out.compressed_size, 1)));
    if (w.copy_buf.size() < want) w.copy_buf.resize(want);
    uint64_t remaining = out.compressed_size;
    uint64_t position = data_start;
    while (remaining > 0) {
        op::check();
        size_t count = size_t(std::min<uint64_t>(remaining, w.copy_buf.size()));
        source.source().read_exact_at(position, w.copy_buf.data(), count);
        w.emit(w.copy_buf.data(), count);
        position += count;
        remaining -= count;
    }
    w.entries.push_back(std::move(out));
    offset_ = w.offset;
}

void Writer::finish(std::string_view comment) {
    Impl& w = *impl_;
    w.check_open();
    if (comment.size() > 0xFFFF) bail("EOCD comment length exceeds u16::MAX");
    w.finish_entry();
    uint64_t central_start = w.offset;
    uint16_t version_needed = 10;
    for (const auto& entry : w.entries) {
        w.write_central(entry);
        version_needed = std::max<uint16_t>(version_needed, entry.version_needed & 0xFF);
    }
    uint64_t central_size = w.offset - central_start;
    uint64_t count = w.entries.size();
    bool is64 = count >= kZip64EntryThreshold || central_start >= kZip64BytesThreshold ||
                central_size >= kZip64BytesThreshold;
    Bytes tail;
    if (is64) {
        // zip crate: the ZIP64 end record carries the highest entry version.
        uint64_t end64_offset = w.offset;
        put_le32(tail, kEnd64Signature);
        put_le64(tail, 44);
        put_le16(tail, version_needed);
        put_le16(tail, version_needed);
        put_le32(tail, 0);
        put_le32(tail, 0);
        put_le64(tail, count);
        put_le64(tail, count);
        put_le64(tail, central_size);
        put_le64(tail, central_start);
        put_le32(tail, kLocator64Signature);
        put_le32(tail, 0);
        put_le64(tail, end64_offset);
        put_le32(tail, 1);
    }
    put_le32(tail, kEndSignature);
    put_le16(tail, 0);
    put_le16(tail, 0);
    uint16_t count16 = uint16_t(std::min<uint64_t>(count, 0xFFFF));
    put_le16(tail, count16);
    put_le16(tail, count16);
    put_le32(tail, is64 ? 0xFFFFFFFF : uint32_t(central_size));
    put_le32(tail, uint32_t(std::min(central_start, kZip64BytesThreshold)));
    put_le16(tail, uint16_t(comment.size()));
    append(tail, comment);
    w.emit(tail);
    w.flush();
    // Drop stale bytes from a previous, longer file and leave the position at the end.
    if (w.file.size() > w.offset) w.file.truncate(w.offset);
    w.file.seek(int64_t(w.offset), SEEK_SET);
    w.finished = true;
    offset_ = w.offset;
}

}  // namespace ipa::zip
