// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "fairplay/fairplay_page.h"

#include <cstring>

namespace ipa::fairplay {

namespace {

constexpr uint8_t kFixedPageAesKey[16] = {0xf5, 0x88, 0xff, 0xe1, 0x89, 0xf9, 0x89, 0xf8,
                                          0xe1, 0xf8, 0x89, 0xfe, 0x8a, 0xe1, 0xf4, 0xfe};
constexpr size_t kPermutations[4][8] = {
    {0, 1, 2, 3, 4, 5, 6, 7},
    {2, 1, 0, 3, 4, 7, 6, 5},
    {2, 0, 4, 1, 6, 3, 7, 5},
    {1, 2, 4, 0, 7, 3, 5, 6},
};
constexpr uint32_t kPairXor[4] = {0x1e2a7432, 0x087be9c2, 0xa2eb0b97, 0x7ccc42c1};
constexpr uint32_t kOutputXor[4] = {0x0b770182, 0xbb5b7b69, 0x5f8c31bf, 0xa6e7227a};

inline uint8_t xtime(uint8_t value) { return uint8_t((value << 1) ^ ((value & 0x80) ? 0x1b : 0)); }

void mix_column(const uint8_t* input, uint8_t* out) {
    uint8_t doubled[4];
    for (int i = 0; i < 4; ++i) doubled[i] = xtime(input[i]);
    out[0] = doubled[0] ^ doubled[1] ^ input[1] ^ input[2] ^ input[3];
    out[1] = input[0] ^ doubled[1] ^ doubled[2] ^ input[2] ^ input[3];
    out[2] = input[0] ^ input[1] ^ doubled[2] ^ doubled[3] ^ input[3];
    out[3] = doubled[0] ^ input[0] ^ input[1] ^ input[2] ^ doubled[3];
}

void inverse_mix_column(const uint8_t* input, uint8_t* out) {
    uint8_t doubled[4], quadrupled[4], octupled[4], m09[4], m0b[4], m0d[4], m0e[4];
    for (int i = 0; i < 4; ++i) {
        doubled[i] = xtime(input[i]);
        quadrupled[i] = xtime(doubled[i]);
        octupled[i] = xtime(quadrupled[i]);
        m09[i] = octupled[i] ^ input[i];
        m0b[i] = octupled[i] ^ doubled[i] ^ input[i];
        m0d[i] = octupled[i] ^ quadrupled[i] ^ input[i];
        m0e[i] = octupled[i] ^ quadrupled[i] ^ doubled[i];
    }
    out[0] = m0e[0] ^ m0b[1] ^ m0d[2] ^ m09[3];
    out[1] = m09[0] ^ m0e[1] ^ m0b[2] ^ m0d[3];
    out[2] = m0d[0] ^ m09[1] ^ m0e[2] ^ m0b[3];
    out[3] = m0b[0] ^ m0d[1] ^ m09[2] ^ m0e[3];
}

inline uint32_t masked_select(uint32_t value, uint32_t gate) {
    return (((value ^ 0x2919f272u) & ~gate) | (gate & 0xd6e60000u)) ^ 0x29192e1eu;
}

inline uint32_t feed_term(uint16_t value, uint16_t mask_source) {
    uint32_t high = (uint32_t(value) << 16) ^ 0xff99de03u;
    uint32_t mask = uint32_t(mask_source) ^ 0xffff2207u;
    uint32_t fallback = uint32_t(mask_source) & 0x21fcu;
    return ((high & mask) | fallback) ^ 0x23f5de6fu;
}

inline uint64_t post_square(uint32_t value, uint32_t constant) {
    uint64_t product = uint64_t(value) * uint64_t(value);
    uint64_t high = product >> 32;
    uint64_t correction = high - 0x0d09f9b1421db190ull - ((high << 1) & 0x17bc49ce0ull);
    return product ^ uint64_t(constant) ^ correction;
}

}  // namespace

namespace detail {

Key16 page_fold(const Key16& input) {
    uint16_t initial[8];
    for (int i = 0; i < 8; ++i) initial[i] = uint16_t(be16(input.data() + i * 2) ^ 0xdc6c);
    uint16_t state[8];
    std::memcpy(state, initial, sizeof state);
    for (const auto& permutation : kPermutations) {
        uint16_t next[8];
        for (int pair = 0; pair < 4; ++pair) {
            uint32_t left = uint32_t(state[permutation[pair * 2]] ^ 0xdc6c);
            uint32_t right = uint32_t(state[permutation[pair * 2 + 1]] ^ 0xdc6c);
            uint32_t sum = left + right;
            uint32_t square = (sum * sum) ^ kPairXor[pair];
            uint32_t carry = sum >> 16;
            next[pair * 2] = uint16_t(square ^ (carry * carry) ^ 0xd470);
            next[pair * 2 + 1] = uint16_t((square >> 16) ^ 0xaa12);
        }
        std::memcpy(state, next, sizeof state);
    }
    uint32_t gate3 = uint32_t(uint16_t(state[3] ^ 0xdc6c)) << 16;
    uint32_t gate6 = uint32_t(uint16_t(state[6] ^ 0xdc6c)) << 16;
    uint32_t gate7 = uint32_t(uint16_t(state[7] ^ 0xdc6c)) << 16;
    uint32_t combined[4] = {
        masked_select(state[2], gate3) + feed_term(state[1], state[0]),
        masked_select(state[4], gate6) + feed_term(state[2], state[0]),
        masked_select(state[5], gate7) + feed_term(state[3], state[0]),
        masked_select(state[6], gate7) + feed_term(state[5], state[4]),
    };
    Key16 output{};
    for (int pair = 0; pair < 4; ++pair) {
        uint64_t square = post_square(combined[pair], kOutputXor[pair]);
        store_be16(output.data() + pair * 4, uint16_t(initial[pair * 2] ^ uint16_t(square) ^ 0x0b59));
        store_be16(output.data() + pair * 4 + 2, uint16_t(initial[pair * 2 + 1] ^ uint16_t(square >> 16) ^ 0x3188));
    }
    return output;
}

}  // namespace detail

Key16 app_mask_from_logical_key(const Key16& logical) {
    uint8_t encoded[16];
    for (int column = 0; column < 4; ++column) {
        const uint8_t* word = logical.data() + column * 4;
        uint8_t reversed[4] = {word[3], word[2], word[1], word[0]};
        mix_column(reversed, encoded + column * 4);
    }
    static constexpr uint32_t kWriters[4] = {0x1467cdb1, 0xbea0cbf9, 0xea98d9d3, 0x477a1e20};
    Key16 state{};
    for (uint32_t column = 0; column < 4; ++column) {
        uint8_t mixed[4];
        inverse_mix_column(encoded + column * 4, mixed);
        uint32_t value = 0;
        for (uint8_t byte : mixed) value = (((value & 0x00ffffffu) << 8) | uint32_t(byte)) + 0x7db82c18u;
        uint32_t result = (value + (column + 13) * 0x594ec277u + 0x8603bbe8u) ^ 0x07d2f11eu ^ kWriters[column];
        store_be32(state.data() + column * 4, result);
    }
    static constexpr uint8_t kMask[16] = {0xe6, 0x3d, 0xc3, 0x4e, 0x30, 0x8b, 0xb3, 0x1f,
                                          0x0c, 0xb2, 0xa1, 0x33, 0xca, 0x49, 0x1b, 0xc0};
    for (int i = 0; i < 16; ++i) state[i] ^= kMask[i];
    secure_zero(encoded, sizeof encoded);
    return state;
}

PageKeyDeriver PageKeyDeriver::from_logical_key(const Key16& logical) {
    SecretKey16 mask(app_mask_from_logical_key(logical));
    SecretKey16 effective;
    for (int i = 0; i < 16; ++i) effective.bytes[i] = kFixedPageAesKey[i] ^ mask.bytes[i];
    return PageKeyDeriver(effective);
}

PageKeyDeriver PageKeyDeriver::from_work_key(const Key16& work) { return PageKeyDeriver(work); }

Key16 PageKeyDeriver::page_key(const uint8_t wrapped[16], uint64_t crypt_offset) const {
    uint8_t padding[8];
    store_be64(padding, crypt_offset);
    uint8_t blocks[3][16];
    std::memcpy(blocks[0], wrapped + 8, 8);
    std::memcpy(blocks[0] + 8, padding, 8);
    std::memcpy(blocks[1], wrapped, 16);
    std::memcpy(blocks[2], padding, 8);
    std::memcpy(blocks[2] + 8, wrapped, 8);
    for (auto& block : blocks) cipher_.encrypt_block(block);
    Key16 state;
    std::memcpy(state.data(), blocks[0], 16);
    state = detail::page_fold(state);
    for (int i = 0; i < 16; ++i) state[i] ^= blocks[1][i];
    state = detail::page_fold(state);
    for (int i = 0; i < 16; ++i) state[i] ^= blocks[2][i];
    Key16 result = detail::page_fold(state);
    secure_zero(blocks, sizeof blocks);
    secure_zero(state.data(), state.size());
    return result;
}

}  // namespace ipa::fairplay
