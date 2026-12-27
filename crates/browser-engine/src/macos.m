// AppKit ABI glue only. Rune owns the event loop and all shell controls.
#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>

@interface PlyApplication : NSApplication
@property(nonatomic, getter=isHandlingSendEvent) BOOL handlingSendEvent;
@end

@implementation PlyApplication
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

void ply_bootstrap(void) { [PlyApplication sharedApplication]; }

static NSView *root(void) {
    for (NSWindow *window in NSApp.windows) {
        if ([window.title isEqualToString:@"Ply"])
            return window.contentView;
    }
    return nil;
}

void *ply_parent(void) { return (__bridge void *)root(); }
double ply_scale(void) { return root().window.backingScaleFactor; }

void ply_place(void *handle, int x, int y, int w, int h, bool hidden) {
    NSView *view = (__bridge NSView *)handle;
    NSView *parent = view.superview;
    view.wantsLayer = YES;
    view.layer.zPosition = 10;
    CGFloat top = parent.isFlipped ? y : parent.bounds.size.height - y - h;
    NSRect frame = NSMakeRect(x, top, w, h);
    if (!NSEqualRects(frame, view.frame))
        view.frame = frame;
    view.hidden = hidden;
}
void ply_insert(const unsigned char *bytes, size_t length) {
    NSString *text = [[NSString alloc] initWithBytes:bytes
                                              length:length
                                            encoding:NSUTF8StringEncoding];
    id target = root().window.firstResponder;
    if ([target respondsToSelector:@selector(insertText:replacementRange:)])
        [target insertText:text replacementRange:NSMakeRange(NSNotFound, 0)];
}
void ply_detach(void *handle) {
    @autoreleasepool {
        NSView *view = (__bridge NSView *)handle;
        [view removeFromSuperview];
    }
}

long ply_number(void) { return root().window.windowNumber; }

// Chromium receives native scroll, trackpad, IME and accessibility events directly.
// Intercept shell shortcuts only in our own window, including when a page has focus.
typedef struct {
    int code;
    float x, y;
} PlyEvent;
static NSMutableArray<NSValue *> *commands;
static void emit(int code, float x, float y) {
    PlyEvent e = {code, x, y};
    if (code == 80 && commands.count) {
        PlyEvent last;
        [commands.lastObject getValue:&last size:sizeof(last)];
        if (last.code == 80)
            [commands removeLastObject];
    }
    [commands addObject:[NSValue valueWithBytes:&e objCType:@encode(PlyEvent)]];
}
int ply_command(PlyEvent *output) {
    NSValue *first = commands.firstObject;
    if (!first)
        return 0;
    [first getValue:output size:sizeof(PlyEvent)];
    [commands removeObjectAtIndex:0];
    return 1;
}

