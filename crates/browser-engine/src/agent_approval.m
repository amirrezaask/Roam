// Native, conversation-scoped approval controls. Included by macos.m on the main thread.
// A request is only answered by an explicit button action. The caller revalidates the ID.

static NSString *roamApprovalString(id value) {
    return [value isKindOfClass:NSString.class] ? value : nil;
}
static NSDictionary *roamApprovalDict(id value) {
    return [value isKindOfClass:NSDictionary.class] ? value : @{};
}
static NSArray *roamApprovalArray(id value) {
    return [value isKindOfClass:NSArray.class] ? value : @[];
}
static NSString *roamApprovalJSON(id value) {
    if (!value || ![NSJSONSerialization isValidJSONObject:value]) return [value description] ?: @"";
    NSData *data = [NSJSONSerialization dataWithJSONObject:value
        options:NSJSONWritingPrettyPrinted | NSJSONWritingSortedKeys error:nil];
    return data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : @"";
}
static NSString *roamApprovalID(id value) {
    return [NSString stringWithFormat:@"%@:%@", [value isKindOfClass:NSString.class] ? @"s" : @"n", value];
}
static NSString *roamApprovalField(NSString *kind, NSString *name) {
    return [NSString stringWithFormat:@"%@: %@", kind, name];
}

@interface RoamApprovalDocument : NSView
@end
@implementation RoamApprovalDocument
- (BOOL)isFlipped { return YES; }
@end

// The reply uses an AppKit field editor inside a surface shared with the actions.
@interface RoamApprovalReplySurface : NSView
@property(nonatomic) BOOL editing;
@end
@implementation RoamApprovalReplySurface
- (BOOL)isFlipped { return YES; }
- (void)setEditing:(BOOL)editing {
    _editing = editing;
    [self setNeedsDisplay:YES];
}
- (void)drawRect:(NSRect)dirty {
    NSBezierPath *path = [NSBezierPath bezierPathWithRoundedRect:NSInsetRect(self.bounds, .75, .75)
        xRadius:17 yRadius:17];
    NSColor *border = self.editing ? NSColor.controlAccentColor : NSColor.separatorColor;
    [[border colorWithAlphaComponent:self.editing ? .9 : .14] setStroke];
    path.lineWidth = self.editing ? 1.5 : 1;
    [path stroke];
}
@end

@interface RoamApprovalAction : RoamAgentButton
@property(nonatomic) BOOL pill;
@property(nonatomic) BOOL primary;
@end
@implementation RoamApprovalAction
- (void)drawRect:(NSRect)dirty {
    if (!self.pill) { [super drawRect:dirty]; return; }
    NSRect rect = NSInsetRect(self.bounds, 1, 1);
    NSBezierPath *path = [NSBezierPath bezierPathWithRoundedRect:rect
        xRadius:NSHeight(rect) / 2 yRadius:NSHeight(rect) / 2];
    NSColor *ink = NSColor.labelColor;
    if (self.primary) {
        NSColor *fill = self.enabled ? NSColor.labelColor : NSColor.secondaryLabelColor;
        if (self.enabled) fill=[NSColor.labelColor colorWithAlphaComponent:self.highlighted ? .65 : self.hovered ? .82 : 1];
        [fill setFill];
        [path fill];
        ink = NSColor.windowBackgroundColor;
    } else {
        if ((self.highlighted || self.hovered) && self.enabled) {
            [[NSColor.labelColor colorWithAlphaComponent:self.highlighted ? .16 : .085] setFill];
            [path fill];
        }
        [NSColor.separatorColor setStroke];
        path.lineWidth = 1;
        [path stroke];
    }
    NSFont *font = self.font ?: roamFont(14, NSFontWeightMedium);
    NSDictionary *attributes = @{ NSFontAttributeName:font, NSForegroundColorAttributeName:ink };
    NSSize size = [self.title sizeWithAttributes:attributes];
    [self.title drawAtPoint:NSMakePoint(NSMidX(rect) - size.width / 2, NSMidY(rect) - size.height / 2)
            withAttributes:attributes];
}
@end

@interface RoamAgentApproval : NSView <NSTextFieldDelegate>
@property(copy) void (^submit)(NSDictionary *event);
@property(copy) void (^relayout)(void);
+ (BOOL)exerciseQuestionControls;
- (void)apply:(NSDictionary *)model;
- (CGFloat)preferredHeight;
@end

@implementation RoamAgentApproval {
    NSString *_key;
    NSArray *_requests;
    NSUInteger _index;
    NSMutableDictionary *_drafts;
    NSMutableArray *_rows;
    NSMutableDictionary *_fields;
    NSDictionary *_request;
    NSScrollView *_scroll;
    RoamApprovalDocument *_document;
    NSTextField *_title;
    NSImageView *_icon;
    NSImageView *_pencil;
    NSButton *_close, *_dictate;
    RoamApprovalReplySurface *_replySurface;
    NSTextField *_replyField, *_dictationField;
    NSView *_initialQuestionFocus;
    NSSegmentedControl *_pages;
    NSButton *_deny, *_allow, *_secondary;
    CGFloat _bodyHeight, _width;
    BOOL _rebuilding, _inlineReply;
}

