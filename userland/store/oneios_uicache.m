// SPDX-License-Identifier: BSD-2-Clause-Patent
// uicache for the rootless jailbreak (see oneios_uicache.h).
//
// The bundles under /var/jb/Applications (Sileo and whatever Sileo installs) are not installed by installd, so
// SpringBoard only shows them once LaunchServices has a record for them. Jailbreak uicache tools make that record with
// -[LSApplicationWorkspace registerApplicationDictionary:], the same way here: a non-containerized System
// application, ad-hoc signed, at its own path. The caller needs com.apple.lsapplicationworkspace.rebuildappdatabases
// (oneios-ipa.entitlements has it).

#import <Foundation/Foundation.h>
#include <stdlib.h>
#import <objc/message.h>

#include <dlfcn.h>
#include <time.h>
#include <unistd.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>
#import <objc/runtime.h>

#include "oneios_adhocsign.h"
#include "oneios_uicache.h"

@protocol OneiOSUICacheWorkspace <NSObject>
+ (id<OneiOSUICacheWorkspace>)defaultWorkspace;
- (BOOL)registerApplicationDictionary:(NSDictionary *)dict;
- (BOOL)unregisterApplication:(NSURL *)url;
@end

static void uc_err(char *err_buf, size_t err_cap, const char *fmt, ...) {
    if (!err_buf || err_cap == 0) {
        return;
    }
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(err_buf, err_cap, fmt, ap);
    va_end(ap);
}

static id<OneiOSUICacheWorkspace> uc_workspace(char *err_buf, size_t err_cap) {
    Class cls = NSClassFromString(@"LSApplicationWorkspace");
    if (!cls) {
        [[NSBundle bundleWithPath:@"/System/Library/Frameworks/CoreServices.framework"] load];
        [[NSBundle bundleWithPath:@"/System/Library/Frameworks/MobileCoreServices.framework"] load];
        cls = NSClassFromString(@"LSApplicationWorkspace");
    }
    id<OneiOSUICacheWorkspace> ws = cls ? [(id)cls defaultWorkspace] : nil;
    if (!ws || ![ws respondsToSelector:@selector(registerApplicationDictionary:)]) {
        uc_err(err_buf, err_cap, "LSApplicationWorkspace registerApplicationDictionary: unavailable");
        return nil;
    }
    return ws;
}

// The bundle's app extensions, as LaunchServices takes them in _LSBundlePlugins: {bundle id: Info.plist + Path}.
static NSDictionary *uc_plugins(NSString *appPath) {
    NSMutableDictionary *plugins = [NSMutableDictionary dictionary];
    NSString *dir = [appPath stringByAppendingPathComponent:@"PlugIns"];
    for (NSString *name in [[NSFileManager defaultManager] contentsOfDirectoryAtPath:dir error:nil]) {
        if (![name.pathExtension isEqualToString:@"appex"]) {
            continue;
        }
        NSString *path = [dir stringByAppendingPathComponent:name];
        NSDictionary *info = [NSDictionary dictionaryWithContentsOfFile:[path stringByAppendingPathComponent:@"Info.plist"]];
        NSString *bid = [info[@"CFBundleIdentifier"] isKindOfClass:[NSString class]] ? info[@"CFBundleIdentifier"] : nil;
        if (!bid) {
            continue;
        }
        NSMutableDictionary *entry = [info mutableCopy];
        entry[@"Path"] = path;
        entry[@"PluginOwnerBundleID"] = [NSDictionary dictionaryWithContentsOfFile:
                                                          [appPath stringByAppendingPathComponent:@"Info.plist"]][@"CFBundleIdentifier"]
                                            ?: @"";
        plugins[bid] = entry;
    }
    return plugins;
}