// The wrapper can change windows without removing CEF's own view from its parent.
// Removing the CEF view itself would initiate browser shutdown.
@interface PlyTile : NSView <NSWindowDelegate>
@property NSString *domain;
@property NSImage *icon;
@property BOOL selected, blank, grid, header;
@property NSWindow *floating;
@property int pane;
@property int hint;
@property CALayer *target;
@end
static NSImage *symbol(NSString *name) {
    NSImage *image = [NSImage imageWithSystemSymbolName:name accessibilityDescription:nil];
    NSImageSymbolConfiguration *config = [NSImageSymbolConfiguration
        configurationWithPaletteColors:@[ [NSColor colorWithWhite:0.87 alpha:1] ]];
    return [image imageWithSymbolConfiguration:config];
}
@implementation PlyTile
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
    NSView *hit = [super hitTest:p];
    return hit && self.grid ? self : hit;
}
- (BOOL)windowShouldClose:(NSWindow *)sender {
    emit(90, self.pane, 0);
    return NO;
}
- (void)drawRect:(NSRect)dirty {
    CGFloat w = self.bounds.size.width, h = self.bounds.size.height;
    NSColor *primary = [NSColor colorWithWhite:0.94 alpha:1];
    if (self.header && h > 28) {
        NSImage *icon = self.icon ?: symbol(@"globe");
        [icon drawInRect:NSMakeRect(11, 8, 15, 15)
                  fromRect:NSZeroRect
                 operation:NSCompositingOperationSourceOver
                  fraction:1
            respectFlipped:YES
                     hints:nil];
        NSMutableParagraphStyle *style = [NSMutableParagraphStyle new];
        style.lineBreakMode = NSLineBreakByTruncatingTail;
        [self.domain drawInRect:NSMakeRect(34, 8, MAX(1, w - 133), 17)
                 withAttributes:@{
                     NSFontAttributeName : [NSFont systemFontOfSize:12 weight:NSFontWeightMedium],
                     NSForegroundColorAttributeName : primary,
                     NSParagraphStyleAttributeName : style
                 }];
        NSArray *icons = @[ @"xmark", @"arrow.up.left.and.arrow.down.right", @"plus" ];
        for (int i = 0; i < 3; i++) {
            NSImage *img = symbol(icons[i]);
            [img drawInRect:NSMakeRect(w - 23 - i * 28, 9, 13, 13)
                      fromRect:NSZeroRect
                     operation:NSCompositingOperationSourceOver
                      fraction:0.85
                respectFlipped:YES
                         hints:nil];
        }
    }
    if (self.blank && h > 80) {
        NSString *label = self.selected ? @"⌘L   Search or enter an address" : @"New pane";
        NSDictionary *attrs = @{
            NSFontAttributeName : [NSFont systemFontOfSize:14],
            NSForegroundColorAttributeName : primary
        };
        [label drawAtPoint:NSMakePoint((w - [label sizeWithAttributes:attrs].width) / 2, h / 2)
            withAttributes:attrs];
    }
}
@end

