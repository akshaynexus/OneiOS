// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Minimal ASN.1 DER reader: definite-length TLVs with canonical (minimal)
// length encodings, low tag numbers, and the scalar decoders X.509 / PKCS#8
// parsing needs.
#include "core/der.h"

#include <limits>

#include "core/error.h"

namespace ipa::der {
namespace {

// Parses the TLV starting at `position`; stores the following position in `next`.
Element parse_element(BytesView data, size_t position, size_t& next) {
    if (position >= data.size()) bail("DER: unexpected end of data");
    const uint8_t tag = data[position];
    if (tag == 0x00) bail("DER: unexpected end-of-contents marker");
    if ((tag & 0x1f) == 0x1f) bailf("DER: unsupported high tag number form (tag 0x{:02x})", tag);
    size_t cursor = position + 1;
    if (cursor >= data.size()) bail("DER: truncated length");
    const uint8_t first = data[cursor++];
    size_t length = 0;
    if (first < 0x80) {
        length = first;
    } else if (first == 0x80) {
        bail("DER: indefinite length encoding is not allowed");
    } else {
        const size_t count = first & 0x7f;
        if (count > 4) bailf("DER: length field of {} bytes is too large", count);
        if (data.size() - cursor < count) bail("DER: truncated length");
        if (data[cursor] == 0) bail("DER: non-minimal length encoding");
        for (size_t i = 0; i < count; ++i) length = length << 8 | data[cursor++];
        if (length < 0x80) bail("DER: non-minimal length encoding");
    }
    if (data.size() - cursor < length)
        bailf("DER: value of tag 0x{:02x} ({} bytes) extends past the end of the data", tag, length);
    Element element;
    element.tag = tag;
    element.value = data.subspan(cursor, length);
    element.encoded = data.subspan(position, cursor + length - position);
    next = cursor + length;
    return element;
}

}  // namespace

Element Reader::next() {
    size_t following = 0;
    Element element = parse_element(data_, position_, following);
    position_ = following;
    return element;
}

Element Reader::expect(uint8_t tag) {
    size_t following = 0;
    Element element = parse_element(data_, position_, following);
    if (element.tag != tag) bailf("DER: unexpected tag 0x{:02x} (expected 0x{:02x})", element.tag, tag);
    position_ = following;
    return element;
}

std::optional<Element> Reader::peek() const {
    if (empty()) return std::nullopt;
    size_t following = 0;
    return parse_element(data_, position_, following);
}

std::optional<Element> Reader::optional(uint8_t tag) {
    if (empty()) return std::nullopt;
    size_t following = 0;
    Element element = parse_element(data_, position_, following);
    if (element.tag != tag) return std::nullopt;
    position_ = following;
    return element;
}

void Reader::finish() const {
    if (!empty()) bailf("DER: {} bytes of trailing data", data_.size() - position_);
}

std::string oid_to_string(BytesView oid) {
    if (oid.empty()) bail("DER: empty OBJECT IDENTIFIER");
    if (oid.back() & 0x80) bail("DER: truncated OBJECT IDENTIFIER");
    std::string out;
    uint64_t value = 0;
    bool arc_start = true;
    bool first_arc = true;
    for (uint8_t byte : oid) {
        if (arc_start && byte == 0x80) bail("DER: non-minimal OBJECT IDENTIFIER arc");
        if (value > (std::numeric_limits<uint64_t>::max() >> 7)) bail("DER: OBJECT IDENTIFIER arc is too large");
        value = value << 7 | (byte & 0x7f);
        arc_start = false;
        if (byte & 0x80) continue;
        if (first_arc) {
            if (value < 40)
                out = "0." + std::to_string(value);
            else if (value < 80)
                out = "1." + std::to_string(value - 40);
            else
                out = "2." + std::to_string(value - 80);
            first_arc = false;
        } else {
            out += '.';
            out += std::to_string(value);
        }
        value = 0;
        arc_start = true;
    }
    return out;
}

BytesView unsigned_integer(const Element& integer) {
    if (integer.tag != kInteger && integer.context_number() < 0)
        bailf("DER: expected INTEGER, found tag 0x{:02x}", integer.tag);
    BytesView value = integer.value;
    if (value.empty()) bail("DER: empty INTEGER");
    if (value[0] & 0x80) bail("DER: negative INTEGER where an unsigned value is required");
    if (value.size() > 1 && value[0] == 0) {
        if ((value[1] & 0x80) == 0) bail("DER: non-minimal INTEGER encoding");
        return value.subspan(1);
    }
    return value;
}

BytesView bit_string(const Element& bits) {
    if (bits.value.empty()) bail("DER: empty BIT STRING");
    if (bits.value[0] != 0) bail("DER: BIT STRING has unused bits");
    return bits.value.subspan(1);
}

}  // namespace ipa::der
