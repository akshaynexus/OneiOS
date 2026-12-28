// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "fairplay/fairplay_scinfo.h"

#include <algorithm>
#include <cstring>
#include <optional>
#include <string>
#include <vector>

#include "core/crypto.h"
#include "core/error.h"
#include "core/operation.h"
#include "core/strings.h"
#include "fairplay/fairplay_common.h"
#include "fairplay/fairplay_supf.h"

namespace ipa::fairplay {

namespace {

constexpr const char* kAuthorityModulus =
    "b2673c5d2ae78ff277cfef31bcd104fdea9fd08629900aa3ff644aef69f40ab9efc4c463ca3a2d213d528c238929aadb17dccb28c469cd72"
    "24c210c1f4781d3116c5e6ea191d2a33be80abdc1148062a1f0e6181cd799a5d12f48490c87cf6789b52f8faf1886e1072f85dcb88ecb655"
    "1497a44d0bc14f276799a6a4b3d7daad";

// --- Strict DER (the subset x509-cert/der 0.7 enforce for these certificates) ---

struct Tlv {
    uint8_t tag = 0;
    BytesView value;
    BytesView encoded;
};

class DerReader {
public:
    explicit DerReader(BytesView data) : data_(data) {}
    bool empty() const { return position_ >= data_.size(); }

    std::optional<uint8_t> peek_tag() const {
        if (empty()) return std::nullopt;
        return data_[position_];
    }

    Tlv next() {
        size_t start = position_;
        if (data_.size() - position_ < 2) bail("DER element is truncated");
        uint8_t tag = data_[position_++];
        if ((tag & 0x1f) == 0x1f) bail("DER high tag numbers are unsupported");
        uint8_t first = data_[position_++];
        size_t length = 0;
        if (first < 0x80) {
            length = first;
        } else {
            size_t count = first & 0x7f;
            if (count == 0) bail("DER indefinite length");
            if (count > 4 || data_.size() - position_ < count) bail("DER length is invalid");
            for (size_t i = 0; i < count; ++i) length = (length << 8) | data_[position_++];
            // Canonical: no leading zero octet and long form only above 127.
            if (data_[start + 2] == 0 || length < 0x80) bail("DER length is not canonical");
        }
        if (data_.size() - position_ < length) bail("DER element exceeds its container");
        Tlv tlv;
        tlv.tag = tag;
        tlv.value = data_.subspan(position_, length);
        position_ += length;
        tlv.encoded = data_.subspan(start, position_ - start);
        return tlv;
    }

    Tlv expect(uint8_t tag) {
        auto actual = peek_tag();
        if (!actual || *actual != tag) bail("unexpected DER tag");
        return next();
    }

    std::optional<Tlv> optional(uint8_t tag) {
        auto actual = peek_tag();
        if (!actual || *actual != tag) return std::nullopt;
        return next();
    }

