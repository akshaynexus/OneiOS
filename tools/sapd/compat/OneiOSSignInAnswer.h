/* SPDX-License-Identifier: BSD-2-Clause-Patent */
#pragma once

#ifdef __OBJC__
#import <Foundation/Foundation.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Record what Apple answered to a sign-in request, in iOS's log and in sapd's (oneios_signin_note): the status, the
 * names of the body's keys and its error codes. Never another value: the body can hold account data and tokens
 * (oneios_answer_code_is_loggable_c in OneiOSCompatLogic.h decides). */
void oneios_signin_note_answer(NSString *what, id response, id data, NSError *error);

/* The completion handler of an AMSURLSession task, wrapped to record the answer when `request` is the store sign-in;
 * any other request's handler, or one that does not take (result, error), comes back as it is. */
id oneios_store_signin_observed(id request, id completionHandler);

#ifdef __cplusplus
}
#endif
#endif
