// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "fairplay/fairplay_key_tables.h"

#include <algorithm>
#include <cstring>
#include "core/fmt.h"
#include <optional>
#include <set>

#include "core/error.h"
#include "core/operation.h"
#include "fairplay/fairplay_common.h"
#include "fairplay/fairplay_licenses.h"

namespace ipa::fairplay {

namespace detail {

Supp Supp::parse(BytesView data, const Trust& trust) {
    uint8_t variant = trust.keyfile(data, true);
    Envelope envelope = parse_envelope(data);
    size_t records_start = variant == 1 ? 28 : 8;
    // Signed-envelope geometry was validated before allocating records.
    Supp result;
    result.variant = variant;
    size_t count = (envelope.prefix.size() - records_start) / 32;
    result.records.resize(count);
    if (count) std::memcpy(result.records.data(), envelope.prefix.data() + records_start, count * 32);
    if (variant == 1) {
        Sha1Digest digest;
        std::memcpy(digest.data(), data.data() + 4, 20);
        result.signature_sha1 = digest;
    }
    return result;
}

Supf Supp::for_slices(const std::vector<MachOSlice>& slices) const {
    if (slices.empty()) bail("SUPP has no Mach-O slices");
    bool thin = slices.size() == 1 && slices[0].offset == 0;
    struct Range {
        const MachOSlice* slice;
        size_t start;
        size_t end;
    };
    std::vector<Range> ranges;
    size_t last_end = 0;
    std::set<std::pair<uint32_t, uint32_t>> seen;
    for (const auto& slice : slices) {
        if (slice.layout.crypt_id == 0) continue;
        size_t start =
            require(checked_add(slice.offset, slice.layout.crypt_offset), "SUPP encrypted offset overflow");
        size_t end = require(checked_add(start, slice.layout.crypt_size), "SUPP encrypted extent overflow");
        size_t slice_end = require(checked_add(slice.offset, slice.size), "SUPP slice extent overflow");
        if (slice.layout.crypt_size == 0 || start % kPageBytes != 0 || end % kPageBytes != 0 || end > slice_end)
            bail("SUPP encrypted range has invalid geometry");
        if (!seen.insert({slice.layout.cpu_type, slice.layout.cpu_subtype}).second)
            bail("SUPP image has duplicate encrypted architecture");
        ranges.push_back({&slice, start / kPageBytes, end / kPageBytes});
        last_end = std::max(last_end, end / kPageBytes);
    }
    if (ranges.empty() || records.size() != last_end) bail("SUPP record count differs from encrypted ranges");
    Supf result;
    result.variant = variant;
    for (const auto& range : ranges) {
        SupfArchitecture arch;
        arch.cpu_type = range.slice->layout.cpu_type;
        arch.cpu_subtype = range.slice->layout.cpu_subtype;
        arch.records.assign(records.begin() + range.start, records.begin() + range.end);
        if (thin) arch.signature_sha1 = signature_sha1;
        result.architectures.push_back(std::move(arch));
    }
    if (!thin) result.universal_signature_sha1 = signature_sha1;
    return result;
}

}  // namespace detail

namespace {

std::pair<std::string, Supf> select_supf(const std::array<std::string, 2>& candidates, const MemberNames& names,
                                         const MemberReader& read) {
    std::array<std::optional<Supf>, 2> parsed;
    for (size_t index = 0; index < 2; ++index) {
        const std::string& name = candidates[index];
        if (!names.contains(name)) continue;
        op::check();
        SecretBytes data = read(name);
        if (data.empty() && index == 0) continue;  // Only a valid v5 companion can replace this placeholder.
        Supf table = with_context_lazy([&] { return ipa::fmt("parse {}", name); },
                                       [&] { return Supf::parse(data); });
        if (table.variant != (index == 0 ? 3 : 5)) bail("SUPF suffix disagrees with its variant");
        parsed[index] = std::move(table);
    }
    if (parsed[0] && parsed[1]) {
        Supf& legacy = *parsed[0];
        Supf& current = *parsed[1];
        if (legacy.architectures.size() != current.architectures.size())
            bail("SUPF variants have different architecture sets");
        for (auto& arch : current.architectures) {
            const SupfArchitecture* old = nullptr;
            for (const auto& candidate : legacy.architectures) {
                if (candidate.cpu_type == arch.cpu_type && candidate.cpu_subtype == arch.cpu_subtype) {
                    old = &candidate;
                    break;
                }
            }
            if (!old) bail("SUPF variants have different architecture sets");
            if (old->records != arch.records) bail("SUPF variants have different page records");
            arch.signature_sha1 = old->signature_sha1;
        }
    }
    size_t index = parsed[1] ? 1 : 0;
    if (!parsed[index]) bail("empty legacy SUPF requires valid v5 SUPF");
    return {candidates[index], std::move(*parsed[index])};
}

}  // namespace

std::pair<std::string, Supf> select_key_table(const std::string& member, const MemberNames& names,
                                              const std::vector<MachOSlice>& slices, const MemberReader& read,
                                              const Trust& trust) {
    // Reuse the canonical image rule; root-level images retain Go's SC_Info form.
    std::string adjacent = adjacent_sinf(member);
    std::string base = adjacent.substr(0, adjacent.size() - std::string_view(".sinf").size());
    std::array<std::string, 2> f_names = {base + ".supf", base + ".v5.supf"};
    if (names.contains(f_names[0]) || names.contains(f_names[1])) return select_supf(f_names, names, read);
    std::array<std::string, 2> p_names = {base + ".supp", base + ".v4.supp"};
    std::array<std::optional<detail::Supp>, 2> tables;
    for (size_t index = 0; index < 2; ++index) {
        const std::string& name = p_names[index];
        if (!names.contains(name)) continue;
        op::check();
        SecretBytes data = read(name);
        detail::Supp table = with_context_lazy([&] { return ipa::fmt("parse {}", name); },
                                               [&] { return detail::Supp::parse(data, trust); });
        if (table.variant != (index == 0 ? 1 : 4)) bail("SUPP suffix disagrees with its variant");
        tables[index] = std::move(table);
    }
    if (tables[0] && tables[1]) {
        if (tables[0]->records != tables[1]->records) bail("SUPP variants have different page records");
        tables[1]->signature_sha1 = tables[0]->signature_sha1;
    }
    size_t index = tables[1] ? 1 : 0;
    if (!tables[index]) bail("encrypted image has no adjacent SUPF or SUPP");
    Supf table = tables[index]->for_slices(slices);
    return {p_names[index], std::move(table)};
}

}  // namespace ipa::fairplay
