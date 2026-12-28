// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Private helpers shared by the crypto implementation files (core/crypto*.cpp)
// and their tests. Not part of the engine-wide interface: use core/crypto.h.
#pragma once

#include <cstddef>
#include <cstdint>

#include "core/bytes.h"

namespace ipa::crypto::detail {

// --- CPU feature dispatch -------------------------------------------------
// ARMv8 Cryptography Extensions are detected once (getauxval on Android/Linux,
// always present on Apple arm64). Tests can force the portable code paths.
bool hardware_aes_available();
bool hardware_sha256_available();
bool hardware_sha1_available();
// Enables/disables use of the hardware paths (default: enabled when available).
// Thread-safe; intended for tests that cover both implementations.
void set_hardware_acceleration(bool enabled);
bool hardware_acceleration_enabled();

// SHA-256 compression over `blocks` 64-byte blocks.
void sha256_compress(uint32_t state[8], const uint8_t* data, size_t blocks);

// --- HPKE (RFC 9180) receiver for DHKEM(P-256, HKDF-SHA256) + HKDF-SHA256 ----
constexpr uint16_t kHpkeAeadAes128Gcm = 0x0001;
constexpr uint16_t kHpkeAeadAes256Gcm = 0x0002;

struct HpkeReceiverContext {
    uint16_t aead_id = 0;
    SecretBytes shared_secret;  // KEM shared secret (Nsecret = 32)
    SecretBytes key;            // AEAD key (Nk)
    SecretBytes base_nonce;     // Nn = 12
};

// Base mode (mode 0, empty PSK): Decap + KeySchedule. Throws on invalid input.
HpkeReceiverContext hpke_p256_setup_receiver(uint16_t aead_id, BytesView recipient_private_scalar,
                                             BytesView encapsulated_key, BytesView info);
// Open the message with sequence number `sequence` (nonce = base_nonce XOR I2OSP(seq, 12)).
Bytes hpke_open(const HpkeReceiverContext& context, uint64_t sequence, BytesView aad,
                BytesView ciphertext);

// --- P-256 ------------------------------------------------------------------
// Validated SEC1 decoding (uncompressed or compressed) -> 65-byte uncompressed point.
Bytes p256_decode_point(BytesView sec1);
// 0 < scalar < n for a 32-byte big-endian scalar.
bool p256_scalar_valid(BytesView scalar32);
// scalar * point (uncompressed 65-byte output); throws if the result is the identity.
Bytes p256_multiply(BytesView scalar32, BytesView uncompressed_point);
Bytes p256_multiply_base(BytesView scalar32);

}  // namespace ipa::crypto::detail
