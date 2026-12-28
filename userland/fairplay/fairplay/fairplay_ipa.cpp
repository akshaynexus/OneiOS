// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "fairplay/fairplay_ipa.h"
#include "fairplay/fairplay_credential.h"

#include <fcntl.h>
#include <limits.h>
#include <sys/stat.h>
#include <unistd.h>

#include <algorithm>
#include <thread>
#include <cerrno>
#include <cstdlib>
#include <cstring>
#include "core/fmt.h"
#include <map>
#include <memory>
#include <set>
#include <unordered_map>
#include <vector>

#include "core/crypto.h"
#include "core/error.h"
#include "core/fs.h"
#include "core/io.h"
#include "core/json.h"
#include "core/operation.h"
#include "core/zip.h"
#include "fairplay/fairplay.h"
#include "fairplay/fairplay_authorization.h"
#include "fairplay/fairplay_common.h"
#include "fairplay/fairplay_decrypt.h"
#include "fairplay/fairplay_key.h"
#include "fairplay/fairplay_key_tables.h"
#include "fairplay/fairplay_licenses.h"
#include "fairplay/fairplay_macho.h"
#include "fairplay/fairplay_page.h"
#include "fairplay/fairplay_recovery_output.h"
#include "fairplay/fairplay_supf.h"

