// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// serde_json::Value equivalent: insertion-ordered objects (preserve_order), compact
// and pretty serialization byte-compatible with serde_json 1.0.154 (zmij float
// formatting), and a strict RFC 8259 parser with serde_json's number rules.
#include "core/json.h"

#include <algorithm>
#include <array>
#include <charconv>
#include <cmath>
#include <cstring>
#include "core/fmt.h"
#include <limits>

#include "core/error.h"

namespace ipa {

namespace {

const Json& null_json() {
    static const Json value;
    return value;
}

const char* type_name(Json::Type type) {
    switch (type) {
        case Json::Type::Null: return "null";
        case Json::Type::Bool: return "boolean";
        case Json::Type::Int:
        case Json::Type::UInt:
        case Json::Type::Double: return "number";
        case Json::Type::String: return "string";
        case Json::Type::Array: return "array";
        case Json::Type::Object: return "object";
    }
    return "value";
}

// ---------------------------------------------------------------------------
// Serialization

void append_quoted(std::string& out, std::string_view text) {
    static constexpr char kHex[] = "0123456789abcdef";
    out.push_back('"');
    size_t start = 0;
    for (size_t i = 0; i < text.size(); ++i) {
        unsigned char c = static_cast<unsigned char>(text[i]);
        char escape = 0;
        if (c == '"') escape = '"';
        else if (c == '\\') escape = '\\';
        else if (c < 0x20) {
            switch (c) {
                case '\b': escape = 'b'; break;
                case '\t': escape = 't'; break;
                case '\n': escape = 'n'; break;
                case '\f': escape = 'f'; break;
                case '\r': escape = 'r'; break;
                default: escape = 'u'; break;
            }
        }
        if (!escape) continue;
        out.append(text.data() + start, i - start);
        out.push_back('\\');
        out.push_back(escape);
        if (escape == 'u') {
            out.append("00");
            out.push_back(kHex[c >> 4]);
            out.push_back(kHex[c & 0xF]);
        }
        start = i + 1;
    }
    out.append(text.data() + start, text.size() - start);
    out.push_back('"');
}

// zmij::Buffer::format_finite layout for f64 (serde_json 1.0.154): shortest
// round-trip digits; fixed notation for decimal exponents -5..=15 (always with a
// fractional part, "1.0"), otherwise "d.ddde+XX" / "de-X" (no '.' for one digit).
void append_double(std::string& out, double value) {
    if (!std::isfinite(value)) {
        out.append("null");
        return;
    }
    if (std::signbit(value)) out.push_back('-');
    double magnitude = std::fabs(value);
    if (magnitude == 0) {
        out.append("0.0");
        return;
    }
    DecimalParts parts = decompose_double(magnitude);
    std::string_view digits(parts.digits, parts.count);
    int exponent = parts.exponent;
    int n = int(digits.size());
    if (exponent >= -5 && exponent <= 15) {
        if (n - 1 <= exponent) {
            out.append(digits);
            out.append(size_t(exponent - (n - 1)), '0');
            out.append(".0");
        } else if (exponent >= 0) {
            out.append(digits.substr(0, size_t(exponent + 1)));
            out.push_back('.');
            out.append(digits.substr(size_t(exponent + 1)));
        } else {
            out.append("0.");
            out.append(size_t(-exponent - 1), '0');
            out.append(digits);
        }
        return;
    }
    out.push_back(digits[0]);
    if (n > 1) {
        out.push_back('.');
        out.append(digits.substr(1));
    }
    out.push_back('e');
    out.push_back(exponent < 0 ? '-' : '+');
    out.append(std::to_string(exponent < 0 ? -exponent : exponent));
}

struct Dumper {
    std::string& out;
    int indent;  // < 0: compact
    int depth = 0;

    void newline() {
        out.push_back('\n');
        out.append(size_t(depth) * size_t(indent), ' ');
    }

