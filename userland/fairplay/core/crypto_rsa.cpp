// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// RSASSA-PKCS1-v1_5 signature verification (RFC 8017 §8.2.2) with the key
// checks of `ring`'s RSA_PKCS1_1024_8192_*_FOR_LEGACY_USE_ONLY algorithms:
// modulus without leading zero bytes, odd, 1024 (rounded up to whole bytes)
// to 8192 bits; exponent odd, without leading zeros, 3 <= e <= 2^33 - 1;
// signature exactly as long as the modulus and 0 < s < n; the recovered
// encoding must equal 00 01 FF..FF 00 || DigestInfo || H byte for byte.
#include <bit>
#include <cstring>
#include <vector>

#include "core/crypto.h"
#include "core/error.h"

namespace ipa::crypto {
namespace {

using u128 = unsigned __int128;
using Limbs = std::vector<uint64_t>;

// Little-endian 64-bit limbs from big-endian bytes, `count` limbs wide.
Limbs limbs_from_be(BytesView bytes, size_t count) {
    Limbs out(count, 0);
    for (size_t i = 0; i < bytes.size(); ++i) {
        size_t bit = 8 * (bytes.size() - 1 - i);
        out[bit / 64] |= uint64_t(bytes[i]) << (bit % 64);
    }
    return out;
}

// a < b for equal-width limb vectors.
bool limbs_less(const Limbs& a, const Limbs& b) {
    for (size_t i = a.size(); i-- > 0;) {
        if (a[i] != b[i]) return a[i] < b[i];
    }
    return false;
}

class Montgomery {
public:
    explicit Montgomery(Limbs modulus) : m_(std::move(modulus)), n_(m_.size()) {
        uint64_t inv = m_[0];  // m odd: 3 correct bits, Newton doubles them
        for (int i = 0; i < 5; ++i) inv *= 2 - m_[0] * inv;
        n0_ = 0 - inv;
        // R^2 mod m with R = 2^(64n), by doubling 1 (2 * 64n) times.
        Limbs x(n_, 0);
        x[0] = 1;
        for (size_t i = 0; i < 128 * n_; ++i) double_mod(x);
        rr_ = std::move(x);
    }

    Limbs mul(const Limbs& a, const Limbs& b) const {
        Limbs t(n_ + 2, 0);
        for (size_t i = 0; i < n_; ++i) {
            uint64_t carry = 0;
            for (size_t j = 0; j < n_; ++j) {
                u128 s = u128(a[j]) * b[i] + t[j] + carry;
                t[j] = uint64_t(s);
                carry = uint64_t(s >> 64);
            }
            u128 s = u128(t[n_]) + carry;
            t[n_] = uint64_t(s);
            t[n_ + 1] = uint64_t(s >> 64);
            uint64_t q = t[0] * n0_;
            s = u128(q) * m_[0] + t[0];
            carry = uint64_t(s >> 64);
            for (size_t j = 1; j < n_; ++j) {
                s = u128(q) * m_[j] + t[j] + carry;
                t[j - 1] = uint64_t(s);
                carry = uint64_t(s >> 64);
            }
            s = u128(t[n_]) + carry;
            t[n_ - 1] = uint64_t(s);
            t[n_] = t[n_ + 1] + uint64_t(s >> 64);
        }
        Limbs r(t.begin(), t.begin() + n_);
        if (t[n_] || !limbs_less(r, m_)) subtract_modulus(r);
        return r;
    }

    Limbs to_mont(const Limbs& a) const { return mul(a, rr_); }
    Limbs from_mont(const Limbs& a) const {
        Limbs one(n_, 0);
        one[0] = 1;
        return mul(a, one);
    }

private:
    void subtract_modulus(Limbs& r) const {
        uint64_t borrow = 0;
        for (size_t i = 0; i < n_; ++i) {
            u128 d = u128(r[i]) - m_[i] - borrow;
            r[i] = uint64_t(d);
            borrow = uint64_t(d >> 64) & 1;
        }
    }
    void double_mod(Limbs& x) const {
        uint64_t carry = 0;
        for (size_t i = 0; i < n_; ++i) {
            uint64_t next = x[i] >> 63;
            x[i] = (x[i] << 1) | carry;
            carry = next;
        }
        if (carry || !limbs_less(x, m_)) subtract_modulus(x);
    }

    Limbs m_;
    size_t n_;
    uint64_t n0_;
    Limbs rr_;
};

constexpr uint8_t kSha1DigestInfo[] = {0x30, 0x21, 0x30, 0x09, 0x06, 0x05, 0x2b, 0x0e,
                                       0x03, 0x02, 0x1a, 0x05, 0x00, 0x04, 0x14};
constexpr uint8_t kSha256DigestInfo[] = {0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01,
                                         0x65, 0x03, 0x04, 0x02, 0x01, 0x05, 0x00, 0x04, 0x20};

}  // namespace

bool rsa_pkcs1_verify(BytesView modulus, BytesView exponent, std::string_view hash, BytesView message,
                      BytesView signature) {
    Bytes digest_info;
    if (hash == "sha1") {
        digest_info.assign(std::begin(kSha1DigestInfo), std::end(kSha1DigestInfo));
        auto digest = sha1(message);
        append(digest_info, digest);
    } else if (hash == "sha256") {
        digest_info.assign(std::begin(kSha256DigestInfo), std::end(kSha256DigestInfo));
        auto digest = sha256(message);
        append(digest_info, digest);
    } else {
        bailf("unsupported RSA PKCS#1 digest algorithm \"{}\"", hash);
    }

    // Public key validation.
    if (modulus.empty() || modulus[0] == 0) return false;
    const size_t k = modulus.size();
    const size_t bits = 8 * (k - 1) + size_t(std::bit_width(unsigned(modulus[0])));
    if (8 * k < 1024 || bits > 8192) return false;
    if ((modulus[k - 1] & 1) == 0) return false;
    if (exponent.empty() || exponent.size() > 5 || exponent[0] == 0) return false;
    uint64_t e = 0;
    for (uint8_t byte : exponent) e = e << 8 | byte;
    if ((e & 1) == 0 || e < 3 || e > (uint64_t(1) << 33) - 1) return false;

    // RSAVP1.
    if (signature.size() != k) return false;
    const size_t limbs = (k + 7) / 8;
    Limbs n = limbs_from_be(modulus, limbs);
    Limbs s = limbs_from_be(signature, limbs);
    bool s_zero = true;
    for (uint64_t limb : s) s_zero = s_zero && limb == 0;
    if (s_zero || !limbs_less(s, n)) return false;

    Montgomery mont(n);
    Limbs base = mont.to_mont(s);
    Limbs acc = base;
    for (int bit = std::bit_width(e) - 2; bit >= 0; --bit) {
        acc = mont.mul(acc, acc);
        if ((e >> bit) & 1) acc = mont.mul(acc, base);
    }
    Limbs m = mont.from_mont(acc);

    // EMSA-PKCS1-v1_5 encoding comparison.
    Bytes recovered(k);
    for (size_t i = 0; i < k; ++i) {
        size_t bit = 8 * (k - 1 - i);
        recovered[i] = uint8_t(m[bit / 64] >> (bit % 64));
    }
    if (k < digest_info.size() + 11) return false;
    Bytes expected(k, 0xff);
    expected[0] = 0x00;
    expected[1] = 0x01;
    size_t pad_end = k - digest_info.size() - 1;
    expected[pad_end] = 0x00;
    std::memcpy(expected.data() + pad_end + 1, digest_info.data(), digest_info.size());
    return constant_time_equal(recovered, expected);
}

}  // namespace ipa::crypto
