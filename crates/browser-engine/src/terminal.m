#import <ghostty.h>
#import <libproc.h>
#import <UserNotifications/UserNotifications.h>

NSDictionary *roam_terminal_environment(void);
NSString *roam_terminal_config(void);
NSString *roam_terminal_scroll_speed(void);
NSString *roam_terminal_editor(void);
BOOL roam_terminal_web_external(void);
BOOL roam_terminal_notify(void);

static ghostty_app_t terminalApp;
static BOOL terminalReady;
static NSMutableDictionary<NSNumber *,NSString *> *terminalLinks;

@interface RoamTerminal : NSView <NSTextInputClient, NSSearchFieldDelegate>
@property ghostty_surface_t surface;
@property int pane;
@property double scrollSpeed, scrollPixels;
@property uint64_t scrollRow, scrollRevision;
@property CGFloat backingScale;
@property CGDirectDisplayID displayID;
@property BOOL passthrough, exited, interpreting;
@property NSInteger matches;
@property(copy) NSString *lastStatus;
@property BOOL clickedLink;
@property(atomic) uint64_t presented;
@property(copy) NSString *directory, *title, *marked, *committed, *lastCommand;
@property(strong) NSSearchField *search;
@property(strong) NSButton *escapeButton;
@property(strong) NSTrackingArea *tracking;
- (void)resizeTerminal;
- (void)run:(NSString *)action;
- (void)togglePass;
- (void)findText:(NSString *)text;
- (NSString *)contents;
@end

