// The sheet only submits intentions. The Rust worker owns Git and history.
static NSWindow *gitSheet;
static NSString *gitPending, *gitLast, *gitDraft;
const char *ply_git_request(void) {
    if (!gitPending)
        return NULL;
    gitLast = gitPending;
    gitPending = nil;
    return gitLast.UTF8String;
}
static void gitSend(NSString *action) {
    if (!gitPending)
        gitPending = action;
}
static void gitConfirm(NSString *action, NSString *title) {
    NSAlert *alert = [NSAlert new];
    alert.messageText = title;
    alert.informativeText = @"This replaces the portable settings, bookmarks, saved groups and "
                            @"filter presets. The previous version stays in Git.";
    [alert addButtonWithTitle:@"Cancel"];
    [alert addButtonWithTitle:@"Replace"];
    [alert beginSheetModalForWindow:gitSheet
                  completionHandler:^(NSModalResponse result) {
                    if (result == NSAlertSecondButtonReturn)
                        gitSend(action);
                  }];
}
void ply_git_panel(const unsigned char *data, size_t len, bool open) {
    NSWindow *parent = root().window;
    BOOL fresh = !gitSheet;
    if (fresh && (!open || !parent || parent.attachedSheet))
        return;
    NSDictionary *model = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:data
                                                                                 length:len]
                                                          options:0
                                                            error:nil];
    if (fresh) {
        gitSheet = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 490, 358)
                                               styleMask:NSWindowStyleMaskTitled
                                                 backing:NSBackingStoreBuffered
                                                   defer:NO];
        gitSheet.title = @"Git Sync";
        gitSheet.appearance = parent.appearance;
        gitSheet.releasedWhenClosed = NO;
    }
    NSView *body = [[PlySheet alloc] initWithFrame:gitSheet.contentView.bounds];
    gitSheet.contentView = body;
    BOOL busy = [model[@"busy"] boolValue], conflict = [model[@"conflict"] boolValue];
    NSString *remote = model[@"remote"];
    NSTextField *title = label(body, NSMakeRect(26, 20, 430, 28), @"Git Sync", NO);
    title.font = [NSFont systemFontOfSize:20 weight:NSFontWeightSemibold];
    label(body, NSMakeRect(27, 52, 440, 20),
          @"Settings, shortcuts, bookmarks, saved groups and public filter presets", YES);
    if (!remote.length) {
        label(body, NSMakeRect(26, 100, 430, 20), @"Repository", NO);
        NSTextField *field = [[NSTextField alloc] initWithFrame:NSMakeRect(26, 128, 438, 27)];
        field.placeholderString = @"HTTPS, ssh://git@host/path or an absolute path";
        field.stringValue = gitDraft ?: @"";
        field.bezelStyle = NSTextFieldRoundedBezel;
        [body addSubview:field];
        label(body, NSMakeRect(27, 165, 440, 20),
              @"Use a trusted private repository. Ply uses a separate ply branch.", YES);
        label(body, NSMakeRect(27, 186, 440, 20),
              @"Changes commit locally. Publishing is off until you choose to push.", YES);
        PlyButton *connect =
            button(body, NSMakeRect(350, 218, 118, 32), @"Connect", ^(__unused PlyButton *b) {
              gitDraft = field.stringValue;
              gitSend([@"connect " stringByAppendingString:gitDraft]);
            });
        connect.keyEquivalent = @"\r";
        [gitSheet makeFirstResponder:field];
    } else {
        gitDraft = nil;
        NSTextField *path = label(body, NSMakeRect(27, 85, 436, 21), remote, NO);
        path.toolTip = remote;
        path.lineBreakMode = NSLineBreakByTruncatingMiddle;
        PlyButton *autoPush = button(body, NSMakeRect(25, 118, 200, 24), @"Push automatically",
                                     ^(__unused PlyButton *b) {
                                       gitSend(@"toggle");
                                     });
        [autoPush setButtonType:NSButtonTypeSwitch];
        autoPush.state = [model[@"auto"] boolValue];
        button(body, NSMakeRect(248, 112, 112, 32), @"Sync Now", ^(__unused PlyButton *b) {
          gitSend(@"pull");
        });
        button(body, NSMakeRect(360, 112, 106, 32), @"Push", ^(__unused PlyButton *b) {
          gitSend(@"push");
        });
        NSArray *history = model[@"history"];
        NSPopUpButton *versions = [[NSPopUpButton alloc] initWithFrame:NSMakeRect(21, 166, 320, 30)
                                                             pullsDown:NO];
        for (NSString *entry in history) {
            NSArray *parts = [entry componentsSeparatedByString:@" "];
            [versions
                addItemWithTitle:[NSString
                                     stringWithFormat:@"%@   ·   %@%@", parts.lastObject,
                                                      [entry substringToIndex:MIN(9, entry.length)],
                                                      versions.numberOfItems ? @""
                                                                             : @"   ·   Current"]];
        }
        [body addSubview:versions];
        if (history.count > 1)
            [versions selectItemAtIndex:1];
        button(body, NSMakeRect(352, 165, 114, 32), @"Restore…", ^(__unused PlyButton *b) {
          NSString *hash =
              [history[versions.indexOfSelectedItem] componentsSeparatedByString:@" "].firstObject;
          gitConfirm([@"restore " stringByAppendingString:hash], @"Restore this version?");
        }).enabled = history.count > 1;
        if (conflict) {
            button(body, NSMakeRect(20, 217, 156, 32), @"Keep Local", ^(__unused PlyButton *b) {
              gitSend(@"keep");
            });
            button(body, NSMakeRect(182, 217, 156, 32), @"Use Remote…", ^(__unused PlyButton *b) {
              gitConfirm(@"remote", @"Use remote settings?");
            });
        }
        button(body, NSMakeRect(20, 306, 124, 32), @"Disconnect", ^(__unused PlyButton *b) {
          gitSend(@"disconnect");
        });
    }
    NSTextField *status = label(body, NSMakeRect(27, 257, 436, 41), model[@"status"], YES);
    status.lineBreakMode = NSLineBreakByWordWrapping;
    status.maximumNumberOfLines = 2;
    if (conflict)
        status.textColor = NSColor.systemOrangeColor;
    if (busy)
        for (NSView *v in body.subviews)
            if ([v isKindOfClass:NSControl.class] && ![v isKindOfClass:NSTextField.class])
                ((NSControl *)v).enabled = NO;
    button(body, NSMakeRect(360, 306, 106, 32), @"Done", ^(__unused PlyButton *b) {
      [gitSheet.sheetParent endSheet:gitSheet];
    }).keyEquivalent = @"\033";
    if (fresh) {
        NSWindow *sheet = gitSheet;
        [parent beginSheet:sheet completionHandler:^(__unused NSModalResponse response) {
          if (gitSheet == sheet) {
              gitSheet = nil;
              gitDraft = nil;
          }
        }];
    }
}
