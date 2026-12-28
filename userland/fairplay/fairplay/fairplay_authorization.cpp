// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "fairplay/fairplay_authorization.h"

#include <sys/stat.h>
#include <unistd.h>

#include <algorithm>
#include <cerrno>
#include <cstring>
#include "core/fmt.h"

#include "core/fs.h"
#include "core/operation.h"
#include "fairplay/fairplay_api.h"
#include "fairplay/fairplay_common.h"
#include "fairplay/fairplay_recovery_output.h"

namespace ipa::fairplay {

namespace {

constexpr std::string_view kMagic = "IPATFPA1";
constexpr std::string_view kFileName = "authorization.fpauth";
constexpr size_t kMaxExportBytes = 15 + 2 * (4 + kMaxStateBytes);

std::string join_path(std::string_view base, std::string_view name) {
    if (base.empty()) return std::string(name);
    if (base.back() == '/') return std::string(base) + std::string(name);
    return std::string(base) + "/" + std::string(name);
}

// fn parent(path) -> Result<&Path>
std::string parent_of(const std::string& path) {
    if (!detail::path_file_name(path)) bail("Authorization path needs a filename.");
    return detail::path_parent_or_dot(path);
}

void check_owner(uint32_t uid) {
    if (uid != uint32_t(::geteuid())) bail("Authorization storage must be owned by the current user.");
}

void check_directory(const std::string& path) {
    struct stat st {};
    if (::lstat(path.c_str(), &st) != 0) detail::throw_rust_io_error(errno);
    check_owner(uint32_t(st.st_uid));
    if (!S_ISDIR(st.st_mode)) bail("Authorization directory must be a real directory.");
    if ((st.st_mode & 0077) != 0) bail("Authorization directory must be mode 0700 or stricter.");
}

void create_directory(const std::string& path) {
    if (::mkdir(path.c_str(), 0700) == 0) return;
    if (errno == EEXIST) return;
    detail::throw_rust_io_error(errno);
}

void write_export(const std::string& input_path, BytesView bytes, bool replace = false) {
    std::string path = detail::path_absolute(input_path);
    std::string directory = parent_of(path);
    check_directory(directory);
    fs::TempFile temporary = [&] {
        try {
            return fs::TempFile::create_in(directory);
        } catch (const Error& error) {
            throw detail::rust_io_error(error.os_error() ? error.os_error() : EIO);
        }
    }();
    try {
        temporary.file().set_permissions(0600);
        temporary.file().write_all(bytes.data(), bytes.size());
        temporary.file().sync();
    } catch (const Error& error) {
        if (error.is(ErrorKind::Io) && error.os_error()) throw detail::rust_io_error(error.os_error());
        throw;
    }
    with_context("Publish a new private FairPlay authorization file", [&] {
        op::publish([&] {
            try {
                if (replace)
                    temporary.persist(path);
                else
                    temporary.persist_noclobber(path);
            } catch (const Error& error) {
                if (!replace && error.os_error() == EEXIST) throw authorization_error(AuthorizationProblem::Exists);
                throw detail::rust_io_error(error.os_error() ? error.os_error() : EIO);
            }
        });
    });
}

}  // namespace

const char* authorization_problem_text(AuthorizationProblem problem) {
    switch (problem) {
        case AuthorizationProblem::Missing:
            return "No saved FairPlay authorization. Export it on the Mac signed in to the App Store.";
        case AuthorizationProblem::Invalid: return "FairPlay authorization could not be read or authenticated.";
        case AuthorizationProblem::NoMatch: return "No saved FairPlay authorization matches an IPA license.";
        case AuthorizationProblem::Ambiguous:
            return "Multiple authorization records authenticate the same IPA license with different keys.";
        case AuthorizationProblem::Exists:
            return "FairPlay authorization already exists. Move the existing file before exporting or importing again.";
        case AuthorizationProblem::Unsupported:
            return "FairPlay authorization files require Unix private-file permissions.";
    }
    return "";
}

ErrorKind authorization_problem_kind(AuthorizationProblem problem) {
    switch (problem) {
        case AuthorizationProblem::Missing: return ErrorKind::AuthorizationMissing;
        case AuthorizationProblem::Invalid: return ErrorKind::AuthorizationInvalid;
        case AuthorizationProblem::NoMatch: return ErrorKind::AuthorizationNoMatch;
        case AuthorizationProblem::Ambiguous: return ErrorKind::AuthorizationAmbiguous;
        case AuthorizationProblem::Exists: return ErrorKind::AuthorizationExists;
        case AuthorizationProblem::Unsupported: return ErrorKind::AuthorizationUnsupported;
    }
    return ErrorKind::AuthorizationInvalid;
}

Error authorization_error(AuthorizationProblem problem) {
    return Error(authorization_problem_kind(problem), authorization_problem_text(problem));
}

Error& add_authorization_context(Error& error, AuthorizationProblem problem) {
    error.context(authorization_problem_text(problem));
    error.with(authorization_problem_kind(problem));
    return error;
}

std::string authorization_saved_path_for(const std::string& state_dir) {
    return join_path(join_path(state_dir, "fairplay"), kFileName);
}

namespace detail {

SecretBytes read_authorization_file(const std::string& input_path) {
    std::string path = path_absolute(input_path);
    struct stat link {};
    if (::lstat(path.c_str(), &link) != 0 && errno == ENOENT) throw authorization_error(AuthorizationProblem::Missing);
    try {
        check_directory(parent_of(path));
        fs::File file = open_private_file(path, std::nullopt, kMaxExportBytes);
        struct stat st {};
        if (::fstat(file.fd(), &st) != 0) throw_rust_io_error(errno);
        check_owner(uint32_t(st.st_uid));
        if (st.st_nlink != 1) bail("Authorization file must have exactly one hard link.");
        SecretBytes bytes(size_t(st.st_size));
        size_t filled = 0;
        while (filled < bytes.size()) {
            op::check();
            size_t count = file.read(bytes.data() + filled, bytes.size() - filled);
            if (count == 0) bail("failed to fill whole buffer");
            filled += count;
        }
        uint8_t extra = 0;
        op::check();
        if (file.read(&extra, 1) != 0) bail("Authorization file length changed while reading.");
        return bytes;
    } catch (...) {
        Error error = current_error();
        add_authorization_context(error, AuthorizationProblem::Invalid);
        throw error;
    }
}

void export_containers(const std::string& path, const std::array<uint8_t, 6>& hardware,
                       const std::vector<Bytes>& containers) {
    std::vector<const Bytes*> unique;
    for (const auto& container : containers) {
        if (std::none_of(unique.begin(), unique.end(), [&](const Bytes* seen) { return *seen == container; }))
            unique.push_back(&container);
    }
    if (unique.empty() || unique.size() > 2) bail("Invalid authorization database count.");
    SecretBytes bytes;
    append(bytes.get(), kMagic);
    bytes.get().insert(bytes.get().end(), hardware.begin(), hardware.end());
    bytes.get().push_back(uint8_t(unique.size()));
    for (const Bytes* container : unique) {
        if (container->size() > kMaxStateBytes) bail("Authorization database exceeds its size limit.");
        put_le32(bytes.get(), uint32_t(container->size()));
        append(bytes.get(), *container);
    }
    try {
        Authorization::parse(bytes);
    } catch (...) {
        Error error = current_error();
        add_authorization_context(error, AuthorizationProblem::Invalid);
        throw error;
    }
    write_export(path, bytes);
}

}  // namespace detail

Authorization Authorization::load(const std::string& path) {
    SecretBytes bytes = detail::read_authorization_file(path);
    try {
        return parse(bytes);
    } catch (...) {
        Error error = current_error();
        add_authorization_context(error, AuthorizationProblem::Invalid);
        throw error;
    }
}

Authorization Authorization::parse(BytesView bytes) {
    if (bytes.size() < kMagic.size() || std::memcmp(bytes.data(), kMagic.data(), kMagic.size()) != 0)
        bail("Unknown authorization format.");
    bytes = bytes.subspan(kMagic.size());
    if (bytes.size() < 6) bail("Missing hardware binding.");
    Authorization result;
    std::memcpy(result.hardware_.data(), bytes.data(), 6);
    bytes = bytes.subspan(6);
    if (bytes.empty()) bail("Missing database count.");
    uint8_t count = bytes[0];
    BytesView remainder = bytes.subspan(1);
    if (count < 1 || count > 2) bail("Invalid authorization database count.");
    result.databases_.reserve(count);
    for (uint8_t index = 0; index < count; ++index) {
        if (remainder.size() < 4) bail("Missing database length.");
        size_t size = le32(remainder.data());
        BytesView rest = remainder.subspan(4);
        if (size > kMaxStateBytes) bail("Authorization database exceeds its size limit.");
        if (rest.size() < size) bail("Truncated authorization database.");
        result.databases_.push_back(current::decode(rest.subspan(0, size), result.hardware_));
        remainder = rest.subspan(size);
    }
    if (!remainder.empty()) bail("Unexpected data after the authorization databases.");
    return result;
}

current::RecoveredLicense Authorization::license(BytesView sinf) const {
    std::optional<current::RecoveredLicense> matched;
    for (const auto& database : databases_) {
        op::check();
        current::RecoveredLicense candidate;
        try {
            candidate = current::recover_license(database, hardware_, sinf);
        } catch (...) {
            Error error = current_error();
            if (op::is_cancellation(error)) throw error;
            continue;
        }
        if (matched) {
            if (!equal(matched->logical_key, candidate.logical_key))
                throw authorization_error(AuthorizationProblem::Ambiguous);
        } else {
            matched = std::move(candidate);
        }
    }
    if (!matched) throw authorization_error(AuthorizationProblem::NoMatch);
    return std::move(*matched);
}

// --- fairplay_api.h -----------------------------------------------------------

std::string authorization_saved_path(const std::string& state_dir) { return authorization_saved_path_for(state_dir); }

bool authorization_saved_available(const std::string& state_dir) {
    try {
        Authorization::load(authorization_saved_path_for(state_dir));
        return true;
    } catch (const Error& error) {
        if (error.is(ErrorKind::AuthorizationMissing)) return false;
        throw;
    }
}

std::string authorization_import_saved(const std::string& state_dir, const std::string& input, bool replace) {
    SecretBytes bytes = detail::read_authorization_file(input);
    try {
        Authorization::parse(bytes);
    } catch (...) {
        Error error = current_error();
        add_authorization_context(error, AuthorizationProblem::Invalid);
        throw error;
    }
    std::string path = authorization_saved_path_for(state_dir);
    std::string directory = parent_of(path);
    create_directory(directory);
    write_export(path, bytes, replace);
    return path;
}

}  // namespace ipa::fairplay
