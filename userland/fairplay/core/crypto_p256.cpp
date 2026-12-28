// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// NIST P-256 (secp256r1) arithmetic for ECDH and public-key derivation.
//
// Field elements are 4x64-bit little-endian limbs in Montgomery form, reduced
// with word-by-word (CIOS) Montgomery multiplication. Points use homogeneous
// projective coordinates with the complete (exception-free) a = -3 formulas of
// Renes-Costello-Batina 2015, Algorithms 4 and 6, so the fixed-window scalar
// multiplication below needs no special cases and runs in constant time with
// respect to the scalar (table lookups scan every entry).
#include <cstring>

#include "core/crypto_internal.h"
#include "core/error.h"

namespace ipa::crypto::detail {
namespace {

using u128 = unsigned __int128;

struct Fe {
    uint64_t v[4];
};

constexpr uint64_t hex_limb(const char* text, int limb) {
    // `text` is 64 hex digits, big-endian; limb 0 is the least significant.
    uint64_t value = 0;
    for (int i = 0; i < 16; ++i) {
        char c = text[(3 - limb) * 16 + i];
        uint64_t digit = c >= '0' && c <= '9' ? uint64_t(c - '0')
                         : c >= 'a' && c <= 'f' ? uint64_t(c - 'a' + 10)
                                                : uint64_t(c - 'A' + 10);
        value = value << 4 | digit;
    }
    return value;
}
constexpr Fe hex_fe(const char* text) {
    return Fe{{hex_limb(text, 0), hex_limb(text, 1), hex_limb(text, 2), hex_limb(text, 3)}};
}

// SEC 2 / FIPS 186-4 domain parameters.
constexpr Fe kP = hex_fe("ffffffff00000001000000000000000000000000ffffffffffffffffffffffff");
constexpr Fe kN = hex_fe("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551");
constexpr Fe kB = hex_fe("5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b");
constexpr Fe kGx = hex_fe("6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296");
constexpr Fe kGy = hex_fe("4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5");
static_assert(kP.v[0] == 0xffffffffffffffffULL && kP.v[1] == 0x00000000ffffffffULL && kP.v[2] == 0 &&
              kP.v[3] == 0xffffffff00000001ULL);

inline uint64_t addc(uint64_t a, uint64_t b, uint64_t& carry) {
    u128 sum = u128(a) + b + carry;
    carry = uint64_t(sum >> 64);
    return uint64_t(sum);
}

inline uint64_t subb(uint64_t a, uint64_t b, uint64_t& borrow) {
    u128 diff = u128(a) - b - borrow;
    borrow = uint64_t(diff >> 64) & 1;
    return uint64_t(diff);
}

// r = mask ? a : b (mask is all-ones or zero).
inline Fe select(uint64_t mask, const Fe& a, const Fe& b) {
    Fe r;
    for (int i = 0; i < 4; ++i) r.v[i] = (a.v[i] & mask) | (b.v[i] & ~mask);
    return r;
}

// a < m (variable time is fine: used on public values or for range checks).
bool less_than(const Fe& a, const Fe& m) {
    uint64_t borrow = 0;
    for (int i = 0; i < 4; ++i) subb(a.v[i], m.v[i], borrow);
    return borrow != 0;
}

bool is_zero(const Fe& a) { return (a.v[0] | a.v[1] | a.v[2] | a.v[3]) == 0; }

bool fe_equal(const Fe& a, const Fe& b) {
    uint64_t diff = 0;
    for (int i = 0; i < 4; ++i) diff |= a.v[i] ^ b.v[i];
    return diff == 0;
}

// Montgomery arithmetic modulo the field prime p.
class Field {
public:
    Field() {
        // n0 = -p^-1 mod 2^64 (Newton iteration), R^2 mod p by doubling.
        uint64_t inv = kP.v[0];
        for (int i = 0; i < 5; ++i) inv *= 2 - kP.v[0] * inv;
        n0_ = 0 - inv;
        Fe x{{1, 0, 0, 0}};
        for (int i = 0; i < 512; ++i) x = add(x, x);
        rr_ = x;
        one_ = to_mont(Fe{{1, 0, 0, 0}});
        b_ = to_mont(kB);
        // Exponents for inversion (p - 2) and square roots ((p + 1) / 4, p = 3 mod 4).
        uint64_t borrow = 0;
        for (int i = 0; i < 4; ++i) p_minus_2_.v[i] = subb(kP.v[i], i == 0 ? 2 : 0, borrow);
        Fe p_plus_1;
        uint64_t carry = 0;
        for (int i = 0; i < 4; ++i) p_plus_1.v[i] = addc(kP.v[i], i == 0 ? 1 : 0, carry);
        for (int i = 0; i < 4; ++i)
            sqrt_exp_.v[i] = (p_plus_1.v[i] >> 2) | (i < 3 ? p_plus_1.v[i + 1] << 62 : uint64_t(carry) << 62);
    }

