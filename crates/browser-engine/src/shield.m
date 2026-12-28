// The sheet is bound to the displayed host, even if a background redirect occurs.
static NSWindow *shield;
static NSString *shieldEdit, *lastShieldEdit;
static NSUInteger shieldId;
static NSTextField *shieldStatus;
static NSButton *shieldApply;
static NSButton *shieldCheck(NSView *view, CGFloat y, NSString *title, BOOL checked) {
    NSButton *box = [NSButton checkboxWithTitle:title target:nil action:nil];
    box.frame = NSMakeRect(26, y, 414, 24);
    box.state = checked ? NSControlStateValueOn : NSControlStateValueOff;
    [view addSubview:box];
    return box;
}
static void closeShield(void) {
    [shield.sheetParent endSheet:shield];
}
void ply_shield(const unsigned char *bytes, size_t len, NSUInteger pane) {
    NSWindow *parent = root().window;
    if (!parent || parent.attachedSheet || shield)
        return;
    NSDictionary *data = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:bytes
                                                                                length:len]
                                                         options:0
                                                           error:nil];
    NSString *host = data[@"host"];
    BOOL local = [data[@"local"] boolValue];
    shieldId = pane;
    shield = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 478, local ? 498 : 284)
                                         styleMask:NSWindowStyleMaskTitled
                                           backing:NSBackingStoreBuffered
                                             defer:NO];
    shield.title = @"Privacy";
    shield.appearance = parent.appearance;
    shield.releasedWhenClosed = NO;
    NSView *body = [[PlySheet alloc] initWithFrame:shield.contentView.bounds];
    shield.contentView = body;
    NSTextField *heading =
        label(body, NSMakeRect(27, 18, 424, 27), host.length ? host : @"Site protection", NO);
    heading.font = [NSFont systemFontOfSize:19 weight:NSFontWeightSemibold];
    heading.toolTip = host;
    NSString *detail =
        host.length ? [NSString stringWithFormat:@"%@ %@ blocked on this page", data[@"blocked"],
                                                 [data[@"blocked"] integerValue] == 1 ? @"request"
                                                                                      : @"requests"]
                    : @"Open a website to change its protections.";
    label(body, NSMakeRect(28, 48, 420, 21), detail, YES);
    NSDictionary *exceptions = data[@"exceptions"];
    NSButton *ads =
        shieldCheck(body, 81, @"Block ads and trackers", ![exceptions[@"ads"] boolValue]);
    NSButton *cookies =
        shieldCheck(body, 114, @"Block third-party cookies", ![exceptions[@"cookies"] boolValue]);
    NSButton *https = shieldCheck(body, 147, @"Prefer HTTPS", ![exceptions[@"http"] boolValue]);
    ads.enabled = cookies.enabled = https.enabled = host.length > 0;
    NSBox *divider = [[NSBox alloc] initWithFrame:NSMakeRect(28, 184, 420, 1)];
    divider.boxType = NSBoxSeparator;
    [body addSubview:divider];
    NSArray *sources = data[@"lists"];
    NSString *easy = @"https://easylist.to/easylist/easylist.txt";
    NSString *privacyList = @"https://easylist.to/easylist/easyprivacy.txt";
    NSButton *easyCheck = nil, *privacyCheck = nil, *update = nil;
    NSTextView *custom = nil;
    if (local) {
        NSTextField *title =
            label(body, NSMakeRect(28, 201, 420, 21), @"Filter lists for all sites", NO);
        title.font = [NSFont systemFontOfSize:13 weight:NSFontWeightSemibold];
        label(body, NSMakeRect(28, 225, 425, 20),
              @"Selected lists refresh daily. Built-in rules work offline.", YES);
        easyCheck = shieldCheck(body, 250, @"EasyList", [sources containsObject:easy]);
        easyCheck.frame = NSMakeRect(26, 250, 135, 24);
        privacyCheck = shieldCheck(body, 250, @"EasyPrivacy", [sources containsObject:privacyList]);
        privacyCheck.frame = NSMakeRect(164, 250, 152, 24);
        label(body, NSMakeRect(28, 286, 428, 20),
              @"Custom lists · one HTTPS URL or absolute file path per line", YES);
        NSScrollView *scroll = [[NSScrollView alloc] initWithFrame:NSMakeRect(28, 310, 420, 71)];
        scroll.hasVerticalScroller = YES;
        scroll.borderType = NSBezelBorder;
        custom = [[NSTextView alloc] initWithFrame:NSMakeRect(0, 0, 400, 69)];
        custom.richText = NO;
        custom.automaticQuoteSubstitutionEnabled = NO;
        custom.automaticDashSubstitutionEnabled = NO;
        custom.font = [NSFont monospacedSystemFontOfSize:12 weight:NSFontWeightRegular];
        custom.textContainerInset = NSMakeSize(5, 5);
        [custom setAccessibilityLabel:@"Custom filter lists"];
        NSMutableArray *other = [sources mutableCopy];
        [other removeObjectsInArray:@[ easy, privacyList ]];
        custom.string = [other componentsJoinedByString:@"\n"];
        scroll.documentView = custom;
        [body addSubview:scroll];
        update = shieldCheck(body, 388, @"Refresh lists now", NO);
    }
    CGFloat bottom = body.bounds.size.height;
    shieldStatus =
        label(body, NSMakeRect(28, bottom - 78, 424, 21),
              local ? data[@"status"] : @"Private changes last only in this window.", YES);
    shieldStatus.toolTip = shieldStatus.stringValue;
    button(body, NSMakeRect(206, bottom - 49, 98, 32), @"Cancel", ^(__unused PlyButton *b) {
      closeShield();
    }).keyEquivalent = @"\033";
    shieldApply = button(
        body, NSMakeRect(310, bottom - 49, 145, 32), host.length ? @"Apply and Reload" : @"Apply",
        ^(PlyButton *b) {
          NSMutableArray *urls = [NSMutableArray array];
          if (easyCheck.state == NSControlStateValueOn)
              [urls addObject:easy];
          if (privacyCheck.state == NSControlStateValueOn)
              [urls addObject:privacyList];
          for (NSString *line in [custom.string
                   componentsSeparatedByCharactersInSet:NSCharacterSet.newlineCharacterSet]) {
              NSString *url =
                  [line stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
              if (url.length && ![urls containsObject:url])
                  [urls addObject:url];
          }
          NSDictionary *edit = @{
              @"host" : host,
              @"lists" : urls,
              @"force" : update.state == NSControlStateValueOn ? @YES : @NO,
              @"exceptions" : @{
                  @"ads" : ads.state ? @NO : @YES,
                  @"cookies" : cookies.state ? @NO : @YES,
                  @"http" : https.state ? @NO : @YES
              }
          };
          shieldEdit = [[NSString alloc] initWithData:[NSJSONSerialization dataWithJSONObject:edit
                                                                                      options:0
                                                                                        error:nil]
                                             encoding:NSUTF8StringEncoding];
          b.enabled = NO;
        });
    shieldApply.keyEquivalent = @"\r";
    NSWindow *sheet = shield;
    [parent beginSheet:sheet completionHandler:^(__unused NSModalResponse response) {
      if (shield == sheet) {
          shield = nil;
          shieldStatus = nil;
          shieldApply = nil;
      }
    }];
}
const char *ply_shield_edit(NSUInteger *pane) {
    if (!shieldEdit)
        return NULL;
    *pane = shieldId;
    lastShieldEdit = shieldEdit;
    shieldEdit = nil;
    return lastShieldEdit.UTF8String;
}
void ply_shield_result(const unsigned char *bytes, size_t len) {
    if (!len) {
        closeShield();
        return;
    }
    shieldApply.enabled = YES;
    shieldStatus.stringValue = [[NSString alloc] initWithBytes:bytes
                                                        length:len
                                                      encoding:NSUTF8StringEncoding];
    shieldStatus.textColor = NSColor.systemOrangeColor;
}