    void finish() const {
        if (!empty()) bail("trailing DER data");
    }

private:
    BytesView data_;
    size_t position_ = 0;
};

constexpr uint8_t kBoolean = 0x01, kInteger = 0x02, kBitString = 0x03, kOctetString = 0x04, kNull = 0x05,
                  kOid = 0x06, kUtf8String = 0x0c, kPrintableString = 0x13, kTeletexString = 0x14,
                  kIa5String = 0x16, kUtcTime = 0x17, kGeneralizedTime = 0x18, kBmpString = 0x1e,
                  kSequence = 0x30, kSet = 0x31;

void append_length(Bytes& out, size_t length) {
    if (length < 0x80) {
        out.push_back(uint8_t(length));
        return;
    }
    uint8_t buffer[8];
    int count = 0;
    while (length) {
        buffer[count++] = uint8_t(length);
        length >>= 8;
    }
    out.push_back(uint8_t(0x80 | count));
    while (count) out.push_back(buffer[--count]);
}

Bytes encode_tlv(uint8_t tag, BytesView content) {
    Bytes out;
    out.reserve(content.size() + 6);
    out.push_back(tag);
    append_length(out, content.size());
    append(out, content);
    return out;
}

bool equal_bytes(BytesView value, std::initializer_list<uint8_t> expected) {
    return value.size() == expected.size() && std::equal(value.begin(), value.end(), expected.begin());
}

void validate_oid(const Tlv& oid) {
    BytesView v = oid.value;
    if (v.empty() || (v.back() & 0x80) != 0) bail("invalid OID encoding");
    bool start = true;
    for (uint8_t byte : v) {
        if (start && byte == 0x80) bail("invalid OID encoding");
        start = (byte & 0x80) == 0;
    }
}

// INTEGER content must be minimally encoded (der Int / UintRef).
void validate_integer(BytesView value) {
    if (value.empty()) bail("empty DER INTEGER");
    if (value.size() > 1 && ((value[0] == 0x00 && value[1] < 0x80) || (value[0] == 0xff && value[1] >= 0x80)))
        bail("non-canonical DER INTEGER");
}

// UintRef::decode -> as_bytes(): unsigned big-endian without the sign octet.
BytesView unsigned_integer(BytesView value) {
    validate_integer(value);
    if (value[0] >= 0x80) bail("negative DER INTEGER");
    if (value.size() > 1 && value[0] == 0) return value.subspan(1);
    return value;
}

void validate_bit_string(BytesView value) {
    if (value.empty() || value[0] > 7 || (value[0] != 0 && value.size() == 1)) bail("invalid DER BIT STRING");
}

// BitStringRef::as_bytes(): payload only when there are no unused bits.
std::optional<BytesView> bit_string_bytes(BytesView value) {
    if (value[0] != 0) return std::nullopt;
    return value.subspan(1);
}

bool decode_boolean(BytesView value) {
    if (value.size() != 1 || (value[0] != 0 && value[0] != 0xff)) bail("invalid DER BOOLEAN");
    return value[0] == 0xff;
}

bool leap(int year) { return (year % 4 == 0 && year % 100 != 0) || year % 400 == 0; }

void validate_time(const Tlv& time) {
    BytesView v = time.value;
    auto digits = [&](size_t offset, size_t count) {
        int value = 0;
        for (size_t i = 0; i < count; ++i) {
            uint8_t c = v[offset + i];
            if (c < '0' || c > '9') bail("invalid DER time");
            value = value * 10 + (c - '0');
        }
        return value;
    };
    int year = 0;
    size_t cursor = 0;
    if (time.tag == kUtcTime) {
        if (v.size() != 13) bail("invalid DER UTCTime");
        int yy = digits(0, 2);
        year = yy >= 50 ? 1900 + yy : 2000 + yy;
        cursor = 2;
    } else {
        if (v.size() != 15) bail("invalid DER GeneralizedTime");
        year = digits(0, 4);
        cursor = 4;
    }
    int month = digits(cursor, 2), day = digits(cursor + 2, 2), hour = digits(cursor + 4, 2),
        minute = digits(cursor + 6, 2), second = digits(cursor + 8, 2);
    if (v.back() != 'Z') bail("invalid DER time zone");
    static constexpr int kDays[12] = {31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31};
    if (year < 1970 || month < 1 || month > 12 || day < 1 ||
        day > kDays[month - 1] + (month == 2 && leap(year) ? 1 : 0) || hour > 23 || minute > 59 || second > 59)
        bail("invalid DER time value");
}

struct AlgorithmIdentifier {
    BytesView oid;
    std::optional<Tlv> parameters;
    BytesView encoded;
};

AlgorithmIdentifier parse_algorithm(const Tlv& sequence) {
    DerReader reader(sequence.value);
    Tlv oid = reader.expect(kOid);
    validate_oid(oid);
    AlgorithmIdentifier result{oid.value, std::nullopt, sequence.encoded};
    if (!reader.empty()) result.parameters = reader.next();
    reader.finish();
    return result;
}

std::string name_value(const Tlv& value) {
    BytesView bytes = value.value;
    std::string_view text(reinterpret_cast<const char*>(bytes.data()), bytes.size());
    switch (value.tag) {
        case kUtf8String:
            if (!str::is_valid_utf8(text)) bail("invalid UTF-8 distinguished name");
            return std::string(text);
        case kPrintableString:
            for (char c : text) {
                bool ok = (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') ||
                          std::strchr(" '()+,-./:=?", c) != nullptr;
                if (!ok || c == 0) bail("invalid PrintableString");
            }
            return std::string(text);
        case kIa5String:
            for (unsigned char c : text)
                if (c >= 0x80) bail("invalid IA5String");
            return std::string(text);
        case kTeletexString: {
            std::string out;
            for (unsigned char c : text) {
                if (c < 0x80) {
                    out += char(c);
                } else {
                    out += char(0xc0 | (c >> 6));
                    out += char(0x80 | (c & 0x3f));
                }
            }
            return out;
        }
        case kBmpString: {
            if (bytes.size() % 2 != 0) bail("invalid BMP distinguished name");
            std::string out;
            for (size_t i = 0; i < bytes.size(); i += 2) {
                uint32_t unit = be16(bytes.data() + i);
                uint32_t code = unit;
                if (unit >= 0xd800 && unit <= 0xdbff) {
                    if (i + 4 > bytes.size()) bail("invalid UTF-16 distinguished name");
                    uint32_t low = be16(bytes.data() + i + 2);
                    if (low < 0xdc00 || low > 0xdfff) bail("invalid UTF-16 distinguished name");
                    code = 0x10000 + ((unit - 0xd800) << 10) + (low - 0xdc00);
                    i += 2;
                } else if (unit >= 0xdc00 && unit <= 0xdfff) {
                    bail("invalid UTF-16 distinguished name");
                }
                if (code < 0x80) {
                    out += char(code);
                } else if (code < 0x800) {
                    out += char(0xc0 | (code >> 6));
                    out += char(0x80 | (code & 0x3f));
                } else if (code < 0x10000) {
                    out += char(0xe0 | (code >> 12));
                    out += char(0x80 | ((code >> 6) & 0x3f));
                    out += char(0x80 | (code & 0x3f));
                } else {
                    out += char(0xf0 | (code >> 18));
                    out += char(0x80 | ((code >> 12) & 0x3f));
                    out += char(0x80 | ((code >> 6) & 0x3f));
                    out += char(0x80 | (code & 0x3f));
                }
            }
            return out;
        }
        default: bail("unsupported FairPlay distinguished-name string");
    }
}

struct Names {
    std::vector<std::string> common, organization, unit;
};

struct ParsedName {
    Names names;
    Bytes canonical;  // re-encoded Name (RDN sets in DER order)
};

ParsedName parse_name(const Tlv& name) {
    if (name.tag != kSequence) bail("unexpected DER tag");
    DerReader rdns(name.value);
    ParsedName result;
    Bytes content;
    while (!rdns.empty()) {
        Tlv set = rdns.expect(kSet);
        DerReader attributes(set.value);
        struct Attribute {
            Tlv oid;
            Tlv value;
            BytesView encoded;
        };
        std::vector<Attribute> list;
        while (!attributes.empty()) {
            Tlv attribute = attributes.expect(kSequence);
            DerReader fields(attribute.value);
            Tlv oid = fields.expect(kOid);
            validate_oid(oid);
            Tlv value = fields.next();
            fields.finish();
            list.push_back({oid, value, attribute.encoded});
        }
        // der_sort + validate: SET OF elements in DER order without duplicates.
        auto less = [](const Attribute& a, const Attribute& b) {
            if (!equal(a.oid.encoded, b.oid.encoded))
                return std::lexicographical_compare(a.oid.encoded.begin(), a.oid.encoded.end(), b.oid.encoded.begin(),
                                                    b.oid.encoded.end());
            return std::lexicographical_compare(a.value.encoded.begin(), a.value.encoded.end(),
                                                b.value.encoded.begin(), b.value.encoded.end());
        };
        std::stable_sort(list.begin(), list.end(), less);
        for (size_t i = 1; i < list.size(); ++i) {
            if (!less(list[i - 1], list[i])) bail("duplicate DER SET OF element");
        }
        Bytes set_content;
        for (const auto& attribute : list) {
            append(set_content, attribute.encoded);
            BytesView oid = attribute.oid.value;
            if (equal_bytes(oid, {0x55, 0x04, 0x03})) {
                result.names.common.push_back(name_value(attribute.value));
            } else if (equal_bytes(oid, {0x55, 0x04, 0x0a})) {
                result.names.organization.push_back(name_value(attribute.value));
            } else if (equal_bytes(oid, {0x55, 0x04, 0x0b})) {
                result.names.unit.push_back(name_value(attribute.value));
            }
        }
        append(content, encode_tlv(kSet, set_content));
    }
    result.canonical = encode_tlv(kSequence, content);
    return result;
}

struct Certificate {
    Bytes tbs_der;  // TbsCertificate::to_der() (re-encoded like x509-cert)
    AlgorithmIdentifier signature_algorithm;
    AlgorithmIdentifier tbs_signature;
    Names issuer;
    Names subject;
    AlgorithmIdentifier key_algorithm;
    BytesView subject_public_key;  // BIT STRING content (with unused-bits octet)
    BytesView signature;           // BIT STRING content
    std::vector<std::pair<Tlv, BytesView>> extensions;  // (OID, extnValue)
};

Certificate parse_certificate(BytesView der) {
    DerReader outer(der);
    Tlv certificate = outer.expect(kSequence);
    outer.finish();
    DerReader fields(certificate.value);
    Tlv tbs = fields.expect(kSequence);
    Certificate result;
    result.signature_algorithm = parse_algorithm(fields.expect(kSequence));
    Tlv signature = fields.expect(kBitString);
    validate_bit_string(signature.value);
    result.signature = signature.value;
    fields.finish();

    DerReader t(tbs.value);
    Bytes tbs_content;
    if (auto version = t.optional(0xa0)) {
        DerReader inner(version->value);
        Tlv integer = inner.expect(kInteger);
        inner.finish();
        validate_integer(integer.value);
        if (integer.value.size() != 1 || integer.value[0] > 2) bail("unsupported X.509 version");
        // DEFAULT v1 is omitted on re-encoding.
        if (integer.value[0] != 0) append(tbs_content, version->encoded);
    }
    Tlv serial = t.expect(kInteger);
    validate_integer(serial.value);
    if (serial.value.size() > 21) bail("X.509 serial number is too long");
    append(tbs_content, serial.encoded);
    Tlv tbs_signature = t.expect(kSequence);
    result.tbs_signature = parse_algorithm(tbs_signature);
    append(tbs_content, tbs_signature.encoded);
    ParsedName issuer = parse_name(t.expect(kSequence));
    result.issuer = std::move(issuer.names);
    append(tbs_content, issuer.canonical);
    Tlv validity = t.expect(kSequence);
    {
        DerReader times(validity.value);
        for (int i = 0; i < 2; ++i) {
            auto tag = times.peek_tag();
            if (!tag || (*tag != kUtcTime && *tag != kGeneralizedTime)) bail("invalid X.509 validity");
            validate_time(times.next());
        }
        times.finish();
    }
    append(tbs_content, validity.encoded);
    ParsedName subject = parse_name(t.expect(kSequence));
    result.subject = std::move(subject.names);
    append(tbs_content, subject.canonical);
    Tlv spki = t.expect(kSequence);
    {
        DerReader info(spki.value);
        result.key_algorithm = parse_algorithm(info.expect(kSequence));
        Tlv key = info.expect(kBitString);
        validate_bit_string(key.value);
        result.subject_public_key = key.value;
        info.finish();
    }
    append(tbs_content, spki.encoded);
    for (uint8_t tag : {uint8_t(0x81), uint8_t(0x82)}) {
        if (auto unique = t.optional(tag)) {
            validate_bit_string(unique->value);
            append(tbs_content, unique->encoded);
        }
    }
    if (auto wrapper = t.optional(0xa3)) {
        DerReader inner(wrapper->value);
        Tlv list = inner.expect(kSequence);
        inner.finish();
        DerReader items(list.value);
        Bytes list_content;
        while (!items.empty()) {
            Tlv extension = items.expect(kSequence);
            DerReader parts(extension.value);
            Tlv oid = parts.expect(kOid);
            validate_oid(oid);
            Bytes extension_content(oid.encoded.begin(), oid.encoded.end());
            if (auto critical = parts.optional(kBoolean)) {
                // DEFAULT FALSE is omitted on re-encoding.
                if (decode_boolean(critical->value)) append(extension_content, critical->encoded);
            }
            Tlv value = parts.expect(kOctetString);
            append(extension_content, value.encoded);
            parts.finish();
            result.extensions.emplace_back(oid, value.value);
            append(list_content, encode_tlv(kSequence, extension_content));
        }
        append(tbs_content, encode_tlv(0xa3, encode_tlv(kSequence, list_content)));
    }
    t.finish();
    result.tbs_der = encode_tlv(kSequence, tbs_content);
    return result;
}

// BasicConstraints ::= SEQUENCE { cA BOOLEAN DEFAULT FALSE, pathLenConstraint INTEGER (0..255) OPTIONAL }
bool basic_constraints_ca(const Certificate& certificate) {
    std::optional<bool> found;
    for (const auto& [oid, value] : certificate.extensions) {
        if (!equal_bytes(oid.value, {0x55, 0x1d, 0x13})) continue;
        if (found) bail("duplicate BasicConstraints extension");
        DerReader outer(value);
        Tlv sequence = outer.expect(kSequence);
        outer.finish();
        DerReader fields(sequence.value);
        bool ca = false;
        if (auto flag = fields.optional(kBoolean)) ca = decode_boolean(flag->value);
        if (auto length = fields.optional(kInteger)) {
            BytesView number = unsigned_integer(length->value);
            if (number.size() > 1) bail("BasicConstraints path length exceeds u8");
        }
        fields.finish();
        found = ca;
    }
    return found.value_or(false);
}

bool rsa_verify(BytesView modulus, BytesView exponent, std::string_view hash, BytesView message,
                BytesView signature) {
    // ring RSA_PKCS1_1024_8192_*: 1024..8192-bit modulus without leading zeros,
    // signature exactly the modulus length, odd public exponent >= 3.
    if (modulus.empty() || modulus[0] == 0) return false;
    size_t bits = modulus.size() * 8 - size_t(__builtin_clz(uint32_t(modulus[0])) - 24);
    if (bits < 1024 || bits > 8192 || signature.size() != modulus.size()) return false;
    if (exponent.empty() || exponent[0] == 0 || exponent.size() > 5 || (exponent.back() & 1) == 0) return false;
    if (exponent.size() == 1 && exponent[0] < 3) return false;
    return crypto::rsa_pkcs1_verify(modulus, exponent, hash, message, signature);
}

size_t word(BytesView data, size_t cursor) {
    if (cursor > data.size() || data.size() - cursor < 4) bail("truncated keyfile length");
    return be32(data.data() + cursor);
}

inline size_t saturating_sub(size_t a, size_t b) { return a > b ? a - b : 0; }

}  // namespace

Trust Trust::pinned() { return Trust(from_hex(kAuthorityModulus), Bytes{1, 0, 1}); }

void Trust::verify(uint8_t variant, BytesView prefix, BytesView certificate_der, BytesView signature) const {
    op::check();
    if (certificate_der.size() > (size_t(1) << 20) || signature.size() != 128)
        bail("invalid FairPlay certificate or signature extent");
    Certificate certificate =
        with_context("parse FairPlay certificate", [&] { return parse_certificate(certificate_der); });
    static constexpr std::initializer_list<uint8_t> kSha1WithRsa = {0x2a, 0x86, 0x48, 0x86, 0xf7,
                                                                     0x0d, 0x01, 0x01, 0x05};
    if (!equal_bytes(certificate.signature_algorithm.oid, kSha1WithRsa) ||
        !equal(certificate.signature_algorithm.encoded, certificate.tbs_signature.encoded))
        bail("unsupported FairPlay authority signature algorithm");
    const Names& issuer = certificate.issuer;
    if (issuer.common.empty() || issuer.common.back() != "Apple FairPlay Certification Authority" ||
        issuer.organization != std::vector<std::string>{"Apple Inc."} ||
        issuer.unit != std::vector<std::string>{"Apple Certification Authority"})
        bail("unexpected FairPlay certificate authority");
    const Names& subject = certificate.subject;
    bool subject_ok = subject.organization == std::vector<std::string>{"Apple Inc."} &&
                      subject.unit == std::vector<std::string>{"Apple FairPlay"} && !subject.common.empty() &&
                      (subject.common.back().starts_with("SINF.") || subject.common.back().starts_with("AP."));
    if (!subject_ok) bail("unexpected FairPlay certificate subject");
    if (basic_constraints_ca(certificate)) bail("unexpected FairPlay certificate subject");
    auto authority_signature = bit_string_bytes(certificate.signature);
    if (!authority_signature) bail("invalid authority signature bit string");
    if (authority_signature->size() != 128) bail("invalid authority signature length");
    if (!rsa_verify(modulus_, exponent_, "sha1", certificate.tbs_der, *authority_signature))
        bail("FairPlay certificate authority signature failed");
    static constexpr std::initializer_list<uint8_t> kRsaEncryption = {0x2a, 0x86, 0x48, 0x86, 0xf7,
                                                                      0x0d, 0x01, 0x01, 0x01};
    const auto& parameters = certificate.key_algorithm.parameters;
    if (!equal_bytes(certificate.key_algorithm.oid, kRsaEncryption) || !parameters || parameters->tag != kNull ||
        !parameters->value.empty())
        bail("unsupported FairPlay public key algorithm");
    auto key_bytes = bit_string_bytes(certificate.subject_public_key);
    if (!key_bytes) bail("invalid RSA public key bit string");
    BytesView modulus, exponent;
    {
        DerReader reader(*key_bytes);
        Tlv sequence = reader.expect(kSequence);
        DerReader values(sequence.value);
        modulus = unsigned_integer(values.expect(kInteger).value);
        exponent = unsigned_integer(values.expect(kInteger).value);
        values.finish();
        reader.finish();
    }
    if (modulus.size() != 128 || (modulus[0] & 0x80) == 0 || !equal_bytes(exponent, {1, 0, 1}))
        bail("unsupported FairPlay RSA key geometry");
    std::string_view hash;
    if (variant == 1 || variant == 3) {
        hash = "sha1";
    } else if (variant == 4 || variant == 5) {
        hash = "sha256";
    } else {
        bail("unsupported FairPlay keyfile envelope variant");
    }
    if (!rsa_verify(modulus, exponent, hash, prefix, signature))
        bail("FairPlay signed keyfile prefix authentication failed");
}

uint8_t Trust::keyfile(BytesView data, bool supp) const {
    Envelope envelope = parse_envelope(data);
    if (supp != (envelope.variant == 1 || envelope.variant == 4))
        bail("FairPlay keyfile variant disagrees with its file class");
    verify(envelope.variant, envelope.prefix, envelope.certificate, envelope.signature);
    return envelope.variant;
}

Envelope parse_envelope(BytesView data) {
    if (data.size() < 12 || data.size() > size_t(128) * 1024 * 1024) bail("FairPlay keyfile has an invalid size");
    uint8_t variant = data[0];
    size_t end = 0, certificate_start = 0, certificate_end = 0, signature_start = 0;
    if (variant == 1 || variant == 4) {
        size_t count_offset = variant == 1 ? 24 : 4;
        size_t pages = word(data, count_offset);
        size_t records = count_offset + 4;
        if (pages == 0 || pages > saturating_sub(data.size(), records + 132) / 32)
            bail("SUPP page records have invalid bounds");
        end = records + pages * 32;
        size_t certificate_bytes = word(data, end);
        size_t start = end + 4;
        if (certificate_bytes == 0 || certificate_bytes != saturating_sub(data.size(), start + 128))
            bail("SUPP certificate and signature have invalid bounds");
        certificate_start = start;
        certificate_end = start + certificate_bytes;
        signature_start = certificate_end;
    } else if (variant == 3 || variant == 5) {
        // Validates every architecture's count, extent and uniqueness first.
        Supf::parse(data);
        end = 8 + word(data, 4);
        size_t certificate_bytes = word(data, end);
        size_t start = end + 4;
        if (certificate_bytes == 0 || certificate_bytes > saturating_sub(data.size(), start + 4))
            bail("SUPF certificate has invalid bounds");
        certificate_end = start + certificate_bytes;
        size_t signature_bytes = word(data, certificate_end);
        signature_start = certificate_end + 4;
        if (signature_bytes != 128 || data.size() - signature_start != signature_bytes)
            bail("SUPF signature has invalid bounds");
        certificate_start = start;
    } else {
        bail("unsupported FairPlay keyfile envelope variant");
    }
    Envelope envelope;
    envelope.variant = variant;
    envelope.prefix = data.subspan(0, end);
    envelope.certificate = data.subspan(certificate_start, certificate_end - certificate_start);
    envelope.signature = data.subspan(signature_start);
    return envelope;
}

}  // namespace ipa::fairplay