    Fe add(const Fe& a, const Fe& b) const {
        Fe sum, reduced;
        uint64_t carry = 0, borrow = 0;
        for (int i = 0; i < 4; ++i) sum.v[i] = addc(a.v[i], b.v[i], carry);
        for (int i = 0; i < 4; ++i) reduced.v[i] = subb(sum.v[i], kP.v[i], borrow);
        uint64_t use_reduced = carry | (borrow ^ 1);
        return select(0 - use_reduced, reduced, sum);
    }

    Fe sub(const Fe& a, const Fe& b) const {
        Fe diff, r;
        uint64_t borrow = 0, carry = 0;
        for (int i = 0; i < 4; ++i) diff.v[i] = subb(a.v[i], b.v[i], borrow);
        uint64_t mask = 0 - borrow;
        for (int i = 0; i < 4; ++i) r.v[i] = addc(diff.v[i], kP.v[i] & mask, carry);
        return r;
    }

    Fe mul(const Fe& a, const Fe& b) const {
        uint64_t t[6] = {};
        for (int i = 0; i < 4; ++i) {
            uint64_t carry = 0;
            for (int j = 0; j < 4; ++j) {
                u128 s = u128(a.v[j]) * b.v[i] + t[j] + carry;
                t[j] = uint64_t(s);
                carry = uint64_t(s >> 64);
            }
            u128 s = u128(t[4]) + carry;
            t[4] = uint64_t(s);
            t[5] = uint64_t(s >> 64);
            uint64_t m = t[0] * n0_;
            s = u128(m) * kP.v[0] + t[0];
            carry = uint64_t(s >> 64);
            for (int j = 1; j < 4; ++j) {
                s = u128(m) * kP.v[j] + t[j] + carry;
                t[j - 1] = uint64_t(s);
                carry = uint64_t(s >> 64);
            }
            s = u128(t[4]) + carry;
            t[3] = uint64_t(s);
            t[4] = t[5] + uint64_t(s >> 64);
        }
        Fe value{{t[0], t[1], t[2], t[3]}}, reduced;
        uint64_t borrow = 0;
        for (int i = 0; i < 4; ++i) reduced.v[i] = subb(value.v[i], kP.v[i], borrow);
        uint64_t use_reduced = t[4] | (borrow ^ 1);  // value >= p
        return select(0 - use_reduced, reduced, value);
    }

    Fe sqr(const Fe& a) const { return mul(a, a); }
    Fe to_mont(const Fe& a) const { return mul(a, rr_); }
    Fe from_mont(const Fe& a) const { return mul(a, Fe{{1, 0, 0, 0}}); }

    // a^e for a public exponent (left-to-right square and multiply).
    Fe pow(const Fe& a, const Fe& e) const {
        Fe r = one_;
        for (int bit = 255; bit >= 0; --bit) {
            r = sqr(r);
            if ((e.v[bit / 64] >> (bit % 64)) & 1) r = mul(r, a);
        }
        return r;
    }
    Fe invert(const Fe& a) const { return pow(a, p_minus_2_); }
    Fe sqrt_candidate(const Fe& a) const { return pow(a, sqrt_exp_); }

    // x^3 - 3x + b (Montgomery form in and out).
    Fe curve_rhs(const Fe& x) const {
        Fe x3 = mul(sqr(x), x);
        Fe three_x = add(add(x, x), x);
        return add(sub(x3, three_x), b_);
    }