    void dump(const Json& value) {
        switch (value.type()) {
            case Json::Type::Null: out.append("null"); return;
            case Json::Type::Bool: out.append(*value.as_bool() ? "true" : "false"); return;
            case Json::Type::Int: out.append(std::to_string(*value.as_i64())); return;
            case Json::Type::UInt: out.append(std::to_string(*value.as_u64())); return;
            case Json::Type::Double: append_double(out, *value.as_f64()); return;
            case Json::Type::String: append_quoted(out, *value.as_string()); return;
            case Json::Type::Array: {
                const auto& items = *value.as_array();
                out.push_back('[');
                if (items.empty()) {
                    out.push_back(']');
                    return;
                }
                ++depth;
                bool first = true;
                for (const auto& item : items) {
                    if (!first) out.push_back(',');
                    first = false;
                    if (indent >= 0) newline();
                    dump(item);
                }
                --depth;
                if (indent >= 0) newline();
                out.push_back(']');
                return;
            }
            case Json::Type::Object: {
                const auto& members = *value.as_object();
                out.push_back('{');
                if (members.empty()) {
                    out.push_back('}');
                    return;
                }
                ++depth;
                bool first = true;
                for (const auto& [key, item] : members) {
                    if (!first) out.push_back(',');
                    first = false;
                    if (indent >= 0) newline();
                    append_quoted(out, key);
                    out.append(indent >= 0 ? ": " : ":");
                    dump(item);
                }
                --depth;
                if (indent >= 0) newline();
                out.push_back('}');
                return;
            }
        }
    }
};

// ---------------------------------------------------------------------------
// Parsing (serde_json::from_slice semantics)

// serde_json's POW10 table (exactly rounded 1e0..1e308).
constexpr std::array<double, 309> kPow10 = {
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11,
    1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18, 1e19, 1e20, 1e21, 1e22, 1e23,
    1e24, 1e25, 1e26, 1e27, 1e28, 1e29, 1e30, 1e31, 1e32, 1e33, 1e34, 1e35,
    1e36, 1e37, 1e38, 1e39, 1e40, 1e41, 1e42, 1e43, 1e44, 1e45, 1e46, 1e47,
    1e48, 1e49, 1e50, 1e51, 1e52, 1e53, 1e54, 1e55, 1e56, 1e57, 1e58, 1e59,
    1e60, 1e61, 1e62, 1e63, 1e64, 1e65, 1e66, 1e67, 1e68, 1e69, 1e70, 1e71,
    1e72, 1e73, 1e74, 1e75, 1e76, 1e77, 1e78, 1e79, 1e80, 1e81, 1e82, 1e83,
    1e84, 1e85, 1e86, 1e87, 1e88, 1e89, 1e90, 1e91, 1e92, 1e93, 1e94, 1e95,
    1e96, 1e97, 1e98, 1e99, 1e100, 1e101, 1e102, 1e103, 1e104, 1e105, 1e106, 1e107,
    1e108, 1e109, 1e110, 1e111, 1e112, 1e113, 1e114, 1e115, 1e116, 1e117, 1e118, 1e119,
    1e120, 1e121, 1e122, 1e123, 1e124, 1e125, 1e126, 1e127, 1e128, 1e129, 1e130, 1e131,
    1e132, 1e133, 1e134, 1e135, 1e136, 1e137, 1e138, 1e139, 1e140, 1e141, 1e142, 1e143,
    1e144, 1e145, 1e146, 1e147, 1e148, 1e149, 1e150, 1e151, 1e152, 1e153, 1e154, 1e155,
    1e156, 1e157, 1e158, 1e159, 1e160, 1e161, 1e162, 1e163, 1e164, 1e165, 1e166, 1e167,
    1e168, 1e169, 1e170, 1e171, 1e172, 1e173, 1e174, 1e175, 1e176, 1e177, 1e178, 1e179,
    1e180, 1e181, 1e182, 1e183, 1e184, 1e185, 1e186, 1e187, 1e188, 1e189, 1e190, 1e191,
    1e192, 1e193, 1e194, 1e195, 1e196, 1e197, 1e198, 1e199, 1e200, 1e201, 1e202, 1e203,
    1e204, 1e205, 1e206, 1e207, 1e208, 1e209, 1e210, 1e211, 1e212, 1e213, 1e214, 1e215,
    1e216, 1e217, 1e218, 1e219, 1e220, 1e221, 1e222, 1e223, 1e224, 1e225, 1e226, 1e227,
    1e228, 1e229, 1e230, 1e231, 1e232, 1e233, 1e234, 1e235, 1e236, 1e237, 1e238, 1e239,
    1e240, 1e241, 1e242, 1e243, 1e244, 1e245, 1e246, 1e247, 1e248, 1e249, 1e250, 1e251,
    1e252, 1e253, 1e254, 1e255, 1e256, 1e257, 1e258, 1e259, 1e260, 1e261, 1e262, 1e263,
    1e264, 1e265, 1e266, 1e267, 1e268, 1e269, 1e270, 1e271, 1e272, 1e273, 1e274, 1e275,
    1e276, 1e277, 1e278, 1e279, 1e280, 1e281, 1e282, 1e283, 1e284, 1e285, 1e286, 1e287,
    1e288, 1e289, 1e290, 1e291, 1e292, 1e293, 1e294, 1e295, 1e296, 1e297, 1e298, 1e299,
    1e300, 1e301, 1e302, 1e303, 1e304, 1e305, 1e306, 1e307, 1e308,
};

// serde_json's Deserializer<SliceRead> (1.0.154, without float_roundtrip), ported
// so values, number rounding and error texts/positions match.
class Parser {
public:
    explicit Parser(std::string_view text) : text_(text) {}

