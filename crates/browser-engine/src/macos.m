// Rust drives the AppKit event loop. AppKit owns native controls and CEF hosts.
#import <AppKit/AppKit.h>
#include "web_notifications.m"
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <QuartzCore/QuartzCore.h>

static void emit(int code, float x, float y);
static NSView *root(void);
static NSGlassEffectView *restoreGlass;
static NSData *lastToolbar;
static BOOL paneZoom, multiplePanes, canDetach;
static int activePane;
static void paneItem(NSMenu *menu, int pane, int code, NSString *title, NSString *icon);
static void appendPaneActions(NSMenu *menu, int pane);
@interface RoamApplication : NSApplication
@property(nonatomic, getter=isHandlingSendEvent) BOOL handlingSendEvent;
@end

static NSMutableArray<NSData *> *externalLinks;

size_t roam_next_url(unsigned char *bytes, size_t capacity) {
    NSData *data = externalLinks.firstObject;
    if (!data) return 0;
    [externalLinks removeObjectAtIndex:0];
    if (data.length > capacity) return 0;
    [data getBytes:bytes length:data.length];
    return data.length;
}

@implementation RoamApplication
- (void)openWebLink:(NSAppleEventDescriptor *)event reply:(NSAppleEventDescriptor *)reply {
    NSString *url = [event paramDescriptorForKeyword:keyDirectObject].stringValue;
    if (!url.length || url.length > 8192 || externalLinks.count >= 64) return;
    NSData *data = [url dataUsingEncoding:NSUTF8StringEncoding];
    if (!data.length || data.length > 8192) return;
    [externalLinks addObject:data];
    NSWindow *window = root().window;
    if (window.miniaturized) [window deminiaturize:nil];
    [window makeKeyAndOrderFront:nil];
}
- (void)browserDefaults:(id)sender {
    [NSWorkspace.sharedWorkspace openURL:[NSURL URLWithString:
        @"x-apple.systempreferences:com.apple.Desktop-Settings.extension"]];
}
- (void)showSidebarMenu:(NSMenu *)menu {
    [menu popUpMenuPositioningItem:nil atLocation:NSEvent.mouseLocation inView:nil];
}
- (void)paneAction:(NSMenuItem *)item {
    emit(132, [item.representedObject intValue], item.tag);
}
- (void)sidebarAction:(NSMenuItem *)item {
    emit((int)item.tag, 0, 0);
}
- (void)closeWorkspace:(id)sender {
    // Defer teardown to the shell's poll, outside AppKit's button tracking loop.
    emit(30, 0, 0);
}
- (void)sendEvent:(NSEvent *)event {
    BOOL previous = self.handlingSendEvent;
    self.handlingSendEvent = YES;
    @try {
        [super sendEvent:event];
    } @finally {
        self.handlingSendEvent = previous;
    }
}
@end

// Import only app-owned preferences once. Never resurrect a cleared setting.
static void migratePreferences(void) {
    NSUserDefaults *defaults = NSUserDefaults.standardUserDefaults;
    if ([defaults boolForKey:@"RoamPreferencesImported"]) return;
    NSString *bundle = NSBundle.mainBundle.bundleIdentifier;
    NSString *old = [bundle isEqualToString:@"org.roam.browser"] ? @"org.ply.browser" : @"local.ply.probe";
    NSDictionary *agent = [defaults persistentDomainForName:old];
    for (NSString *key in @[@"AgentExecutable", @"AgentNotifications", @"SteerOnReturn"]) {
        id value = agent[[@"Ply" stringByAppendingString:key]];
        NSString *name = [@"Roam" stringByAppendingString:key];
        if (value && ![defaults objectForKey:name]) [defaults setObject:value forKey:name];
    }
    NSDictionary *terminal = [defaults persistentDomainForName:@"io.ply.terminal.preferences"];
    if (terminal.count && ![defaults persistentDomainForName:@"io.roam.terminal.preferences"].count)
        [defaults setPersistentDomain:terminal forName:@"io.roam.terminal.preferences"];
    [defaults setBool:YES forKey:@"RoamPreferencesImported"];
}

void roam_bootstrap(bool regular) {
    [RoamApplication sharedApplication];
    if (!regular) return;
    if (!getenv("ROAM_DATA_DIR") && !getenv("ROAM_CHECK_URL")) migratePreferences();
    installWebBanners();
    externalLinks = [NSMutableArray array];
    [NSAppleEventManager.sharedAppleEventManager setEventHandler:NSApp
        andSelector:@selector(openWebLink:reply:) forEventClass:kInternetEventClass
        andEventID:kAEGetURL];
}

static __weak NSView *workspaceRoot;
void roam_set_root(NSView *view) { workspaceRoot = view; }
static NSView *root(void) { return workspaceRoot; }

void *roam_parent(void) { return (__bridge void *)root(); }
void roam_insert(const unsigned char *bytes, size_t length) {
    NSString *text = [[NSString alloc] initWithBytes:bytes
                                              length:length
                                            encoding:NSUTF8StringEncoding];
    id target = root().window.firstResponder;
    if ([target respondsToSelector:@selector(insertText:replacementRange:)])
        [target insertText:text replacementRange:NSMakeRange(NSNotFound, 0)];
}
void roam_detach(void *handle) {
    @autoreleasepool {
        NSView *view = (__bridge NSView *)handle;
        [view removeFromSuperview];
    }
}

// Chromium receives native scroll, trackpad, IME and accessibility events directly.
// Intercept shell shortcuts only in our own window, including when a page has focus.
typedef struct {
    int code;
    float x, y;
} RoamEvent;
static NSMutableArray<NSValue *> *commands;
static void emit(int code, float x, float y) {
    RoamEvent e = {code, x, y};
    [commands addObject:[NSValue valueWithBytes:&e objCType:@encode(RoamEvent)]];
}
bool roam_primary_button_down(void) { return (NSEvent.pressedMouseButtons & 1) != 0; }
int roam_command(RoamEvent *output) {
    NSValue *first = commands.firstObject;
    if (!first)
        return 0;
    [first getValue:output size:sizeof(RoamEvent)];
    [commands removeObjectAtIndex:0];
    return 1;
}

#include "interface_font.m"
static BOOL darkUI = YES;

// Only invalidate the control that changed. Tracking never becomes first responder
// or intercepts clicks intended for Chromium or the pane drag handler.
@interface RoamHover : NSObject
@property(weak) NSView *view;
@property NSTrackingArea *area;
@property BOOL inside;
@end
@implementation RoamHover
- (instancetype)initWithView:(NSView *)view rect:(NSRect)rect {
    if (!(self = [super init]))
        return nil;
    _view = view;
    _area = [[NSTrackingArea alloc] initWithRect:rect
        options:NSTrackingMouseEnteredAndExited | NSTrackingActiveInKeyWindow
        owner:self userInfo:nil];
    [view addTrackingArea:_area];
    return self;
}
- (void)mouseEntered:(NSEvent *)event {
    _inside = YES;
    [_view setNeedsDisplayInRect:_area.rect];
}
- (void)mouseExited:(NSEvent *)event {
    _inside = NO;
    [_view setNeedsDisplayInRect:_area.rect];
}
@end

static void drawHover(NSPoint center, CGFloat diameter, BOOL pressed) {
    CGFloat opacity = darkUI ? 0.11 : 0.055;
    [[NSColor.labelColor colorWithAlphaComponent:pressed ? opacity * 2 : opacity] setFill];
    CGFloat r = diameter / 2;
    [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(center.x - r, center.y - r,
                                                       diameter, diameter)] fill];
}

static CFTimeInterval duration;
#include "pane_wheel.m"

// The wrapper can change windows without removing CEF's own view from its parent.
// Removing the CEF view itself would initiate browser shutdown.
@interface RoamTile : NSView <NSWindowDelegate>
@property NSUInteger hideEpoch;
@property NSString *domain;
@property NSImage *icon;
@property NSArray<RoamPaneButton *> *blankActions;
@property BOOL selected, blank, grid, header;
@property BOOL dragging, leaving, placed, concealed;
@property NSWindow *floating;
@property NSWindow *dockedWindow;
@property BOOL webWindow;
@property int pane;
@property int hint;
@property CALayer *target;
@property NSArray<RoamHover *> *controls;
@end
static void syncDock(RoamTile *tile);
static NSColor *accent;
static NSString *addressHint;
static CGFloat textSize = 13;
static NSColor *tileColor(void) { return [NSColor colorWithWhite:darkUI ? 0.145 : 0.95 alpha:1]; }
static NSColor *tileBorder(RoamTile *tile) {
    if (tile.hint) return NSColor.systemOrangeColor;
    if (tile.selected) return accent ?: NSColor.controlAccentColor;
    return [NSColor colorWithWhite:darkUI ? 1 : 0 alpha:darkUI ? 0.17 : 0.14];
}
static NSImage *symbol(NSString *name) {
    NSImage *image = [NSImage imageWithSystemSymbolName:name accessibilityDescription:nil];
    NSImageSymbolConfiguration *config = [NSImageSymbolConfiguration
        configurationWithPaletteColors:@[ [NSColor colorWithWhite:darkUI ? 0.87 : 0.22 alpha:1] ]];
    return [image imageWithSymbolConfiguration:config];
}
@implementation RoamTile
- (void)updateTrackingAreas {
    [super updateTrackingAreas];
    BOOL show = self.header && !self.grid && !self.floating;
    if (show && self.controls.count && NSMaxX(self.controls.firstObject.area.rect) == self.bounds.size.width)
        return;
    for (RoamHover *hover in self.controls)
        [self removeTrackingArea:hover.area];
    self.controls = nil;
    if (!show)
        return;
    NSMutableArray *areas = [NSMutableArray arrayWithCapacity:3];
    for (int i = 0; i < 3; i++) {
        // Match the right-edge distances in Workspace's header hit test.
        NSRect rect = NSMakeRect(self.bounds.size.width - 30 - 28 * i, 0, i ? 28 : 30, 31);
        [areas addObject:[[RoamHover alloc] initWithView:self rect:rect]];
    }
    self.controls = areas;
    [self setNeedsDisplayInRect:NSMakeRect(self.bounds.size.width - 86, 0, 86, 31)];
}
- (BOOL)mouseDownCanMoveWindow {
    return NO;
}
- (void)resetCursorRects {
    if (self.grid)
        [self addCursorRect:self.bounds cursor:NSCursor.pointingHandCursor];
    else if (self.header) {
        CGFloat split = MAX(0, self.bounds.size.width - 86);
        [self addCursorRect:NSMakeRect(0, 0, split, 31) cursor:NSCursor.openHandCursor];
        [self addCursorRect:NSMakeRect(split, 0, 86, 31) cursor:NSCursor.pointingHandCursor];
    }
}
- (BOOL)acceptsFirstResponder {
    return self.floating != nil;
}
- (BOOL)isFlipped {
    return YES;
}
- (NSView *)hitTest:(NSPoint)p {
    if (self.leaving || self.concealed)
        return nil;
    NSView *hit = [super hitTest:p];
    return hit && self.grid ? self : hit;
}
- (BOOL)windowShouldClose:(NSWindow *)sender {
    emit(90, self.pane, 0);
    return NO;
}
- (void)windowDidResize:(NSNotification *)note {
    if (note.object == self.floating)
        syncDock(self);
}
- (void)drawRect:(NSRect)dirty {
    CGFloat w = self.bounds.size.width, h = self.bounds.size.height;
    NSColor *primary = [NSColor colorWithWhite:darkUI ? 0.94 : 0.1 alpha:1];
    if (self.header && h > 28) {
        BOOL agent=[self.subviews.firstObject isKindOfClass:NSClassFromString(@"RoamAgent")];
        NSImage *icon = self.icon ?: symbol(agent ? @"sparkles" : @"globe");
        [icon drawInRect:NSMakeRect(11, 8, 15, 15)
                  fromRect:NSZeroRect
                 operation:NSCompositingOperationSourceOver
                  fraction:1
            respectFlipped:YES
                     hints:nil];
        NSMutableParagraphStyle *style = [NSMutableParagraphStyle new];
        style.lineBreakMode = NSLineBreakByTruncatingTail;
        [self.domain drawInRect:NSMakeRect(34, 8, MAX(1, w - (agent ? 155 : 133)), 17)
                 withAttributes:@{
                     NSFontAttributeName : roamFont(textSize - 1, NSFontWeightMedium),
                     NSForegroundColorAttributeName : primary,
                     NSParagraphStyleAttributeName : style
                 }];
        NSArray *icons = @[ @"xmark", @"arrow.up.left.and.arrow.down.right", @"plus" ];
        for (int i = 0; i < 3; i++) {
            BOOL hover = self.controls[i].inside && !self.dragging && !self.concealed;
            if (hover)
                drawHover(NSMakePoint(w - 16.5 - i * 28, 15.5), 23, NO);
            NSImage *img = symbol(icons[i]);
            [img drawInRect:NSMakeRect(w - 23 - i * 28, 9, 13, 13)
                      fromRect:NSZeroRect
                     operation:NSCompositingOperationSourceOver
                      fraction:hover ? 1 : 0.85
                respectFlipped:YES
                         hints:nil];
        }
    }
}


