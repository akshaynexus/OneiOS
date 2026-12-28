// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Hashes (SHA-256, SHA-1, MD5), HMAC, HKDF, PBKDF2, constant-time comparison,
// OS randomness, PEM / PKCS#8 / SEC1 key decoding, the P-256 ECDH entry points
// and the HPKE (RFC 9180) receiver. AES lives in crypto_aes.cpp, P-256
// arithmetic in crypto_p256.cpp, RSA verification in crypto_rsa.cpp.
#include "core/crypto.h"

#include <algorithm>
#include <atomic>
#include <cerrno>
#include <cstring>

#include "core/crypto_internal.h"
#include "core/der.h"
#include "core/error.h"

#if defined(__APPLE__)
#include <stdlib.h>  // arc4random_buf
#include <sys/sysctl.h>
#elif defined(__linux__)
#include <fcntl.h>
#include <sys/syscall.h>
#include <unistd.h>
#endif

#if defined(__aarch64__) && defined(__linux__)
#include <sys/auxv.h>
#ifndef HWCAP_AES
#define HWCAP_AES (1 << 3)
#endif
#ifndef HWCAP_SHA1
#define HWCAP_SHA1 (1 << 5)
#endif
#ifndef HWCAP_SHA2
#define HWCAP_SHA2 (1 << 6)
#endif
#endif

#if defined(__aarch64__) && (defined(__clang__) || defined(__GNUC__))
#include <arm_neon.h>
#define IPA_SHA2_ARM64 1
#define IPA_TARGET_SHA2 __attribute__((target("sha2")))
#else
#define IPA_SHA2_ARM64 0
#endif

namespace ipa::crypto {

// --- CPU features -------------------------------------------------------------
namespace detail {
namespace {

#if defined(__aarch64__) && defined(__APPLE__)
bool apple_feature(const char* name) {
    int value = 0;
    size_t size = sizeof value;
    if (sysctlbyname(name, &value, &size, nullptr, 0) != 0) return true;  // all Apple arm64 CPUs have it
    return value != 0;
}
#endif

std::atomic<bool>& acceleration_flag() {
    static std::atomic<bool> enabled{true};
    return enabled;
}

}  // namespace

bool hardware_aes_available() {
#if defined(__aarch64__) && defined(__APPLE__)
    static const bool available = apple_feature("hw.optional.arm.FEAT_AES");
    return available;
#elif defined(__aarch64__) && defined(__linux__)
    static const bool available = (getauxval(AT_HWCAP) & HWCAP_AES) != 0;
    return available;
#else
    return false;
#endif
}

bool hardware_sha256_available() {
#if defined(__aarch64__) && defined(__APPLE__)
    static const bool available = apple_feature("hw.optional.arm.FEAT_SHA256");
    return available;
#elif defined(__aarch64__) && defined(__linux__)
    static const bool available = (getauxval(AT_HWCAP) & HWCAP_SHA2) != 0;
    return available;
#else
    return false;
#endif
}

bool hardware_sha1_available() {
#if defined(__aarch64__) && defined(__APPLE__)
    static const bool available = apple_feature("hw.optional.arm.FEAT_SHA1");
    return available;
#elif defined(__aarch64__) && defined(__linux__)
    static const bool available = (getauxval(AT_HWCAP) & HWCAP_SHA1) != 0;
    return available;
#else
    return false;
#endif
}

void set_hardware_acceleration(bool enabled) { acceleration_flag().store(enabled, std::memory_order_relaxed); }
bool hardware_acceleration_enabled() { return acceleration_flag().load(std::memory_order_relaxed); }

}  // namespace detail

namespace {

inline uint32_t rotl(uint32_t x, int n) { return (x << n) | (x >> (32 - n)); }
inline uint32_t rotr(uint32_t x, int n) { return (x >> n) | (x << (32 - n)); }

// Shared Merkle-Damgard buffering for the 64-byte-block hashes.
template <typename Compress>
void md_update(uint8_t* buffer, size_t& used, uint64_t& length, const uint8_t* data, size_t size,
               Compress&& compress) {
    if (size == 0) return;
    if (size > (UINT64_MAX >> 3) - length) bail("hash input exceeds maximum length");
    length += size;
    if (used) {
        size_t take = std::min(64 - used, size);
        std::memcpy(buffer + used, data, take);
        used += take;
        data += take;
        size -= take;
        if (used < 64) return;
        compress(buffer, 1);
        used = 0;
    }
    if (size >= 64) {
        size_t blocks = size / 64;
        compress(data, blocks);
        data += blocks * 64;
        size -= blocks * 64;
    }
    if (size) {
        std::memcpy(buffer, data, size);
        used = size;
    }
}

template <typename Compress>
void md_finish(uint8_t* buffer, size_t used, uint64_t length, bool big_endian, Compress&& compress) {
    buffer[used++] = 0x80;
    if (used > 56) {
        std::memset(buffer + used, 0, 64 - used);
        compress(buffer, 1);
        used = 0;
    }
    std::memset(buffer + used, 0, 56 - used);
    if (big_endian)
        store_be64(buffer + 56, length * 8);
    else
        store_le64(buffer + 56, length * 8);
    compress(buffer, 1);
}

// --- SHA-256 ----------------------------------------------------------------
constexpr uint32_t kSha256K[64] = {
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
};

void sha256_blocks_portable(uint32_t state[8], const uint8_t* data, size_t blocks) {
    uint32_t w[64];
    for (; blocks; --blocks, data += 64) {
        for (int i = 0; i < 16; ++i) w[i] = be32(data + 4 * i);
        for (int i = 16; i < 64; ++i) {
            uint32_t s0 = rotr(w[i - 15], 7) ^ rotr(w[i - 15], 18) ^ (w[i - 15] >> 3);
            uint32_t s1 = rotr(w[i - 2], 17) ^ rotr(w[i - 2], 19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16] + s0 + w[i - 7] + s1;
        }
        uint32_t a = state[0], b = state[1], c = state[2], d = state[3];
        uint32_t e = state[4], f = state[5], g = state[6], h = state[7];
        for (int i = 0; i < 64; ++i) {
            uint32_t s1 = rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25);
            uint32_t ch = (e & f) ^ (~e & g);
            uint32_t t1 = h + s1 + ch + kSha256K[i] + w[i];
            uint32_t s0 = rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22);
            uint32_t maj = (a & b) ^ (a & c) ^ (b & c);
            uint32_t t2 = s0 + maj;
            h = g, g = f, f = e, e = d + t1, d = c, c = b, b = a, a = t1 + t2;
        }
        state[0] += a, state[1] += b, state[2] += c, state[3] += d;
        state[4] += e, state[5] += f, state[6] += g, state[7] += h;
    }
    secure_zero(w, sizeof w);
}

