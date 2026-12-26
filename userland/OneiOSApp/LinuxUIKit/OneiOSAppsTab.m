// SPDX-License-Identifier: MIT
//
// The OneiOS app's "Apps" tab.
//
// The list, install menu (IPA file / URL), search, per-app action sheet, details and uninstall flow are adapted from
// TrollStore's TSAppTableViewController and TSInstallationController (https://github.com/opa334/TrollStore at
// 88424f683b2a08f34a3f88985f790f97d84ce1df):
//
//   Copyright (c) 2022-2026 Lars Fröder (opa334). Licensed under the MIT License; the full notice is in
//   LICENSE.TrollStore next to this file and must stay with copies of this code.
//
// What is different here: no CoreTrust/AMFI bypass, no root helper, no persona spawn, no persistence helper, no ldid,
// no JIT or registration switching. Every operation is a request to OneiOS's own installer daemon, `oneios-ipa watch`
// (userland/store, launched by appwatch.conf on 127.0.0.1:8098):
//   GET  /apps                       list (LaunchServices user apps, JSON) - used for version/name when present
//   POST /install[?mode=user|system]  (IPA as body)  unpack, ad-hoc sign + trust, direct container install, LaunchServices
//                                    register. mode=system (default): System app, with the /Applications fallback;
//                                    mode=user: User app kept only in its bundle container (needs lsd to accept the
//                                    registration; the reply carries a "note" when it did not).
//   POST /uninstall?id=BUNDLE_ID     remove the record, every container of the id and, for a System install, its
//                                    copy in /Applications (otherwise lsd would bring it back at its next rebuild)
//   POST /uicache                    re-register /var/jb/Applications (Sileo etc.)
// Apps installed that way carry the `_OneiOSStore` marker in their bundle container (ONEIOS_STORE_MARKER), and this tab
// lists exactly those, as TrollStore lists `_TrollStore` containers.

#import "OneiOSAppsTab.h"

#import <QuartzCore/QuartzCore.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <objc/message.h>

#define OIA_SERVICE @"http://127.0.0.1:8098"
#define OIA_BUNDLE_ROOT @"/private/var/containers/Bundle/Application"
#define OIA_MARKER @"_OneiOSStore"

// ---------------------------------------------------------------------------------------------------------------------
// Installer client
// ---------------------------------------------------------------------------------------------------------------------

typedef void (^OIAResult)(BOOL ok, NSString *message);

static NSString *OIAEscape(NSString *s) {
    return [s stringByAddingPercentEncodingWithAllowedCharacters:[NSCharacterSet URLQueryAllowedCharacterSet]] ?: @"";
}

// One request to oneios-ipa; the completion runs on the main queue. A JSON body {"ok":true,...} or an HTTP 200 is
// success; otherwise the response text (oneios-ipa's error) is the message.
static void OIARequest(NSString *method, NSString *pathAndQuery, NSURL *bodyFile, NSTimeInterval timeout, OIAResult done) {
    NSMutableURLRequest *req = [NSMutableURLRequest requestWithURL:[NSURL URLWithString:[OIA_SERVICE stringByAppendingString:pathAndQuery]]];
    req.HTTPMethod = method;
    req.timeoutInterval = timeout;
    NSURLSessionConfiguration *cfg = [NSURLSessionConfiguration ephemeralSessionConfiguration];
    cfg.timeoutIntervalForRequest = timeout;
    cfg.timeoutIntervalForResource = timeout;
    NSURLSession *session = [NSURLSession sessionWithConfiguration:cfg];
    void (^finish)(NSData *, NSURLResponse *, NSError *) = ^(NSData *data, NSURLResponse *resp, NSError *error) {
        NSInteger status = [resp isKindOfClass:[NSHTTPURLResponse class]] ? ((NSHTTPURLResponse *)resp).statusCode : 0;
        NSString *text = data.length ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : nil;
        BOOL ok = status == 200;
        NSString *message = text.length ? text
                            : status ? [NSString stringWithFormat:@"HTTP %ld", (long)status]
                                     : (error.localizedDescription ?: @"The OneiOS installer (oneios-ipa) did not answer.");
        [session finishTasksAndInvalidate];
        dispatch_async(dispatch_get_main_queue(), ^{
            done(ok, [message stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]]);
        });
    };
    NSURLSessionTask *task = bodyFile ? [session uploadTaskWithRequest:req fromFile:bodyFile completionHandler:finish]
                                      : [session dataTaskWithRequest:req completionHandler:finish];
    [task resume];
}