    const Fe& one() const { return one_; }
    const Fe& b() const { return b_; }

private:
    uint64_t n0_;
    Fe rr_, one_, b_, p_minus_2_, sqrt_exp_;
};

const Field& field() {
    static const Field instance;
    return instance;
}

struct Point {
    Fe x, y, z;  // projective, Montgomery form; identity = (0 : 1 : 0)
};

// Complete addition for a = -3 (RCB 2015 Algorithm 4).
Point point_add(const Field& f, const Point& p, const Point& q) {
    Fe xx = f.mul(p.x, q.x);
    Fe yy = f.mul(p.y, q.y);
    Fe zz = f.mul(p.z, q.z);
    Fe xy_pairs = f.sub(f.mul(f.add(p.x, p.y), f.add(q.x, q.y)), f.add(xx, yy));
    Fe yz_pairs = f.sub(f.mul(f.add(p.y, p.z), f.add(q.y, q.z)), f.add(yy, zz));
    Fe xz_pairs = f.sub(f.mul(f.add(p.x, p.z), f.add(q.x, q.z)), f.add(xx, zz));

    Fe bzz_part = f.sub(xz_pairs, f.mul(f.b(), zz));
    Fe bzz3_part = f.add(f.add(bzz_part, bzz_part), bzz_part);
    Fe yy_m_bzz3 = f.sub(yy, bzz3_part);
    Fe yy_p_bzz3 = f.add(yy, bzz3_part);

    Fe zz3 = f.add(f.add(zz, zz), zz);
    Fe bxz_part = f.sub(f.mul(f.b(), xz_pairs), f.add(zz3, xx));
    Fe bxz3_part = f.add(f.add(bxz_part, bxz_part), bxz_part);
    Fe xx3_m_zz3 = f.sub(f.add(f.add(xx, xx), xx), zz3);

    Point r;
    r.x = f.sub(f.mul(yy_p_bzz3, xy_pairs), f.mul(yz_pairs, bxz3_part));
    r.y = f.add(f.mul(yy_p_bzz3, yy_m_bzz3), f.mul(xx3_m_zz3, bxz3_part));
    r.z = f.add(f.mul(yy_m_bzz3, yz_pairs), f.mul(xy_pairs, xx3_m_zz3));
    return r;
}

// Exception-free doubling for a = -3 (RCB 2015 Algorithm 6).
Point point_double(const Field& f, const Point& p) {
    Fe xx = f.sqr(p.x);
    Fe yy = f.sqr(p.y);
    Fe zz = f.sqr(p.z);
    Fe xy = f.mul(p.x, p.y);
    Fe xy2 = f.add(xy, xy);
    Fe xz = f.mul(p.x, p.z);
    Fe xz2 = f.add(xz, xz);

    Fe bzz_part = f.sub(f.mul(f.b(), zz), xz2);
    Fe bzz3_part = f.add(f.add(bzz_part, bzz_part), bzz_part);
    Fe yy_m_bzz3 = f.sub(yy, bzz3_part);
    Fe yy_p_bzz3 = f.add(yy, bzz3_part);
    Fe y_frag = f.mul(yy_p_bzz3, yy_m_bzz3);
    Fe x_frag = f.mul(yy_m_bzz3, xy2);

    Fe zz3 = f.add(f.add(zz, zz), zz);
    Fe bxz2_part = f.sub(f.mul(f.b(), xz2), f.add(zz3, xx));
    Fe bxz6_part = f.add(f.add(bxz2_part, bxz2_part), bxz2_part);
    Fe xx3_m_zz3 = f.sub(f.add(f.add(xx, xx), xx), zz3);

    Point r;
    r.y = f.add(y_frag, f.mul(xx3_m_zz3, bxz6_part));
    Fe yz = f.mul(p.y, p.z);
    Fe yz2 = f.add(yz, yz);
    r.x = f.sub(x_frag, f.mul(bxz6_part, yz2));
    Fe z = f.mul(yz2, yy);
    z = f.add(z, z);
    r.z = f.add(z, z);
    return r;
}

Fe fe_from_bytes(const uint8_t* bytes) {
    Fe r;
    for (int i = 0; i < 4; ++i) r.v[i] = be64(bytes + 8 * (3 - i));
    return r;
}

void fe_to_bytes(const Fe& a, uint8_t* out) {
    for (int i = 0; i < 4; ++i) store_be64(out + 8 * (3 - i), a.v[i]);
}

// Decode + validate a SEC1 point into affine Montgomery coordinates.
void decode_affine(const Field& f, BytesView sec1, Fe& x, Fe& y) {
    if (sec1.size() == 65 && sec1[0] == 0x04) {
        Fe xn = fe_from_bytes(sec1.data() + 1);
        Fe yn = fe_from_bytes(sec1.data() + 33);
        if (!less_than(xn, kP) || !less_than(yn, kP)) bail("invalid P-256 public key: coordinate out of range");
        x = f.to_mont(xn);
        y = f.to_mont(yn);
        if (!fe_equal(f.sqr(y), f.curve_rhs(x))) bail("invalid P-256 public key: point is not on the curve");
        return;
    }
    if (sec1.size() == 33 && (sec1[0] == 0x02 || sec1[0] == 0x03)) {
        Fe xn = fe_from_bytes(sec1.data() + 1);
        if (!less_than(xn, kP)) bail("invalid P-256 public key: coordinate out of range");
        x = f.to_mont(xn);
        Fe rhs = f.curve_rhs(x);
        Fe root = f.sqrt_candidate(rhs);
        if (!fe_equal(f.sqr(root), rhs)) bail("invalid P-256 public key: point is not on the curve");
        Fe yn = f.from_mont(root);
        if ((yn.v[0] & 1) != (sec1[0] & 1)) root = f.sub(Fe{{0, 0, 0, 0}}, root);
        y = root;
        return;
    }
    if (sec1.size() == 1 && sec1[0] == 0x00) bail("invalid P-256 public key: point at infinity");
    bailf("invalid P-256 public key encoding ({} bytes)", sec1.size());
}

Bytes encode_affine(const Field& f, const Point& p) {
    if (is_zero(p.z)) bail("P-256 scalar multiplication produced the point at infinity");
    Fe zinv = f.invert(p.z);
    Fe x = f.from_mont(f.mul(p.x, zinv));
    Fe y = f.from_mont(f.mul(p.y, zinv));
    Bytes out(65);
    out[0] = 0x04;
    fe_to_bytes(x, out.data() + 1);
    fe_to_bytes(y, out.data() + 33);
    return out;
}

// Fixed 4-bit window, most significant nibble first; every table entry is
// read for each window and the identity is handled by the complete formulas.
Point scalar_multiply(const Field& f, const uint8_t* scalar, const Point& base) {
    Point table[16];
    table[0] = Point{Fe{{0, 0, 0, 0}}, f.one(), Fe{{0, 0, 0, 0}}};
    table[1] = base;
    for (int i = 2; i < 16; ++i)
        table[i] = (i % 2 == 0) ? point_double(f, table[i / 2]) : point_add(f, table[i - 1], base);
    Point r = table[0];
    for (int window = 0; window < 64; ++window) {
        if (window) {
            for (int k = 0; k < 4; ++k) r = point_double(f, r);
        }
        uint32_t nibble = (scalar[window / 2] >> (window % 2 == 0 ? 4 : 0)) & 0x0f;
        Point selected = table[0];
        for (uint32_t i = 1; i < 16; ++i) {
            uint64_t mask = 0 - uint64_t(((i ^ nibble) - 1) >> 31 & 1);
            selected.x = select(mask, table[i].x, selected.x);
            selected.y = select(mask, table[i].y, selected.y);
            selected.z = select(mask, table[i].z, selected.z);
        }
        r = point_add(f, r, selected);
    }
    secure_zero(table, sizeof table);
    return r;
}

}  // namespace

bool p256_scalar_valid(BytesView scalar32) {
    if (scalar32.size() != 32) return false;
    Fe k = fe_from_bytes(scalar32.data());
    bool ok = !is_zero(k) && less_than(k, kN);
    secure_zero(&k, sizeof k);
    return ok;
}

Bytes p256_decode_point(BytesView sec1) {
    const Field& f = field();
    Fe x, y;
    decode_affine(f, sec1, x, y);
    Point p{x, y, f.one()};
    return encode_affine(f, p);
}

Bytes p256_multiply(BytesView scalar32, BytesView uncompressed_point) {
    if (!p256_scalar_valid(scalar32)) bail("invalid P-256 private scalar (must be in [1, n-1])");
    const Field& f = field();
    Fe x, y;
    decode_affine(f, uncompressed_point, x, y);
    Point r = scalar_multiply(f, scalar32.data(), Point{x, y, f.one()});
    Bytes out = encode_affine(f, r);
    secure_zero(&r, sizeof r);
    return out;
}

Bytes p256_multiply_base(BytesView scalar32) {
    if (!p256_scalar_valid(scalar32)) bail("invalid P-256 private scalar (must be in [1, n-1])");
    const Field& f = field();
    Point g{f.to_mont(kGx), f.to_mont(kGy), f.one()};
    Point r = scalar_multiply(f, scalar32.data(), g);
    Bytes out = encode_affine(f, r);
    secure_zero(&r, sizeof r);
    return out;
}

}  // namespace ipa::crypto::detail
