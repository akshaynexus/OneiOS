// SPDX-License-Identifier: MIT
// oneios_inbox: a drop folder of IPA files that `oneios-ipa watch` installs on its own.
// The Android companion copies an IPA to <dir>/NAME.ipa.part, renames it to NAME.ipa when the copy is complete
// (optionally with a sidecar NAME.opts holding the word "strip-encrypted-plugins"). At boot (and every few seconds)
// the watcher calls oneios_inbox_scan(). Each file is installed once and then moved to <dir>/done/ or <dir>/failed/,
// with a NAME.ipa.json result next to it that the Android app reads. Plain C so it is tested on a Linux host.
#ifndef ONEIOS_INBOX_H
#define ONEIOS_INBOX_H

#include <stddef.h>
#include <time.h>

#define ONEIOS_INBOX_STRIP_PLUGINS 1U
#define ONEIOS_INBOX_MODE_USER 2U // install as a User app (default: System); sidecar line "mode=user" or NAME.user.ipa

// Installs one IPA. Return 0 on success; on failure fill err (NUL-terminated) and return non-zero. On success err may
// hold a note for the user; it is written to the result JSON as "note".
typedef int (*oneios_inbox_install_fn)(const char *ipa_path, unsigned flags, void *ctx, char *err, size_t errlen);

// Handles every ready `*.ipa` in dir, in name order. A file is ready when it is a regular file (not a symlink),
// its name does not start with '.', and it was last modified at least min_age_s seconds before `now`.
// Returns how many files were handled (installed or failed), or -1 if dir cannot be opened or created.
int oneios_inbox_scan(const char *dir, time_t now, unsigned min_age_s, oneios_inbox_install_fn fn, void *ctx);

// Writes the JSON result for one file (exposed for tests). Returns 0 on success.
int oneios_inbox_write_result(const char *json_path, const char *name, int ok, const char *err, time_t at);

#endif
