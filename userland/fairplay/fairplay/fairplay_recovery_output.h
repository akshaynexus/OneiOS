// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Private input files (port of fairplay_recovery_output.rs open_private_file /
// read_private_bytes; the model-publication parts are not needed).
#pragma once

#include <cstdint>
#include <optional>
#include <string>

#include "core/bytes.h"
#include "core/fs.h"

namespace ipa::fairplay {

// O_NOFOLLOW|O_NONBLOCK read-only open of a regular, owner-only file whose size
// is <= limit (and == size when given).
fs::File open_private_file(const std::string& path, std::optional<uint64_t> size, uint64_t limit);
// Bounded private read (operation::copy with a limit + 1 probe).
SecretBytes read_private_bytes(const std::string& path, size_t max_size);

}  // namespace ipa::fairplay
