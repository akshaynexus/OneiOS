// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Audit embedded CodeDirectory source and pre-encryption page hashes
// (port of fairplay_codesign.rs).
#pragma once

#include <array>
#include <cstdint>
#include <vector>

#include "core/bytes.h"
#include "core/json.h"
#include "fairplay/fairplay_macho.h"

namespace ipa::fairplay {

struct CodeDirectoryAudit {
    uint8_t hash_type = 0;
    size_t hash_size = 0;
    size_t page_size = 0;
    size_t first_slot = 0;
    size_t slot_count = 0;
    size_t matched_slots = 0;
    bool operator==(const CodeDirectoryAudit&) const = default;
    Json to_json() const;
};

std::vector<CodeDirectoryAudit> audit_code_directories(BytesView executable, const MachOLayout& layout);
// Every available pre-encryption table over the encrypted range. Empty means
// coverage is unavailable, never that plaintext passed.
std::vector<CodeDirectoryAudit> audit_pre_encryption_code_directories(BytesView executable,
                                                                      const MachOLayout& layout);

namespace detail {
// SHA-1 / SHA-256 / SHA-384 of a code page by CodeDirectory hash type.
Bytes hash_code_page(uint8_t hash_type, BytesView bytes);
std::array<uint8_t, 48> sha384(BytesView bytes);
}  // namespace detail

}  // namespace ipa::fairplay
