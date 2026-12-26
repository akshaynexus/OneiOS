// SPDX-License-Identifier: BSD-2-Clause-Patent
// Installing an unpacked, ad-hoc signed .app without installd.

#ifndef ONEIOS_DIRECTINSTALL_H
#define ONEIOS_DIRECTINSTALL_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

// Installs the unpacked .app at app_bundle_path the way installd would leave it, without installd's own signature
// check (this guest has no AMFI to enforce one; the app's CDHashes go to the user trust cache instead):
//   - a bundle container /private/var/containers/Bundle/Application/<UUID>/ holding the .app (and the IPA's
//     iTunesMetadata.plist when itunes_metadata_plist_path is readable), with container-manager metadata;
//   - a data container /private/var/mobile/Containers/Data/Application/<UUID>/ owned by mobile, with metadata;
//   - the LaunchServices record (oneios_uicache_register_ex, "User").
// An app with the same bundle id keeps its containers (and its data); its old .app is replaced.
// The .app is moved, so app_bundle_path is gone on success. Returns 0, or -1 with a description in err_buf.
int oneios_direct_install_app(const char *app_bundle_path,
                              const char *itunes_metadata_plist_path,
                              char *err_buf,
                              size_t err_cap);

// The same with the install type. ONEIOS_INSTALL_SYSTEM is the behaviour above (register as System, falling back to a
// copy in /Applications that lsd gathers at its next database rebuild). ONEIOS_INSTALL_USER registers with
// applicationType "User" only and keeps the app solely in its bundle container: no /Applications copy, no csstore
// deletion, no lsd kick. When lsd refuses the registration the install still returns 0 (the files are in place) and
// note (when non-NULL) is filled with the text to show the user; note is empty when everything went through.
#define ONEIOS_INSTALL_SYSTEM 0
#define ONEIOS_INSTALL_USER 1
int oneios_direct_install_app_ex(const char *app_bundle_path,
                                 const char *itunes_metadata_plist_path,
                                 int install_mode,
                                 char *note_buf,
                                 size_t note_cap,
                                 char *err_buf,
                                 size_t err_cap);

// The marker file a direct install leaves in the bundle container, so a store front end (the OneiOS Store, a
// TrollStore front-end fork) can list the apps it manages the way TrollStore lists `_TrollStore` containers.
// The marker's content is the install type, "user" or "system" (empty in markers written by older builds = system).
#define ONEIOS_STORE_MARKER "_OneiOSStore"

// Removes an app installed by oneios_direct_install_app: its LaunchServices record, its bundle container and (unless
// keep_data) its data container. Returns 0, or -1 with a description in err_buf.
int oneios_direct_uninstall_app(const char *bundle_id, int keep_data, char *err_buf, size_t err_cap);

#ifdef __cplusplus
}
#endif

#endif // ONEIOS_DIRECTINSTALL_H
