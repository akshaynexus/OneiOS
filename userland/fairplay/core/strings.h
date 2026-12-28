// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Small string utilities.
#pragma once

#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace ipa::str {

std::string_view trim(std::string_view text);  // ASCII whitespace
std::string lower(std::string_view text);      // ASCII
std::string upper(std::string_view text);      // ASCII
bool iequals(std::string_view a, std::string_view b);  // ASCII case-insensitive
bool icontains(std::string_view haystack, std::string_view needle);
bool contains(std::string_view haystack, std::string_view needle);
bool istarts_with(std::string_view text, std::string_view prefix);
std::vector<std::string> split(std::string_view text, char separator);
// splitn semantics: at most `limit` parts, the last holding the rest.
std::vector<std::string> splitn(std::string_view text, char separator, size_t limit);
std::string join(const std::vector<std::string>& parts, std::string_view separator);
std::string replace_all(std::string_view text, std::string_view from, std::string_view to);
// Parse integers strictly (whole string, optional leading '-'/'+' for signed).
std::optional<int64_t> parse_i64(std::string_view text);
std::optional<uint64_t> parse_u64(std::string_view text);
// Lossy UTF-8 (String::from_utf8_lossy): invalid sequences -> U+FFFD.
std::string utf8_lossy(std::string_view bytes);
bool is_valid_utf8(std::string_view bytes);
bool all_digits(std::string_view text);  // non-empty ASCII digits

}  // namespace ipa::str
