// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "fairplay/fairplay_credential.h"

#include <algorithm>
#include <cctype>
#include <cstring>

#include "core/crypto.h"
#include "core/error.h"
#include "core/fs.h"

namespace ipa::fairplay {

namespace {

struct Atom {
    char tag[4];
    size_t start;  // first byte of the payload
    size_t end;    // one past the last
};

// The children of the atom payload [start, end): 4-byte big-endian size, then
// a 4-byte tag. Nothing when the bytes are not a well-formed atom list.
std::optional<std::vector<Atom>> children(BytesView data, size_t start, size_t end) {
    std::vector<Atom> out;
    size_t at = start;
    while (at < end) {
        if (end - at < 8) return std::nullopt;
        uint32_t size = be32(data.data() + at);
        if (size < 8 || size > end - at) return std::nullopt;
        Atom atom{};
        std::memcpy(atom.tag, data.data() + at + 4, 4);
        atom.start = at + 8;
        atom.end = at + size;
        out.push_back(atom);
        at += size;
    }
    return out;
}

// The payload of the one `wanted` field of sinf's schi container.
std::optional<BytesView> sinf_field(BytesView sinf, const char (&wanted)[5]) {
    auto roots = children(sinf, 0, sinf.size());
    if (!roots || roots->size() != 1 || std::memcmp((*roots)[0].tag, "sinf", 4) != 0) return std::nullopt;
    auto top = children(sinf, (*roots)[0].start, (*roots)[0].end);
    if (!top) return std::nullopt;
    const Atom* schi = nullptr;
    for (const auto& atom : *top) {
        if (std::memcmp(atom.tag, "schi", 4) != 0) continue;
        if (schi) return std::nullopt;
        schi = &atom;
    }
    if (!schi) return std::nullopt;
    auto fields = children(sinf, schi->start, schi->end);
    if (!fields) return std::nullopt;
    const Atom* match = nullptr;
    for (const auto& atom : *fields) {
        if (std::memcmp(atom.tag, wanted, 4) != 0) continue;
        if (match) return std::nullopt;
        match = &atom;
    }
    if (!match) return std::nullopt;
    return sinf.subspan(match->start, match->end - match->start);
}

bool hex_name(const std::string& name) {
    return name.size() == 2 * kCredentialBytes + 4 && name.ends_with(".bin") &&
           std::all_of(name.begin(), name.end() - 4, [](char c) { return std::isxdigit(uint8_t(c)); });
}

}  // namespace

std::optional<Key16> credential_work_key(const Key16& credential, BytesView sinf) {
    auto name_field = sinf_field(sinf, "name");
    auto iviv = sinf_field(sinf, "iviv");
    auto priv_field = sinf_field(sinf, "priv");
    if (!name_field || !iviv || !priv_field || iviv->size() != 16) return std::nullopt;
    BytesView name = *name_field;
    if (auto nul = std::find(name.begin(), name.end(), uint8_t(0)); nul != name.end())
        name = name.first(size_t(nul - name.begin()));
    BytesView priv = *priv_field;
    if (priv.size() == 440) {
        if (!std::all_of(priv.end() - 8, priv.end(), [](uint8_t b) { return b == 0; })) return std::nullopt;
        priv = priv.first(432);
    } else if (priv.size() != 448) {
        return std::nullopt;
    }

    Bytes seed(name.begin(), name.end());
    seed.insert(seed.end(), iviv->begin(), iviv->end());
    std::array<uint8_t, 16> iv = crypto::md5(seed);

    // The credential, XORed with sixteen ASCII '0's, is the AES-128 key.
    SecretKey16 key(credential);
    for (auto& byte : key.bytes) byte ^= uint8_t('0');
    SecretBytes clear(Bytes(priv.begin(), priv.end()));
    crypto::aes_cbc_decrypt(key.bytes, iv, clear.get());

    if (std::memcmp(clear.data(), "itun", 4) != 0 || std::memcmp(clear.data() + 20, "key ", 4) != 0 ||
        std::memcmp(clear.data() + 44, "iviv", 4) != 0)
        return std::nullopt;
    Key16 work{};
    std::memcpy(work.data(), clear.data() + 24, 16);
    return work;
}

std::string credentials_saved_dir(const std::string& state_dir) {
    return fs::join(fs::join(state_dir, "fairplay"), "credentials");
}

std::vector<SecretKey16> credentials_saved_load(const std::string& state_dir) {
    return credentials_load_dir(credentials_saved_dir(state_dir));
}

std::vector<SecretKey16> credentials_load_dir(const std::string& dir) {
    std::vector<SecretKey16> out;
    if (!fs::exists(dir)) return out;
    std::vector<std::string> names = fs::list_dir(dir);
    std::sort(names.begin(), names.end());
    for (const auto& name : names) {
        if (!hex_name(name)) continue;
        std::string path = fs::join(dir, name);
        auto meta = fs::symlink_metadata(path);
        if (!meta || !meta->is_file() || meta->size != kCredentialBytes) continue;
        SecretBytes bytes;
        try {
            bytes = SecretBytes(fs::read_file(path, kCredentialBytes));
        } catch (const Error&) {
            continue;
        }
        if (bytes.size() != kCredentialBytes) continue;
        Key16 key{};
        std::memcpy(key.data(), bytes.data(), kCredentialBytes);
        out.emplace_back(key);
        secure_zero(key.data(), key.size());
    }
    return out;
}

bool credentials_saved_available(const std::string& state_dir) { return !credentials_saved_load(state_dir).empty(); }

std::string credential_import_saved(const std::string& state_dir, BytesView bytes) {
    if (bytes.size() != kCredentialBytes)
        bail(ErrorKind::AuthorizationInvalid,
             "the selected file is not an iPhone key: it must be exactly 16 bytes (ipadecrypt's credentials/<id>.bin)");
    if (std::all_of(bytes.begin(), bytes.end(), [](uint8_t b) { return b == 0; }))
        bail(ErrorKind::AuthorizationInvalid, "the selected iPhone key is empty");
    std::string dir = credentials_saved_dir(state_dir);
    fs::create_dir_all(dir, 0700);
    fs::set_permissions(dir, 0700);
    // Named by a digest, not the key: the file name is not secret.
    std::string name = crypto::sha256_hex(bytes).substr(0, 2 * kCredentialBytes) + ".bin";
    std::string path = fs::join(dir, name);
    fs::write_atomic(path, bytes, 0600);
    return path;
}

size_t credentials_remove_saved(const std::string& state_dir) {
    std::string dir = credentials_saved_dir(state_dir);
    if (!fs::exists(dir)) return 0;
    size_t removed = 0;
    for (const auto& name : fs::list_dir(dir)) {
        if (hex_name(name) && fs::remove_file(fs::join(dir, name))) ++removed;
    }
    return removed;
}

}  // namespace ipa::fairplay