    Json parse_document() {
        Json value = parse_value();
        if (skip_whitespace()) fail_peek("trailing characters");
        return value;
    }

private:
    // Position semantics of SliceRead: error() reports the index of the next
    // unread byte, peek_error() the byte after it.
    [[noreturn]] void fail_index(std::string_view message, size_t index) {
        index = std::min(index, text_.size());
        size_t start_of_line = 0;
        size_t line = 1;
        for (size_t i = 0; i < index; ++i) {
            if (text_[i] == '\n') {
                ++line;
                start_of_line = i + 1;
            }
        }
        bail(ipa::fmt("invalid JSON: {} at line {} column {}", message, line, index - start_of_line));
    }
    [[noreturn]] void fail(std::string_view message) { fail_index(message, pos_); }
    [[noreturn]] void fail_peek(std::string_view message) { fail_index(message, pos_ + 1); }

    // Returns false at end of input.
    bool skip_whitespace() {
        while (pos_ < text_.size()) {
            char c = text_[pos_];
            if (c == ' ' || c == '\t' || c == '\n' || c == '\r') ++pos_;
            else return true;
        }
        return false;
    }

    bool at_end() const { return pos_ >= text_.size(); }
    char peek() const { return text_[pos_]; }
    // peek_or_null
    char peek0() const { return pos_ < text_.size() ? text_[pos_] : '\0'; }
    static bool is_digit(char c) { return c >= '0' && c <= '9'; }

    void parse_ident(std::string_view rest) {
        for (char expected : rest) {
            if (at_end()) fail("EOF while parsing a value");
            if (text_[pos_++] != expected) fail("expected ident");
        }
    }

    Json parse_value() {
        if (!skip_whitespace()) fail_peek("EOF while parsing a value");
        switch (peek()) {
            case 'n': ++pos_; parse_ident("ull"); return Json();
            case 't': ++pos_; parse_ident("rue"); return Json(true);
            case 'f': ++pos_; parse_ident("alse"); return Json(false);
            case '-': ++pos_; return parse_number(false);
            case '"': ++pos_; return Json(parse_string());
            case '[': return parse_array();
            case '{': return parse_object();
            default:
                if (is_digit(peek())) return parse_number(true);
                fail_peek("expected value");
        }
    }