- (void)openBlankPane:(NSButton *)sender {
    emit(132, self.pane, self.floating ? 90 : sender.tag);
}
- (void)layout {
    [super layout];
    CGFloat width = NSWidth(self.bounds), top = self.header ? 31 : 0;
    CGFloat height = NSHeight(self.bounds) - top;
    if (!self.blank || self.grid || height < 38 || width < 50) {
        for (NSButton *button in self.blankActions) button.hidden = YES;
        return;
    }
    if (!self.blankActions) {
        NSMutableArray *buttons = [NSMutableArray array];
        const char *test = getenv("ROAM_TEST_PANES");
        for (NSNumber *tag in @[@1, @138, @72, @71]) {
            if (tag.intValue == 71 && (!test || strcmp(test, "1"))) continue;
            RoamPaneButton *button = [RoamPaneButton buttonWithTitle:@"" target:self action:@selector(openBlankPane:)];
            button.tag = tag.intValue;
            button.bezelStyle = NSBezelStyleRounded;
            [self addSubview:button];
            [buttons addObject:button];
        }
        self.blankActions = buttons;
    }
    NSArray *titles = @[@"Browser", @"Agent", @"Terminal", @"Metal Test"];
    NSArray *icons = @[@"globe", @"sparkles", @"terminal", @"cube"];
    NSInteger count = self.floating ? 1 : self.blankActions.count;
    CGFloat available = height - (count == 4 ? 38 : 0);
    CGFloat radius = MIN(125, floor(MIN(width, available) / 2) - 7);
    BOOL wheel = !self.floating && radius >= 44;
    for (NSUInteger i = count; i < self.blankActions.count; i++) self.blankActions[i].hidden = YES;
    BOOL vertical = wheel || height >= count * 38;
    CGFloat slot = vertical ? width : width / count;
    for (NSInteger i = 0; i < count; i++) {
        RoamPaneButton *button = self.blankActions[i];
        button.hidden = NO;
        button.title = button.accessibilityLabel = self.floating ? @"Return to Workspace" : titles[i];
        button.toolTip = !i && !self.floating ? (addressHint ?: button.title) : button.title;
        button.image = [NSImage imageWithSystemSymbolName:self.floating ? @"rectangle.inset.filled" : icons[i]
                                    accessibilityDescription:nil];
        if (wheel && i < 3) {
            [button placeAt:NSMakePoint(width/2, top+available/2) radius:radius];
            continue;
        }
        button.sector = nil;
        button.imagePosition = NSImageLeft;
        [button sizeToFit];
        if (NSWidth(button.frame) > slot - 10) {
            button.imagePosition = NSImageOnly;
            [button sizeToFit];
        }
        CGFloat x = vertical ? width / 2 : slot * (i + 0.5);
        CGFloat y = top + height / 2 + (vertical ? (i - (count - 1) / 2.) * 38 : 0);
        if (wheel) y = top + available/2 + radius + 24;
        CGFloat w = MIN(slot, NSWidth(button.frame));
        button.frame = NSMakeRect(round(x - w/2), round(y - NSHeight(button.frame)/2), w, NSHeight(button.frame));
    }
}
@end

@interface RoamCanvas : NSView
@end
@implementation RoamCanvas
- (NSView *)hitTest:(NSPoint)point {
    // Let Rust own start-page controls in the space without a native child.
    NSView *hit = [super hitTest:point];
    return hit == self ? nil : hit;
}
- (BOOL)mouseDownCanMoveWindow {
    return NO;
}
@end
static NSView *canvas;
static CGFloat canvasShift;

bool roam_reduce_motion(void) {
    return NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion;
}

// Animate only the presentation. AppKit and Chromium receive the final bounds once.
// An interrupted move starts at the currently displayed rectangle.
static void animate(CALayer *layer, NSString *key, id from, id to, double seconds) {
    NSString *name = [@"roam." stringByAppendingString:key];
    if (!from || !seconds || [from isEqual:to]) {
        [layer removeAnimationForKey:name];
        return;
    }
    CABasicAnimation *a = [CABasicAnimation animationWithKeyPath:key];
    a.duration = seconds;
    a.fromValue = from;
    a.toValue = to;
    a.timingFunction = [CAMediaTimingFunction functionWithControlPoints:0.19:0.84:0.26:1.0];
    [layer addAnimation:a forKey:name];
}

static void moveFrom(CALayer *layer, CGRect old, double seconds) {
    CGRect end = layer.frame;
    if (CGRectIsEmpty(old) || CGRectIsEmpty(end) || !seconds) {
        [layer removeAnimationForKey:@"roam.transform"];
        return;
    }
    CGPoint anchor = layer.anchorPoint;
    CGFloat dx = old.origin.x - end.origin.x + anchor.x * (old.size.width - end.size.width);
    CGFloat dy = old.origin.y - end.origin.y + anchor.y * (old.size.height - end.size.height);
    CATransform3D transform = CATransform3DMakeScale(old.size.width / end.size.width,
                                                     old.size.height / end.size.height, 1);
    transform.m41 = dx;
    transform.m42 = dy;
    animate(layer, @"transform", [NSValue valueWithCATransform3D:transform],
            [NSValue valueWithCATransform3D:CATransform3DIdentity], seconds);
}

// A live drag stays attached to the grab point even while the preview contracts.
static void lift(CALayer *layer, CGFloat x, CGFloat y) {
    CGFloat scale = MAX(0.42, MIN(0.88, 440 / MAX(1, layer.bounds.size.width)));
    CATransform3D t = CATransform3DMakeScale(scale, scale, 1);
    t.m41 = (x - layer.anchorPoint.x * layer.bounds.size.width) * (1 - scale);
    t.m42 = (y - layer.anchorPoint.y * layer.bounds.size.height) * (1 - scale);
    CABasicAnimation *a = [CABasicAnimation animationWithKeyPath:@"transform"];
    a.fromValue = [NSValue valueWithCATransform3D:CATransform3DIdentity];
    a.toValue = [NSValue valueWithCATransform3D:t];
    a.duration = duration * 0.68;
    a.timingFunction = [CAMediaTimingFunction functionWithName:kCAMediaTimingFunctionEaseOut];
    a.fillMode = kCAFillModeForwards;
    a.removedOnCompletion = NO;
    [layer addAnimation:a forKey:@"roam.lift"];
}

float roam_presentation_width(void *handle) {
    CALayer *layer = ((__bridge NSView *)handle).superview.layer;
    return (layer.presentationLayer ?: layer).frame.size.width;
}

static void fade(RoamTile *tile, CGFloat alpha, double seconds) {
    CGFloat old =
        tile.layer.presentationLayer ? tile.layer.presentationLayer.opacity : tile.alphaValue;
    tile.alphaValue = alpha;
    animate(tile.layer, @"opacity", @(old), @(alpha), seconds);
}

void roam_depart(void *handle) {
    RoamTile *tile = (RoamTile *)((__bridge NSView *)handle).superview;
    tile.leaving = YES;
    tile.layer.zPosition = 30;
    fade(tile, 0, duration * 0.56);
    animate(tile.layer, @"transform.scale", @1, @0.93, duration * 0.56);
}

@interface RoamRailGrip : NSView
@end
@implementation RoamRailGrip
- (void)resetCursorRects {
    [self addCursorRect:self.bounds cursor:NSCursor.resizeLeftRightCursor];
}
- (BOOL)mouseDownCanMoveWindow { return NO; }
@end

static CGFloat railWidth, chromeHeight = 52;
static BOOL railRight, railHover, nearEdge;
void roam_canvas(float width, float top, bool right, bool hover, float seconds) {
    railWidth = width;
    chromeHeight = top;
    railRight = right;
    railHover = hover;
    CGFloat left = right ? 0 : width;
    duration = seconds;
    canvasShift = canvas.frame.origin.x - left;
    NSView *parent = root();
    NSRect frame = NSMakeRect(left, 0, parent.bounds.size.width - width, parent.bounds.size.height);
    frame.size.height -= top;
    if (parent.isFlipped)
        frame.origin.y = top;
    static RoamRailGrip *grip;
    if (!grip && width > 0) {
        grip = [RoamRailGrip new];
        grip.toolTip = @"Drag to resize sidebar. Double-click to reset.";
        [parent addSubview:grip];
    }
    grip.hidden = width == 0;
    grip.frame = NSMakeRect(right ? NSMaxX(frame) : left - 8, NSMinY(frame), 8, NSHeight(frame));
    if (!NSEqualRects(frame, canvas.frame))
        canvas.frame = frame;
}
// Layout and hit testing use the final coordinates immediately. Only translate
// the presentation so the text and symbols stay at their native resolution.
static void shiftChrome(NSView *view, CGFloat delta, double seconds) {
    CALayer *layer = view.layer;
    NSString *key = @"transform.translation.x";
    if (!seconds) {
        [layer removeAnimationForKey:@"roam.transform.translation.x"];
        return;
    }
    if (!delta) return;
    CGFloat offset = layer.presentationLayer.transform.m41;
    animate(layer, key, @(offset + delta), @0, seconds);
}

// Recreated labels, icons and plates inherit a shared animation clock. Keep
// hit targets at their final positions, including during rapid title updates.
void roam_present_row(NSView *rail, NSUInteger first, double delta, double age, bool inserting) {
    if (!duration || age >= duration) return;
    NSArray<NSView *> *children = rail.subviews;
    CFTimeInterval start = CACurrentMediaTime() - age;
    for (NSUInteger i = first; i < children.count; ++i) {
        CALayer *layer = children[i].layer;
        CABasicAnimation *move = [CABasicAnimation animationWithKeyPath:@"transform.translation.y"];
        move.fromValue = @(delta);
        move.toValue = @0;
        move.beginTime = start;
        move.duration = duration;
        move.timingFunction = [CAMediaTimingFunction functionWithControlPoints:0.19:0.84:0.26:1];
        [layer addAnimation:move forKey:@"roam.row"];
        if (inserting && age < duration * .65) {
            CABasicAnimation *fade = [CABasicAnimation animationWithKeyPath:@"opacity"];
            fade.fromValue = @0;
            fade.toValue = @1;
            fade.beginTime = start;
            fade.duration = duration * .65;
            [layer addAnimation:fade forKey:@"roam.rowFade"];
        }
    }
}

static __weak NSView *sidebarRail;
void roam_chrome_layers(NSView *rail, NSView *home) {
    sidebarRail = rail;
    static CGFloat previousWidth, previousCenter;
    static BOOL previousRight;
    CGFloat width = NSWidth(rail.bounds);
    CGFloat center = (width + (railRight ? -railWidth : railWidth)) / 2;
    BOOL visible = railWidth > 0;
    BOOL toggled = visible != (previousWidth > 0);
    double seconds = previousCenter && !rail.inLiveResize ? duration : 0;
    if (toggled || !seconds) {
        CGFloat outside = visible ? (railRight ? railWidth : -railWidth)
                                  : (previousRight ? previousWidth : -previousWidth);
        CALayer *layer = rail.layer;
        BOOL reversing = [layer animationForKey:@"roam.transform.translation.x"] != nil;
        CGFloat x = reversing ? layer.presentationLayer.transform.m41 : visible ? outside : 0;
        CGFloat alpha = reversing ? layer.presentationLayer.opacity : visible ? 0 : 1;
        rail.alphaValue = visible ? 1 : 0;
        rail.accessibilityHidden = !visible;
        [CATransaction begin];
        if (!visible && rail.subviews.count) {
            // A reversal can replace these rows before the animation completes.
            NSArray *outgoing = rail.subviews;
            [CATransaction setCompletionBlock:^{
                for (NSView *child in outgoing) [child removeFromSuperview];
            }];
        }
        animate(layer, @"transform.translation.x", @(x), @(visible ? 0 : outside), seconds);
        animate(layer, @"opacity", @(alpha), @(rail.alphaValue), seconds * (visible ? .65 : 1));
        [CATransaction commit];
    }
    shiftChrome(home, toggled ? previousCenter - center : 0, seconds);
    previousCenter = center;
    previousWidth = railWidth;
    previousRight = railRight;
}

