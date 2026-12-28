// Selectable, locally rendered assistant Markdown for the native timeline.
#import <AppKit/AppKit.h>

static NSString *const PlyRichCodeAttribute = @"PlyRichCode";
static NSString *const PlyRichHeaderAttribute = @"PlyRichHeader";
static NSString *const PlyRichTextDidChangeHeight = @"PlyRichTextDidChangeHeight";

static NSFont *PlyRichFont(CGFloat size, NSFontWeight weight) {
    return [NSFont systemFontOfSize:size weight:weight];
}
static NSFont *PlyRichMono(CGFloat size, NSFontWeight weight) {
    return [NSFont monospacedSystemFontOfSize:size weight:weight];
}
static NSColor *PlyRichSurface(void) {
    return [NSColor.systemGrayColor colorWithAlphaComponent:0.12];
}
static NSRegularExpression *PlyRichRegex(NSString *pattern) {
    return [NSRegularExpression regularExpressionWithPattern:pattern options:0 error:nil];
}
static NSParagraphStyle *PlyRichParagraph(CGFloat spacing, CGFloat lineSpacing,
                                            CGFloat indent, CGFloat first, CGFloat tail) {
    NSMutableParagraphStyle *p = [NSMutableParagraphStyle new];
    p.paragraphSpacing = spacing;
    p.lineSpacing = lineSpacing;
    p.headIndent = indent;
    p.firstLineHeadIndent = first;
    p.tailIndent = -tail;
    p.lineBreakMode = NSLineBreakByWordWrapping;
    return p;
}
static void PlyRichAppend(NSMutableAttributedString *out, NSString *s, NSDictionary *attrs) {
    [out appendAttributedString:[[NSAttributedString alloc] initWithString:s attributes:attrs]];
}
static NSAttributedString *PlyRichInline(NSString *s, CGFloat size, NSFont *font) {
    // Foundation's Markdown parser can create image attachments. Keep only the alt text.
    static NSRegularExpression *images;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        images = PlyRichRegex(@"!\\[([^\\]]*)\\]\\([^\\n)]*\\)");
    });
    s = [images stringByReplacingMatchesInString:s options:0 range:NSMakeRange(0, s.length)
                                    withTemplate:@"$1"];
    NSAttributedStringMarkdownParsingOptions *options = [NSAttributedStringMarkdownParsingOptions new];
    options.interpretedSyntax = NSAttributedStringMarkdownInterpretedSyntaxInlineOnlyPreservingWhitespace;
    NSAttributedString *parsed = nil;
    if ([s rangeOfCharacterFromSet:[NSCharacterSet characterSetWithCharactersInString:@"*_[]`~\\<"]].location != NSNotFound)
        parsed = [[NSAttributedString alloc] initWithMarkdownString:s options:options baseURL:nil error:nil];
    NSMutableAttributedString *result = parsed ? [parsed mutableCopy] :
        [[NSMutableAttributedString alloc] initWithString:s];
    if (!result.length) return result;
    NSRange all = NSMakeRange(0, result.length);
    [result addAttribute:NSFontAttributeName value:font range:all];
    [result addAttribute:NSForegroundColorAttributeName value:NSColor.labelColor range:all];
    NSMutableArray *runs = [NSMutableArray new];
    [result enumerateAttribute:NSInlinePresentationIntentAttributeName inRange:all options:0
                    usingBlock:^(NSNumber *intent, NSRange range, __unused BOOL *stop) {
        if (intent) [runs addObject:@[intent, [NSValue valueWithRange:range]]];
    }];
    for (NSArray *run in runs) {
        NSUInteger flags = [run[0] unsignedIntegerValue];
        NSRange range = [run[1] rangeValue];
        NSFont *f = font;
        if (flags & NSInlinePresentationIntentCode) {
            f = PlyRichMono(size * .87, NSFontWeightRegular);
            [result addAttribute:NSBackgroundColorAttributeName value:PlyRichSurface() range:range];
        }
        if (flags & NSInlinePresentationIntentStronglyEmphasized)
            f = [NSFontManager.sharedFontManager convertFont:f toHaveTrait:NSBoldFontMask];
        if (flags & NSInlinePresentationIntentEmphasized)
            f = [NSFontManager.sharedFontManager convertFont:f toHaveTrait:NSItalicFontMask];
        if (f) [result addAttribute:NSFontAttributeName value:f range:range];
        if (flags & NSInlinePresentationIntentStrikethrough)
            [result addAttribute:NSStrikethroughStyleAttributeName value:@1 range:range];
    }
    NSMutableArray *links = [NSMutableArray new];
    [result enumerateAttribute:NSLinkAttributeName inRange:all options:0
                    usingBlock:^(id link, NSRange range, __unused BOOL *stop) {
        if (link) [links addObject:[NSValue valueWithRange:range]];
    }];
    for (NSValue *value in links) {
        id link=[result attribute:NSLinkAttributeName atIndex:value.rangeValue.location effectiveRange:NULL];
        NSURL *url=[link isKindOfClass:NSURL.class]?link:[NSURL URLWithString:[link description]];
        // Transcript content is untrusted. Never dispatch arbitrary app schemes or execute files.
        if (!url.scheme.length && [url.path hasPrefix:@"/"] && !url.host.length) {
            url=[NSURL fileURLWithPath:url.path];
            [result addAttribute:NSLinkAttributeName value:url range:value.rangeValue];
        }
        if (![@[@"http",@"https",@"file"] containsObject:url.scheme.lowercaseString ?: @""]) {
            [result removeAttribute:NSLinkAttributeName range:value.rangeValue];
            continue;
        }
        [result addAttribute:NSForegroundColorAttributeName value:NSColor.linkColor range:value.rangeValue];
        [result addAttribute:NSUnderlineStyleAttributeName value:@(NSUnderlineStyleSingle) range:value.rangeValue];
    }
    return result;
}
static NSString *PlyRichTrim(NSString *s) {
    return [s stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
}
static NSArray<NSString *> *PlyRichCells(NSString *line) {
    NSString *s = PlyRichTrim(line);
    if ([s hasPrefix:@"|"]) s = [s substringFromIndex:1];
    if ([s hasSuffix:@"|"] && ![s hasSuffix:@"\\|"]) s = [s substringToIndex:s.length - 1];
    NSMutableArray *cells = [NSMutableArray new];
    NSMutableString *cell = [NSMutableString new];
    BOOL escaped = NO, code = NO;
    for (NSUInteger i = 0; i < s.length; i++) {
        unichar c = [s characterAtIndex:i];
        if (escaped) { [cell appendFormat:@"%C", c]; escaped = NO; continue; }
        if (c == '\\') { escaped = YES; continue; }
        if (c == '`') code = !code;
        if (c == '|' && !code) { [cells addObject:PlyRichTrim(cell)]; [cell setString:@""]; }
        else [cell appendFormat:@"%C", c];
    }
    if (escaped) [cell appendString:@"\\"];
    [cells addObject:PlyRichTrim(cell)];
    return cells;
}
static BOOL PlyRichTableRule(NSString *line) {
    if (![line containsString:@"|"]) return NO;
    for (NSString *cell in PlyRichCells(line)) {
        NSString *s = [cell stringByReplacingOccurrencesOfString:@":" withString:@""];
        if (s.length < 3 || [s rangeOfCharacterFromSet:
            [[NSCharacterSet characterSetWithCharactersInString:@"-"] invertedSet]].location != NSNotFound) return NO;
    }
    return YES;
}
static BOOL PlyRichFence(NSString *trim, unichar *marker, NSUInteger *count) {
    if (!trim.length) return NO;
    unichar c = [trim characterAtIndex:0];
    if (c != '`' && c != '~') return NO;
    NSUInteger n = 0;
    while (n < trim.length && [trim characterAtIndex:n] == c) n++;
    if (n < 3) return NO;
    if (marker) *marker = c;
    if (count) *count = n;
    return YES;
}
static NSAttributedString *PlyRichHighlighted(NSString *code, CGFloat scale, BOOL diff) {
    CGFloat size = 13 * scale;
    NSMutableAttributedString *out = [[NSMutableAttributedString alloc] initWithString:code attributes:@{
        NSFontAttributeName:PlyRichMono(size, NSFontWeightRegular),
        NSForegroundColorAttributeName:NSColor.labelColor
    }];
    static NSRegularExpression *tokens;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        tokens = PlyRichRegex(@"(?m)(//[^\\n]*|#[^\\n]*|/\\*[\\s\\S]*?\\*/)|"
            @"(\"(?:\\\\.|[^\"\\\\])*\"|'(?:\\\\.|[^'\\\\])*'|`[^`]*`)|"
            @"(\\b(?:0x[0-9a-fA-F]+|[0-9]+(?:\\.[0-9]+)?)\\b)|"
            @"(\\b(?:let|var|const|fn|func|function|class|struct|enum|trait|impl|pub|use|mod|"
            @"import|from|export|return|if|else|for|while|match|switch|case|break|continue|"
            @"async|await|try|catch|throw|new|self|this|true|false|null|nil|None|def|in|"
            @"public|private|static|void|int|type|interface|where|move|mut|as)\\b)");
    });
    if (out.length) [tokens enumerateMatchesInString:code options:0 range:NSMakeRange(0, code.length)
        usingBlock:^(NSTextCheckingResult *match, __unused NSMatchingFlags flags, __unused BOOL *stop) {
        if (!match) return;
        NSColor *color = nil;
        if ([match rangeAtIndex:1].location != NSNotFound) color = NSColor.secondaryLabelColor;
        else if ([match rangeAtIndex:2].location != NSNotFound) color = NSColor.systemGreenColor;
        else if ([match rangeAtIndex:3].location != NSNotFound) color = NSColor.systemOrangeColor;
        else if ([match rangeAtIndex:4].location != NSNotFound) color = NSColor.systemPurpleColor;
        if (color) [out addAttribute:NSForegroundColorAttributeName value:color range:match.range];
    }];
    if (diff) {
        NSUInteger pos = 0;
        for (NSString *line in [code componentsSeparatedByString:@"\n"]) {
            NSColor *color = [line hasPrefix:@"+"] ? NSColor.systemGreenColor :
                             [line hasPrefix:@"-"] ? NSColor.systemRedColor :
                             [line hasPrefix:@"@@"] ? NSColor.systemBlueColor : nil;
            if (color && line.length)
                [out addAttribute:NSForegroundColorAttributeName value:color range:NSMakeRange(pos, line.length)];
            pos += line.length + 1;
        }
    }
    return out;
}