// The app's entitlements from its main executable's embedded XML entitlements blob (CSMAGIC_EMBEDDED_ENTITLEMENTS,
// 0xfade7171, big-endian length after the magic). LaunchServices keeps them in the record (TrollStore's uicache
// passes the same key); nil when the executable has none.
static NSDictionary *uc_entitlements(NSString *appPath, NSDictionary *info) {
    NSString *exe = [info[@"CFBundleExecutable"] isKindOfClass:[NSString class]] ? info[@"CFBundleExecutable"] : nil;
    if (!exe.length) {
        return nil;
    }
    NSData *bin = [NSData dataWithContentsOfFile:[appPath stringByAppendingPathComponent:exe] options:NSDataReadingMappedIfSafe error:nil];
    const uint8_t *b = bin.bytes;
    NSUInteger n = bin.length;
    for (NSUInteger i = 0; n >= 8 && i + 8 <= n; i++) {
        if (b[i] != 0xfa || b[i + 1] != 0xde || b[i + 2] != 0x71 || b[i + 3] != 0x71) {
            continue;
        }
        uint32_t len = ((uint32_t)b[i + 4] << 24) | ((uint32_t)b[i + 5] << 16) | ((uint32_t)b[i + 6] << 8) | b[i + 7];
        if (len < 8 || i + len > n) {
            continue;
        }
        NSData *xml = [bin subdataWithRange:NSMakeRange(i + 8, len - 8)];
        id plist = [NSPropertyListSerialization propertyListWithData:xml options:0 format:NULL error:nil];
        if ([plist isKindOfClass:[NSDictionary class]]) {
            return plist;
        }
    }
    return nil;
}


// Diagnostics: what LaunchServices holds for a bundle id after a register call (a refused call gives a bare NO).
static void uc_log_record(NSString *bid, const char *when) {
    Class proxyClass = NSClassFromString(@"LSApplicationProxy");
    SEL forId = NSSelectorFromString(@"applicationProxyForIdentifier:");
    if (!proxyClass || ![(id)proxyClass respondsToSelector:forId]) {
        fprintf(stderr, "oneios-ipa: uicache: record %s (%s): no LSApplicationProxy\n", bid.UTF8String, when);
        return;
    }
    id proxy = ((id(*)(id, SEL, NSString *))objc_msgSend)((id)proxyClass, forId, bid);
    id (*get)(id, SEL) = (id(*)(id, SEL))objc_msgSend;
    BOOL (*getb)(id, SEL) = (BOOL(*)(id, SEL))objc_msgSend;
    NSMutableString *line = [NSMutableString string];
    for (NSString *name in @[ @"isInstalled", @"isPlaceholder", @"isRestricted" ]) {
        SEL sel = NSSelectorFromString(name);
        if (proxy && [proxy respondsToSelector:sel]) {
            [line appendFormat:@" %@=%d", name, getb(proxy, sel)];
        }
    }
    for (NSString *name in @[ @"applicationType", @"bundleURL", @"dataContainerURL", @"bundleContainerURL", @"signerOrganization",
                              @"installType" ]) {
        SEL sel = NSSelectorFromString(name);
        if (proxy && [proxy respondsToSelector:sel]) {
            id v = [name isEqualToString:@"installType"] ? nil : get(proxy, sel);
            [line appendFormat:@" %@=%@", name, v ?: @"(nil)"];
        }
    }
    fprintf(stderr, "oneios-ipa: uicache: record %s (%s):%s%s\n", bid.UTF8String, when, proxy ? "" : " no proxy",
            line.UTF8String);
}


// Diagnostics: a wall-clock stamp (UTC, the iOS log's clock) so a register call can be matched to lsd's lines, and
// the entitlements this process really holds (through SecTask, looked up with dlsym so the build needs no new link flag).
static void uc_stamp(const char *what) {
    struct timespec ts;
    clock_gettime(CLOCK_REALTIME, &ts);
    struct tm tmv;
    time_t sec = ts.tv_sec;
    gmtime_r(&sec, &tmv);
    fprintf(stderr, "oneios-ipa: uicache: @%02d:%02d:%02d.%03ldZ pid %d %s\n", tmv.tm_hour, tmv.tm_min, tmv.tm_sec,
            ts.tv_nsec / 1000000L, getpid(), what);
}

