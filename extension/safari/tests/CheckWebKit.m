#import <WebKit/WebKit.h>
#import <AppKit/AppKit.h>
#import <stdio.h>

int main(int argc, const char *argv[]) {
    @autoreleasepool {
        if (argc != 2) { fprintf(stderr, "Pass the path of the .appex bundle\n"); return 2; }
        NSBundle *bundle = [NSBundle bundleWithPath:[NSString stringWithUTF8String:argv[1]]];
        if (!bundle) { fprintf(stderr, "Missing .appex\n"); return 1; }
        [NSApplication sharedApplication];
        [WKWebExtension extensionWithAppExtensionBundle:bundle completionHandler:^(WKWebExtension *ext, NSError *error) {
            if (error) { NSLog(@"Load error %@", error); exit(1); }
            NSImage *action = [ext actionIconForSize:NSMakeSize(16,16)];
            NSImage *logo = [ext iconForSize:NSMakeSize(48,48)];
            NSLog(@"WebKit loaded %@ %@, permissions %@, background %d, icon %d, action icon %d, errors %@",
                ext.displayName,ext.version, ext.requestedPermissions, ext.hasBackgroundContent, logo != nil, action != nil, ext.errors);
            exit(ext.errors.count == 0 && ext.hasBackgroundContent && logo && action ? 0 : 1);
        }];
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 10*NSEC_PER_SEC), dispatch_get_main_queue(), ^{ exit(2); });
        [NSApp run];
    }
    return 1;
}