// ---------------------------------------------------------------------------------------------------------------------
// Model: one installed app (TrollStore's TSAppInfo, the basic-info part)
// ---------------------------------------------------------------------------------------------------------------------

@interface OneiOSAppEntry : NSObject
@property(nonatomic, copy) NSString *bundlePath;
@property(nonatomic, copy) NSString *bundleIdentifier;
@property(nonatomic, copy) NSString *displayName;
@property(nonatomic, copy) NSString *version;
@property(nonatomic, copy) NSString *containerUUID;
@property(nonatomic, copy) NSString *installType; // @"User", @"User (not registered)" or @"System"; from the marker's content
@end

@implementation OneiOSAppEntry
@end

static NSArray<OneiOSAppEntry *> *OIAInstalledApps(void) {
    NSFileManager *fm = [NSFileManager defaultManager];
    NSMutableArray<OneiOSAppEntry *> *apps = [NSMutableArray array];
    for (NSString *uuid in [fm contentsOfDirectoryAtPath:OIA_BUNDLE_ROOT error:nil]) {
        NSString *container = [OIA_BUNDLE_ROOT stringByAppendingPathComponent:uuid];
        NSString *markerPath = [container stringByAppendingPathComponent:OIA_MARKER];
        if (![fm fileExistsAtPath:markerPath]) {
            continue;
        }
        // The marker holds "user", "user unregistered" or "system"; an empty one comes from an older build (= System).
        NSString *markerText = [[NSString alloc] initWithData:[NSData dataWithContentsOfFile:markerPath] encoding:NSUTF8StringEncoding] ?: @"";
        NSString *installType = [markerText hasPrefix:@"user"] ? ([markerText containsString:@"unregistered"] ? @"User (not registered)" : @"User") : @"System";
        for (NSString *name in [fm contentsOfDirectoryAtPath:container error:nil]) {
            if (![name.pathExtension isEqualToString:@"app"]) {
                continue;
            }
            NSString *path = [container stringByAppendingPathComponent:name];
            NSDictionary *info = [NSDictionary dictionaryWithContentsOfFile:[path stringByAppendingPathComponent:@"Info.plist"]];
            OneiOSAppEntry *e = [OneiOSAppEntry new];
            e.bundlePath = path;
            e.containerUUID = uuid;
            e.installType = installType;
            e.bundleIdentifier = info[@"CFBundleIdentifier"];
            e.displayName = info[@"CFBundleDisplayName"] ?: info[@"CFBundleName"] ?: name.stringByDeletingPathExtension;
            e.version = info[@"CFBundleShortVersionString"] ?: info[@"CFBundleVersion"] ?: @"?";
            if (e.bundleIdentifier) {
                [apps addObject:e];
            }
        }
    }
    [apps sortUsingComparator:^NSComparisonResult(OneiOSAppEntry *a, OneiOSAppEntry *b) {
        return [a.displayName localizedStandardCompare:b.displayName];
    }];
    return apps;
}

// The home-screen icon, as TrollStore draws it (+[UIImage _applicationIconImageForBundleIdentifier:format:scale:], a
// private UIKit method looked up at run time).
static UIImage *OIAIcon(NSString *bundleID) {
    SEL sel = NSSelectorFromString(@"_applicationIconImageForBundleIdentifier:format:scale:");
    if (![UIImage respondsToSelector:sel]) {
        return nil;
    }
    UIImage *(*send)(id, SEL, NSString *, NSInteger, double) = (UIImage * (*)(id, SEL, NSString *, NSInteger, double)) objc_msgSend;
    // The scale of the current traits (UIScreen.mainScreen is deprecated as of iOS 26).
    CGFloat scale = UITraitCollection.currentTraitCollection.displayScale;
    return send([UIImage class], sel, bundleID, 10, scale > 0 ? scale : 3.0);
}