static void uc_log_own_entitlements(void) {
    static int done;
    if (done) {
        return;
    }
    done = 1;
    typedef void *(*create_fn)(void *);
    typedef void *(*copy_fn)(void *, CFStringRef, CFErrorRef *);
    create_fn create = (create_fn)dlsym(RTLD_DEFAULT, "SecTaskCreateFromSelf");
    copy_fn copy = (copy_fn)dlsym(RTLD_DEFAULT, "SecTaskCopyValueForEntitlement");
    if (!create || !copy) {
        fprintf(stderr, "oneios-ipa: uicache: own entitlements: SecTask unavailable\n");
        return;
    }
    void *task = create(NULL);
    if (!task) {
        fprintf(stderr, "oneios-ipa: uicache: own entitlements: no task\n");
        return;
    }
    NSArray *keys = @[ @"com.apple.lsapplicationworkspace.rebuildappdatabases", @"com.apple.private.coreservices.can-perform-rebuild-registration",
                       @"com.apple.private.coreservices.can-register-install-results", @"com.apple.private.coreservices.canmaplsdatabase",
                       @"com.apple.private.mobileinstall.allowedSPI", @"platform-application", @"com.apple.private.security.no-sandbox" ];
    for (NSString *k in keys) {
        CFTypeRef v = (CFTypeRef)copy(task, (__bridge CFStringRef)k, NULL);
        fprintf(stderr, "oneios-ipa: uicache: own entitlement %s = %s\n", k.UTF8String,
                v ? [[(__bridge id)v description] stringByReplacingOccurrencesOfString:@"\n" withString:@" "].UTF8String : "(not held)");
        if (v) {
            CFRelease(v);
        }
    }
    CFRelease(task);
}


// Diagnostics: which keys make lsd refuse the dictionary? Retry the register call with variants, log each result, and
// stop at the first one lsd takes (that one registers the app).
static BOOL uc_try_variants(id<OneiOSUICacheWorkspace> ws, NSDictionary *dict, NSDictionary *info) {
    NSArray *signer = @[ @"SignerOrganization", @"SignerIdentity", @"IsAdHocSigned", @"CodeInfoIdentifier", @"SignatureVersion" ];
    NSArray *flags = @[ @"LSInstallType", @"HasMIDBasedSINF", @"MissingSINF", @"FamilyID", @"IsOnDemandInstallCapable", @"CompatibilityState" ];
    NSArray *container = @[ @"Container", @"IsContainerized", @"EnvironmentVariables", @"GroupContainers", @"HasGroupContainers" ];
    NSArray *more = @[ @"Entitlements", @"TeamIdentifier", @"_LSBundlePlugins", @"IsDeletable" ];
    NSMutableArray *names = [NSMutableArray array], *dicts = [NSMutableArray array];
    void (^add)(NSString *, NSDictionary *) = ^(NSString *n, NSDictionary *d) {
        [names addObject:n];
        [dicts addObject:d];
    };
    NSMutableDictionary *min = [NSMutableDictionary dictionary];
    for (NSString *k in @[ @"CFBundleIdentifier", @"Path", @"ApplicationType" ]) {
        if (dict[k]) {
            min[k] = dict[k];
        }
    }
    add(@"minimal(bid,path,type)", min);
    NSMutableDictionary *minInfo = [info mutableCopy] ?: [NSMutableDictionary dictionary];
    [minInfo addEntriesFromDictionary:min];
    add(@"minimal+Info.plist", minInfo);
    NSMutableDictionary *fullInfo = [info mutableCopy] ?: [NSMutableDictionary dictionary];
    [fullInfo addEntriesFromDictionary:dict];
    add(@"full+Info.plist", fullInfo);
    NSArray *groups = @[ signer, flags, container, more ];
    NSArray *gnames = @[ @"no signer keys", @"no install flags", @"no container/env keys", @"no entitlements/plugins/deletable" ];
    for (NSUInteger i = 0; i < groups.count; i++) {
        NSMutableDictionary *d = [dict mutableCopy];
        [d removeObjectsForKeys:groups[i]];
        add(gnames[i], d);
        NSMutableDictionary *only = [min mutableCopy];
        for (NSString *k in groups[i]) {
            if (dict[k]) {
                only[k] = dict[k];
            }
        }
        add([@"minimal + only: " stringByAppendingString:gnames[i]], only);
    }
    for (NSUInteger i = 0; i < names.count; i++) {
        BOOL ok = NO;
        @try {
            ok = [ws registerApplicationDictionary:dicts[i]];
        } @catch (NSException *ex) {
            fprintf(stderr, "oneios-ipa: uicache: variant '%s' raised %s\n", [names[i] UTF8String], ex.description.UTF8String);
        }
        fprintf(stderr, "oneios-ipa: uicache: variant '%s' (%lu keys) -> %d\n", [names[i] UTF8String], (unsigned long)[dicts[i] count], ok);
        if (ok) {
            return YES;
        }
    }
    return NO;
}

