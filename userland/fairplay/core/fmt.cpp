// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "core/fmt.h"

#include <charconv>
#include <cmath>
#include <cstdio>

namespace ipa::fmt_detail {
namespace {

struct Spec {
    bool alt = false;
    bool zero_pad = false;
    int width = 0;
    int precision = -1;
    char type = 0;
};

Spec parse_spec(std::string_view text) {
    Spec spec;
    size_t i = 0;
    if (i < text.size() && text[i] == '#') {
        spec.alt = true;
        ++i;
    }
    if (i < text.size() && text[i] == '0') {
        spec.zero_pad = true;
        ++i;
    }
    while (i < text.size() && text[i] >= '0' && text[i] <= '9') {
        spec.width = spec.width * 10 + (text[i] - '0');
        ++i;
    }
    if (i < text.size() && text[i] == '.') {
        ++i;
        spec.precision = 0;
        while (i < text.size() && text[i] >= '0' && text[i] <= '9') {
            spec.precision = spec.precision * 10 + (text[i] - '0');
            ++i;
        }
    }
    if (i < text.size()) spec.type = text[i];
    return spec;
}

void format_uint(std::string& out, uint64_t value, bool negative, const Spec& spec) {
    int base = (spec.type == 'x' || spec.type == 'X') ? 16 : 10;
    const char* digits = spec.type == 'X' ? "0123456789ABCDEF" : "0123456789abcdef";
    char buf[32];
    size_t len = 0;
    do {
        buf[len++] = digits[value % uint64_t(base)];
        value /= uint64_t(base);
    } while (value != 0);

    char prefix[4];
    size_t prefix_len = 0;
    if (negative) prefix[prefix_len++] = '-';
    if (spec.alt && base == 16) {
        prefix[prefix_len++] = '0';
        prefix[prefix_len++] = spec.type;
    }

    size_t total = prefix_len + len;
    size_t pad = spec.width > 0 && size_t(spec.width) > total ? size_t(spec.width) - total : 0;
    if (pad > 0 && !spec.zero_pad) out.append(pad, ' ');
    out.append(prefix, prefix_len);
    if (pad > 0 && spec.zero_pad) out.append(pad, '0');
    while (len > 0) out.push_back(buf[--len]);
}

void format_double(std::string& out, double value, const Spec& spec) {
    if (spec.type == 'f') {
        int prec = spec.precision >= 0 ? spec.precision : 6;
        char buf[64];
        int n = std::snprintf(buf, sizeof buf, "%.*f", prec, value);
        if (n > 0) {
            if (size_t(n) < sizeof buf) {
                out.append(buf, size_t(n));
            } else {
                std::string dynamic(size_t(n), '\0');
                std::snprintf(dynamic.data(), dynamic.size() + 1, "%.*f", prec, value);
                out.append(dynamic);
            }
            return;
        }
    }
    char buf[64];
    auto [end, ec] = std::to_chars(buf, buf + sizeof buf, value);
    if (ec == std::errc()) {
        out.append(buf, size_t(end - buf));
    } else {
        int n = std::snprintf(buf, sizeof buf, "%.17g", value);
        if (n > 0) out.append(buf, std::min(size_t(n), sizeof buf - 1));
    }
}

void append_arg(std::string& out, const FmtArg& arg, const Spec& spec) {
    switch (arg.kind) {
        case FmtArg::Kind::String: out.append(arg.s); break;
        case FmtArg::Kind::Char: out.push_back(arg.c); break;
        case FmtArg::Kind::Bool: out.append(arg.b ? "true" : "false"); break;
        case FmtArg::Kind::Signed: {
            bool neg = arg.i < 0;
            uint64_t mag = neg ? uint64_t(0) - uint64_t(arg.i) : uint64_t(arg.i);
            format_uint(out, mag, neg, spec);
            break;
        }
        case FmtArg::Kind::Unsigned: format_uint(out, arg.u, false, spec); break;
        case FmtArg::Kind::Double: format_double(out, arg.d, spec); break;
    }
}

}  // namespace

std::string fmt_v(std::string_view pattern, std::span<const FmtArg> args) {
    std::string out;
    out.reserve(pattern.size() + args.size() * 16);
    size_t arg_index = 0;
    size_t i = 0;
    while (i < pattern.size()) {
        char ch = pattern[i];
        if (ch == '{') {
            if (i + 1 < pattern.size() && pattern[i + 1] == '{') {
                out.push_back('{');
                i += 2;
                continue;
            }
            size_t close = pattern.find('}', i + 1);
            if (close == std::string_view::npos) break;
            std::string_view inside = pattern.substr(i + 1, close - (i + 1));
            Spec spec;
            if (!inside.empty() && inside[0] == ':') spec = parse_spec(inside.substr(1));
            if (arg_index < args.size()) append_arg(out, args[arg_index++], spec);
            i = close + 1;
        } else if (ch == '}' && i + 1 < pattern.size() && pattern[i + 1] == '}') {
            out.push_back('}');
            i += 2;
        } else {
            size_t next = pattern.find_first_of("{}", i);
            if (next == std::string_view::npos) {
                out.append(pattern.substr(i));
                break;
            }
            out.append(pattern.substr(i, next - i));
            i = next;
        }
    }
    return out;
}

}  // namespace ipa::fmt_detail

namespace ipa {

DecimalParts decompose_double(double positive_finite) {
    DecimalParts out;
    char buf[64];
    auto [end, ec] = std::to_chars(buf, buf + sizeof buf, positive_finite, std::chars_format::scientific);
    if (ec != std::errc{} || end == buf) {
        out.digits[0] = '0';
        out.count = 1;
        return out;
    }
    std::string_view text(buf, size_t(end - buf));
    size_t e = text.find_first_of("eE");
    std::string_view mantissa = e == std::string_view::npos ? text : text.substr(0, e);
    if (e != std::string_view::npos) {
        std::string_view exp_sv = text.substr(e + 1);
        if (!exp_sv.empty() && exp_sv[0] == '+') exp_sv.remove_prefix(1);
        std::from_chars(exp_sv.data(), exp_sv.data() + exp_sv.size(), out.exponent);
    }
    for (char c : mantissa) {
        if (c != '.' && out.count < sizeof out.digits) out.digits[out.count++] = c;
    }
    if (out.count == 0) {
        out.digits[0] = '0';
        out.count = 1;
        return out;
    }
    while (out.count > 1 && out.digits[out.count - 1] == '0') --out.count;
    return out;
}

}  // namespace ipa
