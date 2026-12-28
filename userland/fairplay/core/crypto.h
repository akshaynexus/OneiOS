// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Self-contained cryptographic primitives used by the engine.
//
// None of these protect long-term secrets against local side channels beyond
// what the Rust crates did; constant-time comparison is provided for MACs/tags.
#pragma once

#include <array>
#include <cstdint>
#include <memory>
#include <string>

#include "core/bytes.h"

namespace ipa::crypto {

// --- Hashes -----------------------------------------------------------------
class Sha256 {
public:
    static constexpr size_t kDigestSize = 32;
    static constexpr size_t kBlockSize = 64;
    Sha256();
    void update(const uint8_t* data, size_t size);
    void update(BytesView data) { update(data.data(), data.size()); }
    void update(std::string_view text) { update(view(text)); }
    std::array<uint8_t, 32> finish();
    void clear();

private:
    uint32_t state_[8];
    uint64_t length_ = 0;
    uint8_t buffer_[64];
    size_t used_ = 0;
};

class Sha1 {
public:
    static constexpr size_t kDigestSize = 20;
    static constexpr size_t kBlockSize = 64;
    Sha1();
    void update(const uint8_t* data, size_t size);
    void update(BytesView data) { update(data.data(), data.size()); }
    std::array<uint8_t, 20> finish();

private:
    uint32_t state_[5];
    uint64_t length_ = 0;
    uint8_t buffer_[64];
    size_t used_ = 0;
};

class Md5 {
public:
    static constexpr size_t kDigestSize = 16;
    static constexpr size_t kBlockSize = 64;
    Md5();
    void update(const uint8_t* data, size_t size);
    void update(BytesView data) { update(data.data(), data.size()); }
    std::array<uint8_t, 16> finish();

private:
    uint32_t state_[4];
    uint64_t length_ = 0;
    uint8_t buffer_[64];
    size_t used_ = 0;
};

std::array<uint8_t, 32> sha256(BytesView data);
std::array<uint8_t, 20> sha1(BytesView data);
std::array<uint8_t, 16> md5(BytesView data);
std::string sha256_hex(BytesView data);  // lowercase hex

// --- MAC / KDF ----------------------------------------------------------------
class HmacSha256 {
public:
    explicit HmacSha256(BytesView key);
    ~HmacSha256();
    void update(const uint8_t* data, size_t size) { inner_.update(data, size); }
    void update(BytesView data) { inner_.update(data); }
    std::array<uint8_t, 32> finish();

private:
    Sha256 inner_;
    uint8_t outer_key_[64];
};

std::array<uint8_t, 32> hmac_sha256(BytesView key, BytesView data);
std::array<uint8_t, 20> hmac_sha1(BytesView key, BytesView data);
// RFC 5869. salt may be empty (treated as HashLen zero bytes). Throws if length > 255*32.
Bytes hkdf_sha256(BytesView ikm, BytesView salt, BytesView info, size_t length);
Bytes hkdf_sha256_extract(BytesView salt, BytesView ikm);
Bytes hkdf_sha256_expand(BytesView prk, BytesView info, size_t length);

// Constant-time equality (subtle::ConstantTimeEq). Different lengths compare unequal.
bool constant_time_equal(BytesView a, BytesView b);

// --- AES ------------------------------------------------------------------
class Aes {
public:
    // key: 16, 24 or 32 bytes; throws otherwise.
    explicit Aes(BytesView key);
    ~Aes();
    void encrypt_block(const uint8_t in[16], uint8_t out[16]) const;
    void decrypt_block(const uint8_t in[16], uint8_t out[16]) const;
    void encrypt_block(uint8_t block[16]) const { encrypt_block(block, block); }
    void decrypt_block(uint8_t block[16]) const { decrypt_block(block, block); }

private:
    uint32_t enc_[60];
    uint32_t dec_[60];
    int rounds_;
};

// CTR mode with a 128-bit big-endian counter (ctr::Ctr128BE). Applies the keystream in place.
// `offset` is the keystream byte position to start at (for random access).
void aes_ctr_apply(BytesView key, BytesView iv16, MutableBytesView data, uint64_t offset = 0);

// CBC without padding; data length must be a multiple of 16.
void aes_cbc_decrypt(BytesView key, BytesView iv16, MutableBytesView data);
void aes_cbc_encrypt(BytesView key, BytesView iv16, MutableBytesView data);
// ECB (no padding).
void aes_ecb_decrypt(BytesView key, MutableBytesView data);
void aes_ecb_encrypt(BytesView key, MutableBytesView data);

// AES-GCM with 12-byte nonce (or any length per spec) and 16-byte tag.
// encrypt returns ciphertext || tag. decrypt takes ciphertext || tag; throws on tag mismatch.
Bytes aes_gcm_encrypt(BytesView key, BytesView nonce, BytesView plaintext, BytesView aad);
Bytes aes_gcm_decrypt(BytesView key, BytesView nonce, BytesView ciphertext_and_tag, BytesView aad);

// --- Randomness -----------------------------------------------------------
// getrandom()/arc4random; throws if the OS cannot supply randomness.
void random_bytes(uint8_t* out, size_t size);
Bytes random_bytes(size_t size);

// --- Public-key primitives ------------------------------------------------
// P-256 (secp256r1) ECDH: shared X coordinate (32 bytes) from a 32-byte private
// scalar and a SEC1 public point (65-byte uncompressed or 33-byte compressed).
// Throws for invalid points or scalars.
Bytes p256_ecdh(BytesView private_scalar, BytesView public_point);
// Uncompressed SEC1 public point (65 bytes) for a private scalar.
Bytes p256_public_key(BytesView private_scalar);
// Extract the 32-byte private scalar from a PKCS#8 (or SEC1 "EC PRIVATE KEY") DER
// encoding of a P-256 key. Throws if the curve is not P-256.
Bytes p256_private_scalar_from_der(BytesView der);
// PEM -> DER for the first block with the given label (e.g. "PRIVATE KEY").
Bytes pem_decode(std::string_view pem, std::string_view label);

// HPKE (RFC 9180) base-mode open for DHKEM(P-256, HKDF-SHA256) / HKDF-SHA256 /
// AES-256-GCM, single-shot (sequence 0). Throws on failure.
Bytes hpke_p256_aes256gcm_open(BytesView recipient_private_scalar, BytesView encapsulated_key,
                               BytesView info, BytesView aad, BytesView ciphertext);

// RSASSA-PKCS1-v1_5 verification. modulus/exponent are big-endian unsigned.
// hash: "sha1" or "sha256". Returns false on any mismatch.
bool rsa_pkcs1_verify(BytesView modulus, BytesView exponent, std::string_view hash,
                      BytesView message, BytesView signature);

}  // namespace ipa::crypto