    void enter() {
        if (--remaining_depth_ == 0) fail_peek("recursion limit exceeded");
    }

    Json parse_array() {
        enter();
        ++pos_;
        Json::Array items;
        bool first = true;
        while (true) {
            if (!skip_whitespace()) fail_peek("EOF while parsing a list");
            char c = peek();
            if (c == ']') break;
            if (first) {
                first = false;
            } else if (c == ',') {
                ++pos_;
                if (!skip_whitespace()) fail_peek("EOF while parsing a value");
                if (peek() == ']') fail_peek("trailing comma");
            } else {
                fail_peek("expected `,` or `]`");
            }
            items.push_back(parse_value());
        }
        ++pos_;  // end_seq: ']'
        ++remaining_depth_;
        return Json(std::move(items));
    }

    Json parse_object() {
        enter();
        ++pos_;
        Json object = Json(Json::Object{});
        bool first = true;
        while (true) {
            if (!skip_whitespace()) fail_peek("EOF while parsing an object");
            char c = peek();
            if (c == '}') break;
            if (first) {
                first = false;
                if (c != '"') fail_peek("key must be a string");
            } else if (c == ',') {
                ++pos_;
                if (!skip_whitespace()) fail_peek("EOF while parsing a value");
                if (peek() == '}') fail_peek("trailing comma");
                if (peek() != '"') fail_peek("key must be a string");
            } else {
                fail_peek("expected `,` or `}`");
            }
            ++pos_;  // opening quote
            std::string key = parse_string();
            if (!skip_whitespace()) fail_peek("EOF while parsing an object");
            if (peek() != ':') fail_peek("expected `:`");
            ++pos_;
            Json value = parse_value();
            object.set(std::move(key), std::move(value));
        }
        ++pos_;  // end_map: '}'
        ++remaining_depth_;
        return object;
    }

    static int hex_value(char c) {
        if (c >= '0' && c <= '9') return c - '0';
        if (c >= 'a' && c <= 'f') return c - 'a' + 10;
        if (c >= 'A' && c <= 'F') return c - 'A' + 10;
        return -1;
    }

    uint32_t decode_hex_escape() {
        if (text_.size() - pos_ < 4) {
            pos_ = text_.size();
            fail("EOF while parsing a string");
        }
        int value = 0;
        bool valid = true;
        for (int i = 0; i < 4; ++i) {
            int digit = hex_value(text_[pos_ + size_t(i)]);
            if (digit < 0) valid = false;
            value = value << 4 | (digit & 0xF);
        }
        pos_ += 4;
        if (!valid) fail("invalid escape");
        return uint32_t(value);
    }

    static void append_utf8(std::string& out, uint32_t cp) {
        if (cp < 0x80) {
            out.push_back(char(cp));
        } else if (cp < 0x800) {
            out.push_back(char(0xC0 | cp >> 6));
            out.push_back(char(0x80 | (cp & 0x3F)));
        } else if (cp < 0x10000) {
            out.push_back(char(0xE0 | cp >> 12));
            out.push_back(char(0x80 | (cp >> 6 & 0x3F)));
            out.push_back(char(0x80 | (cp & 0x3F)));
        } else {
            out.push_back(char(0xF0 | cp >> 18));
            out.push_back(char(0x80 | (cp >> 12 & 0x3F)));
            out.push_back(char(0x80 | (cp >> 6 & 0x3F)));
            out.push_back(char(0x80 | (cp & 0x3F)));
        }
    }

