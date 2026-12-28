// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Minimal ASN.1 DER reader (X.509 certificates, PKCS#8 keys, RSA public keys).
#pragma once

#include <cstdint>
#include <optional>
#include <string>
#include <vector>

#include "core/bytes.h"

namespace ipa::der {

// Universal tags (class/constructed bits included as they appear on the wire).
constexpr uint8_t kBoolean = 0x01;
constexpr uint8_t kInteger = 0x02;
constexpr uint8_t kBitString = 0x03;
constexpr uint8_t kOctetString = 0x04;
constexpr uint8_t kNull = 0x05;
constexpr uint8_t kOid = 0x06;
constexpr uint8_t kUtf8String = 0x0c;
constexpr uint8_t kPrintableString = 0x13;
constexpr uint8_t kIa5String = 0x16;
constexpr uint8_t kUtcTime = 0x17;
constexpr uint8_t kGeneralizedTime = 0x18;
constexpr uint8_t kSequence = 0x30;
constexpr uint8_t kSet = 0x31;

struct Element {
    uint8_t tag = 0;
    BytesView value;    // content octets
    BytesView encoded;  // full TLV
    bool constructed() const { return (tag & 0x20) != 0; }
    // Context-specific tag number for [n] (tag 0xa0+n / 0x80+n), or -1.
    int context_number() const { return (tag & 0xc0) == 0x80 ? (tag & 0x1f) : -1; }
};

// Sequential reader over concatenated TLVs. All methods throw ipa::Error on
// malformed or non-canonical (indefinite length) encodings.
class Reader {
public:
    explicit Reader(BytesView data) : data_(data) {}
    bool empty() const { return position_ >= data_.size(); }
    Element next();
    // Next element must have `tag`.
    Element expect(uint8_t tag);
    std::optional<Element> peek() const;
    // Next element only if its tag matches.
    std::optional<Element> optional(uint8_t tag);
    void finish() const;  // throws unless all input was consumed

private:
    BytesView data_;
    size_t position_ = 0;
};

// Dotted OID string ("1.2.840.113549.1.1.5").
std::string oid_to_string(BytesView oid);
// Unsigned big-endian integer content with leading zero stripped (rejects negatives).
BytesView unsigned_integer(const Element& integer);
// BIT STRING payload (requires 0 unused bits).
BytesView bit_string(const Element& bits);

}  // namespace ipa::der
