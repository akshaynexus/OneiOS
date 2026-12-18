// SPDX-License-Identifier: MIT
#pragma once

#include "virtio_connection.hpp"
#include <memory>

namespace oneios::arcturus {

// Open the existing hosted GPU user-client. The selector comes from the
// OneiOS client ABI for this guest build, not from the HakiosGPU bare-metal
// service. This does not register a new service or a Metal plug-in.
int open_iokit_link(uint32_t selector, std::unique_ptr<Link>& out);

} // namespace oneios::arcturus
