// SPDX-License-Identifier: BSD-2-Clause-Patent
//
// What Apple answers to the two sign-in requests. iOS logs it as <private>, and the end of its log is lost when the
// session is stopped soon after, so the answer also goes to sapd's log.

#if defined(__APPLE__) && defined(__OBJC__)

#import "OneiOSSignInAnswer.h"

#import <dlfcn.h>

#import "OneiOSCompatLogic.h"
#import "OneiOSSignInCompat.h"

namespace {

constexpr NSUInteger kMaxBody = 256 * 1024;
constexpr NSUInteger kMaxNames = 24;

id decoded_body(id data) {
  if (![data isKindOfClass:[NSData class]] || [data length] == 0 || [data length] > kMaxBody) return nil;
  return [NSPropertyListSerialization propertyListWithData:data options:0 format:NULL error:NULL]
             ?: [NSJSONSerialization JSONObjectWithData:data options:0 error:NULL];
}

NSString *key_names(id body) {
  if (![body isKindOfClass:[NSDictionary class]]) return @"none";
  NSMutableArray *names = [NSMutableArray array];
  for (id key in body) {
    if (names.count == kMaxNames) break;
    BOOL loggable = [key isKindOfClass:[NSString class]] && oneios_answer_code_is_loggable_c([key UTF8String]);
    [names addObject:loggable ? key : @"?"];
  }
  return [[names sortedArrayUsingSelector:@selector(compare:)] componentsJoinedByString:@","];
}

// The error codes, also those one or two levels down ({"service_errors": [{"code": ...}]}).
void collect_codes(id value, int depth, NSMutableArray *codes) {
  if ([value isKindOfClass:[NSArray class]] && depth > 0) {
    for (id item in value) collect_codes(item, depth - 1, codes);
  }
  if (![value isKindOfClass:[NSDictionary class]]) return;
  for (id key in value) {
    if (codes.count == kMaxNames) return;
    if (![key isKindOfClass:[NSString class]]) continue;
    id item = value[key];
    if ([item isKindOfClass:[NSArray class]] || [item isKindOfClass:[NSDictionary class]]) {
      if (depth > 0) collect_codes(item, depth - 1, codes);
      continue;
    }
    if (!oneios_answer_key_is_code_c([key UTF8String])) continue;
    NSString *text = [item description];
    [codes addObject:[NSString stringWithFormat:@"%@=%@", key,
                                                oneios_answer_code_is_loggable_c(text.UTF8String) ? text : @"?"]];
  }
}

NSString *error_chain(NSError *error) {
  NSMutableArray *chain = [NSMutableArray array];
  for (NSError *e = error; [e isKindOfClass:[NSError class]] && chain.count < 4; e = e.userInfo[NSUnderlyingErrorKey])
    [chain addObject:[NSString stringWithFormat:@"%@/%ld", e.domain, (long)e.code]];
  return chain.count ? [chain componentsJoinedByString:@" < "] : @"none";
}

NSString *header(NSHTTPURLResponse *http, NSString *name) {
  NSString *value = [http valueForHTTPHeaderField:name];
  if (!value) return @"none";
  return oneios_answer_code_is_loggable_c(value.UTF8String) ? value : @"?";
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

}  // namespace

void oneios_signin_note_answer(NSString *what, id response, id data, NSError *error) {
  NSHTTPURLResponse *http = [response isKindOfClass:[NSHTTPURLResponse class]] ? response : nil;
  id body = decoded_body(data);
  NSMutableArray *codes = [NSMutableArray array];
  collect_codes(body, 2, codes);
  oneios_signin_note([NSString
      stringWithFormat:@"%@: HTTP %ld bytes=%lu reason=%@ nac=%@ keys=[%@] codes=[%@] error=%@", what,
                       (long)http.statusCode,
                       (unsigned long)([data isKindOfClass:[NSData class]] ? [data length] : 0),
                       header(http, @"x-apple-reason-code"), header(http, @"X-MMe-Nas-Error"), key_names(body),
                       [codes componentsJoinedByString:@" "], error_chain(error)]);
}

id oneios_store_signin_observed(id request, id completionHandler) {
  NSURL *url = [request isKindOfClass:[NSURLRequest class]] ? [request URL] : nil;
  if (!completionHandler || !oneios_store_is_signin_url_c(url.host.UTF8String, url.path.UTF8String) ||
      !takes_result_and_error(completionHandler))
    return completionHandler;
  void (^done)(id, id) = [completionHandler copy];
  return [^(id result, id error) {
    oneios_signin_note_answer(@"store sign-in", property(result, @"response"), property(result, @"data"), error);
    done(result, error);
  } copy];
}

#endif /* __APPLE__ && __OBJC__ */
