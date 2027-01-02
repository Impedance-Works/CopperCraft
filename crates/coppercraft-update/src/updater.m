#import <Foundation/Foundation.h>

// Sparkle is optional for local builds. Resolve its updater from the bundled
// framework so those builds need neither the framework nor its headers.
@protocol CopperCraftUpdater
- (instancetype)initWithHostBundle:(NSBundle *)host applicationBundle:(NSBundle *)app userDriver:(id)driver delegate:(id)delegate;
- (BOOL)startUpdater:(NSError **)error;
- (BOOL)sessionInProgress;
- (void)checkForUpdatesInBackground;
@end

@protocol CopperCraftUpdateItem
- (NSString *)displayVersionString;
- (NSString *)title;
- (NSURL *)fileURL;
- (BOOL)isInformationOnlyUpdate;
@end

@protocol CopperCraftUpdateStage
- (NSInteger)stage;
@end

// The numbers of `mac::status` in lib.rs.
typedef enum { Unchecked, Checking, Current, Ready, Offered, Failed, Downloading } State;

// Sparkle's own: SPUUserUpdateChoice and SPUUserUpdateStage.
enum { Install = 1, Dismiss = 2 };
enum { Installing = 2 };

// Called on the main thread when the state changed, and for each STEP of a download.
static void (*changed)(void);
static const uint64_t STEP = 256 * 1024;

// Sparkle's delegate, and its user driver: it shows nothing itself, so there is never a window. The
// app draws what `state` says. Sparkle tells how far a download is only to a user driver, and only
// when it does not download by itself (SUAllowsAutomaticUpdates in scripts/bundle-macos.sh).
@interface CopperCraftUpdateDelegate : NSObject
@property(copy) NSString *feed;
@property(copy) NSString *askedFeed;
@property BOOL checked;
@property(nonatomic) State state;
// Bytes of a Downloading update; expected is 0 while the server has not said.
@property uint64_t received;
@property uint64_t expected;
// The version of a Downloading, Ready or Offered update, or why the check Failed.
@property(copy) NSString *text;
@property(copy) NSString *found;
@property(copy) NSDate *lastCheck;
@property(copy) void (^install)(void);
@end

// Sparkle says only that something went wrong; what the system said is underneath.
static NSString *reason(NSError *error) {
    for (NSError *e = error; e; e = e.userInfo[NSUnderlyingErrorKey]) {
        if ([e.domain isEqualToString:NSURLErrorDomain]) {
            return @"no connection";
        }
    }
    return error.localizedDescription;
}

@implementation CopperCraftUpdateDelegate
- (void)setState:(State)state {
    _state = state;
    if (changed) {
        changed();
    }
}

- (NSString *)feedURLStringForUpdater:(id)updater {
    self.askedFeed = self.feed;
    return self.feed;
}

- (BOOL)updater:(id)updater mayPerformUpdateCheck:(NSInteger)check error:(NSError **)error {
    self.checked = YES;
    self.found = nil;
    self.state = Checking;
    return YES;
}

// As feed.rs does on Windows: packages come from beside the feed, and not even a signed feed can point elsewhere.
- (BOOL)updater:(id)updater shouldProceedWithUpdate:(id<CopperCraftUpdateItem>)item updateCheck:(NSInteger)check error:(NSError **)error {
    NSString *packages = [NSURL URLWithString:@"releases/download/" relativeToURL:[NSURL URLWithString:self.askedFeed]].absoluteString;
    NSString *package = item.fileURL.absoluteString;
    if ([package hasPrefix:packages] && ![package containsString:@".."]) {
        return YES;
    }
    if (error) {
        *error = [NSError errorWithDomain:@"CopperCraftUpdate" code:1 userInfo:@{NSLocalizedDescriptionKey : @"the update is not where CopperCraft's downloads are"}];
    }
    return NO;
}

- (BOOL)updater:(id)updater shouldDownloadReleaseNotesForUpdate:(id)item {
    return NO;
}

- (void)updater:(id<CopperCraftUpdater>)updater didFinishUpdateCycleForUpdateCheck:(NSInteger)check error:(NSError *)error {
    BOOL newest = [error.domain isEqualToString:@"SUSparkleErrorDomain"] && error.code == 1001; // SUNoUpdateError
    if (!error || newest) {
        self.lastCheck = NSDate.date;
    }
    self.install = nil;
    if (error && !newest) {
        self.text = reason(error);
        self.state = Failed;
    } else {
        self.text = self.found;
        self.state = self.found && !newest ? Offered : Current;
    }
    // The channel was changed while this check ran.
    if (![self.askedFeed ?: self.feed isEqualToString:self.feed]) {
        dispatch_async(dispatch_get_main_queue(), ^{
            [updater checkForUpdatesInBackground];
        });
    }
}

// Sparkle waits out the rest of the hour since the last check, also over a restart. Check once at start.
- (void)updater:(id<CopperCraftUpdater>)updater willScheduleUpdateCheckAfterDelay:(NSTimeInterval)delay {
    if (!self.checked) {
        self.checked = YES;
        dispatch_async(dispatch_get_main_queue(), ^{
            [updater checkForUpdatesInBackground];
        });
    }
}

// The user driver.

- (void)showUpdatePermissionRequest:(id)request reply:(void (^)(id))reply {
    // Never asked: the bundle says that it checks.
}

