// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Authenticated current SIDB state selection (port of fairplay_current/state.rs, UnfairPlay b3a7a432, MIT).
#include <cstring>

#include "core/crypto.h"
#include "core/error.h"
#include "core/operation.h"
#include "fairplay/current/current.h"

namespace ipa::fairplay::current {

namespace {

constexpr uint8_t kStateKey[16] = {0x36, 0xc0, 0x11, 0x2f, 0xc8, 0x4c, 0x50, 0x17,
                                   0x62, 0x7f, 0x53, 0x53, 0x35, 0xe5, 0xe7, 0xc9};
constexpr uint8_t kStateIv[16] = {0x1c, 0x64, 0x35, 0xdf, 0x5c, 0xe3, 0x16, 0xce,
                                  0x0f, 0x8f, 0xd0, 0xa4, 0x17, 0x9d, 0x12, 0x56};
constexpr uint8_t kProducerKey[16] = {0xa3, 0x22, 0xec, 0xaf, 0xa8, 0xc2, 0x68, 0xbf,
                                      0x49, 0x3c, 0x21, 0xc5, 0xd2, 0x57, 0x65, 0xfc};
constexpr uint8_t kInputMask[16] = {0x0c, 0xc2, 0xa2, 0xea, 0xe7, 0xb1, 0x7b, 0x94,
                                    0xb7, 0xd8, 0x82, 0x58, 0x10, 0x4b, 0xc5, 0xad};
constexpr uint8_t kOutputMask[16] = {0xe4, 0x34, 0x93, 0x3c, 0x0b, 0x85, 0x61, 0x5e,
                                     0x68, 0x18, 0xfa, 0x61, 0x4f, 0x2f, 0x29, 0x9c};
constexpr uint8_t kChainMask[16] = {0x31, 0x7a, 0xa2, 0xc1, 0xa5, 0xbf, 0x38, 0xdb,
                                    0x5d, 0x73, 0x61, 0xbc, 0x2f, 0xb9, 0x7c, 0x7e};

// The protected input projection and first decoder XOR cancel. Following
// blocks chain in the projected external domain, rather than ordinary CBC.
SecretBytes decode_wire_payload(BytesView wire, const SecretKey16& key) {
    if (wire.empty() || wire.size() > (size_t(1) << 20) || wire.size() % 16 != 0)
        bail("invalid current SIDB payload size");
    crypto::Aes cipher(key);
    SecretBytes output(wire.size());
    uint8_t previous[16] = {};
    for (size_t index = 0; index < wire.size() / 16; ++index) {
        op::check();
        size_t offset = index * 16;
        uint8_t* block = output.data() + offset;
        const uint8_t* chunk = wire.data() + offset;
        cipher.decrypt_block(chunk, block);
        for (int i = 0; i < 16; ++i) {
            block[i] ^= kOutputMask[i];
            if (index != 0) block[i] ^= previous[i] ^ kInputMask[i] ^ kChainMask[i];
        }
        std::memcpy(previous, chunk, 16);
    }
    secure_zero(previous, sizeof previous);
    return output;
}

}  // namespace

SecretKey16 selected_key(BytesView source_tail, size_t slot) {
    if (source_tail.empty() || source_tail.size() % 16 != 0 || source_tail.size() > 18 * 16 ||
        slot >= source_tail.size() / 16)
        bail("invalid current SIDB selected state slot");
    crypto::Aes cipher(BytesView(kStateKey, 16));
    SecretKey16 previous;
    std::memcpy(previous.bytes.data(), kStateIv, 16);
    for (size_t index = 0; index <= slot; ++index) {
        op::check();
        const uint8_t* block = source_tail.data() + index * 16;
        for (int i = 0; i < 16; ++i) previous.bytes[i] ^= block[i] ^ 0x1b;
        cipher.encrypt_block(previous.bytes.data());
    }
    crypto::Aes producer(BytesView(kProducerKey, 16));
    producer.encrypt_block(previous.bytes.data());
    return previous;
}

void authenticate_container(BytesView container, BytesView source) {
    if (container.size() < 16 || source.size() < 48 || source.size() > 320 || (source.size() - 32) % 16 != 0)
        bail("invalid current SIDB authentication geometry");
    op::check();
    SecretKey16 key;
    for (int i = 0; i < 16; ++i) key.bytes[i] = source[i] ^ 0x1b;
    crypto::Aes cipher(key);
    size_t end = container.size() - 16;
    auto expected = crypto::md5(container.subspan(0, end));
    cipher.encrypt_block(expected.data());
    bool matches = crypto::constant_time_equal(BytesView(expected.data(), 16), container.subspan(end));
    secure_zero(expected.data(), expected.size());
    if (!matches) bail("current SIDB container authentication failed");
}

DecodedSidb decode(BytesView container, BytesView hardware) {
    outer::SelectionSource derived = outer::derive_selection_source(container, hardware);
    authenticate_container(container, derived.source);
    SecretKey16 key = selected_key(BytesView(derived.source).subspan(32), derived.layout.selected_slot);
    size_t start = derived.layout.payload_offset;
    DecodedSidb decoded;
    decoded.body = decode_wire_payload(container.subspan(start, derived.layout.payload_bytes), key);
    crypto::Sha256 hash;
    auto container_digest = crypto::sha256(container);
    hash.update(container_digest.data(), container_digest.size());
    hash.update(derived.source);
    auto digest = hash.finish();
    decoded.state_sha256 = hex_lower(digest);
    decoded.layout = derived.layout;
    return decoded;
}

}  // namespace ipa::fairplay::current