#if IPA_SHA2_ARM64
IPA_TARGET_SHA2 void sha256_blocks_arm64(uint32_t state[8], const uint8_t* data, size_t blocks) {
    uint32x4_t abcd = vld1q_u32(state);
    uint32x4_t efgh = vld1q_u32(state + 4);
    for (; blocks; --blocks, data += 64) {
        const uint32x4_t abcd_start = abcd, efgh_start = efgh;
        uint32x4_t m[4];
        for (int i = 0; i < 4; ++i) m[i] = vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(data + 16 * i)));
#if defined(__clang__)
#pragma clang loop unroll(full)
#elif defined(__GNUC__)
#pragma GCC unroll 16
#endif
        for (int i = 0; i < 16; ++i) {
            uint32x4_t wk = vaddq_u32(m[i & 3], vld1q_u32(kSha256K + 4 * i));
            uint32x4_t abcd_prev = abcd;
            abcd = vsha256hq_u32(abcd, efgh, wk);
            efgh = vsha256h2q_u32(efgh, abcd_prev, wk);
            if (i < 12)
                m[i & 3] = vsha256su1q_u32(vsha256su0q_u32(m[i & 3], m[(i + 1) & 3]), m[(i + 2) & 3],
                                           m[(i + 3) & 3]);
        }
        abcd = vaddq_u32(abcd, abcd_start);
        efgh = vaddq_u32(efgh, efgh_start);
    }
    vst1q_u32(state, abcd);
    vst1q_u32(state + 4, efgh);
}
#endif

constexpr uint32_t kSha256Init[8] = {0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                                     0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19};

}  // namespace

