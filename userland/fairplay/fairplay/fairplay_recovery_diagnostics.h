// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Fixed diagnostic identifiers for current recovery (port of the parts of
// fairplay_recovery_diagnostics.rs used by the authorization path).
#pragma once

#include <optional>
#include <string>

#include "core/error.h"

namespace ipa::fairplay {

enum class RecoveryPhase { Inputs, Database, Selection, License, Sample };

struct RecoveryProblem {
    RecoveryPhase phase;
    std::optional<size_t> check;

    // Adds the "Model preparation checks failed" layer (anyhow context with a
    // RecoveryProblem) and records the phase/check as error fields.
    static Error annotate(Error error, RecoveryPhase phase);
    // Fixed user-facing text ("... Diagnostic: FP-R-NNN.").
    std::string message() const;
    // The RecoveryProblem attached by annotate(), if any.
    static std::optional<RecoveryProblem> from(const Error& error);
};

}  // namespace ipa::fairplay
