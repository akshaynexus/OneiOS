// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Signed FairPlay keyfile envelopes and the pinned Apple authority
// (port of fairplay_scinfo.rs). Protocol signature verification only.
#pragma once

#include <cstdint>

#include "core/bytes.h"

namespace ipa::fairplay {

struct Envelope {
    uint8_t variant = 0;
    BytesView prefix;
    BytesView certificate;
    BytesView signature;
};

Envelope parse_envelope(BytesView data);

class Trust {
public:
    // The fixed public FairPlay certification authority (the only runtime trust).
    static Trust pinned();
    // Independent authority for signed test fixtures (Rust: #[cfg(test)]).
    static Trust synthetic(Bytes modulus, Bytes exponent) { return Trust(std::move(modulus), std::move(exponent)); }

    void verify(uint8_t variant, BytesView prefix, BytesView certificate, BytesView signature) const;
    // Authenticates a complete envelope including its keyfile class; returns the variant.
    uint8_t keyfile(BytesView data, bool supp) const;

private:
    Trust(Bytes modulus, Bytes exponent) : modulus_(std::move(modulus)), exponent_(std::move(exponent)) {}
    Bytes modulus_;
    Bytes exponent_;
};

}  // namespace ipa::fairplay
