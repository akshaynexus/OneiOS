/* SPDX-License-Identifier: BSD-2-Clause-Patent */
#pragma once

#ifdef __OBJC__
#import <Foundation/Foundation.h>

#ifdef __cplusplus
extern "C" {
#endif

/* The store sign-in's address for a Mac store client, from the plain one iOS uses. */
NSURL *oneios_store_signin_url(NSURL *plain);

/* The completion handler of an AMSURLSession task, wrapped when `request` is the store sign-in: Apple's answer is
 * recorded, and a refusal that did not look at the account is followed by one more request on `session`. Any other
 * request's handler, or one that does not take (result, error), comes back as it is. */
id oneios_store_signin_completion(id session, id request, id completionHandler);

#ifdef __cplusplus
}
#endif
#endif
