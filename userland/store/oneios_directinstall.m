// SPDX-License-Identifier: BSD-2-Clause-Patent
// Installing an unpacked, ad-hoc signed .app without installd (see oneios_directinstall.h).

#import <sys/sysctl.h>
#import <signal.h>
#import <errno.h>
// libproc.h is not in the iOS SDK; these live in libSystem.
extern int proc_listallpids(void *buffer, int buffersize);
extern int proc_name(int pid, void *buffer, uint32_t buffersize);
extern int proc_pidpath(int pid, void *buffer, uint32_t buffersize);
#define PROC_PIDPATHINFO_MAXSIZE 4096
#import <Foundation/Foundation.h>

#include <dlfcn.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include "oneios_directinstall.h"
#include "oneios_ipainstall.h"
#include "oneios_uicache.h"
#import <objc/message.h>

#define DI_BUNDLE_ROOT @"/private/var/containers/Bundle/Application"
#define DI_DATA_ROOT @"/private/var/mobile/Containers/Data/Application"
#define DI_MCM_METADATA @".com.apple.mobile_container_manager.metadata.plist"
#define DI_MOBILE_UID 501

static void di_err(char *err_buf, size_t err_cap, const char *fmt, ...) {
    if (!err_buf || err_cap == 0) {
        return;
    }
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(err_buf, err_cap, fmt, ap);
    va_end(ap);
}

// The container directory under root whose metadata names bundle id `bid`, or nil. Bundle containers are found by
// the .app inside when they have no metadata file.
static NSString *di_find_container(NSString *root, NSString *bid, BOOL bundle) {
    NSFileManager *fm = [NSFileManager defaultManager];
    for (NSString *uuid in [fm contentsOfDirectoryAtPath:root error:nil]) {
        NSString *dir = [root stringByAppendingPathComponent:uuid];
        NSDictionary *meta = [NSDictionary dictionaryWithContentsOfFile:[dir stringByAppendingPathComponent:DI_MCM_METADATA]];
        if ([meta[@"MCMMetadataIdentifier"] isEqual:bid]) {
            return dir;
        }
        if (bundle && !meta) {
            for (NSString *name in [fm contentsOfDirectoryAtPath:dir error:nil]) {
                if ([name.pathExtension isEqualToString:@"app"]) {
                    NSDictionary *info = [NSDictionary
                        dictionaryWithContentsOfFile:[[dir stringByAppendingPathComponent:name] stringByAppendingPathComponent:@"Info.plist"]];
                    if ([info[@"CFBundleIdentifier"] isEqual:bid]) {
                        return dir;
                    }
                }
            }
        }
    }
    return nil;
}

static BOOL di_write_metadata(NSString *dir, NSString *bid, NSUInteger contentClass, NSString *uuid) {
    NSDictionary *meta = @{
        @"MCMMetadataIdentifier" : bid,
        @"MCMMetadataContentClass" : @(contentClass),
        @"MCMMetadataUUID" : uuid,
        @"MCMMetadataVersion" : @4,
        @"MCMMetadataSchemaVersion" : @1,
        @"MCMMetadataActiveDPClass" : @4,
        @"MCMMetadataUserIdentity" : @{@"personaUniqueString" : @"", @"posixUID" : @DI_MOBILE_UID, @"type" : @2},
    };
    return [meta writeToFile:[dir stringByAppendingPathComponent:DI_MCM_METADATA] atomically:YES];
}

// chown -R to mobile (the app runs as mobile and writes its data container).
static void di_chown_tree(NSString *path) {
    NSFileManager *fm = [NSFileManager defaultManager];
    (void)lchown(path.fileSystemRepresentation, DI_MOBILE_UID, DI_MOBILE_UID);
    for (NSString *rel in [fm enumeratorAtPath:path]) {
        (void)lchown([path stringByAppendingPathComponent:rel].fileSystemRepresentation, DI_MOBILE_UID, DI_MOBILE_UID);
    }
}


