// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "fairplay/fairplay_codesign.h"

#include <algorithm>
#include <cstring>
#include <exception>
#include <thread>

#include "core/crypto.h"
#include "core/error.h"
#include "core/operation.h"
#include "fairplay/fairplay_common.h"

namespace ipa::fairplay {

namespace {

constexpr uint32_t kEmbeddedSignature = 0xfade0cc0;
constexpr uint32_t kCodeDirectory = 0xfade0c02;

bool match_code_page(uint8_t hash_type, BytesView bytes, const uint8_t* expected, size_t hash_size) {
    switch (hash_type) {
        case 1: {
            auto digest = crypto::sha1(bytes);
            return std::memcmp(digest.data(), expected, hash_size) == 0;
        }
        case 2:
        case 3: {
            auto digest = crypto::sha256(bytes);
            return std::memcmp(digest.data(), expected, hash_size) == 0;
        }
        case 4: {
            auto digest = detail::sha384(bytes);
            return std::memcmp(digest.data(), expected, hash_size) == 0;
        }
        default: bailf("unsupported CodeDirectory hash type {}", hash_type);
    }
}

inline size_t B32(BytesView bytes, size_t offset) { return be32(bytes.data() + offset); }

std::vector<CodeDirectoryAudit> audit_directories(BytesView executable, const MachOLayout& layout,
                                                  bool pre_encryption) {
    auto signature_end = detail::checked_add(layout.signature_offset, layout.signature_size);
    if (!signature_end) bail("invalid Mach-O signature range");
    auto crypt_end_opt = detail::checked_add(layout.crypt_offset, layout.crypt_size);
    if (!crypt_end_opt) bail("invalid Mach-O encrypted range");
    size_t crypt_end = *crypt_end_opt;
    if (*signature_end > executable.size() || crypt_end > executable.size() || layout.crypt_size == 0)
        bail("invalid Mach-O audit ranges");
    BytesView signature = executable.subspan(layout.signature_offset, layout.signature_size);
    if (signature.size() < 12 || B32(signature, 0) != kEmbeddedSignature) bail("invalid embedded signature");
    size_t total = B32(signature, 4);
    size_t count = B32(signature, 8);
    if (total < 12 || total > signature.size() || count > (total - 12) / 8)
        bail("invalid embedded signature geometry");
    std::vector<CodeDirectoryAudit> reports;
    size_t directories = 0;
    for (size_t index = 0; index < count; ++index) {
        size_t offset = B32(signature, 16 + index * 8);
        if (offset > total || total - offset < 8) bail("signature item exceeds superblob");
        size_t magic = B32(signature, offset);
        size_t length = B32(signature, offset + 4);
        if (length < 8 || length > total - offset) bail("signature item has invalid length");
        if (magic != kCodeDirectory) continue;
        ++directories;
        BytesView directory = signature.subspan(offset, length);
        if (directory.size() < 44) bail("CodeDirectory is truncated");
        size_t version = B32(directory, 8);
        size_t header_size = 44;
        if (version >= 0x20100) {
            header_size = 48;
            if (directory.size() < header_size || B32(directory, 44) != 0)
                bail("truncated or unsupported scattered CodeDirectory");
        }
        if (version >= 0x20200) header_size = 52;
        size_t code_limit = B32(directory, 32);
        if (version >= 0x20300) {
            header_size = 64;
            if (directory.size() < header_size) bail("extended CodeDirectory is truncated");
            if (code_limit == 0) {
                uint64_t limit64 = be64(directory.data() + 56);
                if (limit64 > SIZE_MAX) bail("CodeDirectory code limit exceeds platform");
                code_limit = size_t(limit64);
            }
        }
        if (version >= 0x20400) header_size = 88;
        if (version >= 0x20500) header_size = 96;
        if (version >= 0x20600) header_size = 108;
        if (directory.size() < header_size) bail("extended CodeDirectory is truncated");
        size_t hash_offset = B32(directory, 16);
        size_t code_slots = B32(directory, 28);
        size_t hash_size = directory[36];
        uint8_t hash_type = directory[37];
        uint8_t shift = directory[39];
        size_t expected_size = 0;
        switch (hash_type) {
            case 1:
            case 3: expected_size = 20; break;
            case 2: expected_size = 32; break;
            case 4: expected_size = 48; break;
            default: expected_size = 0;
        }
        if (expected_size == 0 || hash_size != expected_size || shift > 30) bail("CodeDirectory geometry is invalid");
        if (code_limit < crypt_end || code_limit > executable.size()) bail("CodeDirectory does not cover encrypted range");
        size_t page_size = shift == 0 ? code_limit : (size_t(1) << shift);
        if (page_size == 0) bail("CodeDirectory page size is zero");
        size_t first_slot = layout.crypt_offset / page_size;
        size_t last_slot = crypt_end / page_size + (crypt_end % page_size != 0 ? 1 : 0);
        size_t code_slot_need = code_limit / page_size + (code_limit % page_size != 0 ? 1 : 0);
        auto table_end = [&](size_t start) -> std::optional<size_t> {
            auto length = detail::checked_mul(code_slots, hash_size);
            if (!length) return std::nullopt;
            return detail::checked_add(start, *length);
        };
        auto main_end = table_end(hash_offset);
        if (code_slots != code_slot_need || last_slot > code_slots || hash_offset < header_size || !main_end ||
            *main_end > directory.size())
            bail("CodeDirectory table is truncated");
        if (pre_encryption) {
            if (version < 0x20500) continue;
            size_t pre_offset = B32(directory, 92);
            if (pre_offset == 0) continue;
            auto pre_end = table_end(pre_offset);
            if (pre_offset < header_size || !pre_end || *pre_end > directory.size())
                bail("CodeDirectory pre-encryption table is invalid or truncated");
            hash_offset = pre_offset;
        }
        const size_t slot_count = last_slot - first_slot;
        auto op = op::current();
        auto audit_range = [&](size_t begin_slot, size_t end_slot) -> size_t {
            size_t matched = 0;
            for (size_t slot = begin_slot; slot < end_slot; ++slot) {
                if ((slot & 15) == 0 && op && op->is_cancelled()) return matched;
                size_t start = slot * page_size;
                size_t end = std::min(start > SIZE_MAX - page_size ? SIZE_MAX : start + page_size, code_limit);
                if (match_code_page(hash_type, executable.subspan(start, end - start),
                                    directory.data() + hash_offset + slot * hash_size, hash_size)) {
                    ++matched;
                }
            }
            return matched;
        };
        size_t matched_slots = 0;
        const size_t hw = std::max<size_t>(1, std::thread::hardware_concurrency());
        const size_t workers = slot_count >= 128 ? std::min<size_t>(hw, slot_count / 64) : 1;
        if (workers <= 1) {
            matched_slots = audit_range(first_slot, last_slot);
            if (op) op->check();
        } else {
            std::vector<std::thread> pool;
            std::vector<size_t> partial(workers, 0);
            std::vector<std::exception_ptr> errors(workers);
            pool.reserve(workers - 1);
            auto chunk_bounds = [&](size_t worker) {
                size_t lo = first_slot + (slot_count * worker) / workers;
                size_t hi = first_slot + (slot_count * (worker + 1)) / workers;
                return std::pair<size_t, size_t>{lo, hi};
            };
            try {
                for (size_t w = 1; w < workers; ++w) {
                    auto [lo, hi] = chunk_bounds(w);
                    pool.emplace_back([&, w, lo, hi] {
                        try {
                            partial[w] = audit_range(lo, hi);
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
                partial[0] = audit_range(lo, hi);
            } catch (...) {
                errors[0] = std::current_exception();
            }
            for (auto& thread : pool) thread.join();
            for (const auto& err : errors) {
                if (err) std::rethrow_exception(err);
            }
            if (op) op->check();
            for (size_t count : partial) matched_slots += count;
        }
        reports.push_back(CodeDirectoryAudit{hash_type, hash_size, page_size, first_slot, slot_count, matched_slots});
    }
    if (directories == 0) bail("embedded signature contains no CodeDirectory");
    return reports;
}

// --- SHA-384 (FIPS 180-4), not provided by core/crypto ----------------------

constexpr uint64_t kSha512K[80] = {
    0x428a2f98d728ae22ull, 0x7137449123ef65cdull, 0xb5c0fbcfec4d3b2full, 0xe9b5dba58189dbbcull,
    0x3956c25bf348b538ull, 0x59f111f1b605d019ull, 0x923f82a4af194f9bull, 0xab1c5ed5da6d8118ull,
    0xd807aa98a3030242ull, 0x12835b0145706fbeull, 0x243185be4ee4b28cull, 0x550c7dc3d5ffb4e2ull,
    0x72be5d74f27b896full, 0x80deb1fe3b1696b1ull, 0x9bdc06a725c71235ull, 0xc19bf174cf692694ull,
    0xe49b69c19ef14ad2ull, 0xefbe4786384f25e3ull, 0x0fc19dc68b8cd5b5ull, 0x240ca1cc77ac9c65ull,
    0x2de92c6f592b0275ull, 0x4a7484aa6ea6e483ull, 0x5cb0a9dcbd41fbd4ull, 0x76f988da831153b5ull,
    0x983e5152ee66dfabull, 0xa831c66d2db43210ull, 0xb00327c898fb213full, 0xbf597fc7beef0ee4ull,
    0xc6e00bf33da88fc2ull, 0xd5a79147930aa725ull, 0x06ca6351e003826full, 0x142929670a0e6e70ull,
    0x27b70a8546d22ffcull, 0x2e1b21385c26c926ull, 0x4d2c6dfc5ac42aedull, 0x53380d139d95b3dfull,
    0x650a73548baf63deull, 0x766a0abb3c77b2a8ull, 0x81c2c92e47edaee6ull, 0x92722c851482353bull,
    0xa2bfe8a14cf10364ull, 0xa81a664bbc423001ull, 0xc24b8b70d0f89791ull, 0xc76c51a30654be30ull,
    0xd192e819d6ef5218ull, 0xd69906245565a910ull, 0xf40e35855771202aull, 0x106aa07032bbd1b8ull,
    0x19a4c116b8d2d0c8ull, 0x1e376c085141ab53ull, 0x2748774cdf8eeb99ull, 0x34b0bcb5e19b48a8ull,
    0x391c0cb3c5c95a63ull, 0x4ed8aa4ae3418acbull, 0x5b9cca4f7763e373ull, 0x682e6ff3d6b2b8a3ull,
    0x748f82ee5defb2fcull, 0x78a5636f43172f60ull, 0x84c87814a1f0ab72ull, 0x8cc702081a6439ecull,
    0x90befffa23631e28ull, 0xa4506cebde82bde9ull, 0xbef9a3f7b2c67915ull, 0xc67178f2e372532bull,
    0xca273eceea26619cull, 0xd186b8c721c0c207ull, 0xeada7dd6cde0eb1eull, 0xf57d4f7fee6ed178ull,
    0x06f067aa72176fbaull, 0x0a637dc5a2c898a6ull, 0x113f9804bef90daeull, 0x1b710b35131c471bull,
    0x28db77f523047d84ull, 0x32caab7b40c72493ull, 0x3c9ebe0a15c9bebcull, 0x431d67c49c100d4cull,
    0x4cc5d4becb3e42b6ull, 0x597f299cfc657e2aull, 0x5fcb6fab3ad6faecull, 0x6c44198c4a475817ull,
};

inline uint64_t rotr64(uint64_t x, int n) { return (x >> n) | (x << (64 - n)); }

void sha512_block(uint64_t state[8], const uint8_t* block) {
    uint64_t w[80];
    for (int i = 0; i < 16; ++i) w[i] = be64(block + i * 8);
    for (int i = 16; i < 80; ++i) {
        uint64_t s0 = rotr64(w[i - 15], 1) ^ rotr64(w[i - 15], 8) ^ (w[i - 15] >> 7);
        uint64_t s1 = rotr64(w[i - 2], 19) ^ rotr64(w[i - 2], 61) ^ (w[i - 2] >> 6);
        w[i] = w[i - 16] + s0 + w[i - 7] + s1;
    }
    uint64_t a = state[0], b = state[1], c = state[2], d = state[3];
    uint64_t e = state[4], f = state[5], g = state[6], h = state[7];
    for (int i = 0; i < 80; ++i) {
        uint64_t S1 = rotr64(e, 14) ^ rotr64(e, 18) ^ rotr64(e, 41);
        uint64_t ch = (e & f) ^ (~e & g);
        uint64_t t1 = h + S1 + ch + kSha512K[i] + w[i];
        uint64_t S0 = rotr64(a, 28) ^ rotr64(a, 34) ^ rotr64(a, 39);
        uint64_t maj = (a & b) ^ (a & c) ^ (b & c);
        uint64_t t2 = S0 + maj;
        h = g;
        g = f;
        f = e;
        e = d + t1;
        d = c;
        c = b;
        b = a;
        a = t1 + t2;
    }
    state[0] += a;
    state[1] += b;
    state[2] += c;
    state[3] += d;
    state[4] += e;
    state[5] += f;
    state[6] += g;
    state[7] += h;
}

}  // namespace

Json CodeDirectoryAudit::to_json() const {
    Json::Object object;
    object.emplace_back("hash_type", Json(unsigned(hash_type)));
    object.emplace_back("hash_size", Json(uint64_t(hash_size)));
    object.emplace_back("page_size", Json(uint64_t(page_size)));
    object.emplace_back("first_slot", Json(uint64_t(first_slot)));
    object.emplace_back("slot_count", Json(uint64_t(slot_count)));
    object.emplace_back("matched_slots", Json(uint64_t(matched_slots)));
    return Json(std::move(object));
}

std::vector<CodeDirectoryAudit> audit_code_directories(BytesView executable, const MachOLayout& layout) {
    return audit_directories(executable, layout, false);
}

std::vector<CodeDirectoryAudit> audit_pre_encryption_code_directories(BytesView executable,
                                                                      const MachOLayout& layout) {
    return audit_directories(executable, layout, true);
}

namespace detail {

std::array<uint8_t, 48> sha384(BytesView bytes) {
    uint64_t state[8] = {0xcbbb9d5dc1059ed8ull, 0x629a292a367cd507ull, 0x9159015a3070dd17ull, 0x152fecd8f70e5939ull,
                         0x67332667ffc00b31ull, 0x8eb44a8768581511ull, 0xdb0c2e0d64f98fa7ull, 0x47b5481dbefa4fa4ull};
    size_t full = bytes.size() / 128 * 128;
    for (size_t offset = 0; offset < full; offset += 128) sha512_block(state, bytes.data() + offset);
    uint8_t tail[256] = {};
    size_t rest = bytes.size() - full;
    if (rest) std::memcpy(tail, bytes.data() + full, rest);
    tail[rest] = 0x80;
    size_t tail_size = rest + 1 + 16 <= 128 ? 128 : 256;
    uint64_t bits_low = uint64_t(bytes.size()) << 3;
    uint64_t bits_high = uint64_t(bytes.size()) >> 61;
    store_be64(tail + tail_size - 16, bits_high);
    store_be64(tail + tail_size - 8, bits_low);
    for (size_t offset = 0; offset < tail_size; offset += 128) sha512_block(state, tail + offset);
    std::array<uint8_t, 48> digest{};
    for (int i = 0; i < 6; ++i) store_be64(digest.data() + i * 8, state[i]);
    return digest;
}

Bytes hash_code_page(uint8_t hash_type, BytesView bytes) {
    switch (hash_type) {
        case 1: {
            auto digest = crypto::sha1(bytes);
            return Bytes(digest.begin(), digest.end());
        }
        case 2:
        case 3: {
            auto digest = crypto::sha256(bytes);
            return Bytes(digest.begin(), digest.end());
        }
        case 4: {
            auto digest = sha384(bytes);
            return Bytes(digest.begin(), digest.end());
        }
        default: bailf("unsupported CodeDirectory hash type {}", hash_type);
    }
}

}  // namespace detail

}  // namespace ipa::fairplay