// Used by the isolated native fixture. The window stays off screen and submissions
// are captured locally, so the probe never answers a real agent request.
+ (BOOL)exerciseQuestionControls {
    NSWindow *window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 640, 480)
        styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO];
    window.releasedWhenClosed = NO;
    RoamAgentApproval *view = [[self alloc] initWithFrame:NSMakeRect(0, 0, 640, 400)];
    window.contentView = view;
    NSMutableArray *events = [NSMutableArray array];
    view.submit = ^(NSDictionary *event) { [events addObject:event]; };
    NSDictionary *free = @{@"id":@"free", @"method":@"item/tool/requestUserInput",
        @"params":@{@"questions":@[@{@"id":@"text", @"question":@"What should change?"}]}};
    NSDictionary *multiple = @{@"id":@"multiple", @"method":@"item/tool/requestUserInput",
        @"params":@{@"questions":@[
            @{@"id":@"choice", @"question":@"Choose", @"isOther":@YES,
              @"options":@[@{@"label":@"First"}, @{@"label":@"Second"}]},
            @{@"id":@"detail", @"question":@"Explain"}]}};
    NSDictionary *approval = @{@"id":@"approval", @"method":@"item/commandExecution/requestApproval",
        @"params":@{@"command":@"echo test"}};
    NSDictionary *skip = @{@"id":@"skip", @"method":@"item/tool/requestUserInput",
        @"params":@{@"questions":@[@{@"id":@"skip", @"question":@"Skip this?"}]}};
    [view apply:@{@"key":@"fixture", @"requests":@[free, multiple, approval, skip]}];
    // Momentary controls expose selection only during a physical click.
    view->_pages.trackingMode = NSSegmentSwitchTrackingSelectOne;
    BOOL ok = view->_inlineReply && !view->_dictate.hidden && !view->_deny.hidden &&
        !view->_allow.enabled && [window makeFirstResponder:view->_replyField] &&
        [view->_replyField currentEditor] != nil;
    NSTextField *field = view->_replyField;
    field.stringValue = @"A free reply";
    [view controlTextDidChange:[NSNotification notificationWithName:NSControlTextDidChangeNotification object:field]];
    ok = ok && view->_allow.enabled;
    [view control:field textView:(NSTextView *)field.currentEditor doCommandBySelector:@selector(insertNewline:)];
    ok = ok && events.count == 1 && [events[0][@"result"][@"answers"][@"text"][@"answers"] isEqual:@[@"A free reply"]];
    [view->_pages setSelectedSegment:1];
    [view page:view->_pages];
    ok = ok && !view->_inlineReply && !view->_allow.enabled && !view->_dictate.hidden;
    NSPopUpButton *choice = view->_fields[@"question: choice"][@"view"];
    [choice selectItemAtIndex:3];
    [view choice:choice];
    NSTextField *other = view->_fields[@"other: choice"][@"view"];
    ok = ok && [other isKindOfClass:NSTextField.class] && !view->_allow.enabled;
    other.stringValue = @"Custom";
    [view controlTextDidChange:[NSNotification notificationWithName:NSControlTextDidChangeNotification object:other]];
    choice = view->_fields[@"question: choice"][@"view"];
    [choice selectItemAtIndex:1];
    [view choice:choice];
    NSTextField *detail = view->_fields[@"question: detail"][@"view"];
    detail.stringValue = @"More detail";
    [view controlTextDidChange:[NSNotification notificationWithName:NSControlTextDidChangeNotification object:detail]];
    ok = ok && view->_allow.enabled;
    [view allow:view->_allow];
    ok = ok && events.count == 2 && [events[1][@"result"][@"answers"][@"choice"][@"answers"] isEqual:@[@"First"]];
    [view->_pages setSelectedSegment:1];
    [view page:view->_pages];
    [view deny:view->_deny];
    ok = ok && events.count == 3 && [events[2][@"result"][@"decision"] isEqual:@"decline"];
    // A skipped question returns an empty answer map and never submits a draft.
    [view->_pages setSelectedSegment:1];
    [view page:view->_pages];
    [view control:view->_replyField textView:(NSTextView *)view->_replyField.currentEditor
        doCommandBySelector:@selector(cancelOperation:)];
    ok = ok && events.count == 4 && [events[3][@"result"][@"answers"] isEqual:@{}];
    [window close];
    return ok;
}

- (BOOL)isFlipped { return YES; }
- (instancetype)initWithFrame:(NSRect)frame {
    if ((self = [super initWithFrame:frame])) {
        _drafts = [NSMutableDictionary dictionary];
        _rows = [NSMutableArray array];
        _fields = [NSMutableDictionary dictionary];
        _requests = @[];
        _title = [NSTextField labelWithString:@""];
        _title.font = roamFont(14, NSFontWeightMedium);
        _title.textColor = NSColor.secondaryLabelColor;
        [self addSubview:_title];
        _icon = [NSImageView new];
        _icon.imageScaling = NSImageScaleProportionallyDown;
        [_icon setAccessibilityElement:NO];
        [self addSubview:_icon];
        _close = [RoamAgentButton buttonWithImage:[NSImage imageWithSystemSymbolName:@"xmark"
            accessibilityDescription:nil] target:self action:@selector(deny:)];
        _close.bordered = NO;
        _close.contentTintColor = NSColor.secondaryLabelColor;
        _close.keyEquivalent = @"";
        [_close setAccessibilityLabel:@"Skip question"];
        [self addSubview:_close];
        _replySurface = [RoamApprovalReplySurface new];
        [self addSubview:_replySurface];
        _pencil = [NSImageView new];
        _pencil.image = [NSImage imageWithSystemSymbolName:@"pencil" accessibilityDescription:nil];
        _pencil.contentTintColor = NSColor.secondaryLabelColor;
        _pencil.imageScaling = NSImageScaleProportionallyDown;
        [_pencil setAccessibilityElement:NO];
        [_replySurface addSubview:_pencil];
        _dictate = [RoamAgentButton buttonWithImage:[NSImage imageWithSystemSymbolName:@"mic"
            accessibilityDescription:nil] target:self action:@selector(dictate:)];
        _dictate.bordered = NO;
        _dictate.contentTintColor = NSColor.labelColor;
        _dictate.keyEquivalent = @"";
        [_dictate setAccessibilityLabel:@"Start dictation"];
        _dictate.toolTip = @"Start dictation";
        [_replySurface addSubview:_dictate];
        _pages = [NSSegmentedControl segmentedControlWithLabels:@[@"‹", @"›"]
            trackingMode:NSSegmentSwitchTrackingMomentary target:self action:@selector(page:)];
        _pages.segmentStyle = NSSegmentStyleRounded;
        [_pages setWidth:26 forSegment:0];
        [_pages setWidth:26 forSegment:1];
        [_pages setAccessibilityLabel:@"Browse pending requests"];
        [self addSubview:_pages];
        _scroll = [[NSScrollView alloc] initWithFrame:NSZeroRect];
        _scroll.drawsBackground = NO;
        _scroll.hasVerticalScroller = YES;
        _scroll.autohidesScrollers = YES;
        _scroll.borderType = NSNoBorder;
        _document = [[RoamApprovalDocument alloc] initWithFrame:NSZeroRect];
        _scroll.documentView = _document;
        [self addSubview:_scroll];
        _deny = [RoamApprovalAction new];
        _deny.title = @"Decline";
        _deny.target = self;
        _deny.action = @selector(deny:);
        _allow = [RoamApprovalAction new];
        _allow.title = @"Allow once";
        _allow.target = self;
        _allow.action = @selector(allow:);
        _secondary = [NSButton buttonWithTitle:@"Allow for session" target:self action:@selector(session:)];
        for (NSButton *button in @[_deny, _allow, _secondary]) {
            button.bezelStyle = NSBezelStyleRounded;
            // Return remains owned by the composer. Never approve through a default key equivalent.
            button.keyEquivalent = @"";
            [self addSubview:button];
        }
        _width = frame.size.width;
        _close.hidden = YES;
        _replySurface.hidden = YES;
        self.hidden = YES;
    }
    return self;
}

