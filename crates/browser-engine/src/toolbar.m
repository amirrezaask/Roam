// Included by macos.m. AppKit tracks native clicks and keyboard focus.
@interface RoamToolButton : NSButton
@property RoamHover *hover;
@end
@implementation RoamToolButton
- (BOOL)acceptsFirstMouse:(NSEvent *)event {
    // A click that activates the window can also navigate the current page.
    if (self.target == NSApp && (self.tag == 2 || self.tag == 3 || self.tag == 4 || self.tag == 67)) return YES;
    return [super acceptsFirstMouse:event];
}
- (void)drawRect:(NSRect)dirty {
    if (self.enabled && (self.hover.inside || self.highlighted))
        drawHover(NSMakePoint(NSMidX(self.bounds), NSMidY(self.bounds)), MIN(29, NSWidth(self.bounds)-2), self.highlighted);
    [super drawRect:dirty];
}
@end

// Send stable tab identifiers back to Rust, never transient segment indices.
@interface RoamTabs : NSSegmentedControl
@property(copy) NSArray *items;
@property(copy) NSArray<NSValue *> *frames;
- (void)sizeTopics;
- (NSRect)tabRect:(NSInteger)i;
@end
static RoamTabs *tabStrip;

@interface RoamTabClose : RoamToolButton
@property NSTrackingArea *row;
@property(copy) NSArray *panes;
@property(copy) NSString *tabTitle;
@property BOOL selectedTab, horizontal;
@end
#include "tab_usage.m"
@implementation RoamTabClose
- (void)closeTab:(id)sender { emit(98, self.tag, 0); }
- (void)setRowHovered:(BOOL)inside {
    hoverUsage(self, inside);
    BOOL visible = inside || (!self.horizontal && self.selectedTab);
    if (self.horizontal && self.hidden == visible)
        [tabStrip setNeedsDisplayInRect:[tabStrip convertRect:self.row.rect fromView:self.superview]];
    if (visible && self.hidden)
        animate(self.layer, @"opacity", @0, @1, duration * 0.4);
    self.hidden = !visible;
}
- (void)mouseEntered:(NSEvent *)event {
    if (event.trackingArea == self.row) [self setRowHovered:YES];
    else [super mouseEntered:event];
}
- (void)mouseExited:(NSEvent *)event {
    if (event.trackingArea == self.row) [self setRowHovered:NO];
    else [super mouseExited:event];
}
@end

static NSMutableDictionary<NSNumber *, RoamTabClose *> *closers;
static void placeClose(NSView *parent, NSRect row, NSArray *tab, NSDictionary *usage) {
    RoamTabClose *button = closers[tab[0]];
    if (!button) {
        button = [[RoamTabClose alloc] initWithFrame:NSMakeRect(0, 0, 22, 22)];
        button.hover = [[RoamHover alloc] initWithView:button rect:button.bounds];
        button.bordered = NO;
        button.title = @"";
        button.imagePosition = NSImageOnly;
        button.imageScaling = NSImageScaleProportionallyDown;
        button.contentTintColor = NSColor.secondaryLabelColor;
        button.target = button;
        button.action = @selector(closeTab:);
        button.tag = [tab[0] integerValue];
        button.wantsLayer = YES;
        button.layer.zPosition = 20;
        closers[tab[0]] = button;
    }
    button.panes = usage[[tab[0] stringValue]];
    button.tabTitle = tab[1];
    button.accessibilityLabel = [@"Close " stringByAppendingString:tab[1]];
    button.selectedTab = [tab[2] boolValue];
    if (button.superview != parent || !NSEqualRects(button.row.rect, row)) {
        hoverUsage(button, NO);
        [button.superview removeTrackingArea:button.row];
        if (button.superview != parent) [parent addSubview:button];
        button.row = [[NSTrackingArea alloc] initWithRect:row
            options:NSTrackingMouseEnteredAndExited | NSTrackingActiveInKeyWindow
            owner:button userInfo:nil];
        [parent addTrackingArea:button.row];
        BOOL vertical = parent == root();
        button.horizontal = !vertical;
        button.image = [NSImage imageWithSystemSymbolName:vertical ? @"xmark.circle.fill" : @"xmark"
                               accessibilityDescription:@"Close Tab"];
        button.symbolConfiguration = [NSImageSymbolConfiguration
            configurationWithPointSize:vertical ? 17 : 10 weight:NSFontWeightRegular];
        [button setFrameOrigin:NSMakePoint(vertical ? round(NSMaxX(row)) - 29 : NSMinX(row) + 4, round(NSMidY(row))-11)];
    }
    NSPoint mouse = [parent convertPoint:parent.window.mouseLocationOutsideOfEventStream fromView:nil];
    [button setRowHovered:parent.window.keyWindow && NSPointInRect(mouse, row)];
}

