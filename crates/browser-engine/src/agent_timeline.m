// Native, selectable conversation history. The caller owns the model and supplies
// raw Codex turns. Views are reconciled by item identity as deltas arrive.
#import <AppKit/AppKit.h>

static NSString *plyTLString(id value) {
    return [value isKindOfClass:NSString.class] ? value : @"";
}
static NSArray *plyTLArray(id value) {
    return [value isKindOfClass:NSArray.class] ? value : @[];
}
static NSDictionary *plyTLDict(id value) {
    return [value isKindOfClass:NSDictionary.class] ? value : @{};
}
static NSString *plyTLJSON(id value) {
    if (!value || value == NSNull.null) return @"";
    if ([value isKindOfClass:NSString.class]) return value;
    if (![NSJSONSerialization isValidJSONObject:value]) return [value description];
    NSData *data = [NSJSONSerialization dataWithJSONObject:value
        options:NSJSONWritingPrettyPrinted | NSJSONWritingSortedKeys error:nil];
    return data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : @"";
}
static NSFont *plyTLFont(BOOL mono, CGFloat size) {
    return mono ? [NSFont monospacedSystemFontOfSize:size weight:NSFontWeightRegular]
                : [NSFont systemFontOfSize:size];
}
static NSMutableAttributedString *plyTLMarkdown(NSString *source, CGFloat scale) {
    NSMutableAttributedString *out = [NSMutableAttributedString new];
    NSFont *normal = plyTLFont(NO, 14 * scale), *mono = plyTLFont(YES, 12 * scale);
    NSDictionary *base = @{NSFontAttributeName:normal, NSForegroundColorAttributeName:NSColor.labelColor};
    NSAttributedStringMarkdownParsingOptions *options = [NSAttributedStringMarkdownParsingOptions new];
    options.interpretedSyntax = NSAttributedStringMarkdownInterpretedSyntaxInlineOnlyPreservingWhitespace;
    BOOL fenced = NO;
    NSArray *lines = [source componentsSeparatedByString:@"\n"];
    for (NSUInteger i = 0; i < lines.count; i++) {
        NSString *line = lines[i];
        NSString *trim = [line stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
        if ([trim hasPrefix:@"```"] || [trim hasPrefix:@"~~~"]) {
            fenced = !fenced;
            continue;
        }
        NSMutableAttributedString *part;
        if (fenced) {
            part = [[NSMutableAttributedString alloc] initWithString:line attributes:@{
                NSFontAttributeName:mono, NSForegroundColorAttributeName:NSColor.labelColor,
                NSBackgroundColorAttributeName:[NSColor quaternaryLabelColor]}];
        } else {
            CGFloat size = 14;
            NSUInteger heading = 0;
            while (heading < trim.length && heading < 6 && [trim characterAtIndex:heading] == '#') heading++;
            if (heading && heading < trim.length && [trim characterAtIndex:heading] == ' ') {
                line = [trim substringFromIndex:heading + 1];
                size = heading == 1 ? 20 : heading == 2 ? 17 : 15;
            } else if ([trim hasPrefix:@"- "] || [trim hasPrefix:@"* "]) {
                NSRange r = [line rangeOfString:trim];
                if (r.location != NSNotFound)
                    line = [line stringByReplacingCharactersInRange:NSMakeRange(r.location, 2) withString:@"•  "];
            } else if ([trim hasPrefix:@"> "]) {
                line = [@"│  " stringByAppendingString:[trim substringFromIndex:2]];
            }
            NSCharacterSet *markup = [NSCharacterSet characterSetWithCharactersInString:@"*_[]`~\\<"];
            NSAttributedString *parsed = [line rangeOfCharacterFromSet:markup].location == NSNotFound ? nil :
                [[NSAttributedString alloc] initWithMarkdownString:line options:options baseURL:nil error:nil];
            part = [[NSMutableAttributedString alloc] initWithAttributedString:parsed ?:
                [[NSAttributedString alloc] initWithString:line]];
            if (part.length) {
                [part addAttribute:NSFontAttributeName value:heading && size != 14
                    ? [NSFont systemFontOfSize:size * scale weight:NSFontWeightSemibold] : normal
                    range:NSMakeRange(0, part.length)];
                [part addAttribute:NSForegroundColorAttributeName value:NSColor.labelColor
                    range:NSMakeRange(0, part.length)];
                [part enumerateAttribute:NSInlinePresentationIntentAttributeName
                    inRange:NSMakeRange(0, part.length) options:0
                    usingBlock:^(NSNumber *intent, NSRange range, __unused BOOL *stop) {
                    NSUInteger flags = intent.unsignedIntegerValue;
                    NSFont *font = heading && size != 14 ? [NSFont systemFontOfSize:size * scale weight:NSFontWeightSemibold] : normal;
                    if (flags & NSInlinePresentationIntentCode) font = mono;
                    if (flags & NSInlinePresentationIntentStronglyEmphasized)
                        font = [NSFontManager.sharedFontManager convertFont:font toHaveTrait:NSBoldFontMask];
                    if (flags & NSInlinePresentationIntentEmphasized)
                        font = [NSFontManager.sharedFontManager convertFont:font toHaveTrait:NSItalicFontMask];
                    [part addAttribute:NSFontAttributeName value:font range:range];
                    if (flags & NSInlinePresentationIntentCode)
                        [part addAttribute:NSBackgroundColorAttributeName value:NSColor.quaternaryLabelColor range:range];
                    if (flags & NSInlinePresentationIntentStrikethrough)
                        [part addAttribute:NSStrikethroughStyleAttributeName value:@1 range:range];
                }];
            }
        }
        [out appendAttributedString:part];
        if (i + 1 < lines.count) [out appendAttributedString:[[NSAttributedString alloc] initWithString:@"\n" attributes:base]];
    }
    return out;
}
static NSAttributedString *plyTLCode(NSString *source, BOOL diff, CGFloat scale) {
    NSMutableAttributedString *out = [NSMutableAttributedString new];
    NSArray *lines = [source componentsSeparatedByString:@"\n"];
    NSDictionary *base = @{NSFontAttributeName:plyTLFont(YES, 12 * scale),
                            NSForegroundColorAttributeName:NSColor.secondaryLabelColor};
    for (NSUInteger i = 0; i < lines.count; i++) {
        NSString *line = lines[i];
        NSColor *color = NSColor.secondaryLabelColor;
        if (diff && [line hasPrefix:@"+"] && ![line hasPrefix:@"+++"])
            color = NSColor.systemGreenColor;
        if (diff && [line hasPrefix:@"-"] && ![line hasPrefix:@"---"])
            color = NSColor.systemRedColor;
        if (diff && [line hasPrefix:@"@@"]) color = NSColor.systemBlueColor;
        NSMutableDictionary *attrs = [base mutableCopy];
        attrs[NSForegroundColorAttributeName] = color;
        [out appendAttributedString:[[NSAttributedString alloc] initWithString:line attributes:attrs]];
        if (i + 1 < lines.count)
            [out appendAttributedString:[[NSAttributedString alloc] initWithString:@"\n" attributes:base]];
    }
    return out;
}

@interface PlyTLButton : NSButton
@property(nonatomic, copy) void (^invoke)(void);
@end
@implementation PlyTLButton
- (instancetype)initWithFrame:(NSRect)frame {
    if ((self = [super initWithFrame:frame])) {
        self.bordered = NO;
        self.buttonType = NSButtonTypeMomentaryPushIn;
        self.bezelStyle = NSBezelStyleInline;
        self.font = [NSFont systemFontOfSize:12 weight:NSFontWeightMedium];
        self.contentTintColor = NSColor.secondaryLabelColor;
        self.imagePosition = NSImageLeft;
        self.alignment = NSTextAlignmentLeft;
        self.cell.lineBreakMode = NSLineBreakByTruncatingTail;
        self.target = self;
        self.action = @selector(activated:);
    }
    return self;
}
- (void)activated:(id)sender { if (self.invoke) self.invoke(); }
@end

@interface PlyTLRow : NSView
@property(nonatomic, copy) NSDictionary *descriptor;
@property(nonatomic, strong) NSTextView *text;
@property(nonatomic, strong) PlyTLButton *header;
@property(nonatomic, strong) NSMutableArray<PlyTLButton *> *links;
@property(nonatomic, copy) void (^toggle)(NSString *);
@property(nonatomic, copy) void (^openThread)(NSString *);
- (void)configure:(NSDictionary *)descriptor;
- (CGFloat)placeAtWidth:(CGFloat)width;
@end
@implementation PlyTLRow
- (BOOL)isFlipped { return YES; }
- (NSTextView *)makeText {
    NSTextView *view = [[NSTextView alloc] initWithFrame:NSZeroRect];
    view.editable = NO;
    view.selectable = YES;
    view.drawsBackground = NO;
    view.richText = YES;
    view.textContainerInset = NSZeroSize;
    view.textContainer.lineFragmentPadding = 0;
    view.textContainer.widthTracksTextView = YES;
    view.textContainer.heightTracksTextView = NO;
    view.horizontallyResizable = NO;
    view.verticallyResizable = NO;
    view.linkTextAttributes = @{NSForegroundColorAttributeName:NSColor.linkColor,
                                NSUnderlineStyleAttributeName:@1};
    [self addSubview:view];
    return view;
}
- (void)configure:(NSDictionary *)descriptor {
    if ([self.descriptor isEqual:descriptor]) return;
    NSString *oldKind = self.descriptor[@"kind"], *newKind = descriptor[@"kind"];
    CGFloat scale = [descriptor[@"scale"] doubleValue] ?: 1;
    if (self.text && [oldKind isEqual:newKind] &&
        ([newKind isEqual:@"message"] || [newKind isEqual:@"user"])) {
        NSArray *selection = self.text.selectedRanges;
        NSString *body = plyTLString(descriptor[@"body"]);
        NSAttributedString *content = [newKind isEqual:@"user"]
            ? [[NSAttributedString alloc] initWithString:body attributes:@{
                NSFontAttributeName:plyTLFont(NO, 14 * scale), NSForegroundColorAttributeName:NSColor.labelColor}]
            : plyTLMarkdown(body, scale);
        [self.text.textStorage setAttributedString:content];
        NSMutableArray *valid = [NSMutableArray new];
        for (NSValue *value in selection) {
            NSRange range = value.rangeValue;
            if (range.location <= content.length) {
                range.length = MIN(range.length, content.length - range.location);
                [valid addObject:[NSValue valueWithRange:range]];
            }
        }
        if (valid.count) self.text.selectedRanges = valid;
        self.descriptor = descriptor;
        return;
    }
    self.descriptor = descriptor;
    [self.subviews makeObjectsPerformSelector:@selector(removeFromSuperview)];
    self.text = nil; self.header = nil; self.links = [NSMutableArray new];
    NSString *kind = descriptor[@"kind"], *body = plyTLString(descriptor[@"body"]);
    if ([kind isEqual:@"fold"] || [kind isEqual:@"diff"] || [kind isEqual:@"agent"] || [kind isEqual:@"action"]) {
        PlyTLButton *button = [[PlyTLButton alloc] initWithFrame:NSZeroRect];
        button.title = plyTLString(descriptor[@"title"]);
        button.font = [NSFont systemFontOfSize:12 * scale weight:NSFontWeightMedium];
        NSString *symbol = [descriptor[@"expanded"] boolValue] ? @"chevron.down" : @"chevron.right";
        button.image = [NSImage imageWithSystemSymbolName:symbol accessibilityDescription:nil];
        button.imagePosition = NSImageLeft;
        button.toolTip = [descriptor[@"expanded"] boolValue] ? @"Collapse details" : @"Expand details";
        NSString *key = descriptor[@"id"];
        __weak typeof(self) weakSelf = self;
        button.invoke = ^{ if (weakSelf.toggle) weakSelf.toggle(key); };
        self.header = button;
        [self addSubview:button];
    }
    if (body.length) {
        self.text = [self makeText];
        NSAttributedString *content;
        if ([kind isEqual:@"message"]) content = plyTLMarkdown(body, scale);
        else if ([kind isEqual:@"user"]) content = [[NSAttributedString alloc] initWithString:body attributes:@{
            NSFontAttributeName:plyTLFont(NO, 14 * scale), NSForegroundColorAttributeName:NSColor.labelColor}];
        else content = plyTLCode(body, [kind isEqual:@"diff"], scale);
        [self.text.textStorage setAttributedString:content];
    }
    if ([kind isEqual:@"agent"]) {
        for (NSDictionary *agent in plyTLArray(descriptor[@"agents"])) {
            NSString *tid = plyTLString(agent[@"id"]);
            if (!tid.length) continue;
            PlyTLButton *link = [[PlyTLButton alloc] initWithFrame:NSZeroRect];
            NSString *status = plyTLString(agent[@"status"]);
            link.title = status.length ? [NSString stringWithFormat:@"Open thread · %@", status] : @"Open thread";
            link.font = [NSFont systemFontOfSize:12 * scale weight:NSFontWeightMedium];
            link.toolTip = tid;
            link.contentTintColor = NSColor.linkColor;
            link.image = [NSImage imageWithSystemSymbolName:@"arrow.up.right.square" accessibilityDescription:nil];
            link.imagePosition = NSImageLeft;
            __weak typeof(self) weakSelf = self;
            link.invoke = ^{ if (weakSelf.openThread) weakSelf.openThread(tid); };
            [self.links addObject:link];
            [self addSubview:link];
        }
    }
    [self setNeedsDisplay:YES];
}
- (CGFloat)placeAtWidth:(CGFloat)width {
    NSString *kind = self.descriptor[@"kind"];
    CGFloat y = 0, inset = [kind isEqual:@"user"] ? 12 : 0;
    CGFloat scale = [self.descriptor[@"scale"] doubleValue] ?: 1;
    if (self.header) {
        CGFloat headerHeight = MAX(25, ceil(22 * scale));
        self.header.frame = NSMakeRect(0, 0, width, headerHeight);
        y = headerHeight + 1;
    }
    if (self.text) {
        CGFloat w = MAX(20, width - inset * 2);
        self.text.frame = NSMakeRect(inset, y + inset, w, 1);
        NSLayoutManager *manager = self.text.layoutManager;
        [manager ensureLayoutForTextContainer:self.text.textContainer];
        CGFloat h = ceil(NSMaxY([manager usedRectForTextContainer:self.text.textContainer])) + 2;
        self.text.frame = NSMakeRect(inset, y + inset, w, MAX(h, 18 * scale));
        y += MAX(h, 18 * scale) + inset * 2;
    }
    for (PlyTLButton *link in self.links) {
        CGFloat h = MAX(24, ceil(22 * scale));
        link.frame = NSMakeRect(12, y, MAX(20, width - 12), h);
        y += h;
    }
    return MAX(y, 1);
}
- (void)drawRect:(NSRect)dirty {
    if ([self.descriptor[@"kind"] isEqual:@"user"]) {
        [[NSColor quaternaryLabelColor] setFill];
        [[NSBezierPath bezierPathWithRoundedRect:self.bounds xRadius:15 yRadius:15] fill];
    } else if ([self.descriptor[@"kind"] isEqual:@"diff"] ||
               [self.descriptor[@"kind"] isEqual:@"action"]) {
        [NSColor.separatorColor setStroke];
        NSBezierPath *line = [NSBezierPath bezierPath];
        [line moveToPoint:NSMakePoint(0, .5)];
        [line lineToPoint:NSMakePoint(self.bounds.size.width, .5)];
        [line stroke];
    }
}
@end

@interface PlyTLDocument : NSView
@end
@implementation PlyTLDocument
- (BOOL)isFlipped { return YES; }
@end

static NSString *plyTLShortPath(NSString *path, NSString *cwd) {
    if (!path.length) return @"";
    if (cwd.length && [path hasPrefix:[cwd stringByAppendingString:@"/"]])
        return [path substringFromIndex:cwd.length + 1];
    return path;
}
static NSString *plyTLInput(NSArray *content) {
    NSMutableArray *parts = [NSMutableArray new];
    for (NSDictionary *entry in content) {
        if (![entry isKindOfClass:NSDictionary.class]) continue;
        NSString *type = plyTLString(entry[@"type"]);
        if ([type isEqual:@"text"]) [parts addObject:plyTLString(entry[@"text"])];
        else if ([type isEqual:@"skill"]) [parts addObject:[@"$" stringByAppendingString:plyTLString(entry[@"name"])]];
        else if ([type isEqual:@"mention"]) [parts addObject:[@"@" stringByAppendingString:plyTLString(entry[@"name"])]];
        else if ([type isEqual:@"localImage"] || [type isEqual:@"localAudio"])
            [parts addObject:[NSString stringWithFormat:@"[%@]", plyTLString(entry[@"path"]).lastPathComponent]];
        else if ([type isEqual:@"image"] || [type isEqual:@"audio"])
            [parts addObject:[type isEqual:@"image"] ? @"[Image]" : @"[Audio]"];
    }
    return [parts componentsJoinedByString:@"\n"];
}
static NSString *plyTLActionTitle(NSDictionary *item, NSString *cwd) {
    NSString *type = plyTLString(item[@"type"]);
    if ([type isEqual:@"commandExecution"]) return [@"Run  " stringByAppendingString:plyTLString(item[@"command"])];
    if ([type isEqual:@"mcpToolCall"] || [type isEqual:@"dynamicToolCall"]) {
        NSString *server = plyTLString(item[@"server"]), *tool = plyTLString(item[@"tool"]);
        return server.length ? [NSString stringWithFormat:@"%@ · %@", server, tool] : tool;
    }
    if ([type isEqual:@"webSearch"]) return [@"Search  " stringByAppendingString:plyTLString(item[@"query"])];
    if ([type isEqual:@"imageView"]) return [@"View  " stringByAppendingString:plyTLShortPath(plyTLString(item[@"path"]), cwd)];
    if ([type isEqual:@"imageGeneration"]) return @"Generate image";
    if ([type isEqual:@"sleep"]) return @"Wait";
    if ([type isEqual:@"reasoning"]) return @"Reasoning";
    if ([type isEqual:@"plan"]) return @"Plan";
    if ([type isEqual:@"contextCompaction"]) return @"Compact conversation";
    if ([type isEqual:@"enteredReviewMode"] || [type isEqual:@"exitedReviewMode"]) return @"Review";
    return type.length ? type : @"Activity";
}
static NSString *plyTLActionBody(NSDictionary *item) {
    NSString *type = plyTLString(item[@"type"]);
    if ([type isEqual:@"commandExecution"]) {
        NSMutableArray *parts = [NSMutableArray new];
        NSString *command = plyTLString(item[@"command"]);
        if (command.length) [parts addObject:[@"$ " stringByAppendingString:command]];
        NSString *output = plyTLString(item[@"aggregatedOutput"]);
        if (output.length) [parts addObject:output];
        if ([item[@"exitCode"] isKindOfClass:NSNumber.class])
            [parts addObject:[NSString stringWithFormat:@"Exit code: %@", item[@"exitCode"]]];
        return [parts componentsJoinedByString:@"\n"];
    }
    if ([type isEqual:@"reasoning"]) return [plyTLArray(item[@"summary"]) componentsJoinedByString:@"\n"];
    if ([type isEqual:@"plan"]) return plyTLString(item[@"text"]);
    if ([type isEqual:@"functionCallOutput"]) return plyTLJSON(item[@"output"]);
    if ([type isEqual:@"mcpToolCall"] || [type isEqual:@"dynamicToolCall"]) {
        NSMutableArray *parts = [NSMutableArray new];
        for (NSString *key in @[@"arguments", @"progress", @"result", @"contentItems", @"error"]) {
            NSString *value = plyTLJSON(item[key]);
            if (value.length) [parts addObject:[NSString stringWithFormat:@"%@\n%@", key.capitalizedString, value]];
        }
        return [parts componentsJoinedByString:@"\n\n"];
    }
    return plyTLString(item[@"text"]);
}
static NSString *plyTLDiffTitle(NSString *path, NSString *diff) {
    NSInteger added = 0, removed = 0;
    for (NSString *line in [diff componentsSeparatedByString:@"\n"]) {
        if ([line hasPrefix:@"+"] && ![line hasPrefix:@"+++"]) added++;
        if ([line hasPrefix:@"-"] && ![line hasPrefix:@"---"]) removed++;
    }
    return [NSString stringWithFormat:@"%@   +%ld −%ld", path.length ? path : @"Changes", (long)added, (long)removed];
}

@interface PlyAgentTimeline : NSView
@property(nonatomic, copy) void (^submit)(NSDictionary *event);
- (void)apply:(NSDictionary *)model;
@end

@implementation PlyAgentTimeline {
    NSScrollView *_scroll;
    PlyTLDocument *_document;
    PlyTLButton *_latest;
    NSTextField *_emptyTitle;
    NSTextField *_emptyDetail;
    NSImageView *_emptyIcon;
    NSMutableDictionary<NSString *, PlyTLRow *> *_rows;
    NSMutableDictionary<NSString *, NSNumber *> *_expanded;
    NSArray<NSString *> *_order;
    NSDictionary *_model;
    BOOL _following, _layingOut, _scrolling;
}
- (BOOL)isFlipped { return YES; }
- (instancetype)initWithFrame:(NSRect)frame {
    if (!(self = [super initWithFrame:frame])) return nil;
    _rows = [NSMutableDictionary new];
    _expanded = [NSMutableDictionary new];
    _order = @[];
    _following = YES;
    _scroll = [[NSScrollView alloc] initWithFrame:NSZeroRect];
    _scroll.drawsBackground = NO;
    _scroll.borderType = NSNoBorder;
    _scroll.hasVerticalScroller = YES;
    _scroll.autohidesScrollers = YES;
    _scroll.scrollerStyle = NSScrollerStyleOverlay;
    _scroll.horizontalScrollElasticity = NSScrollElasticityNone;
    _scroll.contentView.postsBoundsChangedNotifications = YES;
    _document = [[PlyTLDocument alloc] initWithFrame:NSZeroRect];
    _scroll.documentView = _document;
    [self addSubview:_scroll];
    [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(clipChanged:)
        name:NSViewBoundsDidChangeNotification object:_scroll.contentView];
    _latest = [[PlyTLButton alloc] initWithFrame:NSZeroRect];
    _latest.title = @"Latest";
    _latest.image = [NSImage imageWithSystemSymbolName:@"arrow.down.circle.fill" accessibilityDescription:nil];
    _latest.imagePosition = NSImageLeft;
    _latest.bezelStyle = NSBezelStyleRounded;
    _latest.bordered = YES;
    _latest.hidden = YES;
    __weak typeof(self) weakSelf = self;
    _latest.invoke = ^{ [weakSelf scrollToEnd]; };
    [self addSubview:_latest];
    _emptyIcon = [NSImageView new];
    _emptyIcon.image = [NSImage imageWithSystemSymbolName:@"sparkle" accessibilityDescription:nil];
    _emptyIcon.symbolConfiguration = [NSImageSymbolConfiguration configurationWithPointSize:26 weight:NSFontWeightRegular];
    _emptyIcon.contentTintColor = NSColor.tertiaryLabelColor;
    [self addSubview:_emptyIcon];
    _emptyTitle = [NSTextField labelWithString:@"Start a conversation"];
    _emptyTitle.font = [NSFont systemFontOfSize:17 weight:NSFontWeightSemibold];
    _emptyTitle.alignment = NSTextAlignmentCenter;
    [self addSubview:_emptyTitle];
    _emptyDetail = [NSTextField wrappingLabelWithString:@"Ask Codex to explore, explain, or change files in this folder."];
    _emptyDetail.font = [NSFont systemFontOfSize:13];
    _emptyDetail.textColor = NSColor.secondaryLabelColor;
    _emptyDetail.alignment = NSTextAlignmentCenter;
    [self addSubview:_emptyDetail];
    [self resizeSubviewsWithOldSize:NSZeroSize];
    return self;
}
- (instancetype)initWithCoder:(NSCoder *)coder {
    if (!(self = [super initWithCoder:coder])) return nil;
    return self;
}
- (void)dealloc { [NSNotificationCenter.defaultCenter removeObserver:self]; }
- (void)clipChanged:(NSNotification *)note {
    if (_layingOut || _scrolling) return;
    CGFloat distance = NSHeight(_document.bounds) - NSMaxY(_scroll.contentView.bounds);
    _following = distance < 36;
    _latest.hidden = _following || !_order.count;
}
- (NSDictionary *)anchor {
    CGFloat top = NSMinY(_scroll.contentView.bounds);
    NSString *previous = nil;
    for (NSString *key in _order) {
        PlyTLRow *row = _rows[key];
        if (NSMaxY(row.frame) > top)
            return @{@"key":key, @"offset":@(top - NSMinY(row.frame)), @"top":@(top),
                @"previous":previous ?: @"", @"previousOffset": previous ?
                    @(top - NSMinY(_rows[previous].frame)) : @0};
        previous = key;
    }
    return @{@"top":@(top)};
}
- (void)scrollToY:(CGFloat)y {
    NSClipView *clip = _scroll.contentView;
    CGFloat max = MAX(0, NSHeight(_document.bounds) - NSHeight(clip.bounds));
    NSPoint origin = NSMakePoint(0, MIN(MAX(0, y), max));
    _scrolling = YES;
    [clip scrollToPoint:origin];
    [_scroll reflectScrolledClipView:clip];
    _scrolling = NO;
}
- (void)scrollToEnd {
    _following = YES;
    [self scrollToY:NSHeight(_document.bounds)];
    _latest.hidden = YES;
}
- (void)placeRowsWithAnchor:(NSDictionary *)anchor {
    if (_layingOut) return;
    _layingOut = YES;
    NSSize size = _scroll.contentSize;
    CGFloat width = MAX(1, size.width);
    CGFloat margin = width < 450 ? 12 : 24;
    CGFloat contentWidth = MAX(20, MIN(720, width - margin * 2));
    CGFloat y = 16;
    for (NSString *key in _order) {
        PlyTLRow *row = _rows[key];
        BOOL user = [row.descriptor[@"kind"] isEqual:@"user"];
        CGFloat w = user ? MIN(contentWidth * .90, 560) : contentWidth;
        CGFloat x = user ? (width + contentWidth) / 2 - w : (width - contentWidth) / 2;
        CGFloat h = [row placeAtWidth:w];
        row.frame = NSMakeRect(x, y, w, h);
        y += h + ([row.descriptor[@"kind"] isEqual:@"fold"] ? 8 : 14);
    }
    _document.frame = NSMakeRect(0, 0, width, MAX(size.height, y + 8));
    if (_following) [self scrollToY:NSHeight(_document.bounds)];
    else {
        PlyTLRow *row = _rows[anchor[@"key"]];
        PlyTLRow *previous = _rows[anchor[@"previous"]];
        CGFloat target = row ? NSMinY(row.frame) + [anchor[@"offset"] doubleValue] :
            previous ? NSMinY(previous.frame) + [anchor[@"previousOffset"] doubleValue] : [anchor[@"top"] doubleValue];
        [self scrollToY:target];
    }
    _latest.hidden = _following || !_order.count;
    _layingOut = NO;
}
- (void)resizeSubviewsWithOldSize:(NSSize)oldSize {
    NSDictionary *anchor = [self anchor];
    _layingOut = YES;
    _scroll.frame = self.bounds;
    _layingOut = NO;
    [self placeRowsWithAnchor:anchor];
    CGFloat width = NSWidth(self.bounds), height = NSHeight(self.bounds);
    _latest.frame = NSMakeRect(MAX(0, (width - 86) / 2), MAX(0, height - 34), 86, 26);
    [self placeEmpty];
}
- (void)placeEmpty {
    CGFloat width = NSWidth(self.bounds), height = NSHeight(self.bounds);
    id fontScale = _model[@"fontScale"];
    CGFloat scale = [fontScale isKindOfClass:NSNumber.class] ? [fontScale doubleValue] : 1;
    scale = MAX(.75, MIN(2, scale));
    _emptyTitle.font = [NSFont systemFontOfSize:17 * scale weight:NSFontWeightSemibold];
    _emptyDetail.font = [NSFont systemFontOfSize:13 * scale];
    CGFloat center = height * .42;
    _emptyIcon.frame = NSMakeRect((width - 36) / 2, MAX(0, center - 43), 36, 36);
    CGFloat titleHeight = ceil(24 * scale);
    _emptyTitle.frame = NSMakeRect(8, MAX(0, center), MAX(1, width - 16), titleHeight);
    CGFloat detailWidth = MAX(1, MIN(300 * scale, width - 32));
    _emptyDetail.frame = NSMakeRect((width - detailWidth) / 2, MAX(0, center + titleHeight + 4),
                                    detailWidth, ceil(60 * scale));
}
- (BOOL)expanded:(NSString *)key fallback:(BOOL)fallback {
    NSNumber *state = _expanded[key];
    return state ? state.boolValue : fallback;
}
- (void)toggle:(NSString *)key {
    NSDictionary *d = _rows[key].descriptor;
    _expanded[key] = @(![d[@"expanded"] boolValue]);
    [self render];
}
- (void)addDescriptor:(NSMutableArray *)list key:(NSString *)key kind:(NSString *)kind
                title:(NSString *)title body:(NSString *)body expanded:(BOOL)expanded extra:(NSDictionary *)extra {
    id fontScale = _model[@"fontScale"];
    CGFloat scale = [fontScale isKindOfClass:NSNumber.class] ? [fontScale doubleValue] : 1;
    scale = MAX(.75, MIN(2, scale));
    NSMutableDictionary *d = [@{@"id":key, @"kind":kind, @"title":title ?: @"",
        @"body":body ?: @"", @"expanded":@(expanded), @"scale":@(scale)} mutableCopy];
    if (extra) [d addEntriesFromDictionary:extra];
    [list addObject:d];
}
- (void)appendGroup:(NSArray *)group key:(NSString *)key active:(BOOL)active
                 cwd:(NSString *)cwd to:(NSMutableArray *)list {
    if (!group.count) return;
    NSString *gid = [@"group:" stringByAppendingString:key];
    BOOL open = [self expanded:gid fallback:active];
    NSString *title = [NSString stringWithFormat:@"%@ · %lu %@",
        active ? @"Working" : @"Activity", (unsigned long)group.count,
        group.count == 1 ? @"action" : @"actions"];
    [self addDescriptor:list key:gid kind:@"fold" title:title body:nil expanded:open extra:nil];
    if (!open) return;
    for (NSDictionary *item in group) {
        NSString *idKey = [@"action:" stringByAppendingString:plyTLString(item[@"_timelineId"])];
        NSString *body = plyTLActionBody(item);
        BOOL inProgress = [plyTLString(item[@"status"]) isEqual:@"inProgress"];
        BOOL detail = [self expanded:idKey fallback:inProgress && body.length > 0];
        NSString *title = plyTLActionTitle(item, cwd);
        NSString *status = plyTLString(item[@"status"]);
        if ([status isEqual:@"failed"] || [status isEqual:@"declined"])
            title = [title stringByAppendingFormat:@" · %@", status];
        [self addDescriptor:list key:idKey kind:@"action" title:title body:detail ? body : @""
                   expanded:detail extra:nil];
    }
}
- (void)appendDiff:(NSString *)diff path:(NSString *)path key:(NSString *)key to:(NSMutableArray *)list {
    NSString *did = [@"diff:" stringByAppendingString:key];
    BOOL open = [self expanded:did fallback:NO];
    [self addDescriptor:list key:did kind:@"diff" title:plyTLDiffTitle(path, diff)
                   body:open ? diff : @"" expanded:open extra:nil];
}
- (void)appendAgent:(NSDictionary *)item key:(NSString *)key to:(NSMutableArray *)list {
    NSMutableArray *agents = [NSMutableArray new];
    NSDictionary *states = plyTLDict(item[@"agentsStates"]);
    NSArray *ids = plyTLArray(item[@"receiverThreadIds"]);
    NSString *single = plyTLString(item[@"agentThreadId"]);
    if (single.length) ids = @[single];
    for (NSString *tid in ids) {
        if (![tid isKindOfClass:NSString.class] || !tid.length) continue;
        NSDictionary *state = plyTLDict(states[tid]);
        [agents addObject:@{@"id":tid, @"status":plyTLString(state[@"status"])}];
    }
    NSString *aid = [@"agent:" stringByAppendingString:key];
    BOOL open = [self expanded:aid fallback:NO];
    NSString *title = @"Subagent activity";
    if (agents.count > 1) title = [title stringByAppendingFormat:@" · %lu agents", (unsigned long)agents.count];
    else if (agents.count == 1 && [agents[0][@"status"] length])
        title = [title stringByAppendingFormat:@" · %@", agents[0][@"status"]];
    NSMutableArray *parts = [NSMutableArray new];
    NSString *prompt = plyTLString(item[@"prompt"]);
    if (prompt.length) [parts addObject:prompt];
    for (NSDictionary *agent in agents) {
        NSString *message = plyTLString(plyTLDict(states[agent[@"id"]])[@"message"]);
        if (message.length) [parts addObject:message];
    }
    if (single.length) {
        NSString *kind = plyTLString(item[@"kind"]);
        if (kind.length) [parts addObject:[NSString stringWithFormat:@"%@ · %@", kind.capitalizedString,
                                          plyTLString(item[@"agentPath"])]];
    }
    [self addDescriptor:list key:aid kind:@"agent" title:title
                   body:open ? [parts componentsJoinedByString:@"\n\n"] : @"" expanded:open
                  extra:@{@"agents":open ? agents : @[]}];
}
- (void)render {
    NSDictionary *anchor = [self anchor];
    NSMutableArray *list = [NSMutableArray new];
    NSString *cwd = plyTLString(_model[@"cwd"]);
    NSArray *turns = plyTLArray(_model[@"turns"]);
    NSUInteger turnIndex = 0;
    for (NSDictionary *turn in turns) {
        if (![turn isKindOfClass:NSDictionary.class]) continue;
        NSString *turnID = plyTLString(turn[@"id"]);
        if (!turnID.length) turnID = [NSString stringWithFormat:@"turn-%lu", (unsigned long)turnIndex];
        turnIndex++;
        NSArray *items = plyTLArray(turn[@"items"]);
        NSMutableArray *group = [NSMutableArray new];
        NSString *groupKey = nil;
        BOOL hasFileDiff = NO;
        NSUInteger index = 0;
        BOOL active = [plyTLString(turn[@"status"]) isEqual:@"inProgress"];
        for (NSDictionary *raw in items) {
            if (![raw isKindOfClass:NSDictionary.class]) continue;
            NSString *itemID = plyTLString(raw[@"id"]);
            if (!itemID.length) itemID = [NSString stringWithFormat:@"item-%lu", (unsigned long)index];
            index++;
            NSString *key = [NSString stringWithFormat:@"%@/%@", turnID, itemID];
            NSString *type = plyTLString(raw[@"type"]);
            BOOL message = [type isEqual:@"userMessage"] || [type isEqual:@"agentMessage"];
            BOOL diff = [type isEqual:@"fileChange"];
            BOOL agent = [type isEqual:@"collabAgentToolCall"] || [type isEqual:@"subAgentActivity"];
            if (message || diff || agent) {
                if (group.count) {
                    [self appendGroup:group key:groupKey active:NO cwd:cwd to:list];
                    [group removeAllObjects]; groupKey = nil;
                }
                if (message) {
                    BOOL user = [type isEqual:@"userMessage"];
                    NSString *body = user ? plyTLInput(plyTLArray(raw[@"content"])) : plyTLString(raw[@"text"]);
                    if (body.length)
                        [self addDescriptor:list key:[@"message:" stringByAppendingString:key]
                            kind:user ? @"user" : @"message" title:nil body:body expanded:NO extra:nil];
                } else if (diff) {
                    NSUInteger fileIndex = 0;
                    for (NSDictionary *change in plyTLArray(raw[@"changes"])) {
                        if (![change isKindOfClass:NSDictionary.class]) continue;
                        NSString *patch = plyTLString(change[@"diff"]);
                        NSString *path = plyTLShortPath(plyTLString(change[@"path"]), cwd);
                        if (patch.length) {
                            hasFileDiff = YES;
                            NSString *fileKey = [NSString stringWithFormat:@"%@/%lu", key, (unsigned long)fileIndex];
                            [self appendDiff:patch path:path key:fileKey to:list];
                        }
                        fileIndex++;
                    }
                } else {
                    [self appendAgent:raw key:key to:list];
                }
            } else {
                if (!groupKey) groupKey = key;
                NSMutableDictionary *item = [raw mutableCopy];
                item[@"_timelineId"] = key;
                [group addObject:item];
            }
        }
        if (group.count)
            [self appendGroup:group key:groupKey active:active cwd:cwd to:list];
        NSArray *plan = plyTLArray(turn[@"plan"]);
        if (plan.count) {
            NSMutableArray *steps = [NSMutableArray new];
            NSString *explanation = plyTLString(turn[@"planExplanation"]);
            if (explanation.length) [steps addObject:explanation];
            for (NSDictionary *entry in plan) {
                if (![entry isKindOfClass:NSDictionary.class]) continue;
                NSString *status = plyTLString(entry[@"status"]);
                NSString *mark = [status isEqual:@"completed"] ? @"✓" :
                    [status isEqual:@"inProgress"] ? @"◉" : @"○";
                [steps addObject:[NSString stringWithFormat:@"%@  %@", mark, plyTLString(entry[@"step"])]];
            }
            NSString *pid = [@"plan:" stringByAppendingString:turnID];
            BOOL open = [self expanded:pid fallback:active];
            [self addDescriptor:list key:pid kind:@"action" title:@"Plan"
                body:open ? [steps componentsJoinedByString:@"\n"] : @"" expanded:open extra:nil];
        }
        NSString *patch = plyTLString(turn[@"diff"]);
        if (patch.length && !hasFileDiff)
            [self appendDiff:patch path:@"Turn changes" key:turnID to:list];
        NSString *error = plyTLString(plyTLDict(turn[@"error"])[@"message"]);
        if (error.length)
            [self addDescriptor:list key:[@"error:" stringByAppendingString:turnID] kind:@"message"
                title:nil body:[@"**Error**\n\n" stringByAppendingString:error] expanded:NO extra:nil];
        else if ([plyTLString(turn[@"status"]) isEqual:@"interrupted"])
            [self addDescriptor:list key:[@"interrupted:" stringByAppendingString:turnID] kind:@"message"
                title:nil body:@"*Turn interrupted.*" expanded:NO extra:nil];
    }
    NSMutableDictionary *next = [NSMutableDictionary new];
    NSMutableArray *order = [NSMutableArray new];
    __weak typeof(self) weakSelf = self;
    for (NSDictionary *d in list) {
        NSString *key = d[@"id"];
        PlyTLRow *row = _rows[key];
        if (!row) {
            row = [[PlyTLRow alloc] initWithFrame:NSZeroRect];
            row.toggle = ^(NSString *identifier) { [weakSelf toggle:identifier]; };
            row.openThread = ^(NSString *threadID) {
                if (weakSelf.submit) weakSelf.submit(@{@"action":@"open", @"threadId":threadID});
            };
            [_document addSubview:row];
        }
        [row configure:d];
        next[key] = row;
        [order addObject:key];
    }
    for (NSString *key in _rows) if (!next[key]) [_rows[key] removeFromSuperview];
    _rows = next;
    _order = order;
    BOOL empty = !order.count;
    _emptyIcon.hidden = !empty;
    _emptyTitle.hidden = !empty;
    _emptyDetail.hidden = !empty;
    [self placeRowsWithAnchor:anchor];
}
- (void)apply:(NSDictionary *)model {
    NSString *key = plyTLString(model[@"key"]);
    if (![_model[@"key"] isEqual:key]) {
        for (PlyTLRow *row in _rows.allValues) [row removeFromSuperview];
        [_rows removeAllObjects];
        [_expanded removeAllObjects];
        _order = @[];
        _following = YES;
    }
    _model = [model copy];
    [self placeEmpty];
    [self render];
}
@end
