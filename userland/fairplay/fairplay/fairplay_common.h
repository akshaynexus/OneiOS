// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Internal helpers shared by the FairPlay port (not part of the module API).
#pragma once

#include <array>
#include <cstdint>
#include <cstring>
#include <optional>
#include <string>
#include <string_view>

#include "core/bytes.h"
#include "core/crypto.h"
#include "core/error.h"

namespace ipa::fairplay {

using Key16 = std::array<uint8_t, 16>;

// A 16-byte key that is wiped on destruction (Zeroizing<[u8; 16]>).
struct SecretKey16 {
    Key16 bytes{};
    SecretKey16() = default;
    explicit SecretKey16(const Key16& value) : bytes(value) {}
    SecretKey16(const SecretKey16&) = default;
    SecretKey16& operator=(const SecretKey16&) = default;
    ~SecretKey16() { secure_zero(bytes.data(), bytes.size()); }
    const uint8_t* data() const { return bytes.data(); }
    uint8_t* data() { return bytes.data(); }
    operator BytesView() const { return {bytes.data(), bytes.size()}; }
};

namespace detail {

// Rust-style checked arithmetic on usize/u64.
inline std::optional<size_t> checked_add(size_t a, size_t b) {
    size_t result;
    if (__builtin_add_overflow(a, b, &result)) return std::nullopt;
    return result;
}
inline std::optional<size_t> checked_mul(size_t a, size_t b) {
    size_t result;
    if (__builtin_mul_overflow(a, b, &result)) return std::nullopt;
    return result;
}
inline std::optional<uint64_t> checked_add64(uint64_t a, uint64_t b) {
    uint64_t result;
    if (__builtin_add_overflow(a, b, &result)) return std::nullopt;
    return result;
}
// Option::context(): the value or bail(message).
template <typename T>
T require(const std::optional<T>& value, std::string_view message) {
    if (!value) bail(std::string(message));
    return *value;
}

inline uint32_t load_le32(BytesView bytes, size_t offset) { return le32(bytes.data() + offset); }
inline uint32_t load_be32(BytesView bytes, size_t offset) { return be32(bytes.data() + offset); }

// std::io::Error Display ("No such file or directory (os error 2)") as an Io error.
Error rust_io_error(int err);
[[noreturn]] void throw_rust_io_error(int err);

// String::from_utf8_lossy.
std::string lossy(BytesView bytes);
inline std::string lossy(std::string_view text) { return lossy(view(text)); }
// Rust `{:?}` of a str (quoted, with escapes).
std::string debug_string(std::string_view text);

// SHA-256 lowercase hex (`format!("{:x}", Sha256::digest(..))`).
inline std::string sha256_hex(BytesView bytes) { return crypto::sha256_hex(bytes); }
inline std::string hex(BytesView bytes) { return hex_lower(bytes); }

// Rust Path::file_name / Path::parent (lexical; trailing separators and "."
// components are ignored like std::path::Components).
std::optional<std::string> path_file_name(std::string_view path);
// Path::parent() filtered for emptiness, else "." (destination_parent).
std::string path_parent_or_dot(std::string_view path);
// std::path::absolute (lexical, no symlink resolution; keeps "..").
std::string path_absolute(std::string_view path);

}  // namespace detail
}  // namespace ipa::fairplay