void *roam_tile(int pane) {
    if (!canvas) {
        canvas = [[RoamCanvas alloc] initWithFrame:root().bounds];
        canvas.wantsLayer = YES;
        canvas.layer.masksToBounds = YES;
        canvas.layer.zPosition = 10;
        [root() addSubview:canvas];
        roam_canvas(railWidth, chromeHeight, railRight, railHover, duration);
    }
    RoamTile *tile = [[RoamTile alloc] initWithFrame:NSMakeRect(0, 0, 1, 1)];
    tile.pane = pane;
    // The docked layout sets the child frame with its final header insets.
    // AppKit autoresizing here would send Chromium a second, transient viewport.
    tile.autoresizesSubviews = NO;
    tile.wantsLayer = YES;
    tile.layer.masksToBounds = YES;
    tile.layer.zPosition = 10;
    tile.target = [CALayer layer];
    tile.target.zPosition = 100;
    tile.target.opacity = 0;
    tile.target.cornerRadius = 9;
    tile.target.backgroundColor =
        [(accent ?: NSColor.controlAccentColor) colorWithAlphaComponent:0.32].CGColor;
    [tile.layer addSublayer:tile.target];
    tile.appearance =
        [NSAppearance appearanceNamed:darkUI ? NSAppearanceNameDarkAqua : NSAppearanceNameAqua];
    tile.layer.backgroundColor = tileColor().CGColor;
    [canvas addSubview:tile];
    return (__bridge void *)tile;
}
void roam_label(void *handle, const unsigned char *bytes, size_t n, const unsigned char *png,
               size_t len) {
    RoamTile *tile = (RoamTile *)((__bridge NSView *)handle).superview;
    tile.domain = [[NSString alloc] initWithBytes:bytes length:n encoding:NSUTF8StringEncoding];
    // A site may replace its favicon without changing the title or pane ID.
    if (len || tile.icon) lastToolbar = nil;
    tile.icon = len ? [[NSImage alloc] initWithData:[NSData dataWithBytes:png length:len]] : nil;
    if (tile.icon) tile.icon.size = NSMakeSize(16, 16);
    tile.needsDisplay = YES;
}
void roam_float(void *handle, bool floating) {
    RoamTile *tile = (RoamTile *)((__bridge NSView *)handle).superview;
    if (floating && !tile.floating) {
        NSWindow *win = [[NSWindow alloc]
            initWithContentRect:NSMakeRect(0, 0, 820, 620)
                      styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
                                NSWindowStyleMaskResizable | NSWindowStyleMaskMiniaturizable
                        backing:NSBackingStoreBuffered
                          defer:NO];
        win.releasedWhenClosed = NO;
        win.title = tile.domain ?: @"Roam pane";
        win.delegate = tile;
        win.initialFirstResponder = tile;
        tile.floating = win;
        [tile.layer removeAllAnimations];
        tile.dragging = NO;
        tile.placed = NO;
        tile.layer.zPosition = 10;
        // Commit any edits held by the original window's shared field editor.
        if ([tile.window.firstResponder isKindOfClass:NSTextView.class] &&
            [(NSTextView *)tile.window.firstResponder isFieldEditor] &&
            [(NSView *)tile.window.firstResponder isDescendantOf:tile])
            [tile.window makeFirstResponder:nil];
        [win.contentView addSubview:tile];
        tile.frame = win.contentView.bounds;
        tile.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        tile.hidden = NO;
        tile.alphaValue = 1;
        tile.target.hidden = YES;
        tile.header = NO;
        tile.needsLayout = YES;
        [tile updateTrackingAreas];
        tile.grid = NO;
        tile.layer.borderWidth = 0;
        tile.layer.cornerRadius = 0;
        tile.subviews.firstObject.frame = tile.bounds;
        tile.subviews.firstObject.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        tile.autoresizesSubviews = YES;
        [win makeFirstResponder:tile];
        [win center];
        [win makeKeyAndOrderFront:nil];
        syncDock(tile);
        animate(tile.layer, @"opacity", @0, @1, duration * 0.65);
        moveFrom(tile.layer, CGRectInset(tile.layer.frame, 12, 10), duration);
    } else if (!floating && tile.floating) {
        if (tile.dockedWindow)
            [tile.floating removeChildWindow:tile.dockedWindow];
        tile.autoresizesSubviews = NO;
        tile.autoresizingMask = NSViewNotSizable;
        tile.subviews.firstObject.autoresizingMask = NSViewNotSizable;
        tile.target.hidden = NO;
        [canvas addSubview:tile];
        tile.floating.delegate = nil;
        [tile.floating close];
        tile.floating = nil;
        tile.needsLayout = YES;
    }
}
#include "terminal.m"
static NSMenu *headerMenu(int, BOOL, BOOL, BOOL);
static BOOL roamCheckButtonClick(NSButton *button, CGFloat y);
#include "agent.m"
void roam_remove(void *handle) {
    roam_terminal_dispose(handle);
    @autoreleasepool {
        roam_float(handle, false);
        NSView *child = (__bridge NSView *)handle;
        NSView *tile = child.superview;
        [child removeFromSuperview];
        [tile removeFromSuperview];
    }
}
#include "surfaces.m"
// Chrome owns its BridgedContentView. Removing it destroys the browser.
// Use an attached borderless window clipped to the tile's content rectangle.
static BOOL editingAddress;
static BOOL addressCoversPage;
static int findPane = -1;
static void syncDock(RoamTile *tile) {
    NSWindow *tools = tile.dockedWindow;
    if (!tools)
        return;
    if (tile.concealed || tile.grid || tile.dragging ||
        (editingAddress && !tile.floating && (!tile.webWindow || addressCoversPage))) {
        [tools orderOut:nil];
        return;
    }
    NSView *body = tile.subviews.firstObject;
    NSRect frame = [tile.window convertRectToScreen:[body convertRect:body.bounds toView:nil]];
    // A child window sits above the shell's find bar. Leave room for it.
    if (tile.webWindow && tile.pane == findPane && !tile.floating)
        frame.size.height = MAX(1, frame.size.height - 60);
    if (!NSEqualRects(frame, tools.frame))
        [tools setFrame:frame display:YES];
    if (tile.webWindow && tile.blank) {
        [tools orderOut:nil];
        return;
    }
    if (tools.parentWindow != tile.window) {
        [tools.parentWindow removeChildWindow:tools];
        [tile.window addChildWindow:tools ordered:NSWindowAbove];
    }
    if (!tools.visible)
        [tools orderFront:nil];
}
void *roam_dock(void *handle, int pane, bool web) {
    NSView *child = (__bridge NSView *)handle;
    NSWindow *window = child.window;
    [window orderOut:nil];
    window.styleMask = NSWindowStyleMaskBorderless;
    window.hasShadow = NO;
    window.movable = NO;
    window.minSize = NSMakeSize(1, 1);
    RoamTile *tile = (__bridge RoamTile *)roam_tile(pane);
    tile.dockedWindow = window;
    tile.webWindow = web;
    NSView *body = [NSView new];
    [tile addSubview:body];
    return (__bridge void *)body;
}
bool roam_dock_visible(void *handle) {
    NSView *body = (__bridge NSView *)handle;
    RoamTile *tile = (RoamTile *)body.superview;
    return tile.dockedWindow.visible;
}
void roam_undock(void *handle) {
    NSView *body = (__bridge NSView *)handle;
    RoamTile *tile = (RoamTile *)body.superview;
    [tile.dockedWindow.parentWindow removeChildWindow:tile.dockedWindow];
    [tile.dockedWindow orderOut:nil];
    tile.dockedWindow = nil;
    roam_remove(handle);
}
void roam_layout(void *handle, const float *r, int flags, int radius, int hint) {
    NSView *child = (__bridge NSView *)handle;
    RoamTile *tile = (RoamTile *)child.superview;
    if (tile.floating) {
        syncDock(tile);
        return;
    }
    if (flags & 1) {
        // The start page is drawn by AppKit. Keep its concealed Chromium view
        // sized for navigation without resizing inactive tabs to zero.
        if ((flags & 4) && r[2] > 0 && r[3] > 0) {
            NSSize size = NSMakeSize(round(r[2]), round(r[3]));
            if (!NSEqualSizes(tile.frame.size, size)) [tile setFrameSize:size];
            if (!NSEqualRects(child.frame, tile.bounds)) child.frame = tile.bounds;
            // The docked Chromium window owns the viewport, even while the
            // start page hides it. Size it before the first navigation.
            if (tile.webWindow && !NSEqualSizes(tile.dockedWindow.frame.size, size)) {
                NSRect frame = tile.dockedWindow.frame;
                frame.size = size;
                [tile.dockedWindow setFrame:frame display:NO];
            }
        }
        if (!tile.concealed) {
            if ([child isKindOfClass:RoamTerminal.class]) ghostty_surface_set_occlusion(((RoamTerminal *)child).surface,false);
            tile.concealed = YES;
            syncDock(tile);
            tile.dragging = NO;
            [tile.layer removeAnimationForKey:@"roam.lift"];
            tile.layer.zPosition = 1;
            fade(tile, 0, duration * 0.52);
            // Ignore stale completions if the user switches away, back and away again.
            NSUInteger epoch = ++tile.hideEpoch;
            __weak RoamTile *weakTile = tile;
            if (duration && tile.placed) {
                dispatch_after(
                    dispatch_time(DISPATCH_TIME_NOW, (int64_t)(duration * 0.55 * NSEC_PER_SEC)),
                    dispatch_get_main_queue(), ^{
                      RoamTile *view = weakTile;
                      if (view.concealed && view.hideEpoch == epoch)
                          view.hidden = YES;
                    });
            } else
                tile.hidden = YES;
        }
        return;
    }
    BOOL arriving = tile.concealed || !tile.placed;
    if (arriving && [child isKindOfClass:RoamTerminal.class]) ghostty_surface_set_occlusion(((RoamTerminal *)child).surface,true);
    tile.placed = YES;
    tile.concealed = NO;
    BOOL wasHidden = tile.hidden;
    tile.hidden = NO;
    BOOL selected = flags & 2, blank = flags & 4, grid = flags & 8, header = flags & 16;
    CGFloat w = round(r[0] + r[2]) - round(r[0]), h = round(r[1] + r[3]) - round(r[1]);
    CGFloat y =
        tile.superview.isFlipped ? round(r[1]) - chromeHeight : root().bounds.size.height - round(r[1]) - h;
    NSRect frame = NSMakeRect(round(r[0]) - canvas.frame.origin.x, y, w, h);
    BOOL resized = !NSEqualSizes(frame.size, tile.frame.size);
    BOOL changed = !NSEqualRects(frame, tile.frame);
    BOOL dragging = flags & 32, direct = dragging || (flags & 64) || tile.inLiveResize;
    BOOL released = tile.dragging && !dragging;
    CALayer *layer = tile.layer;
    CGRect old = CGRectZero;
    if (!direct && !arriving && (changed || canvasShift || released))
        old = (layer.presentationLayer ?: layer).frame;
    old.origin.x += canvasShift;
    if (!duration && (layer.animationKeys.count || tile.target.animationKeys.count)) {
        [layer removeAllAnimations];
        [tile.target removeAllAnimations];
    }
    if (changed)
        tile.frame = frame;
    if (released)
        [layer removeAnimationForKey:@"roam.lift"];
    if (dragging && !tile.dragging && duration) {
        CGFloat gripY = layer.superlayer.geometryFlipped ? r[5] : h - r[5];
        lift(layer, r[4], gripY);
    }
    if (direct) {
        if (changed || !tile.dragging)
            [layer removeAnimationForKey:@"roam.transform"];
    } else if (arriving) {
        // Tab switches keep text at native scale. Reserve zoom for split layout changes.
        if (header) {
            CGRect dest = layer.frame;
            moveFrom(layer, CGRectInset(dest, dest.size.width * 0.035, dest.size.height * 0.035),
                     duration);
        } else {
            [layer removeAnimationForKey:@"roam.transform"];
        }
    } else if (changed || canvasShift || released) {
        moveFrom(layer, old, duration);
    }
    if (arriving || dragging != tile.dragging || selected != tile.selected) {
        CGFloat alpha = dragging ? 0.63 : selected ? 1 : 0.90;
        if (arriving) {
            CGFloat from = wasHidden ? 0 : layer.presentationLayer.opacity;
            tile.alphaValue = alpha;
            animate(layer, @"opacity", @(from), @(alpha), duration * (header ? 0.7 : 0.38));
        } else
            fade(tile, alpha, duration * 0.62);
        layer.zPosition = dragging ? 25 : selected ? 12 : 10;
    }
    tile.dragging = dragging;
    if (arriving || resized || tile.selected != selected || tile.header != header ||
        tile.blank != blank || tile.hint != hint || tile.grid != grid) {
        if (tile.header != header || tile.grid != grid || resized)
            [tile.window invalidateCursorRectsForView:tile];
        if (tile.hint != hint || (hint && changed)) {
            NSRect target = tile.bounds;
            if (hint == 1 || hint == 2)
                target.size.width = w / 2;
            if (hint == 2)
                target.origin.x = w / 2;
            if (hint == 3 || hint == 4)
                target.size.height = h / 2;
            if (hint == 4)
                target.origin.y = h / 2;
            if (hint == 5)
                target = NSInsetRect(target, w * 0.22, h * 0.22);
            [CATransaction begin];
            [CATransaction setDisableActions:YES];
            CALayer *preview = tile.target;
            CALayer *shown = preview.presentationLayer ?: preview;
            CGRect before = shown.frame;
            float opacity = shown.opacity;
            if (hint) {
                preview.frame = target;
                if (!tile.hint)
                    before =
                        CGRectInset(target, target.size.width * 0.04, target.size.height * 0.04);
                moveFrom(preview, before, duration * 0.64);
            }
            preview.opacity = hint ? 1 : 0;
            animate(preview, @"opacity", @(opacity), @(preview.opacity), duration * 0.45);
            [CATransaction commit];
        }
        BOOL focusChanged = tile.selected != selected || tile.hint != hint;
        id previousColor = (__bridge id)(layer.presentationLayer ?: layer).borderColor;
        tile.selected = selected;
        if (tile.blank != blank || (blank && (resized || tile.grid != grid || tile.header != header)))
            tile.needsLayout = YES;
        tile.blank = blank;
        tile.grid = grid;
        BOOL trackingChanged = tile.header != header || resized || arriving;
        tile.header = header;
        if (trackingChanged)
            [tile updateTrackingAreas];
        tile.hint = hint;

        tile.layer.cornerRadius = header ? radius : 0;
        tile.layer.borderWidth = hint ? 4 : (header ? (selected ? 1.5 : 1) : 0);
        tile.layer.borderColor = tileBorder(tile).CGColor;
        tile.needsDisplay = YES;
        if (focusChanged)
            animate(layer, @"borderColor", previousColor, (__bridge id)layer.borderColor,
                    duration * 0.6);
        if (child.hidden && !blank && !arriving)
            animate(child.layer, @"opacity", @0, @1, duration * 0.75);
        child.hidden = blank;
        if (selected && arriving && ([child isKindOfClass:RoamAgent.class] || [child isKindOfClass:RoamMetalTest.class] || [child isKindOfClass:RoamTerminal.class]))
            roam_surface_focus(handle);
        CGFloat inset = header ? 2 : 0;
        NSRect body = NSMakeRect(inset, header ? 31 : 0, MAX(1, w - 2 * inset),
                                 MAX(1, h - (header ? 33 : 0)));
        if ([child isKindOfClass:RoamAgent.class] && trackingChanged) child.needsLayout=YES;
        if (!NSEqualRects(body, child.frame))
            child.frame = body;
    }
    syncDock(tile);
}
void roam_focus_shell(void) {
    NSView *shell = root();
    [shell.window makeFirstResponder:shell];
}
// A sibling above the native CEF tiles keeps the editor visible over live pages.
#include "find.m"
static NSButton *location;
void roam_address_hide(void);

