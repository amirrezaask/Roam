// Native, per-conversation Agent composer. Included by macos.m under ARC.
@interface PlyComposerButton : NSButton
@property(nonatomic) BOOL hovered;
@property(nonatomic) BOOL selectedTint;
@end
@implementation PlyComposerButton
- (void)updateTrackingAreas {
    [super updateTrackingAreas];
    for (NSTrackingArea *area in self.trackingAreas) [self removeTrackingArea:area];
    [self addTrackingArea:[[NSTrackingArea alloc] initWithRect:NSZeroRect
        options:NSTrackingMouseEnteredAndExited | NSTrackingActiveInKeyWindow | NSTrackingInVisibleRect
        owner:self userInfo:nil]];
}
- (void)mouseEntered:(NSEvent *)event { self.hovered = YES; [self setNeedsDisplay:YES]; }
- (void)mouseExited:(NSEvent *)event { self.hovered = NO; [self setNeedsDisplay:YES]; }
- (void)drawRect:(NSRect)dirty {
    if ((self.hovered || self.selectedTint) && self.enabled) {
        NSColor *color = self.selectedTint ? NSColor.controlAccentColor : NSColor.labelColor;
        [[color colorWithAlphaComponent:self.selectedTint ? .13 : .07] setFill];
        [[NSBezierPath bezierPathWithRoundedRect:NSInsetRect(self.bounds, 1, 1) xRadius:8 yRadius:8] fill];
    }
    [super drawRect:dirty];
}
@end

@class PlyAgentComposer;
@interface PlyComposerTextView : NSTextView
@property(nonatomic, weak) PlyAgentComposer *composer;
@end

@interface PlyAgentComposer : NSView <NSTextViewDelegate, NSDraggingDestination>
@property(nonatomic, copy) void (^submit)(NSDictionary *event);
@property(nonatomic, copy) void (^relayout)(void);
@property(nonatomic, strong) PlyComposerTextView *editor;
@property(nonatomic, strong) NSScrollView *editorScroll, *chipScroll, *queueScroll;
@property(nonatomic, strong) NSView *surface, *suggestView;
@property(nonatomic, strong) PlyComposerButton *attachButton, *modelButton, *effortButton, *moreButton;
@property(nonatomic, strong) PlyComposerButton *sendButton, *stopButton, *voiceButton, *directoryButton, *permissionButton;
@property(nonatomic, strong) NSTextField *usageLabel, *editingLabel;
@property(nonatomic, strong) PlyComposerButton *cancelEditButton;
@property(nonatomic, strong) NSMutableDictionary *state;
@property(nonatomic, strong) NSMutableArray<NSString *> *attachments;
@property(nonatomic, strong) NSMutableArray<NSDictionary *> *queue;
@property(nonatomic, strong) NSArray<NSString *> *history;
@property(nonatomic, strong) NSMutableDictionary<NSString *, NSArray<NSString *> *> *historyByKey;
@property(nonatomic, strong) NSArray<NSDictionary *> *suggestions;
@property(nonatomic, strong) NSArray<NSDictionary *> *fileCache;
@property(nonatomic, strong) NSDate *fileCacheTime;
@property(nonatomic, copy) NSString *fileCacheRoot, *conversationKey, *suggestPrefix;
@property(nonatomic) NSRange suggestRange;
@property(nonatomic) NSInteger suggestionIndex, historyIndex, editingIndex;
@property(nonatomic, copy) NSString *historyDraft, *savedDraft;
@property(nonatomic, strong) NSArray *savedAttachments;
@property(nonatomic) CGFloat editorHeight, lastHeight, lastWidth;
@property(nonatomic) BOOL changing, dragging, editorFocused;
- (void)apply:(NSDictionary *)model;
- (void)focusEditor;
- (CGFloat)preferredHeight;
- (void)changed;
- (BOOL)handleKey:(NSEvent *)event;
- (BOOL)takePasteboard:(NSPasteboard *)board;
@end

static NSString *plyComposerString(id value) {
    return [value isKindOfClass:NSString.class] ? value : @"";
}
static NSArray *plyComposerArray(id value) {
    return [value isKindOfClass:NSArray.class] ? value : @[];
}
static NSTextField *plyComposerLabel(NSString *text, CGFloat size, NSColor *color) {
    NSTextField *label = [NSTextField labelWithString:text ?: @""];
    label.font = [NSFont systemFontOfSize:size];
    label.textColor = color;
    label.lineBreakMode = NSLineBreakByTruncatingTail;
    return label;
}
static PlyComposerButton *plyComposerButton(NSString *title, NSString *symbol, NSString *tip,
                                            id target, SEL action) {
    PlyComposerButton *button = [[PlyComposerButton alloc] initWithFrame:NSZeroRect];
    button.bordered = NO;
    button.buttonType = NSButtonTypeMomentaryPushIn;
    button.font = [NSFont systemFontOfSize:12 weight:NSFontWeightMedium];
    button.title = title ?: @"";
    if (symbol.length) {
        button.image = [NSImage imageWithSystemSymbolName:symbol accessibilityDescription:tip];
        button.imagePosition = NSImageOnly;
        button.contentTintColor = NSColor.secondaryLabelColor;
    }
    button.toolTip = tip;
    [button setAccessibilityLabel:tip ?: title];
    button.target = target;
    button.action = action;
    return button;
}
static CGFloat plyComposerButtonWidth(NSButton *button, CGFloat maxWidth) {
    return MIN(maxWidth, MAX(30, ceil([button.title sizeWithAttributes:@{NSFontAttributeName:button.font}].width) + 22));
}

@implementation PlyComposerTextView
- (void)drawRect:(NSRect)dirty {
    [super drawRect:dirty];
    if (!self.string.length) {
        NSString *hint = @"Ask Codex…  @ files, $ skills, / commands";
        [hint drawAtPoint:NSMakePoint(0, 3) withAttributes:@{
            NSFontAttributeName:self.font ?: [NSFont systemFontOfSize:14],
            NSForegroundColorAttributeName:NSColor.placeholderTextColor
        }];
    }
}
- (void)keyDown:(NSEvent *)event {
    // Let the input method finish composing before interpreting composer shortcuts.
    if (!self.hasMarkedText && [self.composer handleKey:event]) return;
    [super keyDown:event];
}
- (void)paste:(id)sender {
    if ([self.composer takePasteboard:NSPasteboard.generalPasteboard]) return;
    [super paste:sender];
}
- (NSDragOperation)draggingEntered:(id<NSDraggingInfo>)sender {
    if ([sender.draggingPasteboard canReadObjectForClasses:@[NSURL.class]
        options:@{NSPasteboardURLReadingFileURLsOnlyKey:@YES}] ||
        [NSImage canInitWithPasteboard:sender.draggingPasteboard]) return NSDragOperationCopy;
    return [super draggingEntered:sender];
}
- (BOOL)performDragOperation:(id<NSDraggingInfo>)sender {
    if ([self.composer takePasteboard:sender.draggingPasteboard]) return YES;
    return [super performDragOperation:sender];
}
- (BOOL)becomeFirstResponder {
    BOOL result = [super becomeFirstResponder];
    if (result) { self.composer.editorFocused = YES; [self.composer setNeedsDisplay:YES]; }
    return result;
}
- (BOOL)resignFirstResponder {
    BOOL result = [super resignFirstResponder];
    if (result) { self.composer.editorFocused = NO; [self.composer setNeedsDisplay:YES]; }
    return result;
}
@end

