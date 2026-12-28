// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Deterministic SUPF/SUPP selection and file-origin page mapping
// (port of fairplay_key_tables.rs).
#pragma once

#include <functional>
#include <string>
#include <unordered_set>
#include <utility>
#include <vector>

#include "core/bytes.h"
#include "fairplay/fairplay_macho.h"
#include "fairplay/fairplay_scinfo.h"
#include "fairplay/fairplay_supf.h"

namespace ipa::fairplay {

using MemberNames = std::unordered_set<std::string>;
using MemberReader = std::function<SecretBytes(const std::string&)>;

// Returns (selected table member, table mapped onto the image's encrypted slices).
std::pair<std::string, Supf> select_key_table(const std::string& member, const MemberNames& names,
                                              const std::vector<MachOSlice>& slices, const MemberReader& read,
                                              const Trust& trust);

namespace detail {
struct Supp {
    uint8_t variant = 0;
    std::vector<PageRecord> records;
    std::optional<Sha1Digest> signature_sha1;
    static Supp parse(BytesView data, const Trust& trust);
    Supf for_slices(const std::vector<MachOSlice>& slices) const;
};
}  // namespace detail

}  // namespace ipa::fairplay
