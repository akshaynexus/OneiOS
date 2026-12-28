// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// anyhow-style error values: a message chain (outermost context first), typed
// kinds that classifiers test anywhere in the chain, and optional string fields.
#pragma once

#include <exception>
#include <map>
#include <set>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#include "core/fmt.h"

namespace ipa {

// Typed markers that replace Rust's `error.is::<T>()` / `downcast_ref::<T>()`.
// A kind applies to the whole chain: `Error::is(kind)` is true if any layer added it.
enum class ErrorKind {
    Cancelled,                 // application::operation::Cancelled
    AuthCodeRequired,          // store_login::AuthCodeRequired
    PasswordTokenExpired,      // store_purchase::PasswordTokenExpired
    LicenseRequired,           // store_download_product::LicenseRequired
    LicenseAlreadyExists,      // store_purchase::LicenseAlreadyExists
    PaidAppUnsupported,        // store_purchase::PaidAppUnsupported
    SubscriptionRequired,      // store_purchase::SubscriptionRequired
    StorePurchaseError,        // fields: failure_type, customer_message
    StoreDownloadError,        // fields: failure_type, customer_message
    AccountRegionUnavailable,  // fields: country
    AppNotFound,               // catalog::AppNotFound
    AccountChanged,            // application::account::AccountChanged
    AccountNotFound,           // "account not found in keychain"
    CredentialUnlockRequired,  // credentials::CredentialUnlockRequired
    DeviceProvisioningRequired,// adi::DeviceProvisioningRequired; fields: action
    // fairplay_authorization::AuthorizationProblem variants
    AuthorizationMissing,
    AuthorizationInvalid,
    AuthorizationNoMatch,
    AuthorizationAmbiguous,
    AuthorizationExists,
    AuthorizationUnsupported,
    // Transport (reqwest::Error equivalent). fields: network = timeout|eof|reset|broken_pipe|other
    Network,
    // std::io::Error equivalent; os_error() carries errno (EEXIST, EACCES, ENOSPC, ...).
    Io,
};

class Error : public std::exception {
public:
    Error() : Error(std::string("unknown error")) {}
    explicit Error(std::string message);
    Error(ErrorKind kind, std::string message);

    // An I/O failure: "<message>: <strerror(err)>", kind Io, os_error() == err.
    static Error io(std::string message, int err);

    // Add an outer context layer (anyhow's .context()). Returns *this for chaining.
    Error& context(std::string message);
    // Mark the chain with a kind (does not add a message layer).
    Error& with(ErrorKind kind);
    // Attach a string field (e.g. "country", "failure_type").
    Error& set(std::string key, std::string value);

    bool is(ErrorKind kind) const { return kinds_.count(kind) != 0; }
    // Field value or "" when absent.
    std::string field(std::string_view key) const;
    // errno of the innermost I/O failure, or 0.
    int os_error() const { return os_error_; }
    void set_os_error(int err) { os_error_ = err; }

    // Messages, outermost first (anyhow's error.chain()).
    const std::vector<std::string>& chain() const { return chain_; }
    // Outermost message (anyhow's `{}`).
    const std::string& message() const { return chain_.front(); }
    // All layers joined with ": " (anyhow's `{:#}`).
    const std::string& full() const { return full_; }
    // Innermost (root cause) message.
    const std::string& root() const { return chain_.back(); }
    bool chain_contains(std::string_view needle) const;
    bool chain_starts_with(std::string_view prefix) const;
    bool chain_equals(std::string_view text) const;

    const char* what() const noexcept override { return full_.c_str(); }

private:
    void refresh();
    std::vector<std::string> chain_;
    std::set<ErrorKind> kinds_;
    std::map<std::string, std::string, std::less<>> fields_;
    int os_error_ = 0;
    std::string full_;
};

[[noreturn]] void bail(std::string message);
[[noreturn]] void bail(ErrorKind kind, std::string message);

template <typename... Args>
[[noreturn]] void bailf(FormatStr<Args...> pattern, const Args&... args) {
    bail(fmt(pattern, args...));
}

// Throw an Io error built from errno.
[[noreturn]] void bail_errno(std::string message);
[[noreturn]] void bail_errno(std::string message, int err);

// Convert whatever is in flight (std::exception, ipa::Error, unknown) to ipa::Error.
Error current_error();

// Run `f`; on failure add `message` as the outer context and rethrow (anyhow .context()).
template <typename F>
decltype(auto) with_context(std::string_view message, F&& f) {
    try {
        return f();
    } catch (Error& error) {
        error.context(std::string(message));
        throw;
    } catch (...) {
        Error error = current_error();
        error.context(std::string(message));
        throw error;
    }
}

// Like with_context but builds the message lazily (anyhow .with_context()).
template <typename M, typename F>
decltype(auto) with_context_lazy(M&& make_message, F&& f) {
    try {
        return f();
    } catch (Error& error) {
        error.context(std::string(make_message()));
        throw;
    } catch (...) {
        Error error = current_error();
        error.context(std::string(make_message()));
        throw error;
    }
}

// `ensure(condition, message)`: bail when false.
inline void ensure(bool condition, std::string_view message) {
    if (!condition) bail(std::string(message));
}

}  // namespace ipa