void detail::sha256_compress(uint32_t state[8], const uint8_t* data, size_t blocks) {
#if IPA_SHA2_ARM64
    if (hardware_sha256_available() && hardware_acceleration_enabled()) {
        sha256_blocks_arm64(state, data, blocks);
        return;
    }
#endif
    sha256_blocks_portable(state, data, blocks);
}

Sha256::Sha256() { std::memcpy(state_, kSha256Init, sizeof state_); }

void Sha256::update(const uint8_t* data, size_t size) {
    md_update(buffer_, used_, length_, data, size,
              [this](const uint8_t* block, size_t n) { detail::sha256_compress(state_, block, n); });
}

std::array<uint8_t, 32> Sha256::finish() {
    md_finish(buffer_, used_, length_, true,
              [this](const uint8_t* block, size_t n) { detail::sha256_compress(state_, block, n); });
    std::array<uint8_t, 32> out;
    for (int i = 0; i < 8; ++i) store_be32(out.data() + 4 * i, state_[i]);
    secure_zero(buffer_, sizeof buffer_);
    *this = Sha256();
    return out;
}

void Sha256::clear() {
    secure_zero(state_, sizeof state_);
    secure_zero(buffer_, sizeof buffer_);
    length_ = 0;
    used_ = 0;
}

// --- SHA-1 ------------------------------------------------------------------
namespace {
#if IPA_SHA2_ARM64
// ARMv8 SHA-1 instructions: 20 groups of 4 rounds. Group g uses sha1c/p/m
// with K[g/5]; message words are expanded with sha1su0/sha1su1.
IPA_TARGET_SHA2 void sha1_blocks_arm64(uint32_t state[5], const uint8_t* data, size_t blocks) {
    const uint32x4_t k[4] = {vdupq_n_u32(0x5a827999), vdupq_n_u32(0x6ed9eba1), vdupq_n_u32(0x8f1bbcdc),
                             vdupq_n_u32(0xca62c1d6)};
    uint32x4_t abcd = vld1q_u32(state);
    uint32_t e = state[4];
    for (; blocks; --blocks, data += 64) {
        const uint32x4_t abcd_start = abcd;
        const uint32_t e_start = e;
        uint32x4_t m[4];
        for (int i = 0; i < 4; ++i) m[i] = vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(data + 16 * i)));
        uint32x4_t wk[2] = {vaddq_u32(m[0], k[0]), vaddq_u32(m[1], k[0])};
#if defined(__clang__)
#pragma clang loop unroll(full)
#elif defined(__GNUC__)
#pragma GCC unroll 20
#endif
        for (int g = 0; g < 20; ++g) {
            uint32_t e_next = vsha1h_u32(vgetq_lane_u32(abcd, 0));
            if (g < 5) abcd = vsha1cq_u32(abcd, e, wk[g & 1]);
            else if (g < 10 || g >= 15) abcd = vsha1pq_u32(abcd, e, wk[g & 1]);
            else abcd = vsha1mq_u32(abcd, e, wk[g & 1]);
            e = e_next;
            if (g + 2 < 20) wk[g & 1] = vaddq_u32(m[(g + 2) & 3], k[(g + 2) / 5]);
            if (g >= 1 && g <= 16) m[(g - 1) & 3] = vsha1su1q_u32(m[(g - 1) & 3], m[(g + 2) & 3]);
            if (g <= 15) m[g & 3] = vsha1su0q_u32(m[g & 3], m[(g + 1) & 3], m[(g + 2) & 3]);
        }
        abcd = vaddq_u32(abcd, abcd_start);
        e += e_start;
    }
    vst1q_u32(state, abcd);
    state[4] = e;
}
#endif