static UIImage *OIAResize(UIImage *image, CGSize size) {
    if (!image) {
        return nil;
    }
    UIGraphicsImageRenderer *r = [[UIGraphicsImageRenderer alloc] initWithSize:size];
    return [r imageWithActions:^(UIGraphicsImageRendererContext *ctx) {
        (void)ctx;
        [image drawInRect:CGRectMake(0, 0, size.width, size.height)];
    }];
}

// The SYSTEM / USER badge on each row. System: a System-type app (a copy in /Applications, no Delete App in iOS).
// User: a normal user app. "User, not registered": installed, but LaunchServices has not accepted its registration.
static UIView *OIABadge(NSString *installType) {
    NSString *text = @"SYSTEM";
    UIColor *color = UIColor.systemOrangeColor;
    if ([installType hasPrefix:@"User"]) {
        BOOL pending = [installType containsString:@"not registered"];
        text = pending ? @"USER \u00B7 NOT REGISTERED" : @"USER";
        color = pending ? UIColor.systemGrayColor : UIColor.systemBlueColor;
    }
    UILabel *label = [[UILabel alloc] init];
    label.text = text;
    label.font = [UIFont systemFontOfSize:10 weight:UIFontWeightBold];
    label.textColor = color;
    label.textAlignment = NSTextAlignmentCenter;
    label.backgroundColor = [color colorWithAlphaComponent:0.16];
    label.layer.cornerRadius = 5;
    label.layer.cornerCurve = kCACornerCurveContinuous;
    label.layer.masksToBounds = YES;
    CGSize size = [label sizeThatFits:CGSizeMake(200, 20)];
    label.frame = CGRectMake(0, 0, ceil(size.width) + 12, 18);
    label.accessibilityLabel = [NSString stringWithFormat:@"%@ app", [text capitalizedString]];
    return label;
}

// ---------------------------------------------------------------------------------------------------------------------
// The tab
// ---------------------------------------------------------------------------------------------------------------------

@interface OneiOSAppsViewController () <UISearchResultsUpdating, UIDocumentPickerDelegate>
@end

@implementation OneiOSAppsViewController {
    NSArray<OneiOSAppEntry *> *_apps;
    NSArray<OneiOSAppEntry *> *_shown;
    NSMutableDictionary<NSString *, UIImage *> *_icons;
    UIImage *_placeholder;
    UISearchController *_search;
    NSString *_searchKey;
}

- (instancetype)init {
    self = [super initWithStyle:UITableViewStyleInsetGrouped];
    if (self) {
        self.title = @"Apps";
        // Proves which binary is running: a stale installed copy shows no such line (or no Apps tab at all).
        self.navigationItem.prompt = [NSString stringWithFormat:@"Installer 127.0.0.1:8098 \u00b7 build %s %s", __DATE__, __TIME__];
        _icons = [NSMutableDictionary dictionary];
        _placeholder = OIAResize([UIImage systemImageNamed:@"app.dashed"], CGSizeMake(29, 29));
    }
    return self;
}

- (void)viewDidLoad {
    [super viewDidLoad];
    [self setUpInstallMenu];
    _search = [[UISearchController alloc] initWithSearchResultsController:nil];
    _search.searchResultsUpdater = self;
    _search.obscuresBackgroundDuringPresentation = NO;
    self.navigationItem.searchController = _search;
    self.navigationItem.hidesSearchBarWhenScrolling = YES;
    UIRefreshControl *refresh = [UIRefreshControl new];
    [refresh addTarget:self action:@selector(pulledToRefresh:) forControlEvents:UIControlEventValueChanged];
    self.refreshControl = refresh;
    [self reload];
}

- (void)viewWillAppear:(BOOL)animated {
    [super viewWillAppear:animated];
    [self reload];
}

- (void)pulledToRefresh:(UIRefreshControl *)control {
    [self reload];
    [control endRefreshing];
}

