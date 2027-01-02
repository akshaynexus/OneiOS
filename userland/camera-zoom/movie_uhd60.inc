// SPDX-License-Identifier: MIT
// Keep CameraUI's native rate, maximum and per-side answers. Only the
// exact, verified PRIVATE group may add positive per-device 24 or UHD60 answers.
typedef BOOL (*UHDDeviceFn)(id,SEL,int64_t);
typedef id (*CameraTypeFn)(id,SEL,int64_t);
static _Atomic(UHDDeviceFn) originalDeviceMode[3];
static CameraTypeFn convertUHDDevice;
static Class converterUHDClass;
static SEL converterUHDSelector;
static _Thread_local bool queryingUHD;

static bool cameraUIImage(const char *image) {
    static const char path[]="/CameraUI.framework/CameraUI";
    size_t n=image?strlen(image):0;
    return n>=sizeof(path)-1 && !strcmp(image+n-(sizeof(path)-1),path);
}
// Suppress only the two actual PAL permission getters, not Apple's PAL
// configuration classifier or any native-rate predicate. These were observed
// as instance BOOL getters in CameraUI 27.3; verify the ABI on every firmware.
typedef BOOL (*PALGetter)(id,SEL);
static _Atomic(PALGetter) originalPAL[2];
static atomic_bool palHidden;
static BOOL palSupported(id r,SEL s) {
    return atomic_load_explicit(&palHidden,memory_order_acquire) ? (BOOL)0 :
        atomic_load_explicit(&originalPAL[0],memory_order_acquire)(r,s);
}
static BOOL palEnabled(id r,SEL s) {
    return atomic_load_explicit(&palHidden,memory_order_acquire) ? (BOOL)0 :
        atomic_load_explicit(&originalPAL[1],memory_order_acquire)(r,s);
}
static Method cameraBoolGetter(const char *className,const char *selectorName) {
    Class cls=objc_lookUpClass(className);
    if(!cls || !cameraUIImage(class_getImageName(cls))) return NULL;
    SEL s=sel_registerName(selectorName);
    Class parent=class_getSuperclass(cls);
    Method m=class_getInstanceMethod(cls,s);
    if(!m || (parent && m==class_getInstanceMethod(parent,s)) ||
       !cameraUIImage(cameraImplementationImage(method_getImplementation(m))) ||
       method_getNumberOfArguments(m)!=2) return NULL;
    char ret[16]={0},receiver[16]={0},cmd[16]={0};
    method_getReturnType(m,ret,sizeof(ret));
    method_getArgumentType(m,0,receiver,sizeof(receiver));
    method_getArgumentType(m,1,cmd,sizeof(cmd));
    return !strcmp(ret,"B") && !strcmp(receiver,"@") && !strcmp(cmd,":") ? m : NULL;
}
// Caller holds installLock, after exact S26U profile qualification. Validate
// both before touching either; intermediate queries call the original. No
// preference writes survive this Camera process.
static bool installMoviePALGetters(bool s26u) {
    if(!s26u || atomic_load_explicit(&palHidden,memory_order_acquire)) return false;
    Method caps=cameraBoolGetter("CAMCaptureCapabilities","isPALVideoSupported");
    Method prefs=cameraBoolGetter("CAMUserPreferences","isPALVideoEnabled");
    if(!caps || !prefs) return false;
    atomic_store_explicit(&originalPAL[0],(PALGetter)method_getImplementation(caps),memory_order_release);
    atomic_store_explicit(&originalPAL[1],(PALGetter)method_getImplementation(prefs),memory_order_release);
    method_setImplementation(caps,(IMP)palSupported);
    method_setImplementation(prefs,(IMP)palEnabled);
    atomic_store_explicit(&palHidden,true,memory_order_release);
    return true;
}

