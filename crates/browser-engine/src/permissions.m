// Permission sheets are nonblocking. Rust validates the requesting document again
// before applying any response. An absent, closed, or hidden view fails closed.
typedef struct {
    uint64_t id;
    bool allow;
} PlyPermissionResult;

static NSAlert *permissionAlert;
static uint64_t permissionId;
static NSMutableArray<NSValue *> *permissionResults;

bool ply_permission_visible(void *handle) {
    if (!handle || !NSThread.isMainThread)
        return false;
    NSView *view = (__bridge NSView *)handle;
    NSWindow *window = root().window;
    NSWindow *child = view.window;
    BOOL docked = child && child.parentWindow == window && child.isVisible;
    BOOL key = window.isKeyWindow || (docked && child.isKeyWindow) ||
               (permissionAlert.window.isKeyWindow && permissionAlert.window.sheetParent == window);
    return window && window.isVisible && key && (child == window || docked) &&
           !view.isHiddenOrHasHiddenAncestor && !NSIsEmptyRect(view.visibleRect);
}

bool ply_permission_show(uint64_t identifier, void *handle, const unsigned char *originBytes,
                         size_t originLength, const unsigned char *descriptionBytes,
                         size_t descriptionLength) {
    if (!ply_permission_visible(handle) || permissionAlert || root().window.attachedSheet)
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
    alert.informativeText =
        [NSString stringWithFormat:@"%@ wants to access %@.", origin, description];
    NSButton *deny = [alert addButtonWithTitle:@"Deny"];
    NSButton *allow = [alert addButtonWithTitle:@"Allow Once"];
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
                 PlyPermissionResult result = {identifier, response == NSAlertSecondButtonReturn};
                 if (!permissionResults)
                     permissionResults = [NSMutableArray array];
                 [permissionResults
                     addObject:[NSValue valueWithBytes:&result
                                              objCType:@encode(PlyPermissionResult)]];
               }];
    return true;
}

bool ply_permission_result(PlyPermissionResult *result) {
    NSValue *entry = permissionResults.firstObject;
    if (!entry)
        return false;
    [entry getValue:result size:sizeof(*result)];
    [permissionResults removeObjectAtIndex:0];
    return true;
}

void ply_permission_cancel(uint64_t identifier) {
    if (permissionAlert && permissionId == identifier) {
        NSWindow *sheet = permissionAlert.window;
        if (sheet.sheetParent)
            [sheet.sheetParent endSheet:sheet returnCode:NSModalResponseCancel];
    }
}