- (void)reload {
    _apps = OIAInstalledApps();
    [self applySearch];
}

- (void)applySearch {
    if (_searchKey.length) {
        NSPredicate *p = [NSPredicate predicateWithBlock:^BOOL(OneiOSAppEntry *e, NSDictionary *b) {
            (void)b;
            return [e.displayName localizedCaseInsensitiveContainsString:self->_searchKey] ||
                   [e.bundleIdentifier localizedCaseInsensitiveContainsString:self->_searchKey];
        }];
        _shown = [_apps filteredArrayUsingPredicate:p];
    } else {
        _shown = _apps;
    }
    [self.tableView reloadData];
}

- (void)updateSearchResultsForSearchController:(UISearchController *)searchController {
    _searchKey = searchController.searchBar.text;
    [self applySearch];
}

// TrollStore's "+" menu: Install IPA File / Install from URL.
- (void)setUpInstallMenu {
    __weak typeof(self) weakSelf = self;
    UIAction *fromFile = [UIAction actionWithTitle:@"Install IPA File"
                                             image:[UIImage systemImageNamed:@"doc.badge.plus"]
                                        identifier:nil
                                           handler:^(UIAction *action) {
                                               (void)action;
                                               [weakSelf pickIPA];
                                           }];
    UIAction *fromURL = [UIAction actionWithTitle:@"Install from URL"
                                            image:[UIImage systemImageNamed:@"link.badge.plus"]
                                       identifier:nil
                                          handler:^(UIAction *action) {
                                              (void)action;
                                              [weakSelf askForURL];
                                          }];
    UIAction *refreshJB = [UIAction actionWithTitle:@"Refresh App Registrations"
                                              image:[UIImage systemImageNamed:@"arrow.clockwise"]
                                         identifier:nil
                                            handler:^(UIAction *action) {
                                                (void)action;
                                                [weakSelf refreshRegistrations];
                                            }];
    UIMenu *menu = [UIMenu menuWithChildren:@[ fromFile, fromURL, refreshJB ]];
    self.navigationItem.rightBarButtonItem = [[UIBarButtonItem alloc] initWithImage:[UIImage systemImageNamed:@"plus"] menu:menu];
}

- (void)pickIPA {
    UTType *ipa = [UTType typeWithIdentifier:@"com.apple.itunes.ipa"] ?: [UTType typeWithFilenameExtension:@"ipa"];
    NSMutableArray<UTType *> *types = [NSMutableArray array];
    if (ipa) {
        [types addObject:ipa];
    }
    UTType *tipa = [UTType typeWithFilenameExtension:@"tipa"];
    if (tipa) {
        [types addObject:tipa];
    }
    if (!types.count) {
        [types addObject:UTTypeData];
    }
    UIDocumentPickerViewController *picker = [[UIDocumentPickerViewController alloc] initForOpeningContentTypes:types asCopy:YES];
    picker.delegate = self;
    picker.allowsMultipleSelection = NO;
    [self presentViewController:picker animated:YES completion:nil];
}

- (void)documentPicker:(UIDocumentPickerViewController *)controller didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    (void)controller;
    NSURL *url = urls.firstObject;
    if (url) {
        [self askInstallMode:^(NSString *mode) {
            [self installFile:url name:url.lastPathComponent mode:mode];
        }];
    }
}

// "Install as User" / "Install as System": the choice goes to the installer as /install?mode=user|system.
- (void)askInstallMode:(void (^)(NSString *mode))chosen {
    dispatch_async(dispatch_get_main_queue(), ^{ // after the picker / URL alert has gone
        [self presentInstallModeSheet:chosen];
    });
}

