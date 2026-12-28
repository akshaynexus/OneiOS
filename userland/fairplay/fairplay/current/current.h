// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Current-format FairPlay recovery, ported from ipatool-rs fairplay_current.rs and
// fairplay_current/{class,outer,state,tags,tree}.rs (UnfairPlay b3a7a432, MIT).
// Public algorithm constants are independent of private enrollment material.
#pragma once

#include <array>
#include <cstdint>
#include <string>
#include <vector>

#include "core/bytes.h"
#include "core/json.h"
#include "fairplay/fairplay.h"
#include "fairplay/fairplay_common.h"

namespace ipa::fairplay::current {

// --- class.rs -----------------------------------------------------------------
SecretKey16 account_key(BytesView hardware, uint32_t user, uint32_t key);

// --- tags.rs ------------------------------------------------------------------
extern const char* const kSemanticTags[44];
// Serialized tag words in kSemanticTags order (hardware dependent; private).
struct Codebook {
    std::array<uint32_t, 44> words{};
    ~Codebook() { secure_zero(words.data(), sizeof words); }
};
Codebook generate_codebook(BytesView hardware);

// --- outer.rs -----------------------------------------------------------------
namespace outer {

struct Layout {
    size_t codec_bytes = 0;
    size_t payload_offset = 0;
    size_t payload_bytes = 0;
    size_t source_bytes = 0;
    size_t selector_modulus = 0;
    size_t selected_slot = 0;
    size_t root_cursor = 0;
    size_t iterations = 0;
    bool operator==(const Layout&) const = default;
};

struct SelectionSource {
    SecretBytes source;
    Layout layout;
};

size_t root_cursor(BytesView hardware);
SelectionSource derive_selection_source(BytesView container, BytesView hardware);

namespace detail {
struct OuterState {
    std::array<uint32_t, 5> words{};
    std::array<uint8_t, 6> hardware{};
    size_t hardware_index = 0;
    std::array<uint8_t, 43> codec{};
    std::array<uint8_t, 224> source{};
    std::array<uint8_t, 140> tail{};
    std::array<uint8_t, 140> writer{};
    uint32_t optional_word = 0;
    ~OuterState();
};
// One complete semantic outer iteration (exposed for the pinned Go vectors).
uint32_t full_iteration(std::array<uint32_t, 167>& table, uint32_t base, OuterState& state, uint32_t& x1,
                        uint32_t& seed);
}  // namespace detail

}  // namespace outer

// --- tree.rs ------------------------------------------------------------------
struct RouteEvidence {
    uint32_t root_version = 0;
    uint32_t account_version = 0;
    size_t type_cursor = 0;
    size_t type_length = 0;
    size_t sign_cursor = 0;
    size_t sign_length = 0;
    size_t value_cursor = 0;
    size_t value_length = 0;
    size_t selected_record_index = 0;
    size_t selected_payload_offset = 0;
    size_t selected_window_offset = 0;
    Json to_json() const;
};

struct SelectedValue {
    SecretKey16 ciphertext;
    RouteEvidence evidence;
};

SelectedValue select(BytesView body, BytesView hardware, SinfSelector selector);

// --- state.rs -----------------------------------------------------------------
struct DecodedSidb {
    SecretBytes body;
    outer::Layout layout;
    std::string state_sha256;
};

SecretKey16 selected_key(BytesView source_tail, size_t slot);
void authenticate_container(BytesView container, BytesView source);
DecodedSidb decode(BytesView container, BytesView hardware);

// --- fairplay_current.rs ------------------------------------------------------
struct RecoveredEnrollment {
    SecretBytes model;
    std::string state_sha256;
    outer::Layout layout;
    RouteEvidence route;
};

struct RecoveredLicense {
    SecretBytes model;
    SecretKey16 logical_key;
    RouteEvidence route;
};

std::string algorithm_sha256();
RecoveredEnrollment recover(BytesView container, BytesView hardware, BytesView sinf);
RecoveredLicense recover_license(const DecodedSidb& decoded, BytesView hardware, BytesView sinf);

}  // namespace ipa::fairplay::current
