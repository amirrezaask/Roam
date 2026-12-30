// Permission sheets are nonblocking. Rust validates the requesting document again
// before applying any response. An absent, closed, or hidden view fails closed.
typedef struct {
    uint64_t id;
    bool allow;
} RoamPermissionResult;

static NSAlert *permissionAlert;
static uint64_t permissionId;
static NSMutableArray<NSValue *> *permissionResults;

static uint64_t notificationRequest;

static void permissionResult(uint64_t identifier, BOOL allowed) {
    RoamPermissionResult result = {identifier, allowed};
    if (!permissionResults) permissionResults = [NSMutableArray array];
    [permissionResults addObject:[NSValue valueWithBytes:&result objCType:@encode(RoamPermissionResult)]];
}

static void authorizeNotifications(uint64_t identifier) {
    notificationRequest = identifier;
    [UNUserNotificationCenter.currentNotificationCenter
        requestAuthorizationWithOptions:UNAuthorizationOptionAlert | UNAuthorizationOptionSound
        completionHandler:^(BOOL granted, NSError *error) {
            dispatch_async(dispatch_get_main_queue(), ^{
                if (notificationRequest != identifier) return;
                permissionResult(identifier, granted && !error);
                if ((!granted || error) && root().window && !root().window.attachedSheet) {
                    NSAlert *alert = [NSAlert new];
                    alert.messageText = @"Roam can’t send notifications";
                    alert.informativeText = @"Check System Settings → Notifications → Roam, then try again.";
                    [alert addButtonWithTitle:@"OK"];
                    [alert beginSheetModalForWindow:root().window completionHandler:nil];
                }
            });
        }];
}

bool roam_permission_visible(void *handle, uint64_t pending) {
    if (!handle || !NSThread.isMainThread)
        return false;
    NSView *view = (__bridge NSView *)handle;
    NSWindow *window = root().window;
    NSWindow *child = view.window;
    BOOL docked = child && child.parentWindow == window && child.isVisible;
    BOOL key = (pending && notificationRequest == pending) || window.isKeyWindow || (docked && child.isKeyWindow) ||
               (permissionAlert.window.isKeyWindow && permissionAlert.window.sheetParent == window);
    return window && window.isVisible && key && (child == window || docked) &&
           !view.isHiddenOrHasHiddenAncestor && !NSIsEmptyRect(view.visibleRect);
}

bool roam_permission_show(uint64_t identifier, void *handle, const unsigned char *originBytes,
                         size_t originLength, const unsigned char *descriptionBytes,
                         size_t descriptionLength, bool notifications) {
    if (!roam_permission_visible(handle, 0) || permissionAlert || root().window.attachedSheet)
        return false;
    NSString *origin = [[NSString alloc] initWithBytes:originBytes
                                                length:originLength
                                              encoding:NSUTF8StringEncoding];
    NSString *description = [[NSString alloc] initWithBytes:descriptionBytes
                                                     length:descriptionLength
                                                   encoding:NSUTF8StringEncoding];
    if (!origin.length || !description.length)
        return false;
    NSAlert *alert = [NSAlert new];
    alert.alertStyle = NSAlertStyleInformational;
    alert.messageText = @"Website permission";
    alert.informativeText = notifications ?
        [NSString stringWithFormat:@"Allow %@ to send notifications? You can change this in Website Permissions.", origin] :
        [NSString stringWithFormat:@"%@ wants to access %@.", origin, description];
    NSButton *deny = [alert addButtonWithTitle:@"Deny"];
    NSButton *allow = [alert addButtonWithTitle:notifications ? @"Allow" : @"Allow Once"];
    deny.keyEquivalent = @"\r";
    allow.keyEquivalent = @"";
    permissionAlert = alert;
    permissionId = identifier;
    [alert
        beginSheetModalForWindow:root().window
               completionHandler:^(NSModalResponse response) {
                 if (permissionAlert == alert) {
                     permissionAlert = nil;
                     permissionId = 0;
                 }
                 BOOL allow = response == NSAlertSecondButtonReturn;
                 if (notifications && allow) authorizeNotifications(identifier);
                 else permissionResult(identifier, allow);
               }];
    return true;
}

bool roam_permission_result(RoamPermissionResult *result) {
    NSValue *entry = permissionResults.firstObject;
    if (!entry)
        return false;
    [entry getValue:result size:sizeof(*result)];
    [permissionResults removeObjectAtIndex:0];
    return true;
}

void roam_permission_cancel(uint64_t identifier) {
    if (notificationRequest == identifier) notificationRequest = 0;
    if (permissionAlert && permissionId == identifier) {
        NSWindow *sheet = permissionAlert.window;
        if (sheet.sheetParent)
            [sheet.sheetParent endSheet:sheet returnCode:NSModalResponseCancel];
    }
}
