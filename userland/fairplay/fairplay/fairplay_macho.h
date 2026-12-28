// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Locate and validate encrypted Mach-O slices (port of fairplay_macho.rs).
#pragma once

#include <cstdint>
#include <vector>

#include "core/bytes.h"

namespace ipa::fairplay {

struct FileRange {
    size_t offset = 0;
    size_t size = 0;
    bool operator==(const FileRange&) const = default;
};

struct MachOLayout {
    uint32_t cpu_type = 0;
    uint32_t cpu_subtype = 0;
    size_t crypt_offset = 0;
    size_t crypt_size = 0;
    uint32_t crypt_id = 0;
    size_t crypt_id_offset = 0;
    size_t signature_offset = 0;
    size_t signature_size = 0;
    std::vector<FileRange> instruction_ranges;
    bool operator==(const MachOLayout&) const = default;
};

struct MachOSlice {
    size_t offset = 0;
    size_t size = 0;
    MachOLayout layout;
    bool operator==(const MachOSlice&) const = default;
};

bool is_macho(BytesView bytes);
std::vector<MachOSlice> parse_macho_slices(BytesView bytes);
// Inspect a thin Mach-O from its load commands without its encrypted pages;
// universal images must be complete.
std::vector<MachOSlice> parse_macho_slices_probe(BytesView bytes, size_t total_size);

}  // namespace ipa::fairplay
