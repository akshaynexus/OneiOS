/* SPDX-License-Identifier: BSD-2-Clause-Patent */
#pragma once

#ifdef __OBJC__
#import <Foundation/Foundation.h>

#ifdef __cplusplus
extern "C" {
#endif

/* The store sign-in's user agent at iOS's own address: Apple Configurator's. At .../fast it is the Mac App Store's. */
extern NSString *const oneios_store_signin_user_agent;

/* The completion handler of an AMSURLSession task, wrapped when `request` is the store sign-in: Apple's answer is
 * recorded, and a refusal that did not look at the account is followed by a few more requests on `session`. Any other
 * request's handler, or one that does not take (result, error), comes back as it is. */
id oneios_store_signin_completion(id session, id request, id completionHandler);

/* accountsd, which sends the store sign-in, makes its URL sessions without HTTP/3. Other processes are left alone. */
BOOL oneios_store_signin_activate(NSError **error);

#ifdef __cplusplus
}
#endif
#endif
