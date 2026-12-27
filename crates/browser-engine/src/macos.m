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
