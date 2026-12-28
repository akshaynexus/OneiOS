// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Wall-clock time and date formats (time crate subset).
#pragma once

#include <cstdint>
#include <optional>
#include <string>
#include <string_view>

namespace ipa::timeutil {

struct Timestamp {
    int64_t seconds = 0;  // Unix seconds (UTC)
    int32_t nanos = 0;    // 0..999'999'999
    bool operator<(const Timestamp& o) const { return seconds < o.seconds || (seconds == o.seconds && nanos < o.nanos); }
    bool operator==(const Timestamp& o) const { return seconds == o.seconds && nanos == o.nanos; }
};

Timestamp now();
int64_t now_unix();
int64_t now_millis();
// Monotonic milliseconds for elapsed-time measurement.
int64_t monotonic_millis();

// Civil date helpers (proleptic Gregorian, UTC).
struct Civil { int year; int month; int day; int hour; int minute; int second; };
Civil to_civil(int64_t unix_seconds);
int64_t from_civil(const Civil& civil);

// RFC 3339 / ISO 8601 with optional fraction and offset ("Z" or +hh:mm).
std::optional<Timestamp> parse_rfc3339(std::string_view text);
// "2026-12-17T09:36:14Z" (fraction_digits=0) or with up to 9 fraction digits
// (trailing zeros trimmed when `trim`), offset in minutes east of UTC.
std::string format_rfc3339(Timestamp timestamp, int fraction_digits = 0, int offset_minutes = 0,
                           bool trim = false);

// HTTP dates: RFC 1123 ("Sun, 06 Nov 1994 08:49:37 GMT"), RFC 850 and asctime,
// and RFC 2822 with numeric offsets.
std::optional<int64_t> parse_http_date(std::string_view text);
std::string format_http_date(int64_t unix_seconds);  // RFC 1123 GMT

}  // namespace ipa::timeutil
