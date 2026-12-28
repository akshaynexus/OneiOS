// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// FairPlay page-key derivation for encrypted Mach-O pages (port of fairplay_page.rs).
#pragma once

#include <cstdint>

#include "core/crypto.h"
#include "fairplay/fairplay_common.h"

namespace ipa::fairplay {

Key16 app_mask_from_logical_key(const Key16& logical);

class PageKeyDeriver {
public:
    static PageKeyDeriver from_logical_key(const Key16& logical);
    // The page cipher keyed directly by an app's work key, as an iPhone
    // credential unwraps it from the SINF (fairplay_credential.h).
    static PageKeyDeriver from_work_key(const Key16& work);
    Key16 page_key(const uint8_t wrapped[16], uint64_t crypt_offset) const;

private:
    explicit PageKeyDeriver(BytesView effective) : cipher_(effective) {}
    crypto::Aes cipher_;
};

namespace detail {
Key16 page_fold(const Key16& input);
}

}  // namespace ipa::fairplay
