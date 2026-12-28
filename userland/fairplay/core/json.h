// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// JSON value with insertion-ordered objects (serde_json::Value equivalent).
#pragma once

#include <cstdint>
#include <initializer_list>
#include <map>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <variant>
#include <vector>

namespace ipa {

class Json {
public:
    enum class Type { Null, Bool, Int, UInt, Double, String, Array, Object };
    using Array = std::vector<Json>;
    // Insertion-ordered; keys are unique (set() replaces in place).
    using Object = std::vector<std::pair<std::string, Json>>;

    Json() = default;  // null
    Json(std::nullptr_t) {}
    Json(bool value) : value_(value) {}
    Json(int value) : value_(int64_t(value)) {}
    Json(long value) : value_(int64_t(value)) {}
    Json(long long value) : value_(int64_t(value)) {}
    Json(unsigned value) : value_(uint64_t(value)) {}
    Json(unsigned long value) : value_(uint64_t(value)) {}
    Json(unsigned long long value) : value_(uint64_t(value)) {}
    Json(double value) : value_(value) {}
    Json(const char* value) : value_(std::string(value)) {}
    Json(std::string value) : value_(std::move(value)) {}
    Json(std::string_view value) : value_(std::string(value)) {}
    Json(Array value) : value_(std::move(value)) {}
    Json(Object value) : value_(std::move(value)) {}

    static Json array(std::initializer_list<Json> items = {}) { return Json(Array(items)); }
    // object({{"a", 1}, {"b", "x"}})
    static Json object(std::initializer_list<std::pair<std::string, Json>> items = {});

    Type type() const;
    bool is_null() const { return type() == Type::Null; }
    bool is_bool() const { return type() == Type::Bool; }
    bool is_number() const;
    bool is_integer() const { return type() == Type::Int || type() == Type::UInt; }
    bool is_string() const { return type() == Type::String; }
    bool is_array() const { return type() == Type::Array; }
    bool is_object() const { return type() == Type::Object; }

    // Typed accessors; nullopt when the type does not match (serde_json as_*).
    std::optional<bool> as_bool() const;
    std::optional<int64_t> as_i64() const;   // Int, or UInt <= INT64_MAX
    std::optional<uint64_t> as_u64() const;  // UInt, or Int >= 0
    std::optional<double> as_f64() const;    // any number
    const std::string* as_string() const;
    const Array* as_array() const;
    Array* as_array();
    const Object* as_object() const;
    Object* as_object();

    // Convenience with defaults.
    std::string str(std::string_view fallback = "") const;
    int64_t i64(int64_t fallback = 0) const;
    bool boolean(bool fallback = false) const;

    // Object access. get() returns nullptr when absent or not an object.
    const Json* get(std::string_view key) const;
    Json* get(std::string_view key);
    // Returns a null Json when absent (like serde_json's Index).
    const Json& operator[](std::string_view key) const;
    // Inserts null when absent (converts null to object).
    Json& operator[](std::string_view key);
    void set(std::string key, Json value);
    bool remove(std::string_view key);
    bool contains(std::string_view key) const { return get(key) != nullptr; }

    // Array access.
    const Json& operator[](size_t index) const;
    void push(Json value);
    size_t size() const;  // array/object length, else 0

    // Sort object keys recursively (serde_json sort_all_objects).
    void sort_all_objects();

    // Serialization. Compact form matches serde_json::to_string.
    std::string dump() const;
    std::string dump_pretty(int indent = 2) const;  // serde_json::to_string_pretty
    // Throws ipa::Error("invalid JSON: ...") on malformed input. Rejects trailing data.
    static Json parse(std::string_view text);

    bool operator==(const Json& other) const;

private:
    std::variant<std::monostate, bool, int64_t, uint64_t, double, std::string, Array, Object> value_;
};

// Escapes a string as a JSON string literal (with quotes).
std::string json_quote(std::string_view text);

}  // namespace ipa
