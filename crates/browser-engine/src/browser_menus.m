// Included by macos.m. Use the same command IDs and current keymap as the
// toolbar. AppKit validates items when a menu opens, including in other windows.
@interface RoamBrowserMenus : NSObject <NSMenuItemValidation>
@property(strong) NSDictionary *state;
@property(strong) NSMutableArray<NSMenuItem *> *items;
@end
static RoamBrowserMenus *browserMenus;

static void menuShortcut(NSMenuItem *item, NSString *chord) {
    NSEventModifierFlags flags = 0;
    NSUInteger i = 0;
    while (i < chord.length) {
        unichar c = [chord characterAtIndex:i];
        if (c == u'⌃') flags |= NSEventModifierFlagControl;
        else if (c == u'⌥') flags |= NSEventModifierFlagOption;
        else if (c == u'⇧') flags |= NSEventModifierFlagShift;
        else if (c == u'⌘') flags |= NSEventModifierFlagCommand;
        else break;
        ++i;
    }
    NSString *base = [chord substringFromIndex:i] ?: @"";
    NSDictionary *special = @{@"Return":@"\r", @"Tab":@"\t", @"Space":@" ",
                              @"←":@"\uf702", @"→":@"\uf703", @"↓":@"\uf701", @"↑":@"\uf700"};
    item.keyEquivalent = special[base] ?: base.lowercaseString;
    item.keyEquivalentModifierMask = flags;
}

// Menu picks and keyboard shortcuts must agree while editing the location.
// A repeat press selects the draft. Hiding a vertical sidebar only changes layout.
static void dispatchBrowserCommand(int code) {
    if (address.anchored) {
        if (code == 1) {
            [address.field selectText:nil];
            return;
        }
        if (code != 28 || [browserMenus.state[@"tabs"] count]) emit(6, 0, 0);
    }
    emit(code, 0, 0);
}

