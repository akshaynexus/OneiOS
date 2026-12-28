// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "fairplay/fairplay_decrypt.h"

#include "core/fmt.h"

#include "core/error.h"
#include "fairplay/fairplay_macho.h"
#include "fairplay/fairplay_page.h"

namespace ipa::fairplay {

std::vector<DecryptedSlice> decrypt_macho_in_place(MutableBytesView image, const Supf& supf,
                                                   const PageKeyDeriver& deriver, bool compute_report_digests) {
    BytesView source(image.data(), image.size());
    std::vector<MachOSlice> slices = parse_macho_slices(source);
    supf.validate_signature_bindings(source, slices);
    std::vector<MachOSlice> encrypted;
    for (auto& slice : slices) {
        if (slice.layout.crypt_id != 0) encrypted.push_back(std::move(slice));
    }
    if (encrypted.empty()) bail("Mach-O contains no supported encrypted slices");
    std::vector<std::vector<CodeDirectoryAudit>> audits;
    audits.reserve(encrypted.size());
    for (const auto& slice : encrypted) {
        const MachOLayout& layout = slice.layout;
        if (layout.crypt_id != 1) bail("unsupported Mach-O FairPlay cryptid");
        auto records = supf.records_for(layout.cpu_type, layout.cpu_subtype);
        if (records.size() != layout.crypt_size / kPageBytes)
            bail("SUPF page count differs from Mach-O encrypted region");
        BytesView slice_bytes = source.subspan(slice.offset, slice.size);
        auto checks = with_context_lazy([&] { return ipa::fmt("audit Mach-O slice at {:#x}", slice.offset); },
                                        [&] { return audit_code_directories(slice_bytes, layout); });
        for (const auto& check : checks) {
            if (check.matched_slots != check.slot_count)
                bail("encrypted Mach-O source fails CodeDirectory page hashes");
        }
        audits.push_back(std::move(checks));
    }
    std::vector<DecryptedSlice> reports;
    reports.reserve(encrypted.size());
    for (size_t index = 0; index < encrypted.size(); ++index) {
        const MachOSlice& slice = encrypted[index];
        const MachOLayout& layout = slice.layout;
        MutableBytesView slice_bytes = image.subspan(slice.offset, slice.size);
        std::string encrypted_sha256 = compute_report_digests ? detail::sha256_hex(slice_bytes) : std::string();
        auto records = supf.records_for(layout.cpu_type, layout.cpu_subtype);
        std::array<uint8_t, 32> ordered_keys{};
        decrypt_pages_in_place(slice_bytes, layout.crypt_offset, layout.crypt_size, uint64_t(slice.offset), records,
                               deriver, compute_report_digests ? &ordered_keys : nullptr);
        std::string first_plaintext_page_sha256 =
            compute_report_digests
                ? detail::sha256_hex(BytesView(slice_bytes.data() + layout.crypt_offset, kPageBytes))
                : std::string();
        // Restore the pre-encryption header before auditing a hash page that
        // can intersect both the header and the encrypted range.
        store_le32(slice_bytes.data() + layout.crypt_id_offset, 0);
        auto pre_encryption = audit_pre_encryption_code_directories(slice_bytes, layout);
        for (const auto& check : pre_encryption) {
            if (check.matched_slots != check.slot_count)
                bail("decrypted Mach-O fails CodeDirectory pre-encryption page hashes");
        }
        bool plaintext_verified = !pre_encryption.empty();
        DecryptedSlice report;
        report.cpu_type = layout.cpu_type;
        report.cpu_subtype = layout.cpu_subtype;
        report.slice_offset = slice.offset;
        report.pages = records.size();
        report.encrypted_sha256 = std::move(encrypted_sha256);
        if (compute_report_digests) {
            report.decrypted_sha256 = detail::sha256_hex(slice_bytes);
            report.ordered_page_keys_sha256 = ordered_keys;
        }
        report.first_plaintext_page_sha256 = std::move(first_plaintext_page_sha256);
        report.code_directories = std::move(audits[index]);
        report.pre_encryption_code_directories = std::move(pre_encryption);
        report.plaintext_verified = plaintext_verified;
        reports.push_back(std::move(report));
    }
    return reports;
}

std::vector<DecryptedSlice> decrypt_macho_in_place(MutableBytesView image, const Supf& supf, const Key16& logical_key) {
    PageKeyDeriver deriver = PageKeyDeriver::from_logical_key(logical_key);
    return decrypt_macho_in_place(image, supf, deriver, true);
}

std::pair<Bytes, std::vector<DecryptedSlice>> decrypt_macho(BytesView source, const Supf& supf,
                                                            const Key16& logical_key) {
    Bytes output(source.begin(), source.end());
    auto reports = decrypt_macho_in_place(output, supf, logical_key);
    return {std::move(output), std::move(reports)};
}

}  // namespace ipa::fairplay
