// Safari manages its extension independently of Chrome and Firefox registration.
#import <Foundation/Foundation.h>
#import <SafariServices/SafariServices.h>

static NSString *const extensionID = @"dev.prism.manager.Safari";

// Called on a blocking worker. Start SafariServices on the main queue, and bound
// the wait so an unresponsive service never holds up the other browser rows.
int prism_safari_request(int openSettings) {
    @autoreleasepool {
        NSURL *plugins = NSBundle.mainBundle.builtInPlugInsURL;
        if (!plugins) return 0;
        NSBundle *extension = [NSBundle bundleWithURL:[plugins URLByAppendingPathComponent:@"PrismSafari.appex"]];
        if (![extension.bundleIdentifier isEqualToString:extensionID]) return 0;
        if (NSThread.isMainThread) return -1;

        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        __block int result = -1;
        dispatch_async(dispatch_get_main_queue(), ^{
            if (openSettings) {
                [SFSafariApplication showPreferencesForExtensionWithIdentifier:extensionID
                    completionHandler:^(NSError *error) {
                        result = error ? -1 : 1;
                        dispatch_semaphore_signal(done);
                    }];
            } else {
                [SFSafariExtensionManager getStateOfSafariExtensionWithIdentifier:extensionID
                    completionHandler:^(SFSafariExtensionState *state, NSError *error) {
                        if (state && !error) result = state.enabled ? 1 : 2;
                        dispatch_semaphore_signal(done);
                    }];
            }
        });
        int64_t timeout = openSettings ? 10 * NSEC_PER_SEC : 1500 * NSEC_PER_MSEC;
        if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, timeout))) return -1;
        return result;
    }
}
