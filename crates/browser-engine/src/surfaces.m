#import <MetalKit/MetalKit.h>

// The tile owns the surface, even while reparented to a detached window.
@interface RoamMetalTest : MTKView
@property(nonatomic, strong) id<MTLCommandQueue> queue;
@property(nonatomic, strong) NSTextField *field;
@property(nonatomic, strong) id<MTLCommandBuffer> frameCommand;
@end
@implementation RoamMetalTest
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

void *roam_test_surface(int pane) {
    id<MTLDevice> device = MTLCreateSystemDefaultDevice();
    if (!device) return NULL;
    RoamMetalTest *surface = [[RoamMetalTest alloc] initWithFrame:NSMakeRect(0,0,320,200) device:device];
    surface.queue = [device newCommandQueue];
    if (!surface.queue) return NULL;
    surface.paused = YES;
    surface.enableSetNeedsDisplay = YES;
    surface.field = [NSTextField textFieldWithString:@""];
    surface.field.placeholderString = @"Metal test · Type to check focus";
    [surface addSubview:surface.field];
    [(__bridge NSView *)roam_tile(pane) addSubview:surface];
    return (__bridge void *)surface;
}
void roam_surface_focus(void *handle) {
    if ([terminal(handle) isKindOfClass:RoamAgent.class]) {
        RoamAgent *a=(__bridge RoamAgent *)handle;
        if (![a.window.firstResponder isKindOfClass:NSView.class] || ![(NSView *)a.window.firstResponder isDescendantOf:a])
            [a.composer focusEditor];
        return;
    }
    if ([terminal(handle) isKindOfClass:RoamTerminal.class]) {
        RoamTerminal *t=terminal(handle);
        if (!t.search.currentEditor) [t.window makeFirstResponder:t];
        return;
    }
    RoamMetalTest *surface = (__bridge RoamMetalTest *)handle;
    if (!surface.field.currentEditor)
        [surface.window makeFirstResponder:surface.field];
}
bool roam_surface_dirty(void *handle) {
    if ([terminal(handle) isKindOfClass:RoamAgent.class]) return [((__bridge RoamAgent *)handle).model[@"running"] boolValue];
    if ([terminal(handle) isKindOfClass:RoamTerminal.class]) return roam_terminal_busy(handle);
    NSTextField *field = ((__bridge RoamMetalTest *)handle).field;
    return (field.currentEditor.string ?: field.stringValue).length > 0;
}
void roam_surface_clear(void *handle) {
    if ([terminal(handle) isKindOfClass:RoamAgent.class]) return;
    if ([terminal(handle) isKindOfClass:RoamTerminal.class]) return;
    NSTextField *field = ((__bridge RoamMetalTest *)handle).field;
    field.currentEditor.string = @"";
    field.stringValue = @"";
}
bool roam_surface_probe(void *handle, bool compose) {
    RoamMetalTest *surface = (__bridge RoamMetalTest *)handle;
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

// These commands also extend Chromium's menu without replacing its native
// editing, navigation, link or media actions. Labels have static lifetime.
typedef struct { int code; const char *title; const char *symbol; } PaneAction;
static const PaneAction paneActions[] = {
    {13, "Split Right", "rectangle.split.2x1"},
    {14, "Split Down", "rectangle.split.1x2"},
    {16, "Zoom Pane", "arrow.up.left.and.arrow.down.right"},
    {22, "Move Pane to New Tab", "macwindow.badge.plus"},
    {24, "Detach Pane", "macwindow.on.rectangle"},
    {15, "Close Pane", "xmark"}
};
static const PaneAction *paneActionAt(size_t index) {
    for (size_t i=0; i<sizeof(paneActions)/sizeof(*paneActions); i++) {
        const PaneAction *action = &paneActions[i];
        if ((action->code == 22 && !multiplePanes) || (action->code == 24 && !canDetach)) continue;
        if (!index--) return action;
    }
    return NULL;
}
const char *roam_pane_action(size_t index, int *code) {
    const PaneAction *action = paneActionAt(index);
    if (!action) return NULL;
    *code = action->code;
    return paneZoom && *code == 16 ? "Unzoom Pane" : action->title;
}
bool roam_detached(int pane) {
    for (NSWindow *window in NSApp.windows)
        if ([window.delegate isKindOfClass:RoamTile.class] && ((RoamTile *)window.delegate).pane == pane)
            return true;
    return false;
}
void roam_dispatch_pane(int pane, int code) { emit(132, pane, code); }
static void paneItem(NSMenu *menu, int pane, int code, NSString *title, NSString *icon) {
    NSMenuItem *item = [menu addItemWithTitle:title action:@selector(paneAction:) keyEquivalent:@""];
    item.target = NSApp;
    item.tag = code;
    item.representedObject = @(pane);
    item.image = [NSImage imageWithSystemSymbolName:icon accessibilityDescription:nil];
}
static void appendPaneActions(NSMenu *menu, int pane) {
    if (menu.numberOfItems) [menu addItem:NSMenuItem.separatorItem];
    if (roam_detached(pane)) {
        paneItem(menu,pane,90,@"Return to Workspace",@"rectangle.inset.filled");
        return;
    }
    int code;
    const char *label;
    for (size_t i=0; (label=roam_pane_action(i,&code)); i++) {
        NSString *icon = paneZoom && code==16 ? @"arrow.down.right.and.arrow.up.left" : @(paneActionAt(i)->symbol);
        paneItem(menu,pane,code,@(label),icon);
    }
}
static NSMenu *headerMenu(int pane, BOOL web, BOOL terminal, BOOL agent) {
    NSMenu *menu = [NSMenu new];
    if (agent) {
        paneItem(menu,pane,134,@"New Conversation",@"square.and.pencil");
        paneItem(menu,pane,135,@"Conversation History",@"clock");
    } else if (web) {
        paneItem(menu,pane,1,@"Open Location…",@"magnifyingglass");
        paneItem(menu,pane,21,@"Duplicate Pane",@"plus.square.on.square");
        paneItem(menu,pane,5,@"Developer Tools",@"chevron.left.forwardslash.chevron.right");
    } else if (terminal) {
        paneItem(menu,pane,111,@"Find in Terminal…",@"magnifyingglass");
        paneItem(menu,pane,112,@"Clear Terminal",@"eraser");
    }
    appendPaneActions(menu,pane);
    return menu;
}
static NSAlert *quitAlert;
void roam_confirm_quit(void) {
    quitAlert = [NSAlert new];
    quitAlert.messageText = @"Quit Roam?";
    quitAlert.informativeText = @"Active agent turns and terminal jobs will stop. Codex conversations can be reopened.";
    [quitAlert addButtonWithTitle:@"Quit"];
    [quitAlert addButtonWithTitle:@"Cancel"].keyEquivalent = @"\033";
    [quitAlert beginSheetModalForWindow:root().window completionHandler:^(NSModalResponse result) {
        quitAlert = nil;
        emit(result == NSAlertFirstButtonReturn ? 75 : 76, 0, 0);
    }];
}
void roam_cancel_test_quit(void) {
    [quitAlert.buttons.lastObject performClick:nil];
}
