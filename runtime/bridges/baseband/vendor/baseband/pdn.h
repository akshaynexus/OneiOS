// SPDX-License-Identifier: MIT
// Host-driven cellular data: when the guest never starts the modem's packet data
// (no guest WDS StartNetwork ever arrives), bring the PDN up from the host with the
// attach APN the modem itself reports, and configure rmnet_data7 plus the uplink
// files so the guest stack discovers it through its existing paths (getifaddrs,
// uplink.state, resolv.conf). One worker thread; idempotent init/destroy; bounded
// retries. If CommCenter ever starts its own data call, the host stands down.
#ifndef ASOFT_BRIDGES_PDN_H
#define ASOFT_BRIDGES_PDN_H

#include <stddef.h>
#include <stdint.h>

// Snoop the attach APN out of a WDS attach-params indication body (the modem's own
// attach configuration). Returns 1 when a new APN was accepted and the worker
// started, 0 when there was nothing usable or it is already running. Never blocks.
int br_pdn_note_attach(const uint8_t *sdu, size_t len);
// The guest sent WDS StartNetwork itself: stand the host worker down (the guest's
// own bearer takes precedence; the host must not fight it).
void br_pdn_note_guest_start(void);
// Stop the worker (joins it), tear the host PDN down, undo the link config and
// restore the uplink files. Idempotent: safe to call once per bridge teardown.
void br_pdn_destroy(void);

#endif