// Hover is transient. Only the keyboard selection changes the address preview.
@interface RoamAddressRow : NSButton
@property BOOL hovered, chosen;
@end
@implementation RoamAddressRow
- (BOOL)acceptsFirstMouse:(NSEvent *)event { return YES; }
- (instancetype)initWithFrame:(NSRect)frame {
    if (!(self = [super initWithFrame:frame])) return nil;
    self.bordered = NO;
    self.alignment = NSTextAlignmentLeft;
    self.wantsLayer = YES;
    self.layer.cornerRadius = 8;
    self.lineBreakMode = NSLineBreakByTruncatingTail;
    [self addTrackingArea:[[NSTrackingArea alloc] initWithRect:NSZeroRect
        options:NSTrackingMouseEnteredAndExited | NSTrackingActiveInKeyWindow | NSTrackingInVisibleRect
        owner:self userInfo:nil]];
    return self;
}
- (void)drawRect:(NSRect)dirty {
    if (self.image) [self.cell drawWithFrame:NSInsetRect(self.bounds, 9, 0) inView:self];
    else [super drawRect:dirty];
}
- (void)updateTint {
    CGFloat opacity = self.chosen ? (darkUI ? 0.16 : 0.10) : self.hovered ? (darkUI ? 0.09 : 0.05) : 0;
    self.layer.backgroundColor = [NSColor colorWithWhite:darkUI ? 1 : 0 alpha:opacity].CGColor;
    self.accessibilitySelected = self.chosen;
}
- (void)mouseEntered:(NSEvent *)event { self.hovered = YES; [self updateTint]; }
- (void)mouseExited:(NSEvent *)event { self.hovered = NO; [self updateTint]; }
@end

@interface RoamAddress : NSView <NSTextFieldDelegate>
@property(nonatomic, strong) NSView *panel;
@property(nonatomic, strong) NSTextField *field;
@property(nonatomic, strong) NSTextField *error;
@property(nonatomic, strong) NSView *results;
@property BOOL anchored;
@property NSView *ring;
@property NSInteger chosen;
@property(copy) NSArray<NSString *> *destinations;
@property(copy) NSString *typed;
@property BOOL deleting;
- (void)submit:(NSInteger)index command:(int)code;
- (void)highlight;

@end
static __weak RoamAddress *address;
static void showDirect(NSString *value);

@implementation RoamAddress
- (BOOL)isFlipped {
    return YES;
}
- (void)layout {
    [super layout];
    CGFloat w = MIN(600, self.bounds.size.width - 48);
    CGFloat extra = self.results.subviews.count * 32;
    if (self.anchored) {
        NSRect target = location && !location.hidden
            ? [self convertRect:location.bounds fromView:location] : NSMakeRect(100, 10, self.bounds.size.width-200, 32);
        self.ring.frame = NSMakeRect(NSMinX(target)-28, 6, NSWidth(target)+56, 40);
        self.field.frame = NSMakeRect(NSMinX(target)+1, 17, NSWidth(target)-11, 19);
        w = MIN(self.bounds.size.width-20, MAX(390, NSWidth(target)+52));
        CGFloat x = MAX(10, MIN(self.bounds.size.width-w-10, round(NSMidX(target)-w/2)));
        CGFloat h = extra + (self.error.hidden ? 12 : 40);
        BOOL opening = self.panel.hidden && (extra || !self.error.hidden);
        self.panel.hidden = !extra && self.error.hidden;
        if (addressCoversPage != !self.panel.hidden) {
            addressCoversPage = !self.panel.hidden;
            for (RoamTile *tile in canvas.subviews)
                if (tile.webWindow) syncDock(tile);
        }
        self.panel.frame = NSMakeRect(x, 51, w, h);
        self.results.frame = NSMakeRect(6, h-extra-6, w-12, extra);
        NSInteger i = 0;
        for (NSView *row in self.results.subviews)
            row.frame = NSMakeRect(0, extra - 32 * (++i), w-12, 31);
        self.error.frame = NSMakeRect(14, 8, w-28, 20);
        self.panel.layer.shadowPath = [NSBezierPath bezierPathWithRoundedRect:self.panel.bounds
            xRadius:16 yRadius:16].CGPath;
        if (opening) {
            animate(self.panel.layer, @"opacity", @0, @1, duration * 0.45);
            animate(self.panel.layer, @"transform.translation.y", @(-5), @0, duration * 0.68);
        }
        return;
    }
    CGFloat h = (self.error.hidden ? 60 : 88) + extra;
    self.results.frame = NSMakeRect(10, self.error.hidden ? 6 : 34, w - 20, extra);
    NSInteger i = 0;
    for (NSView *row in self.results.subviews)
        row.frame = NSMakeRect(0, extra - 32 * (++i), w - 20, 31);
    self.panel.frame = NSMakeRect(
        round((self.bounds.size.width - w) / 2),
        round(MIN((self.bounds.size.height - 60) * 0.32, self.bounds.size.height - h - 10)), w, h);
    self.field.frame = NSMakeRect(48, h - 43, w - 96, 26);
    self.error.frame = NSMakeRect(49, 12, w - 64, 20);
    self.panel.subviews.firstObject.frame = NSMakeRect(18, h - 40, 20, 20);
    self.panel.subviews.lastObject.frame = NSMakeRect(w - 34, h - 38, 16, 16);
}
- (NSView *)hitTest:(NSPoint)point {
    NSView *hit = [super hitTest:point];
    if (self.anchored && hit == self.ring) {
        NSPoint local = [self convertPoint:point fromView:self.superview];
        return NSPointInRect(local, NSInsetRect(self.ring.frame, 28, 0)) ? self : nil;
    }
    return self.anchored && hit == self ? nil : hit;
}
- (void)controlTextDidChange:(NSNotification *)note {
    self.error.hidden = YES;
    self.destinations = nil;
    self.chosen = 0;
    self.typed = self.field.stringValue;
    NSTextView *editor = (NSTextView *)self.field.currentEditor;
    // Replace stale destinations immediately, without closing and reopening the
    // panel on every keystroke while the history worker is running.
    if (self.anchored && !editor.hasMarkedText) showDirect(self.typed);
    else self.results.subviews = @[];
    unsigned short key = NSApp.currentEvent.type == NSEventTypeKeyDown ? NSApp.currentEvent.keyCode : 0;
    self.deleting = key == 51 || key == 117;
    if (!editor.hasMarkedText) emit(92, 0, 0);
    self.needsLayout = YES;
}
- (void)fill:(NSString *)value selectedFrom:(NSUInteger)start {
    NSText *editor = self.field.currentEditor;
    self.field.stringValue = value;
    editor.selectedRange = NSMakeRange(start, value.length - start);
}
- (void)submit:(NSInteger)index command:(int)code {
    if (self.destinations && index >= 0 && (NSUInteger)index < self.destinations.count) {
        NSString *value = self.destinations[index];
        [self fill:value selectedFrom:value.length];
        index = 0;
    }
    emit(code, index, 0);
}
- (BOOL)control:(NSControl *)control
               textView:(NSTextView *)editor
    doCommandBySelector:(SEL)selector {
    if (editor.hasMarkedText) return NO;
    if (self.destinations.count > 1 && selector == @selector(insertTab:)) {
        NSString *value = self.destinations[MAX(1, self.chosen)];
        [self fill:value selectedFrom:value.length];
        self.destinations = nil;
        self.results.subviews = @[];
        self.chosen = 0;
        self.needsLayout = YES;
        return YES;
    }
    if (self.results.subviews.count &&
        (selector == @selector(moveDown:) || selector == @selector(moveUp:))) {
        NSInteger n = self.results.subviews.count;
        self.chosen = (self.chosen + n + (selector == @selector(moveDown:) ? 1 : -1)) % n;
        if (self.destinations) {
            NSString *value = self.destinations[self.chosen];
            [self fill:value selectedFrom:self.chosen == 0 ? value.length : 0];
        }
        [self highlight];
        return YES;
    }
    if (selector == @selector(insertNewline:)) {
        [self submit:self.chosen command:32];
        return YES;
    }
    if (selector == @selector(cancelOperation:)) {
        emit(6, 0, 0);
        return YES;
    }
    return NO;
}
- (void)highlight {
    for (RoamAddressRow *button in self.results.subviews) {
        button.chosen = button.tag == self.chosen;
        [button updateTint];
    }
}
- (void)choose:(NSButton *)sender {
    BOOL newTab = self.anchored && (NSApp.currentEvent.modifierFlags & NSEventModifierFlagCommand);
    [self submit:sender.tag command:newTab ? 39 : 32];
}
- (void)mouseDown:(NSEvent *)event {
    if (self.anchored) {
        [self.window makeFirstResponder:self.field];
        return;
    }
    if (!NSPointInRect([self convertPoint:event.locationInWindow fromView:nil], self.panel.frame))
        emit(6, 0, 0);
    else
        [self.window makeFirstResponder:self.field];
}
@end