    // Length of the valid UTF-8 prefix of `bytes` (Rust Utf8Error::valid_up_to).
    static size_t utf8_valid_up_to(std::string_view bytes) {
        size_t i = 0;
        while (i < bytes.size()) {
            unsigned char c = static_cast<unsigned char>(bytes[i]);
            if (c < 0x80) {
                ++i;
                continue;
            }
            size_t length;
            unsigned char lo = 0x80, hi = 0xBF;
            if (c >= 0xC2 && c <= 0xDF) length = 2;
            else if (c >= 0xE0 && c <= 0xEF) {
                length = 3;
                if (c == 0xE0) lo = 0xA0;
                if (c == 0xED) hi = 0x9F;
            } else if (c >= 0xF0 && c <= 0xF4) {
                length = 4;
                if (c == 0xF0) lo = 0x90;
                if (c == 0xF4) hi = 0x8F;
            } else {
                return i;
            }
            if (i + length > bytes.size()) return i;
            for (size_t k = 1; k < length; ++k) {
                unsigned char next = static_cast<unsigned char>(bytes[i + k]);
                unsigned char min = k == 1 ? lo : 0x80, max = k == 1 ? hi : 0xBF;
                if (next < min || next > max) return i;
            }
            i += length;
        }
        return i;
    }

    void parse_unicode_escape(std::string& out) {
        uint32_t n = decode_hex_escape();
        if (n >= 0xDC00 && n <= 0xDFFF) fail("lone leading surrogate in hex escape");
        if (n < 0xD800 || n > 0xDBFF) {
            append_utf8(out, n);
            return;
        }
        if (at_end()) fail("EOF while parsing a string");
        if (text_[pos_] != '\\') {
            ++pos_;
            fail("unexpected end of hex escape");
        }
        ++pos_;
        if (at_end()) fail("EOF while parsing a string");
        if (text_[pos_] != 'u') {
            ++pos_;
            fail("unexpected end of hex escape");
        }
        ++pos_;
        uint32_t n2 = decode_hex_escape();
        if (n2 < 0xDC00 || n2 > 0xDFFF) fail("lone leading surrogate in hex escape");
        append_utf8(out, (((n - 0xD800) << 10) | (n2 - 0xDC00)) + 0x10000);
    }

    std::string parse_string() {
        std::string out;
        size_t start = pos_;
        while (true) {
            while (pos_ < text_.size()) {
                unsigned char c = static_cast<unsigned char>(text_[pos_]);
                if (c == '"' || c == '\\' || c < 0x20) break;
                ++pos_;
            }
            if (at_end()) fail("EOF while parsing a string");
            char c = text_[pos_];
            if (c == '"') {
                out.append(text_.data() + start, pos_ - start);
                ++pos_;
                break;
            }
            if (c == '\\') {
                out.append(text_.data() + start, pos_ - start);
                ++pos_;
                if (at_end()) fail("EOF while parsing a string");
                char escape = text_[pos_++];
                switch (escape) {
                    case '"': out.push_back('"'); break;
                    case '\\': out.push_back('\\'); break;
                    case '/': out.push_back('/'); break;
                    case 'b': out.push_back('\b'); break;
                    case 'f': out.push_back('\f'); break;
                    case 'n': out.push_back('\n'); break;
                    case 'r': out.push_back('\r'); break;
                    case 't': out.push_back('\t'); break;
                    case 'u': parse_unicode_escape(out); break;
                    default: fail("invalid escape");
                }
                start = pos_;
                continue;
            }
            ++pos_;
            fail("control character (\\u0000-\\u001F) found while parsing a string");
        }
        size_t valid = utf8_valid_up_to(out);
        if (valid != out.size()) {
            size_t back = out.size() - valid;
            // Column of the closing quote position minus the invalid tail.
            size_t start_of_line = 0, line = 1;
            for (size_t i = 0; i < pos_; ++i) {
                if (text_[i] == '\n') {
                    ++line;
                    start_of_line = i + 1;
                }
            }
            size_t column = pos_ - start_of_line;
            column = column > back ? column - back : 0;
            bail(ipa::fmt("invalid JSON: invalid unicode code point at line {} column {}", line, column));
        }
        return out;
    }

    // --- numbers --------------------------------------------------------------

