// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Explicit per-image SINF relationships from SC_Info manifests
// (port of fairplay_licenses.rs and slash_path::clean_slash_path).
#pragma once

#include <map>
#include <string>
#include <string_view>

#include "fairplay/fairplay_key_tables.h"

namespace ipa::fairplay {

std::string clean_slash_path(std::string_view path);
std::string adjacent_sinf(std::string_view image);
// target SINF member -> declared source SINF member.
std::map<std::string, std::string> license_associations(const MemberNames& names, const MemberReader& read);
std::string image_license(const std::string& image, const MemberNames& names,
                          const std::map<std::string, std::string>& mappings);

}  // namespace ipa::fairplay
