// SPDX-License-Identifier: BSD-2-Clause-Patent
// OneiOS in-process FairPlay Streaming bridge for stock iOS Music.app.
// Ported from UniXNU/scripts/music-bridge/MusicBridge.mm and adapted for iOS
// MediaPlaybackCore (MPCModelGenericAVItem / MPAVItem) + sapd's native AArch64
// corefp-helper (`POST http://127.0.0.1:8099/corefp/rpc`).
//
// Replaces FairPlay-encrypted catalog/radio HLS AVURLAssets with local DRM-free
// silent WAV assets of matching duration so native queue, lyrics, scrubber, and
// Now Playing clocks run natively while MusicFairPlayController fetches the HLS
// stream, exchanges SPC->CKC via iTunesCloud ICSecureKeyDeliveryRequest, decrypts
// fMP4 audio sample batches via sapd's Android libCoreLSKD.so/libstoreapi.so
// helper, and outputs clear AAC/ALAC via AVSampleBufferAudioRenderer.

#import <AVFoundation/AVFoundation.h>
#import <CoreFoundation/CoreFoundation.h>
#import <CoreMedia/CoreMedia.h>
#import <Foundation/Foundation.h>
#import <dispatch/dispatch.h>
#import <objc/message.h>
#import <objc/runtime.h>

#include "MusicFairPlayController.hpp"

#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <os/lock.h>
#include <os/log.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#include <algorithm>
#include <atomic>
#include <string>
#include <vector>

@interface OneiOSBridgedTrackMeta : NSObject
@property (nonatomic, copy) NSString *hlsUrl;
@property (nonatomic, copy) NSString *certUrl;
@property (nonatomic, copy) NSString *ksmUrl;
@property (nonatomic, strong) id storeRequestContext;
@property (nonatomic, assign) int64_t keyServerProtocolType;
@property (nonatomic, assign) int64_t keyServerAdamID;
@property (nonatomic, assign) int64_t secondaryAdamID;
@end

@implementation OneiOSBridgedTrackMeta
- (instancetype)init {
    self = [super init];
    if (self) {
        _keyServerProtocolType = -1;
    }
    return self;
}
@end