static NSImageView *addressSymbol(NSString *name) {
    NSImageView *v = [NSImageView imageViewWithImage:[NSImage imageWithSystemSymbolName:name
                                                               accessibilityDescription:nil]];
    v.contentTintColor = NSColor.secondaryLabelColor;
    v.imageScaling = NSImageScaleProportionallyUpOrDown;
    return v;
}

void roam_address_show(const uint8_t *bytes, size_t n, bool anchored) {
    dismissFind();
    roam_address_hide();
    NSView *parent = root();
    RoamAddress *overlay = [[RoamAddress alloc] initWithFrame:parent.bounds];
    overlay.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    overlay.appearance =
        [NSAppearance appearanceNamed:darkUI ? NSAppearanceNameDarkAqua : NSAppearanceNameAqua];
    overlay.wantsLayer = YES;
    overlay.layer.zPosition = 1000;
    overlay.anchored = anchored;
    if (!anchored) overlay.layer.backgroundColor = [NSColor colorWithWhite:0 alpha:0.22].CGColor;
    NSView *panel = overlay.panel = [NSView new];
    panel.wantsLayer = YES;
    panel.layer.backgroundColor = (darkUI ? [NSColor colorWithSRGBRed:0.15
                                                                green:0.145
                                                                 blue:0.19
                                                                alpha:1]
                                          : NSColor.whiteColor)
                                      .CGColor;
    panel.layer.cornerRadius = 16;
    panel.layer.cornerCurve = kCACornerCurveContinuous;
    panel.layer.borderColor = [NSColor colorWithWhite:1 alpha:0.16].CGColor;
    panel.layer.borderWidth = 1;
    panel.layer.shadowOpacity = 0.35;
    panel.layer.shadowRadius = 26;
    panel.layer.shadowOffset = CGSizeMake(0, -8);
    if (anchored) {
        NSView *ring = overlay.ring = [NSView new];
        ring.wantsLayer = YES;
        ring.layer.cornerRadius = 20;
        ring.layer.borderWidth = 3;
        ring.layer.borderColor = [NSColor.keyboardFocusIndicatorColor colorWithAlphaComponent:0.72].CGColor;
        [overlay addSubview:ring];
        animate(ring.layer, @"opacity", @0, @1, duration * 0.45);
    }
    [overlay addSubview:panel];
    if (!anchored) [panel addSubview:addressSymbol(@"magnifyingglass")];
    NSTextField *field = overlay.field = [NSTextField new];
    field.bordered = NO;
    field.drawsBackground = NO;
    field.focusRingType = NSFocusRingTypeNone;
    field.usesSingleLineMode = YES;
    field.font = roamFont(anchored ? 13 : 18, NSFontWeightRegular);
    if (anchored && location.superview.appearance)
        field.appearance = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
    field.placeholderString = anchored ? @"Search or enter website name" : @"Search Google or enter an address";
    field.accessibilityLabel = @"Address or search";
    field.stringValue = [[NSString alloc] initWithBytes:bytes
                                                 length:n
                                               encoding:NSUTF8StringEncoding];
    field.delegate = overlay;
    [(anchored ? overlay : panel) addSubview:field];
    overlay.results = [NSView new];
    [panel addSubview:overlay.results];
    overlay.error = [NSTextField labelWithString:@""];
    overlay.error.hidden = YES;
    overlay.error.textColor = NSColor.systemOrangeColor;
    [panel addSubview:overlay.error];
    if (!anchored) [panel addSubview:addressSymbol(@"return")];
    else {
        panel.hidden = YES;
        panel.clipsToBounds = NO;
        panel.layer.borderColor = [NSColor colorWithWhite:darkUI ? 1 : 0 alpha:darkUI ? 0.18 : 0.12].CGColor;
        panel.layer.shadowColor = NSColor.blackColor.CGColor;
        panel.layer.shadowOpacity = darkUI ? 0.32 : 0.18;
        panel.layer.shadowRadius = 14;
        panel.layer.shadowOffset = CGSizeMake(0, -5);
        [location.layer removeAnimationForKey:@"roam.opacity"];
        location.alphaValue = 0;
        location.accessibilityHidden = YES;
    }
    address = overlay;
    addressCoversPage = !anchored;
    editingAddress = YES;
    for (RoamTile *tile in canvas.subviews)
        syncDock(tile);
    [parent addSubview:overlay];
    overlay.needsLayout = YES;
    [overlay layoutSubtreeIfNeeded];
    [field selectText:nil];
    if (anchored) {
        animate(field.layer, @"opacity", @0, @1, duration * 0.35);
        return;
    }
    animate(panel.layer, @"transform.scale", @0.97, @1, duration * 0.68);
    animate(overlay.layer, @"opacity", @0, @1, duration * 0.55);
}
static void showRows(NSArray<NSString *> *labels) {
    RoamAddress *a = address;
    if (!a)
        return;
    a.destinations = nil;
    a.results.subviews = @[];
    a.chosen = 0;
    NSInteger count = 0;
    for (NSString *title in labels) {
        if (32 * (count + 1) > a.bounds.size.height - 104)
            break;
        RoamAddressRow *btn = [[RoamAddressRow alloc] initWithFrame:NSZeroRect];
        btn.title = [@"   " stringByAppendingString:title];
        btn.target = a;
        btn.action = @selector(choose:);
        btn.tag = count++;
        [a.results addSubview:btn];
    }
    [a highlight];
    a.needsLayout = YES;
}
static void styleSuggestion(NSButton *button) {
    NSString *symbol = button.tag == 0 ? @"return" : @"clock";
    NSString *label = button.tag == 0 ? @"Open or search" : @"Browsing history";
    button.image = [NSImage imageWithSystemSymbolName:symbol accessibilityDescription:label];
    button.accessibilityLabel = label;
    button.imagePosition = NSImageLeft;
    button.imageScaling = NSImageScaleProportionallyDown;
    button.symbolConfiguration = [NSImageSymbolConfiguration configurationWithPointSize:13 weight:NSFontWeightMedium];
    button.contentTintColor = button.tag == 0 ? NSColor.labelColor : NSColor.secondaryLabelColor;
}
static void showDirect(NSString *value) {
    NSString *query = [value stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
    showRows(query.length ? @[[query stringByReplacingOccurrencesOfString:@"\n" withString:@" "]] : @[]);
    styleSuggestion(address.results.subviews.firstObject);
}
void roam_results(const uint8_t *bytes, size_t n) {
    NSString *list = [[NSString alloc] initWithBytes:bytes length:n encoding:NSUTF8StringEncoding];
    NSText *editor = address.field.currentEditor;
    if (n && editor.selectedRange.length == 1 && address.field.stringValue.length == 1)
        editor.selectedRange = NSMakeRange(1, 0);
    showRows(n ? [list componentsSeparatedByString:@"\n"] : @[]);
}
void roam_suggestions(const uint8_t *bytes, size_t n) {
    RoamAddress *a = address;
    if (!a || a.destinations || !a.error.hidden) return;
    NSDictionary *model = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:bytes length:n]
                                                          options:0 error:nil];
    NSString *query = model[@"query"];
    NSArray *rows = model[@"rows"];
    NSTextView *editor = (NSTextView *)a.field.currentEditor;
    if (!rows.count || !editor || editor.hasMarkedText || ![query isEqual:a.typed] ||
        ![query isEqual:a.field.stringValue]) return;
    NSMutableArray *values = [NSMutableArray arrayWithObject:query];
    NSMutableArray *labels = [NSMutableArray arrayWithObject:
        [query stringByReplacingOccurrencesOfString:@"\n" withString:@" "]];
    for (NSArray *row in rows) {
        [values addObject:row[1]];
        [labels addObject:[NSString stringWithFormat:@"%@   ·   %@", row[1], row[0]]];
    }
    showRows(labels);
    a.destinations = values;
    for (NSButton *button in a.results.subviews) {
        styleSuggestion(button);
        if (button.tag == 0) continue;
        NSArray *row = rows[button.tag - 1];
        NSString *title = row[0];
        if (title.length > 32)
            title = [[title substringToIndex:NSMaxRange([title rangeOfComposedCharacterSequenceAtIndex:31])]
                     stringByAppendingString:@"…"];
        NSMutableAttributedString *label = [[NSMutableAttributedString alloc]
            initWithString:[NSString stringWithFormat:@"   %@   ", title]
                attributes:@{NSFontAttributeName:roamFont(13, NSFontWeightMedium),
                             NSForegroundColorAttributeName:NSColor.labelColor}];
        [label appendAttributedString:[[NSAttributedString alloc] initWithString:row[1]
            attributes:@{NSFontAttributeName:roamFont(12, NSFontWeightRegular),
                         NSForegroundColorAttributeName:NSColor.secondaryLabelColor}]];
        button.attributedTitle = label;
        button.toolTip = row[1];
    }
    NSString *host = model[@"inline"];
    if ([host isKindOfClass:NSString.class] && !a.deleting && a.results.subviews.count > 1 &&
        NSEqualRanges(editor.selectedRange, NSMakeRange(query.length, 0))) {
        NSString *completed = [query stringByAppendingString:[host substringFromIndex:query.length]];
        [a fill:completed selectedFrom:query.length];
        a.chosen = 1;
        [a highlight];
    }
}
void roam_prompt(const uint8_t *bytes, size_t n) {
    address.field.placeholderString = [[NSString alloc] initWithBytes:bytes
                                                               length:n
                                                             encoding:NSUTF8StringEncoding];
    address.field.accessibilityLabel = address.field.placeholderString;
}
void roam_menu(const uint8_t *bytes, size_t n) {
    NSString *list = [[NSString alloc] initWithBytes:bytes length:n encoding:NSUTF8StringEncoding];
    NSMenu *menu = [NSMenu new];
    menu.autoenablesItems = NO;
    int tag = 1000;
    for (NSString *title in [list componentsSeparatedByString:@"\n"]) {
        BOOL checked = [title hasPrefix:@"✓  "];
        NSMenuItem *item = [menu addItemWithTitle:checked ? [title substringFromIndex:3] : title
                                           action:@selector(sidebarAction:)
                                    keyEquivalent:@""];
        item.target = NSApp;
        item.state = checked ? NSControlStateValueOn : NSControlStateValueOff;
        item.tag = tag++;
    }
    // Start tracking outside the shell's poll and the main dispatch queue.
    [NSApp performSelector:@selector(showSidebarMenu:) withObject:menu afterDelay:0];
}
void roam_address_hide(void) {
    if (!address)
        return;
    if (address.anchored) animate(location.layer, @"opacity", @0, @1, duration * 0.35);
    location.alphaValue = 1;
    location.accessibilityHidden = NO;
    [address removeFromSuperview];
    address = nil;
    editingAddress = NO;
    for (RoamTile *tile in canvas.subviews)
        syncDock(tile);
}
void roam_address_error(const uint8_t *bytes, size_t n) {
    address.error.stringValue = [[NSString alloc] initWithBytes:bytes
                                                         length:n
                                                       encoding:NSUTF8StringEncoding];
    address.error.hidden = NO;
    address.needsLayout = YES;
}
const char *roam_address_text(void) { return address.field.stringValue.UTF8String; }

static int linkModifier;
static double linkTime;
int roam_link_modifier(void) {
    return NSProcessInfo.processInfo.systemUptime - linkTime < 0.6 ? linkModifier : 0;
}
#include "settings.m"
#include "browser_menus.m"
#include "landscape.m"
#include "toolbar.m"

