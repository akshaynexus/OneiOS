// Host test for oneios_inbox.c:  cc -Wall -Wextra -Werror -I.. ../oneios_inbox.c test_inbox.c -o /tmp/test_inbox && /tmp/test_inbox
#include "oneios_inbox.h"

#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include <utime.h>

static char seen[16][128];
static unsigned seen_flags[16];
static int seen_n;

static int fake_install(const char *path, unsigned flags, void *ctx, char *err, size_t errlen) {
   (void)ctx;
   const char *base = strrchr(path, '/') + 1;
   snprintf(seen[seen_n], sizeof(seen[0]), "%s", base);
   seen_flags[seen_n++] = flags;
   if (strstr(base, "bad")) {
       snprintf(err, errlen, "bad \"quote\"\nnewline");
       return 7;
   }
   return 0;
}

static void put(const char *dir, const char *name, const char *body, time_t mtime) {
   char p[512];
   snprintf(p, sizeof(p), "%s/%s", dir, name);
   FILE *f = fopen(p, "w");
   assert(f);
   fputs(body, f);
   fclose(f);
   struct utimbuf t = {mtime, mtime};
   assert(utime(p, &t) == 0);
}

static int exists(const char *dir, const char *name) {
   char p[512];
   struct stat st;
   snprintf(p, sizeof(p), "%s/%s", dir, name);
   return lstat(p, &st) == 0;
}

static char *slurp(const char *dir, const char *name) {
   static char buf[2048];
   char p[512];
   snprintf(p, sizeof(p), "%s/%s", dir, name);
   FILE *f = fopen(p, "r");
   assert(f);
   size_t n = fread(buf, 1, sizeof(buf) - 1, f);
   buf[n] = 0;
   fclose(f);
   return buf;
}

int main(void) {
   char tmpl[] = "/tmp/inboxXXXXXX";
   char *dir = mkdtemp(tmpl);
   assert(dir);
   time_t now = 1000000;
   put(dir, "b.ipa", "x", now - 60);
   put(dir, "a.ipa", "x", now - 60);
   put(dir, "a.opts", "strip-encrypted-plugins\n", now - 60);
   put(dir, "bad.ipa", "x", now - 60);
   put(dir, "new.ipa", "x", now - 1);          // too fresh
   put(dir, "copy.ipa.part", "x", now - 60);   // still a .part
   put(dir, ".hidden.ipa", "x", now - 60);
   put(dir, "empty.ipa", "", now - 60);
   put(dir, "notes.txt", "x", now - 60);
   char link[512];
   snprintf(link, sizeof(link), "%s/link.ipa", dir);
   assert(symlink("/etc/passwd", link) == 0);
   char sub[512];
   snprintf(sub, sizeof(sub), "%s/dir.ipa", dir);
   assert(mkdir(sub, 0700) == 0);

   assert(oneios_inbox_scan(dir, now, 3, fake_install, NULL) == 3);
   assert(seen_n == 3);
   assert(strcmp(seen[0], "a.ipa") == 0 && strcmp(seen[1], "b.ipa") == 0 && strcmp(seen[2], "bad.ipa") == 0); // name order
   assert(seen_flags[0] == ONEIOS_INBOX_STRIP_PLUGINS && seen_flags[1] == 0);
   assert(!exists(dir, "a.opts")); // sidecar consumed
   assert(exists(dir, "done/a.ipa") && exists(dir, "done/a.ipa.json") && exists(dir, "done/b.ipa"));
   assert(exists(dir, "failed/bad.ipa") && exists(dir, "failed/bad.ipa.json"));
   assert(!exists(dir, "a.ipa") && !exists(dir, "bad.ipa"));
   assert(exists(dir, "new.ipa") && exists(dir, "copy.ipa.part") && exists(dir, "empty.ipa") && exists(dir, "link.ipa"));
   char *j = slurp(dir, "failed/bad.ipa.json");
   assert(strstr(j, "\"ok\":false") && strstr(j, "bad \\\"quote\\\"\\u000anewline") && strstr(j, "\"name\":\"bad.ipa\""));
   assert(strstr(slurp(dir, "done/a.ipa.json"), "\"ok\":true"));

   // nothing is installed twice; a later scan sees only what became ready, and a repeated name gets a suffix
   seen_n = 0;
   put(dir, "a.ipa", "y", now - 60);
   assert(oneios_inbox_scan(dir, now + 10, 3, fake_install, NULL) == 2); // a.ipa and new.ipa
   assert(seen_n == 2 && exists(dir, "done/a-1.ipa") && exists(dir, "done/a-1.ipa.json") && exists(dir, "done/new.ipa"));

   // install type: NAME.user.ipa or a "mode=user" sidecar selects User; "mode=system" in the sidecar overrides the name
   seen_n = 0;
   put(dir, "m1.user.ipa", "x", now - 60);
   put(dir, "m2.ipa", "x", now - 60);
   put(dir, "m2.opts", "mode=user\n", now - 60);
   put(dir, "m3.user.ipa", "x", now - 60);
   put(dir, "m3.user.opts", "mode=system\n", now - 60);
   put(dir, "m4.ipa", "x", now - 60);
   assert(oneios_inbox_scan(dir, now + 10, 3, fake_install, NULL) == 4);
   assert(seen_flags[0] == ONEIOS_INBOX_MODE_USER && seen_flags[1] == ONEIOS_INBOX_MODE_USER);
   assert(seen_flags[2] == 0 && seen_flags[3] == 0);

   assert(oneios_inbox_scan("/nonexistent/deeper/inbox", now, 3, fake_install, NULL) == -1);
   assert(oneios_inbox_scan(NULL, now, 3, fake_install, NULL) == -1);
   char cmd[600];
   snprintf(cmd, sizeof(cmd), "rm -rf %s", dir);
   assert(system(cmd) == 0);
   puts("inbox: all tests passed");
   return 0;
}
