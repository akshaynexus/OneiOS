// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// FairPlay offline decryption with an exported authorization (.fpauth)
// (port of fairplay_ipa.rs decrypt_ipa_with_authorization, fairplay_authorization.rs
// and the current-format recovery it needs).
#pragma once

#include <cstdint>
#include <optional>
#include <string>

namespace ipa::fairplay {

struct IpaDecryptResult {
    size_t encrypted_images = 0;
    size_t decrypted_pages = 0;
    std::string output_sha256;
    bool plaintext_verified = false;
};

// Decrypts every encrypted Mach-O image of `input` into a new IPA at `output`
// (and optionally writes the JSON report). Never modifies the input. Failures
// carry ErrorKind::Authorization* kinds where ipatool-rs used AuthorizationProblem.
// Same, keyed by the iPhone credentials saved under `state_dir`
// (fairplay_credential.h) in place of a Mac authorization.
IpaDecryptResult decrypt_ipa_with_credentials(const std::string& input, const std::string& output,
                                              const std::string& state_dir,
                                              const std::optional<std::string>& report, bool force);

IpaDecryptResult decrypt_ipa_with_authorization(const std::string& input, const std::string& output,
                                                const std::string& authorization,
                                                const std::optional<std::string>& report,
                                                bool force);

// <state>/fairplay/authorization.fpauth
std::string authorization_saved_path(const std::string& state_dir);
// true when a valid authorization is saved; false when missing; throws when
// present but unreadable/invalid.
bool authorization_saved_available(const std::string& state_dir);
// Validates `input` (IPATFPA1 format, decodes every database) and publishes it
// privately (0600 in a 0700 dir). When `replace` is false, refuses to overwrite
// an existing file (ErrorKind::AuthorizationExists). When `replace` is true,
// validates first and then atomically replaces the existing file. Returns the saved path.
std::string authorization_import_saved(const std::string& state_dir, const std::string& input,
                                       bool replace = false);

}  // namespace ipa::fairplay