namespace {

const void *kBridgedAdamIDKey = &kBridgedAdamIDKey;
const void *kBridgedDurationKey = &kBridgedDurationKey;
const void *kBridgedTrackMetaKey = &kBridgedTrackMetaKey;

thread_local __unsafe_unretained id tl_loadingMPAVItem = nil;
thread_local int tl_creatingSilentAsset = 0;
thread_local int tl_internalSeekDepth = 0;

struct UnfairLockGuard {
    os_unfair_lock *lk;
    explicit UnfairLockGuard(os_unfair_lock &l) : lk(&l) { os_unfair_lock_lock(lk); }
    ~UnfairLockGuard() { os_unfair_lock_unlock(lk); }
};

os_log_t bridgeLog() {
    static os_log_t log = os_log_create("org.oneios.music-bridge", "bridge");
    return log;
}

os_unfair_lock g_lock = OS_UNFAIR_LOCK_INIT;
os_unfair_lock g_fpInitLock = OS_UNFAIR_LOCK_INIT;
std::atomic<unixnu::music::MusicFairPlayController *> g_fpPtr{nullptr};
std::atomic<bool> g_terminating{false};

int64_t g_activeAdamID = 0;
std::string g_activeHlsUrl;
float g_desiredVolume = 1.0f;
bool g_lastSentPlaying = false;
bool g_hasSentPlayState = false;

struct WeakState {
    __weak AVPlayerItem *activePlayerItem = nil;
    __weak AVPlayer *observedPlayer = nil;
};

WeakState &weakStateLocked() {
    static WeakState *s = new WeakState();
    return *s;
}

id invokeObjSelector(id obj, SEL sel) {
    if (!obj || !sel || ![obj respondsToSelector:sel]) {
        return nil;
    }
    return reinterpret_cast<id (*)(id, SEL)>(objc_msgSend)(obj, sel);
}

int64_t invokeInt64Selector(id obj, SEL sel) {
    if (!obj || !sel || ![obj respondsToSelector:sel]) {
        return 0;
    }
    Method m = class_getInstanceMethod(object_getClass(obj), sel);
    if (!m) {
        return 0;
    }
    char retType[16] = {};
    method_getReturnType(m, retType, sizeof(retType));
    if (retType[0] == '@') {
        id v = reinterpret_cast<id (*)(id, SEL)>(objc_msgSend)(obj, sel);
        if ([v isKindOfClass:[NSNumber class]]) {
            return static_cast<NSNumber *>(v).longLongValue;
        }
        if ([v isKindOfClass:[NSString class]]) {
            const char *s = static_cast<NSString *>(v).UTF8String;
            return s ? atoll(s) : 0;
        }
        return 0;
    }
    if (retType[0] == 'q' || retType[0] == 'Q' || retType[0] == 'l' || retType[0] == 'L' ||
        retType[0] == 'i' || retType[0] == 'I') {
        return reinterpret_cast<int64_t (*)(id, SEL)>(objc_msgSend)(obj, sel);
    }
    return 0;
}

double invokeDoubleSelector(id obj, SEL sel) {
    if (!obj || !sel || ![obj respondsToSelector:sel]) {
        return 0.0;
    }
    Method m = class_getInstanceMethod(object_getClass(obj), sel);
    if (!m) {
        return 0.0;
    }
    char retType[16] = {};
    method_getReturnType(m, retType, sizeof(retType));
    if (retType[0] == 'd') {
        return reinterpret_cast<double (*)(id, SEL)>(objc_msgSend)(obj, sel);
    }
    if (retType[0] == 'f') {
        return static_cast<double>(reinterpret_cast<float (*)(id, SEL)>(objc_msgSend)(obj, sel));
    }
    return 0.0;
}

id safeReadObjIvar(id obj, const char *ivarName) {
    if (!obj || !ivarName) {
        return nil;
    }
    Ivar iv = class_getInstanceVariable(object_getClass(obj), ivarName);
    if (!iv) {
        return nil;
    }
    const char *enc = ivar_getTypeEncoding(iv);
    if (!enc || enc[0] != '@') {
        return nil;
    }
    return object_getIvar(obj, iv);
}

std::string nsToStd(NSString *s) {
    if (!s || s.length == 0) {
        return "";
    }
    const char *u = s.UTF8String;
    return u ? std::string(u) : std::string();
}

NSURL *ensureSilentWavForDuration(double durationSec) {
    int sec = static_cast<int>(ceil(std::clamp(durationSec, 10.0, 7200.0)));
    NSString *dir = [NSTemporaryDirectory() stringByAppendingPathComponent:@"oneios-music-bridge"];
    [[NSFileManager defaultManager] createDirectoryAtPath:dir withIntermediateDirectories:YES attributes:nil error:nil];
    NSString *path = [dir stringByAppendingPathComponent:[NSString stringWithFormat:@"silent_%ds.wav", sec]];
    if ([[NSFileManager defaultManager] fileExistsAtPath:path]) {
        return [NSURL fileURLWithPath:path];
    }
    // 8 kHz mono 8-bit unsigned PCM (0x80 = silence): 8 KB/s, tiny and instant to write.
    uint32_t sampleRate = 8000;
    uint16_t channels = 1;
    uint16_t bitsPerSample = 8;
    uint32_t dataBytes = static_cast<uint32_t>(sec) * sampleRate * channels * (bitsPerSample / 8);
    uint32_t chunkSize = 36 + dataBytes;
    uint32_t byteRate = sampleRate * channels * (bitsPerSample / 8);
    uint16_t blockAlign = channels * (bitsPerSample / 8);

    uint8_t hdr[44];
    memcpy(hdr + 0, "RIFF", 4);
    memcpy(hdr + 4, &chunkSize, 4);
    memcpy(hdr + 8, "WAVE", 4);
    memcpy(hdr + 12, "fmt ", 4);
    uint32_t sub1 = 16;
    uint16_t audioFmt = 1;
    memcpy(hdr + 16, &sub1, 4);
    memcpy(hdr + 20, &audioFmt, 2);
    memcpy(hdr + 22, &channels, 2);
    memcpy(hdr + 24, &sampleRate, 4);
    memcpy(hdr + 28, &byteRate, 4);
    memcpy(hdr + 32, &blockAlign, 2);
    memcpy(hdr + 34, &bitsPerSample, 2);
    memcpy(hdr + 36, "data", 4);
    memcpy(hdr + 40, &dataBytes, 4);

    NSString *tmpPath = [path stringByAppendingFormat:@".tmp.%u", arc4random()];
    int fd = open(tmpPath.fileSystemRepresentation, O_CREAT | O_WRONLY | O_TRUNC, 0644);
    if (fd < 0) {
        return nil;
    }
    bool ok = (write(fd, hdr, sizeof(hdr)) == static_cast<ssize_t>(sizeof(hdr)));
    std::vector<uint8_t> zeros(65536, 0x80);
    uint32_t rem = dataBytes;
    while (ok && rem > 0) {
        size_t n = std::min<size_t>(rem, zeros.size());
        ssize_t w = write(fd, zeros.data(), n);
        if (w <= 0) {
            ok = false;
            break;
        }
        rem -= static_cast<uint32_t>(w);
    }
    close(fd);
    if (!ok) {
        unlink(tmpPath.fileSystemRepresentation);
        return nil;
    }
    if (rename(tmpPath.fileSystemRepresentation, path.fileSystemRepresentation) != 0) {
        unlink(tmpPath.fileSystemRepresentation);
        if (![[NSFileManager defaultManager] fileExistsAtPath:path]) {
            return nil;
        }
    }
    return [NSURL fileURLWithPath:path];
}

unixnu::music::MusicFairPlayController *getOrCreateFairPlayController() {
    if (auto *p = g_fpPtr.load(std::memory_order_acquire)) {
        return p;
    }
    UnfairLockGuard guard(g_fpInitLock);
    if (auto *p = g_fpPtr.load(std::memory_order_relaxed)) {
        return p;
    }
    unixnu::music::FairPlayConfig cfg;
    if (const char *envUrl = getenv("ONEIOS_COREFP_URL"); envUrl && envUrl[0] != '\0') {
        cfg.corefpSocketPath = envUrl;
    } else {
        cfg.corefpSocketPath = "http://127.0.0.1:8099/corefp/rpc";
    }
    NSString *logFile = [NSTemporaryDirectory() stringByAppendingPathComponent:@"oneios-music-bridge.log"];
    cfg.logPath = nsToStd(logFile);
    auto *ctrl = new unixnu::music::MusicFairPlayController(cfg);
    ctrl->setAppFinishedLaunching(true);
    ctrl->warmup();
    g_fpPtr.store(ctrl, std::memory_order_release);
    os_log(bridgeLog(), "OneiOS MusicBridge: started MusicFairPlayController (endpoint=%{public}s)",
           cfg.corefpSocketPath.c_str());
    return ctrl;
}

bool isAppleMusicHlsUrl(NSURL *url) {
    if (!url || url.isFileURL) {
        return false;
    }
    NSString *scheme = url.scheme.lowercaseString;
    if (![scheme isEqualToString:@"https"] && ![scheme isEqualToString:@"http"]) {
        return false;
    }
    NSString *host = url.host.lowercaseString ?: @"";
    NSString *path = url.path.lowercaseString ?: @"";
    NSString *abs = url.absoluteString.lowercaseString ?: @"";
    if ([path hasSuffix:@".m3u8"] || [abs containsString:@".m3u8"]) {
        if ([host containsString:@"apple.com"] || [host containsString:@"mzstatic.com"] ||
            [host containsString:@"itunes"] || [host containsString:@"aod"] ||
            [host containsString:@"mvod"]) {
            return true;
        }
    }
    return false;
}

int64_t resolveAdamIDFromItem(id item) {
    if (!item) {
        return 0;
    }
    int64_t idVal = invokeInt64Selector(item, sel_registerName("storeSubscriptionAdamID"));
    if (idVal <= 0) {
        idVal = invokeInt64Selector(item, sel_registerName("storeItemInt64ID"));
    }
    if (idVal <= 0) {
        idVal = invokeInt64Selector(item, sel_registerName("storeAdamID"));
    }
    return idVal;
}

void populateMetaFromItem(id item, OneiOSBridgedTrackMeta *meta) {
    if (!item || !meta) {
        return;
    }
    int64_t itemID = invokeInt64Selector(item, sel_registerName("storeItemInt64ID"));
    int64_t subID = invokeInt64Selector(item, sel_registerName("storeSubscriptionAdamID"));
    if (itemID > 0 && subID > 0 && itemID != subID) {
        meta.secondaryAdamID = itemID;
    }
    id ctx = safeReadObjIvar(item, "_storeRequestContext");
    if (!ctx) {
        ctx = invokeObjSelector(item, sel_registerName("storeRequestContext"));
    }
    if (ctx) {
        meta.storeRequestContext = ctx;
    }
    // Check ICStoreHLSAssetInfo if available on item or _storeAsset.
    id hlsInfo = invokeObjSelector(item, sel_registerName("hlsAssetInfo"));
    if (!hlsInfo) {
        id storeAsset = safeReadObjIvar(item, "_storeAsset");
        if (storeAsset) {
            hlsInfo = invokeObjSelector(storeAsset, sel_registerName("hlsAssetInfo"));
        }
    }
    if (hlsInfo) {
        NSURL *cert = invokeObjSelector(hlsInfo, sel_registerName("keyCertificateURL"));
        if ([cert isKindOfClass:[NSURL class]] && cert.absoluteString.length > 0) {
            meta.certUrl = cert.absoluteString;
        }
        NSURL *ksm = invokeObjSelector(hlsInfo, sel_registerName("keyServerURL"));
        if ([ksm isKindOfClass:[NSURL class]] && ksm.absoluteString.length > 0) {
            meta.ksmUrl = ksm.absoluteString;
        }
        int64_t ksId = invokeInt64Selector(hlsInfo, sel_registerName("keyServerAdamID"));
        if (ksId > 0) {
            meta.keyServerAdamID = ksId;
        }
        int64_t proto = invokeInt64Selector(hlsInfo, sel_registerName("keyServerProtocolType"));
        if (proto >= 0) {
            meta.keyServerProtocolType = proto;
        }
    }
}

void activateBridgedPlayerItem(AVPlayerItem *pi, bool wantPlay) {
    if (!pi) {
        return;
    }
    OneiOSBridgedTrackMeta *meta = objc_getAssociatedObject(pi, kBridgedTrackMetaKey);
    if (!meta || meta.hlsUrl.length == 0) {
        return;
    }
    NSNumber *adamNum = objc_getAssociatedObject(pi, kBridgedAdamIDKey);
    NSNumber *durNum = objc_getAssociatedObject(pi, kBridgedDurationKey);
    int64_t adamID = adamNum ? adamNum.longLongValue : 0;
    double dur = durNum ? durNum.doubleValue : 240.0;
    std::string hls = nsToStd(meta.hlsUrl);

    double startSec = CMTimeGetSeconds(pi.currentTime);
    if (!isfinite(startSec) || startSec < 0.0) {
        startSec = 0.0;
    }
    float vol = 1.0f;
    {
        UnfairLockGuard guard(g_lock);
        if (weakStateLocked().activePlayerItem == pi && g_activeHlsUrl == hls && g_hasSentPlayState) {
            if (g_lastSentPlaying != wantPlay) {
                g_lastSentPlaying = wantPlay;
                if (auto *fp = getOrCreateFairPlayController()) {
                    if (wantPlay) fp->play();
                    else fp->pause();
                }
            }
            return;
        }
        weakStateLocked().activePlayerItem = pi;
        g_activeAdamID = adamID;
        g_activeHlsUrl = hls;
        g_lastSentPlaying = wantPlay;
        g_hasSentPlayState = true;
        vol = g_desiredVolume;
    }

    unixnu::music::FairPlayTrackRequest req;
    req.adamId = adamID > 0 ? std::to_string(adamID) : "0";
    if (meta.keyServerAdamID > 0) {
        req.keyServerAdamId = std::to_string(meta.keyServerAdamID);
    }
    if (meta.secondaryAdamID > 0) {
        req.secondaryAdamId = std::to_string(meta.secondaryAdamID);
    }
    req.hlsUrl = hls;
    req.certUrl = nsToStd(meta.certUrl);
    req.ksmUrl = nsToStd(meta.ksmUrl);
    req.keyServerProtocolType = meta.keyServerProtocolType;
    req.durationSec = dur;
    req.startTimeSec = startSec;
    req.play = wantPlay;
    req.volume = static_cast<double>(vol);
    req.storeRequestContext = meta.storeRequestContext;

    os_log(bridgeLog(), "OneiOS MusicBridge: activating FairPlay track adam=%lld dur=%.1fs play=%d hls=%{public}s",
           static_cast<long long>(adamID), dur, wantPlay ? 1 : 0, hls.c_str());
    if (auto *fp = getOrCreateFairPlayController()) {
        fp->loadPlay(req);
    }
}

void notifyPlayerRate(AVPlayer *player, float newRate) {
    if (!player) {
        return;
    }
    AVPlayerItem *cur = player.currentItem;
    if (!cur) {
        return;
    }
    OneiOSBridgedTrackMeta *meta = objc_getAssociatedObject(cur, kBridgedTrackMetaKey);
    if (!meta || meta.hlsUrl.length == 0) {
        return;
    }
    {
        UnfairLockGuard guard(g_lock);
        weakStateLocked().observedPlayer = player;
    }
    bool wantPlay = (newRate > 0.01f);
    activateBridgedPlayerItem(cur, wantPlay);
}

// --- Method hooks -----------------------------------------------------------

using IMP_Void = void (*)(id, SEL);
using IMP_Obj1 = void (*)(id, SEL, id);
using IMP_UrlAssetCls = id (*)(id, SEL, NSURL *, NSDictionary *);
using IMP_UrlAssetInit = id (*)(id, SEL, NSURL *, NSDictionary *);
using IMP_PlayerItemInit = id (*)(id, SEL, AVAsset *, NSArray<NSString *> *);
using IMP_Seek = void (*)(id, SEL, CMTime, CMTime, CMTime, void (^)(BOOL));
using IMP_Float = void (*)(id, SEL, float);
using IMP_ReplaceItem = void (*)(id, SEL, AVPlayerItem *);

IMP_Obj1 g_orig_MPC_loadWithTask = nullptr;
IMP_Void g_orig_MP_loadAsset = nullptr;
IMP_Void g_orig_MP_didBecomeActive = nullptr;
IMP_Void g_orig_MP_didResignActive = nullptr;
IMP_UrlAssetCls g_orig_AVURLAsset_class = nullptr;
IMP_UrlAssetInit g_orig_AVURLAsset_init = nullptr;
IMP_Obj1 g_orig_CKS_addRecipient = nullptr;
IMP_PlayerItemInit g_orig_AVPlayerItem_init = nullptr;
IMP_Seek g_orig_AVPlayerItem_seek = nullptr;
IMP_Float g_orig_AVPlayer_setRate = nullptr;
IMP_Void g_orig_AVPlayer_play = nullptr;
IMP_Void g_orig_AVPlayer_pause = nullptr;
IMP_Float g_orig_AVPlayer_setVolume = nullptr;
IMP_ReplaceItem g_orig_AVPlayer_replaceCurrentItem = nullptr;
IMP_ReplaceItem g_orig_AVQueuePlayer_replaceCurrentItem = nullptr;
IMP_Void g_orig_AVQueuePlayer_advanceToNextItem = nullptr;
IMP_Void g_orig_AVQueuePlayer_removeAllItems = nullptr;
IMP_Float g_orig_MPC_setRelVol = nullptr;

void swz_MPC_loadWithTask(id self, SEL _cmd, id task) {
    id prev = tl_loadingMPAVItem;
    tl_loadingMPAVItem = self;
    g_orig_MPC_loadWithTask(self, _cmd, task);
    tl_loadingMPAVItem = prev;
}

void swz_MP_loadAsset(id self, SEL _cmd) {
    id prev = tl_loadingMPAVItem;
    tl_loadingMPAVItem = self;
    g_orig_MP_loadAsset(self, _cmd);
    tl_loadingMPAVItem = prev;
}

void swz_MP_didBecomeActive(id self, SEL _cmd) {
    g_orig_MP_didBecomeActive(self, _cmd);
    AVPlayerItem *pi = invokeObjSelector(self, sel_registerName("playerItem"));
    if (pi && objc_getAssociatedObject(pi, kBridgedTrackMetaKey)) {
        activateBridgedPlayerItem(pi, true);
    }
}

void swz_MP_didResignActive(id self, SEL _cmd) {
    g_orig_MP_didResignActive(self, _cmd);
    AVPlayerItem *pi = invokeObjSelector(self, sel_registerName("playerItem"));
    if (pi) {
        UnfairLockGuard guard(g_lock);
        if (weakStateLocked().activePlayerItem == pi && g_lastSentPlaying) {
            g_lastSentPlaying = false;
            if (auto *fp = g_fpPtr.load(std::memory_order_acquire)) {
                fp->pause();
            }
        }
    }
}

id interceptHlsAssetUrl(NSURL *url, id (^createSilent)(NSURL *silentURL)) {
    if (tl_creatingSilentAsset > 0 || !isAppleMusicHlsUrl(url)) {
        return nil;
    }
    id item = tl_loadingMPAVItem;
    int64_t adamID = resolveAdamIDFromItem(item);
    double dur = item ? invokeDoubleSelector(item, sel_registerName("durationFromExternalMetadata")) : 0.0;
    if (dur <= 0.5) {
        dur = 240.0;
    }
    NSURL *silentURL = ensureSilentWavForDuration(dur + 1.0);
    if (!silentURL) {
        return nil;
    }
    OneiOSBridgedTrackMeta *meta = [[OneiOSBridgedTrackMeta alloc] init];
    meta.hlsUrl = url.absoluteString;
    populateMetaFromItem(item, meta);

    ++tl_creatingSilentAsset;
    id silentAsset = createSilent(silentURL);
    --tl_creatingSilentAsset;
    if (!silentAsset) {
        return nil;
    }
    objc_setAssociatedObject(silentAsset, kBridgedTrackMetaKey, meta, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    objc_setAssociatedObject(silentAsset, kBridgedAdamIDKey, @(adamID), OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    objc_setAssociatedObject(silentAsset, kBridgedDurationKey, @(dur), OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    os_log(bridgeLog(), "OneiOS MusicBridge: intercepted HLS AVURLAsset adam=%lld dur=%.1fs url=%{public}s",
           static_cast<long long>(adamID), dur, url.absoluteString.UTF8String ?: "");
    return silentAsset;
}

id swz_AVURLAsset_class(id self, SEL _cmd, NSURL *url, NSDictionary *options) {
    id bridged = interceptHlsAssetUrl(url, ^id(NSURL *silentURL) {
        return g_orig_AVURLAsset_class(self, _cmd, silentURL, nil);
    });
    if (bridged) {
        return bridged;
    }
    return g_orig_AVURLAsset_class(self, _cmd, url, options);
}

id swz_AVURLAsset_init(id self, SEL _cmd, NSURL *url, NSDictionary *options) {
    id bridged = interceptHlsAssetUrl(url, ^id(NSURL *silentURL) {
        return g_orig_AVURLAsset_init(self, _cmd, silentURL, nil);
    });
    if (bridged) {
        return bridged;
    }
    return g_orig_AVURLAsset_init(self, _cmd, url, options);
}

void swz_CKS_addRecipient(id self, SEL _cmd, id recipient) {
    if (recipient && objc_getAssociatedObject(recipient, kBridgedTrackMetaKey) != nil) {
        return;
    }
    g_orig_CKS_addRecipient(self, _cmd, recipient);
}

id swz_AVPlayerItem_init(id self, SEL _cmd, AVAsset *asset, NSArray<NSString *> *keys) {
    id pi = g_orig_AVPlayerItem_init(self, _cmd, asset, keys);
    if (pi && asset) {
        OneiOSBridgedTrackMeta *meta = objc_getAssociatedObject(asset, kBridgedTrackMetaKey);
        if (meta) {
            objc_setAssociatedObject(pi, kBridgedTrackMetaKey, meta, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
            if (NSNumber *adam = objc_getAssociatedObject(asset, kBridgedAdamIDKey)) {
                objc_setAssociatedObject(pi, kBridgedAdamIDKey, adam, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
            }
            if (NSNumber *dur = objc_getAssociatedObject(asset, kBridgedDurationKey)) {
                objc_setAssociatedObject(pi, kBridgedDurationKey, dur, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
            }
        }
    }
    return pi;
}

void swz_AVPlayerItem_seek(id self, SEL _cmd, CMTime time, CMTime before, CMTime after, void (^comp)(BOOL)) {
    g_orig_AVPlayerItem_seek(self, _cmd, time, before, after, comp);
    if (tl_internalSeekDepth > 0) {
        return;
    }
    AVPlayerItem *pi = static_cast<AVPlayerItem *>(self);
    if (!pi || !objc_getAssociatedObject(pi, kBridgedTrackMetaKey)) {
        return;
    }
    double sec = CMTimeGetSeconds(time);
    if (isfinite(sec) && sec >= 0.0) {
        if (auto *fp = g_fpPtr.load(std::memory_order_acquire)) {
            fp->seek(sec);
        }
    }
}

void swz_AVPlayer_setRate(id self, SEL _cmd, float rate) {
    g_orig_AVPlayer_setRate(self, _cmd, rate);
    notifyPlayerRate(static_cast<AVPlayer *>(self), rate);
}

void swz_AVPlayer_play(id self, SEL _cmd) {
    g_orig_AVPlayer_play(self, _cmd);
    notifyPlayerRate(static_cast<AVPlayer *>(self), 1.0f);
}

void swz_AVPlayer_pause(id self, SEL _cmd) {
    g_orig_AVPlayer_pause(self, _cmd);
    notifyPlayerRate(static_cast<AVPlayer *>(self), 0.0f);
}

void swz_AVPlayer_setVolume(id self, SEL _cmd, float vol) {
    g_orig_AVPlayer_setVolume(self, _cmd, vol);
    {
        UnfairLockGuard guard(g_lock);
        g_desiredVolume = std::clamp(vol, 0.0f, 1.0f);
    }
    if (auto *fp = g_fpPtr.load(std::memory_order_acquire)) {
        fp->setVolume(static_cast<double>(std::clamp(vol, 0.0f, 1.0f)));
    }
}

void handlePlayerItemChanged(AVPlayer *player) {
    if (!player) return;
    AVPlayerItem *cur = player.currentItem;
    if (cur && objc_getAssociatedObject(cur, kBridgedTrackMetaKey)) {
        activateBridgedPlayerItem(cur, player.rate > 0.01f);
        return;
    }
    bool shouldStop = false;
    {
        UnfairLockGuard guard(g_lock);
        if (weakStateLocked().observedPlayer == player && weakStateLocked().activePlayerItem != nil) {
            weakStateLocked().activePlayerItem = nil;
            g_activeAdamID = 0;
            g_activeHlsUrl.clear();
            g_hasSentPlayState = false;
            shouldStop = true;
        }
    }
    if (shouldStop) {
        if (auto *fp = g_fpPtr.load(std::memory_order_acquire)) {
            fp->stop();
        }
    }
}

void swz_AVPlayer_replaceCurrentItem(id self, SEL _cmd, AVPlayerItem *item) {
    g_orig_AVPlayer_replaceCurrentItem(self, _cmd, item);
    handlePlayerItemChanged(static_cast<AVPlayer *>(self));
}

void swz_AVQueuePlayer_replaceCurrentItem(id self, SEL _cmd, AVPlayerItem *item) {
    g_orig_AVQueuePlayer_replaceCurrentItem(self, _cmd, item);
    handlePlayerItemChanged(static_cast<AVPlayer *>(self));
}

void swz_AVQueuePlayer_advanceToNextItem(id self, SEL _cmd) {
    g_orig_AVQueuePlayer_advanceToNextItem(self, _cmd);
    handlePlayerItemChanged(static_cast<AVPlayer *>(self));
}

void swz_AVQueuePlayer_removeAllItems(id self, SEL _cmd) {
    g_orig_AVQueuePlayer_removeAllItems(self, _cmd);
    handlePlayerItemChanged(static_cast<AVPlayer *>(self));
}

void swz_MPC_setRelVol(id self, SEL _cmd, float vol) {
    g_orig_MPC_setRelVol(self, _cmd, vol);
    {
        UnfairLockGuard guard(g_lock);
        g_desiredVolume = std::clamp(vol, 0.0f, 1.0f);
    }
    if (auto *fp = g_fpPtr.load(std::memory_order_acquire)) {
        fp->setVolume(static_cast<double>(std::clamp(vol, 0.0f, 1.0f)));
    }
}

template <typename FnPtr>
bool hookInstanceMethod(Class cls, SEL sel, FnPtr replacement, FnPtr *origOut) {
    if (!cls) return false;
    Method m = class_getInstanceMethod(cls, sel);
    if (!m) return false;
    *origOut = reinterpret_cast<FnPtr>(method_setImplementation(m, reinterpret_cast<IMP>(replacement)));
    return (*origOut != nullptr);
}

template <typename FnPtr>
bool hookClassMethod(Class cls, SEL sel, FnPtr replacement, FnPtr *origOut) {
    if (!cls) return false;
    Method m = class_getClassMethod(cls, sel);
    if (!m) return false;
    *origOut = reinterpret_cast<FnPtr>(method_setImplementation(m, reinterpret_cast<IMP>(replacement)));
    return (*origOut != nullptr);
}

dispatch_queue_t g_pollQueue = nil;
dispatch_source_t g_pollTimer = nil;

void pollFairPlayAndSyncClock() {
    auto *fp = g_fpPtr.load(std::memory_order_acquire);
    if (!fp) return;
    AVPlayerItem *pi = nil;
    {
        UnfairLockGuard guard(g_lock);
        pi = weakStateLocked().activePlayerItem;
    }
    if (!pi) return;
    unixnu::music::EmeStateSnapshot st = fp->getState();
    bool fpPlaying = (st.playbackState == "playing");
    bool fpEnded = (st.playbackState == "ended");
    double fpTime = st.currentTime;
    if (!fpPlaying && !fpEnded) return;
    dispatch_async(dispatch_get_main_queue(), ^{
        AVPlayerItem *cur = nil;
        {
            UnfairLockGuard guard(g_lock);
            cur = weakStateLocked().activePlayerItem;
        }
        if (cur != pi) return;
        if (fpEnded) {
            CMTime dur = pi.duration;
            if (CMTIME_IS_NUMERIC(dur) && CMTimeGetSeconds(dur) > 0.5) {
                ++tl_internalSeekDepth;
                [pi seekToTime:dur toleranceBefore:kCMTimeZero toleranceAfter:kCMTimeZero completionHandler:^(BOOL) {}];
                --tl_internalSeekDepth;
            }
            return;
        }
        double localTime = CMTimeGetSeconds(pi.currentTime);
        if (isfinite(localTime) && isfinite(fpTime) && fabs(localTime - fpTime) > 0.65) {
            ++tl_internalSeekDepth;
            [pi seekToTime:CMTimeMakeWithSeconds(fpTime, 600)
                toleranceBefore:kCMTimeZero
                 toleranceAfter:kCMTimeZero
              completionHandler:^(BOOL) {}];
            --tl_internalSeekDepth;
        }
    });
}

void installHooks() {
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        Class mpcItem = objc_getClass("MPCModelGenericAVItem");
        Class mpItem = objc_getClass("MPAVItem");
        hookInstanceMethod(mpcItem ? mpcItem : mpItem,
                           sel_registerName("loadAssetAndPlayerItemWithTask:"),
                           swz_MPC_loadWithTask, &g_orig_MPC_loadWithTask);
        hookInstanceMethod(mpItem, sel_registerName("loadAssetAndPlayerItem"),
                           swz_MP_loadAsset, &g_orig_MP_loadAsset);
        hookInstanceMethod(mpItem, sel_registerName("_didBecomeActivePlayerItem"),
                           swz_MP_didBecomeActive, &g_orig_MP_didBecomeActive);
        hookInstanceMethod(mpItem, sel_registerName("_didResignActivePlayerItem"),
                           swz_MP_didResignActive, &g_orig_MP_didResignActive);

        hookClassMethod([AVURLAsset class], @selector(URLAssetWithURL:options:),
                        swz_AVURLAsset_class, &g_orig_AVURLAsset_class);
        hookInstanceMethod([AVURLAsset class], @selector(initWithURL:options:),
                           swz_AVURLAsset_init, &g_orig_AVURLAsset_init);
        hookInstanceMethod(objc_getClass("AVContentKeySession"),
                           sel_registerName("addContentKeyRecipient:"),
                           swz_CKS_addRecipient, &g_orig_CKS_addRecipient);
        hookInstanceMethod([AVPlayerItem class],
                           @selector(initWithAsset:automaticallyLoadedAssetKeys:),
                           swz_AVPlayerItem_init, &g_orig_AVPlayerItem_init);
        hookInstanceMethod([AVPlayerItem class],
                           @selector(seekToTime:toleranceBefore:toleranceAfter:completionHandler:),
                           swz_AVPlayerItem_seek, &g_orig_AVPlayerItem_seek);

        hookInstanceMethod([AVPlayer class], @selector(setRate:), swz_AVPlayer_setRate, &g_orig_AVPlayer_setRate);
        hookInstanceMethod([AVPlayer class], @selector(play), swz_AVPlayer_play, &g_orig_AVPlayer_play);
        hookInstanceMethod([AVPlayer class], @selector(pause), swz_AVPlayer_pause, &g_orig_AVPlayer_pause);
        hookInstanceMethod([AVPlayer class], @selector(setVolume:), swz_AVPlayer_setVolume, &g_orig_AVPlayer_setVolume);

        SEL replaceSel = @selector(replaceCurrentItemWithPlayerItem:);
        Method avReplace = class_getInstanceMethod([AVPlayer class], replaceSel);
        Method qpReplace = class_getInstanceMethod([AVQueuePlayer class], replaceSel);
        hookInstanceMethod([AVPlayer class], replaceSel,
                           swz_AVPlayer_replaceCurrentItem, &g_orig_AVPlayer_replaceCurrentItem);
        if (qpReplace && qpReplace != avReplace) {
            hookInstanceMethod([AVQueuePlayer class], replaceSel,
                               swz_AVQueuePlayer_replaceCurrentItem, &g_orig_AVQueuePlayer_replaceCurrentItem);
        }
        hookInstanceMethod([AVQueuePlayer class], @selector(advanceToNextItem),
                           swz_AVQueuePlayer_advanceToNextItem, &g_orig_AVQueuePlayer_advanceToNextItem);
        hookInstanceMethod([AVQueuePlayer class], @selector(removeAllItems),
                           swz_AVQueuePlayer_removeAllItems, &g_orig_AVQueuePlayer_removeAllItems);
        hookInstanceMethod(objc_getClass("MPCPlaybackEngine"), sel_registerName("setRelativeVolume:"),
                           swz_MPC_setRelVol, &g_orig_MPC_setRelVol);

        [[NSNotificationCenter defaultCenter]
            addObserverForName:AVPlayerRateDidChangeNotification
                        object:nil
                         queue:nil
                    usingBlock:^(NSNotification *note) {
                        if ([note.object isKindOfClass:[AVPlayer class]]) {
                            AVPlayer *p = static_cast<AVPlayer *>(note.object);
                            notifyPlayerRate(p, p.rate);
                        }
                    }];
        [[NSNotificationCenter defaultCenter]
            addObserverForName:@"UIApplicationWillTerminateNotification"
                        object:nil
                         queue:nil
                    usingBlock:^(NSNotification *note) {
                        (void)note;
                        g_terminating.store(true, std::memory_order_release);
                        if (auto *fp = g_fpPtr.load(std::memory_order_acquire)) {
                            fp->stop();
                        }
                    }];

        g_pollQueue = dispatch_queue_create("org.oneios.music-bridge.poll", DISPATCH_QUEUE_SERIAL);
        g_pollTimer = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, g_pollQueue);
        dispatch_source_set_timer(g_pollTimer,
                                  dispatch_time(DISPATCH_TIME_NOW, 250 * NSEC_PER_MSEC),
                                  250 * NSEC_PER_MSEC,
                                  40 * NSEC_PER_MSEC);
        dispatch_source_set_event_handler(g_pollTimer, ^{
            pollFairPlayAndSyncClock();
        });
        dispatch_resume(g_pollTimer);

        os_log(bridgeLog(), "OneiOS MusicBridge: installed iOS Music.app FairPlay Streaming hooks");
    });
}

}  // namespace

__attribute__((constructor))
static void oneios_music_bridge_init(void) {
    const char *prog = getprogname();
    if (!prog || strcmp(prog, "Music") != 0) {
        return;
    }
    if (getenv("ONEIOS_MUSIC_BRIDGE_DISABLE") != NULL) {
        return;
    }
    installHooks();
}