// A container made (or found) by containermanagerd itself, as TrollStore does: +[MCMAppContainer|MCMAppDataContainer
// containerWithIdentifier:createIfNecessary:existed:error:]. Hand-written metadata is refused by installd
// (MIContainerManagerErrorDomain 29 INVALID_METADATA, measured 2026-12-19) and so is unknown to lsd. nil when the class
// or the call is unavailable (the caller then falls back to a hand-made container).
static NSString *di_mcm_container(NSString *className, NSString *bid, BOOL *existed) {
    dlopen("/System/Library/PrivateFrameworks/MobileContainerManager.framework/MobileContainerManager", RTLD_LAZY | RTLD_GLOBAL);
    Class cls = NSClassFromString(className);
    SEL sel = NSSelectorFromString(@"containerWithIdentifier:createIfNecessary:existed:error:");
    if (!cls || ![(id)cls respondsToSelector:sel]) {
        fprintf(stderr, "oneios-ipa: direct install: %s unavailable\n", className.UTF8String);
        return nil;
    }
    NSError *error = nil;
    BOOL ex = NO;
    id (*make)(id, SEL, NSString *, BOOL, BOOL *, NSError **) = (id(*)(id, SEL, NSString *, BOOL, BOOL *, NSError **))objc_msgSend;
    id container = make((id)cls, sel, bid, YES, &ex, &error);
    SEL urlSel = NSSelectorFromString(@"url");
    NSURL *url = [container respondsToSelector:urlSel] ? ((NSURL * (*)(id, SEL))objc_msgSend)(container, urlSel) : nil;
    if (!url.path.length) {
        fprintf(stderr, "oneios-ipa: direct install: %s for %s refused: %s\n", className.UTF8String, bid.UTF8String,
                error ? error.description.UTF8String : "no container");
        return nil;
    }
    if (existed) {
        *existed = ex;
    }
    return url.path;
}

// TrollStore's fixPermissionsOfAppBundle: _installd (33:33), 0644, and 0755 for directories and Mach-O files.
static void di_fix_bundle_permissions(NSString *app) {
    NSFileManager *fm = [NSFileManager defaultManager];
    NSMutableArray<NSString *> *paths = [NSMutableArray arrayWithObject:app];
    for (NSString *rel in [fm enumeratorAtPath:app]) {
        [paths addObject:[app stringByAppendingPathComponent:rel]];
    }
    for (NSString *path in paths) {
        struct stat st;
        if (lstat(path.fileSystemRepresentation, &st) != 0 || S_ISLNK(st.st_mode)) {
            continue;
        }
        (void)lchown(path.fileSystemRepresentation, 33, 33);
        mode_t mode = 0644;
        if (S_ISDIR(st.st_mode)) {
            mode = 0755;
        } else {
            FILE *f = fopen(path.fileSystemRepresentation, "rb");
            uint32_t magic = 0;
            if (f) {
                if (fread(&magic, 1, 4, f) != 4) {
                    magic = 0;
                }
                fclose(f);
            }
            if (magic == 0xfeedfacf || magic == 0xcffaedfe || magic == 0xcafebabe || magic == 0xbebafeca) {
                mode = 0755;
            }
        }
        (void)chmod(path.fileSystemRepresentation, mode);
    }
}

int oneios_direct_install_app(const char *app_bundle_path,
                              const char *itunes_metadata_plist_path,
                              char *err_buf,
                              size_t err_cap) {
    return oneios_direct_install_app_ex(app_bundle_path, itunes_metadata_plist_path, ONEIOS_INSTALL_SYSTEM, NULL, 0, err_buf, err_cap);
}

