// SPDX-License-Identifier: MIT
// Guest Camera.app only. Capture streams in the host are not proxies for
// CameraUI recording state, touch contact, or the bottom-left media viewer.
#import <UIKit/UIKit.h>
#include <errno.h>
#include <pthread.h>
#include <sys/sysctl.h>
#include "camera_idle_policy.h"

static struct CamIdleLease idleLease; // main queue
static __weak UIViewController *idlePreviousFinder;
static __weak UIWindowScene *idlePreviousScene, *idleRequestedScene;
static NSTimer *idleTimer;
static bool idleInstalled;
static uint64_t idleRequestSerial;
static Class idleVFClass, idleCaptureClass;
// Delegate callbacks need not be on the main queue. Hold the mutex for
// identities/epoch only; never call UIKit or a displaced IMP while locked.
static pthread_mutex_t idleLock=PTHREAD_MUTEX_INITIALIZER;
enum IdleFamily { idleMovie, idleRoll, idleLapse, idleFamilies };
static struct CamIdleTokens idleMarks[idleFamilies];
static uint64_t idleEpoch;
static void idleInterruptLocked(void) { if (idleEpoch!=UINT64_MAX) ++idleEpoch; }
static void idleMark(enum IdleFamily family, id object, bool begin) {
    pthread_mutex_lock(&idleLock);
    cam_idle_mark(&idleMarks[family],(uintptr_t)(__bridge void *)object,begin);
    idleInterruptLocked();
    pthread_mutex_unlock(&idleLock);
}
static bool idleNoMarksLocked(void) {
    for (unsigned i=0;i<idleFamilies;i++) if (!cam_idle_empty(&idleMarks[i])) return false;
    return true;
}

enum IdleHook { iMovieBegin,iMovieEnd,iRollBegin,iRollEnd,iLapseBegin,iLapseEnd,iHookCount };
static _Atomic(IMP) idleOriginal[iHookCount];
typedef void (*IdleObj1)(id, SEL, id);
typedef void (*IdleObj2)(id, SEL, id, id);
typedef void (*IdleObj3)(id, SEL, id, id, id);
typedef void (*IdleObjI64)(id, SEL, id, long long);
static void idleStart(id s,SEL c,id request) {
    idleMark(idleMovie,request,true);
    ((IdleObj1)atomic_load(&idleOriginal[iMovieBegin]))(s,c,request);
}
static void idleMovieDone(id s,SEL c,id request,id response,id err) {
    ((IdleObj3)atomic_load(&idleOriginal[iMovieEnd]))(s,c,request,response,err);
    idleMark(idleMovie,request,false);
}
static void idleRollStart(id s,SEL c,id roll,id viewer) {
    idleMark(idleRoll,roll,true);
    ((IdleObj2)atomic_load(&idleOriginal[iRollBegin]))(s,c,roll,viewer);
}
static void idleRollDone(id s,SEL c,id roll) {
    ((IdleObj1)atomic_load(&idleOriginal[iRollEnd]))(s,c,roll);
    idleMark(idleRoll,roll,false);
}
static void idleLapseStart(id s,SEL c,id lapse,long long orientation) {
    idleMark(idleLapse,lapse,true);
    ((IdleObjI64)atomic_load(&idleOriginal[iLapseBegin]))(s,c,lapse,orientation);
}
static void idleLapseDone(id s,SEL c,id lapse) {
    ((IdleObj1)atomic_load(&idleOriginal[iLapseEnd]))(s,c,lapse);
    idleMark(idleLapse,lapse,false);
}

