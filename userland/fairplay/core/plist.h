// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Apple property lists (XML and binary), plist crate equivalent.
#pragma once

#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <variant>
#include <vector>

#include "core/bytes.h"
#include "core/json.h"

namespace ipa {

class Plist {
public:
    enum class Type { Bool, Integer, Real, String, Data, Date, Array, Dictionary, Uid };
    using Array = std::vector<Plist>;
    // Insertion-ordered; keys unique.
    using Dictionary = std::vector<std::pair<std::string, Plist>>;
    struct Date { double seconds_since_2001 = 0; };  // Apple reference date
    struct Uid { uint64_t value = 0; };

    Plist() : value_(std::string()) {}
    Plist(bool value) : value_(value) {}
    Plist(int value) : value_(int64_t(value)) {}
    Plist(int64_t value) : value_(value) {}
    Plist(uint64_t value) : value_(int64_t(value)) {}
    Plist(double value) : value_(value) {}
    Plist(const char* value) : value_(std::string(value)) {}
    Plist(std::string value) : value_(std::move(value)) {}
    Plist(Bytes value) : value_(std::move(value)) {}
    Plist(Date value) : value_(value) {}
    Plist(Array value) : value_(std::move(value)) {}
    Plist(Dictionary value) : value_(std::move(value)) {}
    Plist(Uid value) : value_(value) {}

    static Plist dictionary() { return Plist(Dictionary{}); }

    Type type() const;
    std::optional<bool> as_bool() const;
    std::optional<int64_t> as_integer() const;  // Integer only
    std::optional<uint64_t> as_unsigned() const;  // Integer >= 0
    std::optional<double> as_real() const;  // Real or Integer
    const std::string* as_string() const;
    const Bytes* as_data() const;
    std::optional<Date> as_date() const;
    const Array* as_array() const;
    Array* as_array();
    const Dictionary* as_dictionary() const;
    Dictionary* as_dictionary();

    // Dictionary access; nullptr when absent or not a dictionary.
    const Plist* get(std::string_view key) const;
    Plist* get(std::string_view key);
    void set(std::string key, Plist value);
    bool remove(std::string_view key);
    // String value of key or "" (accepts integers by formatting them, like the
    // Store's string-or-int fields).
    std::string string_or_int(std::string_view key) const;

    // Parsing auto-detects "bplist00" binary or XML. Throws ipa::Error on malformed data.
    static Plist parse(BytesView data);
    static Plist parse_xml(BytesView data);
    static Plist parse_binary(BytesView data);

    // XML serialization matching the plist crate's to_writer_xml output:
    // <?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
    // "http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n<plist version="1.0">\n<dict>\n\t<key>..
    // (tab indentation, data as base64 wrapped like the plist crate, dates ISO 8601 Z).
    Bytes to_xml() const;
    // Binary plist (bplist00) serialization.
    Bytes to_binary() const;

    // JSON bridge (serde_json::Value <-> plist::Value as used by ipatool-rs):
    // objects->dictionaries, arrays->arrays, strings->strings, bool->bool,
    // integers->integers, floats->reals; null is rejected by from_json.
    static Plist from_json(const Json& json);
    // data -> base64 string, date -> RFC 3339 string.
    Json to_json() const;

    bool operator==(const Plist& other) const;

private:
    std::variant<bool, int64_t, double, std::string, Bytes, Date, Array, Dictionary, Uid> value_;
};

}  // namespace ipa