- (void)presentInstallModeSheet:(void (^)(NSString *mode))chosen {
    UIAlertController *sheet = [UIAlertController alertControllerWithTitle:@"Install App"
                                                                   message:@"User: a normal user app, registered the way installd does it; it can be deleted from the home screen. System: a system app, with a copy in /Applications."
                                                            preferredStyle:UIAlertControllerStyleActionSheet];
    [sheet addAction:[UIAlertAction actionWithTitle:@"Install as User" style:UIAlertActionStyleDefault handler:^(UIAlertAction *a) {
               (void)a;
               chosen(@"user");
           }]];
    [sheet addAction:[UIAlertAction actionWithTitle:@"Install as System" style:UIAlertActionStyleDefault handler:^(UIAlertAction *a) {
               (void)a;
               chosen(@"system");
           }]];
    [sheet addAction:[UIAlertAction actionWithTitle:@"Cancel" style:UIAlertActionStyleCancel handler:nil]];
    sheet.popoverPresentationController.barButtonItem = self.navigationItem.rightBarButtonItem;
    if (!sheet.popoverPresentationController.barButtonItem) {
        sheet.popoverPresentationController.sourceView = self.view;
        sheet.popoverPresentationController.sourceRect = CGRectMake(CGRectGetMidX(self.view.bounds), CGRectGetMidY(self.view.bounds), 1, 1);
    }
    [self presentViewController:sheet animated:YES completion:nil];
}

- (void)askForURL {
    UIAlertController *alert = [UIAlertController alertControllerWithTitle:@"Install from URL"
                                                                   message:nil
                                                            preferredStyle:UIAlertControllerStyleAlert];
    [alert addTextFieldWithConfigurationHandler:^(UITextField *field) {
        field.placeholder = @"https://example.com/app.ipa";
        field.keyboardType = UIKeyboardTypeURL;
        field.autocapitalizationType = UITextAutocapitalizationTypeNone;
        field.autocorrectionType = UITextAutocorrectionTypeNo;
    }];
    __weak typeof(self) weakSelf = self;
    [alert addAction:[UIAlertAction actionWithTitle:@"Install"
                                              style:UIAlertActionStyleDefault
                                            handler:^(UIAlertAction *action) {
                                                (void)action;
                                                NSURL *url = [NSURL URLWithString:alert.textFields.firstObject.text ?: @""];
                                                if (url.scheme.length) {
                                                    [weakSelf askInstallMode:^(NSString *mode) {
                                                        [weakSelf downloadAndInstall:url mode:mode];
                                                    }];
                                                }
                                            }]];
    [alert addAction:[UIAlertAction actionWithTitle:@"Cancel" style:UIAlertActionStyleCancel handler:nil]];
    [self presentViewController:alert animated:YES completion:nil];
}

- (UIAlertController *)showProgress:(NSString *)title {
    UIAlertController *progress = [UIAlertController alertControllerWithTitle:title message:@"\n" preferredStyle:UIAlertControllerStyleAlert];
    UIActivityIndicatorView *spinner = [[UIActivityIndicatorView alloc] initWithActivityIndicatorStyle:UIActivityIndicatorViewStyleMedium];
    spinner.translatesAutoresizingMaskIntoConstraints = NO;
    [spinner startAnimating];
    [progress.view addSubview:spinner];
    [NSLayoutConstraint activateConstraints:@[
        [spinner.centerXAnchor constraintEqualToAnchor:progress.view.centerXAnchor],
        [spinner.bottomAnchor constraintEqualToAnchor:progress.view.bottomAnchor constant:-20],
    ]];
    [self presentViewController:progress animated:YES completion:nil];
    return progress;
}

- (void)finishProgress:(UIAlertController *)progress title:(NSString *)title ok:(BOOL)ok message:(NSString *)message {
    [progress dismissViewControllerAnimated:YES
                                 completion:^{
                                     [self reload];
                                     if (ok) {
                                         return;
                                     }
                                     UIAlertController *err = [UIAlertController alertControllerWithTitle:title
                                                                                                  message:message
                                                                                           preferredStyle:UIAlertControllerStyleAlert];
                                     [err addAction:[UIAlertAction actionWithTitle:@"Close" style:UIAlertActionStyleDefault handler:nil]];
                                     [self presentViewController:err animated:YES completion:nil];
                                 }];
}