// A mouse-down can precede the tracking area's enter notification. Reveal
// the real control before AppKit dispatches the event and AppKit selects a row.
static RoamTabClose *closeAtPoint(NSPoint windowPoint) {
    for (RoamTabClose *button in closers.allValues) {
        NSView *parent = button.superview;
        if (parent.hiddenOrHasHiddenAncestor) continue;
        NSPoint point = [parent convertPoint:windowPoint fromView:nil];
        if (!NSPointInRect(point, button.frame)) continue;
        [button setRowHovered:YES];
        return button;
    }
    return nil;
}

@implementation RoamTabs
// Keep AppKit's segmented tracking, keyboard navigation and accessibility.
// Its stock bezel adds horizontal gutters and caps the visible height at 28.
- (void)sizeTopics {
    CGFloat width = NSWidth(self.bounds);
    NSUInteger count = self.items.count, headers = 0;
    if (!count) { self.frames = nil; return; }
    CGFloat average = width / count, desired = 0;
    NSDictionary *bold = @{NSFontAttributeName:roamFont(13, NSFontWeightSemibold)};
    NSMutableArray *sizes = [NSMutableArray array];
    for (NSArray *item in self.items) {
        CGFloat size = 0;
        if ([item[7] integerValue]) {
            headers++;
            size = MIN(202, ceil([item[1] sizeWithAttributes:bold].width) + 60);
            desired += size;
        }
        [sizes addObject:@(size)];
    }
    // Reserve room for favicons and close targets even with several long headings.
    CGFloat room = width - (count - headers) * MIN(84, average);
    CGFloat scale = headers ? MIN(1, room / desired) : 1;
    CGFloat regular = headers < count ? (width - desired * scale) / (count - headers) : 0;
    NSMutableArray *frames = [NSMutableArray array];
    CGFloat edge = 0;
    for (NSUInteger i = 0; i < count; i++) {
        CGFloat left = round(edge), size = [sizes[i] doubleValue];
        edge += headers == count ? average : size ? size * scale : regular;
        NSRect rect = NSMakeRect(left, 0, round(edge) - left, NSHeight(self.bounds));
        [frames addObject:[NSValue valueWithRect:rect]];
        [self setWidth:NSWidth(rect) forSegment:i];
    }
    self.frames = frames;
}
- (NSRect)tabRect:(NSInteger)i {
    if (self.frames.count == (NSUInteger)self.segmentCount && i >= 0 && i < self.segmentCount)
        return self.frames[i].rectValue;
    CGFloat step = NSWidth(self.bounds) / self.segmentCount;
    CGFloat x = round(i * step);
    return NSMakeRect(x, 0, round((i + 1) * step) - x, NSHeight(self.bounds));
}
- (void)drawRect:(NSRect)dirty {
    NSColor *track = darkUI ? [NSColor colorWithSRGBRed:0.235 green:0.235 blue:0.235 alpha:1] :
        [NSColor colorWithSRGBRed:219./255 green:219./255 blue:222./255 alpha:1];
    [track setFill];
    // Each topic and its expanded tabs share a track, separated by a six-point gutter.
    for (NSInteger start = 0; start < self.segmentCount;) {
        NSInteger end = start;
        while (end + 1 < self.segmentCount && [self.items[start][6] isEqual:self.items[end + 1][6]]) end++;
        NSRect run = NSUnionRect([self tabRect:start], [self tabRect:end]);
        if (start) {run.origin.x += 3; run.size.width -= 3;}
        if (end + 1 < self.segmentCount) run.size.width -= 3;
        [[NSBezierPath bezierPathWithRoundedRect:run xRadius:16 yRadius:16] fill];
        start = end + 1;
    }
    NSMutableParagraphStyle *style = [NSMutableParagraphStyle new];
    style.lineBreakMode = NSLineBreakByTruncatingTail;
    NSDictionary *attrs = @{NSFontAttributeName:roamFont(13, darkUI ? NSFontWeightMedium : NSFontWeightRegular),
        NSForegroundColorAttributeName:NSColor.labelColor, NSParagraphStyleAttributeName:style};
    for (NSInteger i = 0; i < self.segmentCount; i++) {
        NSRect rect = [self tabRect:i];
        if (!NSIntersectsRect(rect, dirty)) continue;
        NSArray *item = self.items[i];
        BOOL starts = i && ![item[6] isEqual:self.items[i - 1][6]];
        if (starts) {rect.origin.x += 3; rect.size.width -= 3;}
        if (i + 1 < self.segmentCount && ![item[6] isEqual:self.items[i + 1][6]]) rect.size.width -= 3;
        BOOL active = self.selectedSegment == i;
        RoamTabClose *close = closers[self.items[i][0]];
        BOOL hovered = ![item[7] integerValue] && close && !close.hidden;
        NSBezierPath *pill = [NSBezierPath bezierPathWithRoundedRect:NSInsetRect(rect, 2, 2)
                                                            xRadius:14 yRadius:14];
        if (active) {
            [NSGraphicsContext saveGraphicsState];
            NSShadow *shadow = [NSShadow new];
            shadow.shadowBlurRadius = 1.5;
            shadow.shadowOffset = NSMakeSize(0, -0.5);
            shadow.shadowColor = [NSColor colorWithWhite:0 alpha:darkUI ? 0.85 : 0.17];
            [shadow set];
            NSColor *face = darkUI ? [NSColor colorWithSRGBRed:0.27 green:0.27 blue:0.27 alpha:1] :
                [NSColor colorWithSRGBRed:245./255 green:246./255 blue:249./255 alpha:1];
            [face setFill];
            [pill fill];
            [NSGraphicsContext restoreGraphicsState];
            NSColor *glow = [NSColor colorWithWhite:1 alpha:darkUI ? 0.05 : 0.32];
            NSGradient *edge = [[NSGradient alloc] initWithColors:@[glow, NSColor.clearColor, glow]];
            [edge drawInBezierPath:pill angle:90];
            [[NSColor colorWithWhite:1 alpha:darkUI ? 0.08 : 0.85] setStroke];
            [[NSBezierPath bezierPathWithRoundedRect:NSInsetRect(rect, 2.5, 2.5)
                                             xRadius:13.5 yRadius:13.5] stroke];
        } else if (hovered) {
            [[NSColor colorWithWhite:1 alpha:darkUI ? 0.08 : 0.33] setFill];
            [pill fill];
        }
        if ([item[7] integerValue]) {
            NSDictionary *bold = @{NSFontAttributeName:roamFont(13, NSFontWeightSemibold),
                NSForegroundColorAttributeName:NSColor.labelColor, NSParagraphStyleAttributeName:style};
            NSString *count = [item[7] stringValue];
            CGFloat countWidth = ceil([count sizeWithAttributes:attrs].width);
            CGFloat available = NSWidth(rect) - countWidth - 44;
            CGFloat labelWidth = MIN(available, ceil([item[1] sizeWithAttributes:bold].width));
            CGFloat left = round(NSMidX(rect) - (labelWidth + countWidth + 22) / 2);
            [item[1] drawInRect:NSMakeRect(left, 8, labelWidth, 17) withAttributes:bold];
            left += labelWidth + 6;
            [count drawAtPoint:NSMakePoint(left, 8) withAttributes:@{NSFontAttributeName:attrs[NSFontAttributeName],
                NSForegroundColorAttributeName:NSColor.secondaryLabelColor}];
            [symbol(item[3]) drawInRect:NSMakeRect(left + countWidth + 5, 11, 10, 10) fromRect:NSZeroRect
                operation:NSCompositingOperationSourceOver fraction:0.75 respectFlipped:YES hints:nil];
            continue;
        }
        if (i && !starts && ![self.items[i-1][7] integerValue] && !active && self.selectedSegment != i - 1) {
            [[NSColor colorWithWhite:darkUI ? 1 : 0 alpha:darkUI ? 0.12 : 0.05] setFill];
            NSRectFillUsingOperation(NSMakeRect(NSMinX(rect), 8, 1, 16), NSCompositingOperationSourceOver);
        }
        NSString *title = [self labelForSegment:i];
        NSSize size = [title sizeWithAttributes:attrs];
        CGFloat width = MIN(ceil(size.width), NSWidth(rect) - 48);
        CGFloat x = round(NSMidX(rect) - (width + 20) / 2);
        // Long titles make room for the hover control without moving the text.
        if (!hovered || x >= NSMinX(rect) + 26) {
            NSRect icon = NSMakeRect(x, 8, 16, 16);
            if (darkUI && [self.items[i][5] boolValue]) {
                [NSColor.whiteColor setFill];
                [[NSBezierPath bezierPathWithRoundedRect:NSInsetRect(icon, -1, -1) xRadius:3 yRadius:3] fill];
            }
            [[self imageForSegment:i] drawInRect:icon fromRect:NSZeroRect
                operation:NSCompositingOperationSourceOver fraction:1 respectFlipped:YES hints:nil];
        }
        [title drawInRect:NSMakeRect(x + 20, round((32 - size.height) / 2), width, ceil(size.height))
            withAttributes:attrs];
    }
}
- (void)selectTab:(id)sender {
    NSInteger i = self.selectedSegment;
    if (i >= 0 && (NSUInteger)i < self.items.count)
        emit([self.items[i][7] integerValue] ? 99 : 96, [self.items[i][0] floatValue], 0);
}
- (void)rightMouseDown:(NSEvent *)event {
    CGFloat x = [self convertPoint:event.locationInWindow fromView:nil].x;
    NSInteger i = 0;
    while (i < self.segmentCount && x >= NSMaxX([self tabRect:i])) i++;
    if (i >= 0 && (NSUInteger)i < self.items.count)
        emit([self.items[i][7] integerValue] ? 109 : 97, [self.items[i][0] floatValue], 0);
}
@end

