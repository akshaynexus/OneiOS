// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Portable authorization for current-format FairPlay licenses
// (port of fairplay_authorization.rs; macOS export paths are not needed).
#pragma once

#include <array>
#include <cstdint>
#include <string>
#include <vector>

#include "core/bytes.h"
#include "core/error.h"
#include "fairplay/current/current.h"

namespace ipa::fairplay {

// ipatool_authorization::MAX_STATE_BYTES (crates/authorization-helper).
constexpr size_t kMaxStateBytes = 2 * 1024 * 1024;

enum class AuthorizationProblem { Missing, Invalid, NoMatch, Ambiguous, Exists, Unsupported };

// The Display text of each problem.
const char* authorization_problem_text(AuthorizationProblem problem);
ErrorKind authorization_problem_kind(AuthorizationProblem problem);
// `AuthorizationProblem::X.into()`
Error authorization_error(AuthorizationProblem problem);
// `.context(AuthorizationProblem::X)`
Error& add_authorization_context(Error& error, AuthorizationProblem problem);

std::string authorization_saved_path_for(const std::string& state_dir);

class Authorization {
public:
    static Authorization load(const std::string& path);
    static Authorization parse(BytesView bytes);
    current::RecoveredLicense license(BytesView sinf) const;

    Authorization(Authorization&&) = default;
    ~Authorization() { secure_zero(hardware_.data(), hardware_.size()); }

private:
    Authorization() = default;
    std::array<uint8_t, 6> hardware_{};
    std::vector<current::DecodedSidb> databases_;
};

namespace detail {
// export_snapshot(): writes an IPATFPA1 export of 1-2 distinct containers
// (used by tests; the macOS collection path is out of scope).
void export_containers(const std::string& path, const std::array<uint8_t, 6>& hardware,
                       const std::vector<Bytes>& containers);
// Reads a private authorization file (Missing / Invalid semantics of read()).
SecretBytes read_authorization_file(const std::string& path);
}  // namespace detail

}  // namespace ipa::fairplay