// The register dictionary, one key per line (the bulky Entitlements and plug-ins as their key lists).
static void uc_log_dict(NSDictionary *dict) {
    for (NSString *key in [dict.allKeys sortedArrayUsingSelector:@selector(compare:)]) {
        id v = dict[key];
        NSString *text = [v isKindOfClass:[NSDictionary class]]
                             ? [NSString stringWithFormat:@"{%@}", [[(NSDictionary *)v allKeys] componentsJoinedByString:@", "]]
                             : [v description];
        fprintf(stderr, "oneios-ipa: uicache: dict %s = %s\n", key.UTF8String,
                [text stringByReplacingOccurrencesOfString:@"\n" withString:@" "].UTF8String);
    }
}

// TrollStore's constructGroupsContainersForEntitlements: one MCM shared-data container per application group and one
// system-data container per system group the app's entitlements name, as {group id: path}. Without them an app that
// declares groups (Feather's, most store apps) has no group container and fails at launch or at its first group read.
static NSDictionary *uc_group_containers(NSDictionary *ents) {
    NSMutableDictionary *out = [NSMutableDictionary dictionary];
    dlopen("/System/Library/PrivateFrameworks/MobileContainerManager.framework/MobileContainerManager", RTLD_LAZY | RTLD_GLOBAL);
    SEL make = NSSelectorFromString(@"containerWithIdentifier:createIfNecessary:existed:error:");
    NSArray *kinds = @[ @[ @"com.apple.security.application-groups", @"MCMSharedDataContainer" ],
                        @[ @"com.apple.security.system-groups", @"MCMSystemDataContainer" ] ];
    for (NSArray *kind in kinds) {
        NSArray *ids = [ents[kind[0]] isKindOfClass:[NSArray class]] ? ents[kind[0]] : nil;
        Class cls = NSClassFromString(kind[1]);
        if (!ids.count || !cls || ![(id)cls respondsToSelector:make]) {
            continue;
        }
        for (NSString *gid in ids) {
            if (![gid isKindOfClass:[NSString class]] || !gid.length) {
                continue;
            }
            NSError *error = nil;
            BOOL existed = NO;
            id (*send)(id, SEL, NSString *, BOOL, BOOL *, NSError **) = (id(*)(id, SEL, NSString *, BOOL, BOOL *, NSError **))objc_msgSend;
            id container = send((id)cls, make, gid, YES, &existed, &error);
            NSURL *url = [container respondsToSelector:NSSelectorFromString(@"url")]
                             ? ((NSURL * (*)(id, SEL))objc_msgSend)(container, NSSelectorFromString(@"url"))
                             : nil;
            if (url.path.length) {
                out[gid] = url.path;
            } else {
                fprintf(stderr, "oneios-ipa: uicache: group container %s (%s) refused: %s\n", gid.UTF8String, ((NSString *)kind[1]).UTF8String,
                        error ? error.description.UTF8String : "no container");
            }
        }
    }
    return out;
}

// Whether LaunchServices holds an installed record for the bundle id now. The register calls below do not return a clean
// BOOL on iOS 27, so this (not their answer) decides whether a registration took.
static BOOL uc_is_registered(NSString *bid) {
    Class proxyClass = NSClassFromString(@"LSApplicationProxy");
    SEL forId = NSSelectorFromString(@"applicationProxyForIdentifier:");
    SEL installed = NSSelectorFromString(@"isInstalled");
    if (!proxyClass || ![(id)proxyClass respondsToSelector:forId]) {
        return NO;
    }
    id proxy = ((id(*)(id, SEL, NSString *))objc_msgSend)((id)proxyClass, forId, bid);
    if (!proxy || ![proxy respondsToSelector:installed]) {
        return NO;
    }
    return ((BOOL(*)(id, SEL))objc_msgSend)(proxy, installed);
}