static RoamTerminal *terminal(void *p) { return (__bridge RoamTerminal *)p; }
static BOOL checkingTerminal(void) {
    return getenv("ROAM_CHECK_M10") && getenv("ROAM_CHECK_URL");
}
static NSPasteboard *terminalBoard(void) {
    if (!checkingTerminal()) return NSPasteboard.generalPasteboard;
    static NSPasteboard *isolated;
    if (!isolated) isolated=[NSPasteboard pasteboardWithUniqueName];
    return isolated;
}
static void terminalPresented(void *p,uint64_t token) { terminal(p).presented=token; }
static void terminalWake(__unused void *p) {
    dispatch_async(dispatch_get_main_queue(), ^{ if (terminalApp) ghostty_app_tick(terminalApp); });
}
static void terminalExit(void *p, bool alive) {
    RoamTerminal *t = terminal(p);
    if (!alive && !t.exited) {
        t.exited = YES;
        emit(128,t.pane,0);
    }
}
static bool terminalRead(void *p, __unused ghostty_clipboard_e kind, void *state) {
    NSString *s = [terminalBoard() stringForType:NSPasteboardTypeString];
    if (!s) return false;
    ghostty_surface_complete_clipboard_request(terminal(p).surface,s.UTF8String,state,false);
    return true;
}
static void terminalConfirm(void *p,const char *text,void *state,__unused ghostty_clipboard_request_e kind) {
    NSAlert *alert = [NSAlert new];
    alert.messageText = @"Allow this terminal to read your clipboard?";
    alert.informativeText = @"Pasted text may run commands in the shell.";
    [alert addButtonWithTitle:@"Cancel"];
    [alert addButtonWithTitle:@"Allow"];
    NSString *value = [NSString stringWithUTF8String:text];
    RoamTerminal *t = terminal(p);
    [alert beginSheetModalForWindow:t.window completionHandler:^(NSModalResponse result) {
        if (t.surface) ghostty_surface_complete_clipboard_request(t.surface,
            result==NSAlertSecondButtonReturn ? value.UTF8String : "",state,true);
    }];
}
static void terminalWrite(__unused void *p,__unused ghostty_clipboard_e kind,const ghostty_clipboard_content_s *data,size_t count,bool confirm) {
    if (confirm) return;
    for (size_t i=0;i<count;i++) {
        if (strcmp(data[i].mime,"text/plain") != 0) continue;
        NSString *s = [NSString stringWithUTF8String:data[i].data];
        if (s) {
            [terminalBoard() clearContents];
            [terminalBoard() setString:s forType:NSPasteboardTypeString];
        }
        break;
    }
}
static void terminalNotification(int status) {
    if (!roam_terminal_notify() || !NSBundle.mainBundle.bundleIdentifier) return;
    UNUserNotificationCenter *center = UNUserNotificationCenter.currentNotificationCenter;
    [center requestAuthorizationWithOptions:UNAuthorizationOptionAlert completionHandler:^(BOOL ok,__unused NSError *error) {
        if (!ok) return;
        UNMutableNotificationContent *body = [UNMutableNotificationContent new];
        body.title = @"Terminal command finished";
        body.body = [NSString stringWithFormat:@"Exit status %d",status];
        [center addNotificationRequest:[UNNotificationRequest requestWithIdentifier:NSUUID.UUID.UUIDString
            content:body trigger:nil] withCompletionHandler:nil];
    }];
}
static void openTerminalLink(RoamTerminal *t,NSString *value) {
    if (!value.length) return;
    t.clickedLink=YES;
    NSURL *url = [NSURL URLWithString:value];
    if ([@[@"http",@"https"] containsObject:url.scheme.lowercaseString] && url.host.length) {
        if (roam_terminal_web_external()) [NSWorkspace.sharedWorkspace openURL:url];
        else {
            if (!terminalLinks) terminalLinks = [NSMutableDictionary dictionary];
            terminalLinks[@(t.pane)] = value;
            emit(129,t.pane,0);
        }
        return;
    }
    if (url.scheme && (!url.isFileURL || (url.host.length && ![url.host isEqual:@"localhost"]))) return;
    NSString *path = url.isFileURL ? url.path : value.stringByExpandingTildeInPath;
    if (!path.isAbsolutePath) path = [t.directory stringByAppendingPathComponent:path];
    BOOL directory = NO;
    if (![NSFileManager.defaultManager fileExistsAtPath:path isDirectory:&directory]) return;
    url = [NSURL fileURLWithPath:path];
    NSString *editor = roam_terminal_editor();
    if (directory) [NSWorkspace.sharedWorkspace selectFile:nil inFileViewerRootedAtPath:path];
    else if (editor.length) [NSWorkspace.sharedWorkspace openURLs:@[url] withApplicationAtURL:
        [NSURL fileURLWithPath:editor] configuration:NSWorkspaceOpenConfiguration.configuration completionHandler:nil];
    else [NSWorkspace.sharedWorkspace activateFileViewerSelectingURLs:@[url]];
}
static bool terminalAction(__unused ghostty_app_t app,ghostty_target_s target,ghostty_action_s event) {
    if (target.tag != GHOSTTY_TARGET_SURFACE) return false;
    RoamTerminal *t = terminal(ghostty_surface_userdata(target.target.surface));
    switch(event.tag) {
        case GHOSTTY_ACTION_SEARCH_TOTAL:
            t.matches=event.action.search_total.total;
            t.search.toolTip=[NSString stringWithFormat:@"%ld matches",(long)t.matches];
            return true;
        case GHOSTTY_ACTION_RENDER: [t setNeedsDisplay:YES]; return true;
        case GHOSTTY_ACTION_SET_TITLE:
            if (event.action.set_title.title) t.title = [NSString stringWithUTF8String:event.action.set_title.title];
            emit(127,t.pane,0); return true;
        case GHOSTTY_ACTION_PWD:
            if (event.action.pwd.pwd) {
                NSString *path = [NSString stringWithUTF8String:event.action.pwd.pwd];
                BOOL dir = NO;
                if (path.isAbsolutePath && [NSFileManager.defaultManager fileExistsAtPath:path isDirectory:&dir] && dir)
                    t.directory = path;
            }
            emit(127,t.pane,0); return true;
        case GHOSTTY_ACTION_COMMAND_FINISHED:
            t.lastStatus=[NSString stringWithFormat:@"Exit %d",event.action.command_finished.exit_code];
            if (event.action.command_finished.duration >= 10000000000ULL)
                terminalNotification(event.action.command_finished.exit_code);
            return true;
        case GHOSTTY_ACTION_OPEN_URL: {
            NSString *url = [[NSString alloc] initWithBytes:event.action.open_url.url length:event.action.open_url.len encoding:NSUTF8StringEncoding];
            openTerminalLink(t,url);
            return true;
        }
        case GHOSTTY_ACTION_RING_BELL: NSBeep(); return true;
        case GHOSTTY_ACTION_SHOW_CHILD_EXITED: terminalExit((__bridge void *)t,false); return true;
        default: return false;
    }
}
static BOOL prepareTerminal(void) {
    if (!terminalReady) {
        NSString *resources = [NSBundle.mainBundle.resourcePath stringByAppendingPathComponent:@"ghostty"];
        setenv("GHOSTTY_RESOURCES_DIR",resources.fileSystemRepresentation,1);
        static char executable[] = "roam";
        static char *argv[] = { executable, NULL };
        if (ghostty_init(1,argv) != GHOSTTY_SUCCESS) return NO;
        terminalReady = YES;
    }
    ghostty_config_t config = ghostty_config_new();
    if (!config) return NO;
    NSString *options = [@"keybind = clear\nshell-integration = detect\nterm = xterm-256color\nclipboard-read = ask\nclipboard-write = deny\n" stringByAppendingString:roam_terminal_config()];
    ghostty_config_load_string(config,options.UTF8String,strlen(options.UTF8String),"/Roam/terminal");
    ghostty_config_finalize(config);
    if (checkingTerminal()) {
        for (uint32_t i=0;i<ghostty_config_diagnostics_count(config);i++)
            fprintf(stderr,"Terminal configuration: %s\n",ghostty_config_get_diagnostic(config,i).message);
    }
    if (!terminalApp) {
        static ghostty_runtime_config_s callbacks = {
            .wakeup_cb=terminalWake, .action_cb=terminalAction, .read_clipboard_cb=terminalRead,
            .confirm_read_clipboard_cb=terminalConfirm, .write_clipboard_cb=terminalWrite,
            .close_surface_cb=terminalExit
        };
        terminalApp = ghostty_app_new(&callbacks,config);
    } else ghostty_app_update_config_without_surface_propagation(terminalApp,config);
    ghostty_config_free(config);
    return terminalApp != NULL;
}
static ghostty_input_mods_e terminalMods(NSEvent *e) {
    NSUInteger f = e.modifierFlags;
    return (f & NSEventModifierFlagShift ? GHOSTTY_MODS_SHIFT : 0) |
           (f & NSEventModifierFlagControl ? GHOSTTY_MODS_CTRL : 0) |
           (f & NSEventModifierFlagOption ? GHOSTTY_MODS_ALT : 0) |
           (f & NSEventModifierFlagCommand ? GHOSTTY_MODS_SUPER : 0);
}
@implementation RoamTerminal
- (BOOL)acceptsFirstResponder { return YES; }
- (BOOL)isFlipped { return YES; }
- (BOOL)becomeFirstResponder {
    if (_surface) ghostty_surface_set_focus(_surface,true);
    return YES;
}
- (BOOL)resignFirstResponder {
    if (_surface) ghostty_surface_set_focus(_surface,false);
    return YES;
}
- (void)resizeTerminal {
    if (!_surface || !self.window) return;
    CGFloat scale = self.window.backingScaleFactor;
    if (_backingScale != scale) {
        _backingScale = scale;
        ghostty_surface_set_content_scale(_surface,scale,scale);
    }
    _scrollPixels = 0;
    ghostty_surface_set_size(_surface,MAX(1,round(NSWidth(self.bounds)*scale)),MAX(1,round(NSHeight(self.bounds)*scale)));
    [self updateDisplay];
    ghostty_surface_refresh(_surface);
}
- (void)viewDidChangeBackingProperties { [self resizeTerminal]; }
- (void)updateDisplay {
    CGDirectDisplayID display = [self.window.screen.deviceDescription[@"NSScreenNumber"] unsignedIntValue];
    if (_surface && display && display != _displayID) {
        _displayID = display;
        ghostty_surface_set_display_id(_surface,display);
    }
}
- (void)viewDidMoveToWindow {
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    [center removeObserver:self name:NSWindowDidChangeScreenNotification object:nil];
    if (self.window)
        [center addObserver:self selector:@selector(screenChanged:) name:NSWindowDidChangeScreenNotification object:self.window];
    [self resizeTerminal];
}
- (void)screenChanged:(NSNotification *)note { [self updateDisplay]; }
- (void)setFrameSize:(NSSize)size {
    [super setFrameSize:size];
    [self resizeTerminal];
    [self layoutFind];
    _escapeButton.frame = NSMakeRect(8,8,180,28);
}
- (void)layoutFind {
    if (!_search) return;
    CGFloat inset = paneZoom && self.window == root().window ? 56 : 10;
    CGFloat right = MAX(11, NSWidth(self.bounds) - inset);
    CGFloat width = MIN(246, right - 10);
    _search.frame = NSMakeRect(right-width, 10, width, 26);
}
- (void)updateTrackingAreas {
    [super updateTrackingAreas];
    if (_tracking) [self removeTrackingArea:_tracking];
    _tracking = [[NSTrackingArea alloc] initWithRect:NSZeroRect options:NSTrackingInVisibleRect|NSTrackingActiveInKeyWindow|NSTrackingMouseMoved owner:self userInfo:nil];
    [self addTrackingArea:_tracking];
}
- (void)mouseMoved:(NSEvent *)e {
    NSPoint pos = [self convertPoint:e.locationInWindow fromView:nil];
    if (!_surface) return;
    if (_scrollPixels && [self hasCurrentScrollOffset])
        pos.y += _scrollPixels / _backingScale;
    ghostty_surface_mouse_pos(_surface,pos.x,pos.y,terminalMods(e));
}
- (void)mouseDown:(NSEvent *)e {
    [self.window makeFirstResponder:self];
    [self mouseMoved:e];
    if (_surface) ghostty_surface_mouse_button(_surface,GHOSTTY_MOUSE_PRESS,GHOSTTY_MOUSE_LEFT,terminalMods(e));
}
- (void)mouseDragged:(NSEvent *)e { [self mouseMoved:e]; }
- (void)mouseUp:(NSEvent *)e {
    [self mouseMoved:e];
    if (!_surface) return;
    self.clickedLink=NO;
    ghostty_surface_mouse_button(_surface,GHOSTTY_MOUSE_RELEASE,GHOSTTY_MOUSE_LEFT,terminalMods(e));
    if (!_clickedLink && terminalMods(e)==GHOSTTY_MODS_SUPER && !ghostty_surface_has_selection(_surface)) {
        ghostty_text_s word;
        if (ghostty_surface_quicklook_word(_surface,&word)) {
            NSString *s=[[NSString alloc] initWithBytes:word.text length:word.text_len encoding:NSUTF8StringEncoding];
            ghostty_surface_free_text(_surface,&word);
            if ([s containsString:@"/"] || [s containsString:@"."]) openTerminalLink(self,s);
        }
    }
}
- (void)rightMouseDown:(NSEvent *)e {
    [self mouseMoved:e];
    if (_surface && ghostty_surface_mouse_captured(_surface))
        ghostty_surface_mouse_button(_surface,GHOSTTY_MOUSE_PRESS,GHOSTTY_MOUSE_RIGHT,terminalMods(e));
    else {
        NSMenu *menu = [NSMenu new];
        menu.autoenablesItems = NO;
        SEL actions[] = {@selector(copy:), @selector(paste:), @selector(selectAll:)};
        for (NSString *label in @[@"Copy",@"Paste",@"Select All"]) {
            SEL action = actions[menu.numberOfItems];
            NSMenuItem *item = [menu addItemWithTitle:label action:action keyEquivalent:@""];
            item.target = self;
            if (action == @selector(copy:)) item.enabled = _surface && ghostty_surface_has_selection(_surface);
        }
        [menu addItem:NSMenuItem.separatorItem];
        paneItem(menu,_pane,111,@"Find in Terminal…",@"magnifyingglass");
        paneItem(menu,_pane,112,@"Clear Terminal",@"eraser");
        paneItem(menu,_pane,133,@"Open Agent Here",@"sparkles");
        NSMenuItem *shell = [menu addItemWithTitle:@"Shell" action:nil keyEquivalent:@""];
        shell.submenu = [self directoryMenu];
        appendPaneActions(menu,_pane);
        [NSMenu popUpContextMenu:menu withEvent:e forView:self];
    }
}
- (void)rightMouseUp:(NSEvent *)e {
    if (_surface && ghostty_surface_mouse_captured(_surface))
        ghostty_surface_mouse_button(_surface,GHOSTTY_MOUSE_RELEASE,GHOSTTY_MOUSE_RIGHT,terminalMods(e));
}
// Ghostty's normal wheel path accumulates a whole cell before changing the
// viewport. On the primary screen, keep the fractional part in backing pixels.
- (BOOL)hasCurrentScrollOffset {
    ghostty_surface_scrollbar_s bar;
    if (!ghostty_surface_scrollbar(_surface,&bar) || bar.offset != _scrollRow ||
        bar.row_space_revision != _scrollRevision)
        _scrollPixels = 0;
    return _scrollPixels != 0;
}
- (BOOL)scrollHistory:(CGFloat)points {
    ghostty_surface_scrollbar_s bar;
    if (!ghostty_surface_scrollbar(_surface,&bar) || bar.total <= bar.len) return NO;
    double height = ghostty_surface_size(_surface).cell_height_px;
    if (!height) return NO;
    if (bar.offset != _scrollRow || bar.row_space_revision != _scrollRevision)
        _scrollPixels = 0;
    double end = (bar.total - bar.len) * height;
    double current = bar.offset * height + _scrollPixels;
    double next = fmin(end, fmax(0, current - points * _backingScale * _scrollSpeed));
    if (next == current) return YES;
    uint64_t row = (uint64_t)floor(next / height);
    double pixels = next - row * height;
    // Concurrent output or reflow may invalidate the sampled row space.
    // In that case let Ghostty handle this event against its current grid.
    if (!ghostty_surface_scroll_to_row_pixel_if_revision(_surface,row,pixels,
                                                         bar.row_space_revision,&bar))
        return NO;
    _scrollPixels = pixels;
    _scrollRow = bar.offset;
    _scrollRevision = bar.row_space_revision;
    return YES;
}
- (void)scrollWheel:(NSEvent *)e {
    if (!_surface) return;
    BOOL precise = e.hasPreciseScrollingDeltas;
    if (precise && e.scrollingDeltaY && !ghostty_surface_mouse_captured(_surface) &&
        !ghostty_surface_is_alternate_screen(_surface) && [self scrollHistory:e.scrollingDeltaY])
        return;
    // TUIs own wheel events. Preserve the native momentum phase for them.
    ghostty_input_mouse_momentum_e phase = GHOSTTY_MOUSE_MOMENTUM_NONE;
    switch (e.momentumPhase) {
        case NSEventPhaseBegan: phase = GHOSTTY_MOUSE_MOMENTUM_BEGAN; break;
        case NSEventPhaseChanged: phase = GHOSTTY_MOUSE_MOMENTUM_CHANGED; break;
        case NSEventPhaseEnded: phase = GHOSTTY_MOUSE_MOMENTUM_ENDED; break;
        case NSEventPhaseCancelled: phase = GHOSTTY_MOUSE_MOMENTUM_CANCELLED; break;
        case NSEventPhaseStationary: phase = GHOSTTY_MOUSE_MOMENTUM_STATIONARY; break;
        case NSEventPhaseMayBegin: phase = GHOSTTY_MOUSE_MOMENTUM_MAY_BEGIN; break;
        default: break;
    }
    CGFloat scale = precise ? _backingScale : 1;
    ghostty_surface_mouse_scroll(_surface,e.scrollingDeltaX*scale,e.scrollingDeltaY*scale,
                                 (phase << 1) | precise);
}
- (void)run:(NSString *)action {
    if (_surface) ghostty_surface_binding_action(_surface,action.UTF8String,strlen(action.UTF8String));
}
- (void)copy:(id)sender { [self run:@"copy_to_clipboard"]; }
- (void)paste:(id)sender { [self run:@"paste_from_clipboard"]; }
- (void)selectAll:(id)sender { [self run:@"select_all"]; }
- (void)togglePass {
    _passthrough = !_passthrough;
    if (!_escapeButton) {
        self.escapeButton = [NSButton buttonWithTitle:@"Exit Passthrough  ⌃⇧Esc" target:self action:@selector(togglePass)];
        _escapeButton.frame = NSMakeRect(8,8,180,28);
        [self addSubview:_escapeButton];
    }
    _escapeButton.hidden = !_passthrough;
    [self.window makeFirstResponder:self];
}
- (void)keyDown:(NSEvent *)e {
    if (!_surface) return;
    ghostty_input_mods_e mods = terminalMods(e);
    if (!_passthrough && mods==GHOSTTY_MODS_SUPER) {
        if (e.keyCode==8 && ghostty_surface_has_selection(_surface)) { [self copy:nil]; return; }
        if (e.keyCode==9) { [self paste:nil]; return; }
        if (e.keyCode==0) { [self selectAll:nil]; return; }
        if (e.keyCode==3) { [self findText:@""]; return; }
    }
    if (e.keyCode==36 && !self.hasMarkedText) {
        ghostty_surface_prompt_input_s input;
        if (ghostty_surface_prompt_input(_surface,&input) && input.length &&
            ghostty_surface_select_prompt_input(_surface,0,input.length)) {
            ghostty_text_s value;
            if (ghostty_surface_read_selection(_surface,&value)) {
                self.lastCommand = [[NSString alloc] initWithBytes:value.text length:value.text_len encoding:NSUTF8StringEncoding];
                ghostty_surface_free_text(_surface,&value);
            }
            ghostty_surface_clear_selection(_surface);
        }
    }
    BOOL composing = self.hasMarkedText;
    self.committed = nil;
    self.interpreting=YES;
    if (!(mods & (GHOSTTY_MODS_CTRL|GHOSTTY_MODS_SUPER))) [self interpretKeyEvents:@[e]];
    self.interpreting=NO;
    if (self.hasMarkedText) return;
    if (composing) {
        if (_committed) ghostty_surface_text_input(_surface,_committed.UTF8String,strlen(_committed.UTF8String));
        return;
    }
    NSString *text = _committed ?: e.characters;
    unichar c = text.length ? [text characterAtIndex:0] : 0;
    NSString *base = [e charactersByApplyingModifiers:0];
    ghostty_input_key_s key = {.action=e.isARepeat?GHOSTTY_ACTION_REPEAT:GHOSTTY_ACTION_PRESS,
        .keycode=e.keyCode,.mods=mods,.consumed_mods=mods&GHOSTTY_MODS_SHIFT,
        .text=(c>=32 && c!=127 && !(c>=0xf700 && c<=0xf8ff)) ? text.UTF8String : NULL,
        .unshifted_codepoint=base.length ? [base characterAtIndex:0] : 0};
    ghostty_surface_key(_surface,key);
}
- (void)keyUp:(NSEvent *)e {
    if (_surface) ghostty_surface_key(_surface,(ghostty_input_key_s){.action=GHOSTTY_ACTION_RELEASE,.keycode=e.keyCode,.mods=terminalMods(e)});
}
- (BOOL)hasMarkedText { return _marked.length>0; }
- (NSRange)markedRange { return self.hasMarkedText ? NSMakeRange(0,_marked.length) : NSMakeRange(NSNotFound,0); }
- (NSRange)selectedRange { return NSMakeRange(NSNotFound,0); }
- (NSArray *)validAttributesForMarkedText { return @[]; }
- (void)doCommandBySelector:(SEL)selector {}
- (void)unmarkText { self.marked = nil; if (_surface) ghostty_surface_preedit(_surface,NULL,0); }
- (void)setMarkedText:(id)value selectedRange:(NSRange)sel replacementRange:(NSRange)range {
    self.marked = [value isKindOfClass:NSString.class] ? value : [value string];
    if (_surface) ghostty_surface_preedit(_surface,_marked.UTF8String,strlen(_marked.UTF8String));
}
- (void)insertText:(id)value replacementRange:(NSRange)range {
    [self unmarkText];
    self.committed = [value isKindOfClass:NSString.class] ? value : [value string];
    if (!_interpreting && _surface && _committed.length)
        ghostty_surface_text_input(_surface,_committed.UTF8String,strlen(_committed.UTF8String));
}
- (NSUInteger)characterIndexForPoint:(NSPoint)point { return NSNotFound; }
- (NSAttributedString *)attributedSubstringForProposedRange:(NSRange)range actualRange:(NSRangePointer)actual { return nil; }
- (NSRect)firstRectForCharacterRange:(NSRange)range actualRange:(NSRangePointer)actual {
    double x=0,y=0,w=0,h=0;
    if (_surface) ghostty_surface_ime_point(_surface,&x,&y,&w,&h);
    return [self.window convertRectToScreen:[self convertRect:NSMakeRect(x,y,w,h) toView:nil]];
}
- (void)findText:(NSString *)text {
    if (!_search) {
        self.search = [NSSearchField new];
        _search.delegate = self;
        _search.placeholderString = @"Find in Terminal";
        [_search setAccessibilityLabel:@"Find in Terminal"];
        [self addSubview:_search];
        [self layoutFind];
    }
    _search.hidden = NO;
    _search.stringValue = text;
    [self.window makeFirstResponder:_search];
    [self run:[@"search:" stringByAppendingString:text]];
}
- (void)controlTextDidChange:(NSNotification *)note {
    [self run:[@"search:" stringByAppendingString:_search.stringValue]];
}
- (BOOL)control:(NSControl *)control textView:(NSTextView *)view doCommandBySelector:(SEL)command {
    if (command==@selector(cancelOperation:)) {
        [self run:@"end_search"];
        _search.hidden=YES;
        [self.window makeFirstResponder:self];
        return YES;
    }
    if (command==@selector(insertNewline:)) {
        [self run:NSApp.currentEvent.modifierFlags & NSEventModifierFlagShift ? @"navigate_search:previous":@"navigate_search:next"];
        return YES;
    }
    return NO;
}
- (NSString *)contents {
    ghostty_text_s result = {0};
    ghostty_selection_s range = {
        .top_left = {GHOSTTY_POINT_SCREEN,GHOSTTY_POINT_COORD_TOP_LEFT,0,0},
        .bottom_right = {GHOSTTY_POINT_SCREEN,GHOSTTY_POINT_COORD_BOTTOM_RIGHT,0,0}
    };
    if (!_surface || !ghostty_surface_read_text(_surface,range,&result)) return @"";
    NSString *s = [[NSString alloc] initWithBytes:result.text length:result.text_len encoding:NSUTF8StringEncoding];
    ghostty_surface_free_text(_surface,&result);
    return s ?: @"";
}
- (NSMenu *)directoryMenu {
    NSMenu *menu = [NSMenu new];
    for (NSString *label in @[_directory,@"Show in Finder",@"Copy Path",@"Previous Prompt",@"Select Last Output",@"Copy Last Command",@"Toggle Passthrough"]) {
        NSMenuItem *item = [menu addItemWithTitle:label action:menu.numberOfItems ? @selector(directoryAction:):NULL keyEquivalent:@""];
        item.tag = menu.numberOfItems-1;
        item.target = self;
    }
    if (_surface) {
        char name[PROC_PIDPATHINFO_MAXSIZE]={0};
        pid_t pid = (pid_t)ghostty_surface_foreground_pid(_surface);
        if (pid>0 && proc_name(pid,name,sizeof(name))>0) {
            [menu addItem:NSMenuItem.separatorItem];
            NSString *status = [NSString stringWithFormat:@"%s  ·  PID %d",name,pid];
            if (_lastStatus) status=[status stringByAppendingFormat:@"  ·  %@",_lastStatus];
            [menu addItemWithTitle:status action:nil keyEquivalent:@""];
        }
    }
    return menu;
}
- (void)showDirectory {
    [[self directoryMenu] popUpMenuPositioningItem:nil atLocation:NSEvent.mouseLocation inView:nil];
}
- (void)directoryAction:(NSMenuItem *)item {
    switch (item.tag) {
        case 1: [NSWorkspace.sharedWorkspace openURL:[NSURL fileURLWithPath:_directory]]; break;
        case 2: [terminalBoard() clearContents];
            [terminalBoard() setString:_directory forType:NSPasteboardTypeString]; break;
        case 3: [self run:@"jump_to_prompt:-1"]; break;
        case 4: [self selectOutput]; break;
        case 5: [self copyLast]; break;
        case 6: [self togglePass]; break;
    }
}
- (void)copyLast {
    if (!_lastCommand.length) { NSBeep(); return; }
    [terminalBoard() clearContents];
    [terminalBoard() setString:_lastCommand forType:NSPasteboardTypeString];
}
- (void)selectOutput {
    if (!_surface || !_lastCommand.length) return;
    NSArray *rows = [self.contents componentsSeparatedByString:@"\n"];
    NSInteger last = rows.count-1;
    while(last>0 && ![rows[last] length]) last--;
    for (NSInteger i=last-1; i>=0; i--) {
        if ([rows[i] containsString:_lastCommand]) {
            if (i+1<last) ghostty_surface_select_screen_rows(_surface,(uint32_t)i+1,(uint32_t)last-1);
            return;
        }
    }
}
@end