namespace ipa::fairplay {

namespace detail {

namespace {

// --- std::io equivalents with Rust's error texts ---------------------------------

[[noreturn]] void unexpected_eof() { throw Error(ErrorKind::Io, "failed to fill whole buffer"); }

void read_exact(Reader& reader, uint8_t* buffer, size_t size) {
    size_t filled = 0;
    while (filled < size) {
        size_t count = reader.read(buffer + filled, size - filled);
        if (count == 0) unexpected_eof();
        filled += count;
    }
}

// File-backed RandomAccess (pread) over an already opened descriptor.
class FdRandomAccess final : public RandomAccess {
public:
    explicit FdRandomAccess(fs::File file) : file_(std::move(file)) {
        struct stat st {};
        if (::fstat(file_.fd(), &st) != 0) throw_rust_io_error(errno);
        size_ = uint64_t(st.st_size);
    }
    uint64_t size() const override { return size_; }
    size_t read_at(uint64_t offset, uint8_t* buffer, size_t size) override {
        if (offset >= size_ || size == 0) return 0;
        for (;;) {
            ssize_t count = ::pread(file_.fd(), buffer, size, off_t(offset));
            if (count >= 0) return size_t(count);
            if (errno != EINTR) throw_rust_io_error(errno);
        }
    }

private:
    fs::File file_;
    uint64_t size_ = 0;
};

std::shared_ptr<RandomAccess> open_input(const std::string& path, const std::string& context) {
    int fd = ::open(path.c_str(), O_RDONLY | O_CLOEXEC);
    if (fd < 0) {
        Error error = rust_io_error(errno);
        error.context(context);
        throw error;
    }
    try {
        return std::make_shared<FdRandomAccess>(fs::File(fd));
    } catch (...) {
        Error error = current_error();
        error.context(context);
        throw error;
    }
}

std::string rust_canonicalize(const std::string& path) {
    char buffer[PATH_MAX];
    if (!::realpath(path.c_str(), buffer)) throw_rust_io_error(errno);
    return buffer;
}

bool is_directory(const std::string& path) {
    struct stat st {};
    return ::stat(path.c_str(), &st) == 0 && S_ISDIR(st.st_mode);
}

// std::fs::create_dir_all (DirBuilder default mode 0o777, umask applies).
void rust_create_dir_all(const std::string& path) {
    if (path.empty()) return;
    if (::mkdir(path.c_str(), 0777) == 0) return;
    int error = errno;
    if (error == ENOENT) {
        auto name = path_file_name(path);
        std::string parent = path_parent_or_dot(path);
        if (!name || parent == path) throw Error(ErrorKind::Io, "failed to create whole tree");
        rust_create_dir_all(parent);
        if (::mkdir(path.c_str(), 0777) == 0) return;
        error = errno;
    }
    if (is_directory(path)) return;
    throw_rust_io_error(error);
}

std::string join_path(const std::string& base, const std::string& name) {
    if (base.empty()) return name;
    if (base.back() == '/') return base + name;
    return base + "/" + name;
}

// --- ZIP helpers -----------------------------------------------------------------

struct Zip {
    std::shared_ptr<RandomAccess> raw;  // "directory handle"
    std::unique_ptr<zip::Archive> archive;
    // zip crate's IndexMap view: first position of each raw name, last record.
    std::vector<size_t> members;
    std::vector<std::string> names;  // lossy names, parallel to members
    std::unordered_map<std::string, size_t> by_name;  // first member with a lossy name
};

void index_members(Zip& zip) {
    const auto& entries = zip.archive->entries();
    std::unordered_map<std::string, size_t> position;
    for (size_t index = 0; index < entries.size(); ++index) {
        auto [it, inserted] = position.emplace(entries[index].name, zip.members.size());
        if (inserted) {
            zip.members.push_back(index);
        } else {
            zip.members[it->second] = index;
        }
    }
    zip.names.reserve(zip.members.size());
    for (size_t position_index = 0; position_index < zip.members.size(); ++position_index) {
        zip.names.push_back(lossy(entries[zip.members[position_index]].name));
        zip.by_name.emplace(zip.names.back(), position_index);
    }
}

// zip's public file list is keyed by name and silently replaces duplicate
// central-directory entries. Only repeated empty directory markers are harmless.
void validate_unique_zip_members(Zip& zip) {
    RandomAccess& source = *zip.raw;
    uint64_t cursor = zip.archive->central_directory_start();
    auto read = [&](uint8_t* buffer, size_t size) {
        size_t filled = 0;
        while (filled < size) {
            size_t count = source.read_at(cursor + filled, buffer + filled, size - filled);
            if (count == 0) unexpected_eof();
            filled += count;
        }
        cursor += size;
    };
    std::map<Bytes, bool> names;
    size_t count = 0;
    for (;;) {
        uint8_t signature[4];
        read(signature, 4);
        if (std::memcmp(signature, "PK\x01\x02", 4) != 0) break;
        std::array<uint8_t, 42> header;
        read(header.data(), header.size());
        size_t name_len = le16(header.data() + 24);
        size_t extra_len = le16(header.data() + 26);
        size_t comment_len = le16(header.data() + 28);
        Bytes name(name_len);
        read(name.data(), name_len);
        Bytes extra(extra_len);
        read(extra.data(), extra_len);
        bool empty = empty_directory_marker(name, header, extra);
        auto [it, inserted] = names.emplace(name, empty);
        if (!inserted) {
            bool previous_empty = it->second;
            it->second = empty;
            if (!(empty && previous_empty)) bail(ipa::fmt("duplicate IPA member {}", debug_string(lossy(name))));
        }
        cursor += comment_len;
        count += 1;
        if (count > 250'000) bail("IPA ZIP central directory exceeds its member limit");
    }
    if (names.size() != zip.members.size()) bail("IPA ZIP central directory member count is inconsistent");
}

// archive.by_index(): a decompressing reader (validates method, encryption and local header).
std::unique_ptr<Reader> open_member(Zip& zip, size_t position) { return zip.archive->open(zip.members[position]); }

SecretBytes read_entry(Zip& zip, const std::string& name) {
    auto found = zip.by_name.find(name);
    if (found == zip.by_name.end()) bail(ipa::fmt("open IPA member {}", name));
    size_t position = found->second;
    auto reader = open_member(zip, position);
    uint64_t limit = has_sinf_extension(name)   ? 1024 * 1024
                     : name.ends_with(".plist") ? 4 * 1024 * 1024
                                                : 128 * 1024 * 1024;
    if (zip.archive->entry(zip.members[position]).size > limit) bail("IPA license member exceeds its size limit");
    SecretBytes bytes;
    with_context_lazy([&] { return ipa::fmt("read IPA member {}", name); },
                      [&] {
                          Bytes& out = bytes.get();
                          uint8_t buffer[64 * 1024];
                          uint64_t remaining = limit + 1;
                          while (remaining > 0) {
                              op::check();
                              size_t count = reader->read(buffer, size_t(std::min<uint64_t>(sizeof buffer, remaining)));
                              if (count == 0) break;
                              op::check();
                              out.insert(out.end(), buffer, buffer + count);
                              remaining -= count;
                          }
                          secure_zero(buffer, sizeof buffer);
                      });
    if (bytes.size() > limit) bail("IPA license member grew beyond its size limit");
    return bytes;
}

Bytes read_macho_probe(Reader& member, uint64_t declared_size) {
    if (declared_size > SIZE_MAX) bail("Mach-O member exceeds platform");
    size_t total_size = size_t(declared_size);
    Bytes header(std::min<size_t>(total_size, 32));
    read_exact(member, header.data(), header.size());
    if (header.size() < 4 || !is_macho(header)) return header;
    uint32_t magic = le32(header.data());
    if (magic == 0xfeedface || magic == 0xfeedfacf) {
        size_t header_size = magic == 0xfeedfacf ? 32 : 28;
        if (header.size() < header_size) return header;
        size_t command_bytes = le32(header.data() + 20);
        size_t required = require(checked_add(header_size, command_bytes), "Mach-O load-command extent overflow");
        if (required > 1024 * 1024 || required > total_size) bail("Mach-O load-command extent is invalid");
        if (required > header.size()) {
            size_t previous = header.size();
            header.resize(required);
            read_exact(member, header.data() + previous, required - previous);
        }
    } else {
        uint32_t big = be32(header.data());
        if (big == 0xcafebabe || big == 0xcafebabf || big == 0xbebafeca || big == 0xbfbafeca) {
            uint8_t buffer[64 * 1024];
            for (;;) {
                size_t count = member.read(buffer, sizeof buffer);
                if (count == 0) break;
                header.insert(header.end(), buffer, buffer + count);
            }
        }
    }
    return header;
}

struct ImageBinding {
    std::string sinf_member;
    std::string supf_member;
    Supf table;
    size_t encrypted_slices = 0;
};

struct Inventory {
    std::map<std::string, ImageBinding> images;
    std::set<std::string> sinfs;
};

Inventory preflight_encrypted_images(Zip& zip, const Trust& trust) {
    size_t count = zip.members.size();
    if (count > 250'000) bail("IPA exceeds the supported member count");
    MemberNames names;
    names.reserve(count);
    for (size_t position = 0; position < count; ++position) {
        const std::string& name = zip.names[position];
        if (!names.insert(name).second) bail(ipa::fmt("duplicate IPA member {}", debug_string(name)));
    }
    MemberReader read = [&](const std::string& name) { return read_entry(zip, name); };
    auto mappings = license_associations(names, read);
    Inventory inventory;
    size_t table_bytes = 0;
    for (size_t position = 0; position < count; ++position) {
        auto member = with_context("inspect IPA ZIP member", [&] { return open_member(zip, position); });
        const std::string& name = zip.names[position];
        if (name.ends_with('/')) continue;
        uint64_t declared = zip.archive->entry(zip.members[position]).size;
        if (declared > SIZE_MAX) bail("Mach-O member exceeds platform");
        size_t total_size = size_t(declared);
        Bytes probe = with_context_lazy([&] { return ipa::fmt("inspect {}", name); },
                                        [&] { return read_macho_probe(*member, declared); });
        member.reset();
        if (!is_macho(probe)) continue;
        std::vector<MachOSlice> slices = with_context_lazy(
            [&] { return ipa::fmt("inspect {}", name); }, [&] { return parse_macho_slices_probe(probe, total_size); });
        std::vector<const MachOSlice*> encrypted;
        for (const auto& slice : slices) {
            if (slice.layout.crypt_id != 0) encrypted.push_back(&slice);
        }
        if (encrypted.empty()) continue;
        auto [supf_name, supf] = with_context_lazy([&] { return ipa::fmt("key table for {}", name); },
                                                   [&] { return select_key_table(name, names, slices, read, trust); });
        if (supf.universal_signature_sha1) {
            // Universal probes retain every slice. Check the whole-file SUPP
            // binding before resolving models or creating output staging.
            supf.validate_signature_bindings(probe, slices);
        }
        for (const auto& architecture : supf.architectures) {
            table_bytes = require(checked_add(table_bytes, architecture.records.size() * 32), "IPA key-table size overflow");
        }
        if (table_bytes > 256 * 1024 * 1024) bail("IPA key tables exceed their total size limit");
        std::string sinf_member = with_context_lazy([&] { return ipa::fmt("license for {}", name); },
                                                    [&] { return image_license(name, names, mappings); });
        size_t encrypted_slices = encrypted.size();
        for (const MachOSlice* slice : encrypted) {
            auto records = supf.records_for(slice->layout.cpu_type, slice->layout.cpu_subtype);
            if (records.size() != slice->layout.crypt_size / kPageBytes) {
                bail(ipa::fmt("{}: SUPF page count mismatch for architecture {:#x}/{:#x}", name,
                                 slice->layout.cpu_type, slice->layout.cpu_subtype));
            }
        }
        inventory.sinfs.insert(sinf_member);
        inventory.images.insert_or_assign(name, ImageBinding{sinf_member, supf_name, std::move(supf), encrypted_slices});
    }
    if (inventory.images.empty()) bail("IPA contains no supported encrypted Mach-O images");
    return inventory;
}

Bytes local_extra(Zip& zip, size_t position) {
    const zip::Entry& entry = zip.archive->entry(zip.members[position]);
    uint8_t header[30];
    zip.raw->read_exact_at(entry.header_start, header, sizeof header);
    if (std::memcmp(header, "PK\x03\x04", 4) != 0) bail("IPA member has an invalid local ZIP header");
    uint64_t name_len = le16(header + 26);
    size_t extra_len = le16(header + 28);
    return zip.raw->read_bytes_at(entry.header_start + 30 + name_len, extra_len);
}

// ExtendedFileOptions::add_extra_field (validate_extra_fields is off).
void add_extra_fields(zip::FileOptions& options, BytesView extra, bool central) {
    size_t cursor = 0;
    while (cursor < extra.size()) {
        if (extra.size() - cursor < 4) bail("IPA ZIP extra field is truncated");
        size_t length = le16(extra.data() + cursor + 2);
        size_t start = cursor;
        cursor += 4;
        if (length > extra.size() - cursor) bail("IPA ZIP extra field has invalid length");
        if (options.local_extra.size() + options.central_extra.size() + length + 4 > 0xffff)
            bail("invalid Zip archive: Extra data field would be longer than allowed");
        Bytes& target = central ? options.central_extra : options.local_extra;
        target.insert(target.end(), extra.begin() + start, extra.begin() + cursor + length);
        cursor += length;
    }
}

// DateTime::try_from_msdos(..).ok() validity.
bool valid_dos_time(const zip::DosDateTime& time) {
    unsigned seconds = (time.time & 0x1f) << 1, minutes = (time.time >> 5) & 0x3f, hours = time.time >> 11;
    unsigned day = time.date & 0x1f, month = (time.date >> 5) & 0x0f, year = 1980 + (time.date >> 9);
    if (month < 1 || month > 12 || day < 1 || day > 31 || hours > 23 || minutes > 59 || seconds > 60) return false;
    static constexpr unsigned kDays[12] = {31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31};
    bool leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    return day <= kDays[month - 1] + (month == 2 && leap ? 1 : 0);
}

zip::FileOptions base_options(const zip::Entry& entry) {
    zip::FileOptions options;
    options.method = entry.method;
    options.level = 6;
    options.large_file = std::max(entry.size, entry.compressed_size) >= 0xffffffffull;
    if (valid_dos_time(entry.modified)) options.modified = entry.modified;
    return options;
}

zip::FileOptions full_options(const zip::Entry& entry, BytesView local, BytesView central) {
    zip::FileOptions options = base_options(entry);
    options.unix_mode = entry.unix_mode().value_or(0644);
    Bytes local_fields = without_zip64(local);
    Bytes central_fields = without_zip64(central);
    if (central_fields.size() >= local_fields.size() &&
        std::equal(local_fields.begin(), local_fields.end(), central_fields.begin())) {
        add_extra_fields(options, local_fields, false);
        add_extra_fields(options, BytesView(central_fields).subspan(local_fields.size()), true);
    } else {
        // ZIP local and central metadata are independent. Info-ZIP Unix
        // fields commonly omit UID/GID in the central directory. The writer
        // cannot express arbitrary independent extras; use the central
        // FileHeader metadata for both, matching Go's archive/zip writer.
        add_extra_fields(options, central_fields, false);
    }
    return options;
}

// ZipFile::options(): method, size class and time. The zip crate also keeps
// the source's `system` byte and external attributes; core's FileOptions only
// carries permission bits, which is equivalent for Unix-made regular files.
zip::FileOptions member_options(const zip::Entry& entry) {
    zip::FileOptions options = base_options(entry);
    options.unix_mode = entry.unix_mode().value_or(0644);
    return options;
}

// Reads the remaining member bytes after `prefix` into one buffer sized from
// the declared member size (plus one byte for the end-of-stream probe), so a
// correctly declared member is read without reallocation or extra copies.
Bytes read_rest(Reader& member, BytesView prefix, uint64_t declared_size) {
    constexpr uint64_t kInitialLimit = uint64_t(1) << 30;
    size_t initial = size_t(std::min(declared_size, kInitialLimit)) + 1;
    Bytes blob(std::max(initial, prefix.size() + 1));
    std::memcpy(blob.data(), prefix.data(), prefix.size());
    size_t filled = prefix.size();
    for (;;) {
        op::check();
        if (filled == blob.size()) blob.resize(blob.size() + std::max<size_t>(blob.size() / 2, 64 * 1024));
        size_t count = member.read(blob.data() + filled, std::min<size_t>(blob.size() - filled, 8 * 1024 * 1024));
        if (count == 0) break;
        filled += count;
    }
    blob.resize(filled);
    return blob;
}

struct License {
    SecretKey16 key;
    std::unique_ptr<PageKeyDeriver> deriver;
    std::string logical_key_sha256;
    std::string app_mask_sha256;
};

struct OracleEvidence {
    bool device_state_imported = false;
    std::string fairplayd_sha256;
    std::string logical_key_sha256;
    std::string model_name;
    std::string model_sha256;
    uint32_t model_version = 0;
    std::string provider_kind;
    std::string request_ipa_sha256;
    std::string request_selector;
    std::string request_sinf_sha256;
    std::string state_origin;

    Json to_json() const {
        Json::Object object;
        object.emplace_back("device_state_imported", Json(device_state_imported));
        object.emplace_back("fairplayd_sha256", Json(fairplayd_sha256));
        object.emplace_back("hardware_backend", Json("none"));
        object.emplace_back("logical_key_sha256", Json(logical_key_sha256));
        object.emplace_back("model_name", Json(model_name));
        object.emplace_back("model_sha256", Json(model_sha256));
        object.emplace_back("model_version", Json(unsigned(model_version)));
        object.emplace_back("provider_kind", Json(provider_kind));
        object.emplace_back("provider_status", Json(0u));
        object.emplace_back("request_ipa_sha256", Json(request_ipa_sha256));
        object.emplace_back("request_selector", Json(request_selector));
        object.emplace_back("request_sinf_sha256", Json(request_sinf_sha256));
        object.emplace_back("runtime_hardware_calls", Json(0u));
        object.emplace_back("selector_status", Json(0u));
        object.emplace_back("state_origin", Json(state_origin));
        object.emplace_back("status_patched", Json(false));
        return Json(std::move(object));
    }
};

struct LicenseReport {
    std::string member;
    std::string provider;
    std::string model_build;
    std::string logical_key_sha256;
    OracleEvidence oracle;

    Json to_json() const {
        Json::Object object;
        object.emplace_back("member", Json(member));
        object.emplace_back("provider", Json(provider));
        object.emplace_back("model_build", Json(model_build));
        object.emplace_back("logical_key_sha256", Json(logical_key_sha256));
        object.emplace_back("oracle", oracle.to_json());
        return Json(std::move(object));
    }
};

struct LoadedModel {
    EnrollmentModelDiagnostic diagnostic;
    SecretBytes bytes;
};

class LicenseKeys {
public:
    static LicenseKeys load(const LicenseSource& source) {
        LicenseKeys keys;
        if (source.kind == LicenseSourceKind::Authorization) {
            keys.authorization_ = std::make_unique<Authorization>(Authorization::load(source.path));
            return keys;
        }
        if (source.kind == LicenseSourceKind::Credential) {
            keys.credentials_ = credentials_load_dir(source.path);
            if (keys.credentials_.empty())
                bail(ErrorKind::AuthorizationMissing, "no saved iPhone key; import ipadecrypt's credential first");
            keys.from_credential_ = true;
            return keys;
        }
        // ModelRegistry::load
        auto meta = [&] {
            struct stat st {};
            if (::stat(source.path.c_str(), &st) != 0) {
                Error error = rust_io_error(errno);
                error.context("inspect FairPlay enrollment model path");
                throw error;
            }
            return st;
        }();
        bool directory = S_ISDIR(meta.st_mode);
        auto diagnostics = inspect_model_path(source.path, directory);
        if (directory && std::any_of(diagnostics.begin(), diagnostics.end(),
                                     [](const auto& model) { return !model.selector.has_value(); }))
            bail("FairPlay version 1 model cannot be used in a registry");
        for (auto& diagnostic : diagnostics) {
            op::check();
            SecretBytes bytes = read_private_bytes(diagnostic.path, 16 * 1024);
            if (sha256_hex(bytes) != diagnostic.sha256) bail("selected FairPlay model changed during resolution");
            keys.models_.push_back(LoadedModel{std::move(diagnostic), std::move(bytes)});
        }
        return keys;
    }

    bool from_authorization() const { return authorization_ != nullptr; }
    bool from_credential() const { return from_credential_; }

    // The app's work key from the first saved credential that unwraps `sinf`.
    SecretKey16 work_key(BytesView sinf) const {
        for (const auto& credential : credentials_) {
            if (auto work = credential_work_key(credential.bytes, sinf)) {
                SecretKey16 out(*work);
                secure_zero(work->data(), work->size());
                return out;
            }
        }
        bail(ErrorKind::AuthorizationNoMatch,
             "no saved iPhone key unwraps this license: was the IPA downloaded with the same Apple ID?");
    }

    std::pair<SecretKey16, EnrollmentModelDiagnostic> logical_key(BytesView sinf) const {
        if (authorization_) {
            current::RecoveredLicense license = authorization_->license(sinf);
            return {license.logical_key, describe_model_bytes(license.model)};
        }
        SinfSelector selector = parse_sinf_selector(sinf);
        std::vector<const LoadedModel*> compatible;
        for (const auto& model : models_) {
            if (!model.diagnostic.selector || *model.diagnostic.selector == selector) compatible.push_back(&model);
        }
        if (compatible.size() != 1)
            bail(ipa::fmt("FairPlay model path has {} models compatible with selector {}; expected one",
                             compatible.size(), selector.identifier()));
        CurrentSinfModel model = CurrentSinfModel::parse(compatible[0]->bytes);
        return {SecretKey16(model.logical_key(sinf)), compatible[0]->diagnostic};
    }

private:
    std::unique_ptr<Authorization> authorization_;
    std::vector<LoadedModel> models_;
    std::vector<SecretKey16> credentials_;
    bool from_credential_ = false;
};

std::pair<std::map<std::string, License>, std::vector<LicenseReport>> resolve_licenses(
    const Inventory& inventory, Zip& zip, const LicenseKeys& keys, const std::string& input_sha256) {
    if (inventory.sinfs.size() > 4096) bail("IPA requires too many independent licenses");
    bool from_authorization = keys.from_authorization();
    std::map<std::string, License> licenses;
    std::vector<LicenseReport> reports;
    for (const auto& name : inventory.sinfs) {
        op::check();
        SecretBytes sinf = read_entry(zip, name);
        if (keys.from_credential()) {
            SecretKey16 work = with_context_lazy([&] { return ipa::fmt("resolve license {}", name); },
                                                 [&] { return keys.work_key(sinf); });
            std::string work_sha256 = sha256_hex(work);
            LicenseReport report;
            report.member = name;
            report.provider = "iphone-credential";
            report.model_build = "iphone-credential";
            report.logical_key_sha256 = work_sha256;
            report.oracle.device_state_imported = true;
            report.oracle.logical_key_sha256 = work_sha256;
            report.oracle.model_name = "iphone-credential";
            report.oracle.provider_kind = "iphone-credential";
            report.oracle.request_ipa_sha256 = input_sha256;
            report.oracle.request_selector = parse_sinf_selector(sinf).identifier();
            report.oracle.request_sinf_sha256 = sha256_hex(sinf);
            report.oracle.state_origin = "iphone-credential";
            reports.push_back(std::move(report));
            License license;
            license.key = work;
            license.deriver = std::make_unique<PageKeyDeriver>(PageKeyDeriver::from_work_key(work.bytes));
            license.logical_key_sha256 = work_sha256;
            license.app_mask_sha256 = work_sha256;
            licenses.emplace(name, std::move(license));
            continue;
        }
        auto [key, model] = with_context_lazy([&] { return ipa::fmt("resolve license {}", name); },
                                              [&] { return keys.logical_key(sinf); });
        std::string logical_key_sha256 = sha256_hex(key);
        SecretKey16 mask(app_mask_from_logical_key(key.bytes));
        std::string app_mask_sha256 = sha256_hex(mask);
        std::string model_name = ipa::fmt("external-current-sinf-{}", model.sha256.substr(0, 16));
        std::string provider =
            model.version == 3 ? "current-sinf-whitebox-direct-v3" : "current-sinf-whitebox-direct-v1";
        LicenseReport report;
        report.member = name;
        report.provider = provider;
        report.model_build = model_name;
        report.logical_key_sha256 = logical_key_sha256;
        report.oracle.device_state_imported = from_authorization;
        report.oracle.fairplayd_sha256 = model.fairplayd_sha256;
        report.oracle.logical_key_sha256 = logical_key_sha256;
        report.oracle.model_name = model_name;
        report.oracle.model_sha256 = model.sha256;
        report.oracle.model_version = model.version;
        report.oracle.provider_kind = provider;
        report.oracle.request_ipa_sha256 = input_sha256;
        report.oracle.request_selector = parse_sinf_selector(sinf).identifier();
        report.oracle.request_sinf_sha256 = sha256_hex(sinf);
        report.oracle.state_origin = from_authorization ? "offline-authorization" : "external-enrollment-model";
        reports.push_back(std::move(report));
        License license;
        license.key = key;
        license.deriver = std::make_unique<PageKeyDeriver>(PageKeyDeriver::from_logical_key(key.bytes));
        license.logical_key_sha256 = std::move(logical_key_sha256);
        license.app_mask_sha256 = std::move(app_mask_sha256);
        licenses.emplace(name, std::move(license));
    }
    return {std::move(licenses), std::move(reports)};
}

// The bytes outside one slice's FairPlay mutation range ([0, id), [id+4, start),
// [end, size)), hashed before and after in-place decryption. This replaces the
// Rust before/after buffer comparison without keeping a second copy of the image.
struct ScopeDigest {
    bool valid_geometry = false;
    std::array<uint8_t, 32> digest{};
};

ScopeDigest scope_digest(BytesView slice, const MachOLayout& layout) {
    ScopeDigest result;
    size_t id = layout.crypt_id_offset;
    size_t start = layout.crypt_offset;
    auto end = checked_add(start, layout.crypt_size);
    if (!end || *end > slice.size() || id > SIZE_MAX - 4 || id + 4 > start) return result;
    result.valid_geometry = true;
    crypto::Sha256 hash;
    hash.update(slice.subspan(0, id));
    hash.update(slice.subspan(id + 4, start - id - 4));
    hash.update(slice.subspan(*end));
    result.digest = hash.finish();
    return result;
}

Json audits_json(const std::vector<CodeDirectoryAudit>& audits) {
    Json::Array array;
    for (const auto& audit : audits) array.push_back(audit.to_json());
    return Json(std::move(array));
}

struct ImageReportContext {
    const std::string& member;
    const std::string& supf_member;
    const std::string& sinf_member;
    const std::string& logical_key_sha256;
    const Supf& supf;
    const PageKeyDeriver& deriver;
    const std::string& app_mask_sha256;
};

void verify_mutation_scope(const std::string& member, const MachOLayout& layout, BytesView after,
                           const ScopeDigest& before) {
    ScopeDigest now = scope_digest(after, layout);
    if (!before.valid_geometry || !now.valid_geometry || before.digest != now.digest)
        bail(ipa::fmt("{}: decryption escaped the FairPlay mutation range", member));
    uint32_t cryptid_after = le32(after.data() + layout.crypt_id_offset);
    if (cryptid_after != 0) bail(ipa::fmt("{}: decrypted Mach-O still has a nonzero cryptid", member));
}

Json image_report(const ImageReportContext& context, const MachOSlice& slice, BytesView after,
                  const ScopeDigest& before, DecryptedSlice decrypted) {
    const MachOLayout& layout = slice.layout;
    verify_mutation_scope(context.member, layout, after, before);
    uint32_t cryptid_after = le32(after.data() + layout.crypt_id_offset);
    std::array<uint8_t, 32> ordered_keys_digest{};
    if (decrypted.ordered_page_keys_sha256) {
        ordered_keys_digest = *decrypted.ordered_page_keys_sha256;
    } else {
        auto records = context.supf.records_for(layout.cpu_type, layout.cpu_subtype);
        uint64_t offset = uint64_t(slice.offset + layout.crypt_offset);
        crypto::Sha256 keys_hash;
        for (size_t index = 0; index < records.size(); ++index) {
            op::check();
            SecretKey16 key(context.deriver.page_key(records[index].data(), offset + uint64_t(index * kPageBytes)));
            keys_hash.update(key);
        }
        ordered_keys_digest = keys_hash.finish();
    }
    const char* binding = "not-present";
    if (context.supf.universal_signature_sha1) {
        binding = "universal-code-signatures-sha1";
    } else if (std::any_of(context.supf.architectures.begin(), context.supf.architectures.end(), [&](const auto& arch) {
                   return arch.cpu_type == layout.cpu_type && arch.cpu_subtype == layout.cpu_subtype &&
                          arch.signature_sha1.has_value();
               })) {
        binding = "slice-code-signature-sha1";
    }
    Json::Object object;
    object.emplace_back("member", Json(context.member));
    object.emplace_back("supf_member", Json(context.supf_member));
    object.emplace_back("key_table_variant", Json(unsigned(context.supf.variant)));
    object.emplace_back("key_table_envelope_verified", Json(context.supf.variant == 1 || context.supf.variant == 4));
    object.emplace_back("key_table_signature_binding", Json(binding));
    object.emplace_back("sinf_member", Json(context.sinf_member));
    object.emplace_back("logical_key_sha256", Json(context.logical_key_sha256));
    object.emplace_back("architecture", Json(macho_architecture(layout.cpu_type, layout.cpu_subtype)));
    object.emplace_back("cpu_type", Json(unsigned(layout.cpu_type)));
    object.emplace_back("cpu_subtype", Json(unsigned(layout.cpu_subtype)));
    object.emplace_back("slice_offset", Json(uint64_t(slice.offset)));
    object.emplace_back("slice_size", Json(uint64_t(slice.size)));
    object.emplace_back("encrypted_sha256", Json(decrypted.encrypted_sha256));
    object.emplace_back("decrypted_sha256", Json(decrypted.decrypted_sha256));
    object.emplace_back("cryptoff", Json(uint64_t(layout.crypt_offset)));
    object.emplace_back("cryptsize", Json(uint64_t(layout.crypt_size)));
    object.emplace_back("pages", Json(uint64_t(decrypted.pages)));
    object.emplace_back("first_plaintext_page_sha256", Json(decrypted.first_plaintext_page_sha256));
    object.emplace_back("plaintext_validation", Json(decrypted.plaintext_verified
                                                         ? "code-directory-pre-encryption-hashes"
                                                         : "unavailable-no-pre-encryption-hashes"));
    object.emplace_back("pre_encryption_code_directories", audits_json(decrypted.pre_encryption_code_directories));
    object.emplace_back("ordered_page_keys_sha256", Json(hex(ordered_keys_digest)));
    object.emplace_back("app_mask_sha256", Json(context.app_mask_sha256));
    object.emplace_back("code_directories", audits_json(decrypted.code_directories));
    object.emplace_back("cryptid_before", Json(unsigned(layout.crypt_id)));
    object.emplace_back("cryptid_after", Json(unsigned(cryptid_after)));
    object.emplace_back("exact_mutation_scope", Json(true));
    return Json(std::move(object));
}

std::string sha256_file(const std::string& path) {
    int fd = ::open(path.c_str(), O_RDONLY | O_CLOEXEC);
    if (fd < 0) throw_rust_io_error(errno);
    fs::File file(fd);
    crypto::Sha256 digest;
    std::vector<uint8_t> buffer(1024 * 1024);
    for (;;) {
        op::check();
        ssize_t count = ::read(file.fd(), buffer.data(), buffer.size());
        if (count < 0) {
            if (errno == EINTR) continue;
            throw_rust_io_error(errno);
        }
        if (count == 0) break;
        digest.update(buffer.data(), size_t(count));
    }
    return hex(digest.finish());
}

std::string canonical_target(const std::string& path) {
    auto name = path_file_name(path);
    if (!name) bail("FairPlay destination has no filename");
    std::string parent = path_parent_or_dot(path);
    rust_create_dir_all(parent);
    return join_path(rust_canonicalize(parent), *name);
}

void validate_destinations(const std::string& input_path, const std::string& output, const LicenseSource& source,
                           const std::optional<std::string>& report, bool force) {
    std::string input = with_context("resolve FairPlay input IPA", [&] { return rust_canonicalize(input_path); });
    std::string license;
    {
        char buffer[PATH_MAX];
        if (::realpath(source.path.c_str(), buffer)) {
            license = buffer;
        } else {
            int error = errno;
            if ((source.kind == LicenseSourceKind::Authorization || source.kind == LicenseSourceKind::Credential) &&
                error == ENOENT)
                throw authorization_error(AuthorizationProblem::Missing);
            Error failure = rust_io_error(error);
            failure.context("resolve FairPlay authorization or model path");
            throw failure;
        }
    }
    std::vector<std::string> destinations;
    std::vector<const std::string*> paths = {&output};
    if (report) paths.push_back(&*report);
    for (const std::string* path : paths) {
        std::string resolved = canonical_target(*path);
        if (resolved == input || resolved == license)
            bail("refusing to overwrite FairPlay input or private authorization or model");
        if (std::find(destinations.begin(), destinations.end(), resolved) != destinations.end())
            bail("FairPlay output and report paths must be distinct");
        destinations.push_back(resolved);
        struct stat st {};
        if (::lstat(path->c_str(), &st) == 0) {
            if (!S_ISREG(st.st_mode)) bail(ipa::fmt("FairPlay destination is not a regular file: {}", *path));
            if (!force) bail(ipa::fmt("refusing to replace {}", *path));
        } else if (errno != ENOENT) {
            throw_rust_io_error(errno);
        }
    }
}

std::pair<uint64_t, uint64_t> file_identity(const std::string& path) {
    struct stat st {};
    if (::stat(path.c_str(), &st) != 0) throw_rust_io_error(errno);
    return {uint64_t(st.st_dev), uint64_t(st.st_ino)};
}

bool path_exists(const std::string& path) {
    struct stat st {};
    return ::stat(path.c_str(), &st) == 0;
}

int rename_errno(const std::string& from, const std::string& to) {
    return ::rename(from.c_str(), to.c_str()) == 0 ? 0 : errno;
}

// Publish without replacing: Android SELinux denies link(2) to apps, so this
// uses the atomic rename-without-replace (renameat2 RENAME_NOREPLACE /
// renamex_np RENAME_EXCL) on every platform.
int publish_noclobber_errno(const std::string& from, const std::string& to) {
    try {
        fs::rename_noreplace(from, to);
        return 0;
    } catch (const Error& error) {
        return error.os_error() ? error.os_error() : EIO;
    }
}

constexpr const char* kWarnings[4] = {
    "Complete means every inventoried encrypted image was processed; plaintext_verified requires pre-encryption "
    "hash coverage for every image.",
    "Missing pre-encryption hash tables leave plaintext validation unavailable; present malformed or mismatching "
    "tables reject publication.",
    "Embedded page hash consistency does not establish Apple CMS signature trust; unencrypted pages are outside "
    "the plaintext audit.",
    "Analysis IPA requires recursive re-signing before installation.",
};

}  // namespace

void publish_staged(const std::vector<Staged>& files, bool force) {
    std::vector<std::pair<uint64_t, uint64_t>> staged_identities;
    for (const auto& file : files) staged_identities.push_back(file_identity(*file.staged));
    struct Backup {
        fs::TempDir directory;
        std::string path;
    };
    std::vector<std::optional<Backup>> backups;
    for (const auto& file : files) {
        const std::string& destination = *file.destination;
        if (force && path_exists(destination)) {
            std::string parent = path_parent_or_dot(destination);
            fs::TempDir directory = [&] {
                try {
                    return fs::TempDir::create_in(parent, ".fairplay-backup-");
                } catch (const Error& error) {
                    throw rust_io_error(error.os_error() ? error.os_error() : EIO);
                }
            }();
            std::string backup = join_path(directory.path(), "previous");
            // Keep the previous output aside (rename-based: no hard links on Android).
            if (int error = rename_errno(destination, backup)) {
                // A rename-based backup moved earlier outputs aside; restore them.
                for (size_t index = 0; index < backups.size(); ++index) {
                    if (backups[index] && !path_exists(*files[index].destination))
                        (void)rename_errno(backups[index]->path, *files[index].destination);
                }
                throw_rust_io_error(error);
            }
            backups.push_back(Backup{std::move(directory), std::move(backup)});
        } else {
            backups.push_back(std::nullopt);
        }
    }
    std::vector<std::pair<std::string, std::pair<uint64_t, uint64_t>>> published;
    for (size_t index = 0; index < files.size(); ++index) {
        const std::string& staged = *files[index].staged;
        const std::string& destination = *files[index].destination;
        int outcome = force ? rename_errno(staged, destination) : publish_noclobber_errno(staged, destination);
        if (outcome != 0) {
            // With rename-based backups the failing destination has also been
            // moved aside; put it back before unwinding earlier publications.
            if (backups[index] && !path_exists(destination)) (void)rename_errno(backups[index]->path, destination);
            for (size_t pending = index + 1; pending < files.size(); ++pending) {
                if (backups[pending] && !path_exists(*files[pending].destination))
                    (void)rename_errno(backups[pending]->path, *files[pending].destination);
            }
            for (size_t back = published.size(); back-- > 0;) {
                const auto& [previous, identity] = published[back];
                struct stat st {};
                if (::stat(previous.c_str(), &st) == 0 && uint64_t(st.st_dev) == identity.first &&
                    uint64_t(st.st_ino) == identity.second) {
                    if (backups[back]) {
                        (void)rename_errno(backups[back]->path, previous);
                    } else {
                        (void)::unlink(previous.c_str());
                    }
                }
            }
            Error error = rust_io_error(outcome);
            error.context(ipa::fmt("publish {}", destination));
            throw error;
        }
        published.emplace_back(destination, staged_identities[index]);
    }
}

std::string macho_architecture(uint32_t cpu_type, uint32_t cpu_subtype) {
    switch (cpu_type) {
        case 0x0c:
            switch (cpu_subtype & 0xff) {
                case 6: return "armv6";
                case 9: return "armv7";
                case 10: return "armv7f";
                case 11: return "armv7s";
                case 12: return "armv7k";
                case 13: return "armv8";
                default: return "arm";
            }
        case 0x0100000c: return (cpu_subtype & 0xff) == 2 ? "arm64e" : "arm64";
        case 0x0200000c: return "arm64_32";
        default: return ipa::fmt("cpu-{:#x}", cpu_type);
    }
}

bool empty_directory_marker(BytesView name, const std::array<uint8_t, 42>& header, BytesView extra) {
    if (name.empty() || name.back() != '/') return false;
    uint32_t size = le32(header.data() + 20);
    if (size != 0xffffffffu) return size == 0;
    BytesView remaining = extra;
    std::optional<uint64_t> size64;
    while (!remaining.empty()) {
        if (remaining.size() < 4) bail("truncated directory ZIP extra field");
        uint16_t id = le16(remaining.data());
        size_t length = le16(remaining.data() + 2);
        if (remaining.size() - 4 < length) bail("invalid directory ZIP extra extent");
        BytesView payload = remaining.subspan(4, length);
        if (id == 1) {
            if (size64 || payload.size() < 8) bail("ambiguous directory ZIP64 size");
            size64 = le64(payload.data());
        }
        remaining = remaining.subspan(4 + length);
    }
    return require(size64, "missing directory ZIP64 size") == 0;
}

Bytes without_zip64(BytesView extra) {
    Bytes result;
    size_t cursor = 0;
    while (cursor < extra.size()) {
        if (extra.size() - cursor < 4) bail("IPA ZIP extra field is truncated");
        uint16_t id = le16(extra.data() + cursor);
        size_t length = le16(extra.data() + cursor + 2);
        size_t end = cursor + 4 + length;
        if (end > extra.size()) bail("IPA ZIP extra field has invalid length");
        if (id != 0x0001) result.insert(result.end(), extra.begin() + cursor, extra.begin() + end);
        cursor = end;
    }
    return result;
}

IpaDecryptResult decrypt_ipa_trusted(const std::string& input, const std::string& output,
                                     const LicenseSource& license_source, const std::optional<std::string>& report,
                                     bool force, const Trust& trust) {
    op::stage(op::Stage::Decrypting);
    validate_destinations(input, output, license_source, report, force);
    std::shared_ptr<RandomAccess> source = open_input(input, ipa::fmt("open IPA {}", input));
    Zip zip;
    zip.raw = source;
    zip.archive = with_context("open IPA ZIP archive", [&] { return std::make_unique<zip::Archive>(source); });
    index_members(zip);
    validate_unique_zip_members(zip);
    Inventory inventory = preflight_encrypted_images(zip, trust);
    const bool want_report = report.has_value();
    std::string input_sha256 = want_report ? sha256_file(input) : std::string();
    // Use one in-memory authorization snapshot or model registry for the whole IPA.
    LicenseKeys keys = LicenseKeys::load(license_source);
    auto [licenses, license_reports] = resolve_licenses(inventory, zip, keys, input_sha256);
    std::string parent = path_parent_or_dot(output);
    with_context_lazy([&] { return ipa::fmt("create {}", parent); }, [&] { rust_create_dir_all(parent); });
    fs::TempFile temporary = with_context("create temporary IPA", [&] {
        try {
            return fs::TempFile::create_in(parent);
        } catch (const Error& error) {
            throw rust_io_error(error.os_error() ? error.os_error() : EIO);
        }
    });
    size_t images = 0;
    size_t pages = 0;
    bool all_plaintext_verified = true;
    Json::Array image_reports;
    {
        zip::Writer writer(temporary.file());
        size_t count = zip.members.size();
        for (size_t position = 0; position < count; ++position) {
            op::check();
            op::progress(op::Stage::Decrypting, position, count);
            size_t index = zip.members[position];
            const std::string& name = zip.names[position];
            // Members whose bytes do not change (everything absent from preflight's
            // encrypted image inventory) are copied with their original compressed
            // data, local header and extra fields without inflating them again.
            auto binding_it = inventory.images.find(name);
            if (binding_it == inventory.images.end()) {
                writer.raw_copy(*zip.archive, index);
                continue;
            }
            auto member = with_context("read IPA member", [&] { return open_member(zip, position); });
            const zip::Entry& entry = zip.archive->entry(index);
            Bytes local = local_extra(zip, position);
            const Bytes& central = entry.central_extra;
            bool has_extra = !local.empty() || !central.empty();
            if (entry.size < 4) bail(ipa::fmt("encrypted Mach-O IPA member {} is truncated", name));
            uint8_t prefix[4];
            read_exact(*member, prefix, 4);
            if (!is_macho(BytesView(prefix, 4)))
                bail(ipa::fmt("encrypted Mach-O IPA member {} changed during processing", name));
            Bytes blob = with_context_lazy([&] { return ipa::fmt("read Mach-O IPA member {}", name); },
                                           [&] { return read_rest(*member, BytesView(prefix, 4), entry.size); });
            std::vector<MachOSlice> slices = with_context_lazy([&] { return ipa::fmt("inspect {}", name); },
                                                               [&] { return parse_macho_slices(blob); });
            bool encrypted = std::any_of(slices.begin(), slices.end(),
                                         [](const MachOSlice& slice) { return slice.layout.crypt_id != 0; });
            if (!encrypted) bail(ipa::fmt("encrypted Mach-O IPA member {} changed during processing", name));
            zip::FileOptions options = has_extra ? full_options(entry, local, central) : member_options(entry);
            member.reset();
            const ImageBinding& binding = binding_it->second;
            const License& license = licenses.at(binding.sinf_member);
            const Supf& supf = binding.table;
            // In-place decryption: digests of every byte outside each encrypted
            // slice's mutation range stand in for Rust's untouched source copy.
            std::vector<ScopeDigest> before;
            for (const auto& slice : slices) {
                if (slice.layout.crypt_id == 0) continue;
                before.push_back(scope_digest(BytesView(blob).subspan(slice.offset, slice.size), slice.layout));
            }
            std::vector<DecryptedSlice> reports =
                with_context_lazy([&] { return ipa::fmt("decrypt {}", name); },
                                  [&] { return decrypt_macho_in_place(blob, supf, *license.deriver, want_report); });
            // Large decrypted images dominate the run time: deflate them on all
            // cores (deterministic output, same compression level).
            if (blob.size() > (2u << 20)) options.threads = std::max(2u, std::thread::hardware_concurrency());
            with_context_lazy([&] { return ipa::fmt("create decrypted IPA member {}", name); },
                              [&] { writer.start_file(name, options); });
            with_context_lazy([&] { return ipa::fmt("write decrypted IPA member {}", name); },
                              [&] { writer.write(blob); });
            images += reports.size();
            for (const auto& report_item : reports) pages += report_item.pages;
            if (reports.size() != binding.encrypted_slices)
                bail(ipa::fmt("{}: encrypted slice inventory changed during decryption", name));
            ImageReportContext context{name, binding.supf_member, binding.sinf_member, license.logical_key_sha256,
                                       supf, *license.deriver, license.app_mask_sha256};
            size_t report_index = 0;
            for (const auto& slice : slices) {
                if (slice.layout.crypt_id == 0) continue;
                if (report_index >= reports.size())
                    bail(ipa::fmt("{}: encrypted slice inventory changed during decryption", name));
                BytesView after = BytesView(blob).subspan(slice.offset, slice.size);
                all_plaintext_verified = all_plaintext_verified && reports[report_index].plaintext_verified;
                if (want_report) {
                    image_reports.push_back(
                        image_report(context, slice, after, before[report_index], std::move(reports[report_index])));
                } else {
                    verify_mutation_scope(name, slice.layout, after, before[report_index]);
                }
                ++report_index;
            }
        }
        size_t inventoried_slices = 0;
        for (const auto& [_, image] : inventory.images) inventoried_slices += image.encrypted_slices;
        if (images == 0 || images != inventoried_slices)
            bail("IPA encrypted image inventory changed during processing");
        writer.finish();
    }
    with_context("sync decrypted IPA", [&] {
        if (::fsync(temporary.file().fd()) != 0) throw_rust_io_error(errno);
    });
    std::string output_sha256 = sha256_file(temporary.path());
    bool plaintext_verified = all_plaintext_verified;
    std::optional<fs::TempFile> report_stage;
    if (report) {
        const LicenseReport& first = license_reports.front();
        bool same_model = std::all_of(license_reports.begin(), license_reports.end(),
                                      [&](const auto& license) { return license.model_build == first.model_build; });
        bool same_provider = std::all_of(license_reports.begin(), license_reports.end(),
                                         [&](const auto& license) { return license.provider == first.provider; });
        std::string model_name = same_model ? first.model_build : "multiple";
        std::string provider = same_provider ? first.provider : "multiple";
        Json oracle = license_reports.size() == 1
                          ? first.oracle.to_json()
                          : Json(Json::Object{{"request_ipa_sha256", Json(input_sha256)}});
        struct stat input_stat {};
        std::string input_path = rust_canonicalize(input);
        if (::stat(input.c_str(), &input_stat) != 0) throw_rust_io_error(errno);
        Json::Object input_file;
        input_file.emplace_back("path", Json(input_path));
        input_file.emplace_back("sha256", Json(input_sha256));
        input_file.emplace_back("bytes", Json(uint64_t(input_stat.st_size)));
        Json::Object output_file;
        output_file.emplace_back("path", Json(canonical_target(output)));
        output_file.emplace_back("sha256", Json(output_sha256));
        output_file.emplace_back("mode", Json("0600"));
        Json::Array licenses_json;
        for (const auto& license : license_reports) licenses_json.push_back(license.to_json());
        Json::Array warnings;
        for (const char* warning : kWarnings) warnings.push_back(Json(warning));
        Json::Object document;
        document.emplace_back("schema", Json("ipatool-fairplay-decryption-v2"));
        document.emplace_back("model_build", Json(model_name));
        document.emplace_back("input", Json(std::move(input_file)));
        document.emplace_back("output", Json(std::move(output_file)));
        document.emplace_back("provider", Json(provider));
        document.emplace_back("oracle", std::move(oracle));
        document.emplace_back("licenses", Json(std::move(licenses_json)));
        document.emplace_back("encrypted_image_count", Json(uint64_t(images)));
        document.emplace_back("decrypted_page_count", Json(uint64_t(pages)));
        document.emplace_back("images", Json(std::move(image_reports)));
        document.emplace_back("complete", Json(true));
        document.emplace_back("plaintext_verified", Json(plaintext_verified));
        document.emplace_back("signature_verified", Json(false));
        document.emplace_back("warnings", Json(std::move(warnings)));
        std::string report_parent = path_parent_or_dot(*report);
        rust_create_dir_all(report_parent);
        fs::TempFile staged = [&] {
            try {
                return fs::TempFile::create_in(report_parent);
            } catch (const Error& error) {
                throw rust_io_error(error.os_error() ? error.os_error() : EIO);
            }
        }();
        std::string text = Json(std::move(document)).dump_pretty() + "\n";
        staged.file().write_all(reinterpret_cast<const uint8_t*>(text.data()), text.size());
        if (::fsync(staged.file().fd()) != 0) throw_rust_io_error(errno);
        report_stage.emplace(std::move(staged));
    }
    validate_destinations(input, output, license_source, report, force);
    std::vector<Staged> staged = {{&temporary.path(), &output}};
    if (report_stage && report) staged.push_back({&report_stage->path(), &*report});
    op::publish([&] { publish_staged(staged, force); });
    // The staged files now live at their destinations; do not delete them.
    temporary.keep();
    if (report_stage) report_stage->keep();
    return IpaDecryptResult{images, pages, output_sha256, plaintext_verified};
}

}  // namespace detail

IpaDecryptResult decrypt_ipa_with_credentials(const std::string& input, const std::string& output,
                                              const std::string& state_dir,
                                              const std::optional<std::string>& report, bool force) {
    return detail::decrypt_ipa_trusted(
        input, output, detail::LicenseSource{detail::LicenseSourceKind::Credential, credentials_saved_dir(state_dir)},
        report, force, Trust::pinned());
}

IpaDecryptResult decrypt_ipa_with_authorization(const std::string& input, const std::string& output,
                                                const std::string& authorization,
                                                const std::optional<std::string>& report, bool force) {
    return detail::decrypt_ipa_trusted(input, output,
                                       detail::LicenseSource{detail::LicenseSourceKind::Authorization, authorization},
                                       report, force, Trust::pinned());
}

}  // namespace ipa::fairplay
