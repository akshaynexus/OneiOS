// SPDX-License-Identifier: MIT
// Mock typed Objective-C dispatch, not CameraUI enum numbers. A new shim must
// leave all unrelated stock capabilities alone; only the S26U PAL opt-out
// may suppress PAL getters, without changing the preference.
#include <assert.h>
#include <stdbool.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
typedef const char *id;
typedef const char *SEL;
typedef int BOOL;
typedef void (*IMP)(void);
typedef BOOL (*DeviceFn)(id,SEL,int64_t);
typedef struct Meth { SEL sel; const char *ret,*arg; unsigned argc; IMP imp; } *Method;
typedef struct Cl { const char *name,*image; struct Cl *parent; struct Meth *methods; } *Class;
static const char owner[]="/System/Library/PrivateFrameworks/CameraUI.framework/CameraUI";
static unsigned writes,converted;
static IMP foreign;
static bool constants=true,reenter,nested;
static BOOL stock(id r,SEL s){(void)r;(void)s;return 1;}
static int64_t maxFPS(id r,SEL s){(void)r;(void)s;return 120;}
static BOOL stockDevice(id r,SEL s,int64_t d){(void)r;(void)s;return d==2 || d==66;}
static id convert(id r,SEL s,int64_t d);
#define GET(s) {s,"B",NULL,2,(IMP)stock}
static struct Meth m[]={
    {"is4k60VideoSupportedForDevice:","B","q",3,(IMP)stockDevice},
    GET("isPALVideoSupported"),GET("isBack4k60VideoSupported"),GET("isFront4k60VideoSupported"),
    GET("isBack4k24VideoSupported"),GET("isFront1080p120VideoSupported"),
    {"back4kMaxFPS","q",NULL,2,(IMP)maxFPS},{"front4kMaxFPS","q",NULL,2,(IMP)maxFPS},
    {"is4K120VideoSupportedForDevice:","B","q",3,(IMP)stockDevice},
    {"is4k30VideoSupportedForDevice:","B","q",3,(IMP)stockDevice},
    {"is1080p60VideoSupportedForDevice:","B","q",3,(IMP)stockDevice},
    {"is1080p24VideoSupportedForDevice:","B","q",3,(IMP)stockDevice},
    {"is4k24VideoSupportedForDevice:","B","q",3,(IMP)stockDevice},{0}};
static struct Meth cm[]={{"AVCaptureDeviceTypeForCAMCaptureDevice:","@","q",3,(IMP)convert},{0}};
static struct Meth pm[]={GET("isPALVideoEnabled"),{0}};
static struct Cl caps={"CAMCaptureCapabilities",owner,NULL,m}, converter={"CAMCaptureConversions",owner,NULL,cm},
    prefs={"CAMUserPreferences",owner,NULL,pm}, inherited={"foreign",owner,NULL,m};
