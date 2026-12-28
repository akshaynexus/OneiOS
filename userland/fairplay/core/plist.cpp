// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Apple property lists: a port of the plist crate 1.10.3 as used by ipatool-rs.
//
// - parse(): plist::from_bytes::<Value> (binary "bplist00" or XML; inputs shorter
//   than 8 bytes fail like the crate's magic probe). The crate's OpenStep/ASCII
//   fallback is not ported (never reached by Store/IPA plists).
// - parse_xml(): the crate's XmlReader on top of quick-xml 0.42 semantics
//   (entities, char refs, CDATA/comments/PIs skipped inside values, strict
//   integer/real/date/base64 parsing, end-tag name checking).
// - parse_binary(): the crate's BinaryReader (trailer validation, 1/2/3/4/8-byte
//   offsets and refs, recursion detection, length checks against the trailer).
// - to_xml()/to_binary(): byte-identical to plist::to_writer_xml / to_writer_binary.
// Error messages follow the crate's Display ("InvalidDataString (offset 12)").
#include "core/plist.h"

#include <algorithm>
#include <charconv>
#include <cmath>
#include <cstring>
#include "core/fmt.h"
#include <limits>
#include <system_error>
#include <deque>
#include <unordered_map>

#include "core/error.h"

namespace ipa {

namespace {

using i128 = __int128;
using u128 = unsigned __int128;

// Nesting limit for parsed documents (the crate recurses without a limit; real
// plists are a few levels deep). Guards the recursive destructor/serializers.
constexpr size_t kMaxDepth = 512;

[[noreturn]] void fail(std::string message) { bail(std::move(message)); }

[[noreturn]] void fail_at(std::string_view kind, uint64_t offset) {
    bail(ipa::fmt("{} (offset {})", kind, offset));
}

const char* kind_name(Plist::Type type) {
    switch (type) {
        case Plist::Type::Bool: return "Boolean";
        case Plist::Type::Integer: return "Integer";
        case Plist::Type::Real: return "Real";
        case Plist::Type::String: return "String";
        case Plist::Type::Data: return "Data";
        case Plist::Type::Date: return "Date";
        case Plist::Type::Array: return "StartArray";
        case Plist::Type::Dictionary: return "StartDictionary";
        case Plist::Type::Uid: return "Uid";
    }
    return "Value";
}

// ---------------------------------------------------------------------------
// Base64 (base64 0.23 STANDARD engine: canonical padding required, no trailing bits)

constexpr char kBase64Alphabet[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

void base64_append(std::string& out, const uint8_t* data, size_t size) {
    size_t i = 0;
    for (; i + 3 <= size; i += 3) {
        uint32_t v = uint32_t(data[i]) << 16 | uint32_t(data[i + 1]) << 8 | data[i + 2];
        out.push_back(kBase64Alphabet[v >> 18]);
        out.push_back(kBase64Alphabet[(v >> 12) & 63]);
        out.push_back(kBase64Alphabet[(v >> 6) & 63]);
        out.push_back(kBase64Alphabet[v & 63]);
    }
    if (size - i == 1) {
        uint32_t v = uint32_t(data[i]) << 16;
        out.push_back(kBase64Alphabet[v >> 18]);
        out.push_back(kBase64Alphabet[(v >> 12) & 63]);
        out.append("==");
    } else if (size - i == 2) {
        uint32_t v = uint32_t(data[i]) << 16 | uint32_t(data[i + 1]) << 8;
        out.push_back(kBase64Alphabet[v >> 18]);
        out.push_back(kBase64Alphabet[(v >> 12) & 63]);
        out.push_back(kBase64Alphabet[(v >> 6) & 63]);
        out.push_back('=');
    }
}

int base64_value(char c) {
    if (c >= 'A' && c <= 'Z') return c - 'A';
    if (c >= 'a' && c <= 'z') return c - 'a' + 26;
    if (c >= '0' && c <= '9') return c - '0' + 52;
    if (c == '+') return 62;
    if (c == '/') return 63;
    return -1;
}

std::optional<Bytes> base64_decode_canonical(std::string_view text) {
    if (text.size() % 4 != 0) return std::nullopt;
    size_t padding = 0;
    if (!text.empty() && text.back() == '=') {
        padding = 1;
        if (text.size() >= 2 && text[text.size() - 2] == '=') padding = 2;
    }
    Bytes out;
    out.reserve(text.size() / 4 * 3);
    size_t data_chars = text.size() - padding;
    // A final quantum needs at least two data characters.
    if (padding > 0 && data_chars % 4 < 2) return std::nullopt;
    uint32_t acc = 0;
    int bits = 0;
    for (size_t i = 0; i < data_chars; ++i) {
        int v = base64_value(text[i]);
        if (v < 0) return std::nullopt;
        acc = (acc << 6) | uint32_t(v);
        bits += 6;
        if (bits >= 8) {
            bits -= 8;
            out.push_back(uint8_t(acc >> bits));
            acc &= (1u << bits) - 1;
        }
    }
    if (acc != 0) return std::nullopt;  // non-zero trailing bits
    return out;
}

// ---------------------------------------------------------------------------
// Dates: the crate stores a SystemTime; Plist::Date stores the f64 seconds the
// binary writer would emit. Conversions mirror Date::from_seconds_since_plist_epoch
// (Duration::try_from_secs_f64, round-to-nearest-even nanoseconds) and
// Date::as_seconds_since_plist_epoch.

constexpr int64_t kPlistEpochUnix = 978'307'200;
constexpr int64_t kNanos = 1'000'000'000;

int64_t days_from_civil(int64_t y, unsigned m, unsigned d) {
    y -= m <= 2;
    const int64_t era = (y >= 0 ? y : y - 399) / 400;
    const unsigned yoe = unsigned(y - era * 400);
    const unsigned doy = (153 * (m + (m > 2 ? -3 : 9)) + 2) / 5 + d - 1;
    const unsigned doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    return era * 146097 + int64_t(doe) - 719468;
}

struct CivilDate {
    int64_t year;
    unsigned month, day;
};

CivilDate civil_from_days(int64_t z) {
    z += 719468;
    const int64_t era = (z >= 0 ? z : z - 146096) / 146097;
    const unsigned doe = unsigned(z - era * 146097);
    const unsigned yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    const int64_t y = int64_t(yoe) + era * 400;
    const unsigned doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    const unsigned mp = (5 * doy + 2) / 153;
    const unsigned d = doy - (153 * mp + 2) / 5 + 1;
    const unsigned m = mp < 10 ? mp + 3 : mp - 9;
    return {y + (m <= 2), m, d};
}

bool is_leap(int64_t year) { return (year % 4 == 0 && year % 100 != 0) || year % 400 == 0; }

unsigned days_in_month(int64_t year, unsigned month) {
    static constexpr unsigned kDays[] = {31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31};
    return month == 2 && is_leap(year) ? 29 : kDays[month - 1];
}

// time::UtcDateTime range (years -9999..=9999), in nanoseconds since the plist epoch.
i128 min_date_nanos() {
    return (i128(days_from_civil(-9999, 1, 1)) * 86400 - kPlistEpochUnix) * kNanos;
}
i128 max_date_nanos() {
    return (i128(days_from_civil(9999, 12, 31)) * 86400 + 86399 - kPlistEpochUnix) * kNanos + (kNanos - 1);
}

// Duration::try_from_secs_f64 for a non-negative finite input; nullopt on overflow/NaN.
std::optional<std::pair<uint64_t, uint32_t>> duration_from_secs_f64(double secs) {
    if (!(secs >= 0.0)) return std::nullopt;  // negative or NaN
    uint64_t bits;
    std::memcpy(&bits, &secs, sizeof bits);
    constexpr int kMantBits = 52;
    constexpr int kOffset = 44;
    constexpr uint64_t kMantMask = (uint64_t(1) << kMantBits) - 1;
    const uint64_t mant = (bits & kMantMask) | (kMantMask + 1);
    const int exp = int((bits >> kMantBits) & 0x7ff) - 1022 - 1;
    auto round = [](u128 nanos_tmp, int nanos_offset, uint64_t& nanos) {
        const u128 rem_mask = (u128(1) << nanos_offset) - 1;
        const u128 rem_msb_mask = u128(1) << (nanos_offset - 1);
        nanos = uint64_t(nanos_tmp >> nanos_offset);
        const u128 rem = nanos_tmp & rem_mask;
        const bool is_tie = rem == rem_msb_mask;
        const bool is_even = (nanos & 1) == 0;
        const bool rem_msb = (nanos_tmp & rem_msb_mask) == 0;
        if (!(rem_msb || (is_even && is_tie))) nanos += 1;
    };
    if (exp < -31) return std::pair<uint64_t, uint32_t>{0, 0};
    if (exp < 0) {
        const u128 t = u128(mant) << (kOffset + exp);
        uint64_t nanos;
        round(u128(kNanos) * t, kMantBits + kOffset, nanos);
        if (nanos != uint64_t(kNanos)) return std::pair<uint64_t, uint32_t>{0, uint32_t(nanos)};
        return std::pair<uint64_t, uint32_t>{1, 0};
    }
    if (exp < kMantBits) {
        const uint64_t whole = mant >> (kMantBits - exp);
        const u128 t = u128((mant << exp) & kMantMask);
        uint64_t nanos;
        round(u128(kNanos) * t, kMantBits, nanos);
        if (nanos != uint64_t(kNanos)) return std::pair<uint64_t, uint32_t>{whole, uint32_t(nanos)};
        return std::pair<uint64_t, uint32_t>{whole + 1, 0};
    }
    if (exp < 64) return std::pair<uint64_t, uint32_t>{mant << (exp - kMantBits), 0};
    return std::nullopt;
}

// Date::from_seconds_since_plist_epoch: nanoseconds relative to 2001-01-01.
std::optional<i128> date_nanos_from_seconds(double seconds) {
    auto duration = duration_from_secs_f64(std::fabs(seconds));
    if (!duration) return std::nullopt;
    // SystemTime holds i64 seconds; anything beyond is out of the time crate's range anyway.
    if (duration->first > (uint64_t(1) << 62)) return std::nullopt;
    i128 nanos = i128(duration->first) * kNanos + duration->second;
    if (seconds < 0.0) nanos = -nanos;
    if (nanos < min_date_nanos() || nanos > max_date_nanos()) return std::nullopt;
    return nanos;
}

// Date::as_seconds_since_plist_epoch.
double date_seconds_from_nanos(i128 nanos) {
    if (nanos >= 0) {
        return double(uint64_t(nanos / kNanos)) + double(uint32_t(nanos % kNanos)) / double(kNanos);
    }
    i128 magnitude = -nanos;
    return -(double(uint64_t(magnitude / kNanos)) + double(uint32_t(magnitude % kNanos)) / double(kNanos));
}

// Canonical nanoseconds of a Plist::Date (normalised like the crate's SystemTime).
i128 date_nanos(const Plist::Date& date) {
    auto nanos = date_nanos_from_seconds(date.seconds_since_2001);
    if (!nanos) fail("OverflowOrNanDate");
    return *nanos;
}

// Date::to_xml_format (time's Rfc3339 for a UtcDateTime).
std::string format_date_nanos(i128 nanos) {
    i128 unix_nanos = nanos + i128(kPlistEpochUnix) * kNanos;
    i128 secs = unix_nanos / kNanos;
    i128 frac = unix_nanos % kNanos;
    if (frac < 0) {
        frac += kNanos;
        secs -= 1;
    }
    int64_t days = int64_t(secs / 86400);
    int64_t sod = int64_t(secs % 86400);
    if (sod < 0) {
        sod += 86400;
        days -= 1;
    }
    CivilDate civil = civil_from_days(days);
    if (civil.year < 0 || civil.year > 9999) fail("date year is out of the RFC 3339 range");
    std::string out = ipa::fmt("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", civil.year, civil.month, civil.day,
                                  sod / 3600, sod / 60 % 60, sod % 60);
    if (frac != 0) {
        std::string digits = ipa::fmt("{:09}", int64_t(frac));
        while (!digits.empty() && digits.back() == '0') digits.pop_back();
        out += '.';
        out += digits;
    }
    out += 'Z';
    return out;
}

std::string format_date(const Plist::Date& date) { return format_date_nanos(date_nanos(date)); }

// Date::from_xml_format: time's OffsetDateTime::parse(Rfc3339) then to UTC.
std::optional<i128> parse_rfc3339_nanos(std::string_view s) {
    size_t pos = 0;
    auto digits = [&](size_t count, unsigned& value) {
        if (s.size() - pos < count) return false;
        value = 0;
        for (size_t i = 0; i < count; ++i) {
            char c = s[pos + i];
            if (c < '0' || c > '9') return false;
            value = value * 10 + unsigned(c - '0');
        }
        pos += count;
        return true;
    };
    auto literal = [&](char c) {
        if (pos < s.size() && s[pos] == c) {
            ++pos;
            return true;
        }
        return false;
    };
    unsigned year, month, day, hour, minute, second;
    if (!digits(4, year) || !literal('-') || !digits(2, month) || month == 0 || !literal('-') ||
        !digits(2, day))
        return std::nullopt;
    if (pos >= s.size()) return std::nullopt;
    ++pos;  // any separator byte
    if (!digits(2, hour) || !literal(':') || !digits(2, minute) || !literal(':') || !digits(2, second))
        return std::nullopt;
    uint32_t nanosecond = 0;
    if (literal('.')) {
        if (pos >= s.size() || s[pos] < '0' || s[pos] > '9') return std::nullopt;
        uint32_t multiplier = 100'000'000;
        while (pos < s.size() && s[pos] >= '0' && s[pos] <= '9') {
            nanosecond += uint32_t(s[pos] - '0') * multiplier;
            multiplier /= 10;
            ++pos;
        }
    }
    int offset_seconds = 0;
    if (pos < s.size() && (s[pos] == 'Z' || s[pos] == 'z')) {
        ++pos;
    } else {
        if (pos >= s.size() || (s[pos] != '+' && s[pos] != '-')) return std::nullopt;
        bool negative = s[pos] == '-';
        ++pos;
        unsigned offset_hour, offset_minute;
        if (!digits(2, offset_hour) || offset_hour > 23 || !literal(':') || !digits(2, offset_minute) ||
            offset_minute > 59)
            return std::nullopt;
        offset_seconds = int(offset_hour * 3600 + offset_minute * 60) * (negative ? -1 : 1);
    }
    if (pos != s.size()) return std::nullopt;
    bool leap_second = false;
    if (second == 60) {
        second = 59;
        nanosecond = 999'999'999;
        leap_second = true;
    }
    if (month > 12 || day == 0 || day > days_in_month(year, month) || hour > 23 || minute > 59 ||
        second > 59)
        return std::nullopt;
    int64_t local = days_from_civil(year, month, day) * 86400 + hour * 3600 + minute * 60 + second;
    int64_t utc = local - offset_seconds;
    if (leap_second) {
        int64_t days = utc >= 0 ? utc / 86400 : (utc - 86399) / 86400;
        int64_t sod = utc - days * 86400;
        CivilDate civil = civil_from_days(days);
        if (sod != 86399 || civil.day != days_in_month(civil.year, civil.month)) return std::nullopt;
    }
    // OffsetDateTime::to_offset(UTC) panics in Rust when the UTC date leaves
    // -9999..=9999; reject instead.
    i128 nanos = (i128(utc) - kPlistEpochUnix) * kNanos + nanosecond;
    if (nanos < min_date_nanos() || nanos > max_date_nanos()) return std::nullopt;
    return nanos;
}

// ---------------------------------------------------------------------------
// Numbers

// Rust `impl Display for f64` (shortest round-trip digits, never exponent form).
std::string rust_display_f64(double value) {
    if (std::isnan(value)) return "NaN";
    if (std::isinf(value)) return value < 0 ? "-inf" : "inf";
    if (value == 0) return std::signbit(value) ? "-0" : "0";
    DecimalParts parts = decompose_double(std::fabs(value));
    std::string_view digits(parts.digits, parts.count);
    std::string out = value < 0 ? "-" : "";
    int point = parts.exponent + 1;  // digits before the decimal point
    if (point <= 0) {
        out += "0.";
        out.append(size_t(-point), '0');
        out.append(digits);
    } else if (size_t(point) >= digits.size()) {
        out.append(digits);
        out.append(size_t(point) - digits.size(), '0');
    } else {
        out.append(digits.substr(0, size_t(point)));
        out += '.';
        out.append(digits.substr(size_t(point)));
    }
    return out;
}

bool ascii_iequals(std::string_view a, std::string_view b) {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        char x = a[i], y = b[i];
        if (x >= 'A' && x <= 'Z') x = char(x - 'A' + 'a');
        if (y >= 'A' && y <= 'Z') y = char(y - 'A' + 'a');
        if (x != y) return false;
    }
    return true;
}

// Rust `str::parse::<f64>()`.
std::optional<double> parse_rust_f64(std::string_view s) {
    bool negative = false;
    if (!s.empty() && (s[0] == '+' || s[0] == '-')) {
        negative = s[0] == '-';
        s.remove_prefix(1);
    }
    if (ascii_iequals(s, "inf") || ascii_iequals(s, "infinity")) {
        return negative ? -std::numeric_limits<double>::infinity() : std::numeric_limits<double>::infinity();
    }
    if (ascii_iequals(s, "nan")) {
        double nan = std::numeric_limits<double>::quiet_NaN();
        return negative ? -nan : nan;
    }
    // Number ::= (Digit+ | Digit+ '.' Digit* | Digit* '.' Digit+) (('e'|'E') Sign? Digit+)?
    size_t i = 0;
    size_t int_digits = 0, frac_digits = 0;
    while (i < s.size() && s[i] >= '0' && s[i] <= '9') ++i, ++int_digits;
    if (i < s.size() && s[i] == '.') {
        ++i;
        while (i < s.size() && s[i] >= '0' && s[i] <= '9') ++i, ++frac_digits;
    }
    if (int_digits + frac_digits == 0) return std::nullopt;
    size_t mantissa_end = i;
    if (i < s.size() && (s[i] == 'e' || s[i] == 'E')) {
        ++i;
        if (i < s.size() && (s[i] == '+' || s[i] == '-')) ++i;
        size_t exp_digits = 0;
        while (i < s.size() && s[i] >= '0' && s[i] <= '9') ++i, ++exp_digits;
        if (exp_digits == 0) return std::nullopt;
    }
    if (i != s.size()) return std::nullopt;
    double value = 0;
    auto result = std::from_chars(s.data(), s.data() + s.size(), value, std::chars_format::general);
    if (result.ec == std::errc::result_out_of_range) {
        // Overflow -> infinity, underflow -> zero (Rust saturates).
        bool overflow;
        size_t first_nonzero = s.find_first_of("123456789");
        if (first_nonzero == std::string_view::npos || first_nonzero >= mantissa_end) {
            overflow = false;
        } else {
            int64_t point = int64_t(s.find('.') < mantissa_end ? s.find('.') : mantissa_end);
            int64_t magnitude = int64_t(first_nonzero) < point ? point - int64_t(first_nonzero) - 1
                                                                : point - int64_t(first_nonzero);
            int64_t exponent = 0;
            if (mantissa_end < s.size()) {
                std::string_view exp_text = s.substr(mantissa_end + 1);
                bool exp_negative = !exp_text.empty() && exp_text[0] == '-';
                if (!exp_text.empty() && (exp_text[0] == '+' || exp_text[0] == '-')) exp_text.remove_prefix(1);
                for (char c : exp_text) {
                    exponent = std::min<int64_t>(exponent * 10 + (c - '0'), 1'000'000'000);
                }
                if (exp_negative) exponent = -exponent;
            }
            overflow = magnitude + exponent > 0;
        }
        value = overflow ? std::numeric_limits<double>::infinity() : 0.0;
    } else if (result.ec != std::errc() || result.ptr != s.data() + s.size()) {
        return std::nullopt;
    }
    return negative ? -value : value;
}

// Unsigned decimal/hex digits with an optional leading '+' (Rust from_str_radix).
std::optional<uint64_t> parse_rust_unsigned(std::string_view s, int radix) {
    if (!s.empty() && s[0] == '+') s.remove_prefix(1);
    if (s.empty()) return std::nullopt;
    uint64_t value = 0;
    auto result = std::from_chars(s.data(), s.data() + s.size(), value, radix);
    if (result.ec != std::errc() || result.ptr != s.data() + s.size()) return std::nullopt;
    return value;
}

std::optional<int64_t> parse_rust_i64(std::string_view s) {
    bool negative = false;
    if (!s.empty() && (s[0] == '+' || s[0] == '-')) {
        negative = s[0] == '-';
        s.remove_prefix(1);
    }
    if (s.empty()) return std::nullopt;
    uint64_t magnitude = 0;
    auto result = std::from_chars(s.data(), s.data() + s.size(), magnitude, 10);
    if (result.ec != std::errc() || result.ptr != s.data() + s.size()) return std::nullopt;
    if (negative) {
        if (magnitude > uint64_t(std::numeric_limits<int64_t>::max()) + 1) return std::nullopt;
        return int64_t(0 - magnitude);
    }
    if (magnitude > uint64_t(std::numeric_limits<int64_t>::max())) return std::nullopt;
    return int64_t(magnitude);
}

// Integer::from_str: "0x" (repeated) prefixes are hex u64, else i64 then u64.
// Values above i64::MAX keep their bit pattern (Plist stores int64_t).
std::optional<int64_t> parse_plist_integer(std::string_view s) {
    if (s.starts_with("0x")) {
        while (s.starts_with("0x")) s.remove_prefix(2);
        auto value = parse_rust_unsigned(s, 16);
        if (!value) return std::nullopt;
        return int64_t(*value);
    }
    if (auto value = parse_rust_i64(s)) return value;
    if (s.starts_with('-')) return std::nullopt;
    if (auto value = parse_rust_unsigned(s, 10)) return int64_t(*value);
    return std::nullopt;
}

// ---------------------------------------------------------------------------
// UTF-8 helpers

void append_utf8(std::string& out, uint32_t cp) {
    if (cp < 0x80) {
        out.push_back(char(cp));
    } else if (cp < 0x800) {
        out.push_back(char(0xC0 | (cp >> 6)));
        out.push_back(char(0x80 | (cp & 0x3F)));
    } else if (cp < 0x10000) {
        out.push_back(char(0xE0 | (cp >> 12)));
        out.push_back(char(0x80 | ((cp >> 6) & 0x3F)));
        out.push_back(char(0x80 | (cp & 0x3F)));
    } else {
        out.push_back(char(0xF0 | (cp >> 18)));
        out.push_back(char(0x80 | ((cp >> 12) & 0x3F)));
        out.push_back(char(0x80 | ((cp >> 6) & 0x3F)));
        out.push_back(char(0x80 | (cp & 0x3F)));
    }
}

// Decodes one UTF-8 sequence at `pos` (strict, like str::from_utf8). Returns the
// code point and advances `pos`, or nullopt when invalid.
std::optional<uint32_t> next_utf8(std::string_view s, size_t& pos) {
    auto byte = [&](size_t i) { return uint8_t(s[i]); };
    uint8_t b0 = byte(pos);
    if (b0 < 0x80) {
        ++pos;
        return b0;
    }
    size_t length;
    uint32_t cp;
    uint8_t lo = 0x80, hi = 0xBF;
    if (b0 >= 0xC2 && b0 <= 0xDF) {
        length = 2;
        cp = b0 & 0x1F;
    } else if (b0 >= 0xE0 && b0 <= 0xEF) {
        length = 3;
        cp = b0 & 0x0F;
        if (b0 == 0xE0) lo = 0xA0;
        if (b0 == 0xED) hi = 0x9F;
    } else if (b0 >= 0xF0 && b0 <= 0xF4) {
        length = 4;
        cp = b0 & 0x07;
        if (b0 == 0xF0) lo = 0x90;
        if (b0 == 0xF4) hi = 0x8F;
    } else {
        return std::nullopt;
    }
    if (s.size() - pos < length) return std::nullopt;
    for (size_t i = 1; i < length; ++i) {
        uint8_t b = byte(pos + i);
        if (b < (i == 1 ? lo : 0x80) || b > (i == 1 ? hi : 0xBF)) return std::nullopt;
        cp = (cp << 6) | (b & 0x3F);
    }
    pos += length;
    return cp;
}

std::optional<size_t> first_invalid_utf8(std::string_view s) {
    size_t pos = 0;
    while (pos < s.size()) {
        // Fast path for ASCII runs.
        if (uint8_t(s[pos]) < 0x80) {
            ++pos;
            continue;
        }
        size_t start = pos;
        if (!next_utf8(s, pos)) return start;
    }
    return std::nullopt;
}

// char::is_whitespace (Unicode White_Space).
bool is_unicode_whitespace(uint32_t cp) {
    switch (cp) {
        case 0x09: case 0x0A: case 0x0B: case 0x0C: case 0x0D: case 0x20: case 0x85: case 0xA0:
        case 0x1680: case 0x2028: case 0x2029: case 0x202F: case 0x205F: case 0x3000:
            return true;
        default:
            return cp >= 0x2000 && cp <= 0x200A;
    }
}

bool all_unicode_whitespace(std::string_view s) {
    size_t pos = 0;
    while (pos < s.size()) {
        auto cp = next_utf8(s, pos);
        if (!cp || !is_unicode_whitespace(*cp)) return false;
    }
    return true;
}

// ---------------------------------------------------------------------------
// XML tokenizer (quick-xml 0.42 Reader with trim_text(false), check_end_names,
// expand_empty_elements; input already validated as UTF-8).

enum class Token { Start, End, Text, Ref, Skip, Eof };

class XmlTokenizer {
public:
    explicit XmlTokenizer(std::string_view input, size_t base) : in_(input), base_(base) {}

    // Returns the next token; `text_` holds the element name, text or reference name.
    Token next() {
        if (pending_end_) {
            pending_end_ = false;
            text_ = open_.back();
            open_.pop_back();
            return Token::End;
        }
        token_start_ = pos_;
        if (pos_ >= in_.size()) return Token::Eof;
        char c = in_[pos_];
        if (c == '<') return markup();
        if (c == '&') return reference();
        size_t end = in_.find_first_of("<&", pos_);
        if (end == std::string_view::npos) end = in_.size();
        text_ = in_.substr(pos_, end - pos_);
        pos_ = end;
        return Token::Text;
    }

    std::string_view text() const { return text_; }
    uint64_t offset() const { return base_ + pos_; }
    uint64_t token_offset() const { return base_ + token_start_; }

private:
    [[noreturn]] void syntax_error() { fail_at("UnexpectedEof", base_ + pos_); }
    [[noreturn]] void ill_formed(size_t at) { fail_at("InvalidXmlSyntax", base_ + at); }

    Token reference() {
        size_t start = pos_;
        size_t end = in_.find_first_of(";<&", pos_ + 1);
        if (end == std::string_view::npos || in_[end] != ';') ill_formed(start);  // UnclosedReference
        text_ = in_.substr(start + 1, end - start - 1);
        pos_ = end + 1;
        return Token::Ref;
    }

    Token markup() {
        size_t start = pos_;
        if (pos_ + 1 >= in_.size()) {
            pos_ = in_.size();
            syntax_error();  // UnclosedTag
        }
        char kind = in_[pos_ + 1];
        if (kind == '!') return bang(start);
        if (kind == '/') {
            // End tags are scanned like start tags (quote-aware, quick-xml #776).
            size_t gt = tag_end(pos_ + 1);
            if (gt == std::string_view::npos) {
                pos_ = in_.size();
                syntax_error();
            }
            std::string_view name = in_.substr(pos_ + 2, gt - pos_ - 2);
            while (!name.empty() && is_xml_space(name.back())) name.remove_suffix(1);
            pos_ = gt + 1;
            if (open_.empty()) ill_formed(start);  // UnmatchedEndTag
            if (open_.back() != name) ill_formed(start);  // MismatchedEndTag
            open_.pop_back();
            text_ = name;
            return Token::End;
        }
        if (kind == '?') {
            size_t end = in_.find("?>", pos_ + 1);
            if (end == std::string_view::npos) {
                pos_ = in_.size();
                syntax_error();
            }
            size_t length = end + 2 - start;
            pos_ = end + 2;
            if (length <= 3) syntax_error();  // "<?>"
            return Token::Skip;  // XML declaration or processing instruction
        }
        // Start tag: find '>' outside quoted regions.
        size_t i = tag_end(pos_ + 1);
        if (i == std::string_view::npos) {
            pos_ = in_.size();
            syntax_error();
        }
        std::string_view content = in_.substr(pos_ + 1, i - pos_ - 1);
        pos_ = i + 1;
        bool self_closing = !content.empty() && content.back() == '/';
        if (self_closing) content.remove_suffix(1);
        size_t name_length = 0;
        while (name_length < content.size() && !is_xml_space(content[name_length])) ++name_length;
        text_ = content.substr(0, name_length);
        open_.push_back(text_);
        pending_end_ = self_closing;
        return Token::Start;
    }

    // quick-xml ElementParser: the first '>' outside '...' / "..." regions.
    size_t tag_end(size_t i) const {
        char quote = 0;
        for (; i < in_.size(); ++i) {
            char ch = in_[i];
            if (quote) {
                if (ch == quote) quote = 0;
            } else if (ch == '"' || ch == '\'') {
                quote = ch;
            } else if (ch == '>') {
                return i;
            }
        }
        return std::string_view::npos;
    }

    Token bang(size_t start) {
        size_t body = pos_ + 2;
        if (body >= in_.size()) {
            pos_ = in_.size();
            syntax_error();
        }
        char type = in_[body];
        size_t gt = std::string_view::npos;
        if (type == '-') {
            for (size_t i = in_.find('>', body); i != std::string_view::npos; i = in_.find('>', i + 1)) {
                if (i - start > 5 && in_[i - 1] == '-' && in_[i - 2] == '-') {
                    gt = i;
                    break;
                }
            }
        } else if (type == '[') {
            for (size_t i = in_.find('>', body); i != std::string_view::npos; i = in_.find('>', i + 1)) {
                if (i - body >= 2 && in_[i - 1] == ']' && in_[i - 2] == ']') {
                    gt = i;
                    break;
                }
            }
        } else if (type == 'D' || type == 'd') {
            gt = doctype_end(body);
        } else {
            syntax_error();  // InvalidBangMarkup
        }
        if (gt == std::string_view::npos) {
            pos_ = in_.size();
            syntax_error();
        }
        std::string_view element = in_.substr(start, gt + 1 - start);
        pos_ = gt + 1;
        if (type == '-') {
            if (!element.starts_with("<!--")) syntax_error();
        } else if (type == '[') {
            if (!element.starts_with("<![CDATA[")) syntax_error();
        } else {
            if (element.size() < 9 || !ascii_iequals(element.substr(0, 9), "<!DOCTYPE")) syntax_error();
            std::string_view rest = element.substr(9, element.size() - 10);
            bool has_name = false;
            for (char ch : rest) has_name |= !is_xml_space(ch);
            if (!has_name) ill_formed(gt);  // MissingDoctypeName
        }
        return Token::Skip;
    }

    // quick-xml DtdParser over the whole remaining input: '>' that ends the DOCTYPE.
    size_t doctype_end(size_t i) {
        enum { Before, Subset, After } state = Before;
        while (i < in_.size()) {
            char ch = in_[i];
            if (state == Before) {
                if (ch == '\'' || ch == '"') {
                    size_t close = in_.find(ch, i + 1);
                    if (close == std::string_view::npos) return std::string_view::npos;
                    i = close + 1;
                    continue;
                }
                if (ch == '[') state = Subset;
                else if (ch == '>') return i;
                ++i;
            } else if (state == Subset) {
                if (ch == ']') {
                    state = After;
                    ++i;
                    continue;
                }
                if (ch != '<') {
                    ++i;
                    continue;
                }
                std::string_view markup = in_.substr(i + 1);
                size_t end;
                if (markup.starts_with("?")) {
                    end = in_.find("?>", i + 2);
                    if (end != std::string_view::npos) end += 1;
                } else if (markup.starts_with("!--")) {
                    end = in_.find("-->", i + 4);
                    if (end != std::string_view::npos) end += 2;
                } else if (markup.starts_with("!ENTITY") || markup.starts_with("!ATTLIST") ||
                           markup.starts_with("!NOTATION")) {
                    end = std::string_view::npos;
                    char quote = 0;
                    for (size_t j = i + 1; j < in_.size(); ++j) {
                        char c = in_[j];
                        if (quote) {
                            if (c == quote) quote = 0;
                        } else if (c == '"' || c == '\'') {
                            quote = c;
                        } else if (c == '>') {
                            end = j;
                            break;
                        }
                    }
                } else {
                    end = in_.find('>', i + 1);
                }
                if (end == std::string_view::npos) return std::string_view::npos;
                i = end + 1;
            } else {
                if (ch == '>') return i;
                ++i;
            }
        }
        return std::string_view::npos;
    }

    static bool is_xml_space(char c) { return c == ' ' || c == '\t' || c == '\r' || c == '\n'; }

    std::string_view in_;
    size_t base_;
    size_t pos_ = 0;
    size_t token_start_ = 0;
    std::string_view text_;
    std::vector<std::string_view> open_;
    bool pending_end_ = false;
};

std::string_view local_name(std::string_view name) {
    size_t colon = name.find(':');
    return colon == std::string_view::npos ? name : name.substr(colon + 1);
}

std::optional<std::string_view> predefined_entity(std::string_view name) {
    if (name == "lt") return "<";
    if (name == "gt") return ">";
    if (name == "amp") return "&";
    if (name == "apos") return "'";
    if (name == "quot") return "\"";
    return std::nullopt;
}

// BytesRef::resolve_char_ref: nullopt for non-numeric references, throws on bad numbers.
std::optional<uint32_t> resolve_char_ref(std::string_view name, uint64_t offset) {
    if (!name.starts_with('#')) return std::nullopt;
    std::string_view number = name.substr(1);
    int radix = 10;
    if (number.starts_with('x')) {
        number.remove_prefix(1);
        radix = 16;
    }
    uint32_t code = 0;
    bool ok = !number.empty() && number[0] != '+' && number[0] != '-';
    if (ok) {
        auto result = std::from_chars(number.data(), number.data() + number.size(), code, radix);
        ok = result.ec == std::errc() && result.ptr == number.data() + number.size();
    }
    if (!ok || code == 0 || code > 0x10FFFF || (code >= 0xD800 && code <= 0xDFFF)) {
        fail_at("InvalidXmlSyntax", offset);
    }
    return code;
}

// ---------------------------------------------------------------------------
// Event-level XML reader (plist::stream::XmlReader) feeding a value builder.

enum class EventType { StartArray, StartDict, End, Value };

class XmlPlistReader {
public:
    XmlPlistReader(std::string_view input, size_t base) : tokens_(input, base) {}

    // Returns false at end of document.
    bool next(EventType& type, Plist& value) {
        for (;;) {
            Token token = tokens_.next();
            switch (token) {
                case Token::Skip:
                    continue;
                case Token::Eof:
                    return false;
                case Token::Text:
                    if (!all_unicode_whitespace(tokens_.text())) {
                        fail_at("UnexpectedXmlCharactersExpectedElement", tokens_.offset());
                    }
                    continue;
                case Token::Ref: {
                    std::string_view name = tokens_.text();
                    if (auto ch = resolve_char_ref(name, tokens_.offset())) {
                        if (is_unicode_whitespace(*ch)) continue;
                    } else if (auto entity = predefined_entity(name); entity && all_unicode_whitespace(*entity)) {
                        continue;
                    }
                    fail_at("UnexpectedXmlCharactersExpectedElement", tokens_.offset());
                }
                case Token::End: {
                    std::string_view name = local_name(tokens_.text());
                    if (name == "array" || name == "dict") {
                        type = EventType::End;
                        return true;
                    }
                    continue;
                }
                case Token::Start:
                    break;
            }
            std::string_view name = local_name(tokens_.text());
            if (name == "plist") continue;
            if (name == "array") {
                type = EventType::StartArray;
                return true;
            }
            if (name == "dict") {
                type = EventType::StartDict;
                return true;
            }
            type = EventType::Value;
            if (name == "key" || name == "string") {
                value = Plist(read_content());
            } else if (name == "data") {
                std::string encoded = read_content();
                std::erase_if(encoded, [](char c) {
                    return c == ' ' || c == '\t' || c == '\n' || c == '\r' || c == '\f';
                });
                auto data = base64_decode_canonical(encoded);
                if (!data) fail_at("InvalidDataString", tokens_.offset());
                value = Plist(std::move(*data));
            } else if (name == "date") {
                std::string text = read_content();
                auto nanos = parse_rfc3339_nanos(text);
                if (!nanos) fail_at("InvalidDateString", tokens_.offset());
                value = Plist(Plist::Date{date_seconds_from_nanos(*nanos)});
            } else if (name == "integer") {
                std::string text = read_content();
                auto integer = parse_plist_integer(text);
                if (!integer) fail_at("InvalidIntegerString", tokens_.offset());
                value = Plist(*integer);
            } else if (name == "real") {
                std::string text = read_content();
                auto real = parse_rust_f64(text);
                if (!real) fail_at("InvalidRealString", tokens_.offset());
                value = Plist(*real);
            } else if (name == "true") {
                value = Plist(true);
            } else if (name == "false") {
                value = Plist(false);
            } else {
                fail_at("UnknownXmlElement", tokens_.offset());
            }
            return true;
        }
    }

private:
    std::string read_content() {
        std::string content;
        for (;;) {
            switch (tokens_.next()) {
                case Token::Text:
                    content.append(tokens_.text());
                    break;
                case Token::Ref: {
                    std::string_view name = tokens_.text();
                    if (auto ch = resolve_char_ref(name, tokens_.offset())) {
                        append_utf8(content, *ch);
                    } else if (auto entity = predefined_entity(name)) {
                        content.append(*entity);
                    }
                    // Unknown named entities are dropped.
                    break;
                }
                case Token::End:
                    return content;
                case Token::Eof:
                    fail_at("UnclosedXmlElement", tokens_.offset());
                case Token::Start:
                    fail_at("UnexpectedXmlOpeningTag", tokens_.offset());
                case Token::Skip:
                    break;  // comments, CDATA, processing instructions
            }
        }
    }

    XmlTokenizer tokens_;
};

// plist::value::Builder: assembles events into a value, enforcing key/value pairs.
class Builder {
public:
    void start(bool dictionary) {
        if (expecting_key()) key_error(dictionary ? "map" : "sequence");
        if (stack_.size() >= kMaxDepth) fail("plist nesting exceeds the supported depth");
        Frame frame;
        frame.value = dictionary ? Plist(Plist::Dictionary{}) : Plist(Plist::Array{});
        frame.dictionary = dictionary;
        stack_.push_back(std::move(frame));
    }

    void end() {
        if (stack_.empty()) {
            if (root_) fail("ExpectedEndOfEventStream { found: EndCollection }");
            fail("UnexpectedEventType { expected: ValueOrStartCollection, found: EndCollection }");
        }
        if (stack_.back().key) {
            fail("UnexpectedEventType { expected: ValueOrStartCollection, found: EndCollection }");
        }
        Plist value = std::move(stack_.back().value);
        stack_.pop_back();
        add(std::move(value));
    }

    void add(Plist value) {
        if (stack_.empty()) {
            if (root_) fail(ipa::fmt("ExpectedEndOfEventStream {{ found: {} }}", kind_name(value.type())));
            root_ = std::move(value);
            return;
        }
        Frame& frame = stack_.back();
        if (!frame.dictionary) {
            frame.value.as_array()->push_back(std::move(value));
        } else if (!frame.key) {
            frame.key = key_string(std::move(value));
        } else {
            insert(frame, std::move(*frame.key), std::move(value));
            frame.key.reset();
        }
    }

    // Called once the stream has ended.
    Plist finish() {
        if (!stack_.empty() || !root_) fail("UnexpectedEndOfEventStream");
        return std::move(*root_);
    }

    bool complete() const { return stack_.empty() && root_.has_value(); }
    bool has_root() const { return root_.has_value(); }
    size_t depth() const { return stack_.size(); }

private:
    struct Frame {
        Plist value;
        bool dictionary = false;
        std::optional<std::string> key;
        std::unordered_map<std::string, size_t> index;  // built once a dictionary grows
    };

    // IndexMap::insert: a repeated key replaces the value in its original position.
    static void insert(Frame& frame, std::string key, Plist value) {
        Plist::Dictionary& dict = *frame.value.as_dictionary();
        constexpr size_t kLinearLimit = 16;
        if (dict.size() < kLinearLimit) {
            for (auto& [k, v] : dict) {
                if (k == key) {
                    v = std::move(value);
                    return;
                }
            }
            dict.emplace_back(std::move(key), std::move(value));
            return;
        }
        if (frame.index.empty()) {
            for (size_t i = 0; i < dict.size(); ++i) frame.index.emplace(dict[i].first, i);
        }
        auto [it, inserted] = frame.index.try_emplace(key, dict.size());
        if (!inserted) {
            dict[it->second].second = std::move(value);
            return;
        }
        dict.emplace_back(std::move(key), std::move(value));
    }

    bool expecting_key() const { return !stack_.empty() && stack_.back().dictionary && !stack_.back().key; }

    [[noreturn]] static void key_error(std::string_view unexpected) {
        fail(ipa::fmt("Serde(\"invalid type: {}, expected a string\")", unexpected));
    }

    // plist::from_bytes deserializes Value keys as `String` through serde: strings
    // and UTF-8 data are accepted, everything else is a serde type error.
    static std::string key_string(Plist value) {
        switch (value.type()) {
            case Plist::Type::String:
                return std::move(*const_cast<std::string*>(value.as_string()));
            case Plist::Type::Data: {
                const Bytes& data = *value.as_data();
                std::string_view text(reinterpret_cast<const char*>(data.data()), data.size());
                if (first_invalid_utf8(text)) fail("Serde(\"invalid value: byte array, expected a string\")");
                return std::string(text);
            }
            case Plist::Type::Integer:
                key_error(ipa::fmt("integer `{}`", *value.as_integer()));
            case Plist::Type::Real: {
                double d = *value.as_real();
                std::string text = rust_display_f64(d);
                if (std::isfinite(d) && text.find('.') == std::string::npos) text += ".0";
                key_error(ipa::fmt("floating point `{}`", text));
            }
            case Plist::Type::Bool:
                key_error(*value.as_bool() ? "boolean `true`" : "boolean `false`");
            default:
                key_error("enum");  // Date and Uid are enum-tagged inside plist::Value
        }
    }
    std::vector<Frame> stack_;
    std::optional<Plist> root_;
};

Plist parse_xml_document(BytesView data) {
    std::string_view text(reinterpret_cast<const char*>(data.data()), data.size());
    size_t base = 0;
    if (text.starts_with("\xEF\xBB\xBF")) {
        text.remove_prefix(3);
        base = 3;
    }
    if (auto bad = first_invalid_utf8(text)) fail_at("InvalidXmlUtf8", base + *bad);
    XmlPlistReader reader(text, base);
    Builder builder;
    EventType type;
    Plist value;
    while (reader.next(type, value)) {
        switch (type) {
            case EventType::StartArray: builder.start(false); break;
            case EventType::StartDict: builder.start(true); break;
            case EventType::End: builder.end(); break;
            case EventType::Value: builder.add(std::move(value)); break;
        }
    }
    return builder.finish();
}

// ---------------------------------------------------------------------------
// Binary reader (plist::stream::BinaryReader)

class BinaryReader {
public:
    explicit BinaryReader(BytesView data) : data_(data) {
        // The node and byte budgets bound DAG fan-out (an object referenced many
        // times is materialised each time, like the crate) on hostile input.
        node_budget_ = uint64_t(data.size()) * 8 + (uint64_t(1) << 20);
        byte_budget_ = uint64_t(data.size()) * 16 + (uint64_t(64) << 20);
    }

    Plist read() {
        read_trailer();
        Builder builder;
        // Each frame walks the child references of one collection.
        struct Frame {
            size_t object;
            std::vector<uint64_t> refs;  // dictionary: key, value, key, value...
            size_t next = 0;
        };
        std::vector<Frame> stack;
        auto visit = [&](uint64_t ref) {
            if (ref >= object_count_) fail_at("ObjectReferenceTooLarge", pos_);
            if (++nodes_ > node_budget_) fail("binary plist expands beyond the supported size");
            size_t index = size_t(ref);
            Header header;
            Plist value;
            if (!read_object(index, header, value)) {
                builder.add(std::move(value));
                return;
            }
            if (on_stack_[index]) fail_at("RecursiveObject", pos_);
            if (stack.size() >= kMaxDepth) fail("plist nesting exceeds the supported depth");
            on_stack_[index] = true;
            builder.start(header.dictionary);
            stack.push_back(Frame{index, std::move(header.refs)});
        };
        visit(root_);
        while (!stack.empty()) {
            Frame& frame = stack.back();
            if (frame.next == frame.refs.size()) {
                on_stack_[frame.object] = false;
                stack.pop_back();
                builder.end();
                continue;
            }
            uint64_t ref = frame.refs[frame.next++];
            visit(ref);
        }
        return builder.finish();
    }

private:
    struct Header {
        bool dictionary = false;
        std::vector<uint64_t> refs;
    };

    void require(uint64_t offset, uint64_t size) {
        if (offset > data_.size() || data_.size() - offset < size) {
            fail_at("Io(Error { kind: UnexpectedEof, message: \"failed to fill whole buffer\" })", pos_);
        }
    }

    uint64_t read_be(uint64_t& cursor, size_t size) {
        require(cursor, size);
        uint64_t value = 0;
        for (size_t i = 0; i < size; ++i) value = (value << 8) | data_[size_t(cursor + i)];
        cursor += size;
        return value;
    }

    // allocate_vec: `len` items of `size` bytes from the last seek position must
    // end before the trailer.
    void check_extent(uint64_t len, uint64_t size) {
        u128 end = u128(len) * size + pos_;
        if (end > trailer_start_) fail_at("ObjectOffsetTooLarge", pos_);
    }

    void read_trailer() {
        pos_ = 0;
        if (data_.size() < 8) {
            fail_at("Io(Error { kind: UnexpectedEof, message: \"failed to fill whole buffer\" })", 0);
        }
        if (std::memcmp(data_.data(), "bplist00", 8) != 0) fail_at("InvalidMagic", 0);
        if (data_.size() < 32) {
            fail_at("Io(Error { kind: InvalidInput, message: \"invalid seek to a negative or overflowing "
                    "position\" })",
                    0);
        }
        trailer_start_ = data_.size() - 32;
        pos_ = trailer_start_;
        uint64_t cursor = trailer_start_ + 6;
        offset_size_ = uint8_t(read_be(cursor, 1));
        if (offset_size_ != 1 && offset_size_ != 2 && offset_size_ != 3 && offset_size_ != 4 && offset_size_ != 8) {
            fail_at("InvalidTrailerObjectOffsetSize", pos_);
        }
        ref_size_ = uint8_t(read_be(cursor, 1));
        if (ref_size_ != 1 && ref_size_ != 2 && ref_size_ != 3 && ref_size_ != 4 && ref_size_ != 8) {
            fail_at("InvalidTrailerObjectReferenceSize", pos_);
        }
        uint64_t count = read_be(cursor, 8);
        root_ = read_be(cursor, 8);
        uint64_t table = read_be(cursor, 8);
        pos_ = table;
        check_extent(count, offset_size_);
        object_count_ = count;
        offsets_.resize(size_t(count));
        uint64_t table_cursor = table;
        for (auto& offset : offsets_) offset = read_be(table_cursor, offset_size_);
        on_stack_.assign(size_t(count), false);
    }

    uint64_t read_length(uint64_t& cursor, uint8_t low) {
        if ((low & 0x0f) != 0x0f) return low;
        uint8_t marker = uint8_t(read_be(cursor, 1)) & 0x03;
        return read_be(cursor, size_t(1) << marker);
    }

    std::vector<uint64_t> read_refs(uint64_t& cursor, uint64_t len) {
        check_extent(len, ref_size_);
        std::vector<uint64_t> refs(static_cast<size_t>(len));
        for (auto& ref : refs) ref = read_be(cursor, ref_size_);
        return refs;
    }

    std::string_view read_bytes(uint64_t& cursor, uint64_t len) {
        check_extent(len, 1);
        require(cursor, len);
        if ((byte_budget_ -= std::min(byte_budget_, len)) == 0 && len > 0) {
            fail("binary plist expands beyond the supported size");
        }
        std::string_view bytes(reinterpret_cast<const char*>(data_.data()) + cursor, size_t(len));
        cursor += len;
        return bytes;
    }

    // Decodes object `index`. Returns true for collections (header filled), false
    // for scalar values (value filled).
    bool read_object(size_t index, Header& header, Plist& value) {
        uint64_t offset = offsets_[index];
        if (offset >= trailer_start_) fail_at("ObjectOffsetTooLarge", pos_);
        pos_ = offset;
        uint64_t cursor = offset;
        uint8_t token = uint8_t(read_be(cursor, 1));
        uint8_t type = token >> 4;
        uint8_t low = token & 0x0f;
        auto unknown = [&]() { fail_at(ipa::fmt("UnknownObjectType({})", token), pos_); };
        switch (type) {
            case 0x0:
                if (low == 0x00) fail_at("NullObjectUnimplemented", pos_);
                if (low == 0x08) value = Plist(false);
                else if (low == 0x09) value = Plist(true);
                else if (low == 0x0f) fail_at("FillObjectUnimplemented", pos_);
                else unknown();
                return false;
            case 0x1:
                if (low == 0) value = Plist(int64_t(read_be(cursor, 1)));
                else if (low == 1) value = Plist(int64_t(read_be(cursor, 2)));
                else if (low == 2) value = Plist(int64_t(read_be(cursor, 4)));
                else if (low == 3) value = Plist(int64_t(read_be(cursor, 8)));
                else if (low == 4) {
                    uint64_t high = read_be(cursor, 8);
                    uint64_t low_bits = read_be(cursor, 8);
                    if (high != 0) fail_at("IntegerOutOfRange", pos_);
                    value = Plist(low_bits);
                } else {
                    unknown();
                }
                return false;
            case 0x2: {
                if (low == 2) {
                    uint32_t bits = uint32_t(read_be(cursor, 4));
                    float f;
                    std::memcpy(&f, &bits, sizeof f);
                    value = Plist(double(f));
                } else if (low == 3) {
                    uint64_t bits = read_be(cursor, 8);
                    double d;
                    std::memcpy(&d, &bits, sizeof d);
                    value = Plist(d);
                } else {
                    unknown();
                }
                return false;
            }
            case 0x3: {
                if (low != 3) unknown();
                uint64_t bits = read_be(cursor, 8);
                double secs;
                std::memcpy(&secs, &bits, sizeof secs);
                auto nanos = date_nanos_from_seconds(secs);
                if (!nanos) fail_at("OverflowOrNanDate", pos_);
                value = Plist(Plist::Date{date_seconds_from_nanos(*nanos)});
                return false;
            }
            case 0x4: {
                uint64_t len = read_length(cursor, low);
                std::string_view bytes = read_bytes(cursor, len);
                value = Plist(Bytes(bytes.begin(), bytes.end()));
                return false;
            }
            case 0x5: {
                uint64_t len = read_length(cursor, low);
                std::string_view bytes = read_bytes(cursor, len);
                if (first_invalid_utf8(bytes)) fail_at("InvalidUtf8String", pos_);
                value = Plist(std::string(bytes));
                return false;
            }
            case 0x6: {
                uint64_t units = read_length(cursor, low);
                check_extent(units, 2);
                require(cursor, units * 2);
                if ((byte_budget_ -= std::min(byte_budget_, units * 2)) == 0 && units > 0) {
                    fail("binary plist expands beyond the supported size");
                }
                std::string text;
                text.reserve(size_t(units));
                for (uint64_t i = 0; i < units; ++i) {
                    uint32_t unit = uint32_t(read_be(cursor, 2));
                    if (unit >= 0xD800 && unit <= 0xDBFF) {
                        if (i + 1 >= units) fail_at("InvalidUtf16String", pos_);
                        uint32_t next = uint32_t(read_be(cursor, 2));
                        ++i;
                        if (next < 0xDC00 || next > 0xDFFF) fail_at("InvalidUtf16String", pos_);
                        append_utf8(text, 0x10000 + ((unit - 0xD800) << 10) + (next - 0xDC00));
                    } else if (unit >= 0xDC00 && unit <= 0xDFFF) {
                        fail_at("InvalidUtf16String", pos_);
                    } else {
                        append_utf8(text, unit);
                    }
                }
                value = Plist(std::move(text));
                return false;
            }
            case 0x8: {
                if (low >= 8) unknown();
                value = Plist(Plist::Uid{read_be(cursor, size_t(low) + 1)});
                return false;
            }
            case 0xa: {
                uint64_t len = read_length(cursor, low);
                header.dictionary = false;
                header.refs = read_refs(cursor, len);
                return true;
            }
            case 0xd: {
                uint64_t len = read_length(cursor, low);
                std::vector<uint64_t> keys = read_refs(cursor, len);
                std::vector<uint64_t> values = read_refs(cursor, len);
                if (len > std::numeric_limits<uint64_t>::max() / 2) fail_at("ObjectTooLarge", pos_);
                check_extent(len * 2, ref_size_);
                header.dictionary = true;
                header.refs.resize(size_t(len) * 2);
                for (size_t i = 0; i < keys.size(); ++i) {
                    header.refs[2 * i] = keys[i];
                    header.refs[2 * i + 1] = values[i];
                }
                return true;
            }
            default:
                unknown();
        }
        return false;
    }

    BytesView data_;
    uint64_t pos_ = 0;  // last seek position (the crate's error offset / extent base)
    uint64_t trailer_start_ = 0;
    uint8_t offset_size_ = 0;
    uint8_t ref_size_ = 0;
    uint64_t object_count_ = 0;
    uint64_t root_ = 0;
    std::vector<uint64_t> offsets_;
    std::vector<bool> on_stack_;
    uint64_t nodes_ = 0;
    uint64_t node_budget_ = 0;
    uint64_t byte_budget_ = 0;
};

// ---------------------------------------------------------------------------
// XML writer (plist::stream::XmlWriter over quick-xml's indenting Writer)

class XmlWriter {
public:
    std::string write(const Plist& root) {
        out_ =
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"
            "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" "
            "\"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n"
            "<plist version=\"1.0\">\n";
        value(root);
        out_ += "\n</plist>";
        return std::move(out_);
    }

private:
    void line_break() {
        if (should_line_break_) {
            out_ += '\n';
            out_.append(level_, '\t');
        }
    }
    void start(std::string_view name) {
        line_break();
        out_ += '<';
        out_ += name;
        out_ += '>';
        ++level_;
        should_line_break_ = true;
    }
    void end(std::string_view name) {
        --level_;
        line_break();
        out_ += "</";
        out_ += name;
        out_ += '>';
        should_line_break_ = true;
    }
    void empty(std::string_view name) {
        line_break();
        out_ += '<';
        out_ += name;
        out_ += "/>";
        should_line_break_ = true;
    }
    void text(std::string_view text) {
        for (char c : text) {
            switch (c) {
                case '<': out_ += "&lt;"; break;
                case '>': out_ += "&gt;"; break;
                case '&': out_ += "&amp;"; break;
                case '\'': out_ += "&apos;"; break;
                case '"': out_ += "&quot;"; break;
                case '\r': out_ += "&#13;"; break;
                default: out_ += c;
            }
        }
        should_line_break_ = false;
    }
    void element(std::string_view name, std::string_view content) {
        start(name);
        text(content);
        end(name);
    }

    void value(const Plist& v) {
        switch (v.type()) {
            case Plist::Type::Array: {
                const auto& items = *v.as_array();
                if (items.empty()) {
                    empty("array");
                    return;
                }
                start("array");
                ++depth_;
                for (const auto& item : items) value(item);
                --depth_;
                end("array");
                return;
            }
            case Plist::Type::Dictionary: {
                const auto& entries = *v.as_dictionary();
                if (entries.empty()) {
                    empty("dict");
                    return;
                }
                start("dict");
                ++depth_;
                for (const auto& [key, item] : entries) {
                    element("key", key);
                    value(item);
                }
                --depth_;
                end("dict");
                return;
            }
            case Plist::Type::Bool:
                empty(*v.as_bool() ? "true" : "false");
                return;
            case Plist::Type::Data: {
                const Bytes& data = *v.as_data();
                start("data");
                constexpr size_t kLineBytes = 51;
                for (size_t i = 0; i < data.size(); i += kLineBytes) {
                    out_ += '\n';
                    out_.append(depth_, '\t');
                    base64_append(out_, data.data() + i, std::min(kLineBytes, data.size() - i));
                }
                end("data");
                return;
            }
            case Plist::Type::Date:
                element("date", format_date(*v.as_date()));
                return;
            case Plist::Type::Integer:
                element("integer", std::to_string(*v.as_integer()));
                return;
            case Plist::Type::Real:
                element("real", rust_display_f64(*v.as_real()));
                return;
            case Plist::Type::String:
                element("string", *v.as_string());
                return;
            case Plist::Type::Uid:
                fail("UidNotSupportedInXmlPlist");
        }
    }

    std::string out_;
    size_t level_ = 0;   // quick-xml indent level
    size_t depth_ = 0;   // open array/dict elements (data line indentation)
    bool should_line_break_ = false;
};

// ---------------------------------------------------------------------------
// Binary writer (plist::stream::BinaryWriter): values are uniqued by type and
// content, collections are not; object references are assigned breadth-first per
// collection (keys, then values) and objects are written depth-first.

// Plist has no public UID accessor; to_json() maps a UID to its unsigned value.
uint64_t uid_value(const Plist& v) { return v.to_json().as_u64().value_or(0); }

std::string lossy_utf8(std::string_view s) {
    if (!first_invalid_utf8(s)) return std::string(s);
    std::string out;
    size_t pos = 0;
    while (pos < s.size()) {
        size_t start = pos;
        if (auto cp = next_utf8(s, pos)) {
            out.append(s.substr(start, pos - start));
        } else {
            out += "\xEF\xBF\xBD";
            pos = start + 1;
        }
    }
    return out;
}

class BinaryWriter {
public:
    Bytes write(const Plist& root) {
        count(root);
        num_objects_ = collections_ + strings_.size() + datas_.size() + scalars_.size();
        ref_size_ = ref_size_for(num_objects_ - 1);
        offsets_.assign(num_objects_, 0);
        out_.assign({'b', 'p', 'l', 'i', 's', 't', '0', '0'});
        next_ref_ = 1;
        if (is_collection(root)) {
            write_collection(root, 0);
        } else {
            State& state = state_of(root);
            state.ref = 0;
            state.assigned = true;
            write_value(root, state);
        }
        uint64_t table = out_.size();
        uint8_t offset_size = ref_size_for(table);
        for (uint64_t offset : offsets_) put_ref(offset, offset_size);
        uint8_t trailer[32] = {};
        trailer[6] = offset_size;
        trailer[7] = ref_size_;
        store_be64(trailer + 8, num_objects_);
        store_be64(trailer + 24, table);
        out_.insert(out_.end(), trailer, trailer + 32);
        return std::move(out_);
    }

private:
    struct State {
        uint64_t ref = 0;
        bool assigned = false;
        bool written = false;
    };

    static bool is_collection(const Plist& v) {
        return v.type() == Plist::Type::Array || v.type() == Plist::Type::Dictionary;
    }

    static uint8_t ref_size_for(uint64_t max_value) {
        int bits = max_value == 0 ? 0 : 64 - __builtin_clzll(max_value);
        int bytes = (bits + 7) / 8;
        if (bytes <= 1) return 1;
        if (bytes <= 2) return 2;
        if (bytes <= 4) return 4;
        return 8;
    }

    static void put_u64(std::string& key, uint64_t v) {
        for (int i = 0; i < 8; ++i) key.push_back(char(v >> (8 * i)));
    }

    // Uniquing follows the crate's Value enum equality (reals by bits, dates by
    // their SystemTime). Strings and data are keyed by views into the tree.
    std::string_view string_key(const std::string& text) {
        if (!first_invalid_utf8(text)) return text;
        owned_.push_back(lossy_utf8(text));
        return owned_.back();
    }

    static std::string scalar_key(const Plist& v) {
        std::string key;
        switch (v.type()) {
            case Plist::Type::Bool: key = *v.as_bool() ? "b1" : "b0"; break;
            case Plist::Type::Integer: key = "i"; put_u64(key, uint64_t(*v.as_integer())); break;
            case Plist::Type::Real: {
                double d = *v.as_real();
                uint64_t bits;
                std::memcpy(&bits, &d, sizeof bits);
                key = "r";
                put_u64(key, bits);
                break;
            }
            case Plist::Type::Date: {
                i128 nanos = date_nanos(*v.as_date());
                key = "t";
                put_u64(key, uint64_t(u128(nanos)));
                put_u64(key, uint64_t(u128(nanos) >> 64));
                break;
            }
            case Plist::Type::Uid: key = "u"; put_u64(key, uid_value(v)); break;
            default: break;
        }
        return key;
    }

    State& state_of(const Plist& v) {
        if (const std::string* text = v.as_string()) return strings_[string_key(*text)];
        if (const Bytes* data = v.as_data()) {
            return datas_[std::string_view(reinterpret_cast<const char*>(data->data()), data->size())];
        }
        return scalars_[scalar_key(v)];
    }

    void count(const Plist& v) {
        if (const auto* items = v.as_array()) {
            ++collections_;
            for (const auto& item : *items) count(item);
        } else if (const auto* entries = v.as_dictionary()) {
            ++collections_;
            for (const auto& [key, item] : *entries) count(item);
            for (const auto& [key, item] : *entries) strings_[string_key(key)];
        } else {
            state_of(v);
        }
    }

    void put_ref(uint64_t value, uint8_t size) {
        for (int i = size - 1; i >= 0; --i) out_.push_back(uint8_t(value >> (8 * i)));
    }

    void put_type_and_size(uint8_t token, uint64_t size) {
        if (size < 0x0f) {
            out_.push_back(uint8_t(token | size));
        } else if (size <= 0xff) {
            out_.insert(out_.end(), {uint8_t(token | 0x0f), 0x10, uint8_t(size)});
        } else if (size <= 0xffff) {
            out_.insert(out_.end(), {uint8_t(token | 0x0f), 0x11});
            put_be16(out_, uint16_t(size));
        } else if (size <= 0xffffffff) {
            out_.insert(out_.end(), {uint8_t(token | 0x0f), 0x12});
            put_be32(out_, uint32_t(size));
        } else {
            out_.insert(out_.end(), {uint8_t(token | 0x0f), 0x13});
            put_be64(out_, size);
        }
    }

    uint64_t assign(State& state) {
        if (!state.assigned) {
            state.assigned = true;
            state.ref = next_ref_++;
        }
        return state.ref;
    }

    void write_collection(const Plist& v, uint64_t ref) {
        offsets_[size_t(ref)] = out_.size();
        std::vector<uint64_t> child_refs;  // refs of nested collections, in value order
        auto child_ref = [&](const Plist& item) {
            if (!is_collection(item)) return assign(state_of(item));
            child_refs.push_back(next_ref_++);
            return child_refs.back();
        };
        if (const auto* items = v.as_array()) {
            put_type_and_size(0xa0, items->size());
            for (const auto& item : *items) put_ref(child_ref(item), ref_size_);
            size_t next_child = 0;
            for (const auto& item : *items) {
                if (is_collection(item)) write_collection(item, child_refs[next_child++]);
                else write_value(item, state_of(item));
            }
            return;
        }
        const auto& entries = *v.as_dictionary();
        put_type_and_size(0xd0, entries.size());
        for (const auto& [key, item] : entries) put_ref(assign(strings_[string_key(key)]), ref_size_);
        for (const auto& [key, item] : entries) put_ref(child_ref(item), ref_size_);
        for (const auto& [key, item] : entries) {
            State& state = strings_[string_key(key)];
            if (!state.written) write_string(key, state);
        }
        size_t next_child = 0;
        for (const auto& [key, item] : entries) {
            if (is_collection(item)) write_collection(item, child_refs[next_child++]);
            else write_value(item, state_of(item));
        }
    }

    void write_string(const std::string& raw, State& state) {
        state.written = true;
        offsets_[size_t(state.ref)] = out_.size();
        std::string_view text = string_key(raw);
        bool ascii = std::all_of(text.begin(), text.end(), [](char c) { return uint8_t(c) < 0x80; });
        if (ascii) {
            put_type_and_size(0x50, text.size());
            out_.insert(out_.end(), text.begin(), text.end());
            return;
        }
        std::vector<uint16_t> units;
        units.reserve(text.size());
        size_t pos = 0;
        while (pos < text.size()) {
            uint32_t cp = *next_utf8(text, pos);
            if (cp >= 0x10000) {
                cp -= 0x10000;
                units.push_back(uint16_t(0xD800 + (cp >> 10)));
                units.push_back(uint16_t(0xDC00 + (cp & 0x3FF)));
            } else {
                units.push_back(uint16_t(cp));
            }
        }
        put_type_and_size(0x60, units.size());
        for (uint16_t unit : units) put_be16(out_, unit);
    }

    void write_value(const Plist& v, State& state) {
        if (state.written) return;
        state.written = true;
        offsets_[size_t(state.ref)] = out_.size();
        switch (v.type()) {
            case Plist::Type::Bool:
                out_.push_back(*v.as_bool() ? 0x09 : 0x08);
                break;
            case Plist::Type::Data: {
                const Bytes& data = *v.as_data();
                put_type_and_size(0x40, data.size());
                out_.insert(out_.end(), data.begin(), data.end());
                break;
            }
            case Plist::Type::Date: {
                double secs = date_seconds_from_nanos(date_nanos(*v.as_date()));
                uint64_t bits;
                std::memcpy(&bits, &secs, sizeof bits);
                out_.push_back(0x33);
                put_be64(out_, bits);
                break;
            }
            case Plist::Type::Integer: {
                int64_t i = *v.as_integer();
                if (i >= 0 && i <= 0xff) {
                    out_.insert(out_.end(), {0x10, uint8_t(i)});
                } else if (i >= 0 && i <= 0xffff) {
                    out_.push_back(0x11);
                    put_be16(out_, uint16_t(i));
                } else if (i >= 0 && i <= 0xffffffffLL) {
                    out_.push_back(0x12);
                    put_be32(out_, uint32_t(i));
                } else {
                    out_.push_back(0x13);
                    put_be64(out_, uint64_t(i));
                }
                break;
            }
            case Plist::Type::Real: {
                double d = *v.as_real();
                uint64_t bits;
                std::memcpy(&bits, &d, sizeof bits);
                out_.push_back(0x23);
                put_be64(out_, bits);
                break;
            }
            case Plist::Type::String:
                state.written = false;
                write_string(*v.as_string(), state);
                return;
            case Plist::Type::Uid: {
                uint64_t u = uid_value(v);
                if (u <= 0xff) {
                    out_.insert(out_.end(), {0x80, uint8_t(u)});
                } else if (u <= 0xffff) {
                    out_.push_back(0x81);
                    put_be16(out_, uint16_t(u));
                } else if (u <= 0xffffffff) {
                    out_.push_back(0x83);
                    put_be32(out_, uint32_t(u));
                } else {
                    out_.push_back(0x87);
                    put_be64(out_, u);
                }
                break;
            }
            default:
                break;
        }
    }

    Bytes out_;
    std::unordered_map<std::string_view, State> strings_;
    std::unordered_map<std::string_view, State> datas_;
    std::unordered_map<std::string, State> scalars_;
    std::deque<std::string> owned_;  // lossy copies of invalid UTF-8 strings
    uint64_t collections_ = 0;
    uint64_t num_objects_ = 0;
    uint64_t next_ref_ = 0;
    uint8_t ref_size_ = 1;
    std::vector<uint64_t> offsets_;
};

}  // namespace

// ---------------------------------------------------------------------------
// Plist

Plist::Type Plist::type() const {
    switch (value_.index()) {
        case 0: return Type::Bool;
        case 1: return Type::Integer;
        case 2: return Type::Real;
        case 3: return Type::String;
        case 4: return Type::Data;
        case 5: return Type::Date;
        case 6: return Type::Array;
        case 7: return Type::Dictionary;
        default: return Type::Uid;
    }
}

std::optional<bool> Plist::as_bool() const {
    if (auto* v = std::get_if<bool>(&value_)) return *v;
    return std::nullopt;
}

std::optional<int64_t> Plist::as_integer() const {
    if (auto* v = std::get_if<int64_t>(&value_)) return *v;
    return std::nullopt;
}

std::optional<uint64_t> Plist::as_unsigned() const {
    if (auto* v = std::get_if<int64_t>(&value_); v && *v >= 0) return uint64_t(*v);
    return std::nullopt;
}

std::optional<double> Plist::as_real() const {
    if (auto* v = std::get_if<double>(&value_)) return *v;
    if (auto* v = std::get_if<int64_t>(&value_)) return double(*v);
    return std::nullopt;
}

const std::string* Plist::as_string() const { return std::get_if<std::string>(&value_); }
const Bytes* Plist::as_data() const { return std::get_if<Bytes>(&value_); }

std::optional<Plist::Date> Plist::as_date() const {
    if (auto* v = std::get_if<Date>(&value_)) return *v;
    return std::nullopt;
}

const Plist::Array* Plist::as_array() const { return std::get_if<Array>(&value_); }
Plist::Array* Plist::as_array() { return std::get_if<Array>(&value_); }
const Plist::Dictionary* Plist::as_dictionary() const { return std::get_if<Dictionary>(&value_); }
Plist::Dictionary* Plist::as_dictionary() { return std::get_if<Dictionary>(&value_); }

const Plist* Plist::get(std::string_view key) const {
    const Dictionary* dict = as_dictionary();
    if (!dict) return nullptr;
    for (const auto& [k, v] : *dict) {
        if (k == key) return &v;
    }
    return nullptr;
}

Plist* Plist::get(std::string_view key) {
    return const_cast<Plist*>(static_cast<const Plist*>(this)->get(key));
}

void Plist::set(std::string key, Plist value) {
    Dictionary* dict = as_dictionary();
    if (!dict) {
        value_ = Dictionary{};
        dict = as_dictionary();
    }
    for (auto& [k, v] : *dict) {
        if (k == key) {
            v = std::move(value);  // IndexMap::insert keeps the original position
            return;
        }
    }
    dict->emplace_back(std::move(key), std::move(value));
}

bool Plist::remove(std::string_view key) {
    Dictionary* dict = as_dictionary();
    if (!dict) return false;
    for (size_t i = 0; i < dict->size(); ++i) {
        if ((*dict)[i].first == key) {
            // plist::Dictionary::remove is IndexMap::swap_remove: the last entry
            // takes the removed entry's position.
            if (i + 1 != dict->size()) (*dict)[i] = std::move(dict->back());
            dict->pop_back();
            return true;
        }
    }
    return false;
}

std::string Plist::string_or_int(std::string_view key) const {
    const Plist* value = get(key);
    if (!value) return "";
    if (const std::string* text = value->as_string()) return *text;
    if (auto integer = value->as_integer()) return std::to_string(*integer);
    return "";
}

Plist Plist::parse(BytesView data) {
    // stream::Reader probes 8 magic bytes first (read_exact fails on shorter input).
    if (data.size() < 8) {
        fail_at("Io(Error { kind: UnexpectedEof, message: \"failed to fill whole buffer\" })", 0);
    }
    if (std::memcmp(data.data(), "bplist00", 8) == 0) return parse_binary(data);
    return parse_xml(data);
}

Plist Plist::parse_xml(BytesView data) { return parse_xml_document(data); }

Plist Plist::parse_binary(BytesView data) { return BinaryReader(data).read(); }

Bytes Plist::to_xml() const {
    std::string text = XmlWriter().write(*this);
    return Bytes(text.begin(), text.end());
}

Bytes Plist::to_binary() const { return BinaryWriter().write(*this); }

namespace {

Plist from_json_value(const Json& json, size_t depth) {
    if (depth > kMaxDepth) fail("JSON nesting exceeds the supported plist depth");
    switch (json.type()) {
        // serde_json::Value::Null serializes as a unit, which plist writes as "".
        case Json::Type::Null: return Plist(std::string());
        case Json::Type::Bool: return Plist(*json.as_bool());
        case Json::Type::Int: return Plist(*json.as_i64());
        case Json::Type::UInt: return Plist(*json.as_u64());
        case Json::Type::Double: return Plist(*json.as_f64());
        case Json::Type::String: return Plist(*json.as_string());
        case Json::Type::Array: {
            Plist::Array items;
            items.reserve(json.as_array()->size());
            for (const auto& item : *json.as_array()) items.push_back(from_json_value(item, depth + 1));
            return Plist(std::move(items));
        }
        case Json::Type::Object: {
            // The app's serde_json::Value objects are BTreeMaps (no preserve_order):
            // keys serialize in byte order.
            std::vector<const std::pair<std::string, Json>*> members;
            for (const auto& member : *json.as_object()) members.push_back(&member);
            std::stable_sort(members.begin(), members.end(),
                             [](const auto* a, const auto* b) { return a->first < b->first; });
            Plist::Dictionary dict;
            dict.reserve(members.size());
            // Json object keys are unique, so no duplicate handling is needed.
            for (const auto* member : members) dict.emplace_back(member->first, from_json_value(member->second, depth + 1));
            return Plist(std::move(dict));
        }
    }
    return Plist();
}

}  // namespace

Plist Plist::from_json(const Json& json) { return from_json_value(json, 0); }

Json Plist::to_json() const {
    switch (type()) {
        case Type::Bool: return Json(std::get<bool>(value_));
        case Type::Integer: return Json(std::get<int64_t>(value_));
        case Type::Real: return Json(std::get<double>(value_));
        case Type::String: return Json(std::get<std::string>(value_));
        case Type::Data: {
            std::string text;
            const Bytes& data = std::get<Bytes>(value_);
            base64_append(text, data.data(), data.size());
            return Json(std::move(text));
        }
        case Type::Date: return Json(format_date(std::get<Date>(value_)));
        case Type::Array: {
            Json::Array items;
            for (const auto& item : std::get<Array>(value_)) items.push_back(item.to_json());
            return Json(std::move(items));
        }
        case Type::Dictionary: {
            Json::Object members;
            for (const auto& [key, item] : std::get<Dictionary>(value_)) members.emplace_back(key, item.to_json());
            return Json(std::move(members));
        }
        case Type::Uid: return Json(std::get<Uid>(value_).value);
    }
    return Json();
}

bool Plist::operator==(const Plist& other) const {
    if (type() != other.type()) return false;
    switch (type()) {
        case Type::Bool: return std::get<bool>(value_) == std::get<bool>(other.value_);
        case Type::Integer: return std::get<int64_t>(value_) == std::get<int64_t>(other.value_);
        case Type::Real: return std::get<double>(value_) == std::get<double>(other.value_);
        case Type::String: return std::get<std::string>(value_) == std::get<std::string>(other.value_);
        case Type::Data: return std::get<Bytes>(value_) == std::get<Bytes>(other.value_);
        case Type::Date:
            return std::get<Date>(value_).seconds_since_2001 == std::get<Date>(other.value_).seconds_since_2001;
        case Type::Uid: return std::get<Uid>(value_).value == std::get<Uid>(other.value_).value;
        case Type::Array: return std::get<Array>(value_) == std::get<Array>(other.value_);
        case Type::Dictionary: {
            // IndexMap equality ignores order.
            const auto& a = std::get<Dictionary>(value_);
            const auto& b = std::get<Dictionary>(other.value_);
            if (a.size() != b.size()) return false;
            for (const auto& [key, value] : a) {
                const Plist* match = other.get(key);
                if (!match || !(*match == value)) return false;
            }
            return true;
        }
    }
    return false;
}

}  // namespace ipa