int oneios_direct_install_app_ex(const char *app_bundle_path,
                                 const char *itunes_metadata_plist_path,
                                 int install_mode,
                                 char *note_buf,
                                 size_t note_cap,
                                 char *err_buf,
                                 size_t err_cap) {
    const BOOL asUser = install_mode == ONEIOS_INSTALL_USER;
    if (note_buf && note_cap) {
        note_buf[0] = '\0';
    }
    @autoreleasepool {
        if (!app_bundle_path || !app_bundle_path[0]) {
            di_err(err_buf, err_cap, "no bundle path");
            return -1;
        }
        NSFileManager *fm = [NSFileManager defaultManager];
        NSString *app = [[NSString stringWithUTF8String:app_bundle_path] stringByStandardizingPath];
        NSDictionary *info = [NSDictionary dictionaryWithContentsOfFile:[app stringByAppendingPathComponent:@"Info.plist"]];
        NSString *bid = [info[@"CFBundleIdentifier"] isKindOfClass:[NSString class]] ? info[@"CFBundleIdentifier"] : nil;
        if (!bid.length) {
            di_err(err_buf, err_cap, "%s: no CFBundleIdentifier in Info.plist", app_bundle_path);
            return -1;
        }

        // A placeholder left by an installd attempt shows as a cloud icon that cannot install: clear it first.
        Class proxyClass = NSClassFromString(@"LSApplicationProxy");
        SEL forId = NSSelectorFromString(@"applicationProxyForIdentifier:");
        SEL isPlaceholder = NSSelectorFromString(@"isPlaceholder");
        if (proxyClass && [(id)proxyClass respondsToSelector:forId]) {
            id (*lookup)(id, SEL, NSString *) = (id(*)(id, SEL, NSString *))objc_msgSend;
            id proxy = lookup((id)proxyClass, forId, bid);
            if (proxy && [proxy respondsToSelector:isPlaceholder] && ((BOOL(*)(id, SEL))objc_msgSend)(proxy, isPlaceholder)) {
                char uerr[256] = {0};
                int ur = oneios_ipauninstall_app(bid.UTF8String, uerr, sizeof(uerr));
                fprintf(stderr, "oneios-ipa: direct install: LaunchServices uninstall of the placeholder of %s: %s\n", bid.UTF8String,
                        ur == 0 ? "ok" : uerr);
                // The placeholder belongs to a coordinator InstallCoordination still holds from the refused installd
                // attempt: cancel it (the client argument is an enum whose values are not known here, so each is tried).
                dlopen("/System/Library/PrivateFrameworks/InstallCoordination.framework/InstallCoordination", RTLD_LAZY | RTLD_GLOBAL);
        Class ix = NSClassFromString(@"IXAppInstallCoordinator");
                SEL cancel = NSSelectorFromString(@"cancelCoordinatorForAppWithBundleID:withReason:client:error:");
                if (ix && [(id)ix respondsToSelector:cancel]) {
                    NSError *reason = [NSError errorWithDomain:NSCocoaErrorDomain code:NSUserCancelledError userInfo:nil];
                    for (unsigned long long client = 0; client < 8; client++) {
                        NSError *cerr = nil;
                        BOOL (*send)(id, SEL, NSString *, NSError *, unsigned long long, NSError **) =
                            (BOOL(*)(id, SEL, NSString *, NSError *, unsigned long long, NSError **))objc_msgSend;
                        BOOL done = send((id)ix, cancel, bid, reason, client, &cerr);
                        fprintf(stderr, "oneios-ipa: direct install: cancel coordinator (client %llu) -> %d %s\n", client, done,
                                cerr ? cerr.localizedDescription.UTF8String : "");
                        if (done) {
                            break;
                        }
                    }
                }
                SEL ixUninstall = NSSelectorFromString(@"uninstallAppWithBundleID:error:");
                if (ix && [(id)ix respondsToSelector:ixUninstall]) {
                    NSError *uerr2 = nil;
                    BOOL (*send)(id, SEL, NSString *, NSError **) = (BOOL(*)(id, SEL, NSString *, NSError **))objc_msgSend;
                    BOOL done = send((id)ix, ixUninstall, bid, &uerr2);
                    fprintf(stderr, "oneios-ipa: direct install: IX uninstall -> %d %s\n", done,
                            uerr2 ? uerr2.localizedDescription.UTF8String : "");
                }
            }
        }

        // Bundle container: the old one's .app is replaced, a new one gets a fresh UUID.
        BOOL mcmBundle = NO;
        NSString *bundleDir = di_mcm_container(@"MCMAppContainer", bid, NULL);
        if (bundleDir) {
            mcmBundle = YES;
        } else {
            bundleDir = di_find_container(DI_BUNDLE_ROOT, bid, YES);
        }
        NSString *bundleUUID = bundleDir ? bundleDir.lastPathComponent : [[NSUUID UUID] UUIDString];
        if (!bundleDir) {
            bundleDir = [DI_BUNDLE_ROOT stringByAppendingPathComponent:bundleUUID];
        }
        NSError *error = nil;
        if (![fm createDirectoryAtPath:bundleDir withIntermediateDirectories:YES attributes:@{NSFilePosixPermissions : @0755} error:&error]) {
            di_err(err_buf, err_cap, "cannot make %s: %s", bundleDir.UTF8String, error.localizedDescription.UTF8String);
            return -1;
        }
        for (NSString *name in [fm contentsOfDirectoryAtPath:bundleDir error:nil]) {
            if ([name.pathExtension isEqualToString:@"app"]) {
                [fm removeItemAtPath:[bundleDir stringByAppendingPathComponent:name] error:nil];
            }
        }
        NSString *installed = [bundleDir stringByAppendingPathComponent:app.lastPathComponent];
        if (![fm moveItemAtPath:app toPath:installed error:&error]) {
            di_err(err_buf, err_cap, "cannot move %s into its container: %s", app.UTF8String, error.localizedDescription.UTF8String);
            return -1;
        }
        if (itunes_metadata_plist_path && access(itunes_metadata_plist_path, R_OK) == 0) {
            NSString *dest = [bundleDir stringByAppendingPathComponent:@"iTunesMetadata.plist"];
            [fm removeItemAtPath:dest error:nil];
            [fm copyItemAtPath:[NSString stringWithUTF8String:itunes_metadata_plist_path] toPath:dest error:nil];
        }
        di_fix_bundle_permissions(installed);
        if (!mcmBundle) {
            di_write_metadata(bundleDir, bid, 1, bundleUUID);
        }
        [[(asUser ? @"user\n" : @"system\n") dataUsingEncoding:NSUTF8StringEncoding] writeToFile:[bundleDir stringByAppendingPathComponent:@ONEIOS_STORE_MARKER] atomically:YES];

        // Data container: kept (with the app's data) when there is one.
        BOOL mcmData = NO;
        NSString *dataDir = di_mcm_container(@"MCMAppDataContainer", bid, NULL);
        if (dataDir) {
            mcmData = YES;
        } else {
            dataDir = di_find_container(DI_DATA_ROOT, bid, NO);
        }
        NSString *dataUUID = dataDir ? dataDir.lastPathComponent : [[NSUUID UUID] UUIDString];
        if (!dataDir) {
            dataDir = [DI_DATA_ROOT stringByAppendingPathComponent:dataUUID];
        }
        for (NSString *sub in @[ @"", @"Documents", @"Library", @"Library/Caches", @"Library/Preferences", @"SystemData", @"tmp" ]) {
            NSString *path = sub.length ? [dataDir stringByAppendingPathComponent:sub] : dataDir;
            if (![fm createDirectoryAtPath:path withIntermediateDirectories:YES attributes:@{NSFilePosixPermissions : @0755} error:&error]) {
                di_err(err_buf, err_cap, "cannot make %s: %s", path.UTF8String, error.localizedDescription.UTF8String);
                return -1;
            }
        }
        if (!mcmData) {
            di_write_metadata(dataDir, bid, 2, dataUUID);
            di_chown_tree(dataDir);
        }

        // TrollStore registers its apps as System apps (the type its README says works without installd's record); a
        // User registration is tried second. ONEIOS_IPA_AS_USER=1 swaps the order.
        // An explicit "Install as User" registers as User only: no System attempt, no /Applications copy below.
        const char *first = (asUser || getenv("ONEIOS_IPA_AS_USER")) ? "User" : "System";
        const char *second = (asUser || getenv("ONEIOS_IPA_AS_USER")) ? "System" : "User";
        char rerr[512] = {0};
        BOOL registered = oneios_uicache_register_ex(installed.fileSystemRepresentation, first, dataDir.fileSystemRepresentation, rerr, sizeof(rerr)) == 0;
        const char *landed = registered ? first : NULL; // the type LaunchServices accepted
        if (!registered) {
            fprintf(stderr, "oneios-ipa: direct install: %s registration refused: %s\n", first, rerr);
            if (!asUser) {
                registered = oneios_uicache_register_ex(installed.fileSystemRepresentation, second, dataDir.fileSystemRepresentation, rerr, sizeof(rerr)) == 0;
                landed = registered ? second : NULL;
            }
        }
        if (registered && landed && strcmp(landed, "User") == 0 && !asUser) {
            // A System request that LaunchServices only took as a User app is a User app (deletable from the home screen):
            // the marker the Apps tab reads for its SYSTEM / USER badge says so.
            [[@"user\n" dataUsingEncoding:NSUTF8StringEncoding] writeToFile:[bundleDir stringByAppendingPathComponent:@ONEIOS_STORE_MARKER] atomically:YES];
        }
        if (!registered && asUser) {
            // The files are in place; only lsd's refusal of external registration (which the lsd patch lifts) is missing.
            // No fallback to /Applications: the owner asked for a User app, and a System copy would be a different app.
            fprintf(stderr, "oneios-ipa: direct install: %s is installed in %s as a User app but not registered (%s)\n",
                    bid.UTF8String, bundleDir.UTF8String, rerr);
            if (note_buf && note_cap) {
                snprintf(note_buf, note_cap, "User install needs the lsd patch; installed but not registered (%s)", rerr[0] ? rerr : "lsd refused");
            }
            [[@"user unregistered\n" dataUsingEncoding:NSUTF8StringEncoding] writeToFile:[bundleDir stringByAppendingPathComponent:@ONEIOS_STORE_MARKER] atomically:YES];
        } else if (!registered) {
            // The install itself is done: the bundle is in its MCM container, owned and signed, with its data container and
            // the _OneiOSStore marker (so the Apps tab lists it and /uninstall can remove it). Only lsd refuses the
            // external register call (measured 2026-12-19: every variant); lsd registers it itself when it next rebuilds
            // its database. TrollStore's install is likewise "files first, registration second". Report success, not a
            // failed install the user would retry (the retry would only replace the same bundle).
            fprintf(stderr, "oneios-ipa: direct install: %s is installed in %s but not yet registered with LaunchServices (%s); "
                            "lsd registers it at its next database rebuild\n", bid.UTF8String, bundleDir.UTF8String, rerr);
            // 12-20 7:35 PM [measured]: lsd's boot gather registered a REAL copy of Sileo in /Applications (isInstalled=1,
            // System, icon on the home screen) but never the apps in the containers. So place the same bundle there as a real
            // directory (TrollStore registers its apps as System apps too); the data container stays as made by MCM. The
            // gather picks it up at the boot that follows a deleted lsd csstore (sync-v54 --oneios-app does that).
            NSString *sysCopy = [@"/Applications" stringByAppendingPathComponent:installed.lastPathComponent];
            [fm removeItemAtPath:sysCopy error:nil];
            NSError *cerr = nil;
            BOOL copied = [fm copyItemAtPath:installed toPath:sysCopy error:&cerr];
            fprintf(stderr, "oneios-ipa: direct install: copy %s -> %s: %s%s\n", installed.UTF8String, sysCopy.UTF8String,
                    copied ? "created" : "failed ", copied ? "" : (cerr.description.UTF8String ?: "?"));
            if (copied) {
                // lsd gathers /Applications only when its database is rebuilt, i.e. when its .csstore files are gone at the
                // next boot [measured 12-20 7:35 PM]. Delete them now so the next OneiOS start registers this app (the same
                // thing `sync-v54 --oneios-app` does from the host). Files only, named *LaunchServices*.csstore, under /private/var.
                int gone = 0;
                for (NSString *root in @[ @"/private/var/containers/Data/System", @"/private/var/mobile/Library/Caches", @"/private/var/Library/Caches", @"/private/var/containers/Shared/SystemGroup",
                                     @"/private/var/mobile/Containers/Data/InternalDaemon" /* lsd's own: .../ls/Library/Caches/com.apple.LaunchServices-1.csstore */ ]) {
                    NSDirectoryEnumerator *en = [fm enumeratorAtPath:root];
                    for (NSString *rel in en) {
                        if (en.level > 6) {
                            [en skipDescendants];
                            continue;
                        }
                        if ([rel.lastPathComponent containsString:@"LaunchServices"] && [rel.pathExtension isEqualToString:@"csstore"]) {
                            gone += [fm removeItemAtPath:[root stringByAppendingPathComponent:rel] error:nil] ? 1 : 0;
                        }
                    }
                }
                fprintf(stderr, "oneios-ipa: direct install: removed %d LaunchServices csstore file(s); restart OneiOS and lsd registers %s\n", gone, sysCopy.UTF8String);
                if (gone > 0 && !getenv("ONEIOS_NO_LSD_KICK")) {
                    // Live registration test (no OneiOS restart): with its csstore gone, a fresh lsd rebuilds the database and gathers
                    // /Applications. Ask the running lsd to exit; launchd starts a new one at the next request.
                    int killed = 0, seen = 0;
                    int cap = proc_listallpids(NULL, 0);
                    if (cap > 0) {
                        pid_t *pids = calloc((size_t)cap + 64, sizeof(pid_t));
                        int n = pids ? proc_listallpids(pids, (int)(((size_t)cap + 64) * sizeof(pid_t))) : 0;
                        for (int i = 0; i < n; i++) {
                            char name[64] = { 0 }, path[PROC_PIDPATHINFO_MAXSIZE] = { 0 };
                            if (pids[i] <= 1) continue;
                            seen++;
                            proc_name(pids[i], name, sizeof(name));
                            proc_pidpath(pids[i], path, sizeof(path));
                            size_t pl = strlen(path);
                            if (strcmp(name, "lsd") == 0 || (pl >= 4 && strcmp(path + pl - 4, "/lsd") == 0)) {
                                int rc = kill(pids[i], SIGTERM);
                                fprintf(stderr, "oneios-ipa: direct install: lsd pid %d (%s): SIGTERM %s\n", pids[i], path, rc == 0 ? "sent" : strerror(errno));
                                killed += rc == 0 ? 1 : 0;
                            }
                        }
                        free(pids);
                        fprintf(stderr, "oneios-ipa: direct install: scanned %d processes for lsd\n", seen);
                    } else {
                        fprintf(stderr, "oneios-ipa: direct install: proc_listallpids failed (%s)\n", strerror(errno));
                    }
                    fprintf(stderr, "oneios-ipa: direct install: asked %d lsd process(es) to exit so a new lsd rebuilds its database (live registration test)\n", killed);
                }
            }
        }
        fprintf(stderr, "oneios-ipa: direct install: containers from %s/%s\n", mcmBundle ? "MCM" : "hand", mcmData ? "MCM" : "hand");
        fprintf(stderr, "oneios-ipa: direct install: %s in %s, data in %s\n", bid.UTF8String, bundleDir.UTF8String, dataDir.UTF8String);
        return 0;
    }
}

