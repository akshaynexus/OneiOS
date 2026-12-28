// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Resolve local FairPlay licenses and decrypt all encrypted Mach-O images in an
// IPA (port of fairplay_ipa.rs). The public entry point is in fairplay_api.h.
#pragma once

#include <array>
#include <cstdint>
#include <optional>
#include <string>
#include <vector>

#include "core/bytes.h"
#include "fairplay/fairplay_api.h"
#include "fairplay/fairplay_scinfo.h"

namespace ipa::fairplay::detail {

// Credential: `path` is the directory of saved iPhone credentials
// (credentials_saved_dir).
enum class LicenseSourceKind { Model, Authorization, Credential };

struct LicenseSource {
    LicenseSourceKind kind;
    std::string path;
};

// decrypt_ipa_trusted(): `Model` sources (a private enrollment model file or a
// private registry directory) are kept for the ported Rust tests.
IpaDecryptResult decrypt_ipa_trusted(const std::string& input, const std::string& output,
                                     const LicenseSource& license_source, const std::optional<std::string>& report,
                                     bool force, const Trust& trust);

// A staged temporary file and its final destination.
struct Staged {
    const std::string* staged;
    const std::string* destination;
};
// publish_staged(): publishes every staged file or none (rename-based, no hard
// links; forced replacement keeps rename-based backups until all succeed).
void publish_staged(const std::vector<Staged>& files, bool force);

std::string macho_architecture(uint32_t cpu_type, uint32_t cpu_subtype);
bool empty_directory_marker(BytesView name, const std::array<uint8_t, 42>& header, BytesView extra);
Bytes without_zip64(BytesView extra);

}  // namespace ipa::fairplay::detail
