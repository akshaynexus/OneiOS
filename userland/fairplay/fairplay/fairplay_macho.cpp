// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
#include "fairplay/fairplay_macho.h"

#include "core/fmt.h"

#include "core/error.h"
#include "fairplay/fairplay_common.h"
#include "fairplay/fairplay_supf.h"

namespace ipa::fairplay {

namespace {

constexpr uint32_t MH_MAGIC32 = 0xfeedface;
constexpr uint32_t MH_MAGIC64 = 0xfeedfacf;
constexpr uint32_t MH_CIGAM32 = 0xcefaedfe;
constexpr uint32_t MH_CIGAM64 = 0xcffaedfe;
constexpr uint32_t FAT_MAGIC32 = 0xcafebabe;
constexpr uint32_t FAT_CIGAM32 = 0xbebafeca;
constexpr uint32_t FAT_MAGIC64 = 0xcafebabf;
constexpr uint32_t FAT_CIGAM64 = 0xbfbafeca;
constexpr uint32_t CPU_ARM = 0x0c;
constexpr uint32_t CPU_ARM64 = 0x0100000c;
constexpr uint32_t CPU_ARM64_32 = 0x0200000c;

inline uint32_t L32(BytesView b, size_t o) { return le32(b.data() + o); }
inline uint32_t B32(BytesView b, size_t o) { return be32(b.data() + o); }

bool is_thin_magic(uint32_t magic) {
    return magic == MH_MAGIC32 || magic == MH_MAGIC64 || magic == MH_CIGAM32 || magic == MH_CIGAM64;
}
bool is_fat_magic(uint32_t magic) {
    return magic == FAT_MAGIC32 || magic == FAT_CIGAM32 || magic == FAT_MAGIC64 || magic == FAT_CIGAM64;
}

MachOLayout parse_thin(BytesView bytes, size_t total_size) {
    if (bytes.size() < 4) bail("Mach-O header is truncated");
    uint32_t magic = L32(bytes, 0);
    size_t header_size;
    if (magic == MH_MAGIC32) {
        header_size = 28;
    } else if (magic == MH_MAGIC64) {
        header_size = 32;
    } else if (magic == MH_CIGAM32 || magic == MH_CIGAM64) {
        bail("big-endian thin Mach-O is unsupported");
    } else {
        bail("expected thin little-endian Mach-O");
    }
    if (bytes.size() < header_size) bail("Mach-O header is truncated");
    size_t command_count = L32(bytes, 16);
    size_t command_bytes = L32(bytes, 20);
    size_t commands_end = detail::require(detail::checked_add(header_size, command_bytes),
                                          "Mach-O load-command size overflow");
    if (commands_end > bytes.size() || command_count > command_bytes / 8)
        bail("Mach-O load commands are truncated or inconsistent");
    MachOLayout layout;
    layout.cpu_type = L32(bytes, 4);
    layout.cpu_subtype = L32(bytes, 8);
    size_t cursor = header_size;
    bool encryption = false;
    bool signature = false;
    for (size_t command_index = 0; command_index < command_count; ++command_index) {
        if (commands_end - cursor < 8) bail("Mach-O load command header is truncated");
        uint32_t command = L32(bytes, cursor);
        size_t size = L32(bytes, cursor + 4);
        if (size < 8 || size > commands_end - cursor) bail("Mach-O load command has invalid size");
        if (command == 0x01 || command == 0x19) {
            bool is_64 = command == 0x19;
            size_t header = is_64 ? 72 : 56;
            size_t section_size = is_64 ? 80 : 68;
            size_t count_offset = is_64 ? 64 : 48;
            size_t file_offset = is_64 ? 48 : 40;
            size_t byte_size = is_64 ? 40 : 36;
            size_t flags_offset = is_64 ? 64 : 56;
            if (size < header) bail("Mach-O segment command is truncated");
            size_t count = L32(bytes, cursor + count_offset);
            if (count > (size - header) / section_size || header + count * section_size != size)
                bail("Mach-O segment section table is invalid");
            for (size_t index = 0; index < count; ++index) {
                BytesView section = bytes.subspan(cursor + header + index * section_size, section_size);
                if ((L32(section, flags_offset) & (0x80000000u | 0x400u)) == 0) continue;
                size_t offset = L32(section, file_offset);
                uint64_t length64 = is_64 ? le64(section.data() + byte_size) : L32(section, byte_size);
                if (length64 > SIZE_MAX) bail("Mach-O instruction section exceeds platform");
                size_t length = size_t(length64);
                if (length == 0) continue;
                size_t end = detail::require(detail::checked_add(offset, length),
                                             "Mach-O instruction section range overflow");
                if (end > total_size) bail("Mach-O instruction section exceeds file");
                for (const auto& previous : layout.instruction_ranges) {
                    if (offset < previous.offset + previous.size && previous.offset < end)
                        bail("Mach-O instruction sections overlap");
                }
                layout.instruction_ranges.push_back(FileRange{offset, length});
            }
        } else if (command == 0x21 || command == 0x2c) {
            size_t minimum = command == 0x2c ? 24 : 20;
            if (size < minimum || encryption) bail("Mach-O encryption command is invalid");
            layout.crypt_offset = L32(bytes, cursor + 8);
            layout.crypt_size = L32(bytes, cursor + 12);
            layout.crypt_id = L32(bytes, cursor + 16);
            layout.crypt_id_offset = cursor + 16;
            encryption = true;
        } else if (command == 0x1d) {
            if (size < 16 || signature) bail("Mach-O code-signature command is invalid");
            layout.signature_offset = L32(bytes, cursor + 8);
            layout.signature_size = L32(bytes, cursor + 12);
            signature = true;
        }
        cursor += size;
    }
    if (cursor != commands_end) bail("Mach-O load commands do not fill header");
    if (!encryption || layout.crypt_id == 0) return layout;
    if (layout.crypt_id != 1 ||
        (magic == MH_MAGIC32 && layout.cpu_type != CPU_ARM && layout.cpu_type != CPU_ARM64_32) ||
        (magic == MH_MAGIC64 && layout.cpu_type != CPU_ARM64))
        bail("unsupported encrypted Mach-O architecture or cryptid");
    if (!signature) bail("Mach-O has no code-signature command");
    size_t crypt_end =
        detail::require(detail::checked_add(layout.crypt_offset, layout.crypt_size), "Mach-O encrypted range overflow");
    size_t signature_end = detail::require(detail::checked_add(layout.signature_offset, layout.signature_size),
                                           "Mach-O signature range overflow");
    if (crypt_end > total_size || signature_end > total_size) bail("Mach-O range exceeds file");
    if (layout.crypt_size == 0 || layout.crypt_size % kPageBytes != 0 || layout.crypt_offset % kPageBytes != 0)
        bail("Mach-O encrypted range must be nonempty and 4 KiB aligned");
    if (layout.crypt_offset < commands_end || crypt_end > layout.signature_offset)
        bail("Mach-O encrypted range overlaps headers or signature");
    return layout;
}

}  // namespace

bool is_macho(BytesView bytes) {
    return bytes.size() >= 4 && (is_thin_magic(L32(bytes, 0)) || is_fat_magic(B32(bytes, 0)));
}

std::vector<MachOSlice> parse_macho_slices(BytesView bytes) {
    if (bytes.size() < 4) bail("Mach-O header is truncated");
    if (is_thin_magic(L32(bytes, 0))) {
        return {MachOSlice{0, bytes.size(), parse_thin(bytes, bytes.size())}};
    }
    uint32_t magic = B32(bytes, 0);
    if (!is_fat_magic(magic)) bail("expected Mach-O image");
    if (bytes.size() < 8) bail("universal Mach-O header is truncated");
    bool little = magic == FAT_CIGAM32 || magic == FAT_CIGAM64;
    bool is_64 = magic == FAT_MAGIC64 || magic == FAT_CIGAM64;
    size_t entry_size = is_64 ? 32 : 20;
    auto read32 = [&](BytesView blob, size_t offset) { return little ? L32(blob, offset) : B32(blob, offset); };
    auto read64 = [&](BytesView blob, size_t offset) {
        return little ? le64(blob.data() + offset) : be64(blob.data() + offset);
    };
    size_t count = read32(bytes, 4);
    if (count == 0 || count > 32 || count > (bytes.size() - 8) / entry_size)
        bail("universal Mach-O architecture count is invalid");
    size_t table_end = 8 + count * entry_size;
    std::vector<MachOSlice> slices;
    slices.reserve(count);
    for (size_t index = 0; index < count; ++index) {
        BytesView entry = bytes.subspan(8 + index * entry_size, entry_size);
        uint32_t cpu_type = read32(entry, 0);
        uint32_t cpu_subtype = read32(entry, 4);
        uint64_t offset64 = is_64 ? read64(entry, 8) : uint64_t(read32(entry, 8));
        uint64_t size64 = is_64 ? read64(entry, 16) : uint64_t(read32(entry, 12));
        uint32_t align = read32(entry, is_64 ? 24 : 16);
        if (offset64 > SIZE_MAX) bail("Mach-O slice offset exceeds platform");
        if (size64 > SIZE_MAX) bail("Mach-O slice size exceeds platform");
        size_t offset = size_t(offset64);
        size_t size = size_t(size64);
        size_t end = detail::require(detail::checked_add(offset, size), "Mach-O slice range overflow");
        if (size == 0 || offset < table_end || end > bytes.size())
            bailf("universal Mach-O architecture {} has invalid bounds", index);
        if (align > 63 || (uint64_t(offset) & ((uint64_t(1) << align) - 1)) != 0)
            bailf("universal Mach-O architecture {} is misaligned", index);
        for (const auto& previous : slices) {
            if (offset < previous.offset + previous.size && previous.offset < end)
                bail("universal Mach-O architectures overlap");
        }
        MachOLayout layout = with_context_lazy([&] { return ipa::fmt("universal Mach-O architecture {}", index); },
                                               [&] { return parse_thin(bytes.subspan(offset, size), size); });
        if (layout.cpu_type != cpu_type || layout.cpu_subtype != cpu_subtype)
            bailf("universal Mach-O architecture {} does not match its slice", index);
        slices.push_back(MachOSlice{offset, size, std::move(layout)});
    }
    return slices;
}

std::vector<MachOSlice> parse_macho_slices_probe(BytesView bytes, size_t total_size) {
    if (bytes.size() < 4) bail("Mach-O header is truncated");
    if (bytes.size() > total_size) bail("Mach-O probe exceeds file");
    if (is_thin_magic(L32(bytes, 0))) {
        return {MachOSlice{0, total_size, parse_thin(bytes, total_size)}};
    }
    if (bytes.size() != total_size) bail("universal Mach-O must be read completely");
    return parse_macho_slices(bytes);
}

}  // namespace ipa::fairplay