@implementation RoamBrowserMenus
- (void)performCommand:(NSMenuItem *)item {
    dispatchBrowserCommand((int)item.tag);
}
- (BOOL)validateMenuItem:(NSMenuItem *)item {
    NSWindow *window = root().window;
    if (!window.isKeyWindow || window.attachedSheet || (address && !address.anchored)) return NO;
    if ([window.firstResponder isKindOfClass:NSTextView.class] &&
        [(NSTextView *)window.firstResponder hasMarkedText]) return NO;
    NSDictionary *m = self.state;
    BOOL browser = [m[@"browser"] boolValue], page = browser && [m[@"address"] length] > 0;
    switch (item.tag) {
        case 1: case 5: return browser;
        case 2: return browser && [m[@"back"] boolValue];
        case 3: return browser && [m[@"forward"] boolValue];
        case 4: return page && ![m[@"loading"] boolValue];
        case 67: return browser && [m[@"loading"] boolValue];
        case 17: return [m[@"canReopen"] boolValue];
        case 28:
            item.title = [m[@"tabs"] count] ? @"Show Tabs…" :
                [m[@"sidebar"] doubleValue] > 0 ? @"Hide Sidebar" : @"Show Sidebar";
            return YES;
        case 57: case 63: case 77: case 78: case 79: case 139: return page;
        case 141: case 142: return page && pageFind.field.stringValue.length > 0 && pageFind.total != 0;
        default: return YES;
    }
}
- (void)addItems:(NSArray<NSNumber *> *)codes to:(NSMenu *)menu {
    NSDictionary *titles = @{@1:@"Open Location…", @4:@"Reload Page", @17:@"Reopen Last Closed Tab or Pane",
                              @57:@"Add Bookmark…", @58:@"Search Bookmarks…", @59:@"Search History…",
                              @61:@"Show Downloads", @63:@"Save Page…", @139:@"Find on Page…",
                              @145:@"Manage Extensions…", @146:@"Chrome Web Store…",
                              @147:@"Bitwarden in Chrome Web Store…"};
    NSInteger index = menu.numberOfItems;
    // Leave system additions such as Dictation and Emoji at the bottom of Edit.
    if ([menu.title isEqual:@"Edit"]) {
        for (NSMenuItem *item in menu.itemArray)
            if (item.action == @selector(selectAll:)) index = [menu indexOfItem:item] + 1;
    }
    for (NSNumber *code in codes) {
        if (!code.integerValue) {
            [menu insertItem:NSMenuItem.separatorItem atIndex:index++];
            continue;
        }
        NSString *title = titles[code] ?: commandNames[code];
        NSMenuItem *item = [menu insertItemWithTitle:title action:@selector(performCommand:) keyEquivalent:@"" atIndex:index++];
        item.tag = code.integerValue;
        item.target = self;
        [self.items addObject:item];
    }
}
- (void)install:(NSMenu *)bar edit:(NSMenuItem *)edit {
    self.items = [NSMutableArray array];
    // Preserve Rune's text editing selectors and window management.
    for (NSString *name in @[@"File", @"View", @"History", @"Bookmarks", @"Extensions"]) {
        NSMenuItem *before = [name isEqual:@"File"] ? edit : [bar itemWithTitle:@"Window"];
        NSInteger index = before ? [bar indexOfItem:before] : bar.numberOfItems;
        NSMenuItem *item = [bar insertItemWithTitle:name action:nil keyEquivalent:@"" atIndex:index];
        item.submenu = [[NSMenu alloc] initWithTitle:name];
    }
    [self addItems:@[@33, @60, @68, @0, @1, @63, @0, @15, @29] to:[bar itemWithTitle:@"File"].submenu];
    [self addItems:@[@0, @139, @141, @142] to:edit.submenu];
    [self addItems:@[@28, @61, @0, @67, @4, @0, @79, @77, @78, @0, @5] to:[bar itemWithTitle:@"View"].submenu];
    [self addItems:@[@2, @3, @0, @17, @59] to:[bar itemWithTitle:@"History"].submenu];
    [self addItems:@[@145, @146, @0, @147] to:[bar itemWithTitle:@"Extensions"].submenu];
    [self addItems:@[@58, @0, @57] to:[bar itemWithTitle:@"Bookmarks"].submenu];
}
@end

static void syncBrowserMenus(NSDictionary *model, BOOL bindingsChanged) {
    if (!browserMenus) {
        NSMenu *bar = NSApp.mainMenu;
        NSMenuItem *edit = [bar itemWithTitle:@"Edit"];
        if (!edit.submenu || !commandNames.count) return;
        browserMenus = [RoamBrowserMenus new];
        [browserMenus install:bar edit:edit];
        bindingsChanged = YES;
    }
    browserMenus.state = model;
    if (bindingsChanged)
        for (NSMenuItem *item in browserMenus.items)
            menuShortcut(item, browserShortcut(item.tag));
}

void roam_extensions_unavailable(bool temporary) {
    NSAlert *alert = [NSAlert new];
    alert.messageText = temporary ? @"Extensions need a persistent profile"
                                  : @"Couldn’t open the extensions window";
    alert.informativeText = temporary
        ? @"In Settings → Startup, enable “Keep website logins between launches”, then restart Roam. Use the main window outside private browsing."
        : @"Try restarting Roam.";
    [alert beginSheetModalForWindow:root().window completionHandler:nil];
}

void roam_offer_bitwarden(void) {
    NSAlert *alert = [NSAlert new];
    alert.messageText = @"Add Bitwarden to Roam?";
    alert.informativeText = @"Review Bitwarden in the Chrome Web Store, then choose Add to Chrome to install it in Roam. You can also find it later in the Extensions menu.";
    [alert addButtonWithTitle:@"View Bitwarden"];
    [alert addButtonWithTitle:@"Skip"].keyEquivalent = @"\e";
    [alert beginSheetModalForWindow:root().window completionHandler:^(NSModalResponse response) {
        if (response == NSAlertFirstButtonReturn) emit(147, 0, 0);
    }];
}
