// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Validate and decrypt every encrypted slice of one Mach-O (port of fairplay_decrypt.rs).
#pragma once

#include <array>
#include <cstdint>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "core/bytes.h"
#include "fairplay/fairplay_codesign.h"
#include "fairplay/fairplay_common.h"
#include "fairplay/fairplay_page.h"
#include "fairplay/fairplay_supf.h"

namespace ipa::fairplay {

struct DecryptedSlice {
    uint32_t cpu_type = 0;
    uint32_t cpu_subtype = 0;
    size_t slice_offset = 0;
    size_t pages = 0;
    std::string encrypted_sha256;
    std::string decrypted_sha256;
    std::string first_plaintext_page_sha256;
    std::optional<std::array<uint8_t, 32>> ordered_page_keys_sha256;
    std::vector<CodeDirectoryAudit> code_directories;
    std::vector<CodeDirectoryAudit> pre_encryption_code_directories;
    bool plaintext_verified = false;
};

// Decrypts `image` in place (the Rust version returns a decrypted copy; the
// IPA path avoids duplicating multi-hundred-megabyte executables). On failure
// the buffer may be partially decrypted and must be discarded.
std::vector<DecryptedSlice> decrypt_macho_in_place(MutableBytesView image, const Supf& supf,
                                                   const PageKeyDeriver& deriver,
                                                   bool compute_report_digests = true);
std::vector<DecryptedSlice> decrypt_macho_in_place(MutableBytesView image, const Supf& supf, const Key16& logical_key);

// decrypt_macho(): returns a new decrypted image and the slice reports.
std::pair<Bytes, std::vector<DecryptedSlice>> decrypt_macho(BytesView source, const Supf& supf,
                                                            const Key16& logical_key);

}  // namespace ipa::fairplay
