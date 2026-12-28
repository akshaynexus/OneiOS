// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Lightweight, zero-locale string formatting with compile-time placeholder checking.
// Replaces <format> in production engine code to avoid pulling libc++ std::locale,
// money/time facets, grapheme tables, and long-double tables into libipaengine.so.
#pragma once

#include <array>
#include <cstddef>
#include <cstdint>
#include <span>
#include <string>
#include <string_view>
#include <type_traits>

namespace ipa {
namespace fmt_detail {

struct FmtArg {
    enum class Kind : uint8_t { String, Char, Bool, Signed, Unsigned, Double };

    Kind kind;
    union {
        std::string_view s;
        char c;
        bool b;
        int64_t i;
        uint64_t u;
        double d;
    };

    FmtArg(std::string_view v) noexcept : kind(Kind::String), s(v) {}
    FmtArg(const std::string& v) noexcept : kind(Kind::String), s(v) {}
    FmtArg(const char* v) noexcept : kind(Kind::String), s(v ? std::string_view(v) : std::string_view("(null)")) {}
    FmtArg(char v) noexcept : kind(Kind::Char), c(v) {}
    FmtArg(bool v) noexcept : kind(Kind::Bool), b(v) {}

    template <typename T>
        requires(std::is_integral_v<T> && std::is_signed_v<T> && !std::is_same_v<std::remove_cv_t<T>, char>)
    FmtArg(T v) noexcept : kind(Kind::Signed), i(int64_t(v)) {}

    template <typename T>
        requires(std::is_integral_v<T> && std::is_unsigned_v<T> && !std::is_same_v<std::remove_cv_t<T>, bool> &&
                 !std::is_same_v<std::remove_cv_t<T>, char>)
    FmtArg(T v) noexcept : kind(Kind::Unsigned), u(uint64_t(v)) {}

    template <typename T>
        requires std::is_floating_point_v<T>
    FmtArg(T v) noexcept : kind(Kind::Double), d(double(v)) {}
};

constexpr void validate_format_string(std::string_view pattern, size_t expected_args) {
    size_t count = 0;
    size_t i = 0;
    while (i < pattern.size()) {
        char ch = pattern[i];
        if (ch == '{') {
            if (i + 1 < pattern.size() && pattern[i + 1] == '{') {
                i += 2;
                continue;
            }
            ++i;
            if (i < pattern.size() && pattern[i] == ':') {
                ++i;
                if (i < pattern.size() && pattern[i] == '#') ++i;
                if (i < pattern.size() && pattern[i] == '0') ++i;
                while (i < pattern.size() && pattern[i] >= '0' && pattern[i] <= '9') ++i;
                if (i < pattern.size() && pattern[i] == '.') {
                    ++i;
                    if (i >= pattern.size() || pattern[i] < '0' || pattern[i] > '9')
                        throw "invalid format precision";
                    while (i < pattern.size() && pattern[i] >= '0' && pattern[i] <= '9') ++i;
                }
                if (i < pattern.size() &&
                    (pattern[i] == 'x' || pattern[i] == 'X' || pattern[i] == 'd' || pattern[i] == 'f')) {
                    ++i;
                }
            }
            if (i >= pattern.size() || pattern[i] != '}') throw "invalid format specifier";
            ++i;
            ++count;
        } else if (ch == '}') {
            if (i + 1 < pattern.size() && pattern[i + 1] == '}') {
                i += 2;
                continue;
            }
            throw "unmatched '}' in format string";
        } else {
            ++i;
        }
    }
    if (count != expected_args) throw "format argument count mismatch";
}

std::string fmt_v(std::string_view pattern, std::span<const FmtArg> args);

}  // namespace fmt_detail

template <typename... Args>
struct FormatString {
    std::string_view value;

    template <size_t N>
    consteval FormatString(const char (&s)[N]) : value(s, N - 1) {
        fmt_detail::validate_format_string(value, sizeof...(Args));
    }
};

template <typename... Args>
using FormatStr = FormatString<std::type_identity_t<Args>...>;

template <typename... Args>
std::string fmt(FormatStr<Args...> pattern, const Args&... args) {
    if constexpr (sizeof...(Args) == 0) {
        return fmt_detail::fmt_v(pattern.value, {});
    } else {
        std::array<fmt_detail::FmtArg, sizeof...(Args)> packed{fmt_detail::FmtArg(args)...};
        return fmt_detail::fmt_v(pattern.value, packed);
    }
}

// Shortest round-trip decimal decomposition of a finite positive double via
// std::to_chars(..., chars_format::scientific) with zero heap allocation.
struct DecimalParts {
    char digits[24]{};
    size_t count = 0;
    int exponent = 0;  // value = (digits[0] . digits[1..]) * 10^exponent
};

DecimalParts decompose_double(double positive_finite);

}  // namespace ipa