// Retain both identities: if another category replaces the IMP or an unknown
// subclass overrides an observed selector, this observer can no longer vouch
// for what is actually called. Nothing is guessed from a build number/address.
struct IdleMethod { SEL sel; Method method; IMP imp; };
struct IdleHookSpec { const char *name,*args; IMP hook; };
static const struct IdleHookSpec idleHooks[iHookCount]={
    {"videoRequestDidStartCapturing:","@",(IMP)idleStart},
    {"videoRequestDidCompleteLocalPersistence:withResponse:error:","@@@",(IMP)idleMovieDone},
    {"cameraRollControllerWillPresentCameraRoll:withOneUpController:","@@",(IMP)idleRollStart},
    {"cameraRollControllerDidDismissFullyPresentedCameraRoll:","@",(IMP)idleRollDone},
    {"timelapseController:startedWithCaptureOrientation:","@q",(IMP)idleLapseStart},
    {"timelapseControllerStopped:","@",(IMP)idleLapseDone}
};
static struct IdleMethod idleDelegates[iHookCount],idleCaptureGetter;
static const char *const idleVFBools[]={
    "isRecording","_trueVideoIsCapturing","_trueVideoIsTransitioningToCapture",
    "_trueVideoIsTransitioningFromCapture","_isCapturingTimelapse","isCapturingPhoto",
    "isCapturingLivePhoto","isCapturingFromTimer",
    "_isShowingCameraRoll","isInCameraRollView","isPerformingReviewUsingOverlay"
};
static const char *const idleCaptureBools[]={"isCapturingVideo","videoCapturePaused","waitingForRecordingToStart"};
static const char *const idleCaptureRefs[]={"_pendingVideoCaptureRequest","_capturingVideoRequest"};
#define CAM_COUNT(x) (sizeof(x)/sizeof((x)[0]))
static struct IdleMethod idleVFGetters[CAM_COUNT(idleVFBools)];
static struct IdleMethod idleCaptureGetters[CAM_COUNT(idleCaptureBools)],idleRefGetters[CAM_COUNT(idleCaptureRefs)];
static bool idleResolve(Class cls,const char *name,char ret,const char *args,struct IdleMethod *out) {
    SEL sel=sel_registerName(name);
    Method m=class_getInstanceMethod(cls,sel);
    if (!m || !ownsCameraUIMethod(cls,sel) ||
        !cameraUIImage(cameraImplementationImage(method_getImplementation(m))) ||
        method_getNumberOfArguments(m)!=strlen(args)+2) goto unavailable;
    char type[96]={0}; method_getReturnType(m,type,sizeof(type));
    if (ret=='@' ? !objectType(type) : type[0]!=ret || type[1]) goto unavailable;
    for (unsigned i=0;i<method_getNumberOfArguments(m);i++) {
        method_getArgumentType(m,i,type,sizeof(type));
        char expected = i==0 ? '@' : i==1 ? ':' : args[i-2];
        if (expected=='@' ? !objectType(type) : type[0]!=expected || type[1]) goto unavailable;
    }
    *out=(struct IdleMethod){sel,m,method_getImplementation(m)}; return true;
unavailable: ;
    static bool logged;
    if (!logged) { logged=true; NSLog(@"oneios-camera-idle: inactive: unverified %s.%s",class_getName(cls),name); }
    return false;
}
static bool idleCurrent(id obj,const struct IdleMethod *m,IMP expected) {
    return obj && class_getInstanceMethod(object_getClass(obj),m->sel)==m->method &&
           method_getImplementation(m->method)==expected;
}
static bool idleGettersFree(id obj,const struct IdleMethod *v,size_t n,bool references) {
    for (size_t i=0;i<n;i++) {
        if (!idleCurrent(obj,&v[i],v[i].imp)) return false;
        if (references) { if (((id (*)(id,SEL))v[i].imp)(obj,v[i].sel)!=nil) return false; }
        else if (((bool (*)(id,SEL))v[i].imp)(obj,v[i].sel)) return false;
    }
    return true;
}
static bool idleFinderFree(UIViewController *vf) {
    for (unsigned i=0;i<iHookCount;i++)
        if (!idleCurrent(vf,&idleDelegates[i],idleHooks[i].hook)) return false;
    if (!idleGettersFree(vf,idleVFGetters,CAM_COUNT(idleVFBools),false) ||
        !idleCurrent(vf,&idleCaptureGetter,idleCaptureGetter.imp)) return false;
    id cap=((id (*)(id,SEL))idleCaptureGetter.imp)(vf,idleCaptureGetter.sel);
    // An already paused recording is not idle, even if our observer attached
    // after it began. No clean-start assumption about the scene is necessary.
    return cap && [cap isKindOfClass:idleCaptureClass] &&
        idleGettersFree(cap,idleCaptureGetters,CAM_COUNT(idleCaptureBools),false) &&
        idleGettersFree(cap,idleRefGetters,CAM_COUNT(idleCaptureRefs),true);
}
static bool idleVisible(UIView *v,UIWindow *w) {
    if (!v || v.window!=w) return false;
    for (UIView *p=v;p;p=p.superview)
        if (p.hidden || p.alpha<0.01) return false;
    return true;
}
// Walk the *visible* branch without causing view/controller construction.
// Refuse ambiguous hierarchies, modals and unfinished presentation transitions.
static bool idleFind(UIViewController *vc,UIWindow *w,unsigned depth,unsigned *budget,UIViewController *__strong *out) {
    if (!vc || depth>=24 || !*budget) return false;
    --*budget;
    if (!idleVisible(vc.viewIfLoaded,w)) return true;
    if (vc.presentedViewController || vc.isBeingPresented || vc.isBeingDismissed || vc.transitionCoordinator) return false;
    if ([vc isKindOfClass:idleVFClass]) { if (*out) return false; *out=vc; }
    for (UIViewController *child in vc.childViewControllers)
        if (!idleFind(child,w,depth+1,budget,out)) return false;
    return true;
}
static UIWindowScene *idleForeground(UIApplication *app, UIViewController *__strong *out) {
    if (!app || app.applicationState!=UIApplicationStateActive) return nil;
    UIWindowScene *scene=nil;
    for (UIScene *candidate in app.connectedScenes) {
        if (candidate.activationState==UISceneActivationStateForegroundInactive) return nil;
        if (candidate.activationState!=UISceneActivationStateForegroundActive) continue;
        if (scene || ![candidate isKindOfClass:UIWindowScene.class] ||
            ![candidate.session.role isEqual:UIWindowSceneSessionRoleApplication]) return nil;
        scene=(UIWindowScene *)candidate;
    }
    UIWindow *key=scene.keyWindow;
    if (!key || !key.isKeyWindow || key.hidden || key.alpha<0.99) return nil;
    for (UIWindow *other in scene.windows) {
        // Keyboard/alert/review in another visible window at or above our own.
        if (other!=key && !other.hidden && other.alpha>0.01 && other.windowLevel>=key.windowLevel) return nil;
    }
    unsigned budget=96;
    UIViewController *vf=nil;
    if (!idleFind(key.rootViewController,key,0,&budget,&vf) || !vf || !idleFinderFree(vf)) return nil;
    *out=vf; return scene;
}
static bool idlePhysical60(void) {
    int32_t quiet=0; size_t len=sizeof(quiet);
    int rc=sysctlbyname("kern.oneios_camera_touch_idle60",&quiet,&len,NULL,0);
    if (rc || len!=sizeof(quiet) || (quiet!=0 && quiet!=1)) {
        static bool noted;
        if (!noted) { noted=true; NSLog(@"oneios-camera-idle: missing or malformed touch proof (errno=%d); keeping Camera open",rc ? errno : 0); }
        return false;
    }
    return quiet==1;
}
static void idleTick(void) {
    UIApplication *app=UIApplication.sharedApplication;
    UIViewController *vf=nil;
    UIWindowScene *scene=idleForeground(app,&vf);
    double uptime=NSProcessInfo.processInfo.systemUptime;
    uint64_t now=uptime>0 && uptime<1e12 ? (uint64_t)(uptime*1000) : 0;
    pthread_mutex_lock(&idleLock);
    if (idlePreviousFinder!=vf || idlePreviousScene!=scene) idleInterruptLocked();
    idlePreviousFinder=vf; idlePreviousScene=scene;
    bool due=cam_idle_due(&idleLease,now,idleEpoch,scene && now && idleNoMarksLocked());
    pthread_mutex_unlock(&idleLock);
    // Probe only when the UI interval is due. 0, unavailable, wrong width,
    // denied proof, or an ongoing physical hold cannot consume a dismissal.
    if (!due) return;
    UIViewController *still=nil;
    if (idleForeground(app,&still)!=scene || still!=vf) {
        idleLease=(struct CamIdleLease){0}; return; // even one busy observation breaks the interval
    }
    if (![app respondsToSelector:@selector(requestSceneSessionDestruction:options:errorHandler:)] || !idlePhysical60()) return;
    pthread_mutex_lock(&idleLock);
    bool claim=cam_idle_claim(&idleLease,idleEpoch,idleNoMarksLocked(),true);
    pthread_mutex_unlock(&idleLock);
    if (!claim) return;
    idleRequestedScene=scene;
    uint64_t serial=++idleRequestSerial;
    NSLog(@"oneios-camera-idle: requested scene dismissal after 60s without touch, recording or review");
    [app requestSceneSessionDestruction:scene.session options:nil errorHandler:^(NSError *error) {
        NSLog(@"oneios-camera-idle: scene dismissal rejected domain=%@ code=%ld",error.domain,(long)error.code);
        dispatch_async(dispatch_get_main_queue(),^{
            if (idleRequestSerial==serial) idleRequestedScene=nil;
        });
    }]; // No direct exit(), SIGKILL, host teardown, or retry loop on rejection.
}
static void idleSceneChanged(NSNotification *note) {
    if ([note.name isEqual:UISceneDidDisconnectNotification] && idleRequestedScene && note.object==idleRequestedScene) {
        NSLog(@"oneios-camera-idle: observed requested scene disconnect"); idleRequestedScene=nil;
    }
    [idleTimer invalidate]; idleTimer=nil;
    pthread_mutex_lock(&idleLock); idleInterruptLocked(); pthread_mutex_unlock(&idleLock);
    idleLease=(struct CamIdleLease){0};
    bool leaving=[note.name isEqual:UIApplicationWillResignActiveNotification] ||
        [note.name isEqual:UIApplicationDidEnterBackgroundNotification] || [note.name isEqual:UISceneWillDeactivateNotification];
    if (!leaving && UIApplication.sharedApplication.applicationState==UIApplicationStateActive) {
        idleTimer=[NSTimer timerWithTimeInterval:1.0 repeats:YES block:^(NSTimer *t){ (void)t; idleTick(); }];
        idleTimer.tolerance=0.15;
        [NSRunLoop.mainRunLoop addTimer:idleTimer forMode:NSRunLoopCommonModes];
    }
}
static void oneiosInstallIdle(void) {
    if (idleInstalled || ![NSThread isMainThread]) return;
    Class vf=objc_lookUpClass("CAMViewfinderViewController"), cap=objc_lookUpClass("CUCaptureController");
    if (!vf || !cap) {
        static bool noted; if (!noted) { noted=true; NSLog(@"oneios-camera-idle: waiting for CameraUI capture state; no timeout"); }
        return;
    }
    for (unsigned i=0;i<iHookCount;i++)
        if (!idleResolve(vf,idleHooks[i].name,'v',idleHooks[i].args,&idleDelegates[i])) return;
    if (!idleResolve(vf,"_captureController",'@',"",&idleCaptureGetter)) return;
    for (unsigned i=0;i<CAM_COUNT(idleVFBools);i++)
        if (!idleResolve(vf,idleVFBools[i],'B',"",&idleVFGetters[i])) return;
    for (unsigned i=0;i<CAM_COUNT(idleCaptureBools);i++)
        if (!idleResolve(cap,idleCaptureBools[i],'B',"",&idleCaptureGetters[i])) return;
    for (unsigned i=0;i<CAM_COUNT(idleCaptureRefs);i++)
        if (!idleResolve(cap,idleCaptureRefs[i],'@',"",&idleRefGetters[i])) return;
    for (unsigned i=0;i<iHookCount;i++) atomic_store(&idleOriginal[i],idleDelegates[i].imp);
    for (unsigned i=0;i<iHookCount;i++) method_setImplementation(idleDelegates[i].method,idleHooks[i].hook);
    idleVFClass=vf; idleCaptureClass=cap; idleInstalled=true;
    for (NSString *name in @[UIApplicationDidBecomeActiveNotification,UIApplicationWillResignActiveNotification,
         UIApplicationDidEnterBackgroundNotification,UISceneDidActivateNotification,UISceneWillDeactivateNotification,
         UISceneDidDisconnectNotification,UIWindowDidBecomeKeyNotification,UIWindowDidResignKeyNotification]) {
        [NSNotificationCenter.defaultCenter addObserverForName:name object:nil queue:NSOperationQueue.mainQueue
            usingBlock:^(NSNotification *note){ idleSceneChanged(note); }];
    }
    NSLog(@"oneios-camera-idle: CameraUI recording and review observers ready; physical touch proof required");
    idleSceneChanged(nil);
}
#undef CAM_COUNT
