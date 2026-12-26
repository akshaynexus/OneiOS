// SPDX-License-Identifier: BSD-2-Clause-Patent
//
// How the store sign-in is sent, and the few repeats it gets. Apple answers a sign-in it drops with an empty
// body, and which client gets through changes. iOS's own address, /auth/v1/native, takes Apple Configurator (ipatool
// signs in this way) and /auth/v1/native/fast takes the Mac App Store, so a repeat goes out as the other client. The
// clients that work use HTTP/2 or older, so the sign-in is kept off HTTP/3.

#if defined(__APPLE__) && defined(__OBJC__)

#import "OneiOSStoreSignIn.h"

#import <dispatch/dispatch.h>
#import <dlfcn.h>
#import <os/lock.h>
#import <objc/message.h>
#import <stdlib.h>
#import <string.h>

#import "OneiOSCompatLogic.h"
#import "OneiOSSignInAnswer.h"
#import "OneiOSSignInCompat.h"

@protocol OneiOSStoreSession <NSObject>
- (id)dataTaskPromiseWithRequest:(id)request;
@end

@protocol OneiOSStorePromise <NSObject>
- (void)addFinishBlock:(void (^)(id result, NSError *error))block;
@end

namespace {

// The seconds to wait before sending the sign-in again, or -1. The count is this process's own and not the request's,
// so it still ends the repeats if AppleMediaServices drops what a request carries. It starts over with each final answer.
int next_repeat(long status) {
  static os_unfair_lock lock = OS_UNFAIR_LOCK_INIT;
  static int repeats;
  os_unfair_lock_lock(&lock);
  const int delay = oneios_store_signin_repeat_delay_c(status, repeats);
  repeats = delay < 0 ? 0 : repeats + 1;
  os_unfair_lock_unlock(&lock);
  return delay;
}

id property(id object, NSString *name) {
  return [object respondsToSelector:NSSelectorFromString(name)] ? [object valueForKey:name] : nil;
}

// void (^)(id, id): a block of any other shape must not be replaced by ours.
BOOL takes_result_and_error(id block) {
  static const char *(*signature_of)(void *) =
      reinterpret_cast<const char *(*)(void *)>(dlsym(RTLD_DEFAULT, "_Block_signature"));
  const char *types = signature_of ? signature_of((__bridge void *)block) : NULL;
  NSMethodSignature *signature = types ? [NSMethodSignature signatureWithObjCTypes:types] : nil;
  return signature.numberOfArguments == 3 && signature.methodReturnType[0] == 'v' &&
         [signature getArgumentTypeAtIndex:1][0] == '@' && [signature getArgumentTypeAtIndex:2][0] == '@';
}

// The same sign-in for the other client. OneiOSAppleID.mm picks the user agent by the address.
NSMutableURLRequest *repeat_of(NSURLRequest *request) {
  NSURLComponents *address = [NSURLComponents componentsWithURL:request.URL resolvingAgainstBaseURL:NO];
  address.path = [address.path hasSuffix:@"/native"] ? @"/auth/v1/native/fast/" : @"/auth/v1/native";
  NSMutableURLRequest *repeat = [request mutableCopy];
  repeat.URL = address.URL;
  // The one-time password may have run out during the wait.
  NSDictionary *machine = [repeat valueForHTTPHeaderField:@"X-Apple-AMD"] ? oneios_signin_store_amd_headers() : nil;
  for (NSString *name in machine) [repeat setValue:machine[name] forHTTPHeaderField:name];
  return repeat;
}

// Apple also answers a sign-in it did not take with an empty 200 (docs/sapd.md).
long front_door_status(id response, id data, NSError *error) {
  const long status = oneios_answer_status(response, error);
  const BOOL empty = ![data isKindOfClass:[NSData class]] || [data length] == 0;
  return status == 200 && !error && empty ? 204 : status;
}

IMP g_orig_session;
BOOL g_h_session;

id hook_session(id self, SEL _cmd, id configuration, id delegate, id queue) {
  static const SEL set = sel_registerName("set_allowsHTTP3:");
  id own = [configuration copy];
  if ([own respondsToSelector:set]) reinterpret_cast<void (*)(id, SEL, BOOL)>(objc_msgSend)(own, set, NO);
  return reinterpret_cast<id (*)(id, SEL, id, id, id)>(g_orig_session)(self, _cmd, own, delegate, queue);
}

}  // namespace

BOOL oneios_store_signin_activate(NSError **error) {
  static const char *const kArgs[] = {"@", ":", "@", "@", "@"};
  const char *name = getprogname();
  if (!name || strcmp(name, "accountsd")) return YES;
  return oneios_signin_replace_method(object_getClass([NSURLSession class]),
                                      "sessionWithConfiguration:delegate:delegateQueue:", "@", kArgs, 5,
                                      reinterpret_cast<IMP>(hook_session), &g_orig_session, &g_h_session,
                                      @"+[NSURLSession sessionWithConfiguration:delegate:delegateQueue:]", error);
}

NSString *const oneios_store_signin_user_agent =
    @"Configurator/2.21 (Macintosh; OS X 27.0.1; 26A434) AppleWebKit/0625.2.5.11.6";

id oneios_store_signin_completion(id session, id request, id completionHandler) {
  NSURL *url = [request isKindOfClass:[NSURLRequest class]] ? [request URL] : nil;
  if (!completionHandler || !oneios_store_is_signin_url_c(url.host.UTF8String, url.path.UTF8String) ||
      !takes_result_and_error(completionHandler))
    return completionHandler;
  void (^done)(id, id) = [completionHandler copy];
  const BOOL may_repeat = [session respondsToSelector:@selector(dataTaskPromiseWithRequest:)];
  NSURLRequest *sent = [request copy];
  return [^(id result, id error) {
    id response = property(result, @"response");
    id data = property(result, @"data");
    oneios_signin_note_answer(@"store sign-in", response, data, error);
    // An empty 204 comes without an error, and iOS then just shows the choice of sign-in method again.
    const int delay = may_repeat ? next_repeat(front_door_status(response, data, error)) : -1;
    if (delay < 0) {
      done(result, error);
      return;
    }
    oneios_signin_note([NSString stringWithFormat:@"store sign-in: sent again in %d s", delay]);
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, delay * static_cast<int64_t>(NSEC_PER_SEC)),
                   dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
                     id<OneiOSStorePromise> promise = [session dataTaskPromiseWithRequest:repeat_of(sent)];
                     if (![promise respondsToSelector:@selector(addFinishBlock:)]) {
                       done(result, error);
                       return;
                     }
                     // The promise only holds the session weakly.
                     __block id kept = session;
                     [promise addFinishBlock:^(id again, NSError *failure) {
                       (void)kept;
                       kept = nil;
                       done(again, failure);
                     }];
                   });
  } copy];
}

#endif /* __APPLE__ && __OBJC__ */