void sha1_blocks_portable(uint32_t state[5], const uint8_t* data, size_t blocks) {
    uint32_t w[80];
    for (; blocks; --blocks, data += 64) {
        for (int i = 0; i < 16; ++i) w[i] = be32(data + 4 * i);
        for (int i = 16; i < 80; ++i) w[i] = rotl(w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16], 1);
        uint32_t a = state[0], b = state[1], c = state[2], d = state[3], e = state[4];
        for (int i = 0; i < 80; ++i) {
            uint32_t f, k;
            if (i < 20) {
                f = (b & c) | (~b & d);
                k = 0x5a827999;
            } else if (i < 40) {
                f = b ^ c ^ d;
                k = 0x6ed9eba1;
            } else if (i < 60) {
                f = (b & c) | (b & d) | (c & d);
                k = 0x8f1bbcdc;
            } else {
                f = b ^ c ^ d;
                k = 0xca62c1d6;
            }
            uint32_t t = rotl(a, 5) + f + e + k + w[i];
            e = d, d = c, c = rotl(b, 30), b = a, a = t;
        }
        state[0] += a, state[1] += b, state[2] += c, state[3] += d, state[4] += e;
    }
    secure_zero(w, sizeof w);
}
void sha1_blocks(uint32_t state[5], const uint8_t* data, size_t blocks) {
#if IPA_SHA2_ARM64
    if (detail::hardware_sha1_available() && detail::hardware_acceleration_enabled()) {
        sha1_blocks_arm64(state, data, blocks);
        return;
    }
#endif
    sha1_blocks_portable(state, data, blocks);
}
}  // namespace

Sha1::Sha1() {
    state_[0] = 0x67452301;
    state_[1] = 0xefcdab89;
    state_[2] = 0x98badcfe;
    state_[3] = 0x10325476;
    state_[4] = 0xc3d2e1f0;
}

void Sha1::update(const uint8_t* data, size_t size) {
    md_update(buffer_, used_, length_, data, size,
              [this](const uint8_t* block, size_t n) { sha1_blocks(state_, block, n); });
}

std::array<uint8_t, 20> Sha1::finish() {
    md_finish(buffer_, used_, length_, true,
              [this](const uint8_t* block, size_t n) { sha1_blocks(state_, block, n); });
    std::array<uint8_t, 20> out;
    for (int i = 0; i < 5; ++i) store_be32(out.data() + 4 * i, state_[i]);
    secure_zero(buffer_, sizeof buffer_);
    *this = Sha1();
    return out;
}

// --- MD5 ------------------------------------------------------------------
namespace {
constexpr uint32_t kMd5T[64] = {
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
    0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
    0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
    0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
    0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
    0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
    0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
};
constexpr int kMd5Shift[64] = {7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22,
                               5, 9,  14, 20, 5, 9,  14, 20, 5, 9,  14, 20, 5, 9,  14, 20,
                               4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
                               6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21};

void md5_blocks(uint32_t state[4], const uint8_t* data, size_t blocks) {
    uint32_t m[16];
    for (; blocks; --blocks, data += 64) {
        for (int i = 0; i < 16; ++i) m[i] = le32(data + 4 * i);
        uint32_t a = state[0], b = state[1], c = state[2], d = state[3];
        for (int i = 0; i < 64; ++i) {
            uint32_t f;
            int g;
            if (i < 16) {
                f = (b & c) | (~b & d);
                g = i;
            } else if (i < 32) {
                f = (d & b) | (~d & c);
                g = (5 * i + 1) % 16;
            } else if (i < 48) {
                f = b ^ c ^ d;
                g = (3 * i + 5) % 16;
            } else {
                f = c ^ (b | ~d);
                g = (7 * i) % 16;
            }
            uint32_t next = b + rotl(a + f + kMd5T[i] + m[g], kMd5Shift[i]);
            a = d, d = c, c = b, b = next;
        }
        state[0] += a, state[1] += b, state[2] += c, state[3] += d;
    }
    secure_zero(m, sizeof m);
}
}  // namespace

Md5::Md5() {
    state_[0] = 0x67452301;
    state_[1] = 0xefcdab89;
    state_[2] = 0x98badcfe;
    state_[3] = 0x10325476;
}

void Md5::update(const uint8_t* data, size_t size) {
    md_update(buffer_, used_, length_, data, size,
              [this](const uint8_t* block, size_t n) { md5_blocks(state_, block, n); });
}

std::array<uint8_t, 16> Md5::finish() {
    md_finish(buffer_, used_, length_, false,
              [this](const uint8_t* block, size_t n) { md5_blocks(state_, block, n); });
    std::array<uint8_t, 16> out;
    for (int i = 0; i < 4; ++i) store_le32(out.data() + 4 * i, state_[i]);
    secure_zero(buffer_, sizeof buffer_);
    *this = Md5();
    return out;
}

