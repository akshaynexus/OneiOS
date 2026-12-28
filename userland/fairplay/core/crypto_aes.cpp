// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// AES (FIPS 197) block cipher, CTR/CBC/ECB modes, GCM (SP 800-38D) and
// RFC 3394 key wrap.
//
// Two implementations share one round-key layout (the FIPS 197 expanded key as
// bytes, and the "equivalent inverse cipher" decryption schedule):
//  - ARMv8 Cryptography Extensions (AESE/AESMC/AESD/AESIMC) on arm64 when the
//    CPU reports them (every Pixel / Apple silicon device), with 8-way
//    interleaved CTR and 4-way CBC-decrypt/ECB pipelines;
//  - a portable 32-bit table implementation (one 1 KiB table per direction,
//    rotations for the other columns) everywhere else.
#include <algorithm>
#include <cstring>

#include "core/crypto.h"
#include "core/crypto_internal.h"
#include "core/error.h"

#if defined(__aarch64__) && (defined(__clang__) || defined(__GNUC__))
#include <arm_neon.h>
#define IPA_AES_ARM64 1
#define IPA_TARGET_AES __attribute__((target("aes")))
#else
#define IPA_AES_ARM64 0
#endif

namespace ipa::crypto {
namespace {

// --- Tables (generated at compile time from the GF(2^8) definition) -------
constexpr uint8_t xtime(uint8_t x) { return uint8_t((x << 1) ^ ((x & 0x80) ? 0x1b : 0)); }
constexpr uint8_t gf_mul(uint8_t a, uint8_t b) {
    uint8_t r = 0;
    for (int i = 0; i < 8; ++i) {
        if (b & 1) r ^= a;
        a = xtime(a);
        b >>= 1;
    }
    return r;
}
constexpr uint8_t rotl8(uint8_t x, int s) { return uint8_t((x << s) | (x >> (8 - s))); }

struct AesTables {
    uint8_t sbox[256];
    uint8_t inv_sbox[256];
    uint32_t te[256];  // S[x] . (02, 01, 01, 03) as a big-endian column
    uint32_t td[256];  // Si[x] . (0e, 09, 0d, 0b)
};

constexpr AesTables make_tables() {
    AesTables t{};
    uint8_t exp[256] = {};
    uint8_t log[256] = {};
    uint8_t x = 1;
    for (int i = 0; i < 255; ++i) {  // 3 generates GF(2^8)*
        exp[i] = x;
        log[x] = uint8_t(i);
        x = uint8_t(x ^ xtime(x));
    }
    for (int i = 0; i < 256; ++i) {
        uint8_t inv = i == 0 ? 0 : exp[(255 - log[i]) % 255];
        uint8_t s = uint8_t(inv ^ rotl8(inv, 1) ^ rotl8(inv, 2) ^ rotl8(inv, 3) ^ rotl8(inv, 4) ^ 0x63);
        t.sbox[i] = s;
        t.inv_sbox[s] = uint8_t(i);
    }
    for (int i = 0; i < 256; ++i) {
        uint8_t s = t.sbox[i];
        t.te[i] = uint32_t(gf_mul(s, 2)) << 24 | uint32_t(s) << 16 | uint32_t(s) << 8 | gf_mul(s, 3);
        uint8_t v = t.inv_sbox[i];
        t.td[i] = uint32_t(gf_mul(v, 14)) << 24 | uint32_t(gf_mul(v, 9)) << 16 |
                  uint32_t(gf_mul(v, 13)) << 8 | gf_mul(v, 11);
    }
    return t;
}

constexpr AesTables kTables = make_tables();
static_assert(kTables.sbox[0x00] == 0x63 && kTables.sbox[0x01] == 0x7c && kTables.sbox[0x53] == 0xed &&
              kTables.sbox[0xff] == 0x16 && kTables.inv_sbox[0x63] == 0x00);
static_assert(kTables.te[0] == 0xc66363a5u && kTables.td[0] == 0x51f4a750u);

constexpr const uint32_t* T = kTables.te;
constexpr const uint32_t* D = kTables.td;
constexpr const uint8_t* S = kTables.sbox;
constexpr const uint8_t* SI = kTables.inv_sbox;

inline uint32_t ror(uint32_t x, int n) { return (x >> n) | (x << (32 - n)); }

const uint8_t* bytes_of(const uint32_t* words) { return reinterpret_cast<const uint8_t*>(words); }
uint8_t* bytes_of(uint32_t* words) { return reinterpret_cast<uint8_t*>(words); }

// --- Portable implementation ------------------------------------------------
void sw_encrypt(const uint8_t* rk, int rounds, const uint8_t* in, uint8_t* out) {
    uint32_t s0 = be32(in) ^ be32(rk), s1 = be32(in + 4) ^ be32(rk + 4);
    uint32_t s2 = be32(in + 8) ^ be32(rk + 8), s3 = be32(in + 12) ^ be32(rk + 12);
    const uint8_t* k = rk + 16;
    for (int r = 1; r < rounds; ++r, k += 16) {
        uint32_t t0 = T[s0 >> 24] ^ ror(T[(s1 >> 16) & 0xff], 8) ^ ror(T[(s2 >> 8) & 0xff], 16) ^
                      ror(T[s3 & 0xff], 24) ^ be32(k);
        uint32_t t1 = T[s1 >> 24] ^ ror(T[(s2 >> 16) & 0xff], 8) ^ ror(T[(s3 >> 8) & 0xff], 16) ^
                      ror(T[s0 & 0xff], 24) ^ be32(k + 4);
        uint32_t t2 = T[s2 >> 24] ^ ror(T[(s3 >> 16) & 0xff], 8) ^ ror(T[(s0 >> 8) & 0xff], 16) ^
                      ror(T[s1 & 0xff], 24) ^ be32(k + 8);
        uint32_t t3 = T[s3 >> 24] ^ ror(T[(s0 >> 16) & 0xff], 8) ^ ror(T[(s1 >> 8) & 0xff], 16) ^
                      ror(T[s2 & 0xff], 24) ^ be32(k + 12);
        s0 = t0, s1 = t1, s2 = t2, s3 = t3;
    }
    auto last = [](uint32_t a, uint32_t b, uint32_t c, uint32_t d) {
        return uint32_t(S[a >> 24]) << 24 | uint32_t(S[(b >> 16) & 0xff]) << 16 |
               uint32_t(S[(c >> 8) & 0xff]) << 8 | S[d & 0xff];
    };
    store_be32(out, last(s0, s1, s2, s3) ^ be32(k));
    store_be32(out + 4, last(s1, s2, s3, s0) ^ be32(k + 4));
    store_be32(out + 8, last(s2, s3, s0, s1) ^ be32(k + 8));
    store_be32(out + 12, last(s3, s0, s1, s2) ^ be32(k + 12));
}

void sw_decrypt(const uint8_t* dk, int rounds, const uint8_t* in, uint8_t* out) {
    uint32_t s0 = be32(in) ^ be32(dk), s1 = be32(in + 4) ^ be32(dk + 4);
    uint32_t s2 = be32(in + 8) ^ be32(dk + 8), s3 = be32(in + 12) ^ be32(dk + 12);
    const uint8_t* k = dk + 16;
    for (int r = 1; r < rounds; ++r, k += 16) {
        uint32_t t0 = D[s0 >> 24] ^ ror(D[(s3 >> 16) & 0xff], 8) ^ ror(D[(s2 >> 8) & 0xff], 16) ^
                      ror(D[s1 & 0xff], 24) ^ be32(k);
        uint32_t t1 = D[s1 >> 24] ^ ror(D[(s0 >> 16) & 0xff], 8) ^ ror(D[(s3 >> 8) & 0xff], 16) ^
                      ror(D[s2 & 0xff], 24) ^ be32(k + 4);
        uint32_t t2 = D[s2 >> 24] ^ ror(D[(s1 >> 16) & 0xff], 8) ^ ror(D[(s0 >> 8) & 0xff], 16) ^
                      ror(D[s3 & 0xff], 24) ^ be32(k + 8);
        uint32_t t3 = D[s3 >> 24] ^ ror(D[(s2 >> 16) & 0xff], 8) ^ ror(D[(s1 >> 8) & 0xff], 16) ^
                      ror(D[s0 & 0xff], 24) ^ be32(k + 12);
        s0 = t0, s1 = t1, s2 = t2, s3 = t3;
    }
    auto last = [](uint32_t a, uint32_t b, uint32_t c, uint32_t d) {
        return uint32_t(SI[a >> 24]) << 24 | uint32_t(SI[(b >> 16) & 0xff]) << 16 |
               uint32_t(SI[(c >> 8) & 0xff]) << 8 | SI[d & 0xff];
    };
    store_be32(out, last(s0, s3, s2, s1) ^ be32(k));
    store_be32(out + 4, last(s1, s0, s3, s2) ^ be32(k + 4));
    store_be32(out + 8, last(s2, s1, s0, s3) ^ be32(k + 8));
    store_be32(out + 12, last(s3, s2, s1, s0) ^ be32(k + 12));
}

inline void xor16(uint8_t* out, const uint8_t* a, const uint8_t* b) {
    uint64_t a0, a1, b0, b1;
    std::memcpy(&a0, a, 8);
    std::memcpy(&a1, a + 8, 8);
    std::memcpy(&b0, b, 8);
    std::memcpy(&b1, b + 8, 8);
    a0 ^= b0;
    a1 ^= b1;
    std::memcpy(out, &a0, 8);
    std::memcpy(out + 8, &a1, 8);
}

inline void add128(uint64_t& hi, uint64_t& lo, uint64_t n) {
    uint64_t old = lo;
    lo += n;
    hi += lo < old;
}

// --- ARMv8 Cryptography Extensions ------------------------------------------
#if IPA_AES_ARM64
template <int R>
IPA_TARGET_AES inline void hw_load(const uint8_t* rk, uint8x16_t (&k)[R + 1]) {
    for (int i = 0; i <= R; ++i) k[i] = vld1q_u8(rk + 16 * i);
}

template <int R>
IPA_TARGET_AES inline uint8x16_t hw_enc1(uint8x16_t b, const uint8x16_t (&k)[R + 1]) {
    for (int r = 0; r < R - 1; ++r) b = vaesmcq_u8(vaeseq_u8(b, k[r]));
    return veorq_u8(vaeseq_u8(b, k[R - 1]), k[R]);
}

template <int R>
IPA_TARGET_AES inline uint8x16_t hw_dec1(uint8x16_t b, const uint8x16_t (&k)[R + 1]) {
    for (int r = 0; r < R - 1; ++r) b = vaesimcq_u8(vaesdq_u8(b, k[r]));
    return veorq_u8(vaesdq_u8(b, k[R - 1]), k[R]);
}

IPA_TARGET_AES inline uint8x16_t hw_counter(uint64_t hi, uint64_t lo) {
    return vrev64q_u8(vreinterpretq_u8_u64(vcombine_u64(vcreate_u64(hi), vcreate_u64(lo))));
}

template <int R>
IPA_TARGET_AES void hw_block(const uint8_t* rk, const uint8_t* in, uint8_t* out, bool decrypt) {
    uint8x16_t k[R + 1];
    hw_load<R>(rk, k);
    uint8x16_t b = vld1q_u8(in);
    vst1q_u8(out, decrypt ? hw_dec1<R>(b, k) : hw_enc1<R>(b, k));
}

template <int R>
IPA_TARGET_AES void hw_ctr(const uint8_t* rk, uint64_t& hi, uint64_t& lo, const uint8_t* in, uint8_t* out,
                           size_t blocks) {
    uint8x16_t k[R + 1];
    hw_load<R>(rk, k);
    while (blocks >= 8) {
        uint8x16_t b[8];
        for (int j = 0; j < 8; ++j) {
            uint64_t l = lo + uint64_t(j);
            b[j] = hw_counter(hi + (l < lo), l);
        }
        add128(hi, lo, 8);
        for (int r = 0; r < R - 1; ++r)
            for (int j = 0; j < 8; ++j) b[j] = vaesmcq_u8(vaeseq_u8(b[j], k[r]));
        for (int j = 0; j < 8; ++j) {
            uint8x16_t ks = veorq_u8(vaeseq_u8(b[j], k[R - 1]), k[R]);
            vst1q_u8(out + 16 * j, veorq_u8(ks, vld1q_u8(in + 16 * j)));
        }
        in += 128;
        out += 128;
        blocks -= 8;
    }
    for (; blocks; --blocks, in += 16, out += 16) {
        uint8x16_t ks = hw_enc1<R>(hw_counter(hi, lo), k);
        add128(hi, lo, 1);
        vst1q_u8(out, veorq_u8(ks, vld1q_u8(in)));
    }
}

template <int R>
IPA_TARGET_AES void hw_ecb(const uint8_t* rk, uint8_t* data, size_t blocks, bool decrypt) {
    uint8x16_t k[R + 1];
    hw_load<R>(rk, k);
    while (blocks >= 4) {
        uint8x16_t b[4];
        for (int j = 0; j < 4; ++j) b[j] = vld1q_u8(data + 16 * j);
        if (decrypt) {
            for (int r = 0; r < R - 1; ++r)
                for (int j = 0; j < 4; ++j) b[j] = vaesimcq_u8(vaesdq_u8(b[j], k[r]));
            for (int j = 0; j < 4; ++j) b[j] = veorq_u8(vaesdq_u8(b[j], k[R - 1]), k[R]);
        } else {
            for (int r = 0; r < R - 1; ++r)
                for (int j = 0; j < 4; ++j) b[j] = vaesmcq_u8(vaeseq_u8(b[j], k[r]));
            for (int j = 0; j < 4; ++j) b[j] = veorq_u8(vaeseq_u8(b[j], k[R - 1]), k[R]);
        }
        for (int j = 0; j < 4; ++j) vst1q_u8(data + 16 * j, b[j]);
        data += 64;
        blocks -= 4;
    }
    for (; blocks; --blocks, data += 16) {
        uint8x16_t b = vld1q_u8(data);
        vst1q_u8(data, decrypt ? hw_dec1<R>(b, k) : hw_enc1<R>(b, k));
    }
}

template <int R>
IPA_TARGET_AES void hw_cbc_decrypt(const uint8_t* dk, const uint8_t* iv, uint8_t* data, size_t blocks) {
    uint8x16_t k[R + 1];
    hw_load<R>(dk, k);
    uint8x16_t prev = vld1q_u8(iv);
    while (blocks >= 4) {
        uint8x16_t c[4], b[4];
        for (int j = 0; j < 4; ++j) b[j] = c[j] = vld1q_u8(data + 16 * j);
        for (int r = 0; r < R - 1; ++r)
            for (int j = 0; j < 4; ++j) b[j] = vaesimcq_u8(vaesdq_u8(b[j], k[r]));
        for (int j = 0; j < 4; ++j) b[j] = veorq_u8(vaesdq_u8(b[j], k[R - 1]), k[R]);
        vst1q_u8(data, veorq_u8(b[0], prev));
        for (int j = 1; j < 4; ++j) vst1q_u8(data + 16 * j, veorq_u8(b[j], c[j - 1]));
        prev = c[3];
        data += 64;
        blocks -= 4;
    }
    for (; blocks; --blocks, data += 16) {
        uint8x16_t c = vld1q_u8(data);
        vst1q_u8(data, veorq_u8(hw_dec1<R>(c, k), prev));
        prev = c;
    }
}

template <int R>
IPA_TARGET_AES void hw_cbc_encrypt(const uint8_t* rk, const uint8_t* iv, uint8_t* data, size_t blocks) {
    uint8x16_t k[R + 1];
    hw_load<R>(rk, k);
    uint8x16_t prev = vld1q_u8(iv);
    for (; blocks; --blocks, data += 16) {
        prev = hw_enc1<R>(veorq_u8(vld1q_u8(data), prev), k);
        vst1q_u8(data, prev);
    }
}

// Dispatch a template on the round count (10, 12 or 14).
#define IPA_AES_DISPATCH(rounds, fn, ...)            \
    do {                                             \
        switch (rounds) {                            \
            case 10: fn<10>(__VA_ARGS__); break;     \
            case 12: fn<12>(__VA_ARGS__); break;     \
            default: fn<14>(__VA_ARGS__); break;     \
        }                                            \
    } while (0)
#endif

#if IPA_AES_ARM64
bool use_hardware() { return detail::hardware_aes_available() && detail::hardware_acceleration_enabled(); }
#endif

void check_iv(BytesView iv16, const char* mode) {
    if (iv16.size() != 16) bailf("AES-{} IV must be 16 bytes (got {})", mode, iv16.size());
}

void check_blocks(MutableBytesView data, const char* mode) {
    if (data.size() % 16 != 0)
        bailf("AES-{} data length {} is not a multiple of the 16-byte block size", mode, data.size());
}

}  // namespace

// --- Key schedule -------------------------------------------------------------
namespace {

// FIPS 197 key expansion into `enc` (bytes of the expanded key) and the
// equivalent-inverse-cipher schedule `dec` (reverse order, InvMixColumns applied
// to all but the first and last round key; Td[S[x]] == InvMixColumns of x).
void expand_key(BytesView key, uint32_t* enc_words, uint32_t* dec_words, int& rounds) {
    if (key.size() != 16 && key.size() != 24 && key.size() != 32)
        bailf("invalid AES key length {} (expected 16, 24 or 32 bytes)", key.size());
    const size_t nk = key.size() / 4;
    rounds = int(nk) + 6;
    const size_t total = 4 * size_t(rounds + 1);
    auto sub_word = [](uint32_t x) {
        return uint32_t(S[x >> 24]) << 24 | uint32_t(S[(x >> 16) & 0xff]) << 16 |
               uint32_t(S[(x >> 8) & 0xff]) << 8 | S[x & 0xff];
    };
    uint32_t w[60];
    for (size_t i = 0; i < nk; ++i) w[i] = be32(key.data() + 4 * i);
    uint8_t rcon = 0x01;
    for (size_t i = nk; i < total; ++i) {
        uint32_t temp = w[i - 1];
        if (i % nk == 0) {
            temp = sub_word((temp << 8) | (temp >> 24)) ^ (uint32_t(rcon) << 24);
            rcon = xtime(rcon);
        } else if (nk > 6 && i % nk == 4) {
            temp = sub_word(temp);
        }
        w[i] = w[i - nk] ^ temp;
    }
    std::memset(enc_words, 0, 60 * sizeof(uint32_t));
    std::memset(dec_words, 0, 60 * sizeof(uint32_t));
    uint8_t* enc = bytes_of(enc_words);
    uint8_t* dec = bytes_of(dec_words);
    for (size_t i = 0; i < total; ++i) store_be32(enc + 4 * i, w[i]);
    for (int r = 0; r <= rounds; ++r) {
        for (int c = 0; c < 4; ++c) {
            uint32_t v = w[4 * (rounds - r) + c];
            if (r > 0 && r < rounds)
                v = D[S[v >> 24]] ^ ror(D[S[(v >> 16) & 0xff]], 8) ^ ror(D[S[(v >> 8) & 0xff]], 16) ^
                    ror(D[S[v & 0xff]], 24);
            store_be32(dec + 16 * r + 4 * c, v);
        }
    }
    secure_zero(w, sizeof w);
}

// Round keys for the mode functions (same layout as Aes).
struct Schedule {
    uint32_t enc_words[60];
    uint32_t dec_words[60];
    int rounds = 0;
    explicit Schedule(BytesView key) { expand_key(key, enc_words, dec_words, rounds); }
    ~Schedule() {
        secure_zero(enc_words, sizeof enc_words);
        secure_zero(dec_words, sizeof dec_words);
    }
    Schedule(const Schedule&) = delete;
    Schedule& operator=(const Schedule&) = delete;
    const uint8_t* enc() const { return bytes_of(enc_words); }
    const uint8_t* dec() const { return bytes_of(dec_words); }
};

void encrypt_one(const uint8_t* rk, int rounds, const uint8_t* in, uint8_t* out) {
#if IPA_AES_ARM64
    if (use_hardware()) {
        IPA_AES_DISPATCH(rounds, hw_block, rk, in, out, false);
        return;
    }
#endif
    sw_encrypt(rk, rounds, in, out);
}

void decrypt_one(const uint8_t* dk, int rounds, const uint8_t* in, uint8_t* out) {
#if IPA_AES_ARM64
    if (use_hardware()) {
        IPA_AES_DISPATCH(rounds, hw_block, dk, in, out, true);
        return;
    }
#endif
    sw_decrypt(dk, rounds, in, out);
}

}  // namespace

// --- Aes ------------------------------------------------------------------
Aes::Aes(BytesView key) { expand_key(key, enc_, dec_, rounds_); }

Aes::~Aes() {
    secure_zero(enc_, sizeof enc_);
    secure_zero(dec_, sizeof dec_);
}

void Aes::encrypt_block(const uint8_t in[16], uint8_t out[16]) const {
    encrypt_one(bytes_of(enc_), rounds_, in, out);
}

void Aes::decrypt_block(const uint8_t in[16], uint8_t out[16]) const {
    decrypt_one(bytes_of(dec_), rounds_, in, out);
}

// --- CTR (128-bit big-endian counter) --------------------------------------
void aes_ctr_apply(BytesView key, BytesView iv16, MutableBytesView data, uint64_t offset) {
    check_iv(iv16, "CTR");
    Schedule ks(key);
    if (data.empty()) return;
    uint64_t hi = be64(iv16.data()), lo = be64(iv16.data() + 8);
    add128(hi, lo, offset / 16);
    uint8_t* p = data.data();
    size_t remaining = data.size();
    uint8_t block[16];
    size_t skip = size_t(offset % 16);
    if (skip) {
        store_be64(block, hi);
        store_be64(block + 8, lo);
        encrypt_one(ks.enc(), ks.rounds, block, block);
        add128(hi, lo, 1);
        size_t take = std::min(remaining, 16 - skip);
        for (size_t i = 0; i < take; ++i) p[i] ^= block[skip + i];
        p += take;
        remaining -= take;
    }
    size_t blocks = remaining / 16;
    if (blocks) {
#if IPA_AES_ARM64
        if (use_hardware()) {
            IPA_AES_DISPATCH(ks.rounds, hw_ctr, ks.enc(), hi, lo, p, p, blocks);
        } else
#endif
        {
            for (size_t i = 0; i < blocks; ++i) {
                store_be64(block, hi);
                store_be64(block + 8, lo);
                sw_encrypt(ks.enc(), ks.rounds, block, block);
                add128(hi, lo, 1);
                xor16(p + 16 * i, p + 16 * i, block);
            }
        }
        p += 16 * blocks;
        remaining -= 16 * blocks;
    }
    if (remaining) {
        store_be64(block, hi);
        store_be64(block + 8, lo);
        encrypt_one(ks.enc(), ks.rounds, block, block);
        for (size_t i = 0; i < remaining; ++i) p[i] ^= block[i];
    }
    secure_zero(block, sizeof block);
}

// --- CBC / ECB --------------------------------------------------------------
void aes_cbc_decrypt(BytesView key, BytesView iv16, MutableBytesView data) {
    check_iv(iv16, "CBC");
    check_blocks(data, "CBC");
    Schedule ks(key);
    size_t blocks = data.size() / 16;
    if (!blocks) return;
#if IPA_AES_ARM64
    if (use_hardware()) {
        IPA_AES_DISPATCH(ks.rounds, hw_cbc_decrypt, ks.dec(), iv16.data(), data.data(), blocks);
        return;
    }
#endif
    uint8_t prev[16], cipher[16];
    std::memcpy(prev, iv16.data(), 16);
    for (size_t i = 0; i < blocks; ++i) {
        uint8_t* p = data.data() + 16 * i;
        std::memcpy(cipher, p, 16);
        sw_decrypt(ks.dec(), ks.rounds, p, p);
        xor16(p, p, prev);
        std::memcpy(prev, cipher, 16);
    }
}

void aes_cbc_encrypt(BytesView key, BytesView iv16, MutableBytesView data) {
    check_iv(iv16, "CBC");
    check_blocks(data, "CBC");
    Schedule ks(key);
    size_t blocks = data.size() / 16;
    if (!blocks) return;
#if IPA_AES_ARM64
    if (use_hardware()) {
        IPA_AES_DISPATCH(ks.rounds, hw_cbc_encrypt, ks.enc(), iv16.data(), data.data(), blocks);
        return;
    }
#endif
    const uint8_t* prev = iv16.data();
    for (size_t i = 0; i < blocks; ++i) {
        uint8_t* p = data.data() + 16 * i;
        xor16(p, p, prev);
        sw_encrypt(ks.enc(), ks.rounds, p, p);
        prev = p;
    }
}

void aes_ecb_decrypt(BytesView key, MutableBytesView data) {
    check_blocks(data, "ECB");
    Schedule ks(key);
    size_t blocks = data.size() / 16;
    if (!blocks) return;
#if IPA_AES_ARM64
    if (use_hardware()) {
        IPA_AES_DISPATCH(ks.rounds, hw_ecb, ks.dec(), data.data(), blocks, true);
        return;
    }
#endif
    for (size_t i = 0; i < blocks; ++i) sw_decrypt(ks.dec(), ks.rounds, data.data() + 16 * i, data.data() + 16 * i);
}

void aes_ecb_encrypt(BytesView key, MutableBytesView data) {
    check_blocks(data, "ECB");
    Schedule ks(key);
    size_t blocks = data.size() / 16;
    if (!blocks) return;
#if IPA_AES_ARM64
    if (use_hardware()) {
        IPA_AES_DISPATCH(ks.rounds, hw_ecb, ks.enc(), data.data(), blocks, false);
        return;
    }
#endif
    for (size_t i = 0; i < blocks; ++i) sw_encrypt(ks.enc(), ks.rounds, data.data() + 16 * i, data.data() + 16 * i);
}

// --- GCM ------------------------------------------------------------------
namespace {

// GHASH in GF(2^128) with the GCM bit order; the multiplication is a
// branch-free shift-and-add (inputs here are small: keys and keychain items).
class Ghash {
public:
    explicit Ghash(const uint8_t h[16]) : hh_(be64(h)), hl_(be64(h + 8)) {}
    ~Ghash() { secure_zero(this, sizeof *this); }
    Ghash(const Ghash&) = delete;
    Ghash& operator=(const Ghash&) = delete;

