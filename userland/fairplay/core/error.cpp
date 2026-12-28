// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "core/error.h"

#include <cerrno>
#include <cstring>
#include <new>
#include <system_error>

namespace ipa {

Error::Error(std::string message) {
    chain_.push_back(std::move(message));
    refresh();
}

Error::Error(ErrorKind kind, std::string message) : Error(std::move(message)) { kinds_.insert(kind); }

Error Error::io(std::string message, int err) {
    std::string text = std::move(message);
    const char* reason = std::strerror(err);
    text += ": ";
    text += reason ? reason : "unknown error";
    text += " (os error " + std::to_string(err) + ")";
    Error error(ErrorKind::Io, std::move(text));
    error.os_error_ = err;
    return error;
}

Error& Error::context(std::string message) {
    chain_.insert(chain_.begin(), std::move(message));
    refresh();
    return *this;
}

Error& Error::with(ErrorKind kind) {
    kinds_.insert(kind);
    return *this;
}

Error& Error::set(std::string key, std::string value) {
    fields_[std::move(key)] = std::move(value);
    return *this;
}

std::string Error::field(std::string_view key) const {
    auto it = fields_.find(key);
    return it == fields_.end() ? std::string() : it->second;
}

bool Error::chain_contains(std::string_view needle) const {
    for (const auto& layer : chain_)
        if (layer.find(needle) != std::string::npos) return true;
    return false;
}

bool Error::chain_starts_with(std::string_view prefix) const {
    for (const auto& layer : chain_)
        if (layer.rfind(prefix, 0) == 0) return true;
    return false;
}

bool Error::chain_equals(std::string_view text) const {
    for (const auto& layer : chain_)
        if (layer == text) return true;
    return false;
}

void Error::refresh() {
    full_.clear();
    for (size_t i = 0; i < chain_.size(); ++i) {
        if (i) full_ += ": ";
        full_ += chain_[i];
    }
}

void bail(std::string message) { throw Error(std::move(message)); }

void bail(ErrorKind kind, std::string message) { throw Error(kind, std::move(message)); }

void bail_errno(std::string message) { throw Error::io(std::move(message), errno); }

void bail_errno(std::string message, int err) { throw Error::io(std::move(message), err); }

Error current_error() {
    try {
        throw;
    } catch (const Error& error) {
        return error;
    } catch (const std::bad_alloc&) {
        Error error(ErrorKind::Io, "out of memory");
        error.set_os_error(ENOMEM);
        return error;
    } catch (const std::system_error& error) {
        if (error.code().category() == std::generic_category() ||
            error.code().category() == std::system_category())
            return Error::io(error.what(), error.code().value());
        return Error(error.what());
    } catch (const std::exception& error) {
        return Error(error.what());
    } catch (...) {
        return Error("unknown native exception");
    }
}

}  // namespace ipa
