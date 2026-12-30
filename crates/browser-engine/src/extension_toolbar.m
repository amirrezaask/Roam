// Included by toolbar.m. Keep the extension document out of the pane tree.
static NSArray<NSDictionary *> *extensionActions;
static NSArray<NSImage *> *extensionIcons;
static NSPopover *extensionPopover;
static NSButton *extensionAnchor;
static NSString *pendingExtension;
static NSUInteger visibleActions;
static const NSInteger extensionBase = 1000;

@interface RoamExtensionButton : RoamToolButton
@end
@implementation RoamExtensionButton
- (void)selectExtension:(NSMenuItem *)item {
    pendingExtension = item.representedObject;
    extensionAnchor = self;
}
- (void)activate:(id)sender {
    NSUInteger index = self.tag - extensionBase;
    if (index < visibleActions) {
        pendingExtension = extensionActions[index][@"id"];
        extensionAnchor = self;
        return;
    }
    NSMenu *menu = [NSMenu new];
    for (NSUInteger i = visibleActions; i < extensionActions.count; ++i) {
        NSDictionary *entry = extensionActions[i];
        NSMenuItem *item = [menu addItemWithTitle:entry[@"name"] action:@selector(selectExtension:) keyEquivalent:@""];
        item.target = self;
        item.representedObject = entry[@"id"];
        item.image = extensionIcons[i];
    }
    [menu popUpMenuPositioningItem:nil atLocation:NSMakePoint(0, -4) inView:self];
}
@end

void roam_extension_actions(const uint8_t *bytes, size_t length) {
    NSData *data = [NSData dataWithBytes:bytes length:length];
    extensionActions = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
    NSMutableArray *icons = [NSMutableArray array];
    for (NSDictionary *entry in extensionActions) {
        NSImage *icon = nil;
        if ([entry[@"icon"] isKindOfClass:NSString.class])
            icon = [[NSImage alloc] initWithContentsOfFile:entry[@"icon"]];
        if (!icon.isValid)
            icon = [[NSImage imageWithSystemSymbolName:@"puzzlepiece.extension" accessibilityDescription:nil] copy];
        icon.size = NSMakeSize(18,18);
        [icons addObject:icon];
    }
    extensionIcons = icons;
    pendingExtension = nil;
    // The toolbar model can be unchanged when Chromium installs or disables an action.
    NSData *model = lastToolbar;
    if (model) {
        lastToolbar = nil;
        roam_toolbar(model.bytes, model.length);
    }
}

static void extensionButtons(NSView *group, NSUInteger slots) {
    visibleActions = slots && slots < extensionActions.count ? slots - 1 : slots;
    for (NSUInteger i = 0; i < slots; ++i) {
        NSNumber *key = @(extensionBase + i);
        RoamExtensionButton *button = (RoamExtensionButton *)tools[key];
        if (!button) {
            button = [[RoamExtensionButton alloc] initWithFrame:NSMakeRect(0, 0, 32, 32)];
            button.hover = [[RoamHover alloc] initWithView:button rect:button.bounds];
            button.title = @"";
            button.bordered = NO;
            button.imagePosition = NSImageOnly;
            button.target = button;
            button.action = @selector(activate:);
            button.tag = key.integerValue;
            tools[key] = button;
        }
        if (button.superview != group) [group addSubview:button];
        BOOL overflow = i == visibleActions;
        button.image = overflow ? [NSImage imageWithSystemSymbolName:@"puzzlepiece.extension" accessibilityDescription:nil] : extensionIcons[i];
        button.accessibilityLabel = overflow ? @"More Extensions" : extensionActions[i][@"name"];
        button.toolTip = button.accessibilityLabel;
        [button setFrameOrigin:NSMakePoint(2 + i * 36, 2)];
        button.hidden = NO;
    }
}

const char *roam_extension_click(void) {
    static NSString *selected;
    selected = pendingExtension;
    pendingExtension = nil;
    return selected.UTF8String;
}

// Chromium supplies fully composited pixels. Keep them out of AppKit's
// vibrant foreground treatment.
@interface RoamExtensionHost : NSView
@end
@implementation RoamExtensionHost
- (BOOL)allowsVibrancy { return NO; }
- (BOOL)isOpaque { return YES; }
- (void)drawRect:(NSRect)dirty {
    [NSColor.windowBackgroundColor setFill];
    NSRectFill(dirty);
}
@end

void *roam_extension_show(int width, int height) {
    if (!extensionAnchor.window || extensionAnchor.hiddenOrHasHiddenAncestor) return NULL;
    NSViewController *controller = [NSViewController new];
    controller.view = [[RoamExtensionHost alloc] initWithFrame:NSMakeRect(0, 0, width, height)];
    controller.view.wantsLayer = YES;
    extensionPopover = [NSPopover new];
    extensionPopover.appearance = extensionAnchor.window.effectiveAppearance;
    extensionPopover.behavior = NSPopoverBehaviorTransient;
    extensionPopover.animates = !NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion;
    extensionPopover.contentViewController = controller;
    [extensionPopover showRelativeToRect:extensionAnchor.bounds ofView:extensionAnchor preferredEdge:NSMinYEdge];
    return (__bridge void *)controller.view;
}
bool roam_extension_visible(void) {
    return extensionPopover.shown && !extensionAnchor.hiddenOrHasHiddenAncestor;
}
void roam_extension_close(void) {
    [extensionPopover close];
    extensionPopover = nil;
}

bool roam_extension_probe_host(void) {
    NSView *host = extensionPopover.contentViewController.view;
    return host.isOpaque && !host.allowsVibrancy && !host.effectiveAppearance.allowsVibrancy;
}

bool roam_extension_probe(void) {
    NSButton *button = tools[@(extensionBase)];
    if (!button.window || button.hiddenOrHasHiddenAncestor || !button.image ||
        !button.accessibilityLabel.length) return false;
    [button performClick:nil];
    return pendingExtension != nil;
}
