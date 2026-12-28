// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "fairplay/fairplay_recovery_output.h"

#include <fcntl.h>
#include <sys/stat.h>

#include <cerrno>
#include "core/fmt.h"

#include "core/error.h"
#include "core/operation.h"
#include "fairplay/fairplay_common.h"

namespace ipa::fairplay {

fs::File open_private_file(const std::string& path, std::optional<uint64_t> size, uint64_t limit) {
    int fd = ::open(path.c_str(), O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK);
    if (fd < 0) {
        Error error = detail::rust_io_error(errno);
        error.context(ipa::fmt("open private recovery input {}", path));
        throw error;
    }
    fs::File file(fd);
    struct stat st {};
    if (::fstat(file.fd(), &st) != 0) {
        Error error = detail::rust_io_error(errno);
        error.context("inspect private recovery input");
        throw error;
    }
    uint64_t length = uint64_t(st.st_size);
    if (!S_ISREG(st.st_mode) || length > limit || (size && length != *size))
        bail("private recovery input has an invalid file type or size");
    if ((st.st_mode & 0077) != 0) bail("private recovery input must be mode 0600 or stricter");
    return file;
}

SecretBytes read_private_bytes(const std::string& path, size_t max_size) {
    fs::File file = open_private_file(path, std::nullopt, max_size);
    SecretBytes bytes;
    with_context("read private recovery input", [&] {
        uint8_t buffer[64 * 1024];
        uint64_t remaining = uint64_t(max_size) + 1;
        while (remaining > 0) {
            op::check();
            size_t count = file.read(buffer, size_t(std::min<uint64_t>(sizeof buffer, remaining)));
            if (count == 0) break;
            op::check();
            bytes.get().insert(bytes.get().end(), buffer, buffer + count);
            remaining -= count;
        }
        secure_zero(buffer, sizeof buffer);
    });
    if (bytes.size() > max_size) bail("private recovery input grew beyond its size limit");
    return bytes;
}

}  // namespace ipa::fairplay
