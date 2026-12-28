// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Byte buffers, endian helpers and text encodings shared by every engine module.
#pragma once

#include <array>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <span>
#include <string>
#include <string_view>
#include <vector>

namespace ipa {

using Bytes = std::vector<uint8_t>;
using BytesView = std::span<const uint8_t>;
using MutableBytesView = std::span<uint8_t>;

inline BytesView view(const std::string& text) {
    return {reinterpret_cast<const uint8_t*>(text.data()), text.size()};
}
inline BytesView view(std::string_view text) {
    return {reinterpret_cast<const uint8_t*>(text.data()), text.size()};
}
inline Bytes to_bytes(std::string_view text) { return Bytes(text.begin(), text.end()); }
inline std::string to_string(BytesView bytes) {
    return std::string(reinterpret_cast<const char*>(bytes.data()), bytes.size());
}
inline void append(Bytes& out, BytesView bytes) { out.insert(out.end(), bytes.begin(), bytes.end()); }
inline void append(Bytes& out, std::string_view text) { out.insert(out.end(), text.begin(), text.end()); }
inline bool equal(BytesView a, BytesView b) {
    return a.size() == b.size() && (a.empty() || std::memcmp(a.data(), b.data(), a.size()) == 0);
}

// --- Endian access (unchecked: callers validate extents first) ------------
inline uint16_t le16(const uint8_t* p) { return uint16_t(p[0] | p[1] << 8); }
inline uint32_t le32(const uint8_t* p) {
    return uint32_t(p[0]) | uint32_t(p[1]) << 8 | uint32_t(p[2]) << 16 | uint32_t(p[3]) << 24;
}
inline uint64_t le64(const uint8_t* p) { return uint64_t(le32(p)) | uint64_t(le32(p + 4)) << 32; }
inline uint16_t be16(const uint8_t* p) { return uint16_t(p[0] << 8 | p[1]); }
inline uint32_t be32(const uint8_t* p) {
    return uint32_t(p[0]) << 24 | uint32_t(p[1]) << 16 | uint32_t(p[2]) << 8 | uint32_t(p[3]);
}
inline uint64_t be64(const uint8_t* p) { return uint64_t(be32(p)) << 32 | uint64_t(be32(p + 4)); }

inline void store_le16(uint8_t* p, uint16_t v) { p[0] = uint8_t(v); p[1] = uint8_t(v >> 8); }
inline void store_le32(uint8_t* p, uint32_t v) {
    for (int i = 0; i < 4; ++i) p[i] = uint8_t(v >> (8 * i));
}
inline void store_le64(uint8_t* p, uint64_t v) {
    for (int i = 0; i < 8; ++i) p[i] = uint8_t(v >> (8 * i));
}
inline void store_be16(uint8_t* p, uint16_t v) { p[0] = uint8_t(v >> 8); p[1] = uint8_t(v); }
inline void store_be32(uint8_t* p, uint32_t v) {
    for (int i = 0; i < 4; ++i) p[i] = uint8_t(v >> (24 - 8 * i));
}
inline void store_be64(uint8_t* p, uint64_t v) {
    for (int i = 0; i < 8; ++i) p[i] = uint8_t(v >> (56 - 8 * i));
}

inline void put_le16(Bytes& out, uint16_t v) { size_t n = out.size(); out.resize(n + 2); store_le16(&out[n], v); }
inline void put_le32(Bytes& out, uint32_t v) { size_t n = out.size(); out.resize(n + 4); store_le32(&out[n], v); }
inline void put_le64(Bytes& out, uint64_t v) { size_t n = out.size(); out.resize(n + 8); store_le64(&out[n], v); }
inline void put_be16(Bytes& out, uint16_t v) { size_t n = out.size(); out.resize(n + 2); store_be16(&out[n], v); }
inline void put_be32(Bytes& out, uint32_t v) { size_t n = out.size(); out.resize(n + 4); store_be32(&out[n], v); }
inline void put_be64(Bytes& out, uint64_t v) { size_t n = out.size(); out.resize(n + 8); store_be64(&out[n], v); }

// Bounds-checked readers: throw ipa::Error("<what>: truncated data") when out of range.
uint16_t read_le16(BytesView data, size_t offset);
uint32_t read_le32(BytesView data, size_t offset);
uint64_t read_le64(BytesView data, size_t offset);
uint16_t read_be16(BytesView data, size_t offset);
uint32_t read_be32(BytesView data, size_t offset);
uint64_t read_be64(BytesView data, size_t offset);
// data[offset, offset+length) or throws.
BytesView slice(BytesView data, size_t offset, size_t length);

// --- Text encodings -------------------------------------------------------
std::string hex_lower(BytesView bytes);
std::string hex_upper(BytesView bytes);
// Accepts upper/lower case; throws on odd length or invalid digits.
Bytes from_hex(std::string_view text);

// RFC 4648 standard alphabet with padding.
std::string base64_encode(BytesView bytes);
// Accepts standard alphabet; tolerates missing padding and ASCII whitespace; throws otherwise.
Bytes base64_decode(std::string_view text);
// RFC 4648 URL-safe alphabet without padding (JWS/JWE).

// --- Secret hygiene ---------------------------------------------------------
void secure_zero(void* data, size_t size);
inline void secure_zero(Bytes& bytes) { secure_zero(bytes.data(), bytes.size()); }
inline void secure_zero(std::string& text) { secure_zero(text.data(), text.size()); }

// A byte vector that wipes its contents when destroyed or reassigned (Rust Zeroizing<Vec<u8>>).
class SecretBytes {
public:
    SecretBytes() = default;
    explicit SecretBytes(Bytes bytes) : bytes_(std::move(bytes)) {}
    explicit SecretBytes(size_t size) : bytes_(size, 0) {}
    SecretBytes(const SecretBytes&) = default;
    SecretBytes(SecretBytes&& other) noexcept : bytes_(std::move(other.bytes_)) {}
    SecretBytes& operator=(const SecretBytes& other) { if (this != &other) { wipe(); bytes_ = other.bytes_; } return *this; }
    SecretBytes& operator=(SecretBytes&& other) noexcept { if (this != &other) { wipe(); bytes_ = std::move(other.bytes_); } return *this; }
    ~SecretBytes() { wipe(); }

    Bytes& get() { return bytes_; }
    const Bytes& get() const { return bytes_; }
    uint8_t* data() { return bytes_.data(); }
    const uint8_t* data() const { return bytes_.data(); }
    size_t size() const { return bytes_.size(); }
    bool empty() const { return bytes_.empty(); }
    operator BytesView() const { return bytes_; }
    uint8_t& operator[](size_t i) { return bytes_[i]; }
    const uint8_t& operator[](size_t i) const { return bytes_[i]; }

private:
    void wipe() { secure_zero(bytes_); }
    Bytes bytes_;
};

}  // namespace ipa
