// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "fairplay/fairplay_key.h"

#include <cstring>
#include "core/fmt.h"
#include <vector>

#include "core/crypto.h"
#include "core/error.h"

namespace ipa::fairplay {

namespace {

constexpr size_t kTableBytes = CurrentSinfModel::kTableBytes;
constexpr size_t kV3SourceBytes = CurrentSinfModel::kV3SourceBytes;
constexpr size_t kV1Bytes = 8 + 4 + 4 + 32 + 16 + 16 + kTableBytes;
constexpr size_t kV2Bytes = 8 + 4 + 4 + 32 + 4 + 4 + 16 + 16 + kTableBytes;
constexpr size_t kV3Bytes = 8 + 4 + 4 + 32 + 4 + 4 + 4 + 4 + 4 + 16 + kTableBytes + kV3SourceBytes + kTableBytes;

SinfSelector selector_from_model(BytesView bytes) {
    return SinfSelector{le32(bytes.data() + 48), le32(bytes.data() + 52)};
}

void validate_permutations(BytesView tables) {
    for (size_t index = 0; index < tables.size() / 256; ++index) {
        std::array<bool, 256> seen{};
        for (size_t i = 0; i < 256; ++i) {
            uint8_t byte = tables[index * 256 + i];
            if (seen[byte]) bailf("FairPlay model table {} is not a permutation", index);
            seen[byte] = true;
        }
    }
}

struct Span {
    std::array<uint8_t, 4> type;
    size_t start;
    size_t end;
};

std::vector<Span> atom_spans(BytesView bytes, size_t start, size_t end) {
    std::vector<Span> result;
    size_t cursor = start;
    while (cursor < end) {
        if (end - cursor < 8) bail("SINF atom list has a truncated header");
        size_t size = be32(bytes.data() + cursor);
        if (size < 8 || size > end - cursor) bail("SINF atom has invalid bounds");
        Span span;
        std::memcpy(span.type.data(), bytes.data() + cursor + 4, 4);
        span.start = cursor + 8;
        span.end = cursor + size;
        result.push_back(span);
        cursor += size;
    }
    return result;
}

Span unique_span(const std::vector<Span>& spans, const char (&type)[5]) {
    const Span* found = nullptr;
    size_t count = 0;
    for (const auto& span : spans) {
        if (std::memcmp(span.type.data(), type, 4) == 0) {
            if (!found) found = &span;
            ++count;
        }
    }
    if (count != 1) bailf("SINF does not contain exactly one {} atom", std::string_view(type, 4));
    return *found;
}

Key16 validate_legacy_plaintext(BytesView plaintext) {
    struct Expected {
        const char* type;
        size_t size;  // 0 = "righ" range rule
    };
    static constexpr Expected kExpected[] = {{"key ", 24}, {"iviv", 24}, {"tmpr", 24}, {"righ", 0}, {"name", 264}};
    size_t cursor = 0;
    Key16 key{};
    for (size_t index = 0; index < 5; ++index) {
        const auto& expected = kExpected[index];
        if (plaintext.size() - std::min(plaintext.size(), cursor) < 8) bail("FairPlay plaintext atom is truncated");
        size_t size = be32(plaintext.data() + cursor);
        bool valid_size = expected.size == 0 ? (size >= 88 && size <= 264 && size % 8 == 0) : size == expected.size;
        if (!valid_size || size > plaintext.size() - cursor ||
            std::memcmp(plaintext.data() + cursor + 4, expected.type, 4) != 0)
            bail("FairPlay plaintext has invalid atom geometry");
        if (index == 0) std::memcpy(key.data(), plaintext.data() + cursor + 8, 16);
        cursor += size;
    }
    if (cursor != plaintext.size()) bail("FairPlay plaintext has trailing data");
    return key;
}

void validate_v3_plaintext(const uint8_t* bytes) {
    if (std::memcmp(bytes, "itun", 4) != 0 || be32(bytes + 4) != 12 || std::memcmp(bytes + 8, "vers", 4) != 0 ||
        be32(bytes + 12) != 1)
        bail("FairPlay version 3 plaintext has invalid header");
    struct Atom {
        size_t offset;
        uint32_t size;
        const char* type;
    };
    static constexpr Atom kAtoms[] = {
        {16, 24, "key "}, {40, 24, "iviv"}, {64, 24, "tmpr"}, {88, 88, "righ"}, {176, 264, "name"}};
    for (const auto& atom : kAtoms) {
        if (be32(bytes + atom.offset) != atom.size || std::memcmp(bytes + atom.offset + 4, atom.type, 4) != 0)
            bail("FairPlay version 3 plaintext has invalid atom geometry");
    }
    if (176 + size_t(be32(bytes + 176)) != kV3SourceBytes + 8)
        bail("FairPlay version 3 plaintext has invalid name geometry");
}

}  // namespace

CurrentSinfModel::~CurrentSinfModel() {
    secure_zero(key_.data(), key_.size());
    secure_zero(whitening_.data(), whitening_.size());
    secure_zero(input_decode_.data(), input_decode_.size());
    secure_zero(output_encode_.data(), output_encode_.size());
    secure_zero(output_mask_.data(), output_mask_.size());
    secure_zero(post_decode_.data(), post_decode_.size());
    secure_zero(&final_xor_, 1);
}

CurrentSinfModel::CurrentSinfModel(CurrentSinfModel&& other) noexcept
    : version_(other.version_),
      selector_(other.selector_),
      key_(other.key_),
      whitening_(other.whitening_),
      input_decode_(other.input_decode_),
      source_offset_(other.source_offset_),
      output_encode_(other.output_encode_),
      output_mask_(other.output_mask_),
      post_decode_(other.post_decode_),
      final_xor_(other.final_xor_) {}

CurrentSinfModel CurrentSinfModel::parse(BytesView bytes) {
    if (bytes.size() < 16 || le32(bytes.data() + 12) != bytes.size()) bail("invalid current SINF model envelope");
    uint32_t version = le32(bytes.data() + 8);
    std::string_view magic(reinterpret_cast<const char*>(bytes.data()), 8);
    using namespace std::string_view_literals;
    size_t payload = 0;
    std::optional<SinfSelector> selector;
    size_t source_offset = 0;
    uint8_t final_xor = 0;
    if (bytes.size() == kV1Bytes && (magic == "FPS26A4\0"sv || magic == "FPSENR1\0"sv) && version == 1) {
        payload = 48;
    } else if (bytes.size() == kV2Bytes && magic == "FPSENR2\0"sv && version == 2) {
        payload = 56;
        selector = selector_from_model(bytes);
    } else if (bytes.size() == kV3Bytes && magic == "FPSENR3\0"sv && version == 3) {
        int32_t offset = int32_t(le32(bytes.data() + 56));
        size_t length = le32(bytes.data() + 60);
        if (offset < 0 || length != kV3SourceBytes || bytes[65] != 0 || bytes[66] != 0 || bytes[67] != 0)
            bail("invalid current SINF version 3 geometry");
        payload = 68;
        selector = selector_from_model(bytes);
        source_offset = size_t(offset);
        final_xor = bytes[64];
    } else {
        bail("invalid current SINF model envelope");
    }
    CurrentSinfModel model;
    model.version_ = version;
    model.selector_ = selector;
    std::memcpy(model.key_.data(), bytes.data() + payload, 16);
    model.source_offset_ = source_offset;
    model.final_xor_ = final_xor;
    if (version < 3) {
        std::memcpy(model.whitening_.data(), bytes.data() + payload + 16, 16);
        std::memcpy(model.input_decode_.data(), bytes.data() + payload + 32, kTableBytes);
        validate_permutations(model.input_decode_);
    } else {
        size_t cursor = payload + 16;
        std::memcpy(model.output_encode_.data(), bytes.data() + cursor, kTableBytes);
        cursor += kTableBytes;
        std::memcpy(model.output_mask_.data(), bytes.data() + cursor, kV3SourceBytes);
        cursor += kV3SourceBytes;
        std::memcpy(model.post_decode_.data(), bytes.data() + cursor, kTableBytes);
        validate_permutations(model.output_encode_);
        validate_permutations(model.post_decode_);
    }
    return model;
}

std::pair<SinfSelector, CurrentSinfModel::AtomSpan> CurrentSinfModel::sinf_private(BytesView bytes) {
    auto roots = atom_spans(bytes, 0, bytes.size());
    if (roots.size() != 1 || std::memcmp(roots[0].type.data(), "sinf", 4) != 0)
        bail("SINF must contain one complete root atom");
    auto children = atom_spans(bytes, roots[0].start, roots[0].end);
    Span schi = unique_span(children, "schi");
    auto fields = atom_spans(bytes, schi.start, schi.end);
    Span user = unique_span(fields, "user");
    Span key = unique_span(fields, "key ");
    if (user.end - user.start != 4 || key.end - key.start != 4) bail("SINF selector has invalid geometry");
    SinfSelector selector{be32(bytes.data() + user.start), be32(bytes.data() + key.start)};
    Span priv = unique_span(fields, "priv");
    return {selector, AtomSpan{priv.type, priv.start, priv.end}};
}

Key16 CurrentSinfModel::logical_key(BytesView sinf) const {
    auto [selector, priv] = sinf_private(sinf);
    if (selector_ && *selector_ != selector) bail("SINF selector does not match the FairPlay model");
    SecretKey16 inner(version_ < 3 ? legacy_inner_key(sinf.subspan(priv.start, priv.end - priv.start))
                                   : v3_inner_key(sinf, priv));
    return logical_from_inner(inner.bytes);
}

Key16 CurrentSinfModel::legacy_inner_key(BytesView source) const {
    if (source.size() < 48) bail("SINF priv source is too short for selected model");
    size_t body = source.size() - 16;
    size_t trailer = body % 16;
    size_t ciphertext = body - trailer;
    if (ciphertext < 32 || (trailer != 0 && trailer != 8)) bail("SINF priv block geometry does not match selected model");
    size_t encoded = 16 + ciphertext;
    for (size_t i = encoded; i < source.size(); ++i)
        if (source[i] != 0) bail("SINF priv trailer does not match selected model");
    SecretBytes logical(encoded);
    for (size_t index = 0; index < encoded; ++index) {
        size_t position = index % 16;
        logical[index] = input_decode_[position * 256 + (source[index] ^ whitening_[position])];
    }
    crypto::Aes cipher(BytesView(key_.data(), key_.size()));
    SecretBytes plaintext(ciphertext + trailer);
    uint8_t previous[16];
    std::memcpy(previous, logical.data(), 16);
    uint8_t block[16];
    for (size_t index = 0; index < ciphertext / 16; ++index) {
        const uint8_t* chunk = logical.data() + 16 + index * 16;
        cipher.decrypt_block(chunk, block);
        for (size_t offset = 0; offset < 16; ++offset) plaintext[index * 16 + offset] = block[offset] ^ previous[offset];
        std::memcpy(previous, chunk, 16);
    }
    secure_zero(block, sizeof block);
    secure_zero(previous, sizeof previous);
    return validate_legacy_plaintext(plaintext);
}

Key16 CurrentSinfModel::v3_inner_key(BytesView sinf, AtomSpan priv) const {
    auto end = detail::checked_add(source_offset_, kV3SourceBytes);
    if (!end) bail("FairPlay source offset overflow");
    if (source_offset_ < priv.start || source_offset_ > priv.end || *end > sinf.size())
        bail("SINF version 3 source has invalid bounds");
    const uint8_t* source = sinf.data() + source_offset_;
    crypto::Aes cipher(BytesView(key_.data(), key_.size()));
    SecretBytes plaintext(kV3SourceBytes);
    uint8_t block[16];
    for (size_t index = 0; index < kV3SourceBytes / 16; ++index) {
        cipher.decrypt_block(source + index * 16, block);
        for (size_t position = 0; position < 16; ++position) {
            size_t byte_index = index * 16 + position;
            uint8_t external = output_encode_[position * 256 + block[position]] ^ output_mask_[byte_index];
            plaintext[byte_index] = post_decode_[position * 256 + external] ^ final_xor_;
        }
    }
    secure_zero(block, sizeof block);
    validate_v3_plaintext(plaintext.data());
    Key16 inner;
    std::memcpy(inner.data(), plaintext.data() + 24, 16);
    return inner;
}

Key16 logical_from_inner(const Key16& inner) {
    Key16 result{};
    for (uint32_t word = 0; word < 4; ++word) {
        uint32_t decoded = be32(inner.data() + word * 4);
        uint32_t logical = decoded + (13 + word) * 0xa6b13d89u;
        store_le32(result.data() + word * 4, logical);
    }
    return result;
}

}  // namespace ipa::fairplay
