// SPDX-License-Identifier: BSD-2-Clause-Patent
// Ported from brunostjohn/ios-on-switch-lmao (commit 9f681c3358, merged in 90764160f4).
// Store sign-in and download decision helpers ported from DenialOfGravity/ios-redfin
// (phone/store/sapd/libmescal.m), MIT License, Copyright (c) 2026 dipa-studio.
// https://github.com/DenialOfGravity/ios-redfin
// Pure C decision helpers shared by the OneiOS compatibility dylibs (OneiOSAppleID,
// OneiOSActivation, OneiOSLocation) and host-side C unit tests.
#pragma once

#include <stddef.h>
#include <stdlib.h>
#include <string.h>

#ifdef __cplusplus
extern "C" {
#endif

enum OneiOSAppleIDRole {
    kOneiOSAppleIDRoleNone = 0,
    kOneiOSAppleIDRoleKeychain = 1u << 0,
    kOneiOSAppleIDRoleBagShim = 1u << 1,
    kOneiOSAppleIDRoleFairPlay = 1u << 2,
    kOneiOSAppleIDRoleStore = 1u << 3,
};

enum OneiOSKeychainDowngradeAction {
    kOneiOSKeychainKeep = 0,
    kOneiOSKeychainStripAccessControlSetCku = 1,
    kOneiOSKeychainReplaceAkpuWithCku = 2,
};

static inline unsigned oneios_appleid_roles_for_process_c(const char *progname)
{
    if (!progname)
        return kOneiOSAppleIDRoleNone;
    // adid runs ADI/Anisette provisioning (a device-local keychain item, ADIProvisioning) after akd; without
    // the keychain downgrade it hits the same passcode-bound (akpu / kSecAttrAccessControl) write that made
    // akd fail. It carries only the keychain role (it is not a store daemon).
    if (!strcmp(progname, "akd") || !strcmp(progname, "adid"))
        return kOneiOSAppleIDRoleKeychain;
    // redfin's libmescal also injects into accountsd: the SSV signing and storefront
    // normalization run there alongside the keychain downgrade.
    if (!strcmp(progname, "accountsd"))
        return kOneiOSAppleIDRoleKeychain | kOneiOSAppleIDRoleStore;
    if (!strcmp(progname, "appstored") || !strcmp(progname, "itunesstored") || !strcmp(progname, "AppStore") ||
        !strcmp(progname, "amsaccountsd"))
        return kOneiOSAppleIDRoleBagShim | kOneiOSAppleIDRoleFairPlay | kOneiOSAppleIDRoleStore;
    return kOneiOSAppleIDRoleNone;
}

/*
 * Decide whether to hook -[AMSUserAgent _sharedComponentFairPlayDeviceType] -> nil.
 * Unlike a FairPlay-less port, OneiOS ships a real kernel FairPlayIOKit bridge (hosted 0118)
 * that serves Apple's real fairplayd.H2. Keep AMSUserAgent native whenever 0118 is present
 * unless explicitly overridden with ONEIOS_APPLEID_BYPASS_FAIRPLAY=1 (or =0 to force off).
 */
static inline int oneios_appleid_should_bypass_fairplay_agent_c(int kernel_has_fairplay_bridge,
                                                                const char *env_override)
{
    if (env_override) {
        if (!strcmp(env_override, "1"))
            return 1;
        if (!strcmp(env_override, "0"))
            return 0;
    }
    return kernel_has_fairplay_bridge ? 0 : 1;
}

static inline int oneios_appleid_keychain_action_c(int has_access_control, int accessible_is_akpu)
{
    if (has_access_control)
        return kOneiOSKeychainStripAccessControlSetCku;
    if (accessible_is_akpu)
        return kOneiOSKeychainReplaceAkpuWithCku;
    return kOneiOSKeychainKeep;
}

static inline int oneios_activation_is_target_process_c(const char *progname)
{
    return progname != NULL && strcmp(progname, "mobileactivationd") == 0;
}

static inline int oneios_activation_forced_answer_cstr(const char *key, int *value)
{
    if (!key || !value)
        return 0;
    if (!strcmp(key, "CertificateProductionStatus") || !strcmp(key, "EffectiveProductionStatusAp")) {
        *value = 0;
        return 1;
    }
    if (!strcmp(key, "CertificateSecurityMode") || !strcmp(key, "EffectiveSecurityModeSEP")) {
        *value = 1;
        return 1;
    }
    return 0;
}

static inline int oneios_location_is_target_process_c(const char *progname)
{
    return progname != NULL && strcmp(progname, "locationd") == 0;
}

/* --- Store sign-in and download decisions (from ios-redfin libmescal.m) --- */

/* True for the *.itunes.apple.com store endpoints (strict suffix, as in redfin: the bare
 * "itunes.apple.com" and foreign hosts do not count). */
static inline int oneios_store_host_is_itunes_c(const char *host)
{
    static const char kSuffix[] = ".itunes.apple.com";
    const size_t suffixLength = sizeof(kSuffix) - 1;
    size_t length;
    if (!host || (length = strlen(host)) <= suffixLength)
        return 0;
    return strcmp(host + length - suffixLength, kSuffix) == 0;
}

static inline char oneios_store_lower_char_c(char c)
{
    return (c >= 'A' && c <= 'Z') ? (char)(c - 'A' + 'a') : c;
}

static inline int oneios_store_name_equals_case_insensitive_c(const char *a, const char *b)
{
    if (!a || !b)
        return 0;
    while (*a && *b) {
        if (oneios_store_lower_char_c(*a) != oneios_store_lower_char_c(*b))
            return 0;
        ++a;
        ++b;
    }
    return *a == '\0' && *b == '\0';
}

static inline int oneios_store_header_is_store_front_c(const char *header_name)
{
    return oneios_store_name_equals_case_insensitive_c(header_name, "x-set-apple-store-front");
}

/* Storefront suffix normalization (,32 -> ,29): redfin's fix for the macOS/iOS storefront
 * ping-pong bag-invalidation loop after MZAuth. */
static inline int oneios_store_storefront_needs_normalization_c(const char *storefront)
{
    return storefront != NULL && strstr(storefront, ",32") != NULL;
}

/* OS version triple for the externalVersionId compatibility search (redfin's os_ver_t). */
typedef struct {
    long major;
    long minor;
    long patch;
} oneios_os_version_t;

/* Parses "16.7.16" (two optional parts). Fails (returns 0) when there is no leading major. */
static inline int oneios_os_version_parse_c(const char *string, oneios_os_version_t *out)
{
    char *end = NULL;
    long major, minor = 0, patch = 0;
    if (!string || !out || string[0] == '\0')
        return 0;
    major = strtol(string, &end, 10);
    if (end && *end == '.') {
        minor = strtol(end + 1, &end, 10);
        if (end && *end == '.')
            patch = strtol(end + 1, &end, 10);
    }
    out->major = major;
    out->minor = minor;
    out->patch = patch;
    return major > 0;
}

static inline int oneios_os_version_compare_c(oneios_os_version_t a, oneios_os_version_t b)
{
    if (a.major != b.major)
        return a.major < b.major ? -1 : 1;
    if (a.minor != b.minor)
        return a.minor < b.minor ? -1 : 1;
    if (a.patch != b.patch)
        return a.patch < b.patch ? -1 : 1;
    return 0;
}

/* An unreadable MinimumOSVersion counts as compatible: never interfere (redfin's contract). */
static inline int oneios_os_version_is_compatible_c(const char *minimum_os_version, oneios_os_version_t device)
{
    oneios_os_version_t required = {0, 0, 0};
    if (!oneios_os_version_parse_c(minimum_os_version, &required))
        return 1;
    return oneios_os_version_compare_c(required, device) <= 0;
}

/* Transient volumeStoreDownloadProduct failure: retried with a short bounded backoff. */
static inline int oneios_store_failure_type_is_transient_c(const char *failure_type)
{
    return failure_type != NULL && strcmp(failure_type, "5002") == 0;
}

/* STDRDL buyProduct -> MZFinance.woa/wa/volumeStoreDownloadProduct: redfin rewrites only when
 * the purchase body carries both salableAdamId and guid (and no unprovisioned fairplayd.H2
 * kbsync is asked for). */
static inline int oneios_store_should_rewrite_stdrdl_c(const char *path, const char *pricing_parameters,
                                                       const char *adam_id, const char *guid)
{
    if (!path || !strstr(path, "buyProduct"))
        return 0;
    if (!pricing_parameters || strcmp(pricing_parameters, "STDRDL") != 0)
        return 0;
    return adam_id && adam_id[0] != '\0' && guid && guid[0] != '\0';
}

/* One-tap STDQ: the purchase answered status=0 with no dialog, no failure and an empty
 * songList; pricing parameters empty (or STDQ) means the free app itself, so the download is
 * auto-issued (redfin's Case A). */
static inline int oneios_store_should_auto_download_stdq_c(int is_iap, int status_is_zero, int has_dialog,
                                                           int has_failure_type, int has_valid_song_list,
                                                           const char *pricing_parameters)
{
    if (is_iap || !status_is_zero || has_dialog || has_failure_type || has_valid_song_list)
        return 0;
    return pricing_parameters == NULL || pricing_parameters[0] == '\0' || strcmp(pricing_parameters, "STDQ") == 0;
}

/* Opt-in download path gate (ONEIOS_STORE_DOWNLOAD=1). */
static inline int oneios_store_download_enabled_c(const char *env)
{
    return env != NULL && strcmp(env, "1") == 0;
}

/* Classify whether an AMSURLProtocolHandler response path belongs to buyProduct or
 * volumeStoreDownloadProduct (shared by the sync and async decodeMutableData hooks). */
static inline int oneios_store_classify_download_path_c(const char *path, int *is_buy_out, int *is_volume_out)
{
    int is_buy = (path != NULL && strstr(path, "buyProduct") != NULL) ? 1 : 0;
    int is_volume = (path != NULL && strstr(path, "volumeStoreDownloadProduct") != NULL) ? 1 : 0;
    if (is_buy_out)
        *is_buy_out = is_buy;
    if (is_volume_out)
        *is_volume_out = is_volume;
    return (is_buy || is_volume) ? 1 : 0;
}

/* --- Objective-C method type encodings: "is this the ABI the hook was written for?" --- */

/* BOOL: `B` (the modern bool) or `c` (char, what older frameworks declare). */
static inline int oneios_type_is_bool_c(const char *type)
{
    return type != NULL && (!strcmp(type, "B") || !strcmp(type, "c"));
}

/* Every integer encoding Apple's frameworks use for a count, an index, an id or a flag: char, short, int,
 * long and long long, signed and unsigned (`c C s S i I l L q Q`). A hook that expects "INT" has to accept
 * the width the framework really declares: AMSURLSession's signpostID is `I` on iOS 27.2.1 (24B156) where
 * it is `Q` on the builds the shim was written against, and matching the width alone made the whole
 * AMSURLSession hook fail with "Unexpected ABI" on a 24B156 boot. */
static inline int oneios_type_is_integer_c(const char *type)
{
    return type != NULL && type[0] != '\0' && type[1] == '\0' && strchr("cCsSiIlLqQ", type[0]) != NULL;
}

/* Does a method's argument or return type `actual` satisfy what a hook expects (`expected`)?
 *   "BOOL"  any bool encoding (above);
 *   "INT"   any integer encoding (above);
 *   "@"     an object: `@`, or a block `@?`. A completion handler is declared `@?`, and a hook that takes
 *           an `id` parameter passes the block through unchanged, so both are the same hook;
 *   else    the encoding itself, byte for byte (`:` for a selector, `^@` for an `NSError **`, `v`, `d`, `q`).
 * A NULL `actual` (the runtime gave no type) never matches. */
static inline int oneios_type_matches_c(const char *expected, const char *actual)
{
    if (expected == NULL || actual == NULL)
        return 0;
    if (!strcmp(expected, "BOOL"))
        return oneios_type_is_bool_c(actual);
    if (!strcmp(expected, "INT"))
        return oneios_type_is_integer_c(actual);
    if (!strcmp(expected, "@"))
        return !strcmp(actual, "@") || !strcmp(actual, "@?");
    return !strcmp(expected, actual);
}

/* Parse the next simplified type token from an Objective-C or Swift extended method type encoding
 * (e.g. `v48@0:8@"NSData"16@"<AMSBagProtocol>"24@"NSString"32@?<v@?@"NSData"@"NSError">40`).
 * Apple's libobjc `method_getNumberOfArguments()` miscounts Swift extended `@"..."` / `@?<...>`
 * encodings (reporting 51 args on iOS 27.2.1's `AMSMescalFairplaySession`), so we walk the raw
 * encoding directly, stripping stack offsets, qualifiers, quoted class names, and block signatures. */
static inline int oneios_next_objc_type_c(const char **cursor, char *out, size_t out_size)
{
    if (!cursor || !*cursor || !out || out_size < 4)
        return 0;
    const char *p = *cursor;
    while (*p) {
        if ((*p >= '0' && *p <= '9') || *p == 'r' || *p == 'n' || *p == 'N' || *p == 'o' || *p == 'O' || *p == 'R' ||
            *p == 'V') {
            ++p;
            continue;
        }
        break;
    }
    if (*p == '\0') {
        *cursor = p;
        return 0;
    }
    size_t n = 0;
    if (*p == '^') {
        out[n++] = *p++;
        if (*p == '@') {
            out[n++] = *p++;
            if (*p == '?') {
                out[n++] = *p++;
                if (*p == '<') {
                    int depth = 0;
                    int in_quote = 0;
                    while (*p) {
                        if (*p == '"')
                            in_quote = !in_quote;
                        else if (!in_quote && *p == '<')
                            ++depth;
                        else if (!in_quote && *p == '>') {
                            --depth;
                            ++p;
                            if (depth == 0)
                                break;
                            continue;
                        }
                        ++p;
                    }
                }
            } else if (*p == '"') {
                ++p;
                while (*p && *p != '"')
                    ++p;
                if (*p == '"')
                    ++p;
            }
        } else if (*p && n + 1 < out_size) {
            out[n++] = *p++;
        }
    } else if (*p == '@') {
        out[n++] = *p++;
        if (*p == '?') {
            out[n++] = *p++;
            if (*p == '<') {
                int depth = 0;
                int in_quote = 0;
                while (*p) {
                    if (*p == '"')
                        in_quote = !in_quote;
                    else if (!in_quote && *p == '<')
                        ++depth;
                    else if (!in_quote && *p == '>') {
                        --depth;
                        ++p;
                        if (depth == 0)
                            break;
                        continue;
                    }
                    ++p;
                }
            }
        } else if (*p == '"') {
            ++p;
            while (*p && *p != '"')
                ++p;
            if (*p == '"')
                ++p;
        }
    } else if (*p == '{' || *p == '(' || *p == '[') {
        char open = *p;
        char close = (open == '{') ? '}' : (open == '(') ? ')' : ']';
        int depth = 0;
        while (*p) {
            if (n + 1 < out_size)
                out[n++] = *p;
            if (*p == open)
                ++depth;
            else if (*p == close) {
                --depth;
                ++p;
                if (depth == 0)
                    break;
                continue;
            }
            ++p;
        }
    } else {
        out[n++] = *p++;
    }
    out[n] = '\0';
    while (*p >= '0' && *p <= '9')
        ++p;
    *cursor = p;
    return 1;
}

static inline int oneios_method_encoding_matches_c(const char *encoding, const char *expectedRet,
                                                   const char *const *expectedArgs, unsigned argCount)
{
    if (!encoding || !expectedRet)
        return 0;
    const char *p = encoding;
    char token[32];
    if (!oneios_next_objc_type_c(&p, token, sizeof token))
        return 0;
    if (!oneios_type_matches_c(expectedRet, token))
        return 0;
    for (unsigned i = 0; i < argCount; ++i) {
        if (!oneios_next_objc_type_c(&p, token, sizeof token))
            return 0;
        if (!oneios_type_matches_c(expectedArgs[i], token))
            return 0;
    }
    /* Must have no extra arguments beyond argCount. */
    if (oneios_next_objc_type_c(&p, token, sizeof token))
        return 0;
    return 1;
}

#ifdef __cplusplus
}
#endif