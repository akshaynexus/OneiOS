// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Current-format recovery entry points (port of fairplay_current.rs, UnfairPlay b3a7a432, MIT).
#include <cstring>

#include "core/crypto.h"
#include "core/error.h"
#include "core/operation.h"
#include "fairplay/current/current.h"
#include "fairplay/fairplay_key.h"
#include "fairplay/fairplay_recovery_diagnostics.h"

namespace ipa::fairplay::current {

namespace {
constexpr std::string_view kAlgorithm = "unfairplay/typed-current-enrollment/v1";
}

std::string algorithm_sha256() { return crypto::sha256_hex(view(kAlgorithm)); }

RecoveredEnrollment recover(BytesView container, BytesView hardware, BytesView sinf) {
    DecodedSidb decoded = [&] {
        try {
            return decode(container, hardware);
        } catch (...) {
            throw RecoveryProblem::annotate(current_error(), RecoveryPhase::Database);
        }
    }();
    RecoveredLicense recovered = recover_license(decoded, hardware, sinf);
    RecoveredEnrollment result;
    result.model = std::move(recovered.model);
    result.state_sha256 = decoded.state_sha256;
    result.layout = decoded.layout;
    result.route = recovered.route;
    return result;
}

RecoveredLicense recover_license(const DecodedSidb& decoded, BytesView hardware, BytesView sinf) {
    if (sinf.size() > (size_t(1) << 20)) bail("installed SINF exceeds the supported bound");
    op::check();
    SinfSelector selector = parse_sinf_selector(sinf);
    SelectedValue selected = [&] {
        try {
            return select(decoded.body, hardware, selector);
        } catch (...) {
            throw RecoveryProblem::annotate(current_error(), RecoveryPhase::Selection);
        }
    }();
    SecretKey16 key = account_key(hardware, selector.user, selector.key);
    crypto::Aes cipher(key);
    cipher.decrypt_block(selected.ciphertext.bytes.data());
    RecoveredLicense result;
    result.model = SecretBytes(4184);
    uint8_t* model = result.model.data();
    std::memcpy(model, "FPSENR2\0", 8);
    store_le32(model + 8, 2);
    store_le32(model + 12, 4184);
    auto algorithm = crypto::sha256(view(kAlgorithm));
    std::memcpy(model + 16, algorithm.data(), 32);
    store_le32(model + 48, selector.user);
    store_le32(model + 52, selector.key);
    std::memcpy(model + 56, selected.ciphertext.bytes.data(), 16);
    for (size_t offset = 88; offset < 4184; offset += 256) {
        for (size_t value = 0; value < 256; ++value) model[offset + value] = uint8_t(value);
    }
    CurrentSinfModel parsed = CurrentSinfModel::parse(result.model);
    try {
        result.logical_key = SecretKey16(
            with_context("selected SIDB value did not authenticate the SINF", [&] { return parsed.logical_key(sinf); }));
    } catch (...) {
        throw RecoveryProblem::annotate(current_error(), RecoveryPhase::License);
    }
    result.route = selected.evidence;
    return result;
}

}  // namespace ipa::fairplay::current
