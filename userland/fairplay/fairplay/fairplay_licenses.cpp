// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "fairplay/fairplay_licenses.h"

#include <algorithm>
#include <vector>

#include "core/error.h"
#include "core/operation.h"
#include "core/plist.h"
#include "fairplay/fairplay.h"
#include "fairplay/fairplay_common.h"

namespace ipa::fairplay {

namespace {

constexpr std::string_view kManifestSuffix = "/SC_Info/Manifest.plist";

bool canonical(std::string_view path) {
    return !path.empty() && path.front() != '/' && path.find('\\') == std::string_view::npos &&
           path.find('\0') == std::string_view::npos && path != "." && path != ".." && !path.starts_with("../") &&
           clean_slash_path(path) == path;
}

std::string manifest_member(std::string_view root, std::string_view relative) {
    if (!canonical(relative) || !has_sinf_extension(relative) ||
        ("/" + std::string(relative)).find("/SC_Info/") == std::string::npos)
        bail("unsafe SINF manifest path");
    return std::string(root) + "/" + std::string(relative);
}

struct Manifest {
    std::vector<std::string> sources;
    std::vector<std::string> replicas;
};

// serde: #[derive(Deserialize)] struct { SinfPaths: Vec<String> = [], SinfReplicationPaths: Vec<String> = [] }
Manifest parse_manifest(BytesView data) {
    Plist root = Plist::parse(data);
    if (!root.as_dictionary()) bail("invalid type: expected struct Manifest");
    auto strings = [&](std::string_view key) {
        std::vector<std::string> result;
        const Plist* value = root.get(key);
        if (!value) return result;
        const Plist::Array* array = value->as_array();
        if (!array) bail("invalid type: expected a sequence");
        for (const auto& item : *array) {
            const std::string* text = item.as_string();
            if (!text) bail("invalid type: expected a string");
            result.push_back(*text);
        }
        return result;
    };
    Manifest manifest;
    manifest.sources = strings("SinfPaths");
    manifest.replicas = strings("SinfReplicationPaths");
    return manifest;
}

}  // namespace

std::string clean_slash_path(std::string_view path) {
    bool absolute = path.starts_with('/');
    std::vector<std::string_view> parts;
    size_t start = 0;
    while (true) {
        size_t end = path.find('/', start);
        std::string_view part = path.substr(start, end == std::string_view::npos ? std::string_view::npos : end - start);
        if (part.empty() || part == ".") {
        } else if (part == "..") {
            if (!parts.empty() && parts.back() != "..") {
                parts.pop_back();
            } else if (!absolute) {
                parts.push_back(part);
            }
        } else {
            parts.push_back(part);
        }
        if (end == std::string_view::npos) break;
        start = end + 1;
    }
    std::string cleaned;
    for (size_t i = 0; i < parts.size(); ++i) {
        if (i) cleaned += '/';
        cleaned += parts[i];
    }
    if (absolute) return "/" + cleaned;
    if (cleaned.empty()) return ".";
    return cleaned;
}

std::string adjacent_sinf(std::string_view image) {
    if (!canonical(image)) bail("encrypted image has a noncanonical member path");
    size_t slash = image.rfind('/');
    if (slash != std::string_view::npos)
        return std::string(image.substr(0, slash)) + "/SC_Info/" + std::string(image.substr(slash + 1)) + ".sinf";
    return "SC_Info/" + std::string(image) + ".sinf";
}

std::map<std::string, std::string> license_associations(const MemberNames& names, const MemberReader& read) {
    std::vector<std::string> manifests;
    for (const auto& name : names) {
        if (name.ends_with(kManifestSuffix)) manifests.push_back(name);
    }
    std::sort(manifests.begin(), manifests.end());
    if (manifests.size() > 256) bail("IPA has too many SINF manifests");
    std::map<std::string, std::string> result;
    for (const auto& name : manifests) {
        op::check();
        std::string root = name.substr(0, name.size() - kManifestSuffix.size());
        if (!canonical(root)) bail("invalid SINF manifest root");
        SecretBytes data = read(name);
        if (data.size() > 4 * 1024 * 1024) bail("SINF manifest exceeds its size limit");
        Manifest manifest = with_context("parse SINF manifest", [&] { return parse_manifest(data); });
        if (manifest.sources.empty() || manifest.sources.size() > 4096 || manifest.replicas.size() > 4096)
            bail("SINF manifest has an invalid source or replica count");
        std::map<std::string, SecretBytes> sources;
        size_t source_bytes = 0;
        for (const auto& relative : manifest.sources) {
            op::check();
            std::string member = manifest_member(root, relative);
            if (!names.contains(member)) bail("SINF manifest source is missing");
            if (sources.contains(member)) bail("SINF manifest contains a duplicate source");
            SecretBytes source = read(member);
            if (source.size() > 1024 * 1024) bail("SINF exceeds its size limit");
            source_bytes = detail::require(detail::checked_add(source_bytes, source.size()), "SINF source size overflow");
            if (source_bytes > 64 * 1024 * 1024) bail("manifest SINF sources exceed their total size limit");
            sources.emplace(member, std::move(source));
        }
        for (const auto& relative : manifest.replicas) {
            op::check();
            std::string target = manifest_member(root, relative);
            if (result.contains(target)) bail("multiple manifest mappings for one SINF");
            std::string source;
            if (sources.contains(target)) {
                source = target;
            } else if (names.contains(target)) {
                SecretBytes data = read(target);
                if (data.size() > 1024 * 1024) bail("SINF exceeds its size limit");
                auto match = std::find_if(sources.begin(), sources.end(),
                                          [&](const auto& entry) { return equal(entry.second, data); });
                if (match == sources.end()) bail("target SINF differs from every declared source");
                source = match->first;
            } else {
                const auto& first = *sources.begin();
                for (const auto& [_, bytes] : sources) {
                    if (!equal(bytes, first.second)) bail("missing target SINF has multiple distinct declared sources");
                }
                source = first.first;
            }
            result.emplace(target, source);
        }
    }
    return result;
}

std::string image_license(const std::string& image, const MemberNames& names,
                          const std::map<std::string, std::string>& mappings) {
    std::string target = adjacent_sinf(image);
    if (auto found = mappings.find(target); found != mappings.end()) return found->second;
    if (names.contains(target)) return target;
    bail("encrypted Mach-O has no declared or adjacent SINF");
}

}  // namespace ipa::fairplay