// The installer's 200 reply is JSON {"ok":true,"mode":...,"registered":bool,"note":"..."}. A User install that lsd would
// not register is still ok (the files are in place); its note is shown, as is any other note, instead of a silent success.
- (void)finishInstall:(UIAlertController *)progress ok:(BOOL)ok message:(NSString *)message mode:(NSString *)mode {
    NSString *note = nil;
    if (ok) {
        id json = [NSJSONSerialization JSONObjectWithData:[message dataUsingEncoding:NSUTF8StringEncoding] ?: [NSData data] options:0 error:nil];
        if ([json isKindOfClass:[NSDictionary class]]) {
            id n = ((NSDictionary *)json)[@"note"];
            if ([n isKindOfClass:[NSString class]] && [(NSString *)n length]) {
                note = n;
            } else if ([((NSDictionary *)json)[@"registered"] isEqual:@NO]) {
                note = @"Installed but not registered with LaunchServices.";
            }
        }
    }
    if (!note) {
        [self finishProgress:progress title:@"Install Failed" ok:ok message:message];
        return;
    }
    NSString *title = [mode isEqualToString:@"user"] ? @"Installed as User (not registered)" : @"Installed (not registered)";
    [self finishProgress:progress title:title ok:NO message:note];
}

- (void)installFile:(NSURL *)file name:(NSString *)name mode:(NSString *)mode {
    UIAlertController *progress = [self showProgress:[NSString stringWithFormat:@"Installing %@ as %@", name, mode]];
    OIARequest(@"POST", [@"/install?mode=" stringByAppendingString:OIAEscape(mode)], file, 900, ^(BOOL ok, NSString *message) {
        [self finishInstall:progress ok:ok message:message mode:mode];
    });
}

- (void)downloadAndInstall:(NSURL *)url mode:(NSString *)mode {
    UIAlertController *progress = [self showProgress:@"Downloading"];
    NSURLSessionDownloadTask *task = [[NSURLSession sharedSession]
        downloadTaskWithURL:url
          completionHandler:^(NSURL *location, NSURLResponse *response, NSError *error) {
              (void)response;
              // The downloaded file is removed when this block returns: move it to a path the installer can read.
              NSString *dest = [NSTemporaryDirectory() stringByAppendingPathComponent:[[NSUUID UUID].UUIDString stringByAppendingPathExtension:@"ipa"]];
              BOOL moved = location && [[NSFileManager defaultManager] moveItemAtURL:location toURL:[NSURL fileURLWithPath:dest] error:nil];
              dispatch_async(dispatch_get_main_queue(), ^{
                  if (!moved) {
                      [self finishProgress:progress title:@"Download Failed" ok:NO message:error.localizedDescription ?: @"No file."];
                      return;
                  }
                  progress.title = [NSString stringWithFormat:@"Installing as %@", mode];
                  OIARequest(@"POST", [@"/install?mode=" stringByAppendingString:OIAEscape(mode)], [NSURL fileURLWithPath:dest], 900, ^(BOOL ok, NSString *message) {
                      [[NSFileManager defaultManager] removeItemAtPath:dest error:nil];
                      [self finishInstall:progress ok:ok message:message mode:mode];
                  });
              });
          }];
    [task resume];
}

- (void)refreshRegistrations {
    UIAlertController *progress = [self showProgress:@"Refreshing"];
    OIARequest(@"POST", @"/uicache", nil, 300, ^(BOOL ok, NSString *message) {
        [self finishProgress:progress title:@"Refresh Failed" ok:ok message:message];
    });
}