@interface RoamLocationButton : NSButton
@end
@implementation RoamLocationButton
- (void)resetCursorRects {
    [self addCursorRect:self.bounds cursor:NSCursor.IBeamCursor];
}
- (BOOL)acceptsFirstMouse:(NSEvent *)event { return YES; }
@end

static NSMutableDictionary<NSNumber *, NSButton *> *tools;
// These actions stay in AppKit. Sharing opens the native picker and never
// sends a URL directly. Overview buttons return stable tab IDs to Rust.
enum { RoamShare = -101, RoamOverview = -102 };
@interface RoamPageActions : NSObject
@property NSPopover *overview;
@property NSSharingServicePicker *picker;
@end
static RoamPageActions *pageActions;
@implementation RoamPageActions
- (void)share:(NSButton *)sender {
    NSString *url = browserMenus.state[@"shareUrl"];
    if (![url isKindOfClass:NSString.class]) return;
    self.picker = [[NSSharingServicePicker alloc] initWithItems:@[[NSURL URLWithString:url]]];
    [self.picker showRelativeToRect:sender.bounds ofView:sender preferredEdge:NSMinYEdge];
}
- (void)select:(NSButton *)sender {
    [self.overview close];
    emit(96, sender.tag, 0);
}
- (void)showTabs:(NSButton *)sender {
    if (self.overview.shown) { [self.overview close]; return; }
    NSArray *tabs = browserMenus.state[@"overview"];
    NSUInteger columns = MIN(tabs.count, sender.window.frame.size.width < 720 ? 2 : 3);
    if (!columns) return;
    CGFloat width = 16 + columns * 196, height = 16 + ceil((double)tabs.count / columns) * 96;
    NSView *grid = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, width, height)];
    for (NSUInteger i = 0; i < tabs.count; i++) {
        NSArray *tab = tabs[i];
        NSButton *item = [NSButton buttonWithTitle:tab[1] image:symbol(tab[3]) target:self action:@selector(select:)];
        item.frame = NSMakeRect(12 + (i % columns)*196, height - 100 - (i/columns)*96, 188, 88);
        item.tag = [tab[0] integerValue];
        item.bezelStyle = NSBezelStyleFlexiblePush;
        item.imagePosition = NSImageAbove;
        item.symbolConfiguration = [NSImageSymbolConfiguration configurationWithPointSize:25 weight:NSFontWeightRegular];
        item.font = roamFont(13, NSFontWeightRegular);
        item.cell.lineBreakMode = NSLineBreakByTruncatingTail;
        item.toolTip = tab[1];
        item.accessibilitySelected = [tab[2] boolValue];
        if (item.accessibilitySelected) {
            item.bezelColor = NSColor.controlAccentColor;
            item.contentTintColor = NSColor.whiteColor;
        }
        [grid addSubview:item];
    }
    NSScrollView *scroll = [[NSScrollView alloc] initWithFrame:NSMakeRect(0,0,width,MIN(height, sender.window.frame.size.height * .65))];
    scroll.drawsBackground = NO;
    scroll.hasVerticalScroller = height > NSHeight(scroll.bounds);
    scroll.documentView = grid;
    [grid scrollPoint:NSMakePoint(0, height - NSHeight(scroll.bounds))];
    NSViewController *controller = [NSViewController new];
    controller.view = scroll;
    self.overview = [NSPopover new];
    self.overview.behavior = NSPopoverBehaviorTransient;
    self.overview.animates = duration > 0;
    self.overview.contentViewController = controller;
    [self.overview showRelativeToRect:sender.bounds ofView:sender preferredEdge:NSMinYEdge];
}
@end
static NSView *bar, *tabRow;
static NSImageView *searchIcon;
static NSDictionary *lastSnapshot;
static BOOL railToggled;
static __weak NSView *locationGlass;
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
        NSRect previous = glass.frame;
        BOOL move = railToggled && !glass.hidden && NSWidth(previous) > 0 && width > 0;
        glass.hidden = width <= 0;
        glass.frame = NSMakeRect(x, 8, MAX(0, width), 36);
        glass.contentView.frame = glass.bounds;
        CGFloat delta = move ? NSMidX(previous) - NSMidX(glass.frame) : 0;
        double seconds = bar.inLiveResize || glass.hidden ? 0 : duration;
        shiftChrome(glass, delta, seconds);
        if (tag == 1) {
            locationGlass = glass;
            if (address.anchored && (delta || !seconds)) {
                // A fresh editor has no prior presentation of its own.
                NSString *key = @"roam.transform.translation.x";
                CAAnimation *move = [glass.layer animationForKey:key];
                if (move) [address.layer addAnimation:move forKey:key];
                else [address.layer removeAnimationForKey:key];
            }
        }
        return glass.contentView;
    }
    return bar;
}
static void tool(NSView *view, NSInteger code, NSString *symbol, NSString *title, CGFloat x, BOOL enabled) {
    NSButton *button = tools[@(code)];
    if (!button) {
        RoamToolButton *control = [[RoamToolButton alloc] initWithFrame:NSMakeRect(0, 0, 32, 32)];
        control.hover = [[RoamHover alloc] initWithView:control rect:control.bounds];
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
    if (![button.accessibilityLabel isEqual:title] || ![button.identifier isEqual:symbol]) {
        button.identifier = symbol;
        button.accessibilityLabel = title;
        button.image = [NSImage imageWithSystemSymbolName:symbol accessibilityDescription:title];
    }
    NSString *key = browserShortcut(code);
    button.toolTip = key ? [NSString stringWithFormat:@"%@  %@", title, key] : title;
    button.frame = NSMakeRect(x, 2, 32, 32);
    button.autoresizingMask = view.isFlipped ? NSViewMaxYMargin : NSViewMinYMargin;
    button.enabled = enabled;
    button.hidden = NO;
}
// Keep progress attached to the focused location rather than spanning unrelated panes.
static void updateProgress(NSView *context, NSDictionary *model) {
    static CALayer *line;
    static NSInteger pane = -1;
    BOOL loading = [model[@"browser"] boolValue] && [model[@"loading"] boolValue];
    if (!loading && !line) return;
    if (!line) {
        line = [CALayer layer];
        line.cornerRadius = 1;
        line.anchorPoint = CGPointMake(0, 0.5);
        context.wantsLayer = YES;
        [context.layer addSublayer:line];
    }
    NSInteger next = [model[@"paneID"] integerValue];
    CGFloat available = MAX(0, NSWidth(context.bounds) - 32);
    CGFloat fraction = MAX(0.04, MIN(1, [model[@"progress"] doubleValue] / 100));
    BOOL reset = next != pane || line.opacity == 0;
    CALayer *presentation = line.presentationLayer ?: line;
    CGFloat old = reset ? 0 : presentation.bounds.size.width;
    CGFloat width = loading ? available * fraction : available;
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    line.backgroundColor = (accent ?: NSColor.controlAccentColor).CGColor;
    line.position = CGPointMake(16, context.isFlipped ? 34 : 2);
    line.bounds = CGRectMake(0, 0, width, 2);
    line.opacity = loading ? 1 : 0;
    [CATransaction commit];
    if (loading || !reset)
        animate(line, @"bounds.size.width", @(old), @(width), duration * 0.48);
    if (!loading && !reset)
        animate(line, @"opacity", @1, @0, duration * 0.75);
    else if (loading || next != pane || !duration)
        [line removeAnimationForKey:@"roam.opacity"];
    pane = next;
}

void roam_toolbar(const unsigned char *bytes, size_t n);
#include "extension_toolbar.m"

bool roam_toolbar_current(void) {
    if (!lastToolbar || snapshot != lastSnapshot) return false;
    if (pageFind) positionFind();
    return true;
}

void roam_toolbar(const unsigned char *bytes, size_t n) {
    NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:n freeWhenDone:NO];
    if (snapshot == lastSnapshot && [lastToolbar isEqualToData:data]) {
        if (pageFind) positionFind();
        return;
    }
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
        tabRow = [NSView new];
        tabRow.autoresizingMask = bar.autoresizingMask;
        tabRow.wantsLayer = YES;
        tabRow.layer.zPosition = 19;
        [parent addSubview:tabRow];
    }
    NSView *view = bar;
    BOOL bindingsChanged = lastSnapshot != snapshot;
    lastSnapshot = snapshot;
    lastToolbar = [NSData dataWithBytes:bytes length:n];
    NSDictionary *m = [NSJSONSerialization JSONObjectWithData:lastToolbar options:0 error:nil];
    syncBrowserMenus(m, bindingsChanged);
    if (!tools) {
        closers = [NSMutableDictionary dictionary];
        tools = [NSMutableDictionary dictionary];
        tabStrip = [[RoamTabs alloc] initWithFrame:NSZeroRect];
        tabStrip.target = tabStrip;
        tabStrip.action = @selector(selectTab:);
        tabStrip.trackingMode = NSSegmentSwitchTrackingSelectOne;
        tabStrip.segmentDistribution = NSSegmentDistributionFill;
        tabStrip.controlSize = NSControlSizeLarge;
        tabStrip.autoresizingMask = view.isFlipped ? NSViewMaxYMargin : NSViewMinYMargin;
        tabStrip.segmentStyle = NSSegmentStyleSeparated;
        pageActions = [RoamPageActions new];
    }
    NSArray *tabs = m[@"tabs"];
    BOOL horizontal = tabs.count > 0, browser = [m[@"browser"] boolValue];
    CGFloat w = [m[@"width"] doubleValue];
    BOOL compact = (horizontal || browser) && w < 780;
    BOOL zoom = [m[@"zoom"] boolValue];
    if (paneZoom != zoom) {
        paneZoom = zoom;
        for (RoamTile *tile in canvas.subviews) {
            NSView *body = tile.subviews.firstObject;
            if ([body isKindOfClass:RoamTerminal.class]) [(RoamTerminal *)body layoutFind];
        }
    }
    if (activePane != [m[@"paneID"] intValue] || !browser) [extensionPopover close];
    activePane = [m[@"paneID"] intValue];
    if (pageFind && (pageFind.pane != activePane || !browser)) dismissFind();
    positionFind();
    multiplePanes = [m[@"multiple"] boolValue];
    canDetach = [m[@"canDetach"] boolValue];
    if (zoom && !restoreGlass) {
        restoreGlass = [NSGlassEffectView new];
        restoreGlass.cornerRadius = 18;
        restoreGlass.contentView = [NSView new];
        restoreGlass.wantsLayer = YES;
        restoreGlass.layer.zPosition = 15;
        [parent addSubview:restoreGlass];
        RoamToolButton *button = [[RoamToolButton alloc] initWithFrame:NSMakeRect(0,0,36,36)];
        button.hover = [[RoamHover alloc] initWithView:button rect:button.bounds];
        button.title = @"";
        button.imagePosition = NSImageOnly;
        button.bordered = NO;
        button.target = NSApp;
        button.action = @selector(sidebarAction:);
        button.tag = 16;
        button.image = [NSImage imageWithSystemSymbolName:@"arrow.down.right.and.arrow.up.left" accessibilityDescription:@"Unzoom Pane (floating control)"];
        button.accessibilityLabel = button.toolTip = @"Unzoom Pane (floating control)";
        [restoreGlass.contentView addSubview:button];
    }
    if (zoom) {
        CGFloat top = [m[@"paneTop"] doubleValue]+12;
        restoreGlass.frame = NSMakeRect([m[@"paneRight"] doubleValue]-48,
            parent.isFlipped ? top : NSHeight(parent.bounds)-top-36,36,36);
        restoreGlass.autoresizingMask = NSViewMinXMargin | (parent.isFlipped ? NSViewMaxYMargin : NSViewMinYMargin);
        restoreGlass.contentView.frame = restoreGlass.bounds;
        if (restoreGlass.hidden) animate(restoreGlass.layer,@"opacity",@0,@1,duration);
    }
    restoreGlass.hidden = !zoom;
    for (NSButton *button in tools.allValues)
        button.hidden = YES;
    CGFloat rail = [m[@"sidebar"] doubleValue];
    static CGFloat lastWidth, lastRail;
    railToggled = w == lastWidth && (rail > 0) != (lastRail > 0);
    lastWidth = w;
    lastRail = rail;
    BOOL isTerminal=[m[@"terminal"] boolValue];
    BOOL agent=[m[@"agent"] boolValue];
    BOOL private = [m[@"private"] boolValue];
    CGFloat rightWidth = browser ? 112 : 40;
    CGFloat right = w - rightWidth - 16 - (browser && private && !compact ? 44 : 0);
    const CGFloat leading = 96, historyWidth = 74;
    NSView *badge = capsule(3, leading, private ? 92 : 0);
    if (private) {
        tool(badge, 28, @"sidebar.left", @"Private Browsing", 2, YES);
        NSButton *button = tools[@28];
        button.frame = NSMakeRect(2, 2, 88, 32);
        button.title = @" Private";
        button.imagePosition = NSImageLeft;
        button.font = roamFont(13, NSFontWeightMedium);
    }
    CGFloat origin = leading + (private ? 98 : 0);
    BOOL separate = browser && !compact && rail > 0 && right - rail >= historyWidth + 196 && ![m[@"rightSidebar"] boolValue];
    CGFloat historyX = separate ? MAX(origin, rail + 8) : origin;
    NSView *history = capsule(0, historyX, browser ? historyWidth : 0);
    if (browser) {
        static NSBox *divider;
        if (!divider) {
            divider = [NSBox new];
            divider.boxType = NSBoxSeparator;
            divider.frame = NSMakeRect(36, 8, 1, 20);
            [history addSubview:divider];
        }
        tool(history, 2, @"chevron.left", @"Back", 2, [m[@"back"] boolValue]);
        tool(history, 3, @"chevron.right", @"Forward", 40, [m[@"forward"] boolValue]);
    }
    CGFloat start = browser ? historyX + historyWidth + 8 : origin;

    // Reserve room for the focused location before allocating action slots.
    CGFloat room = right - start - 172;
    NSUInteger slots = browser ? MIN(extensionActions.count, MIN(4, floor(MAX(0, room - 8) / 36))) : 0;
    CGFloat extensionWidth = slots ? slots * 36 + 8 : 0;
    start += extensionWidth;
    CGFloat contextWidth = agent ? 108 : isTerminal ? (w>820 ? 268 : 108) : 36;
    if (browser) {
        CGFloat space = right - start;
        contextWidth = MIN(space, MIN(784, MAX(320, round(w * 0.46))));
        CGFloat center = (w + ([m[@"rightSidebar"] boolValue] ? -rail : rail)) / 2;
        start = MAX(start, MIN(right - contextWidth, round(center - contextWidth / 2)));
    }
    extensionButtons(capsule(5, start - extensionWidth, slots * 36), slots);
    NSView *context = capsule(1, start, contextWidth);
    context.appearance = browser && private ? [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua] : nil;
    context.wantsLayer = YES;
    context.layer.cornerRadius = 18;
    context.layer.backgroundColor = browser && private ? [NSColor colorWithWhite:.25 alpha:.8].CGColor : nil;
    NSView *shield = capsule(4, start + contextWidth + 6, browser && private && !compact ? 36 : 0);
    if (browser && private && !compact)
        tool(shield, 65, @"shield.lefthalf.filled", @"Privacy", 2, YES);
    updateProgress(context, m);
    location.hidden = !browser;
    searchIcon.hidden = !browser;
    if (agent) {
        tool(context,134,@"square.and.pencil",@"New Conversation",2,YES);
        tool(context,135,@"clock",@"Conversation History",38,YES);
        tool(context,136,[m[@"working"] intValue] ? @"waveform.circle.fill" : @"waveform.circle",@"Agent Activity",74,YES);
    } else if (isTerminal) {
        tool(context,111,@"magnifyingglass",@"Find in Terminal",2,YES);
        tool(context,112,@"eraser",@"Clear Terminal",38,YES);
        tool(context,113,@"folder",@"Terminal Directory",74,YES);
        NSButton *folder=tools[@113];
        folder.frame=NSMakeRect(74,2,contextWidth-76,32);
        folder.imagePosition=w>820 ? NSImageLeft : NSImageOnly;
        folder.font=roamFont(12, NSFontWeightMedium);
        folder.cell.lineBreakMode=NSLineBreakByTruncatingTail;
        folder.title=[NSString stringWithFormat:@"  %@  ·  %@",[m[@"directory"] lastPathComponent],m[@"shell"]];
        folder.toolTip=m[@"directory"];
    } else if (browser) {
        if (!location) {
            location = [[RoamLocationButton alloc] initWithFrame:NSZeroRect];
            location.target = NSApp;
            location.action = @selector(sidebarAction:);
            location.bordered = NO;
            location.tag = 1;
            location.cell.lineBreakMode = NSLineBreakByTruncatingMiddle;
            location.accessibilityLabel = @"Search or enter an address";
        }
        if (location.superview != context) [context addSubview:location];
        NSString *host = m[@"address"];
        BOOL empty = !host.length;
        location.font = roamFont(13, NSFontWeightRegular);
        location.title = empty ? @"Search or enter website name" : host;
        location.toolTip = empty ? location.title : host;
        location.contentTintColor = empty ? NSColor.secondaryLabelColor : NSColor.labelColor;
        location.frame = NSMakeRect(26, 2, contextWidth - 52, 32);

        if (!searchIcon) {
            searchIcon = addressSymbol(@"magnifyingglass");
            searchIcon.frame = NSMakeRect(11, 11, 14, 14);
            [context addSubview:searchIcon];
        }
        searchIcon.hidden = !empty;
        searchIcon.contentTintColor = private ? NSColor.lightGrayColor : NSColor.secondaryLabelColor;
        if ([m[@"loading"] boolValue])
            tool(context, 67, @"xmark", @"Stop", contextWidth-34, YES);
        else if (!empty)
            tool(context, 4, @"arrow.clockwise", @"Reload", contextWidth-34, !empty);
        location.alphaValue = address.anchored ? 0 : 1;
        location.accessibilityHidden = address.anchored;
        if (address.anchored) address.needsLayout = YES;
    } else if ([m[@"metal"] boolValue]) {
        tool(context, 74, @"eraser", @"Clear Test Text", 2, YES);
    } else {
        tool(context, 5, @"xmark", @"Close Developer Tools", 2, YES);
    }
    NSView *actions = capsule(2, w - rightWidth - 8, rightWidth);
    tool(actions, 33, @"plus", @"New Tab", browser ? 40 : 4, YES);
    if (browser) {
        tool(actions, RoamShare, @"square.and.arrow.up", @"Share", 4,
             [m[@"shareUrl"] isKindOfClass:NSString.class]);
        tools[@(RoamShare)].target = pageActions;
        tools[@(RoamShare)].action = @selector(share:);
        tool(actions, RoamOverview, @"square.on.square", @"Tab Overview", 76, YES);
        tools[@(RoamOverview)].target = pageActions;
        tools[@(RoamOverview)].action = @selector(showTabs:);
    }
    BOOL revealing = horizontal && tabRow.hidden;
    tabRow.hidden = !horizontal;
    if (revealing || !duration) {
        animate(tabRow.layer, @"opacity", @0, @1, duration * .65);
        animate(tabRow.layer, @"transform.translation.y",
                @(parent.isFlipped ? -12 : 12), @0, duration);
    }
    NSArray *rows = horizontal ? tabs : m[@"rail"];
    NSMutableSet *unused = [NSMutableSet setWithArray:closers.allKeys];
    for (NSArray *tab in rows)
        if (!horizontal || ![tab[7] integerValue]) [unused removeObject:tab[0]];
    for (NSNumber *key in unused) {
        RoamTabClose *button = closers[key];
        hoverUsage(button, NO);
        [button.superview removeTrackingArea:button.row];
        [button removeFromSuperview];
        [closers removeObjectForKey:key];
    }
    tabStrip.hidden = !horizontal;
    if (!horizontal) {
        for (NSArray *tab in rows) {
            CGFloat y = [tab[4] doubleValue], h = [tab[6] doubleValue];
            if (!parent.isFlipped) y = NSHeight(parent.bounds) - y - h;
            placeClose(parent, NSMakeRect([tab[3] doubleValue], y, [tab[5] doubleValue], h), tab, m[@"usage"]);
            shiftChrome(closers[tab[0]], railToggled ? ([m[@"rightSidebar"] boolValue] ? rail : -rail) : 0,
                        duration);
        }
        return;
    }
    CGFloat top = NSHeight(bar.bounds), height = [m[@"chromeHeight"] doubleValue] - top;
    CGFloat y = parent.isFlipped ? top : NSHeight(parent.bounds) - top - height;
    tabRow.frame = NSMakeRect(0, y, w, height);
    if (tabStrip.superview != tabRow) [tabRow addSubview:tabStrip];
    tabStrip.frame = NSMakeRect(8, height - 32, w - 16, 32);
    tabStrip.needsDisplay = YES;
    // A changed title or loading progress must never restart the tab transition.
    if (!duration || revealing || tabRow.inLiveResize) {
        [tabStrip.layer removeAnimationForKey:@"roam.tabs"];
    } else if (tabs.count != tabStrip.items.count) {
        CATransition *transition = [CATransition animation];
        transition.type = kCATransitionFade;
        transition.duration = duration * .65;
        [tabStrip.layer addAnimation:transition forKey:@"roam.tabs"];
    }
    tabStrip.items = tabs;
    tabStrip.segmentCount = tabs.count;
    [tabStrip sizeTopics];
    for (NSUInteger i = 0; i < tabs.count; i++) {
        NSArray *tab = tabs[i];
        if ([tab[7] integerValue]) {
            NSString *label = [NSString stringWithFormat:@"%@, %@ tabs", tab[1], tab[7]];
            [tabStrip setLabel:label forSegment:i];
            [tabStrip setToolTip:label forSegment:i];
            [tabStrip setImage:nil forSegment:i];
            if ([tab[2] boolValue]) tabStrip.selectedSegment = i;
            continue;
        }
        placeClose(tabRow, [tabStrip convertRect:[tabStrip tabRect:i] toView:tabRow], tab, m[@"usage"]);
        NSImage *icon = nil;
        if (tab[4] != NSNull.null) {
            for (RoamTile *tile in canvas.subviews)
                if (tile.pane == [tab[4] intValue]) {
                    icon = tile.icon;
                    break;
                }
        }
        if (!icon) icon = [NSImage imageWithSystemSymbolName:tab[3] accessibilityDescription:nil];
        [tabStrip setImage:icon forSegment:i];
        [tabStrip setImageScaling:NSImageScaleProportionallyDown forSegment:i];
        [tabStrip setLabel:tab[1] forSegment:i];
        [tabStrip setToolTip:nil forSegment:i];
        if ([tab[2] boolValue])
            tabStrip.selectedSegment = i;
    }
}
