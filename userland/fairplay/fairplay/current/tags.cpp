// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Hardware-dependent tag constructor (port of fairplay_current/tags.rs, UnfairPlay b3a7a432, MIT).
#include <algorithm>
#include <cstring>

#include "core/crypto.h"
#include "core/error.h"
#include "core/operation.h"
#include "fairplay/current/current.h"

namespace ipa::fairplay::current {

const char* const kSemanticTags[44] = {
    "sean", "vers", "grup", "head", "guid", "user", "sess", "key ", "valu", "type", "salt", "iviv",
    "sign", "tail", "itgr", "rand", "usag", "flur", "dong", "dval", "dtyp", "dsal", "dgui", "rbag",
    "time", "cfid", "poli", "leew", "dirs", "dstg", "filt", "base", "suff", "poli", "rtal", "rori",
    "rwri", "gval", "dval", "qhtz", "hi32", "drml", "mpos", "dmid",
};

namespace {

// Public substitution table from the mapped reference constructor.
constexpr uint8_t kSubstitution[256] = {
    0xa4, 0x24, 0xf0, 0xde, 0x86, 0x8b, 0x16, 0xbb, 0x27, 0x32, 0x0b, 0xfa, 0x76, 0x4b, 0xdb, 0x43,
    0x6b, 0x41, 0x2a, 0x8d, 0x19, 0xb6, 0x97, 0x98, 0x13, 0xa5, 0xb3, 0x71, 0x09, 0x69, 0x83, 0x3c,
    0x77, 0x89, 0x08, 0xbe, 0x40, 0xbf, 0x5b, 0xda, 0xdd, 0x9e, 0x9b, 0x46, 0x51, 0x3d, 0xeb, 0x90,
    0x0d, 0x88, 0xab, 0xe6, 0xfd, 0xc3, 0x54, 0xae, 0x0f, 0x20, 0x60, 0x96, 0x95, 0xf9, 0x56, 0x8e,
    0xad, 0xb4, 0x6c, 0xed, 0x36, 0x4d, 0xc6, 0x68, 0xf1, 0x9f, 0x3a, 0x50, 0x58, 0xe3, 0x17, 0x1d,
    0x1c, 0xd9, 0x1e, 0x5a, 0x3e, 0x39, 0xe7, 0xb2, 0xc2, 0xe9, 0x48, 0xc7, 0x63, 0x21, 0x52, 0x2f,
    0xd3, 0xe0, 0x37, 0x38, 0xea, 0x14, 0xb0, 0xa1, 0x00, 0x5e, 0x8a, 0xd6, 0x57, 0x6e, 0x79, 0x87,
    0x78, 0x1f, 0x6f, 0xc4, 0x93, 0x30, 0x23, 0x2c, 0x2b, 0xc5, 0x22, 0xfc, 0x2d, 0x35, 0xe8, 0xa3,
    0x81, 0x8f, 0x45, 0x73, 0xe5, 0xf8, 0x44, 0x7f, 0xb7, 0x92, 0x0a, 0xe4, 0xc0, 0x74, 0xf2, 0x4c,
    0x9a, 0xce, 0xb5, 0x7b, 0x6a, 0xcd, 0x7c, 0x94, 0x75, 0xf4, 0xbd, 0xcb, 0x64, 0x66, 0x62, 0xbc,
    0xb9, 0x6d, 0x05, 0xc9, 0xdc, 0xef, 0xca, 0xf7, 0x72, 0xd1, 0x03, 0x5f, 0xcf, 0xfe, 0x18, 0xaf,
    0xd7, 0xdf, 0xe1, 0x82, 0xe2, 0xc1, 0x61, 0x34, 0xa8, 0x85, 0x2e, 0x9d, 0x53, 0x07, 0xfb, 0x33,
    0x55, 0xaa, 0x0e, 0x26, 0x5c, 0x25, 0x9c, 0xa7, 0x10, 0x80, 0x1a, 0xcc, 0xd5, 0x29, 0xc8, 0xa6,
    0xf6, 0x7d, 0x5d, 0xf5, 0x04, 0x47, 0x4e, 0x49, 0x70, 0xd8, 0xa2, 0xd2, 0xd4, 0x3b, 0x67, 0x28,
    0x0c, 0x31, 0x4a, 0x06, 0x3f, 0x99, 0x12, 0xec, 0xac, 0x11, 0xa0, 0xd0, 0x01, 0x4f, 0x91, 0x59,
    0xb8, 0x02, 0x7a, 0xa9, 0xb1, 0xba, 0x8c, 0x15, 0x1b, 0x7e, 0x65, 0xee, 0x84, 0xff, 0xf3, 0x42,
};

inline uint8_t rotl8(uint8_t value, uint32_t shift) {
    shift &= 7;
    return shift == 0 ? value : uint8_t((value << shift) | (value >> (8 - shift)));
}
inline uint8_t rotr8(uint8_t value, uint32_t shift) {
    shift &= 7;
    return shift == 0 ? value : uint8_t((value >> shift) | (value << (8 - shift)));
}

void mix_step(uint8_t* state, size_t iteration) {
    // Indexed stores intentionally precede later reads, including aliases.
    size_t i = iteration & 255;
    switch (state[i] & 3) {
        case 0: {
            uint32_t x = state[i];
            uint32_t y = state[(5 * i + 8) & 255];
            uint32_t x2 = x * x, y2 = y * y;
            uint32_t p = y + 231u * x * y2 + x2 * y2 * y + 11u * x2 * x * y2 * y2 * y + 117u * x2 * x2 * x;
            // The native polynomial wraps before its signed remainder.
            uint32_t r = uint32_t(int32_t(p) % 599);
            uint8_t index = uint8_t(r * 129u + 201u);
            state[i] = kSubstitution[index] ^ 0x1b;
            break;
        }
        case 1: {
            uint32_t x = (uint32_t(state[i]) << 8) | uint32_t(state[(i + 3) & 255]);
            uint32_t y = (uint32_t(state[(i + 5) & 255]) << 8) | uint32_t(state[(i + 9) & 255]);
            uint32_t x2 = x * x, y2 = y * y;
            uint32_t n = 0x7e0du + 0xf707u * x * y2 * y2 * y + 0xa14bu * x2 * x2 * x * y;
            state[i] = uint8_t(int32_t(n) % 0xf6eb);
            break;
        }
        default: {
            if ((state[i] & 3) == 2) {
                state[i] = uint8_t(21u - 5u * uint8_t(kSubstitution[state[i]] ^ 0x1b));
                state[i] = uint8_t((state[i] ^ state[(i + 11) & 255]) + 1);
            }
            state[i] = rotr8(state[i], state[(i + 1) & 255]);
            uint32_t p = (uint32_t(state[i]) << 24) | (uint32_t(state[(i + 17) & 255]) << 16) |
                         (uint32_t(state[(2 * i) & 255]) << 8) | uint32_t(state[(i * i + 17) & 255]);
            uint32_t x = p + ((p << 3) ^ (p >> 5));
            uint32_t y = x >> 8, z = x >> 16;
            uint32_t y2 = y * y, z2 = z * z;
            state[i] = uint8_t(x * x * x + y2 * y2 * y + z2 * z2 * z2 * z + z);
            break;
        }
    }
}

}  // namespace

Codebook generate_codebook(BytesView hardware) {
    if (hardware.size() != 6) bail("tag constructor requires a six-byte hardware identity");
    op::check();
    uint8_t state[256];
    for (size_t i = 0; i < 256; ++i) {
        size_t q = i / 6, r = i % 6;
        size_t shift = ((q ^ ((q & 2) << 1)) + 5 * q * r) & 7;
        state[i] = rotl8(hardware[r], uint32_t(shift));
    }
    size_t iterations = 2569 + 256 * size_t(hardware[3] % 7);
    for (size_t iteration = 0; iteration < iterations; ++iteration) {
        op::check();
        mix_step(state, iteration);
    }
    static constexpr uint8_t kTagKey[16] = {0x8c, 0x92, 0x0e, 0x14, 0x8b, 0x4f, 0x48, 0xa6,
                                            0x2f, 0x8a, 0x54, 0x97, 0x95, 0x23, 0x38, 0xcd};
    crypto::Aes cipher(BytesView(kTagKey, 16));
    uint8_t chain[16];
    for (int i = 0; i < 16; ++i) chain[i] = uint8_t(i);
    for (size_t offset = 0; offset < 256; offset += 16) {
        op::check();
        uint8_t* chunk = state + offset;
        for (int i = 0; i < 16; ++i) chunk[i] ^= chain[i];
        cipher.encrypt_block(chunk);
        std::memcpy(chain, chunk, 16);
    }
    Codebook result;
    for (size_t i = 0; i < 44; ++i) {
        uint32_t value = be32(state + 4 * i) * 0x75f58395u + 0x84bed201u;
        if (std::find(result.words.begin(), result.words.begin() + i, value) != result.words.begin() + i)
            bail("ambiguous tag constructor codebook");
        result.words[i] = value;
    }
    secure_zero(state, sizeof state);
    secure_zero(chain, sizeof chain);
    return result;
}

}  // namespace ipa::fairplay::current