std::array<uint8_t, 32> sha256(BytesView data) {
    Sha256 hash;
    hash.update(data);
    return hash.finish();
}

std::array<uint8_t, 20> sha1(BytesView data) {
    Sha1 hash;
    hash.update(data);
    return hash.finish();
}

std::array<uint8_t, 16> md5(BytesView data) {
    Md5 hash;
    hash.update(data);
    return hash.finish();
}

std::string sha256_hex(BytesView data) {
    auto digest = sha256(data);
    return hex_lower(digest);
}

// --- HMAC -----------------------------------------------------------------
namespace {

// Keyed inner/outer states; copies are cheap, which PBKDF2 and HKDF exploit.
template <typename Hash>
class Hmac {
public:
    static constexpr size_t kSize = Hash::kDigestSize;
    explicit Hmac(BytesView key) {
        uint8_t block[64] = {};
        if (key.size() > 64) {
            Hash h;
            h.update(key);
            auto digest = h.finish();
            std::memcpy(block, digest.data(), digest.size());
            secure_zero(digest.data(), digest.size());
        } else if (!key.empty()) {
            std::memcpy(block, key.data(), key.size());
        }
        uint8_t pad[64];
        for (int i = 0; i < 64; ++i) pad[i] = block[i] ^ 0x36;
        inner_.update(pad, 64);
        for (int i = 0; i < 64; ++i) pad[i] = block[i] ^ 0x5c;
        outer_.update(pad, 64);
        secure_zero(pad, sizeof pad);
        secure_zero(block, sizeof block);
    }
    ~Hmac() {
        secure_zero(&inner_, sizeof inner_);
        secure_zero(&outer_, sizeof outer_);
    }
    Hmac(const Hmac&) = default;
    Hmac& operator=(const Hmac&) = default;

    void update(const uint8_t* data, size_t size) { inner_.update(data, size); }
    void update(BytesView data) { inner_.update(data.data(), data.size()); }
    std::array<uint8_t, kSize> finish() {
        auto inner = inner_.finish();
        outer_.update(inner.data(), inner.size());
        secure_zero(inner.data(), inner.size());
        return outer_.finish();
    }

private:
    Hash inner_;
    Hash outer_;
};

template <typename Hash>
std::array<uint8_t, Hash::kDigestSize> hmac(BytesView key, BytesView data) {
    Hmac<Hash> mac(key);
    mac.update(data);
    return mac.finish();
}

}  // namespace

HmacSha256::HmacSha256(BytesView key) {
    uint8_t block[64] = {};
    if (key.size() > 64) {
        auto digest = sha256(key);
        std::memcpy(block, digest.data(), digest.size());
        secure_zero(digest.data(), digest.size());
    } else if (!key.empty()) {
        std::memcpy(block, key.data(), key.size());
    }
    uint8_t pad[64];
    for (int i = 0; i < 64; ++i) pad[i] = block[i] ^ 0x36;
    inner_.update(pad, 64);
    for (int i = 0; i < 64; ++i) outer_key_[i] = block[i] ^ 0x5c;
    secure_zero(pad, sizeof pad);
    secure_zero(block, sizeof block);
}

HmacSha256::~HmacSha256() {
    inner_.clear();
    secure_zero(outer_key_, sizeof outer_key_);
}

std::array<uint8_t, 32> HmacSha256::finish() {
    auto inner = inner_.finish();
    inner_.clear();
    Sha256 outer;
    outer.update(outer_key_, 64);
    outer.update(inner.data(), inner.size());
    secure_zero(inner.data(), inner.size());
    secure_zero(outer_key_, sizeof outer_key_);
    auto digest = outer.finish();
    outer.clear();
    return digest;
}

std::array<uint8_t, 32> hmac_sha256(BytesView key, BytesView data) { return hmac<Sha256>(key, data); }
std::array<uint8_t, 20> hmac_sha1(BytesView key, BytesView data) { return hmac<Sha1>(key, data); }

// --- HKDF (RFC 5869) ------------------------------------------------------------
Bytes hkdf_sha256_extract(BytesView salt, BytesView ikm) {
    // An absent salt is HashLen zero bytes, which HMAC pads identically to an empty key.
    auto prk = hmac<Sha256>(salt, ikm);
    Bytes out(prk.begin(), prk.end());
    secure_zero(prk.data(), prk.size());
    return out;
}