// A User app in a bundle container, registered the way installd does it.
//
// iOS 27's -[LSApplicationWorkspace registerApplicationDictionary:withObserverNotification:] (what uicache and TrollStore
// call) only logs and returns NO, so the dictionary calls in oneios_uicache_register_ex never register anything. Its
// successors take the same legacy dictionaries as an array, one per bundle (the app's, then each extension's), and say why
// they refuse: first installd's own call for an app in a bundle container, then the rebuild call with no request context.
// The order, the User type and the record shape were found in ios-hyper's installerd (melvincarroz/ios-hyper,
// components/installer/installerd.m); this code is our own.
static BOOL uc_register_user_records(id ws, NSDictionary *dict, NSDictionary *plugins, NSString *path, NSString *bid) {
    NSMutableDictionary *app = [dict mutableCopy];
    [app removeObjectForKey:@"_LSBundlePlugins"];
    app[@"ApplicationType"] = @"User";
    app[@"IsDeletable"] = @YES;
    app[@"BundleContainer"] = path.stringByDeletingLastPathComponent;
    NSMutableArray *records = [NSMutableArray arrayWithObject:app];
    for (NSDictionary *plugin in plugins.allValues) {
        NSMutableDictionary *record = [plugin mutableCopy];
        record[@"ApplicationType"] = @"PluginKitPlugin";
        [records addObject:record];
    }

    SEL contained = NSSelectorFromString(@"registerContainerizedApplicationWithInfoDictionaries:operationUUID:requestContext:saveObserver:registrationError:");
    if ([ws respondsToSelector:contained]) {
        @try {
            NSError *error = nil;
            uintptr_t (*send)(id, SEL, NSArray *, NSUUID *, id, id, NSError **) =
                (uintptr_t(*)(id, SEL, NSArray *, NSUUID *, id, id, NSError **))objc_msgSend;
            uintptr_t answer = send(ws, contained, records, [NSUUID UUID], nil, nil, &error);
            BOOL took = error == nil && uc_is_registered(bid);
            fprintf(stderr, "oneios-ipa: uicache: registerContainerizedApplicationWithInfoDictionaries (%lu record(s)) -> %lu error=%s, installed=%d\n",
                    (unsigned long)records.count, (unsigned long)answer, error ? error.description.UTF8String : "(nil)", took);
            if (took) {
                return YES;
            }
        } @catch (NSException *ex) {
            fprintf(stderr, "oneios-ipa: uicache: containerized registration raised %s\n", ex.description.UTF8String);
        }
    }
    SEL rebuild = NSSelectorFromString(@"registerApplicationForRebuildWithInfoDictionaries:requestContext:registrationError:");
    if ([ws respondsToSelector:rebuild]) {
        @try {
            NSError *error = nil;
            uintptr_t (*send)(id, SEL, NSArray *, id, NSError **) = (uintptr_t(*)(id, SEL, NSArray *, id, NSError **))objc_msgSend;
            uintptr_t answer = send(ws, rebuild, records, nil, &error);
            BOOL took = error == nil && uc_is_registered(bid);
            fprintf(stderr, "oneios-ipa: uicache: registerApplicationForRebuildWithInfoDictionaries (%lu record(s)) -> %lu error=%s, installed=%d\n",
                    (unsigned long)records.count, (unsigned long)answer, error ? error.description.UTF8String : "(nil)", took);
            if (took) {
                return YES;
            }
        } @catch (NSException *ex) {
            fprintf(stderr, "oneios-ipa: uicache: rebuild registration raised %s\n", ex.description.UTF8String);
        }
    }
    return NO;
}