static BOOL guardedDeviceMode(unsigned slot,id receiver,SEL selector,int64_t device) {
    UHDDeviceFn original=atomic_load_explicit(&originalDeviceMode[slot],memory_order_acquire);
    if (queryingUHD) return original(receiver,selector,device);
    queryingUHD=true;
    bool triple=false;
#ifdef __OBJC__
    @try {
        @try { triple=isPrivateUHDTripleType(convertUHDDevice((id)converterUHDClass,converterUHDSelector,device)); }
        @catch (NSException *exception) { (void)exception; } // unknown -> original
        return triple ? (BOOL)1 : original(receiver,selector,device);
    } @finally { queryingUHD=false; }
#else
    triple=isPrivateUHDTripleType(convertUHDDevice((id)converterUHDClass,converterUHDSelector,device));
    BOOL result=triple ? (BOOL)1 : original(receiver,selector,device);
    queryingUHD=false;
    return result;
#endif
}

static BOOL guardedDeviceUHD(id r,SEL s,int64_t d) {return guardedDeviceMode(0,r,s,d);}
static BOOL guardedDeviceHD24(id r,SEL s,int64_t d) {return guardedDeviceMode(1,r,s,d);}
static BOOL guardedDeviceUHD24(id r,SEL s,int64_t d) {return guardedDeviceMode(2,r,s,d);}

static Method uhdOneIntegerMethod(Class cls, SEL selector, bool classMethod, const char *resultType) {
    if (!cls || !cameraUIImage(class_getImageName(cls))) return NULL;
    Class parent = class_getSuperclass(cls);
    Method m = classMethod ? class_getClassMethod(cls,selector) : class_getInstanceMethod(cls,selector);
    Method inherited = !parent ? NULL :
        classMethod ? class_getClassMethod(parent,selector) : class_getInstanceMethod(parent,selector);
    if (!m || m == inherited || !cameraUIImage(cameraImplementationImage(method_getImplementation(m))) ||
        method_getNumberOfArguments(m) != 3) return NULL;
    char ret[16]={0},receiver[16]={0},cmd[16]={0},arg[16]={0};
    method_getReturnType(m,ret,sizeof(ret));
    method_getArgumentType(m,0,receiver,sizeof(receiver));
    method_getArgumentType(m,1,cmd,sizeof(cmd));
    method_getArgumentType(m,2,arg,sizeof(arg));
    return !strcmp(ret,resultType) && !strcmp(receiver,"@") && !strcmp(cmd,":") && !strcmp(arg,"q") ? m : NULL;
}

// Called under the adapter's install lock. Validate both complete ABIs and
// image ownership before touching any IMP. Failed installs can be retried.
static unsigned installPrivateMovieModes(unsigned modes) {
    static const char *const selectors[]={"is4k60VideoSupportedForDevice:",
        "is1080p24VideoSupportedForDevice:","is4k24VideoSupportedForDevice:"};
    static const UHDDeviceFn hooks[]={guardedDeviceUHD,guardedDeviceHD24,guardedDeviceUHD24};
    if(!(modes&56u))return 0;
    Class caps=objc_lookUpClass("CAMCaptureCapabilities"),conv=objc_lookUpClass("CAMCaptureConversions");
    SEL s=sel_registerName("AVCaptureDeviceTypeForCAMCaptureDevice:");
    Method c=uhdOneIntegerMethod(conv,s,true,"@");
    if(!c || !method_getImplementation(c)) return 0;
    unsigned installed=0;
    for(unsigned i=0;i<3;++i) {
        unsigned bit=8u<<i;
        if(!(modes&bit) || atomic_load_explicit(&originalDeviceMode[i],memory_order_acquire))continue;
        Method m=uhdOneIntegerMethod(caps,sel_registerName(selectors[i]),false,"B");
        if(!m || !method_getImplementation(m) || method_getImplementation(m)==(IMP)hooks[i])continue;
        if(!convertUHDDevice) {
            if(!resolvePrivateTripleType())return 0;
            converterUHDClass=conv; converterUHDSelector=s;
            convertUHDDevice=(CameraTypeFn)method_getImplementation(c);
        }
        atomic_store_explicit(&originalDeviceMode[i],(UHDDeviceFn)method_getImplementation(m),memory_order_release);
        method_setImplementation(m,(IMP)hooks[i]);
        installed|=bit;
    }
    return installed;
}