// Composer shortcuts belong to the focused editor and its containing pane.
// Leave marked text to the input method before interpreting any shortcut.
static BOOL agentEditorShortcut(NSEvent *event) {
    if (event.type != NSEventTypeKeyDown ||
        ![event.window.firstResponder isKindOfClass:RoamComposerTextView.class]) return NO;
    RoamComposerTextView *editor = (RoamComposerTextView *)event.window.firstResponder;
    if (editor.hasMarkedText) return NO;
    RoamAgent *agent = nil;
    for (NSView *view = editor.superview; view; view = view.superview)
        if ([view isKindOfClass:RoamAgent.class]) { agent = (RoamAgent *)view; break; }
    if (!agent) return NO;
    NSEventModifierFlags mods = event.modifierFlags & (NSEventModifierFlagCommand |
        NSEventModifierFlagShift | NSEventModifierFlagControl | NSEventModifierFlagOption);
    NSString *key = event.charactersIgnoringModifiers.lowercaseString;
    if (mods == NSEventModifierFlagCommand) {
        if ([key isEqual:@"a"]) [editor selectAll:nil];
        else if ([key isEqual:@"c"]) [editor copy:nil];
        else if ([key isEqual:@"x"]) [editor cut:nil];
        else if ([key isEqual:@"v"]) [editor paste:nil];
        else if ([key isEqual:@"z"]) [editor.undoManager undo];
        else key = nil;
        if (key) return YES;
    }
    if (mods == (NSEventModifierFlagCommand | NSEventModifierFlagShift) && [key isEqual:@"z"]) {
        [editor.undoManager redo];
        return YES;
    }
    if (event.window == root().window && [shortcuts[@"browser"][chord(event)] intValue] == 16) {
        emit(132, agent.pane, 16);
        return YES;
    }
    return NO;
}

// Run only in the isolated Agent integration fixture. Exercise the same routing
// used by the local event monitor without sending a message to the harness.
bool roam_check_agent_keys(int pane) {
    if (!getenv("ROAM_CHECK_M11") || !getenv("ROAM_CHECK_URL") || !getenv("ROAM_FIXTURE_DIR")) return false;
    RoamAgent *agent = [agentViews objectForKey:@(pane)];
    if (!agent || agent.window != root().window) return false;
    RoamAgentComposer *composer = agent.composer;
    NSTextView *editor = composer.editor;
    NSResponder *previous = agent.window.firstResponder;
    NSString *draft = [editor.string copy];
    NSArray *attachments = composer.attachments.copy;
    NSRange selection = editor.selectedRange;
    [composer replaceEditor:@"abc" attachments:@[]];
    [composer focusEditor];
    composer.changing = YES;
    NSEvent *(^key)(unsigned short, NSString *, NSEventModifierFlags) =
        ^NSEvent *(unsigned short code, NSString *characters, NSEventModifierFlags flags) {
            return [NSEvent keyEventWithType:NSEventTypeKeyDown location:NSZeroPoint
                modifierFlags:flags timestamp:NSProcessInfo.processInfo.systemUptime
                windowNumber:agent.window.windowNumber context:nil characters:characters
                charactersIgnoringModifiers:characters isARepeat:NO keyCode:code];
        };
    NSEventModifierFlags cmd = NSEventModifierFlagCommand, shift = NSEventModifierFlagShift;
    BOOL ok = agent.window.firstResponder == editor &&
        agentEditorShortcut(key(0, @"a", cmd)) && NSEqualRanges(editor.selectedRange, NSMakeRange(0, 3));
    if (ok) {
        [editor insertText:@"Z" replacementRange:editor.selectedRange];
        [editor breakUndoCoalescing];
        ok = [editor.string isEqual:@"Z"] && agentEditorShortcut(key(6, @"z", cmd)) &&
            [editor.string isEqual:@"abc"] && agentEditorShortcut(key(6, @"z", cmd | shift)) &&
            [editor.string isEqual:@"Z"];
    }
    if (ok) {
        NSUInteger count = commands.count;
        ok = !agentEditorShortcut(key(36, @"\r", shift)) && !agentEditorShortcut(key(36, @"\r", cmd)) &&
            agentEditorShortcut(key(36, @"\r", cmd | shift)) && commands.count == count + 1;
        if (commands.count == count + 1) {
            RoamEvent event;
            [commands.lastObject getValue:&event size:sizeof(event)];
            [commands removeLastObject];
            ok = ok && event.code == 132 && event.x == pane && event.y == 16;
        }
    }
    if (ok) {
        [editor setMarkedText:@"に" selectedRange:NSMakeRange(1, 0) replacementRange:NSMakeRange(NSNotFound, 0)];
        ok = editor.hasMarkedText && !agentEditorShortcut(key(36, @"\r", cmd | shift)) && editor.hasMarkedText;
        [editor unmarkText];
    }
    composer.changing = NO;
    [composer replaceEditor:draft attachments:attachments];
    [editor setSelectedRange:selection];
    [agent.window makeFirstResponder:previous];
    return ok;
}

void roam_monitor(bool persistent) {
    if (commands) return;
    NSMenu *menu = NSApp.mainMenu.itemArray.firstObject.submenu;
    if (menu) {
        NSMenuItem *item = [menu insertItemWithTitle:@"Settings…"
                                              action:@selector(sidebarAction:)
                                       keyEquivalent:@","
                                             atIndex:MIN(2, menu.numberOfItems)];
        item.tag = 56;
        item.target = NSApp;
        if (persistent) {
            NSMenuItem *sites = [menu insertItemWithTitle:@"Website Permissions…"
                action:@selector(sidebarAction:) keyEquivalent:@"" atIndex:[menu indexOfItem:item]+1];
            sites.tag = 148;
            sites.target = NSApp;
        }
        if (externalLinks) {
            NSMenuItem *defaults = [menu insertItemWithTitle:@"Default Browser Settings…"
                action:@selector(browserDefaults:) keyEquivalent:@"" atIndex:[menu indexOfItem:item]+1];
            defaults.target = NSApp;
        }
    }

    commands = [NSMutableArray array];
    __weak NSView *shell = root();

    NSButton *close = [shell.window standardWindowButton:NSWindowCloseButton];
    close.target = NSApp;
    close.action = @selector(closeWorkspace:);
    shell.window.acceptsMouseMovedEvents = YES;
    NSEventMask mask = NSEventMaskFlagsChanged | NSEventMaskMouseMoved | NSEventMaskScrollWheel |
                       NSEventMaskRightMouseDown | NSEventMaskKeyDown | NSEventMaskLeftMouseDown |
                       NSEventMaskLeftMouseDragged | NSEventMaskLeftMouseUp;
    __block __weak RoamTabClose *pressedClose;
    NSEvent * (^handler)(NSEvent *) = ^NSEvent *(NSEvent *event) {
      NSView *view = shell;
      if (event.type == NSEventTypeKeyDown && [event.window.firstResponder isKindOfClass:RoamTerminal.class]) {
          RoamTerminal *t = (RoamTerminal *)event.window.firstResponder;
          if (t.hasMarkedText) return event;
          if (t.passthrough) {
              if (event.keyCode==53 && (terminalMods(event)&3)==3) [t togglePass];
              else [t keyDown:event];
              return nil;
          }
          if (terminalMods(event)==GHOSTTY_MODS_SUPER && (event.keyCode==8 || event.keyCode==9 || event.keyCode==0 || event.keyCode==3)) {
              [t keyDown:event]; return nil;
          }
      }
      if (event.type == NSEventTypeKeyDown && prefs.window.keyWindow) {
          if (prefs.recording) {
              [prefs record:event];
              return nil;
          }
          if ([chord(event) isEqual:@"⌘Q"]) {
              emit(30, 0, 0);
              return nil;
          }
          if ([chord(event) isEqual:@"⌘W"] || event.keyCode == 53) {
              [prefs.window close];
              return nil;
          }
          return event;
      }
      if (event.type == NSEventTypeFlagsChanged) {
          if (!(event.modifierFlags & NSEventModifierFlagControl))
              emit(95, 0, 0);
          return event;
      }
      if (event.type == NSEventTypeKeyDown && [event.window.delegate isKindOfClass:RoamTile.class]) {
          NSNumber *zoom = shortcuts[@"browser"][chord(event)];
          if (zoom.intValue >= 77 && zoom.intValue <= 79) {
              emit(132, ((RoamTile *)event.window.delegate).pane, zoom.intValue);
              return nil;
          }
      }
      BOOL inspector = event.window.parentWindow != nil;
      if (event.window.parentWindow == view.window && event.window.parentWindow) {
          for (RoamTile *tile in canvas.subviews) {
              if (tile.dockedWindow != event.window) continue;
              inspector = !tile.webWindow;
              if (event.type == NSEventTypeLeftMouseDown) emit(91, tile.pane, 0);
              break;
          }
          if (event.type != NSEventTypeKeyDown)
              return event;
      } else if (!view || event.window != view.window)
          return event;
      NSEventModifierFlags mods =
          event.modifierFlags & (NSEventModifierFlagCommand | NSEventModifierFlagShift |
                                 NSEventModifierFlagControl | NSEventModifierFlagOption);
      if (event.type == NSEventTypeKeyDown && [chord(event) isEqual:@"⌘,"]) {
          roam_open_settings();
          return nil;
      }
      if (pageFind && event.window == pageFind.window) {
          if (event.type == NSEventTypeLeftMouseDown &&
              NSPointInRect([view convertPoint:event.locationInWindow fromView:nil], pageFind.frame))
              return event;
          if (event.type == NSEventTypeKeyDown && event.keyCode == 53 &&
              ![(NSTextView *)pageFind.field.currentEditor hasMarkedText]) {
              emit(143, pageFind.pane, 1);
              return nil;
          }
      }
      if (pressedClose && (event.type == NSEventTypeLeftMouseDragged ||
                           event.type == NSEventTypeLeftMouseUp)) {
          RoamTabClose *button = pressedClose;
          BOOL inside = button.window == event.window && NSPointInRect(
              [button convertPoint:event.locationInWindow fromView:nil], button.bounds);
          [button highlight:inside && event.type == NSEventTypeLeftMouseDragged];
          if (event.type == NSEventTypeLeftMouseUp) {
              pressedClose = nil;
              if (inside && closers[@(button.tag)] == button)
                  [button sendAction:button.action to:button.target];
          }
          return nil;
      }
      if (event.type == NSEventTypeLeftMouseDown || (event.type == NSEventTypeKeyDown && event.keyCode == 53)) {
          [pressedClose highlight:NO];
          pressedClose = nil;
      }
      if (event.type == NSEventTypeLeftMouseDown && !(mods & NSEventModifierFlagControl) &&
          (!address || address.anchored) && event.window == view.window) {
          RoamTabClose *button = closeAtPoint(event.locationInWindow);
          if (button && (button.horizontal || !button.selectedTab)) {
              // NSWindow may have cached the row before the tracking-area enter.
              // Capture by identity so dragging out or removing the tab cancels.
              pressedClose = button;
              [button highlight:YES];
              return nil;
          }
      }
      if (address.anchored && (event.type == NSEventTypeLeftMouseDown ||
                               event.type == NSEventTypeRightMouseDown)) {
          NSPoint point = [address.superview convertPoint:event.locationInWindow fromView:nil];
          if ([address hitTest:point]) return event;
          // Dismiss without swallowing the original click on a tab, tool or page.
          roam_address_hide();
          emit(6, 0, 0);
      }
      if (address) {
          if (event.type == NSEventTypeKeyDown && (event.keyCode == 36 || event.keyCode == 76) &&
              mods == NSEventModifierFlagCommand && ![(NSTextView *)address.field.currentEditor hasMarkedText]) {
              [address submit:address.chosen command:39];
              return nil;
          }
          if (event.type == NSEventTypeKeyDown && mods == NSEventModifierFlagCommand) {
              NSString *key = event.charactersIgnoringModifiers.lowercaseString;
              if ([key isEqual:@"q"]) {
                  emit(30, 0, 0);
                  return nil;
              }
              NSString *edit = @{
                  @"a" : @"selectAll:",
                  @"v" : @"paste:",
                  @"c" : @"copy:",
                  @"x" : @"cut:",
                  @"z" : @"undo:"
              }[key];
              if (!address.anchored && [key isEqual:@"l"]) edit = @"selectAll:";
              if (edit) {
                  [NSApp sendAction:NSSelectorFromString(edit) to:nil from:nil];
                  return nil;
              }
          }
          if (address.anchored && event.type == NSEventTypeKeyDown &&
              (mods & (NSEventModifierFlagCommand | NSEventModifierFlagControl | NSEventModifierFlagOption)) &&
              ![(NSTextView *)address.field.currentEditor hasMarkedText]) {
              NSNumber *action = shortcuts[@"browser"][chord(event)];
              if (event.keyCode == 48 && (mods & NSEventModifierFlagControl))
                  action = mods & NSEventModifierFlagShift ? @94 : @93;
              if (action) {
                  dispatchBrowserCommand(action.intValue);
                  return nil;
              }
          }
          return event;
      }
      if (event.type != NSEventTypeKeyDown) {
          NSPoint p = [view convertPoint:event.locationInWindow fromView:nil];
          CGFloat y = view.isFlipped ? p.y : view.bounds.size.height - p.y;
          CGFloat edge = railRight ? view.bounds.size.width - p.x : p.x;
          BOOL inRail = edge < railWidth && y >= chromeHeight;
          if (event.type == NSEventTypeMouseMoved) {
              if (railHover) {
                  BOOL near = y >= chromeHeight && edge < MAX(railWidth + 6, 7);
                  if (near != nearEdge) {
                      nearEdge = near;
                      emit(near ? 85 : 86, 0, 0);
                  }
              }
              return event;
          }
          if (event.type == NSEventTypeScrollWheel) {
              if (!inRail)
                  return event;
              emit(87, event.scrollingDeltaY * (event.hasPreciseScrollingDeltas ? 1 : 24), 0);
              return nil;
          }
          if (event.type == NSEventTypeRightMouseDown ||
              (event.type == NSEventTypeLeftMouseDown && mods == NSEventModifierFlagControl)) {
              if (!inRail) {
                  if (y < chromeHeight) return event;
                  NSView *hit = [view hitTest:[view.superview convertPoint:event.locationInWindow fromView:nil]];
                  // Chromium supplies its own link, edit and selection menu.
                  // A blank workspace or a tile header has no content responder.
                  if ([hit isKindOfClass:RoamTile.class] || hit == canvas || hit == view) {
                      RoamTile *tile = [hit isKindOfClass:RoamTile.class] ? (RoamTile *)hit : nil;
                      NSView *body = tile.subviews.firstObject;
                      BOOL terminal = [body isKindOfClass:RoamTerminal.class];
                      BOOL agent = [body isKindOfClass:RoamAgent.class];
                      BOOL web = !agent && (!tile.dockedWindow || tile.webWindow) && !terminal && ![body isKindOfClass:RoamMetalTest.class];
                      NSMenu *menu = headerMenu(tile ? tile.pane : activePane, web, terminal, agent);
                      [NSMenu popUpContextMenu:menu withEvent:event forView:view];
                      return nil;
                  }
                  if ([hit isKindOfClass:RoamTerminal.class] && event.type == NSEventTypeLeftMouseDown) {
                      [(RoamTerminal *)hit rightMouseDown:event];
                      return nil;
                  }
                  return event;
              }
              emit(88, p.x, y);
              return nil;
          }
          if (event.type == NSEventTypeLeftMouseDown) {
              if (!restoreGlass.hidden && restoreGlass &&
                  NSPointInRect(p, restoreGlass.frame)) return event;
              if ([[view hitTest:[view.superview convertPoint:event.locationInWindow fromView:nil]]
                              isKindOfClass:RoamTabClose.class])
                  return event;
              linkModifier = mods & NSEventModifierFlagOption    ? 2
                             : mods & NSEventModifierFlagCommand ? 1
                                                                 : 0;
              linkTime = event.timestamp;
              if (y < 52 && p.x < 80) return event;
              if (y < chromeHeight)
                  roam_focus_shell();
              else {
                  emit(event.clickCount == 2 ? 82 : 81, p.x, y);
                  // Rust owns rail clicks and drag tracking. Avoid starting
                  // NSButton's mouse tracking for the same press.
                  if (inRail) return nil;
              }
          } else
              emit(event.type == NSEventTypeLeftMouseDragged ? 83 : 84, p.x, y);
          return event;
      }
      // Route pane commands before the composer interprets Return as send/steer.
      if (agentEditorShortcut(event)) return nil;
      if ([event.window.firstResponder isKindOfClass:RoamComposerTextView.class] &&
          [(RoamComposerTextView *)event.window.firstResponder hasMarkedText]) return event;
      if (event.keyCode == 53) {
          emit(31, 0, 0);
          for (RoamTile *tile in canvas.subviews)
              if (tile.dragging)
                  return nil;
      }
      if ([event.window.firstResponder isKindOfClass:NSTextView.class]) {
          NSTextView *text=(NSTextView *)event.window.firstResponder;
          if (text.hasMarkedText) return event;
          if (mods == NSEventModifierFlagCommand || mods == (NSEventModifierFlagCommand | NSEventModifierFlagShift)) {
              NSString *letter = event.charactersIgnoringModifiers.lowercaseString;
              NSString *edit = mods == NSEventModifierFlagCommand
                  ? @{@"a":@"selectAll:", @"c":@"copy:", @"v":@"paste:", @"x":@"cut:", @"z":@"undo:"}[letter]
                  : ([letter isEqual:@"z"] ? @"redo:" : nil);
              if (edit)
                  for (NSView *ancestor = text; ancestor; ancestor = ancestor.superview)
                      if ([ancestor isKindOfClass:RoamAgent.class]) {
                          [NSApp sendAction:NSSelectorFromString(edit) to:nil from:nil];
                          return nil;
                      }
          }
          if ([(NSView *)text isKindOfClass:RoamComposerTextView.class] &&
              (event.keyCode==36 || event.keyCode==76 || event.keyCode==48 ||
               !(mods & (NSEventModifierFlagCommand|NSEventModifierFlagControl)))) return event;
      }
      NSString *key = event.charactersIgnoringModifiers.lowercaseString;
      const NSUInteger cmd = NSEventModifierFlagCommand, shift = NSEventModifierFlagShift,
                       ctrl = NSEventModifierFlagControl;
      NSNumber *code =
          shortcuts[inspector ? @"inspector" : @"browser"][chord(event)];
      if ([event.window.firstResponder isKindOfClass:NSTextView.class] &&
          [(NSTextView *)event.window.firstResponder isFieldEditor] && !editingAddress &&
          (!code || [(NSTextView *)event.window.firstResponder hasMarkedText]))
          return event;
      if (mods == cmd) {
          if ([key isEqual:@"q"])
              code = @30;
          if (!code && event.window.firstResponder != view)
              code = @{@"c" : @7, @"v" : @8, @"x" : @9, @"a" : @10, @"z" : @11}[key];
      }
      if (mods == (cmd | shift) && [key isEqual:@"z"] && event.window.firstResponder != view)
          code = @12;
      if (event.keyCode == 48 && (mods == ctrl || mods == (ctrl | shift)))
          code = mods == ctrl ? @93 : @94;
      if (!code)
          return event;

      if (code.intValue >= 139 && code.intValue <= 143 && location.hidden &&
          !(code.intValue == 139 && [event.window.firstResponder isKindOfClass:RoamTerminal.class]))
          return event;
      emit(code.intValue, 0, 0);
      return nil;
    };
    [NSEvent addLocalMonitorForEventsMatchingMask:mask handler:handler];
}