- (NSMutableDictionary *)draft {
    if (!_request || !_key) return nil;
    NSMutableDictionary *conversation = _drafts[_key];
    if (!conversation) _drafts[_key] = conversation = [NSMutableDictionary dictionary];
    NSString *identifier = roamApprovalID(_request[@"id"]);
    NSMutableDictionary *draft = conversation[identifier];
    if (!draft) conversation[identifier] = draft = [NSMutableDictionary dictionary];
    return draft;
}
- (void)apply:(NSDictionary *)model {
    NSString *key = roamApprovalString(model[@"key"]);
    NSArray *requests = key.length ? roamApprovalArray(model[@"requests"]) : @[];
    if ((_key == key || [_key isEqual:key]) && [_requests isEqual:requests]) return;
    NSString *previous = _request ? roamApprovalID(_request[@"id"]) : nil;
    BOOL same = [_key isEqual:key];
    NSString *focusedField = nil;
    NSRange selection = NSMakeRange(NSNotFound, 0);
    CGFloat oldY = _scroll.contentView.bounds.origin.y;
    if (same) {
        for (NSString *name in _fields) {
            id field = _fields[name][@"view"];
            if ([field isKindOfClass:NSPopUpButton.class] && self.window.firstResponder == field) {
                focusedField = name;
                break;
            }
            if ([field isKindOfClass:NSTextField.class]) {
                NSText *editor = [field currentEditor];
                if (editor && self.window.firstResponder == editor) {
                    focusedField = name;
                    if ([editor isKindOfClass:NSTextView.class]) selection = [(NSTextView *)editor selectedRange];
                    break;
                }
            }
        }
    }
    _key = [key copy];
    _requests = [requests copy];
    _index = 0;
    NSMutableSet *active = [NSMutableSet set];
    for (NSUInteger i = 0; i < _requests.count; i++) {
        NSDictionary *request = roamApprovalDict(_requests[i]);
        id identifier = request[@"id"];
        if ([identifier isKindOfClass:NSString.class] || [identifier isKindOfClass:NSNumber.class]) {
            NSString *identity = roamApprovalID(identifier);
            [active addObject:identity];
            if (same && [identity isEqual:previous]) _index = i;
        }
    }
    // Remove drafts for completed requests in this conversation. Other conversations retain theirs.
    if (_key && _drafts[_key]) {
        for (NSString *identifier in [_drafts[_key] allKeys])
            if (![active containsObject:identifier]) [_drafts[_key] removeObjectForKey:identifier];
    }
    _request = _requests.count ? roamApprovalDict(_requests[_index]) : nil;
    self.hidden = !_request;
    [self rebuild];
    if (same && _request && [roamApprovalID(_request[@"id"]) isEqual:previous]) {
        [_scroll.contentView scrollToPoint:NSMakePoint(0, MIN(oldY, MAX(0, _document.bounds.size.height - _bodyHeight)))];
        [_scroll reflectScrolledClipView:_scroll.contentView];
        id field = focusedField ? _fields[focusedField][@"view"] : nil;
        if ([field isKindOfClass:NSPopUpButton.class]) [self.window makeFirstResponder:field];
        if ([field isKindOfClass:NSTextField.class] && [self.window makeFirstResponder:field] && selection.location != NSNotFound) {
            NSText *editor = [field currentEditor];
            if ([editor isKindOfClass:NSTextView.class]) {
                NSUInteger length = [(NSTextView *)editor string].length;
                NSUInteger start = MIN(selection.location, length);
                [(NSTextView *)editor setSelectedRange:NSMakeRange(start, MIN(selection.length, length - start))];
            }
        }
    } else if (_initialQuestionFocus && [_request[@"method"] isEqual:@"item/tool/requestUserInput"] && self.window) {
        [self.window makeFirstResponder:_initialQuestionFocus];
    }
    if (self.relayout) self.relayout();
}
- (void)page:(NSSegmentedControl *)sender {
    if (sender.selectedSegment == 0 && _index > 0) _index--;
    else if (sender.selectedSegment == 1 && _index + 1 < _requests.count) _index++;
    else return;
    _request = roamApprovalDict(_requests[_index]);
    [self rebuild];
    if (_initialQuestionFocus && [_request[@"method"] isEqual:@"item/tool/requestUserInput"] && self.window)
        [self.window makeFirstResponder:_initialQuestionFocus];
    if (self.relayout) self.relayout();
}
- (void)addText:(NSString *)text code:(BOOL)code muted:(BOOL)muted {
    if (!text.length) return;
    NSTextField *label = [NSTextField wrappingLabelWithString:text];
    label.font = code ? [NSFont monospacedSystemFontOfSize:roamChatCodeFont weight:NSFontWeightRegular]
                      : roamFont(muted ? 13 : roamChatFont, NSFontWeightRegular);
    label.textColor = muted ? NSColor.secondaryLabelColor : NSColor.labelColor;
    label.selectable = YES;
    label.lineBreakMode = NSLineBreakByWordWrapping;
    [_document addSubview:label];
    [_rows addObject:@{ @"view":label, @"type":@"text", @"gap":@4 }];
}
- (void)addControl:(NSView *)control name:(NSString *)name type:(NSString *)type {
    [_document addSubview:control];
    [_rows addObject:@{ @"view":control, @"type":@"control", @"gap":@8 }];
    if (name) _fields[name] = @{ @"view":control, @"type":type };
}
- (void)addEntry:(NSString *)name secret:(BOOL)secret placeholder:(NSString *)placeholder {
    NSTextField *field = secret ? [NSSecureTextField new] : [NSTextField new];
    field.font = roamFont(roamChatFont, NSFontWeightRegular);
    field.placeholderString = placeholder ?: @"Enter answer";
    field.stringValue = roamApprovalString([self draft][name]) ?: @"";
    field.delegate = self;
    [field setAccessibilityLabel:placeholder ?: @"Answer"];
    if (!_initialQuestionFocus) _initialQuestionFocus = field;
    if (!secret && !_dictationField) _dictationField = field;
    if (_inlineReply) {
        field.bordered = NO;
        field.drawsBackground = NO;
        field.focusRingType = NSFocusRingTypeNone;
        _replyField = field;
        [_replySurface addSubview:field];
        _fields[name] = @{ @"view":field, @"type":@"text" };
    } else [self addControl:field name:name type:@"text"];
}
- (void)addChoice:(NSString *)name labels:(NSArray *)labels values:(NSArray *)values {
    NSPopUpButton *popup = [[NSPopUpButton alloc] initWithFrame:NSZeroRect pullsDown:NO];
    [popup addItemWithTitle:@"Choose an answer…"];
    for (NSString *label in labels) [popup addItemWithTitle:label ?: @""];
    NSArray *stored = @[ @"" ];
    stored = [stored arrayByAddingObjectsFromArray:values];
    NSInteger index = [stored indexOfObject:[self draft][name] ?: @""];
    [popup selectItemAtIndex:index == NSNotFound ? 0 : index];
    popup.target = self;
    popup.action = @selector(choice:);
    if (!_initialQuestionFocus) _initialQuestionFocus = popup;
    [self addControl:popup name:name type:@"choice"];
    _fields[name] = @{ @"view":popup, @"type":@"choice", @"values":stored };
}
- (void)choice:(NSPopUpButton *)sender {
    BOOL rebuild = NO, focusOther = NO;
    NSString *otherName = nil;
    for (NSString *name in _fields) {
        NSDictionary *field = _fields[name];
        if (field[@"view"] != sender) continue;
        NSArray *values = field[@"values"];
        NSInteger index = sender.indexOfSelectedItem;
        if (index >= 0 && (NSUInteger)index < values.count) {
            BOOL wasOther = [self draft][name] == NSNull.null;
            BOOL isOther = values[index] == NSNull.null;
            [self draft][name] = values[index];
            rebuild = wasOther != isOther;
            focusOther = isOther;
            if (isOther && [name hasPrefix:@"question: "]) otherName = roamApprovalField(@"other", [name substringFromIndex:@"question: ".length]);
        }
        break;
    }
    if (rebuild) {
        CGFloat oldY = _scroll.contentView.bounds.origin.y;
        [self rebuild];
        [_scroll.contentView scrollToPoint:NSMakePoint(0, MIN(oldY, MAX(0, _document.bounds.size.height - _bodyHeight)))];
        [_scroll reflectScrolledClipView:_scroll.contentView];
        if (focusOther && otherName) {
            NSTextField *field = _fields[otherName][@"view"];
            if ([field isKindOfClass:NSTextField.class]) {
                [self.window makeFirstResponder:field];
                [_document scrollRectToVisible:field.frame];
            }
        }
        if (self.relayout) self.relayout();
    } else [self updateButtons];
}
- (void)controlTextDidChange:(NSNotification *)notification {
    for (NSString *name in _fields) {
        NSDictionary *field = _fields[name];
        if (field[@"view"] == notification.object && [notification.object isKindOfClass:NSTextField.class]) {
            [self draft][name] = [(NSTextField *)notification.object stringValue] ?: @"";
            break;
        }
    }
    [self updateButtons];
}
- (void)controlTextDidBeginEditing:(NSNotification *)notification {
    if (notification.object == _replyField) _replySurface.editing = YES;
    if ([notification.object isKindOfClass:NSTextField.class]) {
        _dictationField = [notification.object isKindOfClass:NSSecureTextField.class] ? nil : notification.object;
        _dictate.enabled = _dictationField != nil;
    }
}
- (void)controlTextDidEndEditing:(NSNotification *)notification {
    if (notification.object == _replyField) _replySurface.editing = NO;
}
- (void)dictate:(id)sender {
    if (!_dictationField || !self.window) return;
    [self.window makeFirstResponder:_dictationField];
    SEL action = NSSelectorFromString(@"startDictation:");
    if (![NSApp sendAction:action to:nil from:_dictationField]) {
        NSAlert *alert = [NSAlert new];
        alert.messageText = @"Start dictation";
        alert.informativeText = @"Enable Dictation in System Settings → Keyboard, then use your configured Dictation shortcut.";
        [alert addButtonWithTitle:@"OK"];
        [alert beginSheetModalForWindow:self.window completionHandler:nil];
    }
}
- (BOOL)control:(NSControl *)control textView:(NSTextView *)textView doCommandBySelector:(SEL)command {
    if (![_request[@"method"] isEqual:@"item/tool/requestUserInput"]) return NO;
    if (command == @selector(insertNewline:)) {
        if (_allow.enabled) [self allow:_allow];
        return YES;
    }
    if (command == @selector(cancelOperation:)) {
        if (_deny.enabled) [self deny:_deny];
        return YES;
    }
    return NO;
}
- (void)rebuild {
    _rebuilding = YES;
    [_replyField removeFromSuperview];
    _replyField = nil;
    _dictationField = nil;
    _initialQuestionFocus = nil;
    _dictate.hidden = YES;
    _dictate.enabled = YES;
    _replySurface.editing = NO;
    _replySurface.hidden = YES;
    _close.hidden = YES;
    _inlineReply = NO;
    ((RoamApprovalAction *)_deny).pill = NO;
    ((RoamApprovalAction *)_allow).pill = NO;
    _deny.font = roamFont(13, NSFontWeightRegular);
    _allow.font = roamFont(13, NSFontWeightRegular);
    for (NSButton *button in @[_deny, _allow]) {
        if (button.superview != self) {
            [button removeFromSuperview];
            [self addSubview:button];
        }
    }
    for (NSView *view in [_document.subviews copy]) [view removeFromSuperview];
    [_rows removeAllObjects];
    [_fields removeAllObjects];
    if (!_request) { _bodyHeight = 0; _rebuilding = NO; return; }
    NSDictionary *params = roamApprovalDict(_request[@"params"]);
    NSString *method = roamApprovalString(_request[@"method"]);
    NSString *title = @"Request needs attention";
    BOOL command = [method isEqual:@"item/commandExecution/requestApproval"];
    BOOL file = [method isEqual:@"item/fileChange/requestApproval"];
    BOOL permission = [method isEqual:@"item/permissions/requestApproval"];
    BOOL question = [method isEqual:@"item/tool/requestUserInput"];
    BOOL mcp = [method isEqual:@"mcpServer/elicitation/request"];
    _icon.image = [NSImage imageWithSystemSymbolName:(question || mcp ? @"questionmark.bubble" : @"lock.shield")
                            accessibilityDescription:nil];
    _icon.contentTintColor = question || mcp ? NSColor.secondaryLabelColor : NSColor.systemOrangeColor;
    if (command) title = [params[@"kind"] isEqual:@"writeStdin"] ? @"Allow input to a running command?" : @"Allow this command?";
    else if (file) title = @"Allow these file changes?";
    else if (permission) title = @"Grant additional permissions?";
    else if (question) title = @"Question";
    else if (mcp) title = @"An MCP server needs your input";
    if (_requests.count > 1) title = [title stringByAppendingFormat:@"  ·  %lu of %lu", (unsigned long)_index + 1, (unsigned long)_requests.count];
    _title.stringValue = title;
    [_title setAccessibilityLabel:title];
    _deny.title = question ? @"Skip" : @"Decline";
    _allow.title = question ? @"Send" : mcp ? @"Submit" : @"Allow once";
    // Skip is available with the other actions, including in the inline reply surface.
    _close.hidden = YES;
    _allow.hidden = NO;
    _secondary.hidden = !(command || file || permission);
    _secondary.title = permission ? @"Allow for turn" : @"Allow for session";
    if (permission) _allow.hidden = YES; else _allow.hidden = NO;
    NSString *reason = roamApprovalString(params[@"reason"]);
    [self addText:reason code:NO muted:NO];
    if (command) {
        [self addText:roamApprovalString(params[@"command"]) ?: @"Command details unavailable." code:YES muted:NO];
        NSString *cwd = roamApprovalString(params[@"cwd"]);
        if (cwd.length) [self addText:[@"Directory: " stringByAppendingString:cwd] code:NO muted:YES];
        NSDictionary *network = roamApprovalDict(params[@"networkApprovalContext"]);
        if (network.count) [self addText:roamApprovalJSON(network) code:YES muted:YES];
    } else if (file) {
        NSString *root = roamApprovalString(params[@"grantRoot"]);
        if (root.length) [self addText:[@"Requested write root: " stringByAppendingString:root] code:NO muted:YES];
        id changes = params[@"changes"];
        if ([changes isKindOfClass:NSArray.class] && [changes count]) {
            for (id raw in changes) {
                NSDictionary *change = roamApprovalDict(raw);
                NSString *path = roamApprovalString(change[@"path"]);
                NSDictionary *kind = roamApprovalDict(change[@"kind"]);
                if (path.length) [self addText:[NSString stringWithFormat:@"%@  ·  %@", roamApprovalString(kind[@"type"]) ?: @"Change", path] code:NO muted:YES];
                NSString *move = roamApprovalString(kind[@"move_path"]);
                if (move.length) [self addText:[@"Move to: " stringByAppendingString:move] code:NO muted:YES];
                [self addText:roamApprovalString(change[@"diff"]) ?: roamApprovalJSON(change) code:YES muted:NO];
            }
        } else if (changes && changes != NSNull.null) [self addText:roamApprovalJSON(changes) code:YES muted:NO];
        else {
            [self addText:[NSString stringWithFormat:@"File change item: %@", params[@"itemId"] ?: @"Unknown"] code:NO muted:YES];
            if (!root.length) [self addText:@"Waiting for file details before approval." code:NO muted:YES];
        }
    } else if (permission) {
        NSString *cwd = roamApprovalString(params[@"cwd"]);
        if (cwd.length) [self addText:[@"Directory: " stringByAppendingString:cwd] code:NO muted:YES];
        [self addText:roamApprovalJSON(roamApprovalDict(params[@"permissions"])) code:YES muted:NO];
        _deny.title = @"Deny";
        _secondary.title = @"Grant for turn";
    } else if (question) {
        NSArray *questions = roamApprovalArray(params[@"questions"]);
        NSDictionary *single = questions.count == 1 ? roamApprovalDict(questions.firstObject) : @{};
        _inlineReply = roamApprovalString(single[@"id"]).length > 0 && !roamApprovalArray(single[@"options"]).count;
        if (_inlineReply) {
            _replySurface.hidden = NO;
            ((RoamApprovalAction *)_deny).pill = YES;
            ((RoamApprovalAction *)_allow).pill = YES;
            ((RoamApprovalAction *)_allow).primary = YES;
            _deny.font = _allow.font = roamFont(14, NSFontWeightMedium);
            for (NSButton *button in @[_deny, _allow]) {
                [button removeFromSuperview];
                [_replySurface addSubview:button];
            }
        }
        for (NSDictionary *raw in questions) {
            NSDictionary *q = roamApprovalDict(raw);
            NSString *name = roamApprovalString(q[@"id"]);
            if (!name.length) continue;
            NSString *field = roamApprovalField(@"question", name);
            [self addText:roamApprovalString(q[@"header"]) code:NO muted:YES];
            [self addText:roamApprovalString(q[@"question"]) code:NO muted:NO];
            NSArray *options = roamApprovalArray(q[@"options"]);
            if (options.count) {
                NSMutableArray *labels = [NSMutableArray array], *values = [NSMutableArray array];
                for (id option in options) {
                    NSDictionary *o = roamApprovalDict(option);
                    NSString *label = roamApprovalString(o[@"label"]);
                    if (!label) continue;
                    [labels addObject:label]; [values addObject:label];
                    NSString *description = roamApprovalString(o[@"description"]);
                    if (description.length) [self addText:[NSString stringWithFormat:@"%@ — %@", label, description] code:NO muted:YES];
                }
                if ([q[@"isOther"] boolValue]) { [labels addObject:@"Other…"]; [values addObject:NSNull.null]; }
                [self addChoice:field labels:labels values:values];
                if ([self draft][field] == NSNull.null)
                    [self addEntry:roamApprovalField(@"other", name) secret:[q[@"isSecret"] boolValue] placeholder:@"Other answer"];
            } else [self addEntry:field secret:[q[@"isSecret"] boolValue] placeholder:_inlineReply ? @"Reply…" : @"Answer"];
        }
        _dictate.hidden = _dictationField == nil;
        NSView *dictateParent = _inlineReply ? _replySurface : self;
        if (_dictate.superview != dictateParent) {
            [_dictate removeFromSuperview];
            [dictateParent addSubview:_dictate];
        }
    } else if (mcp) {
        [self addText:[NSString stringWithFormat:@"Server: %@", roamApprovalString(params[@"serverName"]) ?: @"Unknown"] code:NO muted:YES];
        [self addText:roamApprovalString(params[@"message"]) code:NO muted:NO];
        if ([params[@"mode"] isEqual:@"url"]) {
            [self addText:roamApprovalString(params[@"url"]) code:YES muted:NO];
            _allow.title = @"Continue";
            _secondary.hidden = NO;
            _secondary.title = @"Open URL";
        } else {
            NSDictionary *schema = roamApprovalDict(params[@"requestedSchema"]);
            NSDictionary *properties = roamApprovalDict(schema[@"properties"]);
            if (![params[@"mode"] isEqual:@"form"]) properties = @{};
            if (properties.count) {
                for (NSString *name in [[properties allKeys] sortedArrayUsingSelector:@selector(compare:)]) {
                    NSDictionary *field = roamApprovalDict(properties[name]);
                    NSString *label = roamApprovalString(field[@"title"]) ?: name;
                    BOOL required = [roamApprovalArray(schema[@"required"]) containsObject:name];
                    [self addText:[label stringByAppendingString:required ? @" *" : @""] code:NO muted:NO];
                    [self addText:roamApprovalString(field[@"description"]) code:NO muted:YES];
                    NSArray *enums = roamApprovalArray(field[@"enum"]);
                    NSArray *oneOf = roamApprovalArray(field[@"oneOf"]);
                    if (enums.count || oneOf.count || [field[@"type"] isEqual:@"boolean"]) {
                        NSMutableArray *labels = [NSMutableArray array], *values = [NSMutableArray array];
                        if ([field[@"type"] isEqual:@"boolean"]) { [labels addObjectsFromArray:@[@"Yes", @"No"]]; [values addObjectsFromArray:@[@"true", @"false"]]; }
                        else if (oneOf.count) {
                            for (id item in oneOf) {
                                NSDictionary *option = roamApprovalDict(item);
                                NSString *value = roamApprovalString(option[@"const"]);
                                if (value) { [values addObject:value]; [labels addObject:roamApprovalString(option[@"title"]) ?: value]; }
                            }
                        } else {
                            NSArray *names = roamApprovalArray(field[@"enumNames"]);
                            for (NSUInteger i = 0; i < enums.count; i++) {
                                NSString *value = roamApprovalString(enums[i]);
                                if (value) { [values addObject:value]; [labels addObject:i < names.count ? (roamApprovalString(names[i]) ?: value) : value]; }
                            }
                        }
                        [self addChoice:roamApprovalField(@"field", name) labels:labels values:values];
                    } else if ([field[@"type"] isEqual:@"array"]) {
                        // JSON entry supports both titled and untitled multi-select schemas.
                        [self addText:roamApprovalJSON(field[@"items"]) code:YES muted:YES];
                        [self addEntry:roamApprovalField(@"field", name) secret:NO placeholder:@"JSON array"];
                    } else [self addEntry:roamApprovalField(@"field", name) secret:NO placeholder:label];
                }
            } else {
                [self addText:roamApprovalJSON(schema) code:YES muted:YES];
                [self addEntry:@"__json__" secret:NO placeholder:@"JSON object"];
            }
        }
    } else {
        [self addText:[NSString stringWithFormat:@"Unsupported request: %@", method ?: @"Unknown"] code:YES muted:NO];
        _allow.hidden = YES;
        _deny.title = @"Reject";
    }
    _pages.hidden = _requests.count < 2;
    [_pages setEnabled:_index > 0 forSegment:0];
    [_pages setEnabled:_index + 1 < _requests.count forSegment:1];
    [_pages setToolTip:[NSString stringWithFormat:@"Request %lu of %lu", (unsigned long)_index + 1, (unsigned long)_requests.count]];
    _rebuilding = NO;
    [self updateButtons];
    [self layoutContents];
    [_scroll.contentView scrollToPoint:NSZeroPoint];
    [_scroll reflectScrolledClipView:_scroll.contentView];
}