// Draw the code surface underneath text while retaining native selection and wrapping.
@interface PlyRichLayoutManager : NSLayoutManager
@end
@implementation PlyRichLayoutManager
- (void)drawBackgroundForGlyphRange:(NSRange)glyphRange atPoint:(NSPoint)origin {
    NSTextStorage *storage = self.textStorage;
    if (storage.length) {
        NSRange chars = [self characterRangeForGlyphRange:glyphRange actualGlyphRange:NULL];
        [storage enumerateAttribute:PlyRichCodeAttribute inRange:chars options:0
                        usingBlock:^(id value, NSRange range, __unused BOOL *stop) {
            if (!value) return;
            NSRange full;
            [storage attribute:PlyRichCodeAttribute atIndex:range.location longestEffectiveRange:&full
                       inRange:NSMakeRange(0, storage.length)];
            NSRange glyphs = [self glyphRangeForCharacterRange:full actualCharacterRange:NULL];
            if (!glyphs.length) return;
            NSTextContainer *container = [self textContainerForGlyphAtIndex:glyphs.location effectiveRange:NULL];
            if (!container) return;
            NSRect r = [self boundingRectForGlyphRange:glyphs inTextContainer:container];
            NSRect first = [self lineFragmentRectForGlyphAtIndex:glyphs.location effectiveRange:NULL];
            NSRect last = [self lineFragmentRectForGlyphAtIndex:NSMaxRange(glyphs) - 1 effectiveRange:NULL];
            r.origin.x = origin.x + 1;
            r.size.width = MAX(1, container.containerSize.width - 2);
            r.origin.y = origin.y + NSMinY(first) + 1;
            r.size.height = MAX(1, NSMaxY(last) - NSMinY(first) + 6);
            [PlyRichSurface() setFill];
            [[NSBezierPath bezierPathWithRoundedRect:r xRadius:9 yRadius:9] fill];
        }];
    }
    [super drawBackgroundForGlyphRange:glyphRange atPoint:origin];
}
@end