- (void)showUserInitiatedUpdateCheckWithCancellation:(void (^)(void))cancellation {
}

- (void)showUpdateFoundWithAppcastItem:(id<CopperCraftUpdateItem>)item state:(id<CopperCraftUpdateStage>)state reply:(void (^)(NSInteger))reply {
    // "version+build": two betas can have one version, and the title ends in the build.
    NSString *build = [item.title componentsSeparatedByString:@" "].lastObject;
    self.found = build.length ? [NSString stringWithFormat:@"%@+%@", item.displayVersionString, build] : item.displayVersionString;
    if (item.isInformationOnlyUpdate) {
        reply(Dismiss);
    } else if (state.stage == Installing) {
        // Left over from a copy that went away before it could install. The answer would quit this one.
        [self showReadyToInstallAndRelaunch:reply];
    } else {
        reply(Install);
    }
}

- (void)showUpdateReleaseNotesWithDownloadData:(id)data {
}

- (void)showUpdateReleaseNotesFailedToDownloadWithError:(NSError *)error {
}

- (void)showUpdateNotFoundWithError:(NSError *)error acknowledgement:(void (^)(void))acknowledgement {
    acknowledgement();
}

// The update cycle ends with the same error, which sets the state.
- (void)showUpdaterError:(NSError *)error acknowledgement:(void (^)(void))acknowledgement {
    acknowledgement();
}

- (void)showDownloadInitiatedWithCancellation:(void (^)(void))cancellation {
    self.received = self.expected = 0;
    self.text = self.found;
    self.state = Downloading;
}

- (void)showDownloadDidReceiveExpectedContentLength:(uint64_t)length {
    // A server that does not say makes this 0 or -1. It can come again after a redirect.
    self.expected = length > INT64_MAX ? 0 : length;
}

- (void)showDownloadDidReceiveDataOfLength:(uint64_t)length {
    uint64_t before = self.received;
    self.received = before + length;
    if (changed && before / STEP != self.received / STEP) {
        changed();
    }
}

- (void)showDownloadDidStartExtractingUpdate {
}

- (void)showExtractionReceivedProgress:(double)progress {
}

- (void)showReadyToInstallAndRelaunch:(void (^)(NSInteger))reply {
    // Without an answer the update installs at the next quit. An explicit restart sends
    // a normal Apple quit event, which CopperCraft already handles with its
    // save-or-cancel prompt.
    self.install = ^{
        reply(Install);
    };
    self.lastCheck = NSDate.date;
    self.text = self.found;
    self.state = Ready;
}

- (void)showInstallingUpdateWithApplicationTerminated:(BOOL)terminated retryTerminatingApplication:(void (^)(void))retry {
}

- (void)showUpdateInstalledAndRelaunched:(BOOL)relaunched acknowledgement:(void (^)(void))acknowledgement {
    acknowledgement();
}

- (void)dismissUpdateInstallation {
}
@end

static id<CopperCraftUpdater> updater;
static CopperCraftUpdateDelegate *delegate;

// The feed is public: nothing here may send a key.
bool coppercraft_update_start(const char *feed, void (*on_change)(void)) {
    if (![NSThread isMainThread] || !feed) {
        return false;
    }
    if (updater) {
        delegate.feed = @(feed);
        return true;
    }

    NSURL *frameworkURL = [NSBundle.mainBundle.privateFrameworksURL URLByAppendingPathComponent:@"Sparkle.framework"];
    if (![frameworkURL checkResourceIsReachableAndReturnError:nil]) {
        return false;
    }
    NSBundle *framework = [NSBundle bundleWithURL:frameworkURL];
    NSError *error = nil;
    if (![framework loadAndReturnError:&error]) {
        NSLog(@"CopperCraft could not load its updater: %@", error.localizedDescription);
        return false;
    }
    changed = on_change;
    delegate = [CopperCraftUpdateDelegate new];
    delegate.feed = @(feed);
    id<CopperCraftUpdater> made = [(id<CopperCraftUpdater>)[NSClassFromString(@"SPUUpdater") alloc]
        initWithHostBundle:NSBundle.mainBundle applicationBundle:NSBundle.mainBundle userDriver:delegate delegate:delegate];
    if (![made startUpdater:&error]) {
        NSLog(@"CopperCraft could not start its updater: %@", error.localizedDescription);
        return false;
    }
    updater = made;
    return true;
}

// Look at the feed again, unless a check, a download or an update that is ready is under way: a check
// notices a new feed itself.
void coppercraft_update_look(void) {
    if ([NSThread isMainThread] && updater && !updater.sessionInProgress) {
        delegate.state = Checking;
        [updater checkForUpdatesInBackground];
    }
}

int coppercraft_update_state(double *checked, uint64_t *received, uint64_t *expected, char *text, size_t size) {
    if (![NSThread isMainThread] || !delegate) {
        return Unchecked;
    }
    *checked = delegate.lastCheck.timeIntervalSince1970;
    *received = delegate.received;
    *expected = delegate.expected;
    strlcpy(text, delegate.text.UTF8String ?: "", size);
    return delegate.state;
}

// Asks this app to quit, then installs the waiting update and opens the new version.
bool coppercraft_update_restart(void) {
    if (![NSThread isMainThread] || !delegate.install) {
        return false;
    }
    delegate.install();
    return true;
}