// A System install (the /Applications fallback above) leaves a real copy of the bundle in /Applications, and
// oneios_uicache links System apps there too. lsd gathers /Applications whenever its database is rebuilt, so an
// uninstall that only removed the containers would bring the app back at the next rebuild. This removes those entries.
// It touches only an entry that is this app: the same .app name AND the same CFBundleIdentifier (a real copy), or a
// link that points into this app's bundle container. Anything else in /Applications is left alone. Returns the number
// removed, or -1 if an entry that is ours could not be removed (err_buf says which).
static int di_remove_applications_copies(NSString *bid, NSString *bundleDir, NSArray<NSString *> *appNames, char *err_buf, size_t err_cap) {
    NSFileManager *fm = [NSFileManager defaultManager];
    int removed = 0;
    for (NSString *name in appNames) {
        NSString *path = [@"/Applications" stringByAppendingPathComponent:name];
        NSDictionary *attrs = [fm attributesOfItemAtPath:path error:nil]; // does not follow a link
        if (!attrs) {
            continue;
        }
        BOOL ours = NO;
        if ([attrs[NSFileType] isEqual:NSFileTypeSymbolicLink]) {
            NSString *dest = [fm destinationOfSymbolicLinkAtPath:path error:nil];
            ours = dest.length && [dest hasPrefix:[bundleDir stringByAppendingString:@"/"]];
        } else {
            NSDictionary *info = [NSDictionary dictionaryWithContentsOfFile:[path stringByAppendingPathComponent:@"Info.plist"]];
            ours = [info[@"CFBundleIdentifier"] isEqual:bid];
        }
        if (!ours) {
            fprintf(stderr, "oneios-ipa: direct uninstall: leaving %s (not this app's copy)\n", path.UTF8String);
            continue;
        }
        char uerr[256] = {0};
        if (oneios_uicache_unregister(path.fileSystemRepresentation, uerr, sizeof(uerr)) != 0) {
            fprintf(stderr, "oneios-ipa: direct uninstall: %s\n", uerr);
        }
        NSError *error = nil;
        if (![fm removeItemAtPath:path error:&error]) {
            di_err(err_buf, err_cap, "cannot remove %s: %s", path.UTF8String, error.localizedDescription.UTF8String);
            return -1;
        }
        fprintf(stderr, "oneios-ipa: direct uninstall: removed %s\n", path.UTF8String);
        removed++;
    }
    return removed;
}