static NSMapTable<NSNumber *, RoamTerminal *> *terminalViews;
void *roam_new_terminal(int pane,void *parent) {
    if (!prepareTerminal()) return NULL;
    RoamTerminal *t = [[RoamTerminal alloc] initWithFrame:NSMakeRect(0,0,640,400)];
    t.pane = pane;
    if (!terminalViews) terminalViews = [NSMapTable strongToWeakObjectsMapTable];
    [terminalViews setObject:t forKey:@(pane)];
    t.scrollSpeed = roam_terminal_scroll_speed().doubleValue;
    t.directory = parent && [terminal(parent) isKindOfClass:RoamTerminal.class] ? terminal(parent).directory : NSHomeDirectory();
    if (![NSFileManager.defaultManager fileExistsAtPath:t.directory]) t.directory=NSHomeDirectory();
    RoamTile *tile = (__bridge RoamTile *)roam_tile(pane);
    [tile addSubview:t];
    ghostty_surface_config_s c = ghostty_surface_config_new();
    c.platform_tag=GHOSTTY_PLATFORM_MACOS;
    c.platform.macos.nsview=(__bridge void *)t;
    c.userdata=(__bridge void *)t;
    c.scale_factor=t.window.backingScaleFactor;
    c.working_directory=t.directory.fileSystemRepresentation;
    __attribute__((objc_precise_lifetime)) NSDictionary *env = roam_terminal_environment();
    __attribute__((objc_precise_lifetime)) NSMutableData *storage = [NSMutableData dataWithLength:env.count*sizeof(ghostty_env_var_s)];
    c.env_vars = storage.mutableBytes;
    for (NSString *key in env) {
        c.env_vars[c.env_var_count++] = (ghostty_env_var_s){key.UTF8String,[env[key] UTF8String]};
    }
    t.surface = ghostty_surface_new(terminalApp,&c);

    if (!t.surface) { [tile removeFromSuperview]; return NULL; }
    if (checkingTerminal()) {
        ghostty_surface_set_render_presented_callback(t.surface,terminalPresented,(__bridge void *)t);
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW,300*NSEC_PER_MSEC),dispatch_get_main_queue(),^{
            if (t.surface) ghostty_surface_request_render_with_token(t.surface,1);
        });
    }
    ghostty_app_set_focus(terminalApp,true);
    [t resizeTerminal];
    return (__bridge void *)t;
}
void roam_terminal_shutdown(void) {
    if (terminalApp && checkingTerminal()) [terminalBoard() releaseGlobally];
    if (terminalApp) { ghostty_app_free(terminalApp); terminalApp=NULL; }
}
void roam_terminal_dispose(void *p) {
    RoamTerminal *t=terminal(p);
    if (![t isKindOfClass:RoamTerminal.class] || !t.surface) return;
    [terminalLinks removeObjectForKey:@(t.pane)];
    ghostty_surface_free(t.surface);
    t.surface=NULL;
}
bool roam_terminal_busy(void *p) {
    RoamTerminal *t=terminal(p);
    if (![t isKindOfClass:RoamTerminal.class] || !t.surface || t.exited) return false;
    if (!ghostty_surface_needs_confirm_quit(t.surface)) return false;
    // Without prompt markers, a shell itself may be the foreground process.
    char name[256]={0};
    pid_t pid=(pid_t)ghostty_surface_foreground_pid(t.surface);
    if (pid>0 && proc_name(pid,name,sizeof(name))>0 &&
        [@[@"sh",@"bash",@"zsh",@"fish"] containsObject:[NSString stringWithUTF8String:name]]) {
        return NO;
    }
    return true;
}
// The isolated M10 shell seeds scrollback. A one-point gesture must move
// less than a row, and its inverse must land exactly at the live prompt.
static BOOL checkTerminalScroll(RoamTerminal *t) {
    ghostty_surface_scrollbar_s bar;
    if (!ghostty_surface_scrollbar(t.surface,&bar) || !bar.offset) return NO;
    uint64_t bottom = bar.offset;
    double height = ghostty_surface_size(t.surface).cell_height_px;
    double delta = t.backingScale * t.scrollSpeed;
    return [t scrollHistory:1] && t.scrollRow == bottom - 1 &&
           fabs(t.scrollPixels - (height - delta)) < 0.01 &&
           [t scrollHistory:-1] && t.scrollRow == bottom && t.scrollPixels == 0 &&
           [t scrollHistory:1e6] && !t.scrollRow && !t.scrollPixels &&
           [t scrollHistory:-1e6] && t.scrollRow == bottom && !t.scrollPixels;
}
const char *roam_terminal_value(void *p,int code) {
    RoamTerminal *t=terminal(p);
    if (![t isKindOfClass:RoamTerminal.class]) return NULL;
    if (checkingTerminal() && code==4) {
        ghostty_surface_size_s size=ghostty_surface_size(t.surface);
        BOOL fits = size.width_px == round(t.frame.size.width*t.window.backingScaleFactor) && size.height_px == round(t.frame.size.height*t.window.backingScaleFactor);
        NSLog(@"M10 presentation %llu size %d,%d frame %@ focus %@ layer %@",t.presented,size.width_px,size.height_px,NSStringFromRect(t.frame),t.window.firstResponder.class,t.layer.class);
        return (t.presented && fits && t.window.firstResponder==t && checkTerminalScroll(t)) ? "ready" : "pending";
    }
    if (checkingTerminal() && code==9)
        return @(ghostty_surface_size(t.surface).cell_height_px).stringValue.UTF8String;
    if (checkingTerminal() && code==5) return [terminalBoard() stringForType:NSPasteboardTypeString].UTF8String;
    if (checkingTerminal() && code==6) return t.matches>0 ? "found":"missing";
    if (checkingTerminal() && code==7) return t.lastCommand.UTF8String;
    if (code==1) return terminalLinks[@(t.pane)].UTF8String;
    if (code==2) return t.contents.UTF8String;
    if (code==3) return t.directory.UTF8String;
    if (code==8) {
        char name[256]={0};
        pid_t pid=(pid_t)ghostty_surface_foreground_pid(t.surface);
        if (pid>0 && proc_name(pid,name,sizeof(name))>0) return [NSString stringWithUTF8String:name].UTF8String;
        return "Terminal";
    }
    return (t.title.length ? t.title : t.directory.lastPathComponent).UTF8String;
}
void roam_terminal_action(void *p,int code,const char *query) {
    RoamTerminal *t=terminal(p);
    if (![t isKindOfClass:RoamTerminal.class] || !t.surface) return;
    if (checkingTerminal()) {
        if (code==202) {
            NSRange none=NSMakeRange(NSNotFound,0);
            [t setMarkedText:@"に" selectedRange:NSMakeRange(1,0) replacementRange:none];
            if (t.hasMarkedText) [t insertText:@"echo 日本" replacementRange:none];
        }
        if (code==203) {
            [t keyDown:[NSEvent keyEventWithType:NSEventTypeKeyDown location:NSZeroPoint modifierFlags:0
                timestamp:0 windowNumber:t.window.windowNumber context:nil characters:@"\r" charactersIgnoringModifiers:@"\r" isARepeat:NO keyCode:36]];
        }
        if (code==204) {
            [t selectAll:nil];
            [t copy:nil];
            ghostty_surface_clear_selection(t.surface);
        }
        if (code==205) openTerminalLink(t,[NSString stringWithUTF8String:query]);
        if (code==200) {
            ghostty_surface_text_input(t.surface,query,strlen(query));
            ghostty_surface_key(t.surface,(ghostty_input_key_s){.action=GHOSTTY_ACTION_PRESS,.keycode=36});
        }
        if (code==201 && root().window.attachedSheet)
            [root().window endSheet:root().window.attachedSheet returnCode:NSAlertFirstButtonReturn];
    }
    switch(code){
        case 77: [t run:@"increase_font_size:1"]; break;
        case 78: [t run:@"decrease_font_size:1"]; break;
        case 79: [t run:@"reset_font_size"]; break;
        case 111: [t findText:[NSString stringWithUTF8String:query]]; break;
        case 112: [t run:@"clear_screen"]; break;
        case 113: [t performSelector:@selector(showDirectory) withObject:nil afterDelay:0]; break;
        case 114: [t togglePass]; break;
        case 115: [t run:@"jump_to_prompt:-1"]; break;
        case 116: [t selectOutput]; break;
        case 117: [t copyLast]; break;
    }
}
void roam_confirm_job(int pane,bool tab) {
    NSAlert *alert=[NSAlert new];
    alert.messageText=tab ? @"Close this tab and stop its jobs?" : @"Stop the running task?";
    alert.informativeText=@"Closing stops active agent turns and foreground jobs.";
    [alert addButtonWithTitle:@"Cancel"];
    [alert addButtonWithTitle:@"Stop and Close"];
    [alert beginSheetModalForWindow:root().window completionHandler:^(NSModalResponse result){
        if (result==NSAlertSecondButtonReturn) emit(tab?131:130,pane,0);
    }];
}