int oneios_uicache_register_ex(const char *app_path,
                               const char *app_type,
                               const char *data_container,
                               char *err_buf,
                               size_t err_cap) {
    @autoreleasepool {
        if (!app_path || !app_path[0]) {
            uc_err(err_buf, err_cap, "no path");
            return -1;
        }
        NSString *path = [[NSString stringWithUTF8String:app_path] stringByStandardizingPath];
        NSDictionary *info = [NSDictionary dictionaryWithContentsOfFile:[path stringByAppendingPathComponent:@"Info.plist"]];
        NSString *bid = [info[@"CFBundleIdentifier"] isKindOfClass:[NSString class]] ? info[@"CFBundleIdentifier"] : nil;
        if (!bid.length) {
            uc_err(err_buf, err_cap, "%s: no CFBundleIdentifier in Info.plist", app_path);
            return -1;
        }

        // Trust first, so a signature check during registration or launch already finds the CDHashes.
        char terr[256] = {0};
        size_t added = 0;
        if (oneios_trust_scan_bundle(app_path, &added, terr, sizeof(terr)) != 0) {
            fprintf(stderr, "oneios-ipa: uicache: trust for %s not updated: %s\n", app_path, terr);
        }

        id<OneiOSUICacheWorkspace> ws = uc_workspace(err_buf, err_cap);
        if (!ws) {
            return -1;
        }
        NSMutableDictionary *dict = [NSMutableDictionary dictionary];
        BOOL user = app_type && strcmp(app_type, "User") == 0;
        NSString *data = (data_container && data_container[0]) ? [NSString stringWithUTF8String:data_container] : nil;
        dict[@"ApplicationType"] = user ? @"User" : @"System";
        dict[@"CFBundleIdentifier"] = bid;
        dict[@"CodeInfoIdentifier"] = bid;
        dict[@"Path"] = path;
        dict[@"IsDeletable"] = (user || [path hasPrefix:@"/private/var/containers/"] || [path hasPrefix:@"/var/containers/"]) ? @YES : @NO;
        dict[@"IsContainerized"] = data ? @YES : @NO;
        if (data) {
            dict[@"Container"] = data;
        }
        dict[@"IsAdHocSigned"] = @YES;
        dict[@"SignerOrganization"] = @"Apple Inc.";
        dict[@"SignerIdentity"] = @"Apple iPhone OS Application Signing";
        NSDictionary *ents = uc_entitlements(path, info);
        if (ents) {
            dict[@"Entitlements"] = ents;
            NSDictionary *groups = uc_group_containers(ents);
            if (groups.count) {
                dict[@"GroupContainers"] = groups;
                dict[@"HasGroupContainers"] = @YES;
            }
            if ([ents[@"com.apple.developer.team-identifier"] isKindOfClass:[NSString class]]) {
                dict[@"TeamIdentifier"] = ents[@"com.apple.developer.team-identifier"];
            }
        }
        dict[@"CompatibilityState"] = @0;
        dict[@"LSInstallType"] = @1;
        dict[@"HasMIDBasedSINF"] = @0;
        dict[@"MissingSINF"] = @0;
        dict[@"FamilyID"] = @0;
        dict[@"IsOnDemandInstallCapable"] = @0;
        dict[@"SignatureVersion"] = @132352;
        dict[@"EnvironmentVariables"] = data ? @{
            @"CFFIXED_USER_HOME" : data,
            @"HOME" : data,
            @"TMPDIR" : [data stringByAppendingPathComponent:@"tmp"],
        } : @{
            @"CFFIXED_USER_HOME" : @"/var/mobile",
            @"HOME" : @"/var/mobile",
            @"TMPDIR" : @"/var/tmp",
        };
        NSDictionary *plugins = uc_plugins(path);
        if (plugins.count) {
            dict[@"_LSBundlePlugins"] = plugins;
        }
        fprintf(stderr, "oneios-ipa: uicache: registering %s as %s (data container %s)\n", bid.UTF8String, user ? "User" : "System",
                data ? data.UTF8String : "none");
        uc_log_dict(dict);
        uc_log_own_entitlements();
        uc_log_record(bid, "before");
        uc_stamp("register calls start");
        if (user) {
            // First installd's own call, then the rebuild one (see uc_register_user_records).
            if (uc_register_user_records((id)ws, dict, plugins, path, bid)) {
                uc_stamp("register calls end");
                uc_log_record(bid, "after containerized registration");
                fprintf(stderr, "oneios-ipa: uicache: registered %s as a User app at %s (installd's call; %zu new trust hash(es))\n",
                        bid.UTF8String, app_path, added);
                return 0;
            }
            // A User app in a bundle container: LaunchServices reads the rest (container, type) from the path and the
            // container manager's metadata. registerApplicationDictionary: refuses these on this OS, with no reason.
            SEL byUrl = NSSelectorFromString(@"registerApplication:");
            if ([(id)ws respondsToSelector:byUrl]) {
                BOOL (*send)(id, SEL, NSURL *) = (BOOL(*)(id, SEL, NSURL *))objc_msgSend;
                if (send((id)ws, byUrl, [NSURL fileURLWithPath:path])) {
                    uc_log_record(bid, "after registerApplication:");
                    fprintf(stderr, "oneios-ipa: uicache: registered %s as a User app at %s (%zu new trust hash(es))\n",
                            bid.UTF8String, app_path, added);
                    return 0;
                }
                fprintf(stderr, "oneios-ipa: uicache: registerApplication: refused %s\n", bid.UTF8String);
            }
        }
        if (![ws registerApplicationDictionary:dict]) {
            // LaunchServices gives a BOOL and no reason: say which register calls this OS has, and try the others.
            unsigned int n = 0;
            Method *methods = class_copyMethodList([(id)ws class], &n);
            for (unsigned int i = 0; i < n; i++) {
                const char *name = sel_getName(method_getName(methods[i]));
                if (strstr(name, "egister") || strstr(name, "nstallApplication")) {
                    fprintf(stderr, "oneios-ipa: uicache: LSApplicationWorkspace has -%s\n", name);
                }
            }
            free(methods);
            BOOL took = NO;
            SEL withNote = NSSelectorFromString(@"registerApplicationDictionary:withObserverNotification:");
            if ([(id)ws respondsToSelector:withNote]) {
                BOOL (*send)(id, SEL, NSDictionary *, BOOL) = (BOOL(*)(id, SEL, NSDictionary *, BOOL))objc_msgSend;
                took = send((id)ws, withNote, dict, YES);
                fprintf(stderr, "oneios-ipa: uicache: registerApplicationDictionary:withObserverNotification: -> %d\n", took);
            }
            SEL byUrl = NSSelectorFromString(@"registerApplication:");
            if (!took && [(id)ws respondsToSelector:byUrl]) {
                BOOL (*send)(id, SEL, NSURL *) = (BOOL(*)(id, SEL, NSURL *))objc_msgSend;
                took = send((id)ws, byUrl, [NSURL fileURLWithPath:path]);
                fprintf(stderr, "oneios-ipa: uicache: registerApplication: -> %d\n", took);
            }
            if (!took && getenv("ONEIOS_IPA_LS_REBUILD")) {
                // Opt-in only: rebuild the system app records (TrollStore's refresh-all does this), then retry.
                void (*rebuild)(void) = (void (*)(void))dlsym(RTLD_DEFAULT, "_LSPrivateRebuildApplicationDatabasesForSystemApps");
                if (rebuild) {
                    rebuild();
                    took = [ws registerApplicationDictionary:dict];
                    fprintf(stderr, "oneios-ipa: uicache: after _LSPrivateRebuildApplicationDatabasesForSystemApps -> %d\n", took);
                }
            }
            if (!took) {
                took = uc_try_variants(ws, dict, info);
            }
            // lsd refuses every external register call here (all variants, even three keys, return NO), but it gathers
            // /Applications itself at boot and registers what it finds (OneiOS.app, Control Center). So a System app that
            // lives elsewhere (the jailbreak's Sileo) is linked into /Applications for the next boot's gather.
            if (!took && !user && ![path hasPrefix:@"/Applications/"] && ![path hasPrefix:@"/private/var/containers/"] &&
                ![path hasPrefix:@"/var/containers/"]) {
                NSString *link = [@"/Applications" stringByAppendingPathComponent:path.lastPathComponent];
                NSFileManager *fm = [NSFileManager defaultManager];
                NSString *dest = [fm destinationOfSymbolicLinkAtPath:link error:nil];
                BOOL isDir = NO;
                if (dest) {
                    // The 12-19 6:27 PM boot: lsd gathered /Applications (341 apps) and skipped this link (0 Sileo lines in the
                    // iOS log). Replace our own link with a real copy of the bundle.
                    NSError *rerr = nil;
                    BOOL gone = [dest isEqualToString:path] ? [fm removeItemAtPath:link error:&rerr] : NO;
                    fprintf(stderr, "oneios-ipa: uicache: old link %s -> %s: %s\n", link.UTF8String, dest.UTF8String, gone ? "removed" : "left");
                }
                if (![fm fileExistsAtPath:link isDirectory:&isDir] && [fm attributesOfItemAtPath:link error:nil] == nil) {
                    NSError *cerr = nil;
                    BOOL ok = [fm copyItemAtPath:path toPath:link error:&cerr];
                    fprintf(stderr, "oneios-ipa: uicache: copy %s -> %s: %s%s (next boot's gather registers it; delete lsd's csstore first)\n",
                            path.UTF8String, link.UTF8String, ok ? "created" : "failed ", ok ? "" : (cerr.description.UTF8String ?: "?"));
                } else {
                    fprintf(stderr, "oneios-ipa: uicache: %s exists and is not our link; left alone\n", link.UTF8String);
                }
            }
            // Diagnostics: the rebuild registration takes an NSError out-parameter, so a refusal can say why. Only after
            // the plain calls were refused; a failure here changes nothing (the app is unregistered either way).
            if (!took) {
                SEL rebuildSel = NSSelectorFromString(@"registerApplicationForRebuildWithInfoDictionaries:requestContext:registrationError:");
                if ([(id)ws respondsToSelector:rebuildSel]) {
                    @try {
                        NSError *rerr = nil;
                        BOOL (*send)(id, SEL, NSArray *, id, NSError **) = (BOOL(*)(id, SEL, NSArray *, id, NSError **))objc_msgSend;
                        BOOL ok = send((id)ws, rebuildSel, @[ dict ], nil, &rerr);
                        fprintf(stderr, "oneios-ipa: uicache: registerApplicationForRebuildWithInfoDictionaries -> %d error=%s\n", ok,
                                rerr ? rerr.description.UTF8String : "(nil)");
                        took = ok;
                    } @catch (NSException *ex) {
                        fprintf(stderr, "oneios-ipa: uicache: rebuild registration raised %s\n", ex.description.UTF8String);
                    }
                }
            }
            uc_stamp("register calls end");
            uc_log_record(bid, took ? "after, registered" : "after, refused");
            if (!took) {
                uc_err(err_buf, err_cap, "LaunchServices refused %s (%s)", bid.UTF8String, app_path);
                return -1;
            }
        }
        uc_log_record(bid, "after, registered");
        fprintf(stderr, "oneios-ipa: uicache: registered %s as a %s app at %s (%zu new trust hash(es))\n", bid.UTF8String,
                user ? "User" : "System", app_path, added);
        return 0;
    }
}