- (void)uninstall:(OneiOSAppEntry *)app {
    UIAlertController *confirm = [UIAlertController
        alertControllerWithTitle:@"Confirm Uninstallation"
                         message:[NSString stringWithFormat:@"Uninstalling the %@ app '%@' will delete the app%@ and all data associated with it.",
                                                            [app.installType hasPrefix:@"User"] ? @"user" : @"system", app.displayName,
                                                            [app.installType hasPrefix:@"User"] ? @"" : @", its copy in /Applications"]
                  preferredStyle:UIAlertControllerStyleAlert];
    [confirm addAction:[UIAlertAction actionWithTitle:@"Uninstall"
                                                style:UIAlertActionStyleDestructive
                                              handler:^(UIAlertAction *action) {
                                                  (void)action;
                                                  UIAlertController *progress = [self showProgress:@"Uninstalling"];
                                                  OIARequest(@"POST", [@"/uninstall?id=" stringByAppendingString:OIAEscape(app.bundleIdentifier)], nil, 120,
                                                             ^(BOOL ok, NSString *message) {
                                                                 [self->_icons removeObjectForKey:app.bundleIdentifier];
                                                                 [self finishProgress:progress title:@"Uninstall Failed" ok:ok message:message];
                                                             });
                                              }]];
    [confirm addAction:[UIAlertAction actionWithTitle:@"Cancel" style:UIAlertActionStyleCancel handler:nil]];
    [self presentViewController:confirm animated:YES completion:nil];
}

- (void)open:(OneiOSAppEntry *)app {
    Class ws = NSClassFromString(@"LSApplicationWorkspace");
    id workspace = [ws respondsToSelector:NSSelectorFromString(@"defaultWorkspace")] ? ((id(*)(id, SEL))objc_msgSend)(ws, NSSelectorFromString(@"defaultWorkspace")) : nil;
    SEL openSel = NSSelectorFromString(@"openApplicationWithBundleID:");
    BOOL opened = workspace && [workspace respondsToSelector:openSel] && ((BOOL(*)(id, SEL, NSString *))objc_msgSend)(workspace, openSel, app.bundleIdentifier);
    if (!opened) {
        UIAlertController *err = [UIAlertController alertControllerWithTitle:@"Unable to Open"
                                                                     message:[NSString stringWithFormat:@"%@ did not open.", app.displayName]
                                                              preferredStyle:UIAlertControllerStyleAlert];
        [err addAction:[UIAlertAction actionWithTitle:@"Close" style:UIAlertActionStyleDefault handler:nil]];
        [self presentViewController:err animated:YES completion:nil];
    }
}

- (void)showDetails:(OneiOSAppEntry *)app {
    NSString *text = [NSString stringWithFormat:@"Version %@\n%@\nInstalled as %@\n\nBundle container %@\n%@", app.version, app.bundleIdentifier,
                                                app.installType ?: @"System", app.containerUUID, app.bundlePath.lastPathComponent];
    UIAlertController *details = [UIAlertController alertControllerWithTitle:app.displayName message:text preferredStyle:UIAlertControllerStyleAlert];
    [details addAction:[UIAlertAction actionWithTitle:@"Close" style:UIAlertActionStyleDefault handler:nil]];
    [self presentViewController:details animated:YES completion:nil];
}

// ---- table --------------------------------------------------------------------------------------------------------

- (NSInteger)tableView:(UITableView *)tableView numberOfRowsInSection:(NSInteger)section {
    (void)tableView;
    (void)section;
    return (NSInteger)_shown.count;
}

- (NSString *)tableView:(UITableView *)tableView titleForFooterInSection:(NSInteger)section {
    (void)tableView;
    (void)section;
    return _apps.count ? nil : @"Apps you install from an IPA file or URL appear here. Unencrypted IPAs only.";
}

