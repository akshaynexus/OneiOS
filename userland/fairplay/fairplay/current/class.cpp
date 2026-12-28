// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Typed account-class key derivation (port of fairplay_current/class.rs, UnfairPlay b3a7a432, MIT).
#include <cstring>

#include "core/crypto.h"
#include "core/error.h"
#include "core/operation.h"
#include "fairplay/current/current.h"

namespace ipa::fairplay::current {

namespace {

constexpr uint32_t kModulus = 32767;

uint16_t power(uint64_t base, uint32_t exponent) {
    uint64_t result = 1;
    while (exponent != 0) {
        if (exponent & 1) result = result * base % kModulus;
        base = base * base % kModulus;
        exponent >>= 1;
    }
    return uint16_t(result);
}

uint8_t multiply(uint8_t left, uint8_t right) {
    uint8_t result = 0;
    for (int i = 0; i < 8; ++i) {
        if (right & 1) result ^= left;
        uint8_t high = left & 0x80;
        left = uint8_t(left << 1);
        if (high) left ^= 0x1b;
        right >>= 1;
    }
    return result;
}

uint32_t workspace(uint16_t word) {
    uint32_t seed = uint32_t(word) % kModulus;
    uint32_t exponent = seed + 1;
    std::array<uint32_t, 9> product;
    for (uint32_t i = 0; i < 9; ++i) product[i] = power(uint64_t((exponent + i) % kModulus), exponent);
    std::array<uint32_t, 9> current;
    current.fill(seed);
    for (size_t column = 0; column < 3; ++column) {
        for (size_t row = 0; row < 3; ++row) {
            op::check();
            size_t position = row * 3 + column;
            uint32_t force = 0;
            for (size_t other = 0; other < 3; ++other) {
                if (other == row) continue;
                uint64_t norm = 0;
                for (size_t coordinate = 0; coordinate < 3; ++coordinate) {
                    uint32_t difference =
                        (product[row * 3 + coordinate] + kModulus - product[other * 3 + coordinate]) % kModulus;
                    norm += uint64_t(difference) * uint64_t(difference);
                }
                uint32_t weight = power(norm % kModulus, 45);
                uint32_t delta = product[other * 3 + column] - product[position];
                force = force + delta * weight;
            }
            uint32_t exp = (product[position] + seed + current[position]) % 150;
            uint32_t forward = (force + uint32_t(power(5, exp)) + seed) % kModulus;
            current[position] = (forward + current[position]) % kModulus;
            product[position] = (product[position] + current[position]) % kModulus;
        }
    }
    uint32_t diagonal0 = product[0] + product[8];
    uint32_t diagonal1 = product[1] + product[3];
    uint32_t diagonal2 = product[2] + product[4] + product[6];
    uint32_t diagonal3 = product[5] + product[7];
    uint32_t result = diagonal0 + (diagonal1 << 8) + (diagonal2 << 16) + (diagonal3 << 24);
    secure_zero(product.data(), sizeof product);
    secure_zero(current.data(), sizeof current);
    return result;
}

}  // namespace

SecretKey16 account_key(BytesView hardware, uint32_t user, uint32_t key) {
    if (hardware.size() != 6) bail("account-class derivation requires six hardware bytes");
    op::check();
    uint8_t message[45] = {0x5b, 0x53, 0xba, 0xe2, 0xa6, 0x6f, 0x01, 0x67, 0x73,
                           0x29, 0x10, 0xc5, 0x20, 0x99, 0xb7, 0x33, 0x81};
    std::memcpy(message + 17, hardware.data(), 6);
    store_be32(message + 23, key);
    store_be32(message + 27, user);
    message[31] = 0xff;
    message[32] = 0xff;
    static constexpr uint8_t kSuffix[12] = {0x54, 0xda, 0x7b, 0x97, 0xe1, 0xf9, 0x0e, 0xc3, 0xae, 0x64, 0x6e, 0x3a};
    std::memcpy(message + 33, kSuffix, 12);
    auto digest = crypto::sha1(BytesView(message, sizeof message));
    secure_zero(message, sizeof message);
    uint8_t first[16];
    std::memcpy(first, digest.data(), 16);
    static constexpr uint8_t kClassKey[16] = {0x75, 0x8f, 0xa5, 0x2a, 0xe1, 0xb0, 0x73, 0x0b,
                                              0x84, 0x47, 0x87, 0x57, 0xf0, 0x23, 0xcd, 0x38};
    crypto::Aes cipher(BytesView(kClassKey, 16));
    cipher.encrypt_block(first);
    uint8_t second[8];
    for (int pass = 0; pass < 2; ++pass) {
        uint16_t word = be16(digest.data() + 16 + pass * 2);
        store_be32(second + pass * 4, workspace(word));
    }
    SecretKey16 result;
    for (int i = 0; i < 8; ++i) {
        uint8_t value = 0;
        for (int j = 0; j < 8; ++j) value ^= multiply(first[(i + j) % 8], second[j]);
        result.bytes[i] = value;
        result.bytes[i + 8] = value;
    }
    secure_zero(digest.data(), digest.size());
    secure_zero(first, sizeof first);
    secure_zero(second, sizeof second);
    return result;
}

}  // namespace ipa::fairplay::current