Bytes hkdf_sha256_expand(BytesView prk, BytesView info, size_t length) {
    if (length > 255 * Sha256::kDigestSize) bail("HKDF-SHA256 output length is too large");
    const Hmac<Sha256> keyed(prk);
    Bytes out(length);
    std::array<uint8_t, 32> t{};
    size_t t_size = 0;
    for (size_t offset = 0, counter = 1; offset < length; offset += 32, ++counter) {
        Hmac<Sha256> mac = keyed;
        mac.update(t.data(), t_size);
        mac.update(info);
        uint8_t c = uint8_t(counter);
        mac.update(&c, 1);
        t = mac.finish();
        t_size = t.size();
        std::memcpy(out.data() + offset, t.data(), std::min<size_t>(32, length - offset));
    }
    secure_zero(t.data(), t.size());
    return out;
}

Bytes hkdf_sha256(BytesView ikm, BytesView salt, BytesView info, size_t length) {
    if (length > 255 * Sha256::kDigestSize) bail("HKDF-SHA256 output length is too large");
    Bytes prk = hkdf_sha256_extract(salt, ikm);
    Bytes out = hkdf_sha256_expand(prk, info, length);
    secure_zero(prk);
    return out;
}

bool constant_time_equal(BytesView a, BytesView b) {
    if (a.size() != b.size()) return false;
    volatile uint8_t diff = 0;
    for (size_t i = 0; i < a.size(); ++i) diff = diff | uint8_t(a[i] ^ b[i]);
    return diff == 0;
}

// --- Randomness -----------------------------------------------------------
void random_bytes(uint8_t* out, size_t size) {
    if (size == 0) return;
#if defined(__APPLE__)
    arc4random_buf(out, size);
#elif defined(__linux__)
    bool use_urandom = false;
    while (size && !use_urandom) {
        long got = syscall(SYS_getrandom, out, std::min<size_t>(size, 1 << 20), 0);
        if (got < 0) {
            if (errno == EINTR) continue;
            if (errno == ENOSYS || errno == EPERM) {
                use_urandom = true;
                break;
            }
            bail_errno("read operating system randomness");
        }
        out += got;
        size -= size_t(got);
    }
    if (size) {
        int fd = ::open("/dev/urandom", O_RDONLY | O_CLOEXEC);
        if (fd < 0) bail_errno("open /dev/urandom");
        while (size) {
            ssize_t got = ::read(fd, out, size);
            if (got < 0 && errno == EINTR) continue;
            if (got <= 0) {
                int err = got < 0 ? errno : EIO;
                ::close(fd);
                bail_errno("read /dev/urandom", err);
            }
            out += got;
            size -= size_t(got);
        }
        ::close(fd);
    }
#else
#error "random_bytes: unsupported platform"
#endif
}

Bytes random_bytes(size_t size) {
    Bytes out(size);
    random_bytes(out.data(), size);
    return out;
}

// --- P-256 entry points ---------------------------------------------------
namespace {
void check_scalar(BytesView scalar) {
    if (scalar.size() != 32) bailf("invalid P-256 private scalar length {} (expected 32)", scalar.size());
    if (!detail::p256_scalar_valid(scalar)) bail("invalid P-256 private scalar (must be in [1, n-1])");
}
}  // namespace

Bytes p256_ecdh(BytesView private_scalar, BytesView public_point) {
    check_scalar(private_scalar);
    Bytes point = detail::p256_decode_point(public_point);
    Bytes shared = detail::p256_multiply(private_scalar, point);
    Bytes x(shared.begin() + 1, shared.begin() + 33);
    secure_zero(shared);
    return x;
}

Bytes p256_public_key(BytesView private_scalar) {
    check_scalar(private_scalar);
    return detail::p256_multiply_base(private_scalar);
}

// --- PEM / PKCS#8 / SEC1 ------------------------------------------------------
Bytes pem_decode(std::string_view pem, std::string_view label) {
    std::string begin = "-----BEGIN " + std::string(label) + "-----";
    std::string end = "-----END " + std::string(label) + "-----";
    size_t start = pem.find(begin);
    if (start == std::string_view::npos) bailf("PEM data has no {} block", label);
    start += begin.size();
    size_t stop = pem.find(end, start);
    if (stop == std::string_view::npos) bailf("PEM {} block has no end marker", label);
    std::string_view body = pem.substr(start, stop - start);
    Bytes der = with_context("decode PEM base64 body", [&] { return base64_decode(body); });
    if (der.empty()) bailf("PEM {} block is empty", label);
    return der;
}