// Every container directory under root whose metadata names `bid` (an app that was installed twice has two).
static NSArray<NSString *> *di_find_all_containers(NSString *root, NSString *bid, BOOL bundle) {
    NSFileManager *fm = [NSFileManager defaultManager];
    NSMutableArray<NSString *> *found = [NSMutableArray array];
    for (NSString *uuid in [fm contentsOfDirectoryAtPath:root error:nil]) {
        NSString *dir = [root stringByAppendingPathComponent:uuid];
        NSDictionary *meta = [NSDictionary dictionaryWithContentsOfFile:[dir stringByAppendingPathComponent:DI_MCM_METADATA]];
        BOOL match = [meta[@"MCMMetadataIdentifier"] isEqual:bid];
        if (!match && bundle && !meta) {
            for (NSString *name in [fm contentsOfDirectoryAtPath:dir error:nil]) {
                if ([name.pathExtension isEqualToString:@"app"]) {
                    NSDictionary *info = [NSDictionary
                        dictionaryWithContentsOfFile:[[dir stringByAppendingPathComponent:name] stringByAppendingPathComponent:@"Info.plist"]];
                    match = [info[@"CFBundleIdentifier"] isEqual:bid];
                }
            }
        }
        if (match) {
            [found addObject:dir];
        }
    }
    return found;
}