    void block(const uint8_t b[16]) {
        yh_ ^= be64(b);
        yl_ ^= be64(b + 8);
        multiply();
    }
    // Absorb data zero-padded to a block boundary.
    void absorb(BytesView data) {
        size_t full = data.size() / 16;
        for (size_t i = 0; i < full; ++i) block(data.data() + 16 * i);
        size_t rest = data.size() % 16;
        if (rest) {
            uint8_t last[16] = {};
            std::memcpy(last, data.data() + 16 * full, rest);
            block(last);
        }
    }
    void lengths(uint64_t aad_bytes, uint64_t text_bytes) {
        uint8_t b[16];
        store_be64(b, aad_bytes * 8);
        store_be64(b + 8, text_bytes * 8);
        block(b);
    }
    void digest(uint8_t out[16]) const {
        store_be64(out, yh_);
        store_be64(out + 8, yl_);
    }

private:
    void multiply() {
        uint64_t zh = 0, zl = 0, vh = hh_, vl = hl_;
        for (int i = 0; i < 128; ++i) {
            uint64_t bit = (i < 64 ? yh_ >> (63 - i) : yl_ >> (127 - i)) & 1;
            uint64_t mask = 0 - bit;
            zh ^= vh & mask;
            zl ^= vl & mask;
            uint64_t lsb = 0 - (vl & 1);
            vl = (vl >> 1) | (vh << 63);
            vh = (vh >> 1) ^ (0xe100000000000000ULL & lsb);
        }
        yh_ = zh;
        yl_ = zl;
    }

