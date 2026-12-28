// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Per-account FairPlay credentials minted on a jailbroken iPhone.
//
// A credential is the 16-byte account key that ipadecrypt
// (https://github.com/londek/ipadecrypt, MIT) recovers once from a jailbroken
// device. It unwraps each license's SINF priv record into the app's work key,
// which keys the same page derivation as the Mac authorization path
// (PageKeyDeriver::from_work_key). Ported from ipadecrypt's
// internal/fairplay/fairplay.go (deriveWork16), itself a port of the
// fairplay-decrypt research.
#pragma once

#include <optional>
#include <string>
#include <vector>

#include "core/bytes.h"
#include "fairplay/fairplay_common.h"

namespace ipa::fairplay {

constexpr size_t kCredentialBytes = 16;

// The work key `credential` unwraps from `sinf`'s priv record, or nothing when
// the credential is not the one of that license's account.
std::optional<Key16> credential_work_key(const Key16& credential, BytesView sinf);

// The saved credentials: every 16-byte file in <state>/fairplay/credentials.
std::string credentials_saved_dir(const std::string& state_dir);
std::vector<SecretKey16> credentials_load_dir(const std::string& dir);
std::vector<SecretKey16> credentials_saved_load(const std::string& state_dir);
bool credentials_saved_available(const std::string& state_dir);

// Validates and saves a credential file (exactly 16 bytes) under the saved
// directory, named by a digest of the key so that re-importing is idempotent.
// Returns the saved path.
std::string credential_import_saved(const std::string& state_dir, BytesView bytes);

// Removes every saved credential. Returns how many were removed.
size_t credentials_remove_saved(const std::string& state_dir);

}  // namespace ipa::fairplay
