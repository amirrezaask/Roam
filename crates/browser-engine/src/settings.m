#include "chrome_profiles.m"
// Included by macos.m. AppKit owns controls and recording. Rust validates and
// persists each proposed edit, then publishes an authoritative snapshot.
static NSDictionary *snapshot, *shortcuts;
static NSDictionary<NSNumber *, NSString *> *commandNames;
static NSString *browserShortcut(NSInteger code) {
    NSString *name = commandNames[@(code)];
    return name ? [snapshot[@"keys"][@"browser"][name] firstObject] : nil;
}
static NSMutableArray<NSString *> *requests;
static NSString *lastRequest;
static NSString *chord(NSEvent *event) {
    NSString *base = @{
        @36 : @"Return",
        @48 : @"Tab",
        @49 : @"Space",
        @123 : @"←",
        @124 : @"→",
        @125 : @"↓",
        @126 : @"↑"
    }[@(event.keyCode)]
                         ?: [event charactersByApplyingModifiers:0].uppercaseString;
    NSUInteger m = event.modifierFlags;
    return [NSString stringWithFormat:@"%@%@%@%@%@", m & NSEventModifierFlagControl ? @"⌃" : @"",
                                      m & NSEventModifierFlagOption ? @"⌥" : @"",
                                      m & NSEventModifierFlagShift ? @"⇧" : @"",
                                      m & NSEventModifierFlagCommand ? @"⌘" : @"", base];
}
bool roam_dark_mode(void) {
    return [[NSApp.effectiveAppearance
        bestMatchFromAppearancesWithNames:@[ NSAppearanceNameAqua, NSAppearanceNameDarkAqua ]]
        isEqual:NSAppearanceNameDarkAqua];
}
const char *roam_settings_request(void) {
    if (!requests.count)
        return NULL;
    lastRequest = requests.firstObject;
    [requests removeObjectAtIndex:0];
    return lastRequest.UTF8String;
}
static NSColor *hexColor(NSString *hex) {
    unsigned int v = 0;
    [[NSScanner scannerWithString:[hex substringFromIndex:1]] scanHexInt:&v];
    return [NSColor colorWithSRGBRed:(v >> 16) / 255.
                               green:((v >> 8) & 255) / 255.
                                blue:(v & 255) / 255.
                               alpha:1];
}
@interface RoamSheet : NSView
@end
@implementation RoamSheet
- (BOOL)isFlipped {
    return YES;
}
@end
@interface RoamButton : NSButton
@property(copy) void (^performBlock)(RoamButton *);
@end
@implementation RoamButton
- (void)fire:(id)sender {
    self.performBlock(self);
}
@end
static RoamButton *button(NSView *parent, NSRect frame, NSString *title,
                         void (^action)(RoamButton *)) {
    RoamButton *b = [[RoamButton alloc] initWithFrame:frame];
    b.title = title;
    b.bezelStyle = NSBezelStyleRounded;
    b.target = b;
    b.action = @selector(fire:);
    b.performBlock = action;
    [parent addSubview:b];
    return b;
}
static NSTextField *label(NSView *parent, NSRect frame, NSString *title, BOOL muted) {
    NSTextField *l = [NSTextField labelWithString:title];
    l.frame = frame;
    l.font = roamFont(13, NSFontWeightRegular);
    l.lineBreakMode = NSLineBreakByTruncatingTail;
    if (muted) {
        l.textColor = NSColor.secondaryLabelColor;
        l.font = roamFont(12, NSFontWeightMedium);
    }
    [parent addSubview:l];
    return l;
}
// Boxing a comparison directly can serialize it as a JSON number instead of a bool.
static NSDictionary *chromeSelection(NSControlStateValue history, NSControlStateValue bookmarks) {
    return @{@"history": history == NSControlStateValueOn ? @YES : @NO,
             @"bookmarks": bookmarks == NSControlStateValueOn ? @YES : @NO};
}

#include "terminal_settings.m"

