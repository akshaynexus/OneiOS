// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// SINF and enrollment-model inspection (port of the parts of fairplay.rs the
// decryption path uses).
#pragma once

#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

#include "core/bytes.h"

namespace ipa::fairplay {

struct SinfSelector {
    uint32_t user = 0;
    uint32_t key = 0;
    // "{user:08x}:{key:08x}"
    std::string identifier() const;
    bool operator==(const SinfSelector&) const = default;
};

struct SinfDiagnostic {
    std::optional<std::string> path;
    std::string sha256;
    size_t bytes = 0;
    SinfSelector selector;
    std::string selector_id;
    size_t private_bytes = 0;
    std::vector<std::string> atoms;
    bool current_layout = false;
    bool legacy_markers = false;
};

struct EnrollmentModelDiagnostic {
    std::string path;
    std::string sha256;
    size_t bytes = 0;
    uint32_t version = 0;
    std::string fairplayd_sha256;
    std::optional<SinfSelector> selector;
    std::optional<std::string> selector_id;
};

SinfSelector parse_sinf_selector(BytesView bytes);
SinfDiagnostic inspect_sinf(BytesView bytes);
// Name ends with ".sinf" under Go's simple Unicode lowercase (U+0130 -> 'i').
bool has_sinf_extension(std::string_view name);
// Validates a current SINF model envelope and describes it (path left empty).
EnrollmentModelDiagnostic describe_model_bytes(BytesView bytes);
// Private model file (fs::metadata, private permissions, describe).
EnrollmentModelDiagnostic inspect_enrollment_model(const std::string& path);
// A model file, or every *.bin model in a private directory (sorted by path).
std::vector<EnrollmentModelDiagnostic> inspect_model_path(const std::string& path, bool registry_rules = false);

}  // namespace ipa::fairplay
