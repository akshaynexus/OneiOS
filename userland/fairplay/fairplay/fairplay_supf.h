// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// FairPlay SUPF page records and page decryption (port of fairplay_supf.rs).
#pragma once

#include <array>
#include <cstdint>
#include <optional>
#include <span>
#include <vector>

#include "core/bytes.h"
#include "fairplay/fairplay_page.h"

namespace ipa::fairplay {

constexpr size_t kPageBytes = 4096;

using PageRecord = std::array<uint8_t, 32>;
using Sha1Digest = std::array<uint8_t, 20>;

struct MachOSlice;

struct SupfArchitecture {
    uint32_t cpu_type = 0;
    uint32_t cpu_subtype = 0;
    std::vector<PageRecord> records;
    std::optional<Sha1Digest> signature_sha1;
    bool operator==(const SupfArchitecture&) const = default;
};

struct Supf {
    uint8_t variant = 0;
    std::vector<SupfArchitecture> architectures;
    std::optional<Sha1Digest> universal_signature_sha1;

    static Supf parse(BytesView blob);
    std::span<const PageRecord> records_for(uint32_t cpu_type, uint32_t cpu_subtype) const;
    // Checks legacy SHA-1 bindings against complete LC_CODE_SIGNATURE payloads.
    void validate_signature_bindings(BytesView executable, const std::vector<MachOSlice>& slices) const;
    bool operator==(const Supf&) const = default;
};

// Decrypts a validated image's page-aligned encrypted region in place.
// `crypt_offset` is relative to `image`; `slice_offset` is its offset in the fat Mach-O.
// When `ordered_keys_sha256` is non-null, writes SHA-256 of the derived 16-byte page keys
// concatenated in page order without exposing raw keys to callers.
void decrypt_pages_in_place(MutableBytesView image, size_t crypt_offset, size_t crypt_size, uint64_t slice_offset,
                            std::span<const PageRecord> records, const PageKeyDeriver& deriver,
                            std::array<uint8_t, 32>* ordered_keys_sha256 = nullptr);

}  // namespace ipa::fairplay
