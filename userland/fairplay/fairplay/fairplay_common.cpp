// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "fairplay/fairplay_common.h"

#include <unistd.h>

#include <cerrno>
#include "core/fmt.h"
#include <vector>

#include "core/strings.h"

namespace ipa::fairplay::detail {

Error rust_io_error(int err) {
    Error error(ErrorKind::Io, ipa::fmt("{} (os error {})", std::strerror(err), err));
    error.set_os_error(err);
    return error;
}

void throw_rust_io_error(int err) { throw rust_io_error(err); }

std::string lossy(BytesView bytes) {
    return str::utf8_lossy(std::string_view(reinterpret_cast<const char*>(bytes.data()), bytes.size()));
}

std::string debug_string(std::string_view text) {
    std::string out = "\"";
    for (unsigned char c : text) {
        switch (c) {
            case '"': out += "\\\""; break;
            case '\\': out += "\\\\"; break;
            case '\n': out += "\\n"; break;
            case '\r': out += "\\r"; break;
            case '\t': out += "\\t"; break;
            case '\0': out += "\\0"; break;
            default:
                if (c < 0x20 || c == 0x7f) {
                    out += ipa::fmt("\\u{{{:x}}}", c);
                } else {
                    out += char(c);
                }
        }
    }
    out += '"';
    return out;
}

namespace {

struct Components {
    bool absolute = false;
    std::vector<std::string_view> parts;  // Normal / ".." components ("." dropped except leading)
    bool leading_dot = false;
};

Components components(std::string_view path) {
    Components result;
    result.absolute = !path.empty() && path.front() == '/';
    size_t start = 0;
    bool first = true;
    while (start <= path.size()) {
        size_t end = path.find('/', start);
        if (end == std::string_view::npos) end = path.size();
        std::string_view part = path.substr(start, end - start);
        if (part == ".") {
            if (first && !result.absolute) result.leading_dot = true;
        } else if (!part.empty()) {
            result.parts.push_back(part);
        }
        if (!part.empty()) first = false;
        if (end == path.size()) break;
        start = end + 1;
    }
    return result;
}

}  // namespace

std::optional<std::string> path_file_name(std::string_view path) {
    Components parts = components(path);
    if (parts.parts.empty() || parts.parts.back() == "..") return std::nullopt;
    return std::string(parts.parts.back());
}

std::string path_parent_or_dot(std::string_view path) {
    Components parts = components(path);
    if (parts.parts.empty()) return ".";  // "/", "", "." have no (non-empty) parent
    parts.parts.pop_back();
    std::string result = parts.absolute ? "/" : (parts.leading_dot ? "." : "");
    for (size_t i = 0; i < parts.parts.size(); ++i) {
        if (!result.empty() && result.back() != '/') result += '/';
        result += parts.parts[i];
    }
    return result.empty() ? "." : result;
}

std::string path_absolute(std::string_view path) {
    if (!path.empty() && path.front() == '/') return std::string(path);
    std::vector<char> buffer(4096);
    while (::getcwd(buffer.data(), buffer.size()) == nullptr) {
        if (errno != ERANGE) throw_rust_io_error(errno);
        buffer.resize(buffer.size() * 2);
    }
    std::string base(buffer.data());
    Components parts = components(path);
    std::string result = base;
    for (auto part : parts.parts) {
        if (result.empty() || result.back() != '/') result += '/';
        result += part;
    }
    if (path.size() > 0 && path.back() == '/' && result.back() != '/') result += '/';
    return result;
}

}  // namespace ipa::fairplay::detail
