// Included by macos.m. The native field edits text. Chromium owns document
// matching, selection, scrolling and highlights, including cross-frame matches.
@interface RoamFind : NSView <NSSearchFieldDelegate>
@property int pane, total, current;
@property NSSearchField *field;
@property NSTextField *matchLabel;
@property NSButton *previous, *next, *done;
@end
static RoamFind *pageFind;
static void dismissFind(void);

@implementation RoamFind
- (NSButton *)button:(NSString *)symbol title:(NSString *)title code:(NSInteger)code {
    NSButton *button = [NSButton buttonWithImage:[NSImage imageWithSystemSymbolName:symbol
                           accessibilityDescription:title] target:self action:@selector(action:)];
    button.tag = code;
    button.bordered = NO;
    button.toolTip = button.accessibilityLabel = title;
    [self addSubview:button];
    return button;
}
- (instancetype)initWithFrame:(NSRect)frame {
    if (!(self = [super initWithFrame:frame])) return nil;
    self.wantsLayer = YES;
    self.layer.zPosition = 40;
    self.layer.cornerRadius = 16;
    self.layer.borderWidth = 1;
    self.layer.borderColor = [NSColor.labelColor colorWithAlphaComponent:0.14].CGColor;
    self.layer.shadowOpacity = 0.18;
    self.layer.shadowRadius = 10;
    self.layer.shadowOffset = CGSizeMake(0, -3);
    _field = [NSSearchField new];
    _field.placeholderString = _field.accessibilityLabel = @"Find on Page";
    _field.delegate = self;
    _field.recentsAutosaveName = nil;
    [self addSubview:_field];
    _matchLabel = [NSTextField labelWithString:@""];
    _matchLabel.alignment = NSTextAlignmentCenter;
    _matchLabel.font = [NSFont monospacedDigitSystemFontOfSize:11 weight:NSFontWeightRegular];
    _matchLabel.textColor = NSColor.secondaryLabelColor;
    [self addSubview:_matchLabel];
    _previous = [self button:@"chevron.up" title:@"Previous Match" code:142];
    _next = [self button:@"chevron.down" title:@"Next Match" code:141];
    _previous.enabled = _next.enabled = NO;
    _done = [self button:@"xmark" title:@"Close Find" code:143];
    return self;
}
- (void)layout {
    [super layout];
    CGFloat w = NSWidth(self.bounds);
    self.field.frame = NSMakeRect(10, 10, w-186, 24);
    self.matchLabel.frame = NSMakeRect(w-174, 14, 80, 16);
    self.previous.frame = NSMakeRect(w-94, 7, 28, 30);
    self.next.frame = NSMakeRect(w-66, 7, 28, 30);
    self.done.frame = NSMakeRect(w-36, 7, 28, 30);
}
- (void)action:(NSButton *)sender { emit((int)sender.tag, self.pane, 1); }
- (void)controlTextDidChange:(NSNotification *)note {
    if ([(NSTextView *)self.field.currentEditor hasMarkedText]) return;
    self.matchLabel.stringValue = @"";
    self.total = self.current = 0;
    self.next.enabled = self.previous.enabled = self.field.stringValue.length > 0;
    emit(140, self.pane, 1);
}
- (BOOL)control:(NSControl *)control textView:(NSTextView *)editor doCommandBySelector:(SEL)selector {
    if (editor.hasMarkedText) return NO;
    if (selector == @selector(insertNewline:) || selector == @selector(insertLineBreak:)) {
        emit((NSApp.currentEvent.modifierFlags & NSEventModifierFlagShift) ? 142 : 141, self.pane, 1);
        return YES;
    }
    return NO;
}
@end