    uint64_t hh_, hl_;
    uint64_t yh_ = 0, yl_ = 0;
};

constexpr uint64_t kGcmMaxText = (uint64_t(1) << 36) - 32;  // 2^39 - 256 bits

struct GcmSetup {
    uint8_t h[16];
    uint8_t j0[16];
};

void gcm_setup(const Aes& aes, BytesView nonce, GcmSetup& setup) {
    if (nonce.empty()) bail("AES-GCM nonce must not be empty");
    std::memset(setup.h, 0, 16);
    aes.encrypt_block(setup.h);
    if (nonce.size() == 12) {
        std::memcpy(setup.j0, nonce.data(), 12);
        store_be32(setup.j0 + 12, 1);
    } else {
        Ghash g(setup.h);
        g.absorb(nonce);
        g.lengths(0, nonce.size());
        g.digest(setup.j0);
    }
}

// GCTR with inc32 starting at inc32(J0).
void gcm_ctr(const Aes& aes, const uint8_t j0[16], const uint8_t* in, uint8_t* out, size_t size) {
    uint8_t counter[16], ks[16];
    std::memcpy(counter, j0, 16);
    while (size) {
        store_be32(counter + 12, be32(counter + 12) + 1);
        aes.encrypt_block(counter, ks);
        size_t take = std::min<size_t>(size, 16);
        for (size_t i = 0; i < take; ++i) out[i] = in[i] ^ ks[i];
        in += take;
        out += take;
        size -= take;
    }
    secure_zero(ks, sizeof ks);
}

void gcm_tag(const Aes& aes, const GcmSetup& setup, BytesView aad, BytesView ciphertext, uint8_t tag[16]) {
    Ghash g(setup.h);
    g.absorb(aad);
    g.absorb(ciphertext);
    g.lengths(aad.size(), ciphertext.size());
    uint8_t s[16], ek[16];
    g.digest(s);
    aes.encrypt_block(setup.j0, ek);
    for (int i = 0; i < 16; ++i) tag[i] = s[i] ^ ek[i];
    secure_zero(ek, sizeof ek);
}

}  // namespace

Bytes aes_gcm_encrypt(BytesView key, BytesView nonce, BytesView plaintext, BytesView aad) {
    if (plaintext.size() > kGcmMaxText) bail("AES-GCM plaintext is too long");
    Aes aes(key);
    GcmSetup setup;
    gcm_setup(aes, nonce, setup);
    Bytes out(plaintext.size() + 16);
    if (!plaintext.empty()) gcm_ctr(aes, setup.j0, plaintext.data(), out.data(), plaintext.size());
    gcm_tag(aes, setup, aad, BytesView(out.data(), plaintext.size()), out.data() + plaintext.size());
    secure_zero(&setup, sizeof setup);
    return out;
}

Bytes aes_gcm_decrypt(BytesView key, BytesView nonce, BytesView ciphertext_and_tag, BytesView aad) {
    if (ciphertext_and_tag.size() < 16) bail("AES-GCM ciphertext is shorter than the authentication tag");
    size_t size = ciphertext_and_tag.size() - 16;
    if (size > kGcmMaxText) bail("AES-GCM ciphertext is too long");
    Aes aes(key);
    GcmSetup setup;
    gcm_setup(aes, nonce, setup);
    BytesView ciphertext = ciphertext_and_tag.first(size);
    uint8_t tag[16];
    gcm_tag(aes, setup, aad, ciphertext, tag);
    bool ok = constant_time_equal(BytesView(tag, 16), ciphertext_and_tag.subspan(size));
    secure_zero(tag, sizeof tag);
    if (!ok) {
        secure_zero(&setup, sizeof setup);
        bail("AES-GCM authentication failed");
    }
    Bytes out(size);
    if (size) gcm_ctr(aes, setup.j0, ciphertext.data(), out.data(), size);
    secure_zero(&setup, sizeof setup);
    return out;
}

}  // namespace ipa::crypto
