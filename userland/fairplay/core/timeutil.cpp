// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "core/timeutil.h"

#include <chrono>
#include <cstdio>
#include "core/fmt.h"

#include "core/strings.h"

namespace ipa::timeutil {
namespace {

// Howard Hinnant's days_from_civil / civil_from_days.
int64_t days_from_civil(int64_t y, unsigned m, unsigned d) {
    y -= m <= 2;
    const int64_t era = (y >= 0 ? y : y - 399) / 400;
    const unsigned yoe = unsigned(y - era * 400);
    const unsigned doy = (153 * (m + (m > 2 ? -3 : 9)) + 2) / 5 + d - 1;
    const unsigned doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    return era * 146097 + int64_t(doe) - 719468;
}

void civil_from_days(int64_t z, int& y, int& m, int& d) {
    z += 719468;
    const int64_t era = (z >= 0 ? z : z - 146096) / 146097;
    const unsigned doe = unsigned(z - era * 146097);
    const unsigned yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    const int64_t yy = int64_t(yoe) + era * 400;
    const unsigned doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    const unsigned mp = (5 * doy + 2) / 153;
    d = int(doy - (153 * mp + 2) / 5 + 1);
    m = int(mp < 10 ? mp + 3 : mp - 9);
    y = int(yy + (m <= 2));
}

constexpr const char* kMonths[] = {"Jan", "Feb", "Mar", "Apr", "May", "Jun",
                                   "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"};
constexpr const char* kWeekdays[] = {"Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"};

int month_index(std::string_view name) {
    for (int i = 0; i < 12; ++i)
        if (str::iequals(name.substr(0, 3), kMonths[i]) && name.size() >= 3) return i + 1;
    return 0;
}

bool parse_digits(std::string_view text, size_t pos, size_t count, int& out) {
    if (pos + count > text.size()) return false;
    int value = 0;
    for (size_t i = 0; i < count; ++i) {
        char c = text[pos + i];
        if (c < '0' || c > '9') return false;
        value = value * 10 + (c - '0');
    }
    out = value;
    return true;
}

bool valid_clock(const Civil& c) {
    return c.month >= 1 && c.month <= 12 && c.day >= 1 && c.day <= 31 && c.hour >= 0 && c.hour <= 23 &&
           c.minute >= 0 && c.minute <= 59 && c.second >= 0 && c.second <= 60;
}

// "HH:MM:SS"
bool parse_clock(std::string_view text, Civil& c) {
    if (text.size() != 8 || text[2] != ':' || text[5] != ':') return false;
    return parse_digits(text, 0, 2, c.hour) && parse_digits(text, 3, 2, c.minute) &&
           parse_digits(text, 6, 2, c.second);
}

}  // namespace

Timestamp now() {
    auto since = std::chrono::system_clock::now().time_since_epoch();
    auto nanos = std::chrono::duration_cast<std::chrono::nanoseconds>(since).count();
    Timestamp t;
    t.seconds = nanos / 1'000'000'000;
    t.nanos = int32_t(nanos % 1'000'000'000);
    if (t.nanos < 0) {
        t.nanos += 1'000'000'000;
        t.seconds -= 1;
    }
    return t;
}

int64_t now_unix() { return now().seconds; }

int64_t now_millis() {
    return std::chrono::duration_cast<std::chrono::milliseconds>(
               std::chrono::system_clock::now().time_since_epoch())
        .count();
}

int64_t monotonic_millis() {
    return std::chrono::duration_cast<std::chrono::milliseconds>(
               std::chrono::steady_clock::now().time_since_epoch())
        .count();
}

Civil to_civil(int64_t unix_seconds) {
    int64_t days = unix_seconds / 86400;
    int64_t rem = unix_seconds % 86400;
    if (rem < 0) {
        rem += 86400;
        days -= 1;
    }
    Civil c{};
    civil_from_days(days, c.year, c.month, c.day);
    c.hour = int(rem / 3600);
    c.minute = int(rem / 60 % 60);
    c.second = int(rem % 60);
    return c;
}

int64_t from_civil(const Civil& c) {
    return days_from_civil(c.year, unsigned(c.month), unsigned(c.day)) * 86400 + c.hour * 3600 +
           c.minute * 60 + c.second;
}

std::optional<Timestamp> parse_rfc3339(std::string_view text) {
    text = str::trim(text);
    Civil c{};
    if (text.size() < 19) return std::nullopt;
    if (!parse_digits(text, 0, 4, c.year) || text[4] != '-' || !parse_digits(text, 5, 2, c.month) ||
        text[7] != '-' || !parse_digits(text, 8, 2, c.day))
        return std::nullopt;
    if (text[10] != 'T' && text[10] != 't' && text[10] != ' ') return std::nullopt;
    if (!parse_clock(text.substr(11, 8), c) || !valid_clock(c)) return std::nullopt;
    size_t pos = 19;
    int32_t nanos = 0;
    if (pos < text.size() && text[pos] == '.') {
        ++pos;
        size_t digits = 0;
        int64_t fraction = 0;
        while (pos < text.size() && text[pos] >= '0' && text[pos] <= '9') {
            if (digits < 9) {
                fraction = fraction * 10 + (text[pos] - '0');
                ++digits;
            }
            ++pos;
        }
        if (digits == 0) return std::nullopt;
        for (size_t i = digits; i < 9; ++i) fraction *= 10;
        nanos = int32_t(fraction);
    }
    int offset = 0;
    if (pos >= text.size()) return std::nullopt;
    if (text[pos] == 'Z' || text[pos] == 'z') {
        ++pos;
    } else if (text[pos] == '+' || text[pos] == '-') {
        int sign = text[pos] == '-' ? -1 : 1;
        int hh, mm;
        if (!parse_digits(text, pos + 1, 2, hh) || pos + 3 >= text.size() || text[pos + 3] != ':' ||
            !parse_digits(text, pos + 4, 2, mm))
            return std::nullopt;
        offset = sign * (hh * 60 + mm);
        pos += 6;
    } else {
        return std::nullopt;
    }
    if (pos != text.size()) return std::nullopt;
    if (c.second == 60) c.second = 59;
    Timestamp t;
    t.seconds = from_civil(c) - int64_t(offset) * 60;
    t.nanos = nanos;
    return t;
}

std::string format_rfc3339(Timestamp timestamp, int fraction_digits, int offset_minutes, bool trim) {
    Civil c = to_civil(timestamp.seconds + int64_t(offset_minutes) * 60);
    std::string out = ipa::fmt("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", c.year, c.month, c.day, c.hour,
                                  c.minute, c.second);
    if (fraction_digits > 0) {
        if (fraction_digits > 9) fraction_digits = 9;
        std::string fraction = ipa::fmt("{:09}", timestamp.nanos).substr(0, size_t(fraction_digits));
        if (trim) {
            while (!fraction.empty() && fraction.back() == '0') fraction.pop_back();
        }
        if (!fraction.empty()) out += "." + fraction;
    }
    if (offset_minutes == 0) {
        out += "Z";
    } else {
        int magnitude = offset_minutes < 0 ? -offset_minutes : offset_minutes;
        out += ipa::fmt("{}{:02}:{:02}", offset_minutes < 0 ? '-' : '+', magnitude / 60, magnitude % 60);
    }
    return out;
}

std::optional<int64_t> parse_http_date(std::string_view text) {
    text = str::trim(text);
    // RFC 1123 / RFC 2822: "Sun, 06 Nov 1994 08:49:37 GMT" or "+0000".
    auto comma = text.find(", ");
    if (comma != std::string_view::npos) {
        std::string_view rest = text.substr(comma + 2);
        auto parts = str::split(rest, ' ');
        if (parts.size() >= 4 && parts[0].find('-') == std::string::npos) {
            Civil c{};
            auto day = str::parse_i64(parts[0]);
            auto year = str::parse_i64(parts[2]);
            int month = month_index(parts[1]);
            if (day && year && month && parse_clock(parts[3], c)) {
                c.day = int(*day);
                c.month = month;
                c.year = int(*year);
                if (c.year < 100) c.year += c.year >= 50 ? 1900 : 2000;
                if (!valid_clock(c)) return std::nullopt;
                int64_t offset = 0;
                if (parts.size() >= 5) {
                    const std::string& zone = parts[4];
                    if (zone == "GMT" || zone == "UT" || zone == "UTC" || zone == "Z") {
                        offset = 0;
                    } else if (zone.size() == 5 && (zone[0] == '+' || zone[0] == '-')) {
                        int hh, mm;
                        if (!parse_digits(zone, 1, 2, hh) || !parse_digits(zone, 3, 2, mm)) return std::nullopt;
                        offset = (zone[0] == '-' ? -1 : 1) * (hh * 60 + mm);
                    } else {
                        return std::nullopt;
                    }
                }
                return from_civil(c) - offset * 60;
            }
            return std::nullopt;
        }
        // RFC 850: "Sunday, 06-Nov-94 08:49:37 GMT"
        if (parts.size() >= 2) {
            auto date = str::split(parts[0], '-');
            Civil c{};
            if (date.size() == 3 && parse_clock(parts[1], c)) {
                auto day = str::parse_i64(date[0]);
                auto year = str::parse_i64(date[2]);
                int month = month_index(date[1]);
                if (!day || !year || !month) return std::nullopt;
                c.day = int(*day);
                c.month = month;
                c.year = int(*year);
                if (date[2].size() == 2) c.year += c.year >= 69 ? 1900 : 2000;
                if (!valid_clock(c)) return std::nullopt;
                return from_civil(c);
            }
        }
        return std::nullopt;
    }
    // asctime: "Sun Nov  6 08:49:37 1994"
    std::vector<std::string> parts;
    for (auto& part : str::split(text, ' '))
        if (!part.empty()) parts.push_back(part);
    if (parts.size() == 5) {
        Civil c{};
        int month = month_index(parts[1]);
        auto day = str::parse_i64(parts[2]);
        auto year = str::parse_i64(parts[4]);
        if (month && day && year && parse_clock(parts[3], c)) {
            c.month = month;
            c.day = int(*day);
            c.year = int(*year);
            if (!valid_clock(c)) return std::nullopt;
            return from_civil(c);
        }
    }
    return std::nullopt;
}

std::string format_http_date(int64_t unix_seconds) {
    Civil c = to_civil(unix_seconds);
    int64_t days = unix_seconds >= 0 ? unix_seconds / 86400 : (unix_seconds - 86399) / 86400;
    int weekday = int(((days % 7) + 7) % 7);
    return ipa::fmt("{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT", kWeekdays[weekday], c.day,
                       kMonths[c.month - 1], c.year, c.hour, c.minute, c.second);
}

}  // namespace ipa::timeutil
