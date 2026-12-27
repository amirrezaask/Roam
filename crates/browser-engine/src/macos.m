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
    @try { [super sendEvent:event]; }
    @finally { self.handlingSendEvent = previous; }
}
@end

void ply_bootstrap(void) {
    [PlyApplication sharedApplication];
}

static NSView *root(void) {
    for (NSWindow *window in NSApp.windows) {
        if ([window.title isEqualToString:@"Ply"]) return window.contentView;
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
    if (!NSEqualRects(frame, view.frame)) view.frame = frame;
    view.hidden = hidden;
}
void ply_insert(const unsigned char *bytes, size_t length) {
    NSString *text = [[NSString alloc] initWithBytes:bytes length:length encoding:NSUTF8StringEncoding];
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
static NSMutableArray<NSNumber *> *commands;

void ply_focus_shell(void) {
    NSView *shell = root();
    [shell.window makeFirstResponder:shell];
}

void ply_monitor(void) {
    commands = [NSMutableArray array];
    __weak NSView *shell = root();
    [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskKeyDown | NSEventMaskLeftMouseDown
        handler:^NSEvent *(NSEvent *event) {
            NSView *view = shell;
            if (!view || event.window != view.window) return event;
            if (event.type == NSEventTypeLeftMouseDown) {
                NSPoint point = [view convertPoint:event.locationInWindow fromView:nil];
                CGFloat y = view.isFlipped ? point.y : view.bounds.size.height - point.y;
                if (y < 52) ply_focus_shell();
                else [commands addObject:@6];
                return event;
            }
            NSEventModifierFlags mods = event.modifierFlags &
                (NSEventModifierFlagCommand | NSEventModifierFlagShift |
                 NSEventModifierFlagControl | NSEventModifierFlagOption);
            NSString *key = event.charactersIgnoringModifiers.lowercaseString;
            NSNumber *cmd = nil;
            if (mods == NSEventModifierFlagCommand) {
                cmd = @{@"l":@1, @"[":@2, @"]":@3, @"r":@4}[key];
                if (!cmd && event.window.firstResponder != view) {
                    cmd = @{@"c":@7, @"v":@8, @"x":@9, @"a":@10, @"z":@11}[key];
                }
            } else if (mods == (NSEventModifierFlagCommand | NSEventModifierFlagOption)
                       && [key isEqual:@"i"]) {
                cmd = @5;
            } else if (mods == (NSEventModifierFlagCommand | NSEventModifierFlagShift)
                       && [key isEqual:@"z"] && event.window.firstResponder != view) {
                cmd = @12;
            }
            if (!cmd) return event;
            [commands addObject:cmd];
            return nil;
        }];
}

int ply_command(void) {
    NSNumber *cmd = commands.firstObject;
    if (cmd) [commands removeObjectAtIndex:0];
    return cmd.intValue;
}
