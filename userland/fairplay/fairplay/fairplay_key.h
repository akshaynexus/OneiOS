// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Selector-bound FairPlay enrollment model and personalized SINF decoding
// (port of fairplay_key.rs).
#pragma once

#include <array>
#include <cstdint>
#include <optional>

#include "core/bytes.h"
#include "fairplay/fairplay.h"
#include "fairplay/fairplay_common.h"

namespace ipa::fairplay {

class CurrentSinfModel {
public:
    static constexpr size_t kTableBytes = 16 * 256;
    static constexpr size_t kV3SourceBytes = 27 * 16;

    static CurrentSinfModel parse(BytesView bytes);
    ~CurrentSinfModel();
    CurrentSinfModel(const CurrentSinfModel&) = delete;
    CurrentSinfModel& operator=(const CurrentSinfModel&) = delete;
    CurrentSinfModel(CurrentSinfModel&&) noexcept;

    Key16 logical_key(BytesView sinf) const;

private:
    CurrentSinfModel() = default;
    struct AtomSpan {
        std::array<uint8_t, 4> type;
        size_t start;
        size_t end;
    };
    Key16 legacy_inner_key(BytesView source) const;
    Key16 v3_inner_key(BytesView sinf, AtomSpan priv) const;
    static std::pair<SinfSelector, AtomSpan> sinf_private(BytesView bytes);

    uint32_t version_ = 0;
    std::optional<SinfSelector> selector_;
    std::array<uint8_t, 16> key_{};
    std::array<uint8_t, 16> whitening_{};
    std::array<uint8_t, kTableBytes> input_decode_{};
    size_t source_offset_ = 0;
    std::array<uint8_t, kTableBytes> output_encode_{};
    std::array<uint8_t, kV3SourceBytes> output_mask_{};
    std::array<uint8_t, kTableBytes> post_decode_{};
    uint8_t final_xor_ = 0;

    friend struct CurrentSinfModelTestAccess;
};

Key16 logical_from_inner(const Key16& inner);

}  // namespace ipa::fairplay
