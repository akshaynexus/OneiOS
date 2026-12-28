// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "fairplay/fairplay.h"

#include <dirent.h>
#include <sys/stat.h>

#include <algorithm>
#include <array>
#include <cerrno>
#include "core/fmt.h"

#include "core/error.h"
#include "core/fs.h"
#include "core/strings.h"
#include "fairplay/fairplay_common.h"

namespace ipa::fairplay {

namespace {

constexpr size_t kModelV1Bytes = 8 + 4 + 4 + 32 + 16 + 16 + 16 * 256;
constexpr size_t kModelV2Bytes = 8 + 4 + 4 + 32 + 4 + 4 + 16 + 16 + 16 * 256;
constexpr size_t kModelV3SourceBytes = 27 * 16;
constexpr size_t kModelV3Bytes =
    8 + 4 + 4 + 32 + 4 + 4 + 4 + 4 + 4 + 16 + 16 * 256 + kModelV3SourceBytes + 16 * 256;

struct Atom {
    std::array<uint8_t, 4> type;
    BytesView payload;
};

std::vector<Atom> atoms(BytesView bytes) {
    std::vector<Atom> result;
    while (!bytes.empty()) {
        if (bytes.size() < 8) bail("SINF atom list has a truncated header");
        size_t size = be32(bytes.data());
        if (size < 8 || size > bytes.size()) bail("SINF atom has invalid bounds");
        Atom atom;
        std::memcpy(atom.type.data(), bytes.data() + 4, 4);
        atom.payload = bytes.subspan(8, size - 8);
        result.push_back(atom);
        bytes = bytes.subspan(size);
    }
    return result;
}

std::string type_text(const std::array<uint8_t, 4>& type) { return detail::lossy(BytesView(type)); }

Atom unique_atom(const std::vector<Atom>& list, const char (&type)[5]) {
    const Atom* found = nullptr;
    size_t count = 0;
    for (const auto& atom : list) {
        if (std::memcmp(atom.type.data(), type, 4) == 0) {
            if (!found) found = &atom;
            ++count;
        }
    }
    if (count == 0) bailf("SINF requires one {} atom, found 0", detail::debug_string(std::string_view(type, 4)));
    if (count > 1) bailf("SINF requires one {} atom, found multiple", detail::debug_string(std::string_view(type, 4)));
    return *found;
}

std::vector<Atom> sinf_fields(BytesView bytes) {
    auto roots = atoms(bytes);
    if (roots.size() != 1 || std::memcmp(roots[0].type.data(), "sinf", 4) != 0)
        bail("SINF must contain one complete root atom");
    auto children = atoms(roots[0].payload);
    Atom schi = unique_atom(children, "schi");
    return atoms(schi.payload);
}

SinfSelector selector_from_fields(const std::vector<Atom>& fields) {
    Atom user = unique_atom(fields, "user");
    Atom key = unique_atom(fields, "key ");
    if (user.payload.size() != 4 || key.payload.size() != 4) bail("SINF user/key atom has invalid geometry");
    return SinfSelector{be32(user.payload.data()), be32(key.payload.data())};
}

void validate_permutation_tables(std::string_view kind, BytesView bytes) {
    if (bytes.empty() || bytes.size() % 256 != 0) bailf("current SINF {} tables have invalid size", kind);
    for (size_t index = 0; index < bytes.size() / 256; ++index) {
        std::array<bool, 256> seen{};
        for (size_t i = 0; i < 256; ++i) {
            uint8_t byte = bytes[index * 256 + i];
            if (seen[byte]) bailf("current SINF {} table {} is not a permutation", kind, index);
            seen[byte] = true;
        }
    }
}

struct ModelDetails {
    uint32_t version;
    std::string fairplayd_sha256;
    std::optional<SinfSelector> selector;
};

ModelDetails model_details(BytesView bytes) {
    if (bytes.size() < 16 || le32(bytes.data() + 12) != bytes.size()) bail("invalid current SINF model envelope");
    std::string_view magic(reinterpret_cast<const char*>(bytes.data()), 8);
    uint32_t version = le32(bytes.data() + 8);
    size_t payload_offset = 0;
    std::optional<SinfSelector> selector;
    auto model_selector = [&] { return SinfSelector{le32(bytes.data() + 48), le32(bytes.data() + 52)}; };
    using namespace std::string_view_literals;
    if (bytes.size() == kModelV1Bytes && (magic == "FPS26A4\0"sv || magic == "FPSENR1\0"sv) && version == 1) {
        payload_offset = 48;
    } else if (bytes.size() == kModelV2Bytes && magic == "FPSENR2\0"sv && version == 2) {
        payload_offset = 56;
        selector = model_selector();
    } else if (bytes.size() == kModelV3Bytes && magic == "FPSENR3\0"sv && version == 3) {
        int32_t source_offset = int32_t(le32(bytes.data() + 56));
        size_t source_bytes = le32(bytes.data() + 60);
        if (bytes[65] != 0 || bytes[66] != 0 || bytes[67] != 0 || source_offset < 0 ||
            source_bytes != kModelV3SourceBytes)
            bail("invalid current SINF version 3 geometry");
        payload_offset = 68;
        selector = model_selector();
    } else {
        bail("invalid current SINF model envelope");
    }
    if (version < 3) {
        validate_permutation_tables("input", bytes.subspan(payload_offset + 32));
    } else {
        size_t output_start = payload_offset + 16;
        validate_permutation_tables("output", bytes.subspan(output_start, 4096));
        size_t post_start = output_start + 4096 + kModelV3SourceBytes;
        validate_permutation_tables("post-codec", bytes.subspan(post_start));
    }
    return {version, detail::hex(bytes.subspan(16, 32)), selector};
}

void check_private_permissions(const fs::Metadata& metadata, std::string_view kind) {
    if ((metadata.mode & 0077) != 0)
        bailf("FairPlay enrollment model {} must not be accessible by group or other users", kind);
}

// fs::metadata with Rust semantics: NotFound is an error.
fs::Metadata require_metadata(const std::string& path) {
    struct stat st {};
    if (::stat(path.c_str(), &st) != 0) detail::throw_rust_io_error(errno);
    fs::Metadata meta;
    meta.size = uint64_t(st.st_size);
    meta.mode = uint32_t(st.st_mode);
    meta.uid = uint32_t(st.st_uid);
    meta.nlink = uint64_t(st.st_nlink);
    meta.dev = uint64_t(st.st_dev);
    meta.ino = uint64_t(st.st_ino);
    return meta;
}

}  // namespace

std::string SinfSelector::identifier() const { return ipa::fmt("{:08x}:{:08x}", user, key); }

SinfSelector parse_sinf_selector(BytesView bytes) { return selector_from_fields(sinf_fields(bytes)); }

SinfDiagnostic inspect_sinf(BytesView bytes) {
    auto fields = sinf_fields(bytes);
    SinfSelector selector = selector_from_fields(fields);
    SinfDiagnostic diagnostic;
    size_t private_bytes = 0;
    bool legacy_markers = false;
    for (const auto& atom : fields) {
        if (std::memcmp(atom.type.data(), "priv", 4) == 0) private_bytes = atom.payload.size();
        if (std::memcmp(atom.type.data(), "crdt", 4) == 0 || std::memcmp(atom.type.data(), "asdt", 4) == 0)
            legacy_markers = true;
        diagnostic.atoms.push_back(type_text(atom.type));
    }
    diagnostic.sha256 = detail::sha256_hex(bytes);
    diagnostic.bytes = bytes.size();
    diagnostic.selector = selector;
    diagnostic.selector_id = selector.identifier();
    diagnostic.private_bytes = private_bytes;
    diagnostic.current_layout = private_bytes >= 440 && private_bytes <= 616 && private_bytes % 8 == 0;
    diagnostic.legacy_markers = legacy_markers;
    return diagnostic;
}

bool has_sinf_extension(std::string_view name) {
    // Compare the last five characters (reverse order) after Go's simple
    // lowercase mapping. The only non-ASCII character that lowercases to one
    // of these is U+0130 (UTF-8 C4 B0) -> 'i'.
    static constexpr char kExpected[] = {'f', 'n', 'i', 's', '.'};
    size_t end = name.size();
    for (char expected : kExpected) {
        if (end == 0) return false;
        unsigned char c = static_cast<unsigned char>(name[end - 1]);
        if (c < 0x80) {
            char lower = (c >= 'A' && c <= 'Z') ? char(c - 'A' + 'a') : char(c);
            if (lower != expected) return false;
            --end;
            continue;
        }
        if (expected == 'i' && end >= 2 && c == 0xb0 && static_cast<unsigned char>(name[end - 2]) == 0xc4) {
            end -= 2;
            continue;
        }
        return false;
    }
    return true;
}

EnrollmentModelDiagnostic describe_model_bytes(BytesView bytes) {
    ModelDetails details = model_details(bytes);
    EnrollmentModelDiagnostic diagnostic;
    diagnostic.sha256 = detail::sha256_hex(bytes);
    diagnostic.bytes = bytes.size();
    diagnostic.version = details.version;
    diagnostic.fairplayd_sha256 = details.fairplayd_sha256;
    diagnostic.selector = details.selector;
    if (details.selector) diagnostic.selector_id = details.selector->identifier();
    return diagnostic;
}

EnrollmentModelDiagnostic inspect_enrollment_model(const std::string& path) {
    fs::Metadata metadata =
        with_context("inspect FairPlay enrollment model", [&] { return require_metadata(path); });
    if (!metadata.is_file()) bail("FairPlay enrollment model is not a regular file");
    check_private_permissions(metadata, "file");
    SecretBytes bytes(with_context("read FairPlay enrollment model", [&] { return fs::read_file(path); }));
    EnrollmentModelDiagnostic diagnostic = describe_model_bytes(bytes);
    diagnostic.path = path;
    return diagnostic;
}

std::vector<EnrollmentModelDiagnostic> inspect_model_path(const std::string& path, bool registry_rules) {
    fs::Metadata metadata =
        with_context("inspect FairPlay enrollment model path", [&] { return require_metadata(path); });
    if (!metadata.is_dir()) return {inspect_enrollment_model(path)};
    check_private_permissions(metadata, "directory");
    DIR* directory = ::opendir(path.c_str());
    if (!directory) {
        Error error = detail::rust_io_error(errno);
        error.context("read FairPlay enrollment model directory");
        throw error;
    }
    struct Closer {
        DIR* dir;
        ~Closer() { ::closedir(dir); }
    } closer{directory};
    std::vector<EnrollmentModelDiagnostic> result;
    while (dirent* entry = ::readdir(directory)) {
        std::string name = entry->d_name;
        if (name == "." || name == "..") continue;
        std::string entry_path = fs::join(path, name);
        size_t dot = name.rfind('.');
        if (dot == std::string::npos || dot == 0 || !str::iequals(std::string_view(name).substr(dot + 1), "bin"))
            continue;
        auto link = fs::symlink_metadata(entry_path);
        if (!link) detail::throw_rust_io_error(ENOENT);
        if (registry_rules && link->is_symlink())
            bailf("FairPlay enrollment model registry contains a symlink: {}", detail::lossy(name));
        if (link->is_dir()) continue;
        if (registry_rules && result.size() == 256)
            bail("FairPlay enrollment model registry contains more than 256 models");
        result.push_back(inspect_enrollment_model(entry_path));
    }
    if (result.empty()) bail("model directory contains no .bin models");
    std::sort(result.begin(), result.end(),
              [](const auto& left, const auto& right) { return left.path < right.path; });
    return result;
}

}  // namespace ipa::fairplay
