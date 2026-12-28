// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// POSIX file-system helpers (std::fs + tempfile equivalents).
//
// Android SELinux denies link(2) to apps: never publish with hard links; use
// rename_noreplace() (renameat2 RENAME_NOREPLACE) or rename().
#pragma once

#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

#include "core/bytes.h"
#include "core/io.h"

namespace ipa::fs {

// Path helpers (POSIX '/' paths).
std::string join(std::string_view base, std::string_view name);
std::string parent(std::string_view path);      // "." when there is no parent
std::string file_name(std::string_view path);   // last component
std::string extension(std::string_view path);   // without dot, "" if none
// Replace the extension ("a/b.ipa" + "decrypted.ipa" -> "a/b.decrypted.ipa").
std::string with_extension(std::string_view path, std::string_view extension);
bool is_absolute(std::string_view path);
// Absolute path without resolving symlinks (std::path::absolute).
std::string absolute(std::string_view path);
// realpath(); throws Io on failure.
std::string canonicalize(std::string_view path);

struct Metadata {
    uint64_t size = 0;
    uint32_t mode = 0;  // st_mode
    uint32_t uid = 0;
    uint64_t nlink = 0;
    uint64_t dev = 0;
    uint64_t ino = 0;
    int64_t mtime = 0;  // seconds
    bool is_file() const;
    bool is_dir() const;
    bool is_symlink() const;
};

// stat()/lstat(); nullopt when the path does not exist (ENOENT/ENOTDIR); throws otherwise.
std::optional<Metadata> metadata(std::string_view path);
std::optional<Metadata> symlink_metadata(std::string_view path);
bool exists(std::string_view path);

Bytes read_file(std::string_view path, size_t limit = SIZE_MAX);
std::string read_text(std::string_view path, size_t limit = SIZE_MAX);
// Non-atomic write (truncate/create) with `mode` for new files.
void write_file(std::string_view path, BytesView data, uint32_t mode = 0600);
// Atomic replace: temp file in the same directory, fsync, rename over `path`.
void write_atomic(std::string_view path, BytesView data, uint32_t mode = 0600);

// mkdir -p; new directories get `mode`.
void create_dir_all(std::string_view path, uint32_t mode = 0700);
// mkdir (single level); returns false if it already existed.
bool create_dir(std::string_view path, uint32_t mode = 0700);
void set_permissions(std::string_view path, uint32_t mode);
// Returns false when the file did not exist.
bool remove_file(std::string_view path);
void remove_dir_all(std::string_view path);
void rename(std::string_view from, std::string_view to);
// Atomic rename that fails with EEXIST (ErrorKind::Io, os_error()==EEXIST) if `to` exists.
void rename_noreplace(std::string_view from, std::string_view to);
std::vector<std::string> list_dir(std::string_view path);  // names, without . and ..

// RAII file descriptor.
class File {
public:
    File() = default;
    explicit File(int fd) : fd_(fd) {}
    File(File&& other) noexcept : fd_(other.release()) {}
    File& operator=(File&& other) noexcept;
    File(const File&) = delete;
    File& operator=(const File&) = delete;
    ~File();

    // flags as open(2); throws Io on failure.
    static File open(std::string_view path, int flags, uint32_t mode = 0600);
    static File open_read(std::string_view path);
    static File create(std::string_view path, uint32_t mode = 0600);  // O_CREAT|O_TRUNC|O_WRONLY

    int fd() const { return fd_; }
    bool valid() const { return fd_ >= 0; }
    int release() { int fd = fd_; fd_ = -1; return fd; }
    void close();

    size_t read(uint8_t* buffer, size_t size);
    size_t pread(uint8_t* buffer, size_t size, uint64_t offset);
    void write_all(const uint8_t* data, size_t size);
    void pwrite_all(const uint8_t* data, size_t size, uint64_t offset);
    uint64_t seek(int64_t offset, int whence);
    uint64_t size() const;
    Metadata stat() const;
    void sync();
    void truncate(uint64_t size);
    void set_permissions(uint32_t mode);

private:
    int fd_ = -1;
};

// Reader/Writer/RandomAccess adapters over File.
class FileReader final : public Reader {
public:
    explicit FileReader(File& file) : file_(file) {}
    size_t read(uint8_t* buffer, size_t size) override { return file_.read(buffer, size); }

private:
    File& file_;
};

class FileWriter final : public Writer {
public:
    explicit FileWriter(File& file) : file_(file) {}
    void write(const uint8_t* data, size_t size) override { file_.write_all(data, size); }
    using Writer::write;

private:
    File& file_;
};

class FileRandomAccess final : public RandomAccess {
public:
    explicit FileRandomAccess(std::string_view path);
    uint64_t size() const override { return size_; }
    size_t read_at(uint64_t offset, uint8_t* buffer, size_t size) override;

private:
    File file_;
    uint64_t size_ = 0;
};

// tempfile::NamedTempFile: created in `directory` with mode 0600, deleted on
// destruction unless persisted.
class TempFile {
public:
    static TempFile create_in(std::string_view directory, std::string_view prefix = ".tmp");
    TempFile(TempFile&& other) noexcept;
    TempFile& operator=(TempFile&&) = delete;
    TempFile(const TempFile&) = delete;
    ~TempFile();

    const std::string& path() const { return path_; }
    File& file() { return file_; }
    // Replaces `destination` atomically (rename). Consumes the temp file.
    void persist(std::string_view destination);
    // Publishes without replacing: fails with EEXIST if `destination` exists.
    void persist_noclobber(std::string_view destination);
    // Keep the file on disk (no deletion on destruction).
    std::string keep();

private:
    TempFile(std::string path, File file) : path_(std::move(path)), file_(std::move(file)) {}
    std::string path_;
    File file_;
    bool active_ = true;
};

// tempfile::TempDir: created in `directory` (mode 0700), removed recursively on destruction.
class TempDir {
public:
    static TempDir create_in(std::string_view directory, std::string_view prefix = ".tmpdir");
    TempDir(TempDir&& other) noexcept;
    TempDir(const TempDir&) = delete;
    ~TempDir();
    const std::string& path() const { return path_; }

private:
    explicit TempDir(std::string path) : path_(std::move(path)) {}
    std::string path_;
    bool active_ = true;
};

// Opens a regular private file (no symlinks, owner-only permissions, size <= limit).
// Mirrors fairplay_recovery_output::open_private_file used by authorization reads.
File open_private_file(std::string_view path, uint64_t max_size);

}  // namespace ipa::fs
