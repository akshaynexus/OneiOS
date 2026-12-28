// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "core/fs.h"

#include <dirent.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <unistd.h>

#include <cerrno>
#include <climits>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <memory>
#include "core/fmt.h"
#include <random>

#include "core/error.h"
#include "core/operation.h"

#if defined(__APPLE__)
#include <stdio.h>  // renamex_np
#endif

namespace ipa::fs {
namespace {

std::string str(std::string_view text) { return std::string(text); }

Metadata from_stat(const struct stat& st) {
    Metadata m;
    m.size = uint64_t(st.st_size);
    m.mode = uint32_t(st.st_mode);
    m.uid = uint32_t(st.st_uid);
    m.nlink = uint64_t(st.st_nlink);
    m.dev = uint64_t(st.st_dev);
    m.ino = uint64_t(st.st_ino);
#if defined(__APPLE__)
    m.mtime = int64_t(st.st_mtimespec.tv_sec);
#else
    m.mtime = int64_t(st.st_mtim.tv_sec);
#endif
    return m;
}

std::string random_suffix() {
    static thread_local std::random_device device;
    static const char alphabet[] = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    std::string out;
    for (int i = 0; i < 8; ++i) out += alphabet[device() % 62];
    return out;
}

}  // namespace

// --- Paths ------------------------------------------------------------------------

std::string join(std::string_view base, std::string_view name) {
    if (base.empty()) return str(name);
    if (!name.empty() && name.front() == '/') return str(name);
    std::string out(base);
    if (out.back() != '/') out += '/';
    out += name;
    return out;
}

std::string parent(std::string_view path) {
    while (path.size() > 1 && path.back() == '/') path.remove_suffix(1);
    auto slash = path.rfind('/');
    if (slash == std::string_view::npos) return ".";
    if (slash == 0) return "/";
    return str(path.substr(0, slash));
}

std::string file_name(std::string_view path) {
    while (path.size() > 1 && path.back() == '/') path.remove_suffix(1);
    auto slash = path.rfind('/');
    return str(slash == std::string_view::npos ? path : path.substr(slash + 1));
}

std::string extension(std::string_view path) {
    std::string name = file_name(path);
    auto dot = name.rfind('.');
    if (dot == std::string::npos || dot == 0) return "";
    return name.substr(dot + 1);
}

std::string with_extension(std::string_view path, std::string_view ext) {
    std::string name = file_name(path);
    std::string dir = path.size() > name.size() ? str(path.substr(0, path.size() - name.size())) : "";
    auto dot = name.rfind('.');
    if (dot != std::string::npos && dot != 0) name.resize(dot);
    if (!ext.empty()) {
        name += '.';
        name += ext;
    }
    return dir + name;
}

bool is_absolute(std::string_view path) { return !path.empty() && path.front() == '/'; }

std::string absolute(std::string_view path) {
    if (is_absolute(path)) return str(path);
    char buffer[PATH_MAX];
    if (!getcwd(buffer, sizeof buffer)) bail_errno("read current directory");
    return join(buffer, path);
}

std::string canonicalize(std::string_view path) {
    char buffer[PATH_MAX];
    if (!realpath(str(path).c_str(), buffer)) bail_errno(ipa::fmt("resolve {}", path));
    return buffer;
}

bool Metadata::is_file() const { return S_ISREG(mode); }
bool Metadata::is_dir() const { return S_ISDIR(mode); }
bool Metadata::is_symlink() const { return S_ISLNK(mode); }

std::optional<Metadata> metadata(std::string_view path) {
    struct stat st;
    if (::stat(str(path).c_str(), &st) == 0) return from_stat(st);
    if (errno == ENOENT || errno == ENOTDIR) return std::nullopt;
    bail_errno(ipa::fmt("inspect {}", path));
}

std::optional<Metadata> symlink_metadata(std::string_view path) {
    struct stat st;
    if (::lstat(str(path).c_str(), &st) == 0) return from_stat(st);
    if (errno == ENOENT || errno == ENOTDIR) return std::nullopt;
    bail_errno(ipa::fmt("inspect {}", path));
}

bool exists(std::string_view path) {
    struct stat st;
    return ::stat(str(path).c_str(), &st) == 0;
}

Bytes read_file(std::string_view path, size_t limit) {
    File file = File::open_read(path);
    uint64_t size = file.size();
    if (size > limit) bail(ipa::fmt("{} exceeds its {} byte limit", path, limit));
    Bytes out;
    out.resize(size_t(size));
    size_t total = 0;
    while (total < out.size()) {
        size_t count = file.read(out.data() + total, out.size() - total);
        if (count == 0) break;
        total += count;
    }
    out.resize(total);
    // Grew while reading?
    uint8_t extra;
    if (file.read(&extra, 1) != 0) {
        if (out.size() + 1 > limit) bail(ipa::fmt("{} exceeds its {} byte limit", path, limit));
        out.push_back(extra);
        FileReader reader(file);
        Bytes rest = reader.read_to_end(limit - out.size());
        out.insert(out.end(), rest.begin(), rest.end());
    }
    return out;
}

std::string read_text(std::string_view path, size_t limit) {
    Bytes bytes = read_file(path, limit);
    return std::string(bytes.begin(), bytes.end());
}

void write_file(std::string_view path, BytesView data, uint32_t mode) {
    File file = File::create(path, mode);
    file.write_all(data.data(), data.size());
}

void write_atomic(std::string_view path, BytesView data, uint32_t mode) {
    TempFile temp = TempFile::create_in(parent(path));
    temp.file().write_all(data.data(), data.size());
    temp.file().sync();
    temp.file().set_permissions(mode);
    temp.persist(path);
}

bool create_dir(std::string_view path, uint32_t mode) {
    if (::mkdir(str(path).c_str(), mode) == 0) return true;
    if (errno == EEXIST) {
        auto meta = metadata(path);
        if (meta && meta->is_dir()) return false;
    }
    bail_errno(ipa::fmt("create directory {}", path));
}

void create_dir_all(std::string_view path, uint32_t mode) {
    if (path.empty()) return;
    auto meta = metadata(path);
    if (meta) {
        if (meta->is_dir()) return;
        throw Error::io(ipa::fmt("create directory {}", path), EEXIST);
    }
    std::string parent_path = parent(path);
    if (parent_path != path && parent_path != "." && parent_path != "/") create_dir_all(parent_path, mode);
    if (::mkdir(str(path).c_str(), mode) != 0 && errno != EEXIST)
        bail_errno(ipa::fmt("create directory {}", path));
}

void set_permissions(std::string_view path, uint32_t mode) {
    if (::chmod(str(path).c_str(), mode) != 0) bail_errno(ipa::fmt("set permissions of {}", path));
}

bool remove_file(std::string_view path) {
    if (::unlink(str(path).c_str()) == 0) return true;
    if (errno == ENOENT) return false;
    bail_errno(ipa::fmt("remove {}", path));
}

void remove_dir_all(std::string_view path) {
    auto meta = symlink_metadata(path);
    if (!meta) return;
    if (!meta->is_dir()) {
        remove_file(path);
        return;
    }
    for (const auto& name : list_dir(path)) remove_dir_all(join(path, name));
    if (::rmdir(str(path).c_str()) != 0 && errno != ENOENT) bail_errno(ipa::fmt("remove {}", path));
}

void rename(std::string_view from, std::string_view to) {
    if (::rename(str(from).c_str(), str(to).c_str()) != 0)
        bail_errno(ipa::fmt("rename {} to {}", from, to));
}

void rename_noreplace(std::string_view from, std::string_view to) {
    std::string a = str(from), b = str(to);
#if defined(__APPLE__)
    if (renamex_np(a.c_str(), b.c_str(), RENAME_EXCL) == 0) return;
    bail_errno(ipa::fmt("publish {}", to));
#else
    // Android SELinux denies link(2) for apps; renameat2(RENAME_NOREPLACE) is atomic.
    constexpr unsigned kRenameNoReplace = 1;
    long result = syscall(SYS_renameat2, AT_FDCWD, a.c_str(), AT_FDCWD, b.c_str(), kRenameNoReplace);
    if (result == 0) return;
    int err = errno;
    if (err == ENOSYS || err == EINVAL) {
        // Kernel without renameat2: best effort check-then-rename.
        if (symlink_metadata(b)) throw Error::io(ipa::fmt("publish {}", to), EEXIST);
        rename(a, b);
        return;
    }
    throw Error::io(ipa::fmt("publish {}", to), err);
#endif
}

std::vector<std::string> list_dir(std::string_view path) {
    std::unique_ptr<DIR, decltype(&::closedir)> dir(::opendir(str(path).c_str()), &::closedir);
    if (!dir) bail_errno(ipa::fmt("read directory {}", path));
    std::vector<std::string> names;
    while (dirent* entry = ::readdir(dir.get())) {
        std::string name = entry->d_name;
        if (name == "." || name == "..") continue;
        names.push_back(std::move(name));
    }
    return names;
}

// --- File -------------------------------------------------------------------------

File& File::operator=(File&& other) noexcept {
    if (this != &other) {
        close();
        fd_ = other.release();
    }
    return *this;
}

File::~File() { close(); }

void File::close() {
    if (fd_ >= 0) {
        ::close(fd_);
        fd_ = -1;
    }
}

File File::open(std::string_view path, int flags, uint32_t mode) {
    int fd = ::open(str(path).c_str(), flags | O_CLOEXEC, mode);
    if (fd < 0) bail_errno(ipa::fmt("open {}", path));
    return File(fd);
}

File File::open_read(std::string_view path) { return open(path, O_RDONLY); }

File File::create(std::string_view path, uint32_t mode) {
    return open(path, O_WRONLY | O_CREAT | O_TRUNC, mode);
}

size_t File::read(uint8_t* buffer, size_t size) {
    for (;;) {
        ssize_t count = ::read(fd_, buffer, size);
        if (count >= 0) return size_t(count);
        if (errno == EINTR) continue;
        bail_errno("read file");
    }
}

size_t File::pread(uint8_t* buffer, size_t size, uint64_t offset) {
    for (;;) {
        ssize_t count = ::pread(fd_, buffer, size, off_t(offset));
        if (count >= 0) return size_t(count);
        if (errno == EINTR) continue;
        bail_errno("read file");
    }
}

void File::write_all(const uint8_t* data, size_t size) {
    while (size) {
        ssize_t count = ::write(fd_, data, size);
        if (count < 0) {
            if (errno == EINTR) continue;
            bail_errno("write file");
        }
        if (count == 0) throw Error::io("short write", EIO);
        data += count;
        size -= size_t(count);
    }
}

void File::pwrite_all(const uint8_t* data, size_t size, uint64_t offset) {
    while (size) {
        ssize_t count = ::pwrite(fd_, data, size, off_t(offset));
        if (count < 0) {
            if (errno == EINTR) continue;
            bail_errno("write file");
        }
        if (count == 0) throw Error::io("short write", EIO);
        data += count;
        size -= size_t(count);
        offset += uint64_t(count);
    }
}

uint64_t File::seek(int64_t offset, int whence) {
    off_t result = ::lseek(fd_, off_t(offset), whence);
    if (result < 0) bail_errno("seek file");
    return uint64_t(result);
}

uint64_t File::size() const { return stat().size; }

Metadata File::stat() const {
    struct stat st;
    if (::fstat(fd_, &st) != 0) bail_errno("inspect file");
    return from_stat(st);
}

void File::sync() {
#if defined(__APPLE__)
    if (::fsync(fd_) != 0) bail_errno("sync file");
#else
    if (::fdatasync(fd_) != 0 && errno != EINVAL) bail_errno("sync file");
#endif
}

void File::truncate(uint64_t size) {
    if (::ftruncate(fd_, off_t(size)) != 0) bail_errno("truncate file");
}

void File::set_permissions(uint32_t mode) {
    if (::fchmod(fd_, mode) != 0) bail_errno("set file permissions");
}

FileRandomAccess::FileRandomAccess(std::string_view path) : file_(File::open_read(path)) {
    size_ = file_.size();
}

size_t FileRandomAccess::read_at(uint64_t offset, uint8_t* buffer, size_t size) {
    if (offset >= size_) return 0;
    return file_.pread(buffer, size_t(std::min<uint64_t>(size, size_ - offset)), offset);
}

// --- TempFile / TempDir --------------------------------------------------------------

TempFile TempFile::create_in(std::string_view directory, std::string_view prefix) {
    for (int attempt = 0; attempt < 64; ++attempt) {
        std::string path = join(directory, std::string(prefix) + random_suffix());
        int fd = ::open(path.c_str(), O_RDWR | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
        if (fd >= 0) return TempFile(std::move(path), File(fd));
        if (errno != EEXIST) bail_errno(ipa::fmt("create temporary file in {}", directory));
    }
    throw Error::io(ipa::fmt("create temporary file in {}", directory), EEXIST);
}

TempFile::TempFile(TempFile&& other) noexcept
    : path_(std::move(other.path_)), file_(std::move(other.file_)), active_(other.active_) {
    other.active_ = false;
}

TempFile::~TempFile() {
    file_.close();
    if (active_ && !path_.empty()) ::unlink(path_.c_str());
}

void TempFile::persist(std::string_view destination) {
    file_.close();
    rename(path_, destination);
    active_ = false;
}

void TempFile::persist_noclobber(std::string_view destination) {
    file_.close();
    rename_noreplace(path_, destination);
    active_ = false;
}

std::string TempFile::keep() {
    active_ = false;
    return path_;
}

TempDir TempDir::create_in(std::string_view directory, std::string_view prefix) {
    for (int attempt = 0; attempt < 64; ++attempt) {
        std::string path = join(directory, std::string(prefix) + random_suffix());
        if (::mkdir(path.c_str(), 0700) == 0) return TempDir(std::move(path));
        if (errno != EEXIST) bail_errno(ipa::fmt("create temporary directory in {}", directory));
    }
    throw Error::io(ipa::fmt("create temporary directory in {}", directory), EEXIST);
}

TempDir::TempDir(TempDir&& other) noexcept : path_(std::move(other.path_)), active_(other.active_) {
    other.active_ = false;
}

TempDir::~TempDir() {
    if (active_ && !path_.empty()) {
        try {
            remove_dir_all(path_);
        } catch (...) {
        }
    }
}

File open_private_file(std::string_view path, uint64_t max_size) {
    int fd = ::open(str(path).c_str(), O_RDONLY | O_CLOEXEC | O_NOFOLLOW);
    if (fd < 0) bail_errno(ipa::fmt("open {}", path));
    File file(fd);
    Metadata meta = file.stat();
    if (!meta.is_file()) bail("private file is not a regular file");
    if ((meta.mode & 0077) != 0) bail("private file must not be accessible by group or others");
    if (meta.uid != uint32_t(geteuid())) bail("private file must be owned by the current user");
    if (meta.size > max_size) bail("private file exceeds its size limit");
    return file;
}

}  // namespace ipa::fs