int oneios_direct_uninstall_app(const char *bundle_id, int keep_data, char *err_buf, size_t err_cap) {
    @autoreleasepool {
        if (!bundle_id || !bundle_id[0]) {
            di_err(err_buf, err_cap, "no bundle id");
            return -1;
        }
        NSString *bid = [NSString stringWithUTF8String:bundle_id];
        NSFileManager *fm = [NSFileManager defaultManager];
        NSString *bundleDir = di_find_container(DI_BUNDLE_ROOT, bid, YES);
        if (!bundleDir) {
            di_err(err_buf, err_cap, "%s: no bundle container", bundle_id);
            return -1;
        }
        // Every bundle container of this id (an app installed twice has two), not only the first one found.
        NSArray<NSString *> *bundleDirs = di_find_all_containers(DI_BUNDLE_ROOT, bid, YES);
        if (!bundleDirs.count) {
            bundleDirs = @[ bundleDir ];
        }
        for (NSString *dir in bundleDirs) {
            // Only an app this installer made (it carries the _OneiOSStore marker) has /Applications copies to remove.
            BOOL ours = [fm fileExistsAtPath:[dir stringByAppendingPathComponent:@ONEIOS_STORE_MARKER]];
            NSMutableArray<NSString *> *appNames = [NSMutableArray array];
            for (NSString *name in [fm contentsOfDirectoryAtPath:dir error:nil]) {
                if ([name.pathExtension isEqualToString:@"app"]) {
                    char uerr[256] = {0};
                    NSString *app = [dir stringByAppendingPathComponent:name];
                    if (oneios_uicache_unregister(app.fileSystemRepresentation, uerr, sizeof(uerr)) != 0) {
                        fprintf(stderr, "oneios-ipa: direct uninstall: %s\n", uerr);
                    }
                    [appNames addObject:name];
                }
            }
            // Before the containers go: if an /Applications copy cannot be removed, the uninstall fails and nothing was lost.
            if (ours && di_remove_applications_copies(bid, dir, appNames, err_buf, err_cap) < 0) {
                return -1;
            }
        }
        NSError *error = nil;
        for (NSString *dir in bundleDirs) {
            if (![fm removeItemAtPath:dir error:&error]) {
                di_err(err_buf, err_cap, "cannot remove %s: %s", dir.UTF8String, error.localizedDescription.UTF8String);
                return -1;
            }
        }
        if (!keep_data) {
            for (NSString *dataDir in di_find_all_containers(DI_DATA_ROOT, bid, NO)) {
                [fm removeItemAtPath:dataDir error:nil];
            }
        }
        fprintf(stderr, "oneios-ipa: direct uninstall: %s removed (%lu bundle container(s))%s\n", bundle_id, (unsigned long)bundleDirs.count,
                keep_data ? ", data kept" : "");
        return 0;
    }
}