void roam_check_close(void) {
    [[root().window standardWindowButton:NSWindowCloseButton] performClick:nil];
}

#include "downloads.m"

#include "permissions.m"
#include "shield.m"
#include "git.m"

// Shared by the isolated integration checks. Exercise AppKit tracking so
// the tests also catch a misplaced hit or a lost mouse-up.
static BOOL roamCheckButtonClick(NSButton *button, CGFloat y) {
    NSWindow *window=button.window;
    NSView *root=window.contentView;
    NSPoint location=[button convertPoint:NSMakePoint(NSMidX(button.bounds),y) toView:nil];
    if ([root hitTest:[root.superview convertPoint:location fromView:nil]]!=button) return NO;
    NSEvent *(^click)(NSEventType)=^(NSEventType type) {
        return [NSEvent mouseEventWithType:type location:location modifierFlags:0
            timestamp:NSProcessInfo.processInfo.systemUptime windowNumber:window.windowNumber context:nil
            eventNumber:0 clickCount:1 pressure:type==NSEventTypeLeftMouseDown ? 1 : 0];
    };
    NSEvent *down=click(NSEventTypeLeftMouseDown);
    // AppKit may consume the up in a nested tracking loop or in the next
    // dispatch. Posted events can be copied, so match the window and point.
    [NSApp postEvent:click(NSEventTypeLeftMouseUp) atStart:YES];
    [NSApp sendEvent:down];
    NSEvent *up=[NSApp nextEventMatchingMask:NSEventMaskLeftMouseUp untilDate:NSDate.distantPast
        inMode:NSDefaultRunLoopMode dequeue:NO];
    if (up.window==window && NSEqualPoints(up.locationInWindow,location)) {
        [NSApp sendEvent:[NSApp nextEventMatchingMask:NSEventMaskLeftMouseUp untilDate:NSDate.distantPast
                          inMode:NSDefaultRunLoopMode dequeue:YES]];
    }
    return !button.highlighted;
}

static BOOL checkAction(NSButton *button, int code, int key) {
    NSUInteger count = commands.count;
    if (!roamCheckButtonClick(button, NSMidY(button.bounds))) return NO;
    NSUInteger actions = 0;
    while (commands.count > count) {
        RoamEvent event;
        [commands.lastObject getValue:&event size:sizeof(event)];
        [commands removeLastObject];
        if (event.code == 84) continue;  // A mouse-up outside the tracking loop.
        if (event.code != code || event.x != key) return NO;
        actions++;
    }
    return actions == 1;
}

// Exercise the actual red buttons in the isolated integration fixture.
static BOOL checkClose(NSWindow *window) {
    NSButton *button = [window standardWindowButton:NSWindowCloseButton];
    if (!window.isVisible || !button.enabled)
        return NO;
    [button performClick:nil];
    return !window.isVisible;
}
// Render the live control twice. A point inside the disc changes while the
// corner stays clear. This also catches AppKit painting a bezel over our fill.
static NSBitmapImageRep *paintControl(RoamHover *hover, BOOL inside) {
    NSView *view = hover.view;
    NSRect rect = hover.area.rect;
    NSBitmapImageRep *bitmap = [view bitmapImageRepForCachingDisplayInRect:rect];
    if (inside)
        [hover mouseEntered:nil];
    else
        [hover mouseExited:nil];
    [view cacheDisplayInRect:rect toBitmapImageRep:bitmap];
    return bitmap;
}
static BOOL checkHover(RoamHover *hover) {
    if (!hover || ![hover.view.trackingAreas containsObject:hover.area])
        return NO;
    BOOL saved = hover.inside;
    NSBitmapImageRep *idle = paintControl(hover, NO);
    NSBitmapImageRep *over = paintControl(hover, YES);
    hover.inside = saved;
    [hover.view setNeedsDisplayInRect:hover.area.rect];
    NSInteger x = over.pixelsWide / 2, y = over.pixelsHigh / 6;
    return ![[idle colorAtX:x y:y] isEqual:[over colorAtX:x y:y]] &&
            [[idle colorAtX:1 y:1] isEqual:[over colorAtX:1 y:1]];
}
bool roam_click_blank(int pane, int action) {
    [root() layoutSubtreeIfNeeded];
    for (RoamTile *tile in canvas.subviews) {
        if (![tile isKindOfClass:RoamTile.class] || tile.pane != pane) continue;
        // The integration fixture adds Metal below the wheel. Check the three
        // normal targets too, including the overlap of their rectangular frames.
        for (RoamPaneButton *button in tile.blankActions) {
            if (button.hidden || !button.sector) continue;
            NSPoint point = [button convertPoint:button.contentCenter toView:tile.superview];
            if ([tile hitTest:point] != button) return false;
        }
        for (NSButton *button in tile.blankActions)
            if (button.tag == action && !button.hidden)
                return roamCheckButtonClick(button, NSMidY(button.bounds));
    }
    return false;
}
// Sample the actual compositor, independent of the model frames used for input.
bool roam_chrome_in_flight(void) {
    CGFloat dx = sidebarRail.layer.presentationLayer.transform.m41;
    CGFloat field = locationGlass.layer.presentationLayer.transform.m41;
    return railWidth > 0 && fabs(dx) > 0.5 && fabs(dx) < railWidth &&
           fabs(field) > 0.1 && dx * field > 0;
}