    Json parse_number(bool positive) {
        if (at_end()) fail("EOF while parsing a value");
        char next = text_[pos_++];
        if (next == '0') {
            if (is_digit(peek0())) fail_peek("invalid number");
            return finish_number(positive, 0);
        }
        if (next < '1' || next > '9') fail("invalid number");
        uint64_t significand = uint64_t(next - '0');
        while (true) {
            char c = peek0();
            if (!is_digit(c)) return finish_number(positive, significand);
            uint64_t digit = uint64_t(c - '0');
            if (significand >= UINT64_MAX / 10 &&
                (significand > UINT64_MAX / 10 || digit > UINT64_MAX % 10)) {
                return Json(parse_long_integer(positive, significand));
            }
            ++pos_;
            significand = significand * 10 + digit;
        }
    }

    Json finish_number(bool positive, uint64_t significand) {
        char c = peek0();
        if (c == '.') return Json(parse_decimal(positive, significand, 0));
        if (c == 'e' || c == 'E') return Json(parse_exponent(positive, significand, 0));
        if (positive) {
            if (significand <= uint64_t(INT64_MAX)) return Json(int64_t(significand));
            return Json(significand);
        }
        int64_t neg = int64_t(0 - significand);  // wrapping_neg
        if (neg >= 0) return Json(-double(significand));
        return Json(neg);
    }

    double parse_decimal(bool positive, uint64_t significand, int32_t exponent_before) {
        ++pos_;  // '.'
        int32_t exponent_after = 0;
        while (is_digit(peek0())) {
            uint64_t digit = uint64_t(peek0() - '0');
            if (significand >= UINT64_MAX / 10 &&
                (significand > UINT64_MAX / 10 || digit > UINT64_MAX % 10)) {
                return parse_decimal_overflow(positive, significand, exponent_before + exponent_after);
            }
            ++pos_;
            significand = significand * 10 + digit;
            exponent_after -= 1;
        }
        if (exponent_after == 0) {
            if (at_end()) fail_peek("EOF while parsing a value");
            fail_peek("invalid number");
        }
        int32_t exponent = exponent_before + exponent_after;
        char c = peek0();
        if (c == 'e' || c == 'E') return parse_exponent(positive, significand, exponent);
        return f64_from_parts(positive, significand, exponent);
    }

    double parse_exponent(bool positive, uint64_t significand, int32_t starting_exp) {
        ++pos_;  // 'e'
        bool positive_exp = true;
        if (peek0() == '+') {
            ++pos_;
        } else if (peek0() == '-') {
            ++pos_;
            positive_exp = false;
        }
        if (at_end()) fail("EOF while parsing a value");
        char next = text_[pos_++];
        if (!is_digit(next)) fail("invalid number");
        int32_t exp = next - '0';
        while (is_digit(peek0())) {
            ++pos_;
            int32_t digit = text_[pos_ - 1] - '0';
            if (exp >= INT32_MAX / 10 && (exp > INT32_MAX / 10 || digit > INT32_MAX % 10)) {
                return parse_exponent_overflow(positive, significand == 0, positive_exp);
            }
            exp = exp * 10 + digit;
        }
        int64_t final_exp = positive_exp ? int64_t(starting_exp) + exp : int64_t(starting_exp) - exp;
        final_exp = std::clamp<int64_t>(final_exp, INT32_MIN, INT32_MAX);  // saturating
        return f64_from_parts(positive, significand, int32_t(final_exp));
    }

    double parse_exponent_overflow(bool positive, bool zero_significand, bool positive_exp) {
        if (!zero_significand && positive_exp) fail("number out of range");
        while (is_digit(peek0())) ++pos_;
        return positive ? 0.0 : -0.0;
    }

    double parse_decimal_overflow(bool positive, uint64_t significand, int32_t exponent) {
        while (is_digit(peek0())) ++pos_;
        char c = peek0();
        if (c == 'e' || c == 'E') return parse_exponent(positive, significand, exponent);
        return f64_from_parts(positive, significand, exponent);
    }

