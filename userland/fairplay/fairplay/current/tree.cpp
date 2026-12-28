// SPDX-License-Identifier: MIT
// Vendored from WindySha/iOSStore@9883225 (MIT); adapted for OneiOS.
// Deterministic tagged SIDB selection (port of fairplay_current/tree.rs, UnfairPlay b3a7a432, MIT).
#include <algorithm>
#include <cstring>
#include <optional>
#include <string_view>
#include <vector>

#include "core/error.h"
#include "core/operation.h"
#include "fairplay/current/current.h"

namespace ipa::fairplay::current {

namespace {

constexpr uint8_t kMask[16] = {0x49, 0x8b, 0x22, 0x11, 0x82, 0xb3, 0x19, 0x85,
                               0x70, 0xdd, 0x90, 0x4f, 0xd9, 0x8c, 0x93, 0x17};

struct Node {
    size_t offset = 0;
    size_t length = 0;
    std::vector<size_t> children;
    std::string_view tag;
    std::optional<uint32_t> identifier;
};

uint32_t raw(BytesView data, size_t offset) {
    uint32_t value = 0;
    for (size_t i = 0; i < 4; ++i) value = (value << 8) | uint32_t(data[offset + i] ^ kMask[(offset + i + 12) % 16]);
    return value;
}

uint32_t word(BytesView data, size_t offset, size_t size, uint32_t prefix) {
    uint32_t value = 0;
    for (size_t i = 0; i < size; ++i)
        value = (value << 8) | uint32_t(data[offset + i] ^ kMask[(offset + i + 12) % 16]);
    uint32_t bits = uint32_t(size) * 8;
    uint32_t width = value >> (bits - prefix);
    if (width == 0) width = bits;
    if (width == 32) return value;
    return value & ((uint32_t(1) << width) - 1);
}

size_t parse(BytesView data, size_t offset, size_t limit, size_t depth, std::vector<Node>& nodes) {
    op::check();
    if (depth > 32 || nodes.size() >= 4096 || limit > data.size() || offset > limit || limit - offset < 20)
        bail("invalid or excessive SIDB tree geometry");
    size_t length = word(data, offset, 4, 5);
    if (length < 20 || length > limit - offset) bail("invalid SIDB node extent");
    size_t count = word(data, offset + 14, 2, 4);
    if (count > 4096 - nodes.size() - 1) bail("excessive SIDB child count");
    size_t index = nodes.size();
    nodes.push_back(Node{offset, length, {}, {}, std::nullopt});
    size_t end = offset + length;
    if (count == 0) return end;
    size_t cursor = offset + 20;
    for (size_t i = 0; i < count; ++i) {
        size_t child = nodes.size();
        nodes[index].children.push_back(child);
        cursor = parse(data, cursor, end, depth + 1, nodes);
    }
    if (cursor != end) bail("SIDB children do not fill their parent");
    return end;
}

size_t unique(const std::vector<Node>& nodes, size_t parent, std::string_view tag, std::optional<uint32_t> id) {
    std::optional<size_t> found;
    for (size_t index : nodes[parent].children) {
        const Node& node = nodes[index];
        if (node.tag != tag || (id && node.identifier != id)) continue;
        if (found) bail("duplicate selected SIDB route tag");
        found = index;
    }
    if (!found) bail("missing selected SIDB route tag");
    return *found;
}

void unsupported(const std::vector<Node>& nodes, size_t parent, std::initializer_list<std::string_view> tags) {
    for (size_t index : nodes[parent].children) {
        if (std::find(tags.begin(), tags.end(), nodes[index].tag) != tags.end()) bail("unsupported selected SIDB route");
    }
}

uint32_t version(BytesView data, const Node& node) {
    if (!node.children.empty() || node.length < 36) bail("invalid SIDB version leaf");
    uint32_t value = 0;
    for (size_t i = 0; i < 4; ++i) value = (value << 8) | (word(data, node.offset + 20 + 4 * i, 4, 5) & 255);
    if (value != 0x10001 && value != 0x10002) bail("unsupported SIDB schema version");
    return value;
}

}  // namespace

Json RouteEvidence::to_json() const {
    Json::Object object;
    object.emplace_back("root_version", Json(unsigned(root_version)));
    object.emplace_back("account_version", Json(unsigned(account_version)));
    object.emplace_back("type_cursor", Json(uint64_t(type_cursor)));
    object.emplace_back("type_length", Json(uint64_t(type_length)));
    object.emplace_back("sign_cursor", Json(uint64_t(sign_cursor)));
    object.emplace_back("sign_length", Json(uint64_t(sign_length)));
    object.emplace_back("value_cursor", Json(uint64_t(value_cursor)));
    object.emplace_back("value_length", Json(uint64_t(value_length)));
    object.emplace_back("selected_record_index", Json(uint64_t(selected_record_index)));
    object.emplace_back("selected_payload_offset", Json(uint64_t(selected_payload_offset)));
    object.emplace_back("selected_window_offset", Json(uint64_t(selected_window_offset)));
    return Json(std::move(object));
}

SelectedValue select(BytesView body, BytesView hardware, SinfSelector selector) {
    if (body.size() > (size_t(1) << 20)) bail("SIDB body exceeds the supported bound");
    size_t cursor = outer::root_cursor(hardware);
    Codebook codebook = generate_codebook(hardware);
    std::vector<Node> nodes;
    size_t end = parse(body, cursor, body.size(), 1, nodes);
    if (body.size() - end > 15) bail("excessive SIDB trailing padding");
    for (auto& node : nodes) {
        uint32_t code = raw(body, node.offset + 4);
        auto position = std::find(codebook.words.begin(), codebook.words.end(), code);
        if (position == codebook.words.end()) bail("unknown SIDB tag constructor code");
        node.tag = kSemanticTags[position - codebook.words.begin()];
        if (node.tag == "user") {
            node.identifier = raw(body, node.offset + 8) * 0xa46fd0ffu + 0xfe063531u;
        } else if (node.tag == "key " || node.tag == "vers" || node.tag == "type" || node.tag == "sign") {
            node.identifier = word(body, node.offset + 8, 4, 5);
        }
    }
    if (nodes[0].tag != "sean") bail("unsupported SIDB root tag");
    unsupported(nodes, 0, {"divi"});
    uint32_t root_version = version(body, nodes[unique(nodes, 0, "vers", 1u)]);
    size_t group = unique(nodes, 0, "grup", std::nullopt);
    size_t user = unique(nodes, group, "user", selector.user);
    uint32_t account_version = version(body, nodes[unique(nodes, user, "vers", 1u)]);
    if (account_version != 0x10002) bail("unsupported SIDB account schema");
    unsupported(nodes, user, {"gval"});
    size_t key = unique(nodes, user, "key ", selector.key);
    const Node& type_node = nodes[unique(nodes, key, "type", 1u)];
    if (!type_node.children.empty() || type_node.length != 24) bail("unsupported SIDB type leaf");
    const Node& sign = nodes[unique(nodes, key, "sign", 1u)];
    if (!sign.children.empty() || sign.length != 148) bail("unsupported SIDB sign leaf");
    unsupported(nodes, key, {"salt", "iviv", "dong"});
    size_t value_index = unique(nodes, key, "valu", std::nullopt);
    const Node& value = nodes[value_index];
    if (nodes[key].children.empty() || nodes[key].children.front() != value_index || !value.children.empty() ||
        value.length != 36)
        bail("unsupported SIDB selected value leaf");
    size_t offset = value.offset + 20;
    SelectedValue selected;
    for (size_t i = 0; i < 4; ++i)
        store_be32(selected.ciphertext.bytes.data() + i * 4, raw(body, offset + i * 4) * 0xa46fd0ffu + 0xfe063531u);
    size_t record_index = 0;
    for (size_t i = 0; i < value_index; ++i) {
        if (nodes[i].children.empty() && nodes[i].length == 36) ++record_index;
    }
    selected.evidence = RouteEvidence{root_version,  account_version, type_node.offset, type_node.length,
                                      sign.offset,   sign.length,     value.offset,     value.length,
                                      record_index,  offset,          0};
    for (auto& node : nodes) {
        node.offset = node.length = 0;
        node.identifier.reset();
    }
    return selected;
}

}  // namespace ipa::fairplay::current