namespace {

constexpr std::string_view kOidEcPublicKey = "1.2.840.10045.2.1";
constexpr std::string_view kOidPrime256v1 = "1.2.840.10045.3.1.7";

void check_p256_curve_oid(BytesView oid) {
    std::string name = der::oid_to_string(oid);
    if (name != kOidPrime256v1) bailf("unsupported elliptic curve {} (expected P-256 {})", name, kOidPrime256v1);
}

// SEC1 ECPrivateKey (RFC 5915) -> 32-byte scalar, validating optional
// parameters and public key the same way the RustCrypto `sec1`/`p256` crates do.
Bytes sec1_scalar(BytesView der_bytes) {
    der::Reader outer(der_bytes);
    der::Element sequence = outer.expect(der::kSequence);
    outer.finish();
    der::Reader reader(sequence.value);
    BytesView version = der::unsigned_integer(reader.expect(der::kInteger));
    if (version.size() != 1 || version[0] != 1) bail("unsupported EC private key version");
    BytesView secret = reader.expect(der::kOctetString).value;
    if (secret.size() < 24 || secret.size() > 32) bailf("invalid EC private key length {}", secret.size());
    Bytes scalar(32, 0);
    std::memcpy(scalar.data() + (32 - secret.size()), secret.data(), secret.size());
    if (auto parameters = reader.optional(0xa0)) {
        der::Reader inner(parameters->value);
        check_p256_curve_oid(inner.expect(der::kOid).value);
        inner.finish();
    }
    std::optional<der::Element> public_key = reader.optional(0xa1);
    reader.finish();
    if (!detail::p256_scalar_valid(scalar)) {
        secure_zero(scalar);
        bail("invalid P-256 private scalar (must be in [1, n-1])");
    }
    if (public_key) {
        der::Reader inner(public_key->value);
        BytesView encoded = der::bit_string(inner.expect(der::kBitString));
        inner.finish();
        Bytes embedded = detail::p256_decode_point(encoded);
        Bytes derived = detail::p256_multiply_base(scalar);
        if (!equal(embedded, derived)) {
            secure_zero(scalar);
            bail("EC private key does not match its embedded public key");
        }
    }
    return scalar;
}

}  // namespace

Bytes p256_private_scalar_from_der(BytesView der_bytes) {
    der::Reader top(der_bytes);
    der::Element sequence = top.expect(der::kSequence);
    top.finish();
    der::Reader reader(sequence.value);
    der::Element version = reader.expect(der::kInteger);
    std::optional<der::Element> next = reader.peek();
    if (next && next->tag == der::kOctetString) return sec1_scalar(der_bytes);  // SEC1 "EC PRIVATE KEY"

    // PKCS#8 PrivateKeyInfo / OneAsymmetricKey (RFC 5958).
    BytesView v = der::unsigned_integer(version);
    if (v.size() != 1 || v[0] > 1) bail("unsupported PKCS#8 version");
    der::Element algorithm = reader.expect(der::kSequence);
    {
        der::Reader alg(algorithm.value);
        std::string oid = der::oid_to_string(alg.expect(der::kOid).value);
        if (oid != kOidEcPublicKey) bailf("PKCS#8 key algorithm {} is not id-ecPublicKey", oid);
        check_p256_curve_oid(alg.expect(der::kOid).value);
        alg.finish();
    }
    BytesView private_key = reader.expect(der::kOctetString).value;
    reader.optional(0xa0);  // attributes
    if (v[0] == 1) reader.optional(0x81);  // publicKey [1] IMPLICIT BIT STRING (v2 only)
    reader.finish();
    return sec1_scalar(private_key);
}

