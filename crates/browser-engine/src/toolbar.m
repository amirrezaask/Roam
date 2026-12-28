// Included by macos.m. AppKit tracks native clicks and keyboard focus.
@interface PlyToolButton : NSButton
@property PlyHover *hover;
@end
@implementation PlyToolButton
- (void)drawRect:(NSRect)dirty {
    if (self.enabled && (self.hover.inside || self.highlighted))
        drawHover(NSMakePoint(NSMidX(self.bounds), NSMidY(self.bounds)), 29, self.highlighted);
    [super drawRect:dirty];
}
@end

// Send stable tab identifiers back to Rust, never transient segment indices.
@interface PlyTabs : NSSegmentedControl
@property(copy) NSArray *items;
@end
@implementation PlyTabs
- (void)selectTab:(id)sender {
    NSInteger i = self.selectedSegment;
    if (i >= 0 && (NSUInteger)i < self.items.count)
        emit(96, [self.items[i][0] floatValue], 0);
}
- (void)rightMouseDown:(NSEvent *)event {
    CGFloat x = [self convertPoint:event.locationInWindow fromView:nil].x;
    NSInteger i = floor(x * self.segmentCount / self.bounds.size.width);
    if (i >= 0 && (NSUInteger)i < self.items.count)
        emit(97, [self.items[i][0] floatValue], 0);
}
@end