static void positionFind(void) {
    if (!pageFind) return;
    NSView *parent = pageFind.superview;
    // Keep the search anchored to this page when panes resize or move. For
    // very small splits use the canvas bounds to keep the controls reachable.
    NSRect area = canvas.frame;
    NSRect page = area;
    for (RoamTile *tile in canvas.subviews) {
        if (tile.pane != pageFind.pane || tile.concealed) continue;
        NSView *body = tile.subviews.firstObject;
        if (body && !body.hidden) page = [parent convertRect:body.bounds fromView:body];
        break;
    }
    CGFloat inset = paneZoom ? 56 : 10;
    CGFloat width = MIN(MAX(292, NSWidth(page)-inset-10), 410);
    CGFloat x = MAX(NSMinX(area)+10, MIN(NSMaxX(page)-inset-width, NSMaxX(area)-width-10));
    CGFloat y = parent.isFlipped ? NSMinY(page)+8 : NSMaxY(page)-52;
    y = MAX(NSMinY(area)+8, MIN(y, NSMaxY(area)-52));
    NSRect frame = NSMakeRect(x, y, width, 44);
    if (!NSEqualRects(pageFind.frame, frame)) pageFind.frame = frame;
    pageFind.appearance = [NSAppearance appearanceNamed:darkUI ? NSAppearanceNameDarkAqua : NSAppearanceNameAqua];
    pageFind.layer.backgroundColor = [NSColor colorWithWhite:darkUI ? 0.16 : 1 alpha:1].CGColor;
}

static void setFindPane(int pane) {
    int previous = findPane;
    findPane = pane;
    for (RoamTile *tile in canvas.subviews)
        if (tile.webWindow && (tile.pane == previous || tile.pane == pane)) syncDock(tile);
}

void roam_find_show(int pane) {
    if (pageFind && pageFind.pane != pane) dismissFind();
    if (!pageFind) {
        pageFind = [[RoamFind alloc] initWithFrame:NSMakeRect(0,0,410,44)];
        pageFind.pane = pane;
        setFindPane(pane);
        [root() addSubview:pageFind];
        positionFind();
        animate(pageFind.layer, @"opacity", @0, @1, duration * 0.45);
    }
    if (!pageFind.window.isKeyWindow) [pageFind.window makeKeyWindow];
    [pageFind.field selectText:nil];
}

const char *roam_find_query(int pane) {
    return pageFind && pageFind.pane == pane ? pageFind.field.stringValue.UTF8String : NULL;
}

void roam_find_hide(int pane) {
    if (pageFind && pageFind.pane == pane) {
        [pageFind removeFromSuperview];
        pageFind = nil;
        setFindPane(-1);
    }
}

void roam_find_result(int pane, int current, int total) {
    if (!pageFind || pageFind.pane != pane || !pageFind.field.stringValue.length) return;
    if (total >= 0) pageFind.total = total;
    if (current >= 0) pageFind.current = current;
    if (!pageFind.total)
        pageFind.matchLabel.stringValue = @"No results";
    else if (pageFind.current <= 0 || pageFind.current > pageFind.total)
        pageFind.matchLabel.stringValue = [NSString stringWithFormat:pageFind.total == 1
            ? @"%d match" : @"%d matches", pageFind.total];
    else
        pageFind.matchLabel.stringValue = [NSString stringWithFormat:@"%d of %d", pageFind.current, pageFind.total];
    pageFind.next.enabled = pageFind.previous.enabled = pageFind.total > 0;
}

static void dismissFind(void) {
    if (!pageFind) return;
    emit(144, pageFind.pane, 0);
    roam_find_hide(pageFind.pane);
}

// The loopback fixture uses the same native field and CEF callback as a live search.
int roam_find_probe(int pane, int step) {
    if (step == 6) {
        if (pageFind) return -1;
        for (RoamTile *tile in canvas.subviews) {
            if (tile.pane != pane) continue;
            NSView *body = tile.webWindow ? tile.dockedWindow.contentView : tile;
            id focus = body.window.firstResponder;
            if ([focus isKindOfClass:NSView.class] && [focus isDescendantOf:body]) return 1;
        }
        return 0;
    }
    if (!pageFind || pageFind.pane != pane || !pageFind.field.currentEditor || pageFind.window.firstResponder != pageFind.field.currentEditor ||
        !NSContainsRect(canvas.frame, pageFind.frame)) return -1;
    if (step == 0 || step == -1) {
        pageFind.field.stringValue = step == 0 ? @"Roam scrolling test 99" : @"no-such-roam-match";
        pageFind.total = pageFind.current = 0;
        pageFind.matchLabel.stringValue = @"";
        return 0;
    }
    if (step == 5) return [pageFind.matchLabel.stringValue isEqual:@"No results"] &&
        !pageFind.next.enabled && !pageFind.previous.enabled;
    return pageFind.total == 11 ? (step == 1 ? pageFind.total : pageFind.current) : 0;
}