int oneios_uicache_register(const char *app_path, char *err_buf, size_t err_cap) {
    return oneios_uicache_register_ex(app_path, "System", NULL, err_buf, err_cap);
}

int oneios_uicache_unregister(const char *app_path, char *err_buf, size_t err_cap) {
    @autoreleasepool {
        if (!app_path || !app_path[0]) {
            uc_err(err_buf, err_cap, "no path");
            return -1;
        }
        id<OneiOSUICacheWorkspace> ws = uc_workspace(err_buf, err_cap);
        if (!ws) {
            return -1;
        }
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:app_path]];
        if (![ws respondsToSelector:@selector(unregisterApplication:)] || ![ws unregisterApplication:url]) {
            uc_err(err_buf, err_cap, "LaunchServices did not unregister %s", app_path);
            return -1;
        }
        return 0;
    }
}

int oneios_uicache_register_all(const char *dir, size_t *failed_out) {
    @autoreleasepool {
        if (failed_out) {
            *failed_out = 0;
        }
        NSString *root = [NSString stringWithUTF8String:(dir && dir[0]) ? dir : ONEIOS_JB_APPLICATIONS];
        NSArray<NSString *> *names = [[NSFileManager defaultManager] contentsOfDirectoryAtPath:root error:nil];
        if (!names) {
            return -1;
        }
        int registered = 0;
        for (NSString *name in [names sortedArrayUsingSelector:@selector(compare:)]) {
            if (![name.pathExtension isEqualToString:@"app"]) {
                continue;
            }
            char err[512] = {0};
            NSString *path = [root stringByAppendingPathComponent:name];
            if (oneios_uicache_register(path.fileSystemRepresentation, err, sizeof(err)) == 0) {
                registered++;
            } else {
                fprintf(stderr, "oneios-ipa: uicache: %s\n", err);
                if (failed_out) {
                    (*failed_out)++;
                }
            }
        }
        return registered;
    }
}