@interface PlyComposerSurface : NSView
@property(nonatomic, weak) PlyAgentComposer *composer;
@end
@implementation PlyComposerSurface
- (BOOL)isFlipped { return YES; }
- (void)drawRect:(NSRect)dirty {
    NSRect rect = NSInsetRect(self.bounds, .5, .5);
    NSBezierPath *path = [NSBezierPath bezierPathWithRoundedRect:rect xRadius:14 yRadius:14];
    [[NSColor.controlBackgroundColor colorWithAlphaComponent:.85] setFill];
    [path fill];
    NSColor *border = self.composer.editorFocused
        ? [NSColor.controlAccentColor colorWithAlphaComponent:.62]
        : [NSColor.separatorColor colorWithAlphaComponent:.8];
    [border setStroke];
    path.lineWidth = 1;
    [path stroke];
}
@end

@interface PlyComposerFlippedView : NSView
@end
@implementation PlyComposerFlippedView
- (BOOL)isFlipped { return YES; }
@end

@implementation PlyAgentComposer
- (BOOL)isFlipped { return YES; }
- (instancetype)initWithFrame:(NSRect)frame {
    if (!(self = [super initWithFrame:frame])) return nil;
    _state = [NSMutableDictionary dictionary];
    _attachments = [NSMutableArray array];
    _queue = [NSMutableArray array];
    _history = @[];
    _historyByKey = [NSMutableDictionary dictionary];
    _suggestions = @[];
    _historyIndex = -1;
    _editingIndex = -1;
    _suggestRange = NSMakeRange(NSNotFound, 0);
    _editorHeight = 48;
    _lastHeight = 0;
    _lastWidth = 0;

    PlyComposerSurface *surface = [[PlyComposerSurface alloc] initWithFrame:NSZeroRect];
    surface.composer = self;
    _surface = surface;
    [self addSubview:surface];

    _editorScroll = [[NSScrollView alloc] initWithFrame:NSZeroRect];
    _editorScroll.borderType = NSNoBorder;
    _editorScroll.drawsBackground = NO;
    _editorScroll.hasVerticalScroller = YES;
    _editorScroll.autohidesScrollers = YES;
    _editor = [[PlyComposerTextView alloc] initWithFrame:NSZeroRect];
    _editor.composer = self;
    _editor.delegate = self;
    _editor.richText = NO;
    _editor.importsGraphics = NO;
    _editor.drawsBackground = NO;
    _editor.font = [NSFont systemFontOfSize:14];
    _editor.textColor = NSColor.labelColor;
    _editor.insertionPointColor = NSColor.controlAccentColor;
    _editor.textContainerInset = NSMakeSize(0, 3);
    _editor.textContainer.lineFragmentPadding = 0;
    _editor.verticallyResizable = YES;
    _editor.horizontallyResizable = NO;
    _editor.autoresizingMask = NSViewWidthSizable;
    _editor.textContainer.widthTracksTextView = YES;
    _editor.minSize = NSMakeSize(0, 0);
    _editor.maxSize = NSMakeSize(CGFLOAT_MAX, CGFLOAT_MAX);
    [_editor registerForDraggedTypes:@[NSPasteboardTypeFileURL, NSPasteboardTypePNG, NSPasteboardTypeTIFF]];
    [_editor setAccessibilityLabel:@"Message Codex"];
    _editorScroll.documentView = _editor;
    [surface addSubview:_editorScroll];

    _chipScroll = [[NSScrollView alloc] initWithFrame:NSZeroRect];
    _chipScroll.drawsBackground = NO;
    _chipScroll.borderType = NSNoBorder;
    _chipScroll.hasHorizontalScroller = YES;
    _chipScroll.autohidesScrollers = YES;
    [surface addSubview:_chipScroll];

    _attachButton = plyComposerButton(@"", @"plus.circle", @"Attach files or folders", self, @selector(attach:));
    _modelButton = plyComposerButton(@"Model", nil, @"Choose model", self, @selector(modelMenu:));
    _effortButton = plyComposerButton(@"Effort", nil, @"Choose reasoning effort", self, @selector(effortMenu:));
    _moreButton = plyComposerButton(@"", @"slider.horizontal.3", @"Composer options", self, @selector(optionsMenu:));
    _voiceButton = plyComposerButton(@"", @"mic", @"Start dictation", self, @selector(dictate:));
    _sendButton = plyComposerButton(@"", @"arrow.up.circle.fill", @"Send message", self, @selector(send:));
    _stopButton = plyComposerButton(@"", @"stop.circle", @"Stop running turn", self, @selector(stop:));
    _sendButton.contentTintColor = NSColor.controlAccentColor;
    _stopButton.contentTintColor = NSColor.secondaryLabelColor;
    for (NSView *view in @[_attachButton,_modelButton,_effortButton,_moreButton,_voiceButton,_sendButton,_stopButton])
        [surface addSubview:view];

    _directoryButton = plyComposerButton(@"Directory", nil, @"Choose working directory", self, @selector(directory:));
    _permissionButton = plyComposerButton(@"Default", nil, @"Choose permission mode", self, @selector(permissionMenu:));
    _usageLabel = plyComposerLabel(@"", 11, NSColor.secondaryLabelColor);
    [self addSubview:_directoryButton];
    [self addSubview:_permissionButton];
    [self addSubview:_usageLabel];

    _queueScroll = [[NSScrollView alloc] initWithFrame:NSZeroRect];
    _queueScroll.borderType = NSNoBorder;
    _queueScroll.drawsBackground = NO;
    _queueScroll.hasVerticalScroller = YES;
    _queueScroll.autohidesScrollers = YES;
    [self addSubview:_queueScroll];
    _suggestView = [[NSView alloc] initWithFrame:NSZeroRect];
    [self addSubview:_suggestView];
    _editingLabel = plyComposerLabel(@"Editing queued message", 12, NSColor.secondaryLabelColor);
    _cancelEditButton = plyComposerButton(@"Cancel", nil, @"Cancel queue edit", self, @selector(cancelEdit:));
    [self addSubview:_editingLabel];
    [self addSubview:_cancelEditButton];
    [self registerForDraggedTypes:@[NSPasteboardTypeFileURL, NSPasteboardTypePNG, NSPasteboardTypeTIFF]];
    return self;
}
- (instancetype)init { return [self initWithFrame:NSZeroRect]; }
- (BOOL)acceptsFirstResponder { return YES; }
- (void)focusEditor { [self.window makeFirstResponder:self.editor]; }
- (void)emit:(NSDictionary *)event { if (self.submit) self.submit(event); }
- (void)drawRect:(NSRect)dirty {
    [super drawRect:dirty];
    if (self.dragging) {
        [NSColor.controlAccentColor setStroke];
        NSBezierPath *path = [NSBezierPath bezierPathWithRoundedRect:NSInsetRect(self.bounds, 2, 2) xRadius:14 yRadius:14];
        path.lineWidth = 2;
        [path stroke];
    }
}
- (NSDragOperation)draggingEntered:(id<NSDraggingInfo>)sender {
    if (self.state[@"disabled"] && [self.state[@"disabled"] boolValue]) return NSDragOperationNone;
    if ([sender.draggingPasteboard canReadObjectForClasses:@[NSURL.class]
        options:@{NSPasteboardURLReadingFileURLsOnlyKey:@YES}] || [NSImage canInitWithPasteboard:sender.draggingPasteboard]) {
        self.dragging = YES;
        [self setNeedsDisplay:YES];
        return NSDragOperationCopy;
    }
    return NSDragOperationNone;
}
- (void)draggingExited:(id<NSDraggingInfo>)sender { self.dragging = NO; [self setNeedsDisplay:YES]; }
- (BOOL)performDragOperation:(id<NSDraggingInfo>)sender {
    self.dragging = NO;
    [self setNeedsDisplay:YES];
    return [self takePasteboard:sender.draggingPasteboard];
}
- (CGFloat)queueHeight {
    return self.queue.count ? MIN(self.queue.count, 3) * 34 + 4 : 0;
}
- (CGFloat)suggestionHeight {
    return self.suggestions.count ? MIN(self.suggestions.count, 5) * 29 + 8 : 0;
}
- (CGFloat)chipHeight { return self.attachments.count ? 32 : 0; }
- (CGFloat)preferredHeight {
    return [self queueHeight] + [self suggestionHeight] + (self.editingIndex >= 0 ? 30 : 0)
        + 10 + self.editorHeight + [self chipHeight] + 36 + 10 + 31 + 4;
}
- (void)notifyLayout {
    [self arrangeComposer];
    CGFloat height = [self preferredHeight];
    if (fabs(height - self.lastHeight) > .5) {
        self.lastHeight = height;
        if (self.relayout) self.relayout();
    }
}
- (void)setFrameSize:(NSSize)size {
    [super setFrameSize:size];
    if (fabs(size.width - self.lastWidth) > .5) {
        self.lastWidth = size.width;
        [self arrangeComposer];
        [self measureEditor];
    }
}
- (void)layout {
    [super layout];
    [self arrangeComposer];
}
- (void)arrangeComposer {
    CGFloat w = MAX(0, self.bounds.size.width), y = 0;
    CGFloat qh = [self queueHeight], sh = [self suggestionHeight];
    self.queueScroll.hidden = qh == 0;
    self.queueScroll.frame = NSMakeRect(0, y, w, qh);
    y += qh;
    self.suggestView.hidden = sh == 0;
    self.suggestView.frame = NSMakeRect(0, y, w, sh);
    y += sh;
    BOOL editing = self.editingIndex >= 0;
    self.editingLabel.hidden = self.cancelEditButton.hidden = !editing;
    if (editing) {
        self.editingLabel.frame = NSMakeRect(10, y + 6, MAX(0, w - 85), 19);
        self.cancelEditButton.frame = NSMakeRect(MAX(0, w - 65), y + 2, 60, 26);
        y += 30;
    }
    CGFloat chip = [self chipHeight];
    CGFloat surfaceH = 10 + self.editorHeight + chip + 36 + 10;
    self.surface.frame = NSMakeRect(0, y, w, surfaceH);
    self.editorScroll.frame = NSMakeRect(12, 9, MAX(0, w - 24), self.editorHeight);
    self.editor.frame = NSMakeRect(0, 0, MAX(0, self.editorScroll.contentSize.width),
                                   MAX(self.editorHeight, self.editor.frame.size.height));
    self.chipScroll.hidden = !chip;
    self.chipScroll.frame = NSMakeRect(10, 10 + self.editorHeight, MAX(0, w - 20), chip);
    CGFloat by = 10 + self.editorHeight + chip + 2;
    self.attachButton.frame = NSMakeRect(8, by, 30, 30);
    BOOL compact = w < 365;
    CGFloat right = MAX(0, w - 8);
    right -= 32; self.sendButton.frame = NSMakeRect(right, by, 32, 30);
    self.stopButton.hidden = ![self.state[@"running"] boolValue];
    if (!self.stopButton.hidden) {
        right -= 30; self.stopButton.frame = NSMakeRect(right, by, 30, 30);
    }
    right -= 30; self.voiceButton.frame = NSMakeRect(right, by, 30, 30);
    right -= 30; self.moreButton.frame = NSMakeRect(right, by, 30, 30);
    CGFloat mw = MIN(compact ? 100 : 165, MAX(0, right - 41));
    self.modelButton.frame = NSMakeRect(40, by, mw, 30);
    CGFloat ew = MIN(75, MAX(0, right - 42 - mw));
    self.effortButton.hidden = compact || ew < 38;
    self.effortButton.frame = NSMakeRect(40 + mw, by, ew, 30);
    self.modelButton.hidden = mw < 35;
    y += surfaceH;
    CGFloat footW = MAX(0, w - 4);
    CGFloat dw = MIN(180, MAX(48, footW * (compact ? .53 : .42)));
    self.directoryButton.frame = NSMakeRect(2, y + 3, dw, 25);
    CGFloat pw = MIN(110, MAX(0, footW - dw - 5));
    self.permissionButton.hidden = pw < 45;
    self.permissionButton.frame = NSMakeRect(dw + 3, y + 3, pw, 25);
    CGFloat lx = dw + pw + 6;
    self.usageLabel.hidden = compact || footW - lx < 45;
    self.usageLabel.frame = NSMakeRect(lx, y + 7, MAX(0, footW - lx), 17);
}
- (void)measureEditor {
    if (!self.editor || self.changing) return;
    NSLayoutManager *layout = self.editor.layoutManager;
    [layout ensureLayoutForTextContainer:self.editor.textContainer];
    CGFloat h = ceil([layout usedRectForTextContainer:self.editor.textContainer].size.height + 6);
    CGFloat next = MIN(126, MAX(40, h));
    if (fabs(next - self.editorHeight) > .5) {
        self.editorHeight = next;
        [self notifyLayout];
    }
}
- (void)rebuildChips {
    PlyComposerFlippedView *doc = [[PlyComposerFlippedView alloc] initWithFrame:NSZeroRect];
    __block CGFloat x = 0;
    [self.attachments enumerateObjectsUsingBlock:^(NSString *path, NSUInteger idx, __unused BOOL *stop) {
        NSString *name = path.lastPathComponent ?: path;
        PlyComposerButton *chip = plyComposerButton([name stringByAppendingString:@"  ×"], nil,
            [@"Remove attachment " stringByAppendingString:path], self, @selector(removeAttachment:));
        chip.tag = idx;
        chip.selectedTint = YES;
        chip.font = [NSFont systemFontOfSize:11 weight:NSFontWeightMedium];
        CGFloat width = plyComposerButtonWidth(chip, 185);
        chip.frame = NSMakeRect(x, 2, width, 25);
        [doc addSubview:chip];
        x += width + 5;
    }];
    doc.frame = NSMakeRect(0, 0, MAX(x, self.chipScroll.contentSize.width), 29);
    self.chipScroll.documentView = doc;
}
- (void)rebuildQueue {
    PlyComposerFlippedView *doc = [[PlyComposerFlippedView alloc] initWithFrame:NSZeroRect];
    CGFloat w = MAX(0, self.bounds.size.width);
    [self.queue enumerateObjectsUsingBlock:^(NSDictionary *item, NSUInteger idx, __unused BOOL *stop) {
        CGFloat y = idx * 34 + 2;
        NSTextField *label = plyComposerLabel(plyComposerString(item[@"text"]), 12, NSColor.labelColor);
        label.frame = NSMakeRect(10, y + 6, MAX(0, w - 153), 20);
        label.toolTip = plyComposerString(item[@"text"]);
        [doc addSubview:label];
        NSArray *icons = @[@"pencil", @"chevron.up", @"chevron.down", @"xmark"];
        NSArray *tips = @[@"Edit queued message", @"Move queued message up", @"Move queued message down", @"Remove queued message"];
        for (NSUInteger op = 0; op < icons.count; op++) {
            PlyComposerButton *button = plyComposerButton(@"", icons[op], tips[op], self, @selector(queueAction:));
            button.tag = (NSInteger)(idx * 4 + op);
            button.enabled = !(op == 1 && idx == 0) && !(op == 2 && idx + 1 == self.queue.count);
            button.frame = NSMakeRect(MAX(0, w - 139) + op * 32, y, 29, 28);
            [doc addSubview:button];
        }
    }];
    doc.frame = NSMakeRect(0, 0, w, self.queue.count * 34 + 4);
    self.queueScroll.documentView = doc;
}
- (void)rebuildSuggestions {
    for (NSView *view in self.suggestView.subviews.copy) [view removeFromSuperview];
    CGFloat w = self.bounds.size.width;
    for (NSUInteger i = 0; i < MIN(self.suggestions.count, 5); i++) {
        NSDictionary *s = self.suggestions[i];
        NSString *title = plyComposerString(s[@"title"]);
        NSString *detail = plyComposerString(s[@"detail"]);
        NSString *display = detail.length ? [NSString stringWithFormat:@"%@   ·   %@", title, detail] : title;
        PlyComposerButton *button = plyComposerButton(display, nil, display, self, @selector(selectSuggestion:));
        button.alignment = NSTextAlignmentLeft;
        button.tag = i;
        button.selectedTint = ((NSInteger)i == self.suggestionIndex);
        button.frame = NSMakeRect(4, 4 + i * 29, MAX(0, w - 8), 27);
        [self.suggestView addSubview:button];
    }
}
- (void)apply:(NSDictionary *)model {
    if (![model isKindOfClass:NSDictionary.class]) return;
    NSString *key = plyComposerString(model[@"key"]);
    BOOL newKey = !self.conversationKey || ![self.conversationKey isEqual:key];
    BOOL revisionChanged = !newKey && ![(self.state[@"draftRevision"] ?: @0) isEqual:(model[@"draftRevision"] ?: @0)];
    NSArray *incomingQueue = plyComposerArray(model[@"queue"]);
    BOOL queueChanged = ![self.queue isEqual:incomingQueue];
    self.state = [model mutableCopy];
    if (newKey || revisionChanged) {
        self.conversationKey = key;
        self.history = self.historyByKey[key] ?: @[];
        self.historyIndex = -1;
        self.historyDraft = nil;
        self.editingIndex = -1;
        self.savedDraft = nil;
        self.savedAttachments = nil;
        self.attachments = [plyComposerArray(model[@"attachments"]) mutableCopy];
        self.changing = YES;
        self.editor.string = plyComposerString(model[@"draft"]);
        [self.editor setSelectedRange:NSMakeRange(self.editor.string.length, 0)];
        self.changing = NO;
        self.suggestions = @[];
        self.suggestRange = NSMakeRange(NSNotFound, 0);
        [self rebuildChips];
        [self measureEditor];
        [self.editor setNeedsDisplay:YES];
    }
    if (queueChanged || newKey || revisionChanged) {
        self.queue = [incomingQueue mutableCopy];
        if (!newKey && self.editingIndex >= 0 && (NSUInteger)self.editingIndex >= self.queue.count) [self cancelEdit:nil];
        [self rebuildQueue];
    }
    NSString *modelName = plyComposerString(model[@"model"]);
    for (NSDictionary *entry in plyComposerArray(model[@"models"])) {
        if ([entry[@"model"] isEqual:modelName] || [entry[@"id"] isEqual:modelName]) {
            modelName = plyComposerString(entry[@"displayName"]).length ? entry[@"displayName"] : modelName;
            break;
        }
    }
    self.modelButton.title = modelName.length ? modelName : @"Model";
    NSString *effort = plyComposerString(model[@"effort"]);
    self.effortButton.title = effort.length ? effort.capitalizedString : @"Effort";
    NSString *cwd = plyComposerString(model[@"cwd"]);
    self.directoryButton.title = cwd.length ? (cwd.lastPathComponent.length ? cwd.lastPathComponent : cwd) : @"Directory";
    self.directoryButton.toolTip = cwd.length ? cwd : @"Choose working directory";
    self.directoryButton.accessibilityLabel = self.directoryButton.toolTip;
    self.permissionButton.title = plyComposerString(model[@"permission"]).length ? model[@"permission"] : @"Default";
    NSMutableArray *status = [NSMutableArray array];
    for (NSString *s in @[plyComposerString(model[@"usage"]), plyComposerString(model[@"limits"])])
        if (s.length) [status addObject:s];
    self.usageLabel.stringValue = [status componentsJoinedByString:@" · "];
    self.usageLabel.toolTip = self.usageLabel.stringValue;
    BOOL running = [model[@"running"] boolValue], disabled = [model[@"disabled"] boolValue];
    self.editor.editable = !disabled;
    for (NSButton *button in @[self.attachButton,self.modelButton,self.effortButton,self.moreButton,self.voiceButton,
                               self.directoryButton,self.permissionButton,self.stopButton,self.sendButton])
        button.enabled = !disabled;
    self.sendButton.toolTip = self.editingIndex >= 0 ? @"Save queued message" : running ? @"Queue message" : @"Send message";
    self.sendButton.accessibilityLabel = self.sendButton.toolTip;
    self.sendButton.image = [NSImage imageWithSystemSymbolName:self.editingIndex >= 0 ? @"checkmark.circle.fill" :
        running ? @"arrow.down.circle.fill" : @"arrow.up.circle.fill" accessibilityDescription:self.sendButton.toolTip];
    self.sendButton.enabled = !disabled && ([self.editor.string stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].length > 0 || self.attachments.count > 0);
    self.modelButton.selectedTint = [model[@"plan"] boolValue];
    [self notifyLayout];
}
- (void)updateSend {
    BOOL enabled = ![self.state[@"disabled"] boolValue] &&
        ([self.editor.string stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].length || self.attachments.count);
    self.sendButton.enabled = enabled;
}
- (void)emitDraft {
    [self emit:@{@"action":@"draft", @"text":self.editor.string ?: @"", @"attachments":self.attachments.copy}];
}
- (void)changed {
    if (self.changing) return;
    self.historyIndex = -1;
    [self measureEditor];
    [self updateSuggestions];
    [self updateSend];
    if (self.editingIndex < 0) [self emitDraft];
}
- (void)textDidChange:(NSNotification *)notification {
    [self changed];
}
- (void)textViewDidChangeSelection:(NSNotification *)notification {
    if (!self.changing) [self updateSuggestions];
}
- (void)replaceEditor:(NSString *)text attachments:(NSArray *)paths {
    self.changing = YES;
    self.editor.string = text ?: @"";
    [self.editor setSelectedRange:NSMakeRange(self.editor.string.length, 0)];
    self.attachments = [plyComposerArray(paths) mutableCopy];
    self.changing = NO;
    [self rebuildChips];
    [self measureEditor];
    [self updateSend];
    [self updateSuggestions];
    [self notifyLayout];
    [self.editor setNeedsDisplay:YES];
}
- (NSArray *)slashCommands {
    return @[
        @{@"title":@"/new", @"detail":@"New conversation"},
        @{@"title":@"/history", @"detail":@"Conversation history"},
        @{@"title":@"/directory", @"detail":@"Choose working directory"},
        @{@"title":@"/model", @"detail":@"Choose model"},
        @{@"title":@"/effort", @"detail":@"Choose reasoning effort"},
        @{@"title":@"/permission", @"detail":@"Choose permission mode"},
        @{@"title":@"/plan", @"detail":@"Toggle plan mode"},
        @{@"title":@"/fast", @"detail":@"Toggle fast mode"},
        @{@"title":@"/clear", @"detail":@"Clear draft"},
        @{@"title":@"/stop", @"detail":@"Stop current turn"}
    ];
}
- (void)loadFilesForRoot:(NSString *)root {
    if (!root.length || [self.fileCacheRoot isEqual:root]) return;
    self.fileCacheRoot = root;
    self.fileCache = @[];
    self.fileCacheTime = nil;
    __weak PlyAgentComposer *weakSelf = self;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
        @autoreleasepool {
            NSURL *url = [NSURL fileURLWithPath:root isDirectory:YES];
            NSDirectoryEnumerator<NSURL *> *enumerator = [NSFileManager.defaultManager
                enumeratorAtURL:url includingPropertiesForKeys:@[NSURLIsDirectoryKey, NSURLIsPackageKey]
                options:NSDirectoryEnumerationSkipsHiddenFiles | NSDirectoryEnumerationSkipsPackageDescendants
                errorHandler:^BOOL(__unused NSURL *u, __unused NSError *error) { return YES; }];
            NSMutableArray *files = [NSMutableArray array];
            NSUInteger seen = 0;
            for (NSURL *entry in enumerator) {
                if (++seen > 3000) break;
                NSNumber *isDir = nil;
                [entry getResourceValue:&isDir forKey:NSURLIsDirectoryKey error:nil];
                if (enumerator.level >= 3 && isDir.boolValue) [enumerator skipDescendants];
                NSString *path = entry.path;
                NSString *relative = path.length > root.length
                    ? [path substringFromIndex:root.length + ([root hasSuffix:@"/"] ? 0 : 1)] : path;
                if (relative.length) [files addObject:@{@"path":path, @"title":relative,
                    @"detail":isDir.boolValue ? @"Folder" : @"File"}];
            }
            dispatch_async(dispatch_get_main_queue(), ^{
                PlyAgentComposer *strongSelf = weakSelf;
                if (!strongSelf || ![strongSelf.fileCacheRoot isEqual:root]) return;
                strongSelf.fileCache = files;
                strongSelf.fileCacheTime = NSDate.date;
                [strongSelf updateSuggestions];
            });
        }
    });
}
- (void)updateSuggestions {
    if (!self.editor || self.changing || [self.state[@"disabled"] boolValue]) return;
    NSString *text = [self.editor.string copy] ?: @"";
    NSRange selection = self.editor.selectedRange;
    if (selection.length || selection.location > text.length) { [self setComposerSuggestions:@[] range:NSMakeRange(NSNotFound, 0) prefix:@""]; return; }
    NSUInteger end = selection.location, start = end;
    NSCharacterSet *space = NSCharacterSet.whitespaceAndNewlineCharacterSet;
    while (start && ![space characterIsMember:[text characterAtIndex:start - 1]]) start--;
    NSString *token = [text substringWithRange:NSMakeRange(start, end - start)];
    if (!token.length) { [self setComposerSuggestions:@[] range:NSMakeRange(NSNotFound, 0) prefix:@""]; return; }
    NSString *marker = [token substringToIndex:1];
    NSString *query = [token substringFromIndex:1];
    NSMutableArray *results = [NSMutableArray array];
    if ([marker isEqual:@"@"]) {
        NSString *root = plyComposerString(self.state[@"cwd"]);
        if (self.fileCacheTime && -[self.fileCacheTime timeIntervalSinceNow] > 15) self.fileCacheRoot = nil;
        [self loadFilesForRoot:root];
        for (NSDictionary *file in self.fileCache) {
            NSString *title = plyComposerString(file[@"title"]);
            if (!query.length || [title localizedCaseInsensitiveContainsString:query]) {
                NSMutableDictionary *item = [file mutableCopy];
                item[@"kind"] = @"file";
                [results addObject:item];
                if (results.count == 5) break;
            }
        }
    } else if ([marker isEqual:@"$"]) {
        for (NSDictionary *skill in plyComposerArray(self.state[@"skills"])) {
            if (skill[@"enabled"] && ![skill[@"enabled"] boolValue]) continue;
            NSString *name = plyComposerString(skill[@"name"]);
            if (!name.length || (query.length && ![name localizedCaseInsensitiveContainsString:query])) continue;
            NSString *detail = plyComposerString(skill[@"shortDescription"]);
            if (!detail.length) detail = plyComposerString(skill[@"description"]);
            [results addObject:@{@"kind":@"skill", @"title":name, @"detail":detail}];
            if (results.count == 5) break;
        }
    } else if ([marker isEqual:@"/"] && start == 0) {
        for (NSDictionary *command in [self slashCommands]) {
            if (query.length && ![command[@"title"] localizedCaseInsensitiveContainsString:token]) continue;
            NSMutableDictionary *item = [command mutableCopy];
            item[@"kind"] = @"command";
            [results addObject:item];
            if (results.count == 5) break;
        }
    }
    [self setComposerSuggestions:results range:NSMakeRange(start, end - start) prefix:token];
}
- (void)setComposerSuggestions:(NSArray *)items range:(NSRange)range prefix:(NSString *)prefix {
    BOOL same = [self.suggestions isEqual:items] && NSEqualRanges(self.suggestRange, range);
    if (same) return;
    self.suggestions = items;
    self.suggestRange = range;
    self.suggestPrefix = prefix;
    self.suggestionIndex = 0;
    [self rebuildSuggestions];
    [self notifyLayout];
}
- (void)selectSuggestion:(id)sender {
    NSInteger index = [sender tag];
    if (index < 0 || (NSUInteger)index >= self.suggestions.count) return;
    NSDictionary *item = self.suggestions[index];
    NSString *kind = item[@"kind"];
    if ([kind isEqual:@"command"]) {
        NSString *command = item[@"title"];
        [self replaceEditor:@"" attachments:self.attachments];
        [self emitDraft];
        [self runCommand:command];
        return;
    }
    NSString *insert = [kind isEqual:@"file"] ? [@"@" stringByAppendingString:item[@"title"]]
        : [@"$" stringByAppendingString:item[@"title"]];
    NSRange range = self.suggestRange;
    if (range.location == NSNotFound || NSMaxRange(range) > self.editor.string.length) return;
    [self.editor insertText:[insert stringByAppendingString:@" "] replacementRange:range];
    if ([kind isEqual:@"file"]) [self addPaths:@[item[@"path"]]];
    [self focusEditor];
}
- (void)runCommand:(NSString *)command {
    if ([command isEqual:@"/new"]) [self emit:@{@"action":@"new"}];
    else if ([command isEqual:@"/history"]) [self emit:@{@"action":@"history"}];
    else if ([command isEqual:@"/directory"]) [self directory:nil];
    else if ([command isEqual:@"/model"]) [self modelMenu:self.modelButton];
    else if ([command isEqual:@"/effort"]) [self effortMenu:self.effortButton];
    else if ([command isEqual:@"/permission"]) [self permissionMenu:self.permissionButton];
    else if ([command isEqual:@"/plan"]) [self changeOptions:@{@"plan":@(![self.state[@"plan"] boolValue])}];
    else if ([command isEqual:@"/fast"]) {
        if ([self supportsFast]) [self changeOptions:@{@"fast":@(![self.state[@"fast"] boolValue])}];
    } else if ([command isEqual:@"/stop"] && [self.state[@"running"] boolValue]) [self stop:nil];
}
- (BOOL)handleKey:(NSEvent *)event {
    if ([self.state[@"disabled"] boolValue]) return NO;
    NSEventModifierFlags flags = event.modifierFlags & NSEventModifierFlagDeviceIndependentFlagsMask;
    unsigned short key = event.keyCode;
    if ((key == 36 || key == 76) && !(flags & NSEventModifierFlagShift)) {
        if (self.suggestions.count && self.suggestionIndex >= 0 &&
            self.suggestPrefix.length && ![self.suggestPrefix hasPrefix:@"/"]) {
            [self selectSuggestion:(NSButton *)[self.suggestView.subviews objectAtIndex:self.suggestionIndex]];
        } else if (self.suggestions.count && [self.suggestPrefix hasPrefix:@"/"]) {
            NSDictionary *item = self.suggestions[self.suggestionIndex];
            if ([item[@"title"] isEqual:self.suggestPrefix])
                [self selectSuggestion:(NSButton *)[self.suggestView.subviews objectAtIndex:self.suggestionIndex]];
            else [self send:nil];
        } else {
            BOOL steer = (flags & (NSEventModifierFlagCommand | NSEventModifierFlagControl)) != 0;
            if ([self.state[@"running"] boolValue] && [NSUserDefaults.standardUserDefaults boolForKey:@"PlySteerOnReturn"])
                steer = !steer;
            [self send:steer ? self : nil];
        }
        return YES;
    }
    if (self.suggestions.count && (key == 126 || key == 125) && !(flags & NSEventModifierFlagOption)) {
        NSInteger count = MIN(self.suggestions.count, 5);
        self.suggestionIndex = (self.suggestionIndex + (key == 125 ? 1 : count - 1)) % count;
        [self rebuildSuggestions];
        return YES;
    }
    if (self.suggestions.count && key == 48) {
        [self selectSuggestion:(NSButton *)[self.suggestView.subviews objectAtIndex:self.suggestionIndex]];
        return YES;
    }
    if (self.suggestions.count && key == 53) {
        [self setComposerSuggestions:@[] range:NSMakeRange(NSNotFound, 0) prefix:@""];
        return YES;
    }
    if ((key == 126 || key == 125) && ((flags & NSEventModifierFlagOption) ||
        (self.editor.selectedRange.length == 0 && ![self.editor.string containsString:@"\n"] &&
         ((key == 126 && self.editor.selectedRange.location == 0) || self.historyIndex >= 0)))) {
        if (!self.history.count) return NO;
        if (self.historyIndex < 0) self.historyDraft = [self.editor.string copy];
        NSInteger next = self.historyIndex + (key == 126 ? 1 : -1);
        if (next >= (NSInteger)self.history.count) return YES;
        self.historyIndex = MAX(-1, next);
        NSString *value = self.historyIndex < 0 ? (self.historyDraft ?: @"") : self.history[self.historyIndex];
        self.changing = YES;
        self.editor.string = value;
        [self.editor setSelectedRange:NSMakeRange(value.length, 0)];
        self.changing = NO;
        [self measureEditor];
        [self updateSuggestions];
        [self updateSend];
        if (self.editingIndex < 0) [self emitDraft];
        return YES;
    }
    return NO;
}
- (void)send:(id)sender {
    if ([self.state[@"disabled"] boolValue] || !self.sendButton.enabled) return;
    NSString *text = [self.editor.string copy] ?: @"";
    NSArray *paths = self.attachments.copy;
    if (self.editingIndex >= 0) {
        if ((NSUInteger)self.editingIndex < self.queue.count) {
            self.queue[self.editingIndex] = @{@"text":text, @"attachments":paths};
            [self emit:@{@"action":@"queue", @"queue":self.queue.copy}];
        }
        [self cancelEdit:nil];
        return;
    }
    NSMutableArray *history = [self.history mutableCopy];
    if (![history.firstObject isEqual:text] && text.length) [history insertObject:text atIndex:0];
    if (history.count > 100) [history removeObjectsInRange:NSMakeRange(100, history.count - 100)];
    self.history = history;
    self.historyByKey[self.conversationKey ?: @""] = history;
    self.historyIndex = -1;
    self.historyDraft = nil;
    NSString *key = self.conversationKey;
    [self replaceEditor:@"" attachments:@[]];
    BOOL steer = sender == self && [self.state[@"running"] boolValue];
    [self emit:@{@"action":steer ? @"steer" : @"send", @"text":text, @"attachments":paths}];
    if ([key isEqual:self.conversationKey]) [self emitDraft];
    [self focusEditor];
}
- (void)queueAction:(NSButton *)sender {
    if ([self.state[@"disabled"] boolValue]) return;
    NSUInteger idx = (NSUInteger)sender.tag / 4, op = (NSUInteger)sender.tag % 4;
    if (idx >= self.queue.count) return;
    if (op == 0) {
        if (self.editingIndex >= 0) [self cancelEdit:nil];
        self.savedDraft = self.editor.string;
        self.savedAttachments = self.attachments.copy;
        self.editingIndex = idx;
        NSDictionary *entry = self.queue[idx];
        [self replaceEditor:plyComposerString(entry[@"text"]) attachments:plyComposerArray(entry[@"attachments"])];
        [self apply:self.state];
        [self focusEditor];
        return;
    }
    if (op == 1 || op == 2) {
        NSUInteger other = op == 1 ? idx - 1 : idx + 1;
        if ((op == 1 && idx == 0) || other >= self.queue.count) return;
        [self.queue exchangeObjectAtIndex:idx withObjectAtIndex:other];
        if (self.editingIndex == (NSInteger)idx) self.editingIndex = other;
        else if (self.editingIndex == (NSInteger)other) self.editingIndex = idx;
    } else {
        if (self.editingIndex == (NSInteger)idx) [self cancelEdit:nil];
        else if (self.editingIndex > (NSInteger)idx) self.editingIndex--;
        [self.queue removeObjectAtIndex:idx];
    }
    [self rebuildQueue];
    [self notifyLayout];
    [self emit:@{@"action":@"queue", @"queue":self.queue.copy}];
}
- (void)cancelEdit:(id)sender {
    if (self.editingIndex < 0) return;
    NSString *text = self.savedDraft ?: @"";
    NSArray *paths = self.savedAttachments ?: @[];
    self.editingIndex = -1;
    self.savedDraft = nil;
    self.savedAttachments = nil;
    [self replaceEditor:text attachments:paths];
    [self apply:self.state];
    [self focusEditor];
}
- (void)stop:(id)sender { [self emit:@{@"action":@"stop"}]; }
- (void)directory:(id)sender { [self emit:@{@"action":@"directory"}]; }
- (void)removeAttachment:(NSButton *)sender {
    if ([self.state[@"disabled"] boolValue] || (NSUInteger)sender.tag >= self.attachments.count) return;
    [self.attachments removeObjectAtIndex:sender.tag];
    [self rebuildChips];
    [self updateSend];
    [self notifyLayout];
    if (self.editingIndex < 0) [self emitDraft];
}
- (void)addPaths:(NSArray<NSString *> *)paths {
    if ([self.state[@"disabled"] boolValue]) return;
    BOOL changed = NO;
    for (NSString *path in paths) {
        if (![path isKindOfClass:NSString.class] || !path.isAbsolutePath || [self.attachments containsObject:path]) continue;
        [self.attachments addObject:path];
        changed = YES;
    }
    if (!changed) return;
    [self rebuildChips];
    [self updateSend];
    [self notifyLayout];
    if (self.editingIndex < 0) [self emitDraft];
}
- (NSURL *)newImageURL {
    NSURL *base = [NSFileManager.defaultManager URLsForDirectory:NSApplicationSupportDirectory inDomains:NSUserDomainMask].firstObject;
    if (!base) return nil;
    NSURL *dir = [[base URLByAppendingPathComponent:@"Ply" isDirectory:YES]
        URLByAppendingPathComponent:@"Agent Attachments" isDirectory:YES];
    if (![NSFileManager.defaultManager createDirectoryAtURL:dir withIntermediateDirectories:YES attributes:nil error:nil]) return nil;
    return [dir URLByAppendingPathComponent:[NSUUID.UUID.UUIDString stringByAppendingPathExtension:@"png"]];
}
- (BOOL)takePasteboard:(NSPasteboard *)board {
    if ([self.state[@"disabled"] boolValue]) return NO;
    NSArray<NSURL *> *urls = [board readObjectsForClasses:@[NSURL.class]
        options:@{NSPasteboardURLReadingFileURLsOnlyKey:@YES}];
    if (urls.count) {
        NSMutableArray *paths = [NSMutableArray array];
        for (NSURL *url in urls) if (url.isFileURL && url.path.length) [paths addObject:url.path];
        [self addPaths:paths];
        return paths.count > 0;
    }
    if (![NSImage canInitWithPasteboard:board]) return NO;
    NSImage *image = [[NSImage alloc] initWithPasteboard:board];
    NSBitmapImageRep *bitmap = image ? [NSBitmapImageRep imageRepWithData:image.TIFFRepresentation] : nil;
    NSData *png = [bitmap representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
    NSURL *url = [self newImageURL];
    if (!png || !url || ![png writeToURL:url options:NSDataWritingAtomic error:nil]) return NO;
    [self addPaths:@[url.path]];
    return YES;
}
- (void)chooseFiles:(id)sender {
    NSOpenPanel *panel = [NSOpenPanel openPanel];
    panel.canChooseFiles = YES;
    panel.canChooseDirectories = YES;
    panel.allowsMultipleSelection = YES;
    panel.directoryURL = [NSURL fileURLWithPath:plyComposerString(self.state[@"cwd"]) isDirectory:YES];
    NSString *key = self.conversationKey;
    __weak PlyAgentComposer *weakSelf = self;
    [panel beginSheetModalForWindow:self.window completionHandler:^(NSModalResponse result) {
        PlyAgentComposer *strongSelf = weakSelf;
        if (result != NSModalResponseOK || !strongSelf || ![strongSelf.conversationKey isEqual:key]) return;
        NSMutableArray *paths = [NSMutableArray array];
        for (NSURL *url in panel.URLs) if (url.isFileURL) [paths addObject:url.path];
        [strongSelf addPaths:paths];
    }];
}
- (void)captureScreen:(id)sender {
    NSURL *url = [self newImageURL];
    if (!url) return;
    NSTask *task = [[NSTask alloc] init];
    task.executableURL = [NSURL fileURLWithPath:@"/usr/sbin/screencapture"];
    task.arguments = @[@"-i", @"-x", url.path];
    NSString *key = self.conversationKey;
    __weak PlyAgentComposer *weakSelf = self;
    task.terminationHandler = ^(__unused NSTask *completed) {
        dispatch_async(dispatch_get_main_queue(), ^{
            PlyAgentComposer *strongSelf = weakSelf;
            if (![NSFileManager.defaultManager fileExistsAtPath:url.path]) return;
            if (strongSelf && [strongSelf.conversationKey isEqual:key] && ![strongSelf.state[@"disabled"] boolValue])
                [strongSelf addPaths:@[url.path]];
            else [NSFileManager.defaultManager removeItemAtURL:url error:nil];
        });
    };
    NSError *error = nil;
    if (![task launchAndReturnError:&error]) NSBeep();
}
- (void)pasteImage:(id)sender { [self takePasteboard:NSPasteboard.generalPasteboard]; }
- (void)dictate:(id)sender {
    [self focusEditor];
    SEL action = NSSelectorFromString(@"startDictation:");
    if (![NSApp sendAction:action to:nil from:self.editor]) {
        NSAlert *alert = [[NSAlert alloc] init];
        alert.messageText = @"Start dictation";
        alert.informativeText = @"Enable Dictation in System Settings → Keyboard, then use your configured Dictation shortcut.";
        [alert addButtonWithTitle:@"OK"];
        [alert beginSheetModalForWindow:self.window completionHandler:nil];
    }
}
- (void)menuChoice:(NSMenuItem *)item {
    void (^handler)(void) = item.representedObject;
    if (handler) handler();
}
- (void)addMenuItem:(NSMenu *)menu title:(NSString *)title checked:(BOOL)checked
            enabled:(BOOL)enabled handler:(void (^)(void))handler {
    NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:title action:@selector(menuChoice:) keyEquivalent:@""];
    item.target = self;
    item.state = checked ? NSControlStateValueOn : NSControlStateValueOff;
    item.enabled = enabled;
    item.representedObject = [handler copy];
    [menu addItem:item];
}
- (void)showComposerMenu:(NSMenu *)menu at:(NSView *)anchor {
    if (!anchor || anchor.hidden) anchor = self.moreButton;
    [menu popUpMenuPositioningItem:nil atLocation:NSMakePoint(0, 0) inView:anchor];
}
- (void)changeOptions:(NSDictionary *)updates {
    NSMutableDictionary *next = [self.state mutableCopy];
    [next addEntriesFromDictionary:updates];
    [self apply:next];
    [self emit:@{@"action":@"options", @"model":plyComposerString(next[@"model"]),
        @"effort":plyComposerString(next[@"effort"]), @"permission":plyComposerString(next[@"permission"]),
        @"plan":@([next[@"plan"] boolValue]), @"fast":@([next[@"fast"] boolValue])}];
}
- (NSDictionary *)selectedModel {
    NSString *model = plyComposerString(self.state[@"model"]);
    for (NSDictionary *entry in plyComposerArray(self.state[@"models"]))
        if ([entry[@"model"] isEqual:model] || [entry[@"id"] isEqual:model]) return entry;
    return @{};
}
- (BOOL)supportsFast {
    NSDictionary *model = [self selectedModel];
    if ([plyComposerArray(model[@"additionalSpeedTiers"]) containsObject:@"fast"]) return YES;
    for (NSDictionary *tier in plyComposerArray(model[@"serviceTiers"]))
        if ([tier[@"id"] isEqual:@"fast"]) return YES;
    return NO;
}
- (void)modelMenu:(id)sender {
    __weak PlyAgentComposer *weakSelf = self;
    NSMenu *menu = [[NSMenu alloc] initWithTitle:@"Model"];
    NSString *current = plyComposerString(self.state[@"model"]);
    for (NSDictionary *entry in plyComposerArray(self.state[@"models"])) {
        if ([entry[@"hidden"] boolValue]) continue;
        NSString *model = plyComposerString(entry[@"model"]);
        if (!model.length) model = plyComposerString(entry[@"id"]);
        if (!model.length) continue;
        NSString *name = plyComposerString(entry[@"displayName"]);
        [self addMenuItem:menu title:name.length ? name : model checked:[current isEqual:model] enabled:YES handler:^{
            NSString *effort = plyComposerString(weakSelf.state[@"effort"]);
            BOOL supported = NO;
            for (NSDictionary *option in plyComposerArray(entry[@"supportedReasoningEfforts"]))
                if ([option[@"reasoningEffort"] isEqual:effort]) supported = YES;
            if (!supported) effort = plyComposerString(entry[@"defaultReasoningEffort"]);
            NSMutableDictionary *updates = [@{@"model":model, @"effort":effort} mutableCopy];
            BOOL fast = [plyComposerArray(entry[@"additionalSpeedTiers"]) containsObject:@"fast"];
            for (NSDictionary *tier in plyComposerArray(entry[@"serviceTiers"])) if ([tier[@"id"] isEqual:@"fast"]) fast = YES;
            if (!fast) updates[@"fast"] = @NO;
            [weakSelf changeOptions:updates];
        }];
    }
    if (!menu.numberOfItems) [self addMenuItem:menu title:@"No models available" checked:NO enabled:NO handler:nil];
    [self showComposerMenu:menu at:self.modelButton];
}
- (void)effortMenu:(id)sender {
    __weak PlyAgentComposer *weakSelf = self;
    NSMenu *menu = [[NSMenu alloc] initWithTitle:@"Reasoning effort"];
    NSString *current = plyComposerString(self.state[@"effort"]);
    for (NSDictionary *option in plyComposerArray([self selectedModel][@"supportedReasoningEfforts"])) {
        NSString *effort = plyComposerString(option[@"reasoningEffort"]);
        if (!effort.length) continue;
        [self addMenuItem:menu title:effort.capitalizedString checked:[current isEqual:effort] enabled:YES handler:^{
            [weakSelf changeOptions:@{@"effort":effort}];
        }];
        menu.itemArray.lastObject.toolTip = plyComposerString(option[@"description"]);
    }
    if (!menu.numberOfItems) [self addMenuItem:menu title:@"No effort options available" checked:NO enabled:NO handler:nil];
    [self showComposerMenu:menu at:self.effortButton];
}
- (void)permissionMenu:(id)sender {
    __weak PlyAgentComposer *weakSelf = self;
    NSMenu *menu = [[NSMenu alloc] initWithTitle:@"Permission mode"];
    NSString *current = plyComposerString(self.state[@"permission"]);
    for (NSString *permission in @[@"Default", @"Read Only", @"Workspace Write"]) {
        [self addMenuItem:menu title:permission checked:[current isEqual:permission] enabled:YES handler:^{
            [weakSelf changeOptions:@{@"permission":permission}];
        }];
    }
    [self showComposerMenu:menu at:self.permissionButton];
}
- (void)optionsMenu:(id)sender {
    __weak PlyAgentComposer *weakSelf = self;
    NSMenu *menu = [[NSMenu alloc] initWithTitle:@"Composer options"];
    [self addMenuItem:menu title:@"Model…" checked:NO enabled:YES handler:^{ [weakSelf modelMenu:nil]; }];
    [self addMenuItem:menu title:@"Reasoning effort…" checked:NO enabled:YES handler:^{ [weakSelf effortMenu:nil]; }];
    [self addMenuItem:menu title:@"Permission mode…" checked:NO enabled:YES handler:^{ [weakSelf permissionMenu:nil]; }];
    [menu addItem:NSMenuItem.separatorItem];
    [self addMenuItem:menu title:@"Plan mode" checked:[self.state[@"plan"] boolValue] enabled:YES handler:^{
        [weakSelf changeOptions:@{@"plan":@(![weakSelf.state[@"plan"] boolValue])}];
    }];
    [self addMenuItem:menu title:@"Fast mode" checked:[self.state[@"fast"] boolValue] enabled:[self supportsFast] handler:^{
        [weakSelf changeOptions:@{@"fast":@(![weakSelf.state[@"fast"] boolValue])}];
    }];
    BOOL swap = [NSUserDefaults.standardUserDefaults boolForKey:@"PlySteerOnReturn"];
    [self addMenuItem:menu title:@"Return steers during a turn" checked:swap enabled:YES handler:^{
        [NSUserDefaults.standardUserDefaults setBool:!swap forKey:@"PlySteerOnReturn"];
    }];
    if (self.usageLabel.stringValue.length) {
        [menu addItem:NSMenuItem.separatorItem];
        [self addMenuItem:menu title:self.usageLabel.stringValue checked:NO enabled:NO handler:nil];
    }
    [self showComposerMenu:menu at:self.moreButton];
}
- (void)attach:(id)sender {
    __weak PlyAgentComposer *weakSelf = self;
    NSMenu *menu = [[NSMenu alloc] initWithTitle:@"Attach context"];
    [self addMenuItem:menu title:@"Files or folders…" checked:NO enabled:YES handler:^{ [weakSelf chooseFiles:nil]; }];
    [self addMenuItem:menu title:@"Take screenshot…" checked:NO enabled:YES handler:^{ [weakSelf captureScreen:nil]; }];
    [self addMenuItem:menu title:@"Paste image" checked:NO enabled:[NSImage canInitWithPasteboard:NSPasteboard.generalPasteboard]
             handler:^{ [weakSelf pasteImage:nil]; }];
    [self showComposerMenu:menu at:self.attachButton];
}
@end