bool roam_check_address(void) {
    if (!tools[@(RoamOverview)].enabled || tools[@33].hidden || tools[@13] || tools[@14]) return false;
    NSView *shell = root();
    [shell layoutSubtreeIfNeeded];
    [address layoutSubtreeIfNeeded];
    if (!address.anchored || location.hidden || !address.field.currentEditor ||
        address.window.firstResponder != address.field.currentEditor) return false;
    NSRect target = [address convertRect:location.bounds fromView:location];
    // Check native controls in the same coordinate system as the live location field.
    CGFloat x = 26;
    for (NSWindowButton kind = NSWindowCloseButton; kind <= NSWindowZoomButton; kind++) {
        NSButton *button = [shell.window standardWindowButton:kind];
        NSRect rect = [button convertRect:button.bounds toView:address];
        if (NSMidX(rect) != x || NSMidY(rect) != NSMidY(target)) {
            NSLog(@"Window control %@ expected center (%g, %g)", NSStringFromRect(rect), x, NSMidY(target));
            return false;
        }
        x += 23;
    }
    if (railToggled) {
        NSString *key = @"roam.transform.translation.x";
        CABasicAnimation *glass = (CABasicAnimation *)[locationGlass.layer animationForKey:key];
        CABasicAnimation *editor = (CABasicAnimation *)[address.layer animationForKey:key];
        if ((glass != nil) != (editor != nil) || glass.duration != editor.duration ||
            fabs([glass.fromValue doubleValue] - [editor.fromValue doubleValue]) > 1) {
            NSLog(@"Address motion mismatch %@ / %@", glass, editor);
            return false;
        }
    }
    NSRect field = address.field.frame;
    if (NSWidth(field) < 90 || !NSContainsRect(target, field) ||
        NSMinY(field) < 0 || NSMaxY(field) > 52) {
        NSLog(@"Invalid editor %@ in %@", NSStringFromRect(field), NSStringFromRect(target));
        return false;
    }
    NSDictionary *model = [NSJSONSerialization JSONObjectWithData:lastToolbar options:0 error:nil];
    if ([model[@"singleTab"] boolValue] && (!tabStrip.hidden || !tabRow.hidden || closers.count ||
        [model[@"sidebar"] doubleValue] != 0 || [model[@"chromeHeight"] doubleValue] != 52)) return false;
    if (!tabStrip.hidden) {
        NSRect row = [tabStrip convertRect:tabStrip.bounds toView:shell];
        CGFloat top = shell.isFlipped ? NSMinY(row) : NSHeight(shell.bounds) - NSMaxY(row);
        if (top != 52 || NSHeight(row) != 32 || NSMinX(row) != 8 ||
            NSMaxX(row) != [model[@"width"] doubleValue] - 8) return false;
    }
    for (NSButton *button in tools.allValues) {
        if (button.hiddenOrHasHiddenAncestor) continue;
        NSRect rect = [address convertRect:button.bounds fromView:button];
        if (NSIntersectsRect(rect, field)) {
            NSLog(@"%@ intersects editor %@ / %@", button.accessibilityLabel, NSStringFromRect(rect), NSStringFromRect(field));
            return false;
        }
    }
    NSPoint middle = NSMakePoint(NSMidX(field), NSMidY(field));
    NSView *hit = [shell hitTest:[address convertPoint:middle toView:shell.superview]];
    return hit == address.field || [hit isDescendantOf:address.field] || hit == address.field.currentEditor;
}

bool roam_check_suggestions(void) {
    RoamAddress *a = address;
    NSTextView *editor = (NSTextView *)a.field.currentEditor;
    if (!a.anchored || !editor) return false;
    const char fixture[] = "{\"query\":\"nav\",\"rows\":[[\"Navigation check\",\"https://example.test/one\"]]}";
    NSString *url = @"https://example.test/one";
    a.typed = @"nav";
    [a fill:a.typed selectedFrom:a.typed.length];
    NSUInteger pending = commands.count;
    dispatchBrowserCommand(1);
    if (commands.count != pending || ![editor.string isEqual:a.typed] ||
        !NSEqualRanges(editor.selectedRange, NSMakeRange(0, a.typed.length))) return false;
    [editor setSelectedRange:NSMakeRange(a.typed.length, 0)];
    showDirect(a.typed);
    [a layoutSubtreeIfNeeded];
    if (a.panel.hidden || a.results.subviews.count != 1) return false;
    roam_suggestions((const uint8_t *)fixture, sizeof(fixture) - 1);
    [a layoutSubtreeIfNeeded];
    if (a.results.subviews.count != 2 || !NSContainsRect(a.bounds, a.panel.frame)) return false;
    RoamAddressRow *match = a.results.subviews.lastObject;
    if (![a control:a.field textView:editor doCommandBySelector:@selector(moveDown:)] ||
        ![a.field.stringValue isEqual:url] || !match.chosen || !match.accessibilitySelected ||
        ![match.accessibilityLabel isEqual:@"Browsing history"]) return false;
    if (![a control:a.field textView:editor doCommandBySelector:@selector(moveUp:)] ||
        ![a.field.stringValue isEqual:a.typed] || match.chosen) return false;
    if (!checkAction(match, 32, 0) || ![a.field.stringValue isEqual:url]) return false;
    [a fill:a.typed selectedFrom:a.typed.length];
    if (![a control:a.field textView:editor doCommandBySelector:@selector(insertTab:)] ||
        ![a.field.stringValue isEqual:url] || a.results.subviews.count) return false;
    // A reply already in flight must not overwrite an accepted completion.
    roam_suggestions((const uint8_t *)fixture, sizeof(fixture) - 1);
    return a.results.subviews.count == 0 && [a.field.stringValue isEqual:url];
}

bool roam_check_browser_menus(void) {
    NSMenu *bar = NSApp.mainMenu;
    for (NSString *name in @[@"File", @"Edit", @"View", @"History", @"Bookmarks", @"Window"])
        if (![bar itemWithTitle:name].submenu) return false;
    NSMenu *panes = [bar itemWithTitle:@"Panes"].submenu;
    for (NSNumber *tag in @[@13, @14, @16, @68, @110, @133, @136])
        if (![panes itemWithTag:tag.integerValue].target) return false;
    NSMenu *extensions = [bar itemWithTitle:@"Extensions"].submenu;
    for (NSInteger tag = 145; tag <= 147; tag++)
        if (![extensions itemWithTag:tag].target) return false;
    NSMenu *file = [bar itemWithTitle:@"File"].submenu;
    NSMenuItem *open = [file itemWithTag:1];
    if (!open || !open.target || ![file itemWithTag:33] ||
        ![[bar itemWithTitle:@"Edit"].submenu itemWithTag:139] ||
        ![[bar itemWithTitle:@"View"].submenu itemWithTag:28] ||
        ![[bar itemWithTitle:@"History"].submenu itemWithTag:2] ||
        ![[bar itemWithTitle:@"Bookmarks"].submenu itemWithTag:57]) return false;
    if ([shortcuts[@"browser"][@"⌘L"] intValue] == 1 &&
        (![open.keyEquivalent isEqual:@"l"] || open.keyEquivalentModifierMask != NSEventModifierFlagCommand))
        return false;
    NSUInteger count = commands.count;
    [file performActionForItemAtIndex:[file indexOfItem:open]];
    if (commands.count != count + 1) return false;
    RoamEvent event;
    [commands.lastObject getValue:&event size:sizeof(event)];
    [commands removeLastObject];
    return event.code == 1;
}

// Render eight unevenly divided tabs and sample the track away from text.
static BOOL checkCrowdedStrip(void) {
    RoamTabs *strip = [[RoamTabs alloc] initWithFrame:NSMakeRect(0, 0, 1181, 32)];
    strip.segmentCount = 8;
    NSMutableArray *tabs = [NSMutableArray array];
    CGFloat edge = 0;
    for (NSInteger i = 0; i < strip.segmentCount; i++) {
        NSRect rect = [strip tabRect:i];
        if (NSMinX(rect) != edge || fabs(NSWidth(rect) - 147.625) >= 1) return NO;
        edge = NSMaxX(rect);
        [tabs addObject:@[@(-1 - i), @"", @(i == 4), @"globe", NSNull.null, @NO, NSNull.null, @0]];
        [strip setLabel:i % 2 ? @"A long tab title that needs truncation" : @"New Tab" forSegment:i];
    }
    tabs[6] = @[@(-8), @"Research", @NO, @"chevron.down", NSNull.null, @NO, @(-8), @2];
    tabs[7] = @[@(-8), @"Example", @NO, @"globe", NSNull.null, @NO, @(-8), @0];
    strip.items = tabs;
    [strip sizeTopics];
    if (NSMaxX([strip tabRect:7]) != NSWidth(strip.bounds) ||
        NSWidth([strip tabRect:6]) == NSWidth([strip tabRect:7])) return NO;
    strip.selectedSegment = 4;
    NSBitmapImageRep *image = [strip bitmapImageRepForCachingDisplayInRect:strip.bounds];
    [strip cacheDisplayInRect:strip.bounds toBitmapImageRep:image];
    CGFloat scale = image.pixelsWide / NSWidth(strip.bounds);
    NSColor *(^sample)(NSInteger, CGFloat) = ^NSColor *(NSInteger index, CGFloat inset) {
        return [image colorAtX:floor((NSMinX([strip tabRect:index]) + inset) * scale)
                            y:image.pixelsHigh / 2];
    };
    NSColor *track = sample(1, 5);
    return edge == NSWidth(strip.bounds) && track && ![track isEqual:sample(1, 0)] &&
           ![track isEqual:sample(6, 0)] && [track isEqual:sample(7, 0)] &&
           [track isEqual:sample(5, 0)] && ![track isEqual:sample(4, 6)];
}

bool roam_check_tab_close(void) {
    if (!tabStrip.hidden && !checkCrowdedStrip()) {
        NSLog(@"Crowded tab strip rendering failed");
        return false;
    }
    if (!tabStrip.hidden && (![tabStrip imageForSegment:0] || [tabStrip imageForSegment:0].isTemplate)) {
        NSLog(@"Missing horizontal favicon");
        return false;
    }
    [root() layoutSubtreeIfNeeded];
    if (closers.count != 2 || !checkAction(location, 1, 0)) return false;
    NSUInteger selected = 0;
    for (RoamTabClose *button in closers.allValues) {
        selected += button.selectedTab;
        [button setRowHovered:NO];
        if (button.hidden != (button.horizontal || !button.selectedTab)) return false;
        if (button.horizontal && NSMinX(button.frame) != NSMinX(button.row.rect) + 4) return false;
        NSPoint windowPoint = [button convertPoint:NSMakePoint(11, 11) toView:nil];
        if (closeAtPoint(windowPoint) != button) return false;
        if (!button.panes.count || usageOwner != button || !usageTimer.valid) return false;
        showUsage(button);
        if (!usagePanel.visible || !usagePanel.ignoresMouseEvents ||
            usagePanel.parentWindow != button.window) return false;
        NSView *shell = root();
        NSPoint p = [button convertPoint:NSMakePoint(11, 11) toView:shell.superview];
        if (button.hidden || [shell hitTest:p] != button) return false;
        if (!checkAction(button, 98, (int)button.tag)) return false;
        [button setRowHovered:NO];
        if (usagePanel || usageTimer) return false;
    }
    return selected == 1;
}
bool roam_check_restore(void) {
    NSView *shell = root();
    [shell layoutSubtreeIfNeeded];
    NSButton *button = restoreGlass.contentView.subviews.firstObject;
    if (!button || restoreGlass.hidden || button.tag != 16) return false;
    NSPoint center = [button convertPoint:NSMakePoint(NSMidX(button.bounds),NSMidY(button.bounds))
                                  toView:shell.superview];
    return [shell hitTest:center] == button && [button.accessibilityLabel isEqual:@"Unzoom Pane (floating control)"];
}
bool roam_check_hover(void) {
    RoamToolButton *newTab = (RoamToolButton *)tools[@33];
    if (!checkHover(newTab.hover))
        return false;
    for (RoamTile *tile in canvas.subviews) {
        if (tile.header && !tile.concealed && tile.controls.count == 3) {
            for (RoamHover *hover in tile.controls)
                if (!checkHover(hover))
                    return false;
            return true;
        }
    }
    return false;
}
bool roam_check_aux_close(void) {
    NSDictionary *flags = chromeSelection(NSControlStateValueOn, NSControlStateValueOff);
    if (flags[@"history"] != (__bridge id)kCFBooleanTrue ||
        flags[@"bookmarks"] != (__bridge id)kCFBooleanFalse)
        return false;
    roam_open_settings();
    if (!checkClose(prefs.window))
        return false;
    roam_download_show(true);
    if (!checkClose(downloadWindow))
        return false;
    for (NSWindow *window in NSApp.windows) {
        if ([window.delegate isKindOfClass:RoamTile.class]) {
            NSButton *button = [window standardWindowButton:NSWindowCloseButton];
            if (!button.enabled)
                return false;
            [button performClick:nil];
            return true; // The Rust fixture verifies redocking via the command queue.
        }
    }
    return false;
}
