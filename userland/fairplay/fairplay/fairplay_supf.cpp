// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "fairplay/fairplay_supf.h"

#include <algorithm>
#include <cstring>
#include <exception>
#include <thread>
#include "core/fmt.h"

#include "core/crypto.h"
#include "core/error.h"
#include "core/operation.h"
#include "fairplay/fairplay_macho.h"

namespace ipa::fairplay {

Supf Supf::parse(BytesView blob) {
    if (blob.size() < 12) bail("SUPF is truncated");
    uint8_t variant = blob[0];
    if (variant != 3 && variant != 5) bailf("unsupported SUPF variant {}", variant);
    size_t outer_len = be32(blob.data() + 4);
    size_t outer_end = detail::require(detail::checked_add(8, outer_len), "SUPF outer length overflow");
    if (outer_end > blob.size()) bail("SUPF outer payload exceeds file");
    size_t count = be32(blob.data() + 8);
    if (count < 1 || count > 32) bail("SUPF architecture count is invalid");
    size_t cursor = 12;
    Supf result;
    result.variant = variant;
    result.architectures.reserve(count);
    for (size_t index = 0; index < count; ++index) {
        if ((outer_end > cursor ? outer_end - cursor : 0) < 4) bail("SUPF architecture length is truncated");
        size_t length = be32(blob.data() + cursor);
        size_t start = cursor + 4;
        size_t end = detail::require(detail::checked_add(start, length), "SUPF architecture length overflow");
        if (length < 8 || end > outer_end) bail("SUPF architecture has invalid geometry");
        uint32_t cpu_type = be32(blob.data() + start);
        uint32_t cpu_subtype = be32(blob.data() + start + 4);
        size_t payload = start + (variant == 3 ? 28 : 8);
        if ((end > payload ? end - payload : 0) < 4) bail("SUPF page count is truncated");
        size_t pages = be32(blob.data() + payload);
        size_t keys = payload + 4;
        size_t record_bytes = detail::require(detail::checked_mul(pages, 32), "SUPF page count overflow");
        auto keys_end = detail::checked_add(keys, record_bytes);
        if (!keys_end || *keys_end != end) bail("SUPF page-key table has inconsistent length");
        for (const auto& arch : result.architectures) {
            if (arch.cpu_type == cpu_type && arch.cpu_subtype == cpu_subtype)
                bail("SUPF contains duplicate architecture");
        }
        SupfArchitecture arch;
        arch.cpu_type = cpu_type;
        arch.cpu_subtype = cpu_subtype;
        arch.records.resize(pages);
        if (pages) std::memcpy(arch.records.data(), blob.data() + keys, pages * 32);
        if (variant == 3) {
            Sha1Digest digest;
            std::memcpy(digest.data(), blob.data() + start + 8, 20);
            arch.signature_sha1 = digest;
        }
        result.architectures.push_back(std::move(arch));
        cursor = end;
    }
    if (cursor != outer_end) bail("SUPF records do not fill outer payload");
    return result;
}

std::span<const PageRecord> Supf::records_for(uint32_t cpu_type, uint32_t cpu_subtype) const {
    for (const auto& arch : architectures) {
        if (arch.cpu_type == cpu_type && arch.cpu_subtype == cpu_subtype) return arch.records;
    }
    bailf("SUPF has no matching architecture {:#x}/{:#x}", cpu_type, cpu_subtype);
}

void Supf::validate_signature_bindings(BytesView executable, const std::vector<MachOSlice>& slices) const {
    auto signature = [&](const MachOSlice& slice) -> BytesView {
        size_t start = detail::require(detail::checked_add(slice.offset, slice.layout.signature_offset),
                                       "key-table signature offset overflow");
        size_t end = detail::require(detail::checked_add(start, slice.layout.signature_size),
                                     "key-table signature extent overflow");
        size_t slice_end =
            detail::require(detail::checked_add(slice.offset, slice.size), "key-table slice extent overflow");
        if (slice.layout.signature_size == 0 || end > slice_end)
            bail("key-table signature binding has invalid slice extent");
        if (end > executable.size()) bail("key-table signature binding exceeds file");
        return executable.subspan(start, end - start);
    };
    if (universal_signature_sha1) {
        if (slices.empty()) bail("SUPP universal signature binding has no slices");
        crypto::Sha1 digest;
        for (const auto& slice : slices) {
            op::check();
            digest.update(signature(slice));
        }
        if (digest.finish() != *universal_signature_sha1) bail("SUPP universal signature binding mismatch");
    }
    for (const auto& slice : slices) {
        if (slice.layout.crypt_id == 0) continue;
        const SupfArchitecture* arch = nullptr;
        for (const auto& candidate : architectures) {
            if (candidate.cpu_type == slice.layout.cpu_type && candidate.cpu_subtype == slice.layout.cpu_subtype) {
                arch = &candidate;
                break;
            }
        }
        if (!arch) bail("key-table signature binding has no matching architecture");
        if (arch->signature_sha1 && crypto::sha1(signature(slice)) != *arch->signature_sha1)
            bail("SUPF signature binding mismatch");
    }
}

void decrypt_pages_in_place(MutableBytesView image, size_t crypt_offset, size_t crypt_size, uint64_t slice_offset,
                            std::span<const PageRecord> records, const PageKeyDeriver& deriver,
                            std::array<uint8_t, 32>* ordered_keys_sha256) {
    auto end = detail::checked_add(crypt_offset, crypt_size);
    if (!end) bail("FairPlay encrypted range overflow");
    if (*end > image.size() || crypt_size == 0 || crypt_size % kPageBytes != 0 ||
        records.size() != crypt_size / kPageBytes)
        bail("FairPlay encrypted range and SUPF page count differ");
    uint64_t absolute_offset =
        detail::require(detail::checked_add64(slice_offset, crypt_offset), "FairPlay crypt offset overflow");
    if (!records.empty()) {
        uint64_t last_delta = 0;
        uint64_t last_offset = 0;
        if (__builtin_mul_overflow(uint64_t(records.size() - 1), uint64_t(kPageBytes), &last_delta) ||
            __builtin_add_overflow(absolute_offset, last_delta, &last_offset))
            bail("FairPlay page offset overflow");
    }
    SecretBytes all_keys;
    if (ordered_keys_sha256) all_keys.get().resize(records.size() * 16);

    auto op = op::current();
    auto decrypt_range = [&](size_t begin, size_t stop) {
        for (size_t index = begin; index < stop; ++index) {
            if ((index & 15) == 0 && op && op->is_cancelled()) return;
            uint64_t page_offset = absolute_offset + uint64_t(index) * uint64_t(kPageBytes);
            const PageRecord& record = records[index];
            SecretKey16 key(deriver.page_key(record.data(), page_offset));
            if (ordered_keys_sha256) std::memcpy(all_keys.data() + index * 16, key.data(), 16);
            uint8_t* page = image.data() + crypt_offset + index * kPageBytes;
            crypto::aes_cbc_decrypt(key, BytesView(record.data() + 16, 16), MutableBytesView(page, kPageBytes));
        }
    };

    const size_t hw = std::max<size_t>(1, std::thread::hardware_concurrency());
    const size_t workers = records.size() >= 128 ? std::min<size_t>(hw, records.size() / 64) : 1;
    if (workers <= 1) {
        decrypt_range(0, records.size());
        if (op) op->check();
    } else {
        std::vector<std::thread> pool;
        std::vector<std::exception_ptr> errors(workers);
        pool.reserve(workers - 1);
        const size_t total = records.size();
        auto chunk_bounds = [&](size_t worker) {
            size_t lo = (total * worker) / workers;
            size_t hi = (total * (worker + 1)) / workers;
            return std::pair<size_t, size_t>{lo, hi};
        };
        try {
            for (size_t w = 1; w < workers; ++w) {
                auto [lo, hi] = chunk_bounds(w);
                pool.emplace_back([&, w, lo, hi] {
                    try {
                        decrypt_range(lo, hi);
                    } catch (...) {
                        errors[w] = std::current_exception();
                    }
                });
            }
        } catch (...) {
            for (auto& thread : pool) {
                if (thread.joinable()) thread.join();
            }
            throw;
        }
        try {
            auto [lo, hi] = chunk_bounds(0);
            decrypt_range(lo, hi);
        } catch (...) {
            errors[0] = std::current_exception();
        }
        for (auto& thread : pool) thread.join();
        for (const auto& err : errors) {
            if (err) std::rethrow_exception(err);
        }
        if (op) op->check();
    }
    if (ordered_keys_sha256) *ordered_keys_sha256 = crypto::sha256(all_keys);
}

}  // namespace ipa::fairplay
