// SPDX-License-Identifier: MIT
#include "oneios_inbox.h"

#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#define NAME_MAX_LEN 200U
#define MAX_FILES 256U

static int has_suffix(const char *s, const char *suffix) {
   size_t n = strlen(s), m = strlen(suffix);
   return n > m && strcmp(s + n - m, suffix) == 0;
}

static int cmp_names(const void *a, const void *b) {
   return strcmp(*(char *const *)a, *(char *const *)b);
}

static void json_escape(FILE *f, const char *s) {
   for (; s && *s; s++) {
       unsigned char c = (unsigned char)*s;
       if (c == '"' || c == '\\') {
           fprintf(f, "\\%c", c);
       } else if (c < 0x20) {
           fprintf(f, "\\u%04x", c);
       } else {
           fputc(c, f);
       }
   }
}

int oneios_inbox_write_result(const char *json_path, const char *name, int ok, const char *err, time_t at) {
   FILE *f = fopen(json_path, "w");
   if (!f) {
       return -1;
   }
   fprintf(f, "{\"name\":\"");
   json_escape(f, name);
   fprintf(f, "\",\"ok\":%s,\"error\":\"", ok ? "true" : "false");
   json_escape(f, ok ? "" : err);
   fprintf(f, "\"");
   if (ok && err && err[0]) {
       // A successful install can still carry a note (e.g. "installed but not registered").
       fprintf(f, ",\"note\":\"");
       json_escape(f, err);
       fprintf(f, "\"");
   }
   fprintf(f, ",\"at\":%lld}\n", (long long)at);
   return fclose(f) == 0 ? 0 : -1;
}

static int ensure_dir(const char *path) {
   if (mkdir(path, 0700) == 0 || errno == EEXIST) {
       struct stat st;
       return stat(path, &st) == 0 && S_ISDIR(st.st_mode) ? 0 : -1;
   }
   return -1;
}

// The sidecar NAME.opts (NAME without ".ipa") asks for the plugin stripping ("strip-encrypted-plugins") and the install
// type ("mode=user" or "mode=system"; the default is system). A name ending in ".user.ipa" / ".system.ipa" also
// selects the type; the sidecar wins when both are present.
static unsigned read_flags(const char *dir, const char *name) {
   char path[1024];
   size_t base = strlen(name) - 4;
   if (snprintf(path, sizeof(path), "%s/%.*s.opts", dir, (int)base, name) >= (int)sizeof(path)) {
       return 0;
   }
   unsigned flags = has_suffix(name, ".user.ipa") ? ONEIOS_INBOX_MODE_USER : 0;
   FILE *f = fopen(path, "r");
   if (!f) {
       return flags;
   }
   char line[256];
   while (fgets(line, sizeof(line), f)) {
       if (strstr(line, "strip-encrypted-plugins")) {
           flags |= ONEIOS_INBOX_STRIP_PLUGINS;
       }
       if (strstr(line, "mode=user")) {
           flags |= ONEIOS_INBOX_MODE_USER;
       } else if (strstr(line, "mode=system")) {
           flags &= ~ONEIOS_INBOX_MODE_USER;
       }
   }
   fclose(f);
   unlink(path);
   return flags;
}

// A destination name in `to` that does not exist yet (NAME.ipa, NAME-1.ipa, ...).
static int free_target(const char *to, const char *name, char *out, size_t outlen) {
   struct stat st;
   size_t base = strlen(name) - 4;
   for (unsigned i = 0; i < 1000U; i++) {
       int n = i == 0 ? snprintf(out, outlen, "%s/%s", to, name)
                      : snprintf(out, outlen, "%s/%.*s-%u.ipa", to, (int)base, name, i);
       if (n < 0 || (size_t)n >= outlen) {
           return -1;
       }
       if (lstat(out, &st) != 0 && errno == ENOENT) {
           return 0;
       }
   }
   return -1;
}

int oneios_inbox_scan(const char *dir, time_t now, unsigned min_age_s, oneios_inbox_install_fn fn, void *ctx) {
   if (!dir || !fn || (ensure_dir(dir) != 0)) {
       return -1;
   }
   DIR *d = opendir(dir);
   if (!d) {
       return -1;
   }
   char *names[MAX_FILES];
   size_t count = 0;
   struct dirent *e;
   while ((e = readdir(d)) != NULL && count < MAX_FILES) {
       const char *n = e->d_name;
       if (n[0] == '.' || !has_suffix(n, ".ipa") || strlen(n) > NAME_MAX_LEN) {
           continue;
       }
       char path[1024];
       struct stat st;
       if (snprintf(path, sizeof(path), "%s/%s", dir, n) >= (int)sizeof(path) || lstat(path, &st) != 0 ||
           !S_ISREG(st.st_mode) || st.st_size == 0) {
           continue;
       }
       if (now < st.st_mtime || (unsigned long long)(now - st.st_mtime) < min_age_s) {
           continue; // still being copied, or the clock moved
       }
       names[count] = strdup(n);
       if (names[count]) {
           count++;
       }
   }
   closedir(d);
   qsort(names, count, sizeof(names[0]), cmp_names);

   char done[1024], failed[1024];
   snprintf(done, sizeof(done), "%s/done", dir);
   snprintf(failed, sizeof(failed), "%s/failed", dir);
   int handled = 0;
   for (size_t i = 0; i < count; i++) {
       const char *name = names[i];
       char src[1024], err[512] = "", dest[1024], json[1100];
       snprintf(src, sizeof(src), "%s/%s", dir, name);
       unsigned flags = read_flags(dir, name);
       int rc = fn(src, flags, ctx, err, sizeof(err));
       const char *to = rc == 0 ? done : failed;
       if (rc != 0 && err[0] == '\0') {
           snprintf(err, sizeof(err), "install failed (code %d)", rc);
       }
       if (ensure_dir(to) == 0 && free_target(to, name, dest, sizeof(dest)) == 0 && rename(src, dest) == 0) {
           snprintf(json, sizeof(json), "%s.json", dest);
           (void)oneios_inbox_write_result(json, name, rc == 0, err, now);
       } else {
           unlink(src); // never install the same file twice, even when it cannot be filed
       }
       handled++;
       free(names[i]);
   }
   return handled;
}