- (UITableViewCell *)tableView:(UITableView *)tableView cellForRowAtIndexPath:(NSIndexPath *)indexPath {
    UITableViewCell *cell = [tableView dequeueReusableCellWithIdentifier:@"OneiOSAppCell"];
    if (!cell) {
        cell = [[UITableViewCell alloc] initWithStyle:UITableViewCellStyleSubtitle reuseIdentifier:@"OneiOSAppCell"];
    }
    if ((NSUInteger)indexPath.row >= _shown.count) {
        return cell;
    }
    OneiOSAppEntry *app = _shown[(NSUInteger)indexPath.row];
    cell.textLabel.text = app.displayName;
    cell.detailTextLabel.text = [NSString stringWithFormat:@"%@ • %@", app.version, app.bundleIdentifier];
    cell.detailTextLabel.textColor = UIColor.secondaryLabelColor;
    cell.accessoryView = OIABadge(app.installType ?: @"System");
    cell.imageView.layer.borderWidth = 1;
    cell.imageView.layer.borderColor = [UIColor.labelColor colorWithAlphaComponent:0.1].CGColor;
    cell.imageView.layer.cornerRadius = 7;
    cell.imageView.layer.cornerCurve = kCACornerCurveContinuous;
    cell.imageView.layer.masksToBounds = YES;
    UIImage *icon = _icons[app.bundleIdentifier];
    cell.imageView.image = icon ?: _placeholder;
    if (!icon) {
        NSString *bid = app.bundleIdentifier;
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
            UIImage *loaded = OIAResize(OIAIcon(bid), CGSizeMake(29, 29));
            if (!loaded) {
                return;
            }
            dispatch_async(dispatch_get_main_queue(), ^{
                self->_icons[bid] = loaded;
                NSUInteger row = [self->_shown indexOfObjectPassingTest:^BOOL(OneiOSAppEntry *e, NSUInteger i, BOOL *stop) {
                    (void)i;
                    (void)stop;
                    return [e.bundleIdentifier isEqualToString:bid];
                }];
                if (row != NSNotFound) {
                    [tableView reloadRowsAtIndexPaths:@[ [NSIndexPath indexPathForRow:(NSInteger)row inSection:0] ]
                                     withRowAnimation:UITableViewRowAnimationNone];
                }
            });
        });
    }
    return cell;
}

- (UISwipeActionsConfiguration *)tableView:(UITableView *)tableView trailingSwipeActionsConfigurationForRowAtIndexPath:(NSIndexPath *)indexPath {
    (void)tableView;
    OneiOSAppEntry *app = _shown[(NSUInteger)indexPath.row];
    UIContextualAction *remove = [UIContextualAction contextualActionWithStyle:UIContextualActionStyleDestructive
                                                                         title:@"Uninstall"
                                                                       handler:^(UIContextualAction *action, UIView *view, void (^done)(BOOL)) {
                                                                           (void)action;
                                                                           (void)view;
                                                                           [self uninstall:app];
                                                                           done(YES);
                                                                       }];
    return [UISwipeActionsConfiguration configurationWithActions:@[ remove ]];
}

// TrollStore's per-app sheet: Open, Show Details, Uninstall App.
- (void)tableView:(UITableView *)tableView didSelectRowAtIndexPath:(NSIndexPath *)indexPath {
    OneiOSAppEntry *app = _shown[(NSUInteger)indexPath.row];
    UIAlertController *sheet = [UIAlertController alertControllerWithTitle:app.displayName
                                                                   message:[NSString stringWithFormat:@"%@ • %@ • %@ app", app.version, app.bundleIdentifier,
                                                                                            [app.installType hasPrefix:@"User"] ? @"User" : @"System"]
                                                            preferredStyle:UIAlertControllerStyleActionSheet];
    [sheet addAction:[UIAlertAction actionWithTitle:@"Open" style:UIAlertActionStyleDefault handler:^(UIAlertAction *a) {
               (void)a;
               [self open:app];
           }]];
    [sheet addAction:[UIAlertAction actionWithTitle:@"Show Details" style:UIAlertActionStyleDefault handler:^(UIAlertAction *a) {
               (void)a;
               [self showDetails:app];
           }]];
    [sheet addAction:[UIAlertAction actionWithTitle:@"Uninstall App" style:UIAlertActionStyleDestructive handler:^(UIAlertAction *a) {
               (void)a;
               [self uninstall:app];
           }]];
    [sheet addAction:[UIAlertAction actionWithTitle:@"Cancel" style:UIAlertActionStyleCancel handler:nil]];
    UITableViewCell *cell = [tableView cellForRowAtIndexPath:indexPath];
    sheet.popoverPresentationController.sourceView = cell ?: tableView;
    sheet.popoverPresentationController.sourceRect = cell ? cell.bounds : CGRectZero;
    [tableView deselectRowAtIndexPath:indexPath animated:YES];
    [self presentViewController:sheet animated:YES completion:nil];
}

@end