    double parse_long_integer(bool positive, uint64_t significand) {
        int32_t exponent = 0;
        while (true) {
            char c = peek0();
            if (is_digit(c)) {
                ++pos_;
                exponent += 1;
            } else if (c == '.') {
                return parse_decimal(positive, significand, exponent);
            } else if (c == 'e' || c == 'E') {
                return parse_exponent(positive, significand, exponent);
            } else {
                return f64_from_parts(positive, significand, exponent);
            }
        }
    }

    double f64_from_parts(bool positive, uint64_t significand, int32_t exponent) {
        double f = double(significand);
        while (true) {
            uint32_t magnitude = exponent < 0 ? uint32_t(0) - uint32_t(exponent) : uint32_t(exponent);
            if (magnitude < kPow10.size()) {
                if (exponent >= 0) {
                    f *= kPow10[magnitude];
                    if (std::isinf(f)) fail("number out of range");
                } else {
                    f /= kPow10[magnitude];
                }
                break;
            }
            if (f == 0.0) break;
            if (exponent >= 0) fail("number out of range");
            f /= 1e308;
            exponent += 308;
        }
        return positive ? f : -f;
    }

    std::string_view text_;
    size_t pos_ = 0;
    int remaining_depth_ = 128;
};

bool numbers_equal(const Json& a, const Json& b) {
    auto ta = a.type(), tb = b.type();
    if (ta == Json::Type::Double || tb == Json::Type::Double) {
        if (ta != tb) return false;
        return *a.as_f64() == *b.as_f64();
    }
    // Integers compare by value (serde_json normalises non-negative ints).
    auto ia = a.as_i64(), ib = b.as_i64();
    if (ia && ib) return *ia == *ib;
    auto ua = a.as_u64(), ub = b.as_u64();
    if (ua && ub) return *ua == *ub;
    return false;
}

}  // namespace

// ---------------------------------------------------------------------------

Json Json::object(std::initializer_list<std::pair<std::string, Json>> items) {
    Json result{Object{}};
    for (const auto& [key, value] : items) result.set(key, value);
    return result;
}

Json::Type Json::type() const {
    switch (value_.index()) {
        case 0: return Type::Null;
        case 1: return Type::Bool;
        case 2: return Type::Int;
        case 3: return Type::UInt;
        case 4: return Type::Double;
        case 5: return Type::String;
        case 6: return Type::Array;
        default: return Type::Object;
    }
}

bool Json::is_number() const {
    auto t = type();
    return t == Type::Int || t == Type::UInt || t == Type::Double;
}

std::optional<bool> Json::as_bool() const {
    if (auto* value = std::get_if<bool>(&value_)) return *value;
    return std::nullopt;
}

std::optional<int64_t> Json::as_i64() const {
    if (auto* value = std::get_if<int64_t>(&value_)) return *value;
    if (auto* value = std::get_if<uint64_t>(&value_)) {
        if (*value <= uint64_t(INT64_MAX)) return int64_t(*value);
    }
    return std::nullopt;
}

std::optional<uint64_t> Json::as_u64() const {
    if (auto* value = std::get_if<uint64_t>(&value_)) return *value;
    if (auto* value = std::get_if<int64_t>(&value_)) {
        if (*value >= 0) return uint64_t(*value);
    }
    return std::nullopt;
}

std::optional<double> Json::as_f64() const {
    if (auto* value = std::get_if<double>(&value_)) return *value;
    if (auto* value = std::get_if<int64_t>(&value_)) return double(*value);
    if (auto* value = std::get_if<uint64_t>(&value_)) return double(*value);
    return std::nullopt;
}

const std::string* Json::as_string() const { return std::get_if<std::string>(&value_); }
const Json::Array* Json::as_array() const { return std::get_if<Array>(&value_); }
Json::Array* Json::as_array() { return std::get_if<Array>(&value_); }
const Json::Object* Json::as_object() const { return std::get_if<Object>(&value_); }
Json::Object* Json::as_object() { return std::get_if<Object>(&value_); }

std::string Json::str(std::string_view fallback) const {
    if (auto* value = as_string()) return *value;
    return std::string(fallback);
}

int64_t Json::i64(int64_t fallback) const { return as_i64().value_or(fallback); }
bool Json::boolean(bool fallback) const { return as_bool().value_or(fallback); }

const Json* Json::get(std::string_view key) const {
    const Object* object = as_object();
    if (!object) return nullptr;
    for (const auto& [name, value] : *object) {
        if (name == key) return &value;
    }
    return nullptr;
}

Json* Json::get(std::string_view key) {
    return const_cast<Json*>(static_cast<const Json&>(*this).get(key));
}

const Json& Json::operator[](std::string_view key) const {
    const Json* value = get(key);
    return value ? *value : null_json();
}

Json& Json::operator[](std::string_view key) {
    if (is_null()) value_ = Object{};
    Object* object = as_object();
    if (!object) bail(ipa::fmt("cannot access key {} in JSON {}", json_quote(key), type_name(type())));
    for (auto& [name, value] : *object) {
        if (name == key) return value;
    }
    object->emplace_back(std::string(key), Json());
    return object->back().second;
}

void Json::set(std::string key, Json value) {
    if (is_null()) value_ = Object{};
    Object* object = as_object();
    if (!object) bail(ipa::fmt("cannot set key {} in JSON {}", json_quote(key), type_name(type())));
    for (auto& [name, existing] : *object) {
        if (name == key) {
            existing = std::move(value);
            return;
        }
    }
    object->emplace_back(std::move(key), std::move(value));
}

bool Json::remove(std::string_view key) {
    Object* object = as_object();
    if (!object) return false;
    for (auto it = object->begin(); it != object->end(); ++it) {
        if (it->first == key) {
            object->erase(it);
            return true;
        }
    }
    return false;
}

const Json& Json::operator[](size_t index) const {
    const Array* array = as_array();
    if (!array || index >= array->size()) return null_json();
    return (*array)[index];
}

void Json::push(Json value) {
    if (is_null()) value_ = Array{};
    Array* array = as_array();
    if (!array) bail(ipa::fmt("cannot push onto JSON {}", type_name(type())));
    array->push_back(std::move(value));
}

size_t Json::size() const {
    if (const Array* array = as_array()) return array->size();
    if (const Object* object = as_object()) return object->size();
    return 0;
}

void Json::sort_all_objects() {
    if (Array* array = as_array()) {
        for (auto& item : *array) item.sort_all_objects();
    } else if (Object* object = as_object()) {
        std::stable_sort(object->begin(), object->end(),
                         [](const auto& a, const auto& b) { return a.first < b.first; });
        for (auto& member : *object) member.second.sort_all_objects();
    }
}

std::string Json::dump() const {
    std::string out;
    Dumper{out, -1}.dump(*this);
    return out;
}

std::string Json::dump_pretty(int indent) const {
    std::string out;
    Dumper{out, indent < 0 ? 0 : indent}.dump(*this);
    return out;
}

Json Json::parse(std::string_view text) { return Parser(text).parse_document(); }

bool Json::operator==(const Json& other) const {
    if (is_number() && other.is_number()) return numbers_equal(*this, other);
    if (type() != other.type()) return false;
    switch (type()) {
        case Type::Null: return true;
        case Type::Bool: return *as_bool() == *other.as_bool();
        case Type::String: return *as_string() == *other.as_string();
        case Type::Array: return *as_array() == *other.as_array();
        case Type::Object: {
            // serde_json (IndexMap) equality ignores member order.
            const Object& a = *as_object();
            const Object& b = *other.as_object();
            if (a.size() != b.size()) return false;
            for (const auto& [key, value] : a) {
                const Json* match = other.get(key);
                if (!match || !(*match == value)) return false;
            }
            return true;
        }
        default: return false;
    }
}

std::string json_quote(std::string_view text) {
    std::string out;
    out.reserve(text.size() + 2);
    append_quoted(out, text);
    return out;
}

}  // namespace ipa