@interface RoamSettings : NSObject <NSSearchFieldDelegate, NSWindowDelegate>
@property(strong) NSWindow *window;
@property(strong) NSSegmentedControl *tabs, *scope;
@property(strong) NSSearchField *search;
@property(strong) NSScrollView *list;
@property(strong) NSTextField *status;
@property(strong) RoamButton *recording;
@property(copy) NSString *command, *previous;
@property(strong) NSMutableDictionary *look;
@property(copy) NSArray<NSDictionary *> *profiles;
@property(copy) NSString *displayedProfile, *importedProfile;
@property BOOL scanning;
@property NSInteger profileIndex;
@property(strong) NSButton *importHistory, *importMarks;
@property(strong) RoamButton *importButton;
- (void)render;
- (void)showSelection;
@end
static RoamSettings *prefs;
@implementation RoamSettings
- (instancetype)init {
    if (!(self = [super init]))
        return nil;
    _window =
        [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 620, 600)
                                    styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
                                              NSWindowStyleMaskMiniaturizable
                                      backing:NSBackingStoreBuffered
                                        defer:NO];
    _window.title = @"Roam Settings";
    _window.releasedWhenClosed = NO;
    _window.delegate = self;
    [_window center];
    NSView *v = [[RoamSheet alloc] initWithFrame:NSMakeRect(0, 0, 620, 600)];
    _window.contentView = v;
    _tabs =
        [NSSegmentedControl segmentedControlWithLabels:@[ @"Appearance", @"Shortcuts", @"Startup", @"Terminal" ]
                                          trackingMode:NSSegmentSwitchTrackingSelectOne
                                                target:self
                                                action:@selector(selectSection:)];
    _tabs.frame = NSMakeRect(64, 14, 492, 32);
    for (NSInteger i = 0; i < _tabs.segmentCount; i++)
        [_tabs setWidth:122 forSegment:i];
    _tabs.selectedSegment = 0;
    [v addSubview:_tabs];
    _scope = [NSSegmentedControl segmentedControlWithLabels:@[ @"Browser", @"Inspector" ]
                                               trackingMode:NSSegmentSwitchTrackingSelectOne
                                                     target:self
                                                     action:@selector(selectScope:)];
    _scope.frame = NSMakeRect(24, 56, 208, 29);
    for (NSInteger i = 0; i < _scope.segmentCount; i++)
        [_scope setWidth:104 forSegment:i];
    _scope.selectedSegment = 0;
    [v addSubview:_scope];
    _search = [[NSSearchField alloc] initWithFrame:NSMakeRect(294, 56, 300, 26)];
    _search.placeholderString = @"Find a command or shortcut";
    _search.delegate = self;
    [v addSubview:_search];
    _list = [[NSScrollView alloc] initWithFrame:NSZeroRect];
    _list.drawsBackground = NO;
    _list.hasVerticalScroller = YES;
    _list.autohidesScrollers = YES;
    [v addSubview:_list];
    _status = label(v, NSMakeRect(28, 516, 563, 22), @"", YES);
    button(v, NSMakeRect(20, 550, 120, 32), @"Reset All…", ^(__unused RoamButton *b) {
      if (prefs.tabs.selectedSegment == 3) {
        [prefs confirm:@"Restore all local terminal preferences?" accept:@"Reset" block:^{ terminalReset(); [prefs render]; }];
        return;
      }
      [prefs confirm:@"Restore defaults for this entire section?"
              accept:@"Reset"
               block:^{
                 [prefs send:@"reset" value:nil path:nil];
               }];
    });
    button(v, NSMakeRect(374, 550, 105, 32), @"Import…", ^(__unused RoamButton *b) {
      [prefs transfer:YES];
    }).tag = 51;
    button(v, NSMakeRect(489, 550, 110, 32), @"Export…", ^(__unused RoamButton *b) {
      [prefs transfer:NO];
    }).tag = 51;
    return self;
}
- (NSString *)context {
    return _scope.selectedSegment ? @"inspector" : @"browser";
}
- (void)confirm:(NSString *)message accept:(NSString *)accept block:(void (^)(void))action {
    NSAlert *alert = [NSAlert new];
    alert.messageText = message;
    [alert addButtonWithTitle:accept];
    [alert addButtonWithTitle:@"Cancel"];
    [alert beginSheetModalForWindow:_window
                  completionHandler:^(NSModalResponse result) {
                    if (result == NSAlertFirstButtonReturn)
                        action();
                    else
                        [prefs render];
                  }];
}
- (void)send:(NSString *)action value:(id)value path:(NSString *)path {
    NSDictionary *r = @{
        @"action" : action,
        @"section" : @[ @"look", @"keys", @"startup" ][_tabs.selectedSegment],
        @"value" : value ?: NSNull.null,
        @"path" : path ?: NSNull.null
    };
    NSData *data = [NSJSONSerialization dataWithJSONObject:r options:0 error:nil];
    if (!requests)
        requests = [NSMutableArray array];
    [requests addObject:[[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding]];
}
- (void)transfer:(BOOL)load {
    NSSavePanel *panel = load ? NSOpenPanel.openPanel : NSSavePanel.savePanel;
    panel.nameFieldStringValue = _tabs.selectedSegment ? @"keybindings.toml" : @"theme.toml";
    [panel beginSheetModalForWindow:_window
                  completionHandler:^(NSModalResponse result) {
                    if (result == NSModalResponseOK)
                        [prefs send:load ? @"import" : @"export" value:nil path:panel.URL.path];
                  }];
}
- (void)selectSection:(NSSegmentedControl *)sender {
    if (sender.selectedSegment < 0 || sender.selectedSegment >= sender.segmentCount)
        return;
    if (sender.selectedSegment == 2) self.profiles = nil;
    [self showSelection];
}
- (void)selectScope:(NSSegmentedControl *)sender {
    if (sender.selectedSegment < 0 || sender.selectedSegment >= sender.segmentCount)
        return;
    [self showSelection];
}
- (void)showSelection {
    [_list.contentView scrollToPoint:NSZeroPoint];
    [_list reflectScrolledClipView:_list.contentView];
    [self render];
    if (![snapshot[@"look"][@"motion"] isEqual:@"Off"] &&
        !NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion) {
        _list.alphaValue = 0.25;
        [NSAnimationContext
            runAnimationGroup:^(NSAnimationContext *ctx) {
              ctx.duration = [snapshot[@"look"][@"motion"] isEqual:@"Fast"] ? 0.09 : 0.16;
              self.list.animator.alphaValue = 1;
            }
            completionHandler:nil];
    }
}
- (void)controlTextDidChange:(NSNotification *)note {
    [_list.contentView scrollToPoint:NSZeroPoint];
    [self render];
}
- (void)windowWillClose:(NSNotification *)note {
    _recording = nil;
    self.profiles = nil;
}
- (void)windowDidResignKey:(NSNotification *)note {
    if (_recording)
        [self render];
}
- (void)change:(NSControl *)control {
    NSString *key = control.identifier;
    if ([control isKindOfClass:NSColorWell.class]) {
        NSColor *c =
            [[(NSColorWell *)control color] colorUsingColorSpace:NSColorSpace.sRGBColorSpace];
        _look[key] = [NSString stringWithFormat:@"#%02X%02X%02X", (int)round(c.redComponent * 255),
                                                (int)round(c.greenComponent * 255),
                                                (int)round(c.blueComponent * 255)];
    } else {
        NSString *v = [(NSPopUpButton *)control titleOfSelectedItem];
        _look[key] = [_look[key] isKindOfClass:NSNumber.class] ? @(v.intValue) : v;
    }
    [self send:@"edit" value:_look path:nil];
}
- (CGFloat)appearance:(NSView *)doc {
    _look = [snapshot[@"look"] mutableCopy];
    CGFloat y = 4;
    for (NSArray *row in @[
             @[ @"New split", @"split", @[ @"Browser", @"Terminal", @"Agent", @"Same type" ] ],
             @[ @"Mode", @"mode", @[ @"System", @"Light", @"Dark" ] ],
             @[ @"Tab layout", @"tabs", @[ @"Vertical", @"Horizontal" ] ],
             @[ @"Organize tabs", @"topics", @[ @"Automatically Create Topics", @"Show Related Tabs", @"Never" ] ],
             @[ @"Accent", @"accent" ],
             @[ @"Background", @"background" ],
             @[ @"Start page", @"start_page", @[ @"Plain", @"Mountains" ] ],
             @[ @"Interface font", @"font", @[ @"System", @"Anthropic Sans", @"Monospaced" ] ],
             @[ @"Text size", @"size", @11, @17 ],
             @[ @"Sidebar density", @"density", @[ @"Compact", @"Regular", @"Relaxed" ] ],
             @[ @"Sidebar tint (%)", @"tint", @0, @20 ], @[ @"Sidebar blur", @"blur", @0, @32 ],
             @[ @"Pane gap", @"gap", @4, @24 ], @[ @"Corner radius", @"radius", @0, @24 ],
             @[ @"Motion", @"motion", @[ @"Normal", @"Fast", @"Off" ] ]
         ]) {
        NSString *key = row[1];
        label(doc, NSMakeRect(32, y + 8, 260, 21), row[0], NO);
        NSControl *control;
        if (row.count == 2) {
            NSColorWell *well = [[NSColorWell alloc] initWithFrame:NSMakeRect(533, y + 3, 53, 28)];
            well.color = [_look[key] length] ? hexColor(_look[key])
                                             : (darkUI ? NSColor.blackColor : NSColor.whiteColor);
            control = well;
            if ([key isEqual:@"background"])
                button(doc, NSMakeRect(396, y, 122, 32), @"Automatic", ^(__unused RoamButton *b) {
                  prefs.look[@"background"] = @"";
                  [prefs send:@"edit" value:prefs.look path:nil];
                });
        } else {
            NSPopUpButton *pop =
                [[NSPopUpButton alloc] initWithFrame:NSMakeRect(389, y + 2, 203, 29) pullsDown:NO];
            pop.font = roamFont(13, NSFontWeightRegular);
            if (row.count == 3)
                [pop addItemsWithTitles:row[2]];
            else
                for (int i = [row[2] intValue]; i <= [row[3] intValue]; i++)
                    [pop addItemWithTitle:@(i).stringValue];
            [pop selectItemWithTitle:[_look[key] description]];
            control = pop;
        }
        control.identifier = key;
        control.target = self;
        control.action = @selector(change:);
        [control setAccessibilityLabel:row[0]];
        [doc addSubview:control];
        y += 40;
    }
    return y;
}
- (void)assign:(NSDictionary *)updates confirm:(BOOL)reset {
    NSMutableDictionary *keys = [snapshot[@"keys"] mutableCopy],
                        *map = [keys[self.context] mutableCopy];
    NSMutableSet *claimed = [NSMutableSet set];
    for (NSArray *list in updates.allValues)
        [claimed addObjectsFromArray:list];
    NSMutableArray *owners = [NSMutableArray array];
    for (NSString *name in map.allKeys) {
        if (updates[name])
            continue;
        NSMutableArray *list = [map[name] mutableCopy];
        [list removeObjectsInArray:claimed.allObjects];
        if (list.count != [map[name] count]) {
            [owners addObject:name];
            map[name] = list;
        }
    }
    [map addEntriesFromDictionary:updates];
    keys[self.context] = map;
    void (^apply)(void) = ^{
      [prefs send:@"edit" value:keys path:nil];
    };
    if (owners.count)
        [self confirm:[NSString stringWithFormat:@"Reassign shortcuts from %@?",
                                                 [owners componentsJoinedByString:@", "]]
               accept:@"Reassign"
                block:apply];
    else if (reset)
        [self confirm:@"Restore this category’s shortcuts?" accept:@"Reset" block:apply];
    else
        apply();
}
- (void)record:(NSEvent *)event {
    if (event.keyCode == 53) {
        [self render];
        return;
    }
    NSMutableArray *keys = [snapshot[@"keys"][self.context][_command] mutableCopy];
    if (_previous)
        [keys removeObject:_previous];
    if (event.keyCode != 51 && event.keyCode != 117) {
        NSString *key = chord(event);
        if (![keys containsObject:key])
            [keys addObject:key];
    }
    _recording = nil;
    [self assign:@{_command : keys} confirm:NO];
}
- (CGFloat)bindings:(NSView *)doc {
    CGFloat y = 0;
    NSString *q = _search.stringValue;
    NSDictionary *map = snapshot[@"keys"][self.context];
    for (NSString *category in @[ @"Library", @"Tabs", @"Navigation", @"Panes", @"Layout" ]) {
        BOOL shown = NO;
        NSMutableDictionary *defaults = [NSMutableDictionary dictionary];
        for (NSDictionary *item in snapshot[@"commands"]) {
            if (![category isEqual:item[@"category"]])
                continue;
            NSString *name = item[@"name"], *key = item[@"default"];
            NSArray *keys = map[name];
            defaults[name] = key.length ? @[ key ] : @[];
            if (q.length && ![name localizedCaseInsensitiveContainsString:q] &&
                ![[keys componentsJoinedByString:@" "] localizedCaseInsensitiveContainsString:q])
                continue;
            if (!shown) {
                label(doc, NSMakeRect(28, y + 9, 240, 20), category, YES);
                button(doc, NSMakeRect(451, y, 145, 30), @"Reset Category…",
                       ^(__unused RoamButton *b) {
                         [prefs assign:defaults confirm:YES];
                       })
                    .bordered = NO;
                y += 35;
                shown = YES;
            }
            label(doc, NSMakeRect(29, y + 7, 200, 22), name, NO);
            NSInteger i = 0;
            for (NSString *binding in [keys arrayByAddingObject:@""]) {
                if (i && i % 3 == 0)
                    y += 32;
                RoamButton *btn = button(
                    doc, NSMakeRect(221 + (i % 3) * 109, y, 102, 32),
                    binding.length ? binding : @"+", ^(RoamButton *b) {
                      [prefs.window makeFirstResponder:nil];
                      if (prefs.recording)
                          prefs.recording.title = prefs.previous ?: @"+";
                      prefs.command = name;
                      prefs.previous = binding.length ? binding : nil;
                      prefs.recording = b;
                      b.title = @"Press keys…";
                      prefs.status.stringValue =
                          @"Press a shortcut    ·    Delete removes a binding    ·    Esc cancels";
                    });
                [btn setAccessibilityLabel:[NSString stringWithFormat:@"%@ %@", name,
                                                                      binding.length
                                                                          ? binding
                                                                          : @"Add shortcut"]];
                i++;
            }
            RoamButton *reset =
                button(doc, NSMakeRect(552, y, 40, 32), @"↺", ^(__unused RoamButton *b) {
                  [prefs assign:@{name : defaults[name]} confirm:NO];
                });
            reset.toolTip = [@"Reset " stringByAppendingString:name];
            reset.enabled = ![keys isEqual:defaults[name]];
            y += 36;
        }
    }
    if (!y)
        label(doc, NSMakeRect(28, 30, 500, 24), @"No matching commands", YES);
    return y + 16;
}
- (void)startupChanged:(NSButton *)sender {
    NSMutableDictionary *values = [snapshot[@"startup"] mutableCopy];
    values[sender.identifier] = sender.state == NSControlStateValueOn ? @YES : @NO;
    [self send:@"edit" value:values path:nil];
}
- (void)scanChrome {
    if (_scanning) return;
    _scanning = YES;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        NSString *root = [@"~/Library/Application Support/Google/Chrome" stringByExpandingTildeInPath];
        NSArray *profiles = chromeProfiles(root);
        dispatch_async(dispatch_get_main_queue(), ^{
            prefs.scanning = NO;
            prefs.profileIndex = 0;
            prefs.displayedProfile = nil;
            prefs.profiles = profiles;
            if (prefs.tabs.selectedSegment == 2) [prefs render];
        });
    });
}
- (void)chooseChrome:(NSPopUpButton *)sender {
    self.profileIndex = sender.indexOfSelectedItem;
    [self render];
}
- (void)updateImport:(id)sender {
    _importButton.enabled = ![snapshot[@"importing"] boolValue] &&
        (_importHistory.state == NSControlStateValueOn || _importMarks.state == NSControlStateValueOn);
}
- (void)importChrome {
    if (_profileIndex < 0 || (NSUInteger)_profileIndex >= _profiles.count || !_importButton.enabled) return;
    _importButton.enabled = NO;
    self.importedProfile = self.displayedProfile;
    [self send:@"chrome" value:chromeSelection(_importHistory.state, _importMarks.state)
          path:_profiles[_profileIndex][@"path"]];
}
- (CGFloat)chromeControls:(NSView *)doc top:(CGFloat)y {
    NSTextField *heading = label(doc, NSMakeRect(30, y, 250, 22), @"Import from Chrome", NO);
    heading.font = roamFont(13, NSFontWeightSemibold);
    if (!_profiles.count) {
        if (!_profiles) [self scanChrome];
        label(doc, NSMakeRect(30, y + 28, 430, 22),
              _scanning ? @"Looking for Chrome profiles…" : @"No Chrome history or bookmarks found on this Mac.", YES);
        if (!_scanning)
            button(doc, NSMakeRect(462, y + 23, 112, 30), @"Try Again", ^(__unused RoamButton *b) {
                prefs.profiles = nil;
                [prefs render];
            });
        return y + 65;
    }
    NSDictionary *profile = _profiles[_profileIndex];
    if (_profiles.count > 1) {
        NSPopUpButton *picker = [[NSPopUpButton alloc] initWithFrame:NSMakeRect(285, y - 4, 288, 30)
                                                           pullsDown:NO];
        for (NSDictionary *item in _profiles) [picker addItemWithTitle:item[@"name"]];
        [picker selectItemAtIndex:_profileIndex];
        picker.accessibilityLabel = @"Chrome profile";
        picker.target = self;
        picker.action = @selector(chooseChrome:);
        picker.enabled = ![snapshot[@"importing"] boolValue];
        [doc addSubview:picker];
    } else {
        label(doc, NSMakeRect(289, y, 285, 22), profile[@"name"], YES);
    }
    if (![self.displayedProfile isEqual:profile[@"path"]]) {
        self.displayedProfile = profile[@"path"];
        _importHistory = [NSButton checkboxWithTitle:@"Browsing history" target:self action:@selector(updateImport:)];
        _importMarks = [NSButton checkboxWithTitle:@"Bookmarks" target:self action:@selector(updateImport:)];
        _importHistory.frame = NSMakeRect(28, y + 33, 155, 24);
        _importMarks.frame = NSMakeRect(196, y + 33, 145, 24);
        _importHistory.state = [profile[@"history"] boolValue] ? NSControlStateValueOn : NSControlStateValueOff;
        _importMarks.state = [profile[@"bookmarks"] boolValue] ? NSControlStateValueOn : NSControlStateValueOff;
    }
    BOOL idle = ![snapshot[@"importing"] boolValue];
    _importHistory.enabled = idle && [profile[@"history"] boolValue];
    _importMarks.enabled = idle && [profile[@"bookmarks"] boolValue];
    [doc addSubview:_importHistory];
    [doc addSubview:_importMarks];
    _importButton = button(doc, NSMakeRect(460, y + 29, 114, 32),
        [snapshot[@"importing"] boolValue] ? @"Importing…" : @"Import",
        ^(__unused RoamButton *b) { [prefs importChrome]; });
    [self updateImport:nil];
    label(doc, NSMakeRect(30, y + 63, 555, 22),
          @"History stays local. Eligible bookmarks may sync through Git Sync.", YES);
    NSString *status = snapshot[@"chromeStatus"];
    if (status.length && [self.importedProfile isEqual:self.displayedProfile])
        label(doc, NSMakeRect(30, y + 86, 555, 22), status, YES);
    return y + 118;
}
- (CGFloat)startup:(NSView *)doc {
    CGFloat y = 22;
    for (NSArray *row in @[
             @[
                 @"restore", @"Restore tabs on launch",
                 @"Restores one page per tab. Split layouts are temporary."
             ],
             @[
                 @"remember", @"Keep website logins between launches",
                 @"Uses macOS Keychain after restarting Roam. Rebuilds may prompt again."
             ],
             @[
                 @"suspend", @"Suspend inactive tabs after 15 minutes",
                 @"Pauses page timers until you return. All panes in your active tab stay live."
             ],
             @[
                 @"memory_saver", @"Memory Saver — keep 12 recent tabs live",
                 @"Older idle pages may reload after a minute. Unsaved changes can be lost."
             ]
         ]) {
        NSButton *toggle = [NSButton checkboxWithTitle:row[1]
                                                target:self
                                                action:@selector(startupChanged:)];
        toggle.frame = NSMakeRect(28, y, 550, 24);
        toggle.identifier = row[0];
        toggle.state = [snapshot[@"startup"][row[0]] boolValue] ? NSControlStateValueOn
                                                                : NSControlStateValueOff;
        [doc addSubview:toggle];
        label(doc, NSMakeRect(49, y + 28, 540, 24), row[2], YES);
        y += 82;
    }
    label(doc, NSMakeRect(30, y + 10, 555, 23),
          @"Private windows always start fresh and discard their website data on quit.", YES);
    if ([snapshot[@"private"] boolValue]) return y + 50;
    return [self chromeControls:doc top:y + 49];
}
- (void)terminalChange:(NSControl *)control {
    NSString *key = control.identifier;
    if ([control isKindOfClass:NSColorWell.class]) {
        NSColor *c = [[(NSColorWell *)control color] colorUsingColorSpace:NSColorSpace.sRGBColorSpace];
        if (c) terminalSet(key, [NSString stringWithFormat:@"#%02X%02X%02X",
            (int)round(c.redComponent * 255), (int)round(c.greenComponent * 255), (int)round(c.blueComponent * 255)]);
    } else if ([control isKindOfClass:NSButton.class] && ![control isKindOfClass:NSPopUpButton.class]) {
        terminalSet(key, [(NSButton *)control state] == NSControlStateValueOn ? @YES : @NO);
    } else if ([control isKindOfClass:NSPopUpButton.class]) {
        NSString *value = [(NSPopUpButton *)control titleOfSelectedItem];
        if ([terminalDefaults()[key] isKindOfClass:NSNumber.class]) terminalSet(key, @(value.integerValue));
        else terminalSet(key, value);
    } else if ([control isKindOfClass:NSTextField.class]) {
        NSString *value = control.stringValue;
        if ([key isEqual:@"font"] ? terminalFontValid(value) : terminalSingleLine(value))
            terminalSet(key, value);
        else { NSBeep(); control.stringValue = terminalValue(key); }
    }
}
- (void)editTerminalEnvironment {
    NSAlert *alert = [NSAlert new];
    alert.messageText = @"Terminal environment";
    alert.informativeText = @"Enter one NAME=value per line. Values stay on this Mac and are excluded from Git Sync.";
    NSScrollView *scroll = [[NSScrollView alloc] initWithFrame:NSMakeRect(0, 0, 400, 180)];
    scroll.hasVerticalScroller = YES;
    NSTextView *text = [[NSTextView alloc] initWithFrame:NSMakeRect(0, 0, 400, 180)];
    text.font = [NSFont monospacedSystemFontOfSize:12 weight:NSFontWeightRegular];
    text.string = terminalValue(@"environment");
    scroll.documentView = text;
    alert.accessoryView = scroll;
    [alert addButtonWithTitle:@"Save"];
    [alert addButtonWithTitle:@"Cancel"];
    [alert beginSheetModalForWindow:_window completionHandler:^(NSModalResponse result) {
        if (result != NSAlertFirstButtonReturn) return;
        NSString *value = text.string;
        for (NSString *line in [value componentsSeparatedByCharactersInSet:NSCharacterSet.newlineCharacterSet]) {
            if (line.length && !terminalEnvLine(line, NULL, NULL)) {
                NSBeep();
                self.status.stringValue = @"Invalid environment entry. Use NAME=value on each line.";
                return;
            }
        }
        terminalSet(@"environment", value);
    }];
}
- (void)chooseTerminalEditor {
    NSOpenPanel *panel = NSOpenPanel.openPanel;
    panel.canChooseDirectories = NO;
    panel.canChooseFiles = YES;
    panel.allowedContentTypes = @[ UTTypeApplication ];
    panel.directoryURL = [NSURL fileURLWithPath:@"/Applications"];
    [panel beginSheetModalForWindow:_window completionHandler:^(NSModalResponse result) {
        if (result == NSModalResponseOK && [panel.URL.pathExtension.lowercaseString isEqual:@"app"]) {
            terminalSet(@"editor", panel.URL.path);
            [self render];
        }
    }];
}
- (CGFloat)terminal:(NSView *)doc {
    CGFloat y = 8;
    NSArray *rows = @[
        @[ @"Typography" ],
        @[ @"Font family", @"font", @"text" ],
        @[ @"Font size", @"size", @8, @36 ],
        @[ @"Font weight", @"weight", @[ @"Regular", @"Medium", @"Semibold", @"Bold" ] ],
        @[ @"Programming ligatures", @"ligatures", @"bool" ],
        @[ @"Line height adjustment", @"height", @-4, @16 ],
        @[ @"Letter spacing adjustment", @"spacing", @-4, @8 ],
        @[ @"Cursor" ],
        @[ @"Shape", @"cursor", @[ @"Bar", @"Block", @"Underline", @"Hollow" ] ],
        @[ @"Blink", @"blink", @"bool" ], @[ @"Animate cursor", @"animation", @"bool" ],
        @[ @"Colors" ],
        @[ @"Text", @"foreground", @"color" ], @[ @"Background", @"background", @"color" ],
        @[ @"Cursor", @"cursorColor", @"color" ], @[ @"Selection", @"selection", @"color" ],
        @[ @"Background opacity (%)", @"opacity", @20, @100 ],
        @[ @"Shell and history" ],
        @[ @"Shell", @"shell", terminalShellChoices() ],
        @[ @"Startup command", @"startup", @"text" ],
        @[ @"Scrollback (MiB)", @"scrollback", @[ @"10", @"25", @"50", @"100", @"250", @"512", @"1024" ] ],
        @[ @"Environment variables", @"environment", @"environment" ],
        @[ @"Layout and input" ],
        @[ @"Horizontal padding", @"paddingX", @0, @24 ], @[ @"Vertical padding", @"paddingY", @0, @24 ],
        @[ @"System bell", @"bell", @"bool" ], @[ @"Allow mouse reporting", @"mouse", @"bool" ],
        @[ @"Scroll speed", @"scroll", @[ @"0.5", @"1", @"2", @"3" ] ],
        @[ @"Links and notifications" ],
        @[ @"Open web links externally", @"webExternal", @"bool" ],
        @[ @"Notify after long commands", @"notify", @"bool" ],
        @[ @"File editor", @"editor", @"editor" ]
    ];
    for (NSArray *row in rows) {
        if (row.count == 1) {
            NSTextField *heading = label(doc, NSMakeRect(29, y + 5, 550, 23), row[0], YES);
            heading.font = roamFont(13, NSFontWeightSemibold);
            y += 34;
            continue;
        }
        NSString *key = row[1];
        id type = row[2], value = terminalValue(key);
        label(doc, NSMakeRect(30, y + 5, 290, 22), row[0], NO);
        NSControl *control = nil;
        NSRect frame = NSMakeRect(341, y, 247, 28);
        if ([type isEqual:@"bool"]) {
            NSButton *toggle = [NSButton checkboxWithTitle:@"" target:self action:@selector(terminalChange:)];
            toggle.frame = frame;
            toggle.state = [value boolValue] ? NSControlStateValueOn : NSControlStateValueOff;
            control = toggle;
        } else if ([type isEqual:@"color"]) {
            NSColorWell *well = [[NSColorWell alloc] initWithFrame:NSMakeRect(535, y, 53, 28)];
            well.color = hexColor(value);
            control = well;
        } else if ([type isEqual:@"text"]) {
            NSTextField *field = [[NSTextField alloc] initWithFrame:frame];
            field.stringValue = value;
            field.placeholderString = [key isEqual:@"startup"] ? @"Optional shell command" : @"Font family";
            control = field;
        } else if ([type isEqual:@"environment"]) {
            button(doc, frame, @"Edit Environment…", ^(__unused RoamButton *b) { [self editTerminalEnvironment]; });
        } else if ([type isEqual:@"editor"]) {
            button(doc, NSMakeRect(341, y, 160, 28), @"Choose App…", ^(__unused RoamButton *b) { [self chooseTerminalEditor]; });
            RoamButton *clear = button(doc, NSMakeRect(505, y, 80, 28), @"Default", ^(__unused RoamButton *b) {
                terminalSet(@"editor", nil); [self render];
            });
            clear.enabled = [value length] > 0;
            label(doc, NSMakeRect(30, y + 29, 550, 20), [value length] ? value : @"Reveal in Finder", YES);
            y += 20;
        } else {
            NSPopUpButton *pop = [[NSPopUpButton alloc] initWithFrame:frame pullsDown:NO];
            if (row.count == 4) {
                for (NSInteger n = [type integerValue]; n <= [row[3] integerValue]; n++)
                    [pop addItemWithTitle:@(n).stringValue];
            } else [pop addItemsWithTitles:type];
            [pop selectItemWithTitle:[value description]];
            control = pop;
        }
        if (control) {
            control.identifier = key;
            control.target = self;
            control.action = @selector(terminalChange:);
            control.accessibilityLabel = row[0];
            [doc addSubview:control];
        }
        y += 36;
    }
    return y + 12;
}
- (void)render {
    _recording = nil;
    BOOL keyboard = _tabs.selectedSegment == 1;
    BOOL startup = _tabs.selectedSegment == 2;
    BOOL terminal = _tabs.selectedSegment == 3;
    for (NSView *v in _window.contentView.subviews)
        if (v.tag == 51)
            v.hidden = startup || terminal;

    _scope.hidden = _search.hidden = !keyboard;
    _list.frame = keyboard ? NSMakeRect(0, 94, 620, 410) : NSMakeRect(0, 58, 620, 446);
    NSPoint origin = _list.contentView.bounds.origin;
    RoamSheet *doc = [[RoamSheet alloc] initWithFrame:NSZeroRect];
    CGFloat h = terminal   ? [self terminal:doc]
                : startup    ? [self startup:doc]
                : keyboard ? [self bindings:doc]
                           : [self appearance:doc];
    doc.frame = NSMakeRect(0, 0, 600, MAX(h, _list.frame.size.height));
    _list.documentView = doc;
    [doc scrollPoint:origin];
    NSString *error = snapshot[@"error"];
    _status.stringValue = error.length
                              ? error
                              : (keyboard ? @"Click a shortcut to change it, or + to add another."
                                          : @"Changes apply immediately.");
    if (terminal)
        _status.stringValue = @"Local to this Mac. Changes apply to new terminals.";
    if (startup && !error.length)
        _status.stringValue = @"These choices apply to normal windows only.";
    _status.toolTip = error;
    _status.textColor = error.length ? NSColor.systemOrangeColor : NSColor.secondaryLabelColor;
}
@end
void roam_open_settings(void) {
    if (!snapshot)
        return;
    if ([snapshot[@"private"] boolValue]) {
        NSAlert *notice = [NSAlert new];
        notice.messageText = @"Settings are available in a normal window";
        notice.informativeText = @"This private window keeps its data separate.";
        [notice beginSheetModalForWindow:root().window completionHandler:nil];
        return;
    }
    if (!prefs)
        prefs = [RoamSettings new];
    prefs.window.appearance = root().window.appearance;
    [prefs render];
    [prefs.window makeKeyAndOrderFront:nil];
}
void roam_settings_sync(const unsigned char *bytes, size_t len) {
    snapshot = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:bytes length:len]
                                               options:0
                                                 error:nil];
    NSMutableDictionary *names = [NSMutableDictionary dictionary];
    for (NSDictionary *command in snapshot[@"commands"])
        names[command[@"code"]] = command[@"name"];
    commandNames = names;
    NSMutableDictionary *maps = [NSMutableDictionary dictionary];
    for (NSString *context in snapshot[@"keys"]) {
        NSMutableDictionary *map = [NSMutableDictionary dictionary];
        for (NSDictionary *item in snapshot[@"commands"])
            for (NSString *key in snapshot[@"keys"][context][item[@"name"]])
                map[key] = item[@"code"];
        maps[context] = map;
    }
    shortcuts = maps;
    NSString *key = browserShortcut(1);
    addressHint = key ? [key stringByAppendingString:@"   Search or enter an address"] : nil;
    darkUI = [snapshot[@"dark"] boolValue];
    accent = hexColor(snapshot[@"look"][@"accent"]);
    textSize = [snapshot[@"look"][@"size"] doubleValue];
    interfaceFont = snapshot[@"look"][@"font"] ?: @"System";
    NSAppearance *style =
        [NSAppearance appearanceNamed:darkUI ? NSAppearanceNameDarkAqua : NSAppearanceNameAqua];
    root().window.appearance = style;
    prefs.window.appearance = style;
    for (RoamTile *tile in canvas.subviews) {
        tile.appearance = style;
        if (tile.blank) tile.needsLayout = YES;
        tile.layer.backgroundColor = tileColor().CGColor;
        tile.layer.borderColor = tileBorder(tile).CGColor;
        tile.target.backgroundColor = [accent colorWithAlphaComponent:0.32].CGColor;
        tile.needsDisplay = YES;
    }
    // Keep an active color well connected while the user drags in the picker.
    if (prefs.window.visible) {
        for (NSView *v in [prefs.list.documentView subviews]) {
            if ([v isKindOfClass:NSColorWell.class] && [(NSColorWell *)v isActive] &&
                [prefs.look isEqual:snapshot[@"look"]] && ![snapshot[@"error"] length])
                return;
        }
        [prefs render];
    }
}
