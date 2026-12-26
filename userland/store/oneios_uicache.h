// SPDX-License-Identifier: BSD-2-Clause-Patent
// uicache for the rootless jailbreak: registers .app bundles under /var/jb/Applications with LaunchServices.

#ifndef ONEIOS_UICACHE_H
#define ONEIOS_UICACHE_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

#define ONEIOS_JB_APPLICATIONS "/var/jb/Applications"

// Registers the .app bundle at app_path as a System application with LaunchServices
// (-[LSApplicationWorkspace registerApplicationDictionary:]). Its Mach-Os' CDHashes go to the user trust cache
// first (oneios_trust_scan_bundle), so AMFI's trust-cache query answers for them; a trust failure is reported in
// err_buf but does not stop the registration. Returns 0 when LaunchServices took the bundle, -1 otherwise.
int oneios_uicache_register(const char *app_path, char *err_buf, size_t err_cap);

// The same with the application type ("User" or "System") and, for a User app, the path of its data container (its
// Container, HOME and TMPDIR). oneios_uicache_register is ("System", NULL).
int oneios_uicache_register_ex(const char *app_path,
                               const char *app_type,
                               const char *data_container,
                               char *err_buf,
                               size_t err_cap);

// Removes the registration of the bundle at app_path (-[LSApplicationWorkspace unregisterApplication:]).
int oneios_uicache_unregister(const char *app_path, char *err_buf, size_t err_cap);

// Registers every *.app directly under dir (ONEIOS_JB_APPLICATIONS when NULL). Returns the number registered, or -1
// when dir cannot be read; *failed_out (if non-NULL) gets the number LaunchServices refused.
int oneios_uicache_register_all(const char *dir, size_t *failed_out);

#ifdef __cplusplus
}
#endif

#endif // ONEIOS_UICACHE_H