// Validate form values before enabling submission. An empty value is omitted for optional fields.
- (id)formValue:(NSString *)name schema:(NSDictionary *)schema valid:(BOOL *)valid {
    NSString *text = roamApprovalString([self draft][roamApprovalField(@"field", name)]);
    if (!text.length) return nil;
    NSString *type = roamApprovalString(schema[@"type"]);
    if ([type isEqual:@"boolean"]) {
        if ([text isEqual:@"true"]) return @YES;
        if ([text isEqual:@"false"]) return @NO;
        *valid = NO;
    } else if ([type isEqual:@"number"] || [type isEqual:@"integer"] || [type isEqual:@"array"]) {
        id value = [NSJSONSerialization JSONObjectWithData:[text dataUsingEncoding:NSUTF8StringEncoding]
                                                   options:NSJSONReadingFragmentsAllowed error:nil];
        if ([type isEqual:@"array"]) {
            if (![value isKindOfClass:NSArray.class]) { *valid = NO; return nil; }
            NSDictionary *items = roamApprovalDict(schema[@"items"]);
            NSArray *allowed = roamApprovalArray(items[@"enum"]);
            if (!allowed.count) {
                NSMutableArray *titles = [NSMutableArray array];
                for (id option in roamApprovalArray(items[@"anyOf"])) {
                    id entry = roamApprovalDict(option)[@"const"];
                    if (entry) [titles addObject:entry];
                }
                allowed = titles;
            }
            for (id entry in value) if (allowed.count && ![allowed containsObject:entry]) *valid = NO;
            if (schema[@"minItems"] && [value count] < [schema[@"minItems"] unsignedIntegerValue]) *valid = NO;
            if (schema[@"maxItems"] && [value count] > [schema[@"maxItems"] unsignedIntegerValue]) *valid = NO;
            return value;
        }
        if (![value isKindOfClass:NSNumber.class] || CFGetTypeID((__bridge CFTypeRef)value) == CFBooleanGetTypeID()) {
            *valid = NO; return nil;
        }
        if ([type isEqual:@"integer"] && [value doubleValue] != [value longLongValue]) *valid = NO;
        if (schema[@"minimum"] && [value doubleValue] < [schema[@"minimum"] doubleValue]) *valid = NO;
        if (schema[@"maximum"] && [value doubleValue] > [schema[@"maximum"] doubleValue]) *valid = NO;
        return value;
    } else {
        if (schema[@"minLength"] && text.length < [schema[@"minLength"] unsignedIntegerValue]) *valid = NO;
        if (schema[@"maxLength"] && text.length > [schema[@"maxLength"] unsignedIntegerValue]) *valid = NO;
        return text;
    }
    return nil;
}
- (NSDictionary *)responseValid:(BOOL *)valid {
    NSDictionary *params = roamApprovalDict(_request[@"params"]);
    NSString *method = roamApprovalString(_request[@"method"]);
    if (!_request || [[self draft][@"__sent__"] boolValue]) { *valid = NO; return nil; }
    if ([method isEqual:@"item/tool/requestUserInput"]) {
        NSMutableDictionary *answers = [NSMutableDictionary dictionary];
        NSArray *questions = roamApprovalArray(params[@"questions"]);
        if (!questions.count) *valid = NO;
        for (id raw in questions) {
            NSDictionary *q = roamApprovalDict(raw);
            NSString *name = roamApprovalString(q[@"id"]);
            id value = name ? [self draft][roamApprovalField(@"question", name)] : nil;
            NSString *answer = value == NSNull.null ? roamApprovalString([self draft][roamApprovalField(@"other", name)]) : roamApprovalString(value);
            if (!name.length || !answer.length) { *valid = NO; continue; }
            answers[name] = @{ @"answers":@[answer] };
        }
        return @{ @"answers":answers };
    }
    if ([method isEqual:@"mcpServer/elicitation/request"]) {
        if ([params[@"mode"] isEqual:@"url"]) {
            *valid = [[self draft][@"__opened__"] boolValue];
            return @{ @"action":@"accept", @"content":NSNull.null, @"_meta":NSNull.null };
        }
        NSDictionary *schema = roamApprovalDict(params[@"requestedSchema"]);
        NSDictionary *properties = roamApprovalDict(schema[@"properties"]);
        if (![params[@"mode"] isEqual:@"form"]) properties = @{};
        NSMutableDictionary *content = [NSMutableDictionary dictionary];
        if (!properties.count) {
            NSString *text = roamApprovalString([self draft][@"__json__"]);
            id value = text ? [NSJSONSerialization JSONObjectWithData:[text dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil] : nil;
            if (![value isKindOfClass:NSDictionary.class]) *valid = NO;
            else content = [value mutableCopy];
        } else {
            NSArray *required = roamApprovalArray(schema[@"required"]);
            for (NSString *name in properties) {
                id value = [self formValue:name schema:roamApprovalDict(properties[name]) valid:valid];
                if (value) content[name] = value;
                else if ([required containsObject:name]) *valid = NO;
            }
        }
        return @{ @"action":@"accept", @"content":content, @"_meta":NSNull.null };
    }
    *valid = NO;
    return nil;
}
- (void)updateButtons {
    if (!_request) return;
    NSString *method = roamApprovalString(_request[@"method"]);
    BOOL input = [method isEqual:@"item/tool/requestUserInput"] || [method isEqual:@"mcpServer/elicitation/request"];
    BOOL valid = YES;
    if (input) [self responseValid:&valid];
    BOOL sent = [[self draft][@"__sent__"] boolValue];
    _allow.enabled = valid && !sent;
    _deny.enabled = !sent;
    _secondary.enabled = !sent;
    NSDictionary *params = roamApprovalDict(_request[@"params"]);
    if ([method isEqual:@"item/fileChange/requestApproval"] &&
        ![roamApprovalArray(params[@"changes"]) count] && !roamApprovalString(params[@"grantRoot"]).length) {
        _allow.enabled = NO;
        _secondary.enabled = NO;
        _deny.title = @"Decline";
    }
    if ([method isEqual:@"item/commandExecution/requestApproval"] &&
        !roamApprovalString(params[@"command"]).length && !roamApprovalDict(params[@"networkApprovalContext"]).count) {
        _allow.enabled = NO;
        _secondary.enabled = NO;
    }
    if ([method isEqual:@"mcpServer/elicitation/request"] && [roamApprovalDict(_request[@"params"])[@"mode"] isEqual:@"url"]) {
        NSURL *url = [NSURL URLWithString:roamApprovalString(roamApprovalDict(_request[@"params"])[@"url"]) ?: @""];
        _secondary.enabled = !sent && [@[@"https", @"http"] containsObject:url.scheme.lowercaseString] && url.host.length > 0;
    }
}
- (void)sendResult:(NSDictionary *)result reject:(BOOL)reject {
    id identifier = _request[@"id"];
    if (!identifier || identifier == NSNull.null || !self.submit || [[self draft][@"__sent__"] boolValue]) return;
    [self draft][@"__sent__"] = @YES;
    [self updateButtons];
    NSDictionary *event = reject ? @{ @"action":@"reject", @"id":identifier }
        : @{ @"action":@"answer", @"id":identifier, @"result":result ?: @{} };
    self.submit(event);
}
- (void)deny:(id)sender {
    NSString *method = roamApprovalString(_request[@"method"]);
    if ([method isEqual:@"item/commandExecution/requestApproval"] || [method isEqual:@"item/fileChange/requestApproval"])
        [self sendResult:@{ @"decision":@"decline" } reject:NO];
    else if ([method isEqual:@"item/permissions/requestApproval"])
        [self sendResult:@{ @"permissions":@{}, @"scope":@"turn" } reject:NO];
    else if ([method isEqual:@"mcpServer/elicitation/request"])
        [self sendResult:@{ @"action":@"decline", @"content":NSNull.null, @"_meta":NSNull.null } reject:NO];
    else if ([method isEqual:@"item/tool/requestUserInput"])
        [self sendResult:@{ @"answers":@{} } reject:NO];
    else [self sendResult:nil reject:YES];
}
- (void)allow:(id)sender {
    NSString *method = roamApprovalString(_request[@"method"]);
    if ([method isEqual:@"item/commandExecution/requestApproval"] || [method isEqual:@"item/fileChange/requestApproval"])
        [self sendResult:@{ @"decision":@"accept" } reject:NO];
    else {
        BOOL valid = YES;
        NSDictionary *response = [self responseValid:&valid];
        if (valid && response) [self sendResult:response reject:NO];
    }
}
- (void)session:(id)sender {
    NSString *method = roamApprovalString(_request[@"method"]);
    if ([method isEqual:@"item/commandExecution/requestApproval"] || [method isEqual:@"item/fileChange/requestApproval"])
        [self sendResult:@{ @"decision":@"acceptForSession" } reject:NO];
    else if ([method isEqual:@"item/permissions/requestApproval"]) {
        NSDictionary *permissions = roamApprovalDict(roamApprovalDict(_request[@"params"])[@"permissions"]);
        NSMutableDictionary *granted = [NSMutableDictionary dictionary];
        for (NSString *key in @[@"network", @"fileSystem"])
            if ([permissions[key] isKindOfClass:NSDictionary.class]) granted[key] = permissions[key];
        [self sendResult:@{ @"permissions":granted, @"scope":@"turn" } reject:NO];
    } else if ([method isEqual:@"mcpServer/elicitation/request"]) {
        NSString *address = roamApprovalString(roamApprovalDict(_request[@"params"])[@"url"]);
        NSURL *url = address ? [NSURL URLWithString:address] : nil;
        if (url.host.length && [@[@"https", @"http"] containsObject:url.scheme.lowercaseString] &&
            [NSWorkspace.sharedWorkspace openURL:url]) {
            [self draft][@"__opened__"] = @YES;
            [self updateButtons];
        }
    }
}

- (CGFloat)measureBody:(CGFloat)width place:(BOOL)place {
    CGFloat y = 0;
    for (NSDictionary *row in _rows) {
        NSView *view = row[@"view"];
        CGFloat height = 26;
        if ([row[@"type"] isEqual:@"text"]) {
            NSTextField *label = (NSTextField *)view;
            NSMutableParagraphStyle *paragraph = [NSMutableParagraphStyle new];
            paragraph.lineBreakMode = NSLineBreakByWordWrapping;
            NSRect bounds = [label.stringValue boundingRectWithSize:NSMakeSize(MAX(1, width), CGFLOAT_MAX)
                options:NSStringDrawingUsesLineFragmentOrigin | NSStringDrawingUsesFontLeading
                attributes:@{ NSFontAttributeName:label.font, NSParagraphStyleAttributeName:paragraph }];
            height = MAX(ceil(label.font.ascender - label.font.descender + label.font.leading) + 2, ceil(bounds.size.height) + 3);
        }
        if (place) view.frame = NSMakeRect(0, y, MAX(1, width), height);
        y += height + [row[@"gap"] doubleValue];
    }
    return MAX(0, y - 4);
}
- (CGFloat)placeButtonsAt:(CGFloat)top width:(CGFloat)width place:(BOOL)place {
    CGFloat x = width, y = top;
    BOOL rowHasButton = NO;
    for (NSButton *button in @[_allow, _secondary, _deny, _dictate]) {
        if (button.hidden) continue;
        if (button == _dictate && button.superview != self) continue;
        CGFloat w = MIN(width, button == _dictate ? 34 : MAX(60, ceil(button.fittingSize.width) + 8));
        if (rowHasButton && x - w < 0) { x = width; y += 33; rowHasButton = NO; }
        if (place) button.frame = NSMakeRect(x - w, y, w, 28);
        x -= w + 6;
        rowHasButton = YES;
    }
    return rowHasButton ? y + 28 - top : 0;
}
- (CGFloat)preferredHeight {
    if (!_request) return 0;
    CGFloat width = roamChatColumn(self.bounds.size.width);
    CGFloat contentWidth = MAX(1, width - 44);
    CGFloat body = MIN(200, [self measureBody:MAX(1, contentWidth - 14) place:NO]);
    CGFloat actions = _inlineReply ? (width < 360 ? 88 : 54) : [self placeButtonsAt:0 width:contentWidth place:NO];
    return 50 + body + 10 + actions + 13;
}
- (void)layoutContents {
    if (!_request) return;
    CGFloat width = roamChatColumn(self.bounds.size.width);
    CGFloat left = roamChatGutter(self.bounds.size.width);
    CGFloat contentWidth = MAX(1, width - 44);
    CGFloat pageWidth = _pages.hidden ? 0 : 64;
    CGFloat closeWidth = _close.hidden ? 0 : 30;
    _title.lineBreakMode = NSLineBreakByTruncatingTail;
    _icon.frame = NSMakeRect(left + 22, 18, 18, 18);
    _title.frame = NSMakeRect(left + 47, 14, MAX(1, width - pageWidth - closeWidth - 73), 26);
    if (!_pages.hidden) _pages.frame = NSMakeRect(left + width - 22 - closeWidth - 60, 14, 60, 26);
    if (!_close.hidden) _close.frame = NSMakeRect(left + width - 47, 13, 28, 28);
    CGFloat body = [self measureBody:MAX(1, contentWidth - 14) place:YES];
    _bodyHeight = MIN(200, body);
    _scroll.frame = NSMakeRect(left + 22, 50, contentWidth, _bodyHeight);
    _document.frame = NSMakeRect(0, 0, MAX(1, contentWidth - 14), MAX(body, _bodyHeight));
    if (_inlineReply) {
        CGFloat replyWidth = MAX(1, width - 20);
        BOOL stacked = width < 360;
        _replySurface.frame = NSMakeRect(left + 10, 50 + _bodyHeight + 10, replyWidth, stacked ? 88 : 54);
        _pencil.frame = NSMakeRect(16, stacked ? 12 : 18, 17, 17);
        _allow.frame = NSMakeRect(MAX(0, replyWidth - 74), stacked ? 46 : 8, 64, 38);
        _deny.frame = NSMakeRect(MAX(0, replyWidth - 136), stacked ? 46 : 8, 56, 38);
        _dictate.frame = NSMakeRect(stacked ? 10 : MAX(0, replyWidth - 182), stacked ? 48 : 10, 32, 34);
        CGFloat replyInset = stacked ? 58 : (_dictate.hidden ? 205 : 240);
        _replyField.frame = NSMakeRect(46, stacked ? 4 : 10, MAX(1, replyWidth - replyInset), 34);
    } else {
        [self placeButtonsAt:50 + _bodyHeight + 10 width:contentWidth place:YES];
        for (NSButton *button in @[_allow, _secondary, _deny]) {
            if (!button.hidden) {
                NSRect frame = button.frame;
                frame.origin.x += left + 22;
                button.frame = frame;
            }
        }
    }
}
- (void)layout {
    [super layout];
    [self layoutContents];
}
- (void)setFrameSize:(NSSize)size {
    CGFloat previousWidth = self.bounds.size.width;
    [super setFrameSize:size];
    if (previousWidth != size.width && _request) {
        [self setNeedsLayout:YES];
        [self setNeedsDisplay:YES];
        // Defer the host's layout until the current resize has completed.
        __weak RoamAgentApproval *weakSelf = self;
        dispatch_async(dispatch_get_main_queue(), ^{
            RoamAgentApproval *view = weakSelf;
            if (view.relayout) view.relayout();
        });
    }
}
- (void)drawRect:(NSRect)dirtyRect {
    [super drawRect:dirtyRect];
    if (!_request) return;
    NSRect rect = NSInsetRect(self.bounds, roamChatGutter(NSWidth(self.bounds))+.5, 3.5);
    if (rect.size.width <= 0 || rect.size.height <= 0) return;
    NSBezierPath *path = [NSBezierPath bezierPathWithRoundedRect:rect xRadius:22 yRadius:22];
    [NSColor.textBackgroundColor setFill];
    [path fill];
    [[NSColor.labelColor colorWithAlphaComponent:0.10] setStroke];
    path.lineWidth = 1;
    [path stroke];
}
@end
