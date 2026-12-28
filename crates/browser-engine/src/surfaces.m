#import <MetalKit/MetalKit.h>

// The tile owns the surface, even while reparented to a detached window.
@interface PlyMetalTest : MTKView
@property(nonatomic, strong) id<MTLCommandQueue> queue;
@property(nonatomic, strong) NSTextField *field;
@property(nonatomic, strong) id<MTLCommandBuffer> frameCommand;
@end
@implementation PlyMetalTest
- (void)layout {
    [super layout];
    CGFloat width = MIN(270, MAX(1, NSWidth(self.bounds) - 24));
    self.field.frame = NSMakeRect((NSWidth(self.bounds)-width)/2, NSMidY(self.bounds)-12, width, 24);
}
- (void)drawRect:(NSRect)rect {
    self.clearColor = MTLClearColorMake(0.033, 0.083, 0.15, 1);
    MTLRenderPassDescriptor *pass = self.currentRenderPassDescriptor;
    if (!pass) return;
    id<MTLCommandBuffer> command = [self.queue commandBuffer];
    [[command renderCommandEncoderWithDescriptor:pass] endEncoding];
    [command presentDrawable:self.currentDrawable];
    [command commit];
    self.frameCommand = command;
}
@end

void *ply_test_surface(int pane) {
    id<MTLDevice> device = MTLCreateSystemDefaultDevice();
    if (!device) return NULL;
    PlyMetalTest *surface = [[PlyMetalTest alloc] initWithFrame:NSMakeRect(0,0,320,200) device:device];
    surface.queue = [device newCommandQueue];
    if (!surface.queue) return NULL;
    surface.paused = YES;
    surface.enableSetNeedsDisplay = YES;
    surface.field = [NSTextField textFieldWithString:@""];
    surface.field.placeholderString = @"Metal test · Type to check focus";
    [surface addSubview:surface.field];
    [(__bridge NSView *)ply_tile(pane) addSubview:surface];
    return (__bridge void *)surface;
}
void ply_surface_focus(void *handle) {
    if ([terminal(handle) isKindOfClass:PlyTerminal.class]) {
        PlyTerminal *t=terminal(handle);
        if (!t.search.currentEditor) [t.window makeFirstResponder:t];
        return;
    }
    PlyMetalTest *surface = (__bridge PlyMetalTest *)handle;
    if (!surface.field.currentEditor)
        [surface.window makeFirstResponder:surface.field];
}
bool ply_surface_dirty(void *handle) {
    if ([terminal(handle) isKindOfClass:PlyTerminal.class]) return ply_terminal_busy(handle);
    NSTextField *field = ((__bridge PlyMetalTest *)handle).field;
    return (field.currentEditor.string ?: field.stringValue).length > 0;
}
void ply_surface_clear(void *handle) {
    if ([terminal(handle) isKindOfClass:PlyTerminal.class]) return;
    NSTextField *field = ((__bridge PlyMetalTest *)handle).field;
    field.currentEditor.string = @"";
    field.stringValue = @"";
}
bool ply_surface_probe(void *handle, bool compose) {
    PlyMetalTest *surface = (__bridge PlyMetalTest *)handle;
    NSTextView *editor = (NSTextView *)surface.field.currentEditor;
    if (!editor || surface.window.firstResponder != editor) return false;
    if (compose) {
        NSRange range = NSMakeRange(NSNotFound,0);
        [editor setMarkedText:@"に" selectedRange:NSMakeRange(1,0) replacementRange:range];
        if (!editor.hasMarkedText) return false;
        [editor insertText:@"日本" replacementRange:range];
    }
    return [editor.string isEqual:@"日本"] && !editor.hasMarkedText &&
           surface.frameCommand.status == MTLCommandBufferStatusCompleted;
}

void ply_pick_pane(bool test) {
    NSMenu *menu = [[NSMenu alloc] initWithTitle:@"New Pane"];
    for (int i = 0; i < (test ? 3 : 2); ++i) {
        NSMenuItem *item = [menu addItemWithTitle:@[@"Browser",@"Terminal",@"Metal Test"][i]
                                            action:@selector(sidebarAction:) keyEquivalent:@""];
        item.target = NSApp;
        item.tag = i == 1 ? 72 : i == 2 ? 71 : 70;
        item.image = [NSImage imageWithSystemSymbolName:@[@"globe",@"terminal",@"cube"][i]
                               accessibilityDescription:nil];
    }
    [NSApp performSelector:@selector(showPaneMenu:) withObject:menu afterDelay:0];
}
static NSAlert *quitAlert;
void ply_confirm_quit(void) {
    quitAlert = [NSAlert new];
    quitAlert.messageText = @"Quit Ply?";
    quitAlert.informativeText = @"Running terminal jobs will stop and unsaved pane contents will be lost.";
    [quitAlert addButtonWithTitle:@"Quit"];
    [quitAlert addButtonWithTitle:@"Cancel"].keyEquivalent = @"\033";
    [quitAlert beginSheetModalForWindow:root().window completionHandler:^(NSModalResponse result) {
        quitAlert = nil;
        emit(result == NSAlertFirstButtonReturn ? 75 : 76, 0, 0);
    }];
}
void ply_cancel_test_quit(void) {
    [quitAlert.buttons.lastObject performClick:nil];
}