// --- HPKE (RFC 9180) --------------------------------------------------------
namespace detail {
namespace {

constexpr std::string_view kHpkeVersion = "HPKE-v1";
constexpr uint16_t kKemP256Sha256 = 0x0010;
constexpr uint16_t kKdfHkdfSha256 = 0x0001;

Bytes labeled_extract(BytesView suite_id, BytesView salt, std::string_view label, BytesView ikm) {
    Bytes labeled;
    append(labeled, kHpkeVersion);
    append(labeled, suite_id);
    append(labeled, label);
    append(labeled, ikm);
    Bytes prk = hkdf_sha256_extract(salt, labeled);
    secure_zero(labeled);
    return prk;
}

Bytes labeled_expand(BytesView suite_id, BytesView prk, std::string_view label, BytesView info, size_t length) {
    Bytes labeled;
    put_be16(labeled, uint16_t(length));
    append(labeled, kHpkeVersion);
    append(labeled, suite_id);
    append(labeled, label);
    append(labeled, info);
    return hkdf_sha256_expand(prk, labeled, length);
}

}  // namespace

HpkeReceiverContext hpke_p256_setup_receiver(uint16_t aead_id, BytesView recipient_private_scalar,
                                             BytesView encapsulated_key, BytesView info) {
    size_t key_size;
    if (aead_id == kHpkeAeadAes128Gcm)
        key_size = 16;
    else if (aead_id == kHpkeAeadAes256Gcm)
        key_size = 32;
    else
        bailf("unsupported HPKE AEAD id {}", aead_id);
    if (encapsulated_key.size() != 65 || encapsulated_key[0] != 0x04)
        bail("invalid HPKE encapsulated key (expected an uncompressed P-256 point)");
    check_scalar(recipient_private_scalar);

    // DHKEM(P-256, HKDF-SHA256) Decap.
    SecretBytes dh(p256_ecdh(recipient_private_scalar, encapsulated_key));
    Bytes recipient_public = p256_public_key(recipient_private_scalar);
    Bytes kem_context(encapsulated_key.begin(), encapsulated_key.end());
    append(kem_context, recipient_public);
    Bytes kem_suite = to_bytes("KEM");
    put_be16(kem_suite, kKemP256Sha256);
    SecretBytes eae_prk(labeled_extract(kem_suite, {}, "eae_prk", dh));
    HpkeReceiverContext context;
    context.aead_id = aead_id;
    context.shared_secret = SecretBytes(labeled_expand(kem_suite, eae_prk, "shared_secret", kem_context, 32));

    // KeySchedule (mode_base, empty PSK and PSK id).
    Bytes suite = to_bytes("HPKE");
    put_be16(suite, kKemP256Sha256);
    put_be16(suite, kKdfHkdfSha256);
    put_be16(suite, aead_id);
    Bytes psk_id_hash = labeled_extract(suite, {}, "psk_id_hash", {});
    Bytes info_hash = labeled_extract(suite, {}, "info_hash", info);
    Bytes schedule_context{0x00};
    append(schedule_context, psk_id_hash);
    append(schedule_context, info_hash);
    SecretBytes secret(labeled_extract(suite, context.shared_secret, "secret", {}));
    context.key = SecretBytes(labeled_expand(suite, secret, "key", schedule_context, key_size));
    context.base_nonce = SecretBytes(labeled_expand(suite, secret, "base_nonce", schedule_context, 12));
    return context;
}

Bytes hpke_open(const HpkeReceiverContext& context, uint64_t sequence, BytesView aad, BytesView ciphertext) {
    if (context.base_nonce.size() != 12) bail("HPKE context is not initialized");
    uint8_t nonce[12];
    std::memcpy(nonce, context.base_nonce.data(), 12);
    for (int i = 0; i < 8; ++i) nonce[11 - i] ^= uint8_t(sequence >> (8 * i));
    Bytes plain = with_context("HPKE open failed", [&] {
        return aes_gcm_decrypt(context.key, BytesView(nonce, 12), ciphertext, aad);
    });
    secure_zero(nonce, sizeof nonce);
    return plain;
}

}  // namespace detail

Bytes hpke_p256_aes256gcm_open(BytesView recipient_private_scalar, BytesView encapsulated_key, BytesView info,
                               BytesView aad, BytesView ciphertext) {
    auto context = detail::hpke_p256_setup_receiver(detail::kHpkeAeadAes256Gcm, recipient_private_scalar,
                                                    encapsulated_key, info);
    return detail::hpke_open(context, 0, aad, ciphertext);
}

}  // namespace ipa::crypto
