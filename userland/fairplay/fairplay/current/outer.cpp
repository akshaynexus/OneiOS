// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Bounded current SIDB source derivation (port of fairplay_current/outer.rs,
// UnfairPlay b3a7a432, MIT). The production path uses semantic state only.
#include <algorithm>
#include <array>
#include <bit>
#include <memory>
#include <cstring>
#include <initializer_list>
#include <span>
#include <tuple>
#include <utility>

#include "core/error.h"
#include "core/operation.h"
#include "fairplay/current/current.h"

namespace ipa::fairplay::current::outer {

namespace detail {
OuterState::~OuterState() {
    secure_zero(words.data(), sizeof words);
    secure_zero(hardware.data(), sizeof hardware);
    secure_zero(&hardware_index, sizeof hardware_index);
    secure_zero(codec.data(), sizeof codec);
    secure_zero(source.data(), sizeof source);
    secure_zero(tail.data(), sizeof tail);
    secure_zero(writer.data(), sizeof writer);
    secure_zero(&optional_word, sizeof optional_word);
}
}  // namespace detail

namespace {

using detail::OuterState;

constexpr size_t kMaxModulus = 18;
constexpr size_t kMaxPayload = size_t(1) << 20;

struct Term {
    uint32_t mask;
    uint64_t product;
};
struct Route {
    uint32_t rotate;
    uint32_t mask;
};
struct Routes {
    uint32_t count;
    Route items[3];
};

struct Digest {
    uint32_t x0 = 0, x4 = 0, x10 = 0, x27 = 0, x28 = 0, counter = 0, codec_selector = 0;
    ~Digest() {
        volatile uint32_t* words[] = {&x0, &x4, &x10, &x27, &x28, &counter, &codec_selector};
        for (auto* word : words) *word = 0;
    }
};

inline uint32_t rotl32(uint32_t value, uint32_t shift) { return std::rotl(value, int(shift & 31)); }

uint32_t polynomial(std::span<const uint32_t> inputs, std::span<const Term> terms) {
    uint32_t output = 0;
    for (const auto& term : terms) {
        uint32_t value = term.mask;
        uint64_t product = term.product;
        while (product != 0) {
            value &= inputs[std::countr_zero(product)];
            product &= product - 1;
        }
        output ^= value;
    }
    return output;
}
[[maybe_unused]] uint32_t polynomial(std::initializer_list<uint32_t> inputs, std::span<const Term> terms) {
    return polynomial(std::span<const uint32_t>(inputs.begin(), inputs.size()), terms);
}

#include "fairplay/current/outer_math.inc"

uint32_t route_byte(uint8_t value, const Routes& routes) {
    uint32_t out = 0;
    for (uint32_t i = 0; i < routes.count; ++i)
        out ^= rotl32(uint32_t(value), routes.items[i].rotate) & routes.items[i].mask;
    return out;
}

bool digest_step(Digest& state, const std::array<uint8_t, 6>& hardware, const std::array<uint8_t, 43>& codec,
                 size_t base) {
    bool exit = state.counter == 0x6247750eu;
    uint32_t core = state.x0 ^ rotl32(state.x4, 20) ^ rotl32(state.x10, 22) ^ rotl32(state.x28, 17);
    uint32_t next[5] = {
        core ^ 0x4ff57b2bu,
        0xe11c7ff6u ^ (state.x4 & 0xfff7bfffu) ^ (state.x10 & 0xfffffdffu),
        state.x4,
        state.x10,
        state.x28,
    };
    size_t phase = size_t(state.codec_selector + 0x9fce6288u) % 13;
    for (size_t index = 0; index < 6; ++index) {
        for (size_t lane = 0; lane < 5; ++lane)
            next[lane] ^= route_byte(hardware[(base + index) % 6], OUTER_DIGEST_HARDWARE_MAPS[index][lane]);
    }
    for (size_t index = 0; index < 13; ++index) {
        for (size_t lane = 0; lane < 5; ++lane)
            next[lane] ^= route_byte(codec[4 + (phase + index) % 13], OUTER_DIGEST_CODEC_MAPS[index][lane]);
    }
    state.x0 = state.x27 ^ (next[0] & 0xc7a9ffefu) ^ next[1];
    state.x27 = next[0];
    state.x4 = next[2];
    state.x10 = next[3];
    state.x28 = next[4];
    state.counter = state.counter - 1;
    secure_zero(next, sizeof next);
    return exit;
}

std::tuple<uint32_t, uint32_t, uint32_t> front(const std::array<uint32_t, 167>& table, uint32_t base,
                                               OuterState& state, uint32_t x1, uint32_t seed) {
    auto [counter, valid] = outer_digest_initial_counter(x1, seed);
    if (!valid) bail("current outer digest has an unmapped control state");
    Digest digest;
    digest.x0 = state.words[0];
    digest.x4 = state.words[3];
    digest.x10 = state.words[2];
    digest.x27 = state.words[1];
    digest.x28 = state.words[4];
    digest.counter = counter;
    digest.codec_selector = 0x60319d93u;
    bool complete = false;
    for (int i = 0; i < 1024; ++i) {
        op::check();
        bool exit = digest_step(digest, state.hardware, state.codec, (state.hardware_index + 2) % 6);
        digest.codec_selector = digest.codec_selector - 1;
        if (exit) {
            complete = true;
            break;
        }
    }
    if (!complete) bail("current outer digest exceeded its iteration bound");
    auto [words, core] = front_words(table, base, digest);
    auto hooks = hook_seeds(table, base, digest, core);
    uint32_t common = words[1] ^ (words[4] >> 11) ^ 0x3b;
    for (size_t i = 0; i < 12; ++i) {
        const uint32_t* offsets = OUTER_FRONT_SOURCE_EXTRAS[i];
        auto tap = [&](uint32_t offset) { return table[(base + offset) % 167]; };
        state.source[i] = uint8_t(common ^ tap(offsets[0]) ^ (tap(offsets[1]) >> 9) ^ (tap(offsets[2]) >> 22));
    }
    static constexpr uint32_t kTail[4][3] = {{36, 160, 118}, {159, 116, 74}, {115, 72, 30}, {71, 28, 153}};
    for (size_t i = 0; i < 4; ++i) {
        auto tap = [&](uint32_t offset) { return table[(7 * base + offset) % 167]; };
        state.source[12 + i] = uint8_t(uint8_t(tap(kTail[i][0])) ^ uint8_t(state.words[1]) ^
                                       uint8_t(state.words[4] >> 13) ^ uint8_t(tap(kTail[i][1]) >> 17) ^
                                       uint8_t(tap(kTail[i][2]) >> 7) ^ 0xd3);
    }
    state.words = words;
    secure_zero(words.data(), sizeof words);
    return hooks;
}

uint32_t advance_seed(uint32_t seed, uint32_t iterations) {
    if (iterations == 0) return seed;
    uint32_t phase = outer_writer_seed_step(seed) - OUTER_WRITER_SEED_BASE;
    return OUTER_WRITER_SEED_BASE + (phase + OUTER_WRITER_SEED_STRIDE * ((iterations - 1) % 167)) % 167;
}

uint32_t optional_transform(uint32_t input) {
    if ((input & 0xffffff00u) != 0x976dec00u) bail("unsupported optional outer input");
    uint32_t value = input & 255;
    uint32_t delta;
    if ((value & 2) == 0) {
        delta = 0x182;
    } else if ((value & 0x0c) != 0) {
        delta = 0x17a;
    } else if ((value & 0x70) == 0x70) {
        delta = 0x09a;
    } else {
        delta = 0x19a;
    }
    return 0x976dec00u + ((value + delta) & 0x1ff);
}

void table_round(std::array<uint32_t, 167>& table, uint32_t base, OuterState& state) {
    // Taps must read the live table, including writes from earlier lanes.
    auto tap = [&](uint32_t offset) -> uint32_t { return table[(base + offset) % 167]; };
    size_t indexes[21];
    for (size_t i = 0; i < 21; ++i) indexes[i] = (base + OUTER_TABLE_LANE_OFFSETS[i]) % 167;
    uint32_t s0 = state.words[0], s1 = state.words[1], s2 = state.words[2], s3 = state.words[3], s4 = state.words[4];
    uint32_t pending_s2 = outer_table_pending_s2(s2, tap(70), tap(112), tap(154));
    uint32_t pending_s1 =
        outer_table_lane0_pending_s1(pending_s2, s0, s1, s3, tap(27), tap(69), tap(111), tap(152));
    uint32_t pending_s3 = outer_table_lane0_pending_s3(pending_s2, s0, s3, s4);
    table[indexes[0]] ^= outer_table_lane0_mask(pending_s2, s0, s1, s3, s4, tap(27), tap(69), tap(111));
    table[indexes[1]] ^= outer_table_lane1_mask(pending_s1, pending_s2, pending_s3, s4);
    s2 = pending_s2;
    table[indexes[2]] ^= outer_table_lane2_mask(pending_s1, pending_s2, pending_s3, s0, s4);
    s0 = outer_table_lane2_next_s0(pending_s2, pending_s1, pending_s3, s0);
    table[indexes[3]] ^= outer_table_lane3_mask(s0, pending_s3);
    s3 = pending_s3;
    table[indexes[4]] ^= outer_table_lane4_mask(table[4], table[101], table[115], table[119]);
    table[indexes[5]] ^= outer_table_lane5_mask(pending_s1, s3, s0);
    s1 = pending_s1;
    auto h = [&](size_t offset) { return uint32_t(state.hardware[(state.hardware_index + offset) % 6]); };
    s2 = outer_table_lane5_next_s2(s2, h(0), h(1), h(2), uint32_t(state.codec[4]), uint32_t(state.codec[6]),
                                   uint32_t(state.codec[8]));
    uint32_t pending_s4 = outer_table_lane5_pending_s4(s4, s0, pending_s1, s3);
    table[indexes[6]] ^= outer_table_lane6_mask(s1, pending_s4, s0);
    s4 = pending_s4;
    table[indexes[7]] ^= outer_table_lane7_mask(s0, s1, s3, s4, table[indexes[7]]);
    s0 = outer_table_lane7_next_s0(s0, s1, s3, s4);
    table[indexes[8]] ^= outer_table_lane8_mask(table[28], table[72], table[76], table[123]);
    s1 = outer_table_lane8_next_s1(s1, s2, s3, s4);
    table[indexes[9]] ^= outer_table_lane9_mask(s2, s0, s4);
    table[indexes[10]] ^= outer_table_lane10_mask(s2, s3, s4);
    table[indexes[11]] ^= outer_table_lane11_mask(s2, s0, s3, s1);
    table[indexes[12]] ^= outer_table_lane12_mask(s1, s0, s3, s4);
    table[indexes[13]] ^= outer_table_lane13_mask(s3, s2, s4);
    table[indexes[14]] ^= outer_table_lane14_mask(s0, s2, s3, s4);
    table[indexes[15]] ^= outer_table_lane15_mask(table[27], table[56], table[88], table[141]);
    s4 = outer_table_lane15_next_s4(s1, s4, s2, s0);
    table[indexes[16]] ^= outer_table_lane16_mask(s1, s2, s3);
    table[indexes[17]] ^= outer_table_lane17_mask(s0, s1, s3);
    table[indexes[18]] ^= outer_table_lane18_mask(s1, s3, s0, s2, table[indexes[18]]);
    uint32_t mix = outer_table_lane18_mix(s0, s2, s1, s3);
    table[indexes[19]] ^= outer_table_lane19_mask(mix, s1, s4, tap(2), tap(44), tap(86));
    uint32_t late = outer_table_lane19_late_mix(mix, tap(2), tap(44), tap(86));
    uint32_t pending_s0 = late ^ 0x71563c28u;
    table[indexes[20]] ^= outer_table_lane20_mask(pending_s0, s1, late, s3);
    state.words = {pending_s0, s1, s2, s3, s4};
    state.hardware_index = (state.hardware_index + 5) % 6;
}

void cycle(OuterState& state, uint8_t current_byte) {
    auto h = [&](size_t o) { return uint32_t(state.hardware[(state.hardware_index + o) % 6]); };
    auto c = [&](size_t o) { return uint32_t(state.codec[o]); };
    uint32_t current = current_byte;
    state.words[0] ^= (h(0) << 5) ^ (h(1) << 8) ^ rotl32(h(2), 30) ^ (current << 3) ^ (current << 9) ^ (current << 20);
    state.words[1] ^= (h(3) << 4) ^ (h(4) << 14) ^ (h(5) << 18) ^ (current << 3) ^ (current << 10) ^
                      rotl32(current, 30) ^ rotl32(c(8), 26) ^ (c(10) << 14) ^ (c(12) << 10);
    state.words[2] ^= (h(1) << 7) ^ (h(2) << 2) ^ (h(2) << 15) ^ (h(3) << 12) ^ (h(3) << 18) ^ rotl32(h(4), 28) ^
                      (current << 5) ^ (current << 6) ^ (current << 13) ^ (current << 16) ^ rotl32(current, 28) ^
                      (c(5) << 16) ^ (c(7) << 5) ^ rotl32(c(10), 25) ^ (c(12) << 17) ^ (c(14) << 7) ^ (c(16) << 23);
    state.words[3] ^= (h(0) << 12) ^ (h(1) << 22) ^ (h(5) << 1) ^ (current << 2) ^ (current << 3) ^
                      (current << 15) ^ (current << 21) ^ (current << 23) ^ rotl32(c(5), 28) ^ (c(7) << 19) ^
                      (c(9) << 4);
    state.words[4] ^= rotl32(h(0), 26) ^ (h(4) << 1) ^ (h(5) << 11) ^ (current << 7) ^ (current << 11) ^
                      (current << 16) ^ (current << 18) ^ rotl32(current, 28) ^ (c(4) << 3) ^ rotl32(c(13), 28) ^
                      (c(15) << 14);
}

bool stop_step(const std::array<uint32_t, 5>& words, uint32_t& accumulator) {
    uint32_t target = 0x05010000u;
    uint32_t w11 = target ^ 0x050183f6u;
    uint32_t w9 = words[3] ^ 0x189c788bu ^ words[2];
    uint32_t w10 = words[1];
    w9 |= w10 ^ 0xdc6e37eau;
    uint32_t w12 = words[4] ^ 0xc7c208dcu;
    uint32_t w14 = words[2] ^ 0x00000c09u;
    uint32_t w13 = words[2] ^ 0x399b2000u;
    w13 = uint32_t(((uint64_t(w14) << 32) | uint64_t(w13)) >> 13);
    w14 = w11 + 0xfa8e2a8cu;
    w10 = (w14 ^ w10) & w12 & w13;
    w9 |= w10;
    w10 = 0x0fc20444u & (w9 << 1);
    w9 = w9 - w10 + 0x87e10222u;
    w10 = (accumulator ^ 0x5db37cfeu) & (w9 ^ 0x87e10222u);
    w9 = (w9 & 0x4d191d94u) ^ w10;
    accumulator = w9 ^ 0x15ab616au;
    return w9 == target;
}

}  // namespace

namespace detail {

uint32_t full_iteration(std::array<uint32_t, 167>& table, uint32_t base, OuterState& state, uint32_t& x1,
                        uint32_t& seed) {
    op::check();
    if (base >= 167 || state.hardware_index >= 6) bail("invalid current outer state geometry");
    uint32_t initial_seed = seed;
    size_t first = outer_optional_first_index(initial_seed);
    size_t second = (table[first] ^ 0x224ea33bu) % 167;
    uint32_t input = outer_optional_decode(table[second]);
    state.optional_word = ((input & 0xffffff00u) == 0x976dec00u && (uint8_t(input) >= 0x80 || uint8_t(input) == 0x0d))
                              ? optional_transform(input)
                              : input;
    auto [even, odd, tail] = front(table, base, state, x1, seed);
    uint32_t even_index = (advance_seed(initial_seed, (144 * base + 5) % 167) + 0xf587d089u) % 167;
    uint32_t odd_index = (advance_seed(initial_seed, (144 * base + 129) % 167) + 0xf587d089u) % 167;
    for (size_t i = 0; i < 50; ++i) {
        size_t a = even_index;
        state.source[32 + 2 * i] =
            uint8_t(even ^ (table[a] >> 9) ^ table[(a + 42) % 167] ^ (table[(a + 41) % 167] >> 23) ^ 0x6d);
        even_index = uint32_t((a + 41) % 167);
        a = odd_index;
        state.source[33 + 2 * i] =
            uint8_t(odd ^ (table[a] >> 19) ^ table[(a + 42) % 167] ^ (table[(a + 82) % 167] >> 13) ^ 0x87);
        odd_index = uint32_t((2 * a + 41) % 167);
    }
    size_t tail_index = size_t(advance_seed(initial_seed, (139 * base) % 167) + 0xf587d089u) % 167;
    for (auto& byte : state.tail) {
        size_t a = tail_index;
        byte = uint8_t(tail ^ (table[a] >> 18) ^ table[(a + 42) % 167] ^ (table[(a + 83) % 167] >> 2) ^ 0xb8);
        tail_index = (tail_index + 166) % 167;
    }
    if (!pre_round(table, base, state)) bail("invalid current outer pre-round");
    table_round(table, base, state);
    seed = advance_seed(seed, (139 * base + 29) % 167);
    uint32_t x14 = state.words[2];
    uint32_t x16 = state.words[0];
    uint32_t writer_seed = state.words[4];
    size_t writer_start = size_t(seed + 0xf587d089u) % 167;
    std::array<uint32_t, 140> controls{};
    size_t indexes[4];
    static constexpr uint32_t kOffsets[4] = {77, 36, 119, 161};
    for (size_t i = 0; i < 4; ++i) indexes[i] = (base + kOffsets[i]) % 167;
    for (auto& control : controls) {
        control = x16;
        std::tie(x14, x16) =
            outer_post_round_step(x14, x16, table[indexes[0]], table[indexes[1]], table[indexes[2]], table[indexes[3]]);
        seed = outer_writer_seed_step(seed);
        for (auto& index : indexes) index = (index + 36) % 167;
    }
    state.words[0] = x16;
    state.words[2] = x14;
    for (size_t i = 0; i < controls.size(); ++i) {
        size_t index = (writer_start + i * 36) % 167;
        state.writer[i] = uint8_t(uint8_t(controls[i] >> 11) ^ uint8_t(writer_seed) ^ uint8_t(table[index] >> 19) ^
                                  uint8_t(table[(index + 42) % 167]) ^ uint8_t(table[(index + 82) % 167] >> 17) ^ 0xd2);
    }
    std::memcpy(state.source.data() + 92, state.writer.data(), 132);
    secure_zero(controls.data(), sizeof controls);
    x1 = 0x60319e4bu;
    auto [next, valid] = next_outer_table_base(base);
    (void)valid;
    return next;
}

}  // namespace detail

size_t root_cursor(BytesView hardware) {
    if (hardware.size() != 6) bail("current recovery requires a six-byte hardware identity");
    uint32_t hash = 0;
    uint32_t poly = 0;
    uint32_t multiplier = 0x5f64ac89u;
    static constexpr uint32_t kFactors[6] = {0, 13, 15, 11, 19, 9};
    for (size_t i = 0; i < 6; ++i) {
        uint32_t value = hardware[i];
        hash ^= value * multiplier + 0x1b4591cdu;
        poly = poly * kFactors[i] + value;
        multiplier += 0x34139u;
    }
    return 1 + size_t((hash ^ poly) % 12);
}

SelectionSource derive_selection_source(BytesView container, BytesView hardware) {
    if (hardware.size() != 6 || container.size() < 4 + 13 + 16 || container.size() > kMaxPayload + 4 + 372 + 16 ||
        be32(container.data()) != 0x0007000bu)
        bail("unsupported current SIDB version or input geometry");
    auto table = std::make_unique<std::array<uint32_t, 167>>(CURRENT_OUTER_INITIAL_TABLE);
    struct TableWipe {
        std::array<uint32_t, 167>& table;
        ~TableWipe() { secure_zero(table.data(), sizeof table); }
    } wipe{*table};
    OuterState state;
    state.words = CURRENT_OUTER_INITIAL_WORDS;
    std::memcpy(state.hardware.data(), hardware.data(), 6);
    state.hardware_index = 0;
    state.optional_word = CURRENT_OUTER_INITIAL_OPTIONAL_WORD;
    std::memcpy(state.codec.data() + 4, container.data() + 4, 13);
    uint32_t x1 = CURRENT_OUTER_INITIAL_X1;
    uint32_t seed = CURRENT_OUTER_INITIAL_COUNTER_SEED;
    uint32_t base = OUTER_TABLE_INITIAL_BASE;
    uint32_t accumulator = 0xaf549e95u;
    size_t available = std::min<size_t>(372, container.size() - 4 - 16);
    size_t cycles = 0;
    for (size_t iteration = 1; iteration <= 11 * available - 2; ++iteration) {
        base = detail::full_iteration(*table, base, state, x1, seed);
        if (iteration >= 9 && (iteration - 9) % 11 == 0) {
            cycles += 1;
            cycle(state, container[4 + cycles - 1]);
            x1 = 0x60319d87u;
            if (cycles >= 14 && stop_step(state.words, accumulator)) {
                size_t payload_offset = 4 + cycles;
                size_t payload_bytes = container.size() - payload_offset - 16;
                size_t count = size_t(0x0976dec8u ^ (state.optional_word >> 4));
                if (payload_bytes == 0 || payload_bytes % 16 != 0 || payload_bytes > kMaxPayload || count < 1 ||
                    count > kMaxModulus)
                    bail("current SIDB has unmapped source or payload geometry");
                SecretBytes source(32 + 16 * kMaxModulus);
                std::memcpy(source.data(), state.source.data(), 224);
                std::memcpy(source.data() + 224, state.writer.data() + 132, 8);
                std::memcpy(source.data() + 232, state.tail.data() + 40, 88);
                size_t length = 32 + 16 * count;
                SelectionSource result;
                result.source = SecretBytes(Bytes(source.data(), source.data() + length));
                result.layout = Layout{cycles,
                                       payload_offset,
                                       payload_bytes,
                                       length,
                                       count,
                                       size_t(container[payload_offset - 1]) % count,
                                       root_cursor(hardware),
                                       iteration};
                return result;
            }
        }
    }
    bail("current SIDB codec did not reach its bounded exit");
}

}  // namespace ipa::fairplay::current::outer
