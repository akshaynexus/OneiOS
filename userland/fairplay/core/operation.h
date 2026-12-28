// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Scoped progress and cooperative cancellation (port of application/operation.rs).
//
// An Operation is bound to the executing worker thread with Operation::run().
// Library code calls ipa::op::check() at safe boundaries; it throws an Error with
// ErrorKind::Cancelled once the front end cancels.
#pragma once

#include <atomic>
#include <chrono>
#include <cstdint>
#include <functional>
#include <memory>
#include <mutex>
#include <optional>
#include <string>
#include <vector>

#include "core/error.h"

namespace ipa::op {

enum class Stage {
    Preparing,
    Authenticating,
    Metadata,
    Licensing,
    Downloading,
    Processing,
    Verifying,
    Publishing,
    Inspecting,
    Collecting,
    Recovering,
    RecoveringOracle,
    ValidatingModel,
    BuildingModel,
    Decrypting,
};

// Rust Debug name ("Preparing", ...) used as the JSON "stage" value.
const char* stage_name(Stage stage);
// Human label (Stage::label()).
const char* stage_label(Stage stage);

struct Progress {
    Stage stage;
    uint64_t completed = 0;
    std::optional<uint64_t> total;
};

using Observer = std::function<void(const Progress&)>;

class Operation {
public:
    explicit Operation(Observer observer = {});

    void cancel();
    bool is_cancelled() const;
    // Throws Cancelled when cancelled.
    void check() const;
    void report(const Progress& progress) const;

    // Binds this operation to the current thread for the duration of `work`
    // (restoring the previous binding afterwards, also on exceptions).
    template <typename F>
    decltype(auto) run(F&& work);

    // Called (once, from the cancelling thread) when cancel() is invoked, so
    // blocking network reads can be aborted. Returns a token for removal.
    uint64_t add_cancel_hook(std::function<void()> hook);
    void remove_cancel_hook(uint64_t token);

    std::optional<std::string> transfer_identity() const;
    // Returns a copy sharing cancellation/observer with a transfer identity.
    std::shared_ptr<Operation> with_transfer_identity(std::string identity) const;

    struct Shared;
    explicit Operation(std::shared_ptr<Shared> shared, std::optional<std::string> identity);
    const std::shared_ptr<Shared>& shared() const { return shared_; }

private:
    std::shared_ptr<Shared> shared_;
    std::optional<std::string> transfer_identity_;
};

// Thread binding (used by Operation::run and publish()).
class Scope {
public:
    explicit Scope(std::shared_ptr<const Operation> operation);
    ~Scope();
    Scope(const Scope&) = delete;
    Scope& operator=(const Scope&) = delete;

private:
    std::shared_ptr<const Operation> previous_;
};

std::shared_ptr<const Operation> current();
bool is_active();
void check();
bool is_cancelled();
void progress(Stage stage, uint64_t completed, std::optional<uint64_t> total);
// check() then progress(stage, 0, none).
void stage(Stage stage);
// Sleeps up to `duration`, waking early (without throwing) on cancellation.
void sleep(std::chrono::milliseconds duration);
std::optional<std::string> transfer_identity();
bool is_cancellation(const Error& error);
[[noreturn]] void throw_cancelled();

// Run a short publication transaction without the current operation bound,
// so it cannot be interrupted midway (operation::publish).
template <typename F>
decltype(auto) publish(F&& work) {
    check();
    progress(Stage::Publishing, 0, std::nullopt);
    Scope scope(nullptr);
    return work();
}

template <typename F>
decltype(auto) Operation::run(F&& work) {
    check();
    Scope scope(std::make_shared<const Operation>(*this));
    return work();
}

}  // namespace ipa::op