@interface PlyCanvas : NSView
@end
@implementation PlyCanvas
- (BOOL)mouseDownCanMoveWindow {
    return NO;
}
@end
static NSView *canvas;
void ply_canvas(float left) {
    NSView *parent = root();
    NSRect frame = NSMakeRect(left, 0, parent.bounds.size.width - left, parent.bounds.size.height);
    frame.size.height -= 52;
    if (parent.isFlipped)
        frame.origin.y = 52;
    if (!NSEqualRects(frame, canvas.frame))
        canvas.frame = frame;
}
void *ply_tile(int pane) {
    if (!canvas) {
        canvas = [[PlyCanvas alloc] initWithFrame:root().bounds];
        canvas.wantsLayer = YES;
        canvas.layer.masksToBounds = YES;
        canvas.layer.zPosition = 10;
        [root() addSubview:canvas];
    }
    PlyTile *tile = [[PlyTile alloc] initWithFrame:NSMakeRect(0, 0, 1, 1)];
    tile.pane = pane;
    tile.wantsLayer = YES;
    tile.layer.masksToBounds = YES;
    tile.layer.zPosition = 10;
    tile.target = [CALayer layer];
    tile.target.zPosition = 100;
    tile.target.cornerRadius = 9;
    tile.target.backgroundColor = [NSColor.controlAccentColor colorWithAlphaComponent:0.32].CGColor;
    [tile.layer addSublayer:tile.target];
    tile.appearance = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
    tile.layer.backgroundColor = [NSColor colorWithWhite:0.145 alpha:1].CGColor;
    [canvas addSubview:tile];
    return (__bridge void *)tile;
}
void ply_label(void *handle, const unsigned char *bytes, size_t n, const unsigned char *png,
               size_t len) {
    PlyTile *tile = (PlyTile *)((__bridge NSView *)handle).superview;
    tile.domain = [[NSString alloc] initWithBytes:bytes length:n encoding:NSUTF8StringEncoding];
    tile.icon = len ? [[NSImage alloc] initWithData:[NSData dataWithBytes:png length:len]] : nil;
    tile.needsDisplay = YES;
}
void ply_float(void *handle, bool floating) {
    PlyTile *tile = (PlyTile *)((__bridge NSView *)handle).superview;
    if (floating && !tile.floating) {
        NSWindow *win = [[NSWindow alloc]
            initWithContentRect:NSMakeRect(0, 0, 820, 620)
                      styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
                                NSWindowStyleMaskResizable | NSWindowStyleMaskMiniaturizable
                        backing:NSBackingStoreBuffered
                          defer:NO];
        win.releasedWhenClosed = NO;
        win.title = tile.domain ?: @"Ply pane";
        win.delegate = tile;
        win.initialFirstResponder = tile;
        tile.floating = win;
        [win.contentView addSubview:tile];
        tile.frame = win.contentView.bounds;
        tile.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        tile.hidden = NO;
        tile.alphaValue = 1;
        tile.target.hidden = YES;
        tile.header = NO;
        tile.grid = NO;
        tile.layer.borderWidth = 0;
        tile.layer.cornerRadius = 0;
        tile.subviews.firstObject.frame = tile.bounds;
        tile.subviews.firstObject.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        [win makeFirstResponder:tile];
        [win center];
        [win makeKeyAndOrderFront:nil];
    } else if (!floating && tile.floating) {
        tile.autoresizingMask = NSViewNotSizable;
        [canvas addSubview:tile];
        tile.floating.delegate = nil;
        [tile.floating close];
        tile.floating = nil;
    }
}
void ply_remove(void *handle) {
    @autoreleasepool {
        ply_float(handle, false);
        NSView *child = (__bridge NSView *)handle;
        NSView *tile = child.superview;
        [child removeFromSuperview];
        [tile removeFromSuperview];
    }
}
void ply_layout(void *handle, const float *r, int flags, int radius, int hint) {
    NSView *child = (__bridge NSView *)handle;
    PlyTile *tile = (PlyTile *)child.superview;
    if (tile.floating)
        return;
    if (flags & 1) {
        tile.hidden = YES;
        return;
    }
    tile.hidden = NO;
    BOOL selected = flags & 2, blank = flags & 4, grid = flags & 8, header = flags & 16;
    CGFloat w = round(r[2]), h = round(r[3]);
    CGFloat y =
        tile.superview.isFlipped ? round(r[1]) : root().bounds.size.height - round(r[1]) - h;
    NSRect frame = NSMakeRect(round(r[0]) - canvas.frame.origin.x, y, w, h);
    BOOL resized = !NSEqualSizes(frame.size, tile.frame.size);
    BOOL changed = !NSEqualRects(frame, tile.frame);
    if (changed)
        tile.frame = frame;
    if (resized || tile.selected != selected || tile.header != header || tile.blank != blank ||
        tile.hint != hint || tile.grid != grid) {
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
            tile.target.frame = target;
            tile.target.hidden = !hint;
            [CATransaction commit];
        }
        tile.selected = selected;
        tile.blank = blank;
        tile.grid = grid;
        tile.header = header;
        tile.hint = hint;
        tile.alphaValue = selected ? 1 : 0.9;
        tile.layer.cornerRadius = header ? radius : 0;
        tile.layer.borderWidth = hint ? 4 : (header ? 1.5 : 0);
        tile.layer.borderColor = (hint       ? NSColor.systemOrangeColor
                                  : selected ? NSColor.controlAccentColor
                                             : [NSColor colorWithWhite:0.28 alpha:1])
                                     .CGColor;
        tile.needsDisplay = YES;
        child.hidden = blank;
        CGFloat inset = header ? 2 : 0;
        NSRect body = NSMakeRect(inset, header ? 31 : 0, MAX(1, w - 2 * inset),
                                 MAX(1, h - (header ? 33 : 0)));
        if (!NSEqualRects(body, child.frame))
            child.frame = body;
    }
}
void ply_focus_shell(void) {
    NSView *shell = root();
    [shell.window makeFirstResponder:shell];
}
void ply_monitor(void) {
    commands = [NSMutableArray array];
    __weak NSView *shell = root();
    __block NSPoint pointer = NSEvent.mouseLocation;
    shell.window.acceptsMouseMovedEvents = YES;
    NSEventMask mask = NSEventMaskKeyDown | NSEventMaskLeftMouseDown | NSEventMaskMouseMoved |
                       NSEventMaskLeftMouseDragged | NSEventMaskLeftMouseUp |
                       NSEventMaskScrollWheel;
    NSEvent * (^handler)(NSEvent *) = ^NSEvent *(NSEvent *event) {
      NSView *view = shell;
      if (!view || event.window != view.window)
          return event;
      NSEventModifierFlags mods =
          event.modifierFlags & (NSEventModifierFlagCommand | NSEventModifierFlagShift |
                                 NSEventModifierFlagControl | NSEventModifierFlagOption);
      if (event.type == NSEventTypeScrollWheel) {
          if (!(mods & NSEventModifierFlagOption))
              return event;
          CGFloat dx = event.scrollingDeltaX, dy = event.scrollingDeltaY;
          emit(85, -(fabs(dx) > fabs(dy) ? dx : dy) * (event.hasPreciseScrollingDeltas ? 1 : 24),
               0);
          return nil;
      }
      if (event.type != NSEventTypeKeyDown) {
          NSPoint p = [view convertPoint:event.locationInWindow fromView:nil];
          CGFloat y = view.isFlipped ? p.y : view.bounds.size.height - p.y;
          if (event.type == NSEventTypeMouseMoved) {
              NSPoint now = NSEvent.mouseLocation;
              if (hypot(now.x - pointer.x, now.y - pointer.y) >= 3) {
                  pointer = now;
                  emit(80, p.x, y);
              }
          } else if (event.type == NSEventTypeLeftMouseDown) {
              if (y < 52)
                  ply_focus_shell();
              else
                  emit(event.clickCount == 2 ? 82 : 81, p.x, y);
          } else
              emit(event.type == NSEventTypeLeftMouseDragged ? 83 : 84, p.x, y);
          return event;
      }
      NSString *key = event.charactersIgnoringModifiers.lowercaseString;
      const NSUInteger cmd = NSEventModifierFlagCommand, shift = NSEventModifierFlagShift,
                       opt = NSEventModifierFlagOption, ctrl = NSEventModifierFlagControl;
      NSNumber *code = nil;
      if (mods == cmd) {
          code = @{
              @"l" : @1,
              @"[" : @2,
              @"]" : @3,
              @"r" : @4,
              @"d" : @13,
              @"q" : @30,
              @"w" : @15,
              @"s" : @28
          }[key];
          if (!code && event.window.firstResponder != view)
              code = @{@"c" : @7, @"v" : @8, @"x" : @9, @"a" : @10, @"z" : @11}[key];
      } else if (mods == (cmd | shift)) {
          code = @{@"d" : @14, @"\r" : @16, @"t" : @17, @"w" : @29}[key];
          if ([key isEqual:@"z"] && event.window.firstResponder != view)
              code = @12;
      } else if (mods == (cmd | opt)) {
          code = @{
              @"i" : @5,
              @"o" : @18,
              @"r" : @19,
              @"=" : @20,
              @"d" : @21,
              @"t" : @22,
              @"m" : @23,
              @"n" : @24,
              @"a" : @25,
              @"[" : @26,
              @"]" : @27
          }[key];
      }
      if (event.keyCode >= 123 && event.keyCode <= 126) {
          int dir = event.keyCode - 123;
          if (mods == (cmd | opt))
              code = @(40 + dir);
          if (mods == (cmd | opt | shift))
              code = @(44 + dir);
          if (mods == (ctrl | opt))
              code = @(48 + dir);
          if (mods == (ctrl | opt | shift))
              code = @(52 + dir);
      }
      if (!code)
          return event;
      pointer = NSEvent.mouseLocation;
      emit(code.intValue, 0, 0);
      return nil;
    };
    [NSEvent addLocalMonitorForEventsMatchingMask:mask handler:handler];
}