static NSMutableDictionary<NSNumber *, NSButton *> *tools;
static PlyTabs *tabStrip;
static NSTextField *privateLabel;
static NSData *lastToolbar;
static NSView *bar;
static NSDictionary *lastSnapshot;
// Keep controls in shared glass surfaces. A separate bezel per symbol
// produces hard seams and loses the system toolbar's continuous highlight.
static NSView *capsule(NSInteger tag, CGFloat x, CGFloat width) {
    if (@available(macOS 26.0, *)) {
        static NSMutableDictionary<NSNumber *, NSGlassEffectView *> *groups;
        if (!groups)
            groups = [NSMutableDictionary dictionary];
        NSGlassEffectView *glass = groups[@(tag)];
        if (!glass) {
            glass = [NSGlassEffectView new];
            glass.cornerRadius = 18;
            glass.contentView = [NSView new];
            [bar addSubview:glass];
            groups[@(tag)] = glass;
        }
        glass.hidden = width <= 0;
        glass.frame = NSMakeRect(x, 8, MAX(0, width), 36);
        glass.contentView.frame = glass.bounds;
        return glass.contentView;
    }
    return bar;
}
static void tool(NSView *view, NSInteger code, NSString *symbol, NSString *title, CGFloat x, BOOL enabled) {
    NSButton *button = tools[@(code)];
    if (!button) {
        PlyToolButton *control = [[PlyToolButton alloc] initWithFrame:NSMakeRect(0, 0, 32, 32)];
        control.hover = [[PlyHover alloc] initWithView:control rect:control.bounds];
        control.title = @"";
        control.target = NSApp;
        control.action = @selector(sidebarAction:);
        control.bordered = NO;
        button = control;
        button.tag = code;
        button.imagePosition = NSImageOnly;
        button.symbolConfiguration = [NSImageSymbolConfiguration configurationWithPointSize:15
                                                         weight:NSFontWeightRegular];
        button.imageScaling = NSImageScaleProportionallyDown;
        tools[@(code)] = button;
    }
    if (button.superview != view) [view addSubview:button];
    if (![button.accessibilityLabel isEqual:title]) {
        button.accessibilityLabel = title;
        button.image = [NSImage imageWithSystemSymbolName:symbol accessibilityDescription:title];
    }
    NSString *key = nil;
    for (NSDictionary *command in snapshot[@"commands"]) {
        if ([command[@"code"] integerValue] == code) {
            key = [snapshot[@"keys"][@"browser"][command[@"name"]] firstObject];
            break;
        }
    }
    button.toolTip = key ? [NSString stringWithFormat:@"%@  %@", title, key] : title;
    button.frame = NSMakeRect(x, 2, 32, 32);
    button.autoresizingMask = view.isFlipped ? NSViewMaxYMargin : NSViewMinYMargin;
    button.enabled = enabled;
    button.hidden = NO;
}
void ply_toolbar(const unsigned char *bytes, size_t n) {
    NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:n freeWhenDone:NO];
    if (snapshot == lastSnapshot && [lastToolbar isEqualToData:data])
        return;
    NSView *parent = root();
    if (!parent)
        return;
    if (!bar) {
        CGFloat y = parent.isFlipped ? 0 : parent.bounds.size.height - 52;
        bar = [[NSView alloc] initWithFrame:NSMakeRect(0, y, parent.bounds.size.width, 52)];
        bar.autoresizingMask = NSViewWidthSizable | (parent.isFlipped ? NSViewMaxYMargin : NSViewMinYMargin);
        bar.wantsLayer = YES;
        bar.layer.zPosition = 20;
        [parent addSubview:bar];
    }
    NSView *view = bar;
    lastSnapshot = snapshot;
    lastToolbar = [NSData dataWithBytes:bytes length:n];
    NSDictionary *m = [NSJSONSerialization JSONObjectWithData:lastToolbar options:0 error:nil];
    if (!tools) {
        tools = [NSMutableDictionary dictionary];
        tabStrip = [[PlyTabs alloc] initWithFrame:NSZeroRect];
        tabStrip.target = tabStrip;
        tabStrip.action = @selector(selectTab:);
        tabStrip.trackingMode = NSSegmentSwitchTrackingSelectOne;
        tabStrip.segmentDistribution = NSSegmentDistributionFillEqually;
        tabStrip.controlSize = NSControlSizeLarge;
        tabStrip.autoresizingMask = view.isFlipped ? NSViewMaxYMargin : NSViewMinYMargin;
        tabStrip.segmentStyle = NSSegmentStyleTexturedRounded;
        tabStrip.selectedSegmentBezelColor = NSColor.controlColor;
        privateLabel = [NSTextField labelWithString:@"Private"];
        privateLabel.textColor = NSColor.systemPurpleColor;
        privateLabel.font = [NSFont systemFontOfSize:12 weight:NSFontWeightSemibold];
        privateLabel.autoresizingMask = tabStrip.autoresizingMask;
        [view addSubview:privateLabel];
    }
    NSArray *tabs = m[@"tabs"];
    BOOL horizontal = tabs.count > 0, browser = [m[@"browser"] boolValue];
    CGFloat w = [m[@"width"] doubleValue];
    BOOL compact = horizontal && w < 780;
    BOOL zoom = [m[@"zoom"] boolValue];
    for (NSButton *button in tools.allValues)
        button.hidden = YES;
    NSView *navigation = capsule(0, 84, browser && !compact ? 108 : 36);
    tool(navigation, 28, horizontal ? @"rectangle.stack" : @"sidebar.left",
         horizontal ? @"Tab Groups" : @"Tabs", 2, YES);
    if (browser && !compact) {
        tool(navigation, 2, @"chevron.left", @"Back", 38, [m[@"back"] boolValue]);
        tool(navigation, 3, @"chevron.right", @"Forward", 74, [m[@"forward"] boolValue]);
    }
    CGFloat start = browser && !compact ? 200 : 128;
    CGFloat contextWidth = browser ? (compact ? 72 : 144) : 36;
    NSView *context = capsule(1, start, contextWidth);
    if (browser) {
        tool(context, 1, @"magnifyingglass", @"Search or enter an address", 2, YES);
        tool(context, 65, @"shield.lefthalf.filled", @"Privacy", 38, YES);
        if (!compact) {
            if ([m[@"loading"] boolValue])
                tool(context, 67, @"xmark", @"Stop", 74, YES);
            else
                tool(context, 4, @"arrow.clockwise", @"Reload", 74, YES);
            tool(context, 5, @"chevron.left.forwardslash.chevron.right", @"Developer Tools", 110, YES);
        }
    } else {
        tool(context, 5, @"xmark", @"Close Developer Tools", 2, YES);
    }
    CGFloat rightWidth = (compact ? 72 : 144) + (zoom ? 36 : 0);
    NSView *actions = capsule(2, w - rightWidth - 10, rightWidth);
    tool(actions, 33, @"plus", @"New Tab", rightWidth - 34, YES);
    tool(actions, 13, @"rectangle.split.2x1", @"Split Right", rightWidth - 70, YES);
    if (!compact) {
        tool(actions, 14, @"rectangle.split.1x2", @"Split Down", rightWidth - 106, YES);
        tool(actions, 61, @"arrow.down.circle", @"Downloads", rightWidth - 142, YES);
    }
    if (zoom)
        tool(actions, 16, @"arrow.down.right.and.arrow.up.left", @"Unzoom Pane", 2, YES);
    privateLabel.hidden = ![m[@"private"] boolValue];
    privateLabel.frame = NSMakeRect(start + contextWidth + 8, 17, 62, 18);
    CGFloat left = start + contextWidth + 8 + (privateLabel.hidden ? 0 : 72);
    CGFloat right = w - rightWidth - 18;
    CGFloat width = MIN(right - left - 36, 212 * tabs.count);
    CGFloat origin = left + (right - left - width - 36) / 2;
    NSView *strip = capsule(3, origin, horizontal ? width + 36 : 0);
    if (!horizontal)
        return;
    if (tabStrip.superview != strip) [strip addSubview:tabStrip];
    tabStrip.frame = NSMakeRect(3, 2, width, 32);
    tool(strip, 29, @"xmark", @"Close Tab", width + 2, YES);
    tabStrip.items = tabs;
    tabStrip.segmentCount = tabs.count;
    for (NSUInteger i = 0; i < tabs.count; i++) {
        NSArray *tab = tabs[i];
        [tabStrip setLabel:tab[1] forSegment:i];
        [tabStrip setToolTip:tab[1] forSegment:i];
        [tabStrip setImage:[tab[3] boolValue] ? [NSImage imageWithSystemSymbolName:@"pin.fill"
                              accessibilityDescription:@"Pinned"] : nil forSegment:i];
        [tabStrip setWidth:floor(width / tabs.count) - 5 forSegment:i];
        if ([tab[2] boolValue])
            tabStrip.selectedSegment = i;
    }
}
