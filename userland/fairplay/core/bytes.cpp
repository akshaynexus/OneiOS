// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "core/bytes.h"

#include <atomic>
#include "core/fmt.h"

#include "core/error.h"

namespace ipa {
namespace {

void require(BytesView data, size_t offset, size_t length) {
    if (offset > data.size() || length > data.size() - offset)
        bail(ipa::fmt("truncated data: need {} bytes at offset {}, have {}", length, offset, data.size()));
}

constexpr char kHexLower[] = "0123456789abcdef";
constexpr char kHexUpper[] = "0123456789ABCDEF";
constexpr char kBase64[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

int hex_value(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

std::string encode64(BytesView bytes) {
    const char* alphabet = kBase64;
    std::string out;
    out.reserve((bytes.size() + 2) / 3 * 4);
    size_t i = 0;
    for (; i + 3 <= bytes.size(); i += 3) {
        uint32_t v = uint32_t(bytes[i]) << 16 | uint32_t(bytes[i + 1]) << 8 | bytes[i + 2];
        out += alphabet[v >> 18 & 63];
        out += alphabet[v >> 12 & 63];
        out += alphabet[v >> 6 & 63];
        out += alphabet[v & 63];
    }
    size_t rest = bytes.size() - i;
    if (rest == 1) {
        uint32_t v = uint32_t(bytes[i]) << 16;
        out += alphabet[v >> 18 & 63];
        out += alphabet[v >> 12 & 63];
        out += "==";
    } else if (rest == 2) {
        uint32_t v = uint32_t(bytes[i]) << 16 | uint32_t(bytes[i + 1]) << 8;
        out += alphabet[v >> 18 & 63];
        out += alphabet[v >> 12 & 63];
        out += alphabet[v >> 6 & 63];
        out += '=';
    }
    return out;
}

Bytes decode64(std::string_view text) {
    Bytes out;
    out.reserve(text.size() / 4 * 3 + 3);
    uint32_t accumulator = 0;
    int bits = 0;
    size_t padding = 0;
    size_t symbols = 0;
    for (char c : text) {
        if (c == ' ' || c == '\n' || c == '\r' || c == '\t') continue;
        if (c == '=') {
            ++padding;
            continue;
        }
        if (padding) bail("invalid base64: data after padding");
        int value;
        if (c >= 'A' && c <= 'Z') value = c - 'A';
        else if (c >= 'a' && c <= 'z') value = c - 'a' + 26;
        else if (c >= '0' && c <= '9') value = c - '0' + 52;
        else if (c == '+') value = 62;
        else if (c == '/') value = 63;
        else bail(ipa::fmt("invalid base64 character 0x{:02x}", uint8_t(c)));
        accumulator = accumulator << 6 | uint32_t(value);
        bits += 6;
        ++symbols;
        if (bits >= 8) {
            bits -= 8;
            out.push_back(uint8_t(accumulator >> bits));
        }
    }
    if (symbols % 4 == 1) bail("invalid base64 length");
    if (padding > 2) bail("invalid base64 padding");
    // Trailing bits must be zero (canonical encoding).
    if (bits > 0 && (accumulator & ((1u << bits) - 1)) != 0) bail("invalid base64 trailing bits");
    return out;
}

}  // namespace

uint16_t read_le16(BytesView data, size_t offset) { require(data, offset, 2); return le16(data.data() + offset); }
uint32_t read_le32(BytesView data, size_t offset) { require(data, offset, 4); return le32(data.data() + offset); }
uint64_t read_le64(BytesView data, size_t offset) { require(data, offset, 8); return le64(data.data() + offset); }
uint16_t read_be16(BytesView data, size_t offset) { require(data, offset, 2); return be16(data.data() + offset); }
uint32_t read_be32(BytesView data, size_t offset) { require(data, offset, 4); return be32(data.data() + offset); }
uint64_t read_be64(BytesView data, size_t offset) { require(data, offset, 8); return be64(data.data() + offset); }

BytesView slice(BytesView data, size_t offset, size_t length) {
    require(data, offset, length);
    return data.subspan(offset, length);
}

std::string hex_lower(BytesView bytes) {
    std::string out(bytes.size() * 2, '0');
    for (size_t i = 0; i < bytes.size(); ++i) {
        out[2 * i] = kHexLower[bytes[i] >> 4];
        out[2 * i + 1] = kHexLower[bytes[i] & 15];
    }
    return out;
}

std::string hex_upper(BytesView bytes) {
    std::string out(bytes.size() * 2, '0');
    for (size_t i = 0; i < bytes.size(); ++i) {
        out[2 * i] = kHexUpper[bytes[i] >> 4];
        out[2 * i + 1] = kHexUpper[bytes[i] & 15];
    }
    return out;
}

Bytes from_hex(std::string_view text) {
    if (text.size() % 2) bail("invalid hex: odd length");
    Bytes out(text.size() / 2);
    for (size_t i = 0; i < out.size(); ++i) {
        int hi = hex_value(text[2 * i]);
        int lo = hex_value(text[2 * i + 1]);
        if (hi < 0 || lo < 0) bail("invalid hex digit");
        out[i] = uint8_t(hi << 4 | lo);
    }
    return out;
}

std::string base64_encode(BytesView bytes) { return encode64(bytes); }
Bytes base64_decode(std::string_view text) { return decode64(text); }

void secure_zero(void* data, size_t size) {
    if (!data || !size) return;
    volatile uint8_t* p = static_cast<volatile uint8_t*>(data);
    while (size--) *p++ = 0;
    std::atomic_signal_fence(std::memory_order_seq_cst);
}

}  // namespace ipa
