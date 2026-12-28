// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "core/operation.h"

#include <map>
#include <thread>
#include <vector>

namespace ipa::op {

struct Operation::Shared {
    std::atomic<bool> cancelled{false};
    Observer observer;
    std::mutex mutex;  // guards hooks and cancelled_locked
    bool cancelled_locked = false;
    std::map<uint64_t, std::function<void()>> hooks;
    uint64_t next_hook = 1;
    // Held while hooks run so remove_cancel_hook() cannot return while its hook
    // is still executing on the cancelling thread (recursive: a hook may remove
    // itself).
    std::recursive_mutex running;
};

namespace {

thread_local std::shared_ptr<const Operation> t_current;

}  // namespace

const char* stage_name(Stage stage) {
    switch (stage) {
        case Stage::Preparing: return "Preparing";
        case Stage::Authenticating: return "Authenticating";
        case Stage::Metadata: return "Metadata";
        case Stage::Licensing: return "Licensing";
        case Stage::Downloading: return "Downloading";
        case Stage::Processing: return "Processing";
        case Stage::Verifying: return "Verifying";
        case Stage::Publishing: return "Publishing";
        case Stage::Inspecting: return "Inspecting";
        case Stage::Collecting: return "Collecting";
        case Stage::Recovering: return "Recovering";
        case Stage::RecoveringOracle: return "RecoveringOracle";
        case Stage::ValidatingModel: return "ValidatingModel";
        case Stage::BuildingModel: return "BuildingModel";
        case Stage::Decrypting: return "Decrypting";
    }
    return "Preparing";
}

const char* stage_label(Stage stage) {
    switch (stage) {
        case Stage::Preparing: return "Preparing resources";
        case Stage::Authenticating: return "Authenticating account";
        case Stage::Metadata: return "Resolving application metadata";
        case Stage::Licensing: return "Acquiring free application license";
        case Stage::Downloading: return "Downloading package";
        case Stage::Processing: return "Processing package";
        case Stage::Verifying: return "Verifying output";
        case Stage::Publishing: return "Publishing output";
        case Stage::Inspecting: return "Checking FairPlay materials";
        case Stage::Collecting: return "Collecting enrollment materials";
        case Stage::Recovering: return "Recovering enrollment model";
        case Stage::RecoveringOracle: return "Deriving recovery data";
        case Stage::ValidatingModel: return "Checking recovery model";
        case Stage::BuildingModel: return "Building enrollment model";
        case Stage::Decrypting: return "Decrypting IPA";
    }
    return "";
}

Operation::Operation(Observer observer) : shared_(std::make_shared<Shared>()) {
    shared_->observer = std::move(observer);
}

Operation::Operation(std::shared_ptr<Shared> shared, std::optional<std::string> identity)
    : shared_(std::move(shared)), transfer_identity_(std::move(identity)) {}

void Operation::cancel() {
    if (shared_->cancelled.exchange(true, std::memory_order_acq_rel)) return;
    std::lock_guard<std::recursive_mutex> running(shared_->running);
    std::vector<uint64_t> tokens;
    {
        std::lock_guard<std::mutex> lock(shared_->mutex);
        shared_->cancelled_locked = true;
        tokens.reserve(shared_->hooks.size());
        for (const auto& [token, _] : shared_->hooks) tokens.push_back(token);
    }
    for (uint64_t token : tokens) {
        std::function<void()> hook;
        {
            // Skip hooks removed while earlier hooks ran, and pop so each hook runs once.
            std::lock_guard<std::mutex> lock(shared_->mutex);
            auto it = shared_->hooks.find(token);
            if (it == shared_->hooks.end()) continue;
            hook = std::move(it->second);
            shared_->hooks.erase(it);
        }
        try {
            hook();
        } catch (...) {
        }
    }
}

bool Operation::is_cancelled() const { return shared_->cancelled.load(std::memory_order_acquire); }

void Operation::check() const {
    if (is_cancelled()) throw_cancelled();
}

void Operation::report(const Progress& progress) const {
    if (shared_->observer) shared_->observer(progress);
}

uint64_t Operation::add_cancel_hook(std::function<void()> hook) {
    uint64_t token;
    bool run_now = false;
    {
        std::lock_guard<std::mutex> lock(shared_->mutex);
        token = shared_->next_hook++;
        if (shared_->cancelled_locked) {
            run_now = true;
        } else {
            shared_->hooks.emplace(token, std::move(hook));
        }
    }
    // Cancellation that already snapshotted hooks still reaches this hook once.
    if (run_now) {
        std::lock_guard<std::recursive_mutex> running(shared_->running);
        try {
            hook();
        } catch (...) {
        }
    }
    return token;
}

void Operation::remove_cancel_hook(uint64_t token) {
    {
        std::lock_guard<std::mutex> lock(shared_->mutex);
        shared_->hooks.erase(token);
    }
    // Wait for a concurrent cancel() that may be running this hook.
    if (is_cancelled()) std::lock_guard<std::recursive_mutex> running(shared_->running);
}

std::optional<std::string> Operation::transfer_identity() const { return transfer_identity_; }

std::shared_ptr<Operation> Operation::with_transfer_identity(std::string identity) const {
    return std::make_shared<Operation>(shared_, std::move(identity));
}

Scope::Scope(std::shared_ptr<const Operation> operation) : previous_(std::move(t_current)) {
    t_current = std::move(operation);
}

Scope::~Scope() { t_current = std::move(previous_); }

std::shared_ptr<const Operation> current() { return t_current; }

bool is_active() { return t_current != nullptr; }

void check() {
    if (t_current) t_current->check();
}

bool is_cancelled() { return t_current && t_current->is_cancelled(); }

void progress(Stage stage, uint64_t completed, std::optional<uint64_t> total) {
    if (auto operation = t_current) operation->report(Progress{stage, completed, total});
}

void stage(Stage value) {
    check();
    progress(value, 0, std::nullopt);
}

void sleep(std::chrono::milliseconds duration) {
    auto operation = t_current;
    if (!operation) {
        std::this_thread::sleep_for(duration);
        return;
    }
    auto started = std::chrono::steady_clock::now();
    while (!operation->is_cancelled()) {
        auto elapsed = std::chrono::steady_clock::now() - started;
        if (elapsed >= duration) break;
        auto remaining = std::chrono::duration_cast<std::chrono::milliseconds>(duration - elapsed);
        std::this_thread::sleep_for(std::min(remaining, std::chrono::milliseconds(100)));
    }
}

std::optional<std::string> transfer_identity() {
    return t_current ? t_current->transfer_identity() : std::nullopt;
}

bool is_cancellation(const Error& error) { return error.is(ErrorKind::Cancelled); }

void throw_cancelled() { throw Error(ErrorKind::Cancelled, "operation cancelled"); }

}  // namespace ipa::op