@interface PlyRichText : NSView <NSTextViewDelegate>
@property(copy) void (^openURL)(NSString *);
- (void)updateText:(NSString *)text scale:(CGFloat)scale;
- (CGFloat)heightForWidth:(CGFloat)width;
@end
@implementation PlyRichText {
    NSTextView *_textView;
    NSTextStorage *_storage;
    PlyRichLayoutManager *_manager;
    NSTextContainer *_container;
    NSString *_source;
    CGFloat _scale, _lastWidth, _height;
    NSUInteger _tableCapacity;
    BOOL _hasTables;
    NSMutableSet<NSNumber *> *_expanded;
    NSMutableArray<NSDictionary *> *_blocks;
    NSMutableArray<NSButton *> *_buttons;
}
- (BOOL)isFlipped { return YES; }
- (instancetype)initWithFrame:(NSRect)frame {
    if (!(self = [super initWithFrame:frame])) return nil;
    _scale = 1;
    _lastWidth = -1;
    _tableCapacity = 12;
    _expanded = [NSMutableSet new];
    _blocks = [NSMutableArray new];
    _buttons = [NSMutableArray new];
    _storage = [NSTextStorage new];
    _manager = [PlyRichLayoutManager new];
    _container = [[NSTextContainer alloc] initWithSize:NSMakeSize(1, CGFLOAT_MAX)];
    _container.lineFragmentPadding = 0;
    _container.widthTracksTextView = NO;
    [_storage addLayoutManager:_manager];
    [_manager addTextContainer:_container];
    _textView = [[NSTextView alloc] initWithFrame:NSZeroRect textContainer:_container];
    _textView.delegate=self;
    _textView.editable = NO;
    _textView.selectable = YES;
    _textView.richText = YES;
    _textView.drawsBackground = NO;
    _textView.textContainerInset = NSZeroSize;
    _textView.verticallyResizable = NO;
    _textView.horizontallyResizable = NO;
    _textView.automaticLinkDetectionEnabled = NO;
    _textView.linkTextAttributes = @{};
    [self addSubview:_textView];
    return self;
}
- (BOOL)textView:(NSTextView *)view clickedOnLink:(id)link atIndex:(NSUInteger)index {
    NSURL *url=[link isKindOfClass:NSURL.class]?link:[NSURL URLWithString:[link description]];
    if (url.fileURL && !url.host.length) [NSWorkspace.sharedWorkspace activateFileViewerSelectingURLs:@[url]];
    else if (self.openURL && [@[@"http",@"https"] containsObject:url.scheme.lowercaseString ?: @""]) self.openURL(url.absoluteString);
    return YES;
}
- (void)appendProse:(NSString *)line to:(NSMutableAttributedString *)out {
    CGFloat s = 18 * _scale;
    NSString *trim = PlyRichTrim(line);
    if (!trim.length) {
        PlyRichAppend(out, @"\n", @{NSFontAttributeName:PlyRichFont(7 * _scale, NSFontWeightRegular),
            NSParagraphStyleAttributeName:PlyRichParagraph(0, 0, 0, 0, 0)});
        return;
    }
    NSUInteger heading = 0;
    while (heading < MIN((NSUInteger)6, trim.length) && [trim characterAtIndex:heading] == '#') heading++;
    NSFont *font = PlyRichFont(s, NSFontWeightRegular);
    CGFloat indent = 0, first = 0, tail = 0, spacing = 2 * _scale;
    NSString *prefix = @"";
    if (heading && heading < trim.length && [trim characterAtIndex:heading] == ' ') {
        trim = PlyRichTrim([trim substringFromIndex:heading + 1]);
        font = PlyRichFont((heading == 1 ? 23 : heading == 2 ? 20 : 17) * _scale, NSFontWeightSemibold);
        spacing = 5 * _scale;
    } else if ([trim hasPrefix:@"> "]) {
        trim = PlyRichTrim([trim substringFromIndex:2]);
        prefix = @"│  ";
        indent = 22 * _scale; first = 0;
    } else {
        static NSRegularExpression *list;
        static dispatch_once_t once;
        dispatch_once(&once, ^{ list = PlyRichRegex(@"^(?:([-*+])|([0-9]+[.)]))\\s+"); });
        NSTextCheckingResult *match = [list firstMatchInString:trim options:0 range:NSMakeRange(0, trim.length)];
        if (match) {
            NSUInteger leading = [line rangeOfString:trim].location;
            CGFloat depth = MIN(leading == NSNotFound ? 0 : leading / 2, (NSUInteger)6) * 13 * _scale;
            prefix = [match rangeAtIndex:2].location != NSNotFound ?
                [[trim substringWithRange:[match rangeAtIndex:2]] stringByAppendingString:@"  "] : @"•  ";
            trim = [trim substringFromIndex:NSMaxRange(match.range)];
            if ([trim hasPrefix:@"[ ] "] || [trim hasPrefix:@"[x] "] || [trim hasPrefix:@"[X] "]) {
                prefix = [prefix stringByAppendingString:[trim hasPrefix:@"[ ]"] ? @"☐  " : @"☑  "];
                trim = [trim substringFromIndex:4];
            }
            first = depth; indent = depth + 20 * _scale;
        }
    }
    NSMutableAttributedString *p = [PlyRichInline(trim, s, font) mutableCopy];
    if (prefix.length) {
        NSAttributedString *lead = [[NSAttributedString alloc] initWithString:prefix attributes:@{
            NSFontAttributeName:font, NSForegroundColorAttributeName:NSColor.secondaryLabelColor}];
        [p insertAttributedString:lead atIndex:0];
    }
    NSMutableParagraphStyle *style = [PlyRichParagraph(spacing, 0, indent, first, tail) mutableCopy];
    style.minimumLineHeight = 29 * _scale;
    if (p.length) [p addAttribute:NSParagraphStyleAttributeName value:style range:NSMakeRange(0, p.length)];
    [out appendAttributedString:p];
    PlyRichAppend(out, @"\n", @{NSFontAttributeName:font, NSParagraphStyleAttributeName:style});
}
- (void)appendTable:(NSArray<NSString *> *)lines to:(NSMutableAttributedString *)out {
    NSArray *header = PlyRichCells(lines[0]);
    NSUInteger columns = MIN(header.count, (NSUInteger)12);
    if (!columns) return;
    // Very narrow panes present each row as labeled fields so cells remain readable.
    if (columns > _tableCapacity) {
        for (NSUInteger row = 2; row < lines.count; row++) {
            NSArray *cells = PlyRichCells(lines[row]);
            for (NSUInteger col = 0; col < columns; col++) {
                NSString *label = col < header.count ? header[col] : @"";
                NSString *value = col < cells.count ? cells[col] : @"";
                if (!label.length && !value.length) continue;
                NSString *field = label.length ? [NSString stringWithFormat:@"**%@**: %@", label, value] : value;
                [self appendProse:field to:out];
            }
            PlyRichAppend(out, @"\n", @{NSFontAttributeName:PlyRichFont(7 * _scale, NSFontWeightRegular),
                NSParagraphStyleAttributeName:PlyRichParagraph(0, 0, 0, 0, 0)});
        }
        return;
    }
    NSTextTable *table = [NSTextTable new];
    table.numberOfColumns = columns;
    table.layoutAlgorithm = NSTextTableLayoutAlgorithmFixed;
    [table setContentWidth:100 type:NSTextBlockPercentageValueType];
    NSUInteger row = 0;
    for (NSUInteger i = 0; i < lines.count; i++) {
        if (i == 1) continue;
        NSArray *cells = PlyRichCells(lines[i]);
        for (NSUInteger col = 0; col < columns; col++) {
            NSTextTableBlock *block = [[NSTextTableBlock alloc] initWithTable:table startingRow:row
                rowSpan:1 startingColumn:col columnSpan:1];
            [block setWidth:10 * _scale type:NSTextBlockAbsoluteValueType forLayer:NSTextBlockPadding];
            [block setWidth:0 type:NSTextBlockAbsoluteValueType forLayer:NSTextBlockPadding edge:NSMinXEdge];
            if (i+1<lines.count)
                [block setWidth:.5 type:NSTextBlockAbsoluteValueType forLayer:NSTextBlockBorder edge:NSMaxYEdge];
            [block setBorderColor:NSColor.separatorColor];
            NSMutableParagraphStyle *style = [NSMutableParagraphStyle new];
            style.textBlocks = @[block];
            style.lineBreakMode = NSLineBreakByCharWrapping;
            CGFloat size = 15 * _scale;
            NSFont *font = PlyRichFont(size, row ? NSFontWeightRegular : NSFontWeightSemibold);
            NSString *cell = col < cells.count ? cells[col] : @"";
            NSMutableAttributedString *p = [PlyRichInline(cell, size, font) mutableCopy];
            if (p.length) [p addAttribute:NSParagraphStyleAttributeName value:style range:NSMakeRange(0, p.length)];
            [out appendAttributedString:p];
            PlyRichAppend(out, @"\n", @{NSFontAttributeName:font, NSParagraphStyleAttributeName:style});
        }
        row++;
    }
    PlyRichAppend(out, @"\n", @{NSFontAttributeName:PlyRichFont(6 * _scale, NSFontWeightRegular),
        NSParagraphStyleAttributeName:PlyRichParagraph(0, 0, 0, 0, 0)});
}
- (void)appendCode:(NSString *)code language:(NSString *)language key:(NSUInteger)key
                to:(NSMutableAttributedString *)out {
    NSUInteger start = out.length;
    NSArray *lines = [code componentsSeparatedByString:@"\n"];
    BOOL canCollapse = lines.count > 16;
    BOOL expanded = [_expanded containsObject:@(key)];
    NSString *shown = canCollapse && !expanded ?
        [[lines subarrayWithRange:NSMakeRange(0, 12)] componentsJoinedByString:@"\n"] : code;
    NSString *label = language.length ? language : @"Code";
    NSMutableParagraphStyle *headerStyle = [PlyRichParagraph(0, 0, 12 * _scale, 12 * _scale, 90 * _scale) mutableCopy];
    headerStyle.minimumLineHeight = 30 * _scale;
    headerStyle.paragraphSpacing = 6 * _scale;
    NSMutableDictionary *header = [@{NSFontAttributeName:PlyRichFont(12 * _scale, NSFontWeightMedium),
        NSForegroundColorAttributeName:NSColor.secondaryLabelColor,
        NSParagraphStyleAttributeName:headerStyle, PlyRichCodeAttribute:@(key),
        PlyRichHeaderAttribute:@(key)} mutableCopy];
    PlyRichAppend(out, [label stringByAppendingString:@"\n"], header);
    NSUInteger headerEnd = out.length;
    BOOL diff = [@[@"diff", @"patch"] containsObject:language.lowercaseString];
    NSMutableAttributedString *body = [PlyRichHighlighted(shown, _scale, diff) mutableCopy];
    if (body.length) {
        [body addAttribute:NSParagraphStyleAttributeName
                     value:PlyRichParagraph(0, 2 * _scale, 12 * _scale, 12 * _scale, 12 * _scale)
                     range:NSMakeRange(0, body.length)];
        [body addAttribute:PlyRichCodeAttribute value:@(key) range:NSMakeRange(0, body.length)];
    }
    [out appendAttributedString:body];
    PlyRichAppend(out, @"\n", @{NSFontAttributeName:PlyRichMono(13 * _scale, NSFontWeightRegular),
        NSParagraphStyleAttributeName:PlyRichParagraph(0, 2 * _scale, 12 * _scale, 12 * _scale, 12 * _scale),
        PlyRichCodeAttribute:@(key)});
    [_blocks addObject:@{@"key":@(key), @"header":[NSValue valueWithRange:NSMakeRange(start, headerEnd - start)],
        @"code":code, @"collapse":@(canCollapse), @"expanded":@(expanded)}];
    PlyRichAppend(out, @"\n", @{NSFontAttributeName:PlyRichFont(7 * _scale, NSFontWeightRegular),
        NSParagraphStyleAttributeName:PlyRichParagraph(0, 0, 0, 0, 0)});
}
- (void)render {
    _lastWidth = -1;
    NSMutableAttributedString *out = [NSMutableAttributedString new];
    [_blocks removeAllObjects];
    _hasTables = NO;
    NSArray<NSString *> *lines = [(_source ?: @"") componentsSeparatedByString:@"\n"];
    NSUInteger codeKey = 0;
    for (NSUInteger i = 0; i < lines.count; i++) {
        NSString *line = lines[i], *trim = PlyRichTrim(line);
        unichar marker = 0; NSUInteger count = 0;
        if (PlyRichFence(trim, &marker, &count)) {
            NSString *language = PlyRichTrim([trim substringFromIndex:count]);
            language = [language componentsSeparatedByCharactersInSet:NSCharacterSet.whitespaceCharacterSet].firstObject ?: @"";
            NSMutableArray *code = [NSMutableArray new];
            for (i++; i < lines.count; i++) {
                NSString *candidate = PlyRichTrim(lines[i]);
                unichar m = 0; NSUInteger n = 0;
                if (PlyRichFence(candidate, &m, &n) && m == marker && n >= count &&
                    !PlyRichTrim([candidate substringFromIndex:n]).length) break;
                [code addObject:lines[i]];
            }
            [self appendCode:[code componentsJoinedByString:@"\n"] language:language key:++codeKey to:out];
        } else if (i + 1 < lines.count && [line containsString:@"|"] && PlyRichTableRule(lines[i + 1])) {
            _hasTables = YES;
            NSMutableArray *table = [NSMutableArray arrayWithObjects:line, lines[++i], nil];
            while (i + 1 < lines.count && [lines[i + 1] containsString:@"|"] && PlyRichTrim(lines[i + 1]).length)
                [table addObject:lines[++i]];
            [self appendTable:table to:out];
        } else {
            [self appendProse:line to:out];
        }
    }
    // Preserve the user's selection when deltas change or complete Markdown syntax.
    NSArray<NSValue *> *selected = _textView.selectedRanges;
    NSString *old = [_storage.string copy];
    NSString *next = out.string;
    NSUInteger common = 0, limit = MIN(old.length, next.length);
    while (common < limit && [old characterAtIndex:common] == [next characterAtIndex:common]) common++;
    NSUInteger suffix = 0;
    while (suffix < limit - common &&
           [old characterAtIndex:old.length - suffix - 1] == [next characterAtIndex:next.length - suffix - 1]) suffix++;
    [_storage beginEditing];
    [_storage setAttributedString:out];
    [_storage endEditing];
    NSMutableArray *restored = [NSMutableArray new];
    for (NSValue *value in selected) {
        NSRange r = value.rangeValue;
        if (r.location >= old.length - suffix && suffix) {
            r.location = next.length - (old.length - r.location);
        } else if (r.location > common) {
            r.location = MIN(common, next.length);
            r.length = 0;
        }
        r.location = MIN(r.location, next.length);
        r.length = MIN(r.length, next.length - r.location);
        [restored addObject:[NSValue valueWithRange:r]];
    }
    if (restored.count) _textView.selectedRanges = restored;
    for (NSButton *button in _buttons) [button removeFromSuperview];
    [_buttons removeAllObjects];
    for (NSDictionary *block in _blocks) {
        NSUInteger key = [block[@"key"] unsignedIntegerValue];
        for (NSNumber *kind in ([block[@"collapse"] boolValue] ? @[@0, @1] : @[@0])) {
            NSButton *button = [NSButton buttonWithImage:[NSImage imageWithSystemSymbolName:
                (kind.integerValue ? ([block[@"expanded"] boolValue] ? @"chevron.up" : @"chevron.down") : @"doc.on.doc")
                accessibilityDescription:nil] target:self action:@selector(codeAction:)];
            button.bordered = NO;
            button.contentTintColor = NSColor.secondaryLabelColor;
            button.imagePosition = NSImageOnly;
            button.tag = (NSInteger)(key * 2 + kind.integerValue);
            button.toolTip = kind.integerValue ? ([block[@"expanded"] boolValue] ? @"Collapse code" : @"Expand code") : @"Copy code";
            button.accessibilityLabel = button.toolTip;
            [self addSubview:button];
            [_buttons addObject:button];
        }
    }
    _lastWidth = -1;
    [self setNeedsLayout:YES];
}
- (void)codeAction:(NSButton *)sender {
    NSUInteger key = (NSUInteger)sender.tag / 2;
    if (sender.tag % 2) {
        NSNumber *number = @(key);
        if ([_expanded containsObject:number]) [_expanded removeObject:number];
        else [_expanded addObject:number];
        [self render];
        [self.superview setNeedsLayout:YES];
        [NSNotificationCenter.defaultCenter postNotificationName:PlyRichTextDidChangeHeight object:self];
    } else {
        for (NSDictionary *block in _blocks) if ([block[@"key"] unsignedIntegerValue] == key) {
            NSPasteboard *pasteboard = NSPasteboard.generalPasteboard;
            [pasteboard clearContents];
            [pasteboard setString:block[@"code"] forType:NSPasteboardTypeString];
            sender.toolTip = @"Copied";
            sender.image = [NSImage imageWithSystemSymbolName:@"checkmark" accessibilityDescription:nil];
            __weak NSButton *weak = sender;
            dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(1.5 * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
                NSButton *button = weak;
                button.toolTip = @"Copy code";
                button.image = [NSImage imageWithSystemSymbolName:@"doc.on.doc" accessibilityDescription:nil];
            });
            break;
        }
    }
}
- (void)updateText:(NSString *)text scale:(CGFloat)scale {
    text = text ?: @"";
    scale = scale > 0 ? scale : 1;
    if ([_source isEqualToString:text] && fabs(_scale - scale) < .001) return;
    _source = [text copy];
    _scale = scale;
    [self render];
}
- (CGFloat)heightForWidth:(CGFloat)width {
    width = MAX(1, floor(width));
    if (_lastWidth == width) return _height;
    NSUInteger capacity = MIN((NSUInteger)12, MAX((NSUInteger)1, (NSUInteger)floor(width / (95 * _scale))));
    if (capacity != _tableCapacity) {
        _tableCapacity = capacity;
        if (_hasTables) [self render];
    }
    _lastWidth = width;
    _container.containerSize = NSMakeSize(width, CGFLOAT_MAX);
    _textView.frame = NSMakeRect(0, 0, width, MAX(1, _height));
    [_manager ensureLayoutForTextContainer:_container];
    _height = MAX(1, ceil(NSMaxY([_manager usedRectForTextContainer:_container])));
    _textView.frame = NSMakeRect(0, 0, width, _height);
    for (NSButton *button in _buttons) {
        NSUInteger key = (NSUInteger)button.tag / 2;
        NSDictionary *block = nil;
        for (NSDictionary *candidate in _blocks) if ([candidate[@"key"] unsignedIntegerValue] == key) {
            block = candidate; break;
        }
        NSRange range = [block[@"header"] rangeValue];
        if (!range.length || range.location >= _storage.length || width < 70) { button.hidden = YES; continue; }
        NSRange glyphs = [_manager glyphRangeForCharacterRange:NSMakeRange(range.location, 1) actualCharacterRange:NULL];
        if (!glyphs.length) { button.hidden = YES; continue; }
        NSRect rect = [_manager lineFragmentRectForGlyphAtIndex:glyphs.location effectiveRange:NULL];
        CGFloat size = MIN(24, MAX(16, 20 * _scale));
        CGFloat offset = button.tag % 2 ? size + 8 : 4;
        button.hidden = width < (button.tag % 2 ? 120 : 70);
        button.frame = NSMakeRect(MAX(0, width - size - offset), NSMidY(rect) - size / 2 + 3, size, size);
    }
    return _height;
}
- (void)layout {
    [super layout];
    [self heightForWidth:NSWidth(self.bounds)];
}
@end
