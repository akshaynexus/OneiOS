/* SPDX-License-Identifier: MIT */
#pragma once

#ifdef __OBJC__
#import <Foundation/Foundation.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Make AuthKit's requests to Apple's sign-in hosts (oneios_is_gsa_host_c) name the machine that the on-device
 * Anisette provider provisioned. Class-gated and ABI-checked like the other sign-in hooks; safe to call again. */
BOOL oneios_gsa_identity_activate(NSError **error);

#ifdef __cplusplus
}
#endif
#endif