static id convert(id r,SEL s,int64_t d) {
    (void)r;(void)s;++converted;
    if (reenter) {reenter=false;nested=((DeviceFn)m[0].imp)(NULL,m[0].sel,d);}
    return d==10?"triple":d==2||d==23?"wide":d==66?"external":NULL;
}
static Class objc_lookUpClass(const char *s) {return !strcmp(s,caps.name)?&caps:!strcmp(s,converter.name)?&converter:!strcmp(s,prefs.name)?&prefs:NULL;}
static SEL sel_registerName(const char *s){return s;}
static const char *class_getImageName(Class c){return c->image;}
static Class class_getSuperclass(Class c){return c->parent;}
static Method lookup(Class c,SEL s){
    if(c)for(Method i=c->methods;i->sel;++i)if(!strcmp(i->sel,s))return i;
    return NULL;
}
static Method class_getInstanceMethod(Class c,SEL s){return c!=&converter?lookup(c,s):NULL;}
static Method class_getClassMethod(Class c,SEL s){return c==&converter?lookup(c,s):NULL;}
static IMP method_getImplementation(Method m0){return m0->imp;}
static void method_setImplementation(Method target,IMP i){++writes;target->imp=i;}
static const char *cameraImplementationImage(IMP i){return !i||i==foreign?NULL:owner;}
static unsigned method_getNumberOfArguments(Method i){return i->argc;}
static void method_getReturnType(Method i,char *b,size_t n){snprintf(b,n,"%s",i->ret);}
static void method_getArgumentType(Method i,unsigned p,char *b,size_t n){snprintf(b,n,"%s",p==0?"@":p==1?":":i->arg);}
static bool resolvePrivateTripleType(void){return constants;}
static bool isPrivateUHDTripleType(id t){return t && !strcmp(t,"triple");}
#include "movie_uhd60.inc"
int main(void){
    IMP before[sizeof(m)/sizeof(*m)];
    for(unsigned i=0;i<sizeof(m)/sizeof(*m);++i)before[i]=m[i].imp;
    assert(!installPrivateMovieModes(0) && !writes);
    caps.image="/Other.framework/Other";assert(!installPrivateMovieModes(8u));caps.image=owner;
    caps.parent=&inherited;assert(!installPrivateMovieModes(8u));caps.parent=NULL;
    cm[0].arg="i";assert(!installPrivateMovieModes(8u));cm[0].arg="q";
    foreign=(IMP)stockDevice;assert(!installPrivateMovieModes(8u));foreign=NULL;
    m[0].ret="c";assert(!installPrivateMovieModes(8u));m[0].ret="B";
    constants=false;assert(!installPrivateMovieModes(8u));constants=true;
    assert(!writes && installPrivateMovieModes(8u) && writes==1);
    assert(!installPrivateMovieModes(8u) && writes==1);
    for(unsigned i=1;i<sizeof(m)/sizeof(*m);++i)assert(before[i]==m[i].imp);
    assert(pm[0].imp==(IMP)stock); // user's PAL preference, not ours
    DeviceFn query=(DeviceFn)m[0].imp;
    reenter=true;assert(query(NULL,m[0].sel,10) && !nested && converted==1);
    for(unsigned i=0;i<100;++i)if(i!=10)assert(query(NULL,m[0].sel,i)==stockDevice(NULL,m[0].sel,i));
    assert(before[0]!=(IMP)query && (((BOOL (*)(id,SEL))m[1].imp)(NULL,m[1].sel)) &&
        ((int64_t (*)(id,SEL))m[6].imp)(NULL,m[6].sel)==120);
    assert(!installMoviePALGetters(false) && writes==1);
    pm[0].argc=3;assert(!installMoviePALGetters(true) && writes==1);pm[0].argc=2;
    pm[0].ret="c";assert(!installMoviePALGetters(true) && writes==1);pm[0].ret="B";
    foreign=(IMP)stock;assert(!installMoviePALGetters(true) && writes==1);foreign=NULL;
    prefs.image="/Foreign.framework/Foreign";assert(!installMoviePALGetters(true) && writes==1);prefs.image=owner;
    assert(m[1].imp==(IMP)stock && pm[0].imp==(IMP)stock);
    assert(installMoviePALGetters(true) && writes==3);
    assert(!installMoviePALGetters(true) && writes==3);
    assert(!((PALGetter)m[1].imp)(NULL,m[1].sel) && !((PALGetter)pm[0].imp)(NULL,pm[0].sel));
    for(unsigned i=2;i<sizeof(m)/sizeof(*m);++i)assert(before[i]==m[i].imp);
    assert(query(NULL,m[0].sel,10)); // true native UHD60 remains qualified
    assert(!installPrivateMovieModes(3u) && writes==3); // no unrelated overrides
    Method hd=lookup(&caps,"is1080p24VideoSupportedForDevice:"),uhd=lookup(&caps,"is4k24VideoSupportedForDevice:");
    assert(installPrivateMovieModes(16u)==16u && writes==4);
    assert(((DeviceFn)hd->imp)(NULL,hd->sel,10) && uhd->imp==(IMP)stockDevice);
    uhd->arg="i";assert(!installPrivateMovieModes(32u) && writes==4);uhd->arg="q";
    assert(installPrivateMovieModes(32u)==32u && writes==5);
    assert(((DeviceFn)uhd->imp)(NULL,uhd->sel,10));
    for(unsigned i=0;i<100;++i)if(i!=10){
        assert(((DeviceFn)hd->imp)(NULL,hd->sel,i)==stockDevice(NULL,hd->sel,i));
        assert(((DeviceFn)uhd->imp)(NULL,uhd->sel,i)==stockDevice(NULL,uhd->sel,i));
    }
    return 0;
}
