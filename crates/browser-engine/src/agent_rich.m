// Selectable, locally rendered assistant Markdown for the native timeline.
#import <AppKit/AppKit.h>

static NSString *const RoamRichCodeAttribute = @"RoamRichCode";
static NSString *const RoamRichHeaderAttribute = @"RoamRichHeader";
static NSString *const RoamRichInlineCodeAttribute = @"RoamRichInlineCode";
static NSString *const RoamRichQuoteAttribute = @"RoamRichQuote";
static NSString *const RoamRichTextDidChangeHeight = @"RoamRichTextDidChangeHeight";

static NSFont *RoamRichFont(CGFloat size, NSFontWeight weight) {
    return roamFont(size, weight);
}
static NSFont *RoamRichMono(CGFloat size, NSFontWeight weight) {
    return [NSFont monospacedSystemFontOfSize:size weight:weight];
}
static NSColor *RoamRichSurface(void) {
    return [NSColor.systemGrayColor colorWithAlphaComponent:0.12];
}
static NSRegularExpression *RoamRichRegex(NSString *pattern) {
    return [NSRegularExpression regularExpressionWithPattern:pattern options:0 error:nil];
}
static NSParagraphStyle *RoamRichParagraph(CGFloat spacing, CGFloat lineSpacing,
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
static void RoamRichAppend(NSMutableAttributedString *out, NSString *s, NSDictionary *attrs) {
    [out appendAttributedString:[[NSAttributedString alloc] initWithString:s attributes:attrs]];
}
static NSAttributedString *RoamRichInline(NSString *s, CGFloat size, NSFont *font) {
    // Foundation's Markdown parser can create image attachments. Keep only the alt text.
    static NSRegularExpression *images;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        images = RoamRichRegex(@"!\\[([^\\]]*)\\]\\([^\\n)]*\\)");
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
            f = RoamRichMono(size * .94, NSFontWeightRegular);
            [result addAttribute:RoamRichInlineCodeAttribute value:@YES range:range];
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
    // Detect URLs in rendered prose only. Markdown links and inline code retain their own behavior.
    static NSRegularExpression *bareURLs;
    static dispatch_once_t urlsOnce;
    dispatch_once(&urlsOnce, ^{ bareURLs = RoamRichRegex(@"(?i)\\bhttps?://[^\\s<>\\\"`]+"); });
    [bareURLs enumerateMatchesInString:result.string options:0 range:NSMakeRange(0, result.length)
        usingBlock:^(NSTextCheckingResult *match, __unused NSMatchingFlags flags, __unused BOOL *stop) {
        if (!match) return;
        NSRange range = match.range;
        while (range.length) {
            unichar last = [result.string characterAtIndex:NSMaxRange(range) - 1];
            BOOL trim = [@".,;:!?" rangeOfString:[NSString stringWithFormat:@"%C", last]].location != NSNotFound;
            if (last == ')' || last == ']') {
                unichar opening = last == ')' ? '(' : '[';
                NSUInteger opens = 0, closes = 0;
                for (NSUInteger i = range.location; i < NSMaxRange(range); i++) {
                    unichar c = [result.string characterAtIndex:i];
                    if (c == opening) opens++;
                    if (c == last) closes++;
                }
                trim = closes > opens;
            }
            if (!trim) break;
            range.length--;
        }
        if (!range.length) return;
        __block BOOL occupied = NO;
        for (NSString *attribute in @[RoamRichInlineCodeAttribute, NSLinkAttributeName]) {
            [result enumerateAttribute:attribute inRange:range options:0
                usingBlock:^(id value, __unused NSRange part, BOOL *stop) {
                if (value) { occupied = YES; *stop = YES; }
            }];
            if (occupied) return;
        }
        NSURL *url = [NSURL URLWithString:[result.string substringWithRange:range]];
        if (!url.host.length || ![@[@"http", @"https"] containsObject:url.scheme.lowercaseString ?: @""]) return;
        [result addAttribute:NSLinkAttributeName value:url range:range];
        [result addAttribute:NSForegroundColorAttributeName value:NSColor.linkColor range:range];
        [result addAttribute:NSUnderlineStyleAttributeName value:@(NSUnderlineStyleSingle) range:range];
    }];
    [result enumerateAttribute:NSLinkAttributeName inRange:NSMakeRange(0, result.length) options:0
        usingBlock:^(id link, NSRange range, __unused BOOL *stop) {
        if (link) {
            NSString *destination = [link isKindOfClass:NSURL.class] ? [link absoluteString] : [link description];
            if (destination.length) [result addAttribute:NSToolTipAttributeName value:destination range:range];
        }
    }];
    return result;
}
static NSString *RoamRichTrim(NSString *s) {
    return [s stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
}
static NSArray<NSString *> *RoamRichCells(NSString *line) {
    NSString *s = RoamRichTrim(line);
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
        if (c == '|' && !code) { [cells addObject:RoamRichTrim(cell)]; [cell setString:@""]; }
        else [cell appendFormat:@"%C", c];
    }
    if (escaped) [cell appendString:@"\\"];
    [cells addObject:RoamRichTrim(cell)];
    return cells;
}
static BOOL RoamRichTableRule(NSString *line) {
    if (![line containsString:@"|"]) return NO;
    for (NSString *cell in RoamRichCells(line)) {
        NSString *s = [cell stringByReplacingOccurrencesOfString:@":" withString:@""];
        if (s.length < 3 || [s rangeOfCharacterFromSet:
            [[NSCharacterSet characterSetWithCharactersInString:@"-"] invertedSet]].location != NSNotFound) return NO;
    }
    return YES;
}
static BOOL RoamRichFence(NSString *trim, unichar *marker, NSUInteger *count) {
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
static NSAttributedString *RoamRichHighlighted(NSString *code, CGFloat scale, BOOL diff) {
    CGFloat size = roamChatCodeFont * scale;
    NSMutableAttributedString *out = [[NSMutableAttributedString alloc] initWithString:code attributes:@{
        NSFontAttributeName:RoamRichMono(size, NSFontWeightRegular),
        NSForegroundColorAttributeName:NSColor.labelColor
    }];
    static NSRegularExpression *tokens;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        tokens = RoamRichRegex(@"(?m)(//[^\\n]*|#[^\\n]*|/\\*[\\s\\S]*?\\*/)|"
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
@interface RoamRichLayoutManager : NSLayoutManager
@end
@implementation RoamRichLayoutManager
- (void)drawBackgroundForGlyphRange:(NSRange)glyphRange atPoint:(NSPoint)origin {
    NSTextStorage *storage = self.textStorage;
    if (storage.length) {
        NSRange chars = [self characterRangeForGlyphRange:glyphRange actualGlyphRange:NULL];
        [storage enumerateAttribute:RoamRichInlineCodeAttribute inRange:chars options:0
                        usingBlock:^(id value, NSRange range, __unused BOOL *stop) {
            if (!value) return;
            NSRange glyphs = [self glyphRangeForCharacterRange:range actualCharacterRange:NULL];
            glyphs = NSIntersectionRange(glyphs, glyphRange);
            while (glyphs.length) {
                NSRange fragment;
                [self lineFragmentRectForGlyphAtIndex:glyphs.location effectiveRange:&fragment];
                NSRange part = NSIntersectionRange(glyphs, fragment);
                NSTextContainer *container = [self textContainerForGlyphAtIndex:part.location effectiveRange:NULL];
                if (!part.length || !container) break;
                NSRect r = [self boundingRectForGlyphRange:part inTextContainer:container];
                r = NSOffsetRect(NSInsetRect(r, -3, 1), origin.x, origin.y);
                [RoamRichSurface() setFill];
                [[NSBezierPath bezierPathWithRoundedRect:r xRadius:4 yRadius:4] fill];
                glyphs = NSMakeRange(NSMaxRange(part), NSMaxRange(glyphs) - NSMaxRange(part));
            }
        }];
        [storage enumerateAttribute:RoamRichQuoteAttribute inRange:chars options:0
                        usingBlock:^(NSArray *quote, NSRange range, __unused BOOL *stop) {
            if (!quote) return;
            NSRange full;
            [storage attribute:RoamRichQuoteAttribute atIndex:range.location longestEffectiveRange:&full
                       inRange:NSMakeRange(0, storage.length)];
            NSRange glyphs = [self glyphRangeForCharacterRange:full actualCharacterRange:NULL];
            if (!glyphs.length) return;
            NSRect first = [self lineFragmentRectForGlyphAtIndex:glyphs.location effectiveRange:NULL];
            NSRect last = [self lineFragmentRectForGlyphAtIndex:NSMaxRange(glyphs) - 1 effectiveRange:NULL];
            CGFloat scale = [quote[1] doubleValue];
            [NSColor.separatorColor setFill];
            for (NSUInteger depth = 0; depth < [quote[0] unsignedIntegerValue]; depth++) {
                NSRect r = NSMakeRect(origin.x + (2 + 14 * depth) * scale,
                    origin.y + NSMinY(first) + 2 * scale, 2 * scale,
                    MAX(1, NSMaxY(last) - NSMinY(first) - 4 * scale));
                [[NSBezierPath bezierPathWithRoundedRect:r xRadius:scale yRadius:scale] fill];
            }
        }];
        [storage enumerateAttribute:RoamRichCodeAttribute inRange:chars options:0
                        usingBlock:^(id value, NSRange range, __unused BOOL *stop) {
            if (!value) return;
            NSRange full;
            [storage attribute:RoamRichCodeAttribute atIndex:range.location longestEffectiveRange:&full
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
            [RoamRichSurface() setFill];
            [[NSBezierPath bezierPathWithRoundedRect:r xRadius:9 yRadius:9] fill];
        }];
    }
    [super drawBackgroundForGlyphRange:glyphRange atPoint:origin];
}
@end

// Let keyboard users traverse and activate the same links exposed to accessibility.
@interface RoamRichTextView : NSTextView
@end
@implementation RoamRichTextView
- (BOOL)selectLinkFrom:(NSUInteger)position backwards:(BOOL)backwards {
    NSTextStorage *storage = self.textStorage;
    if (!storage.length) return NO;
    __block NSRange found = NSMakeRange(NSNotFound, 0);
    [storage enumerateAttribute:NSLinkAttributeName inRange:NSMakeRange(0, storage.length)
        options:(backwards ? NSAttributedStringEnumerationReverse : 0)
        usingBlock:^(id link, NSRange range, BOOL *stop) {
        if (link && (backwards ? NSMaxRange(range) <= position : range.location >= position)) {
            found = range;
            *stop = YES;
        }
    }];
    if (found.location == NSNotFound) return NO;
    self.selectedRange = found;
    [self scrollRangeToVisible:found];
    return YES;
}
- (BOOL)becomeFirstResponder {
    BOOL accepted = [super becomeFirstResponder];
    NSEvent *event = NSApp.currentEvent;
    if (accepted && event.type == NSEventTypeKeyDown && event.keyCode == 48) {
        BOOL backwards = (event.modifierFlags & NSEventModifierFlagShift) != 0;
        [self selectLinkFrom:backwards ? self.textStorage.length : 0 backwards:backwards];
    }
    return accepted;
}
- (void)keyDown:(NSEvent *)event {
    if (event.keyCode == 48) {
        BOOL backwards = (event.modifierFlags & NSEventModifierFlagShift) != 0;
        NSRange selected = self.selectedRange;
        if ([self selectLinkFrom:backwards ? selected.location : NSMaxRange(selected) backwards:backwards]) return;
        if (backwards) [self.window selectPreviousKeyView:self];
        else [self.window selectNextKeyView:self];
        return;
    }
    if (event.keyCode == 36 || event.keyCode == 76 || event.keyCode == 49) {
        NSRange selected = self.selectedRange;
        if (selected.length && NSMaxRange(selected) <= self.textStorage.length) {
            NSRange linkRange;
            id link = [self.textStorage attribute:NSLinkAttributeName atIndex:selected.location
                            longestEffectiveRange:&linkRange inRange:NSMakeRange(0, self.textStorage.length)];
            id delegate = self.delegate;
            if (link && NSEqualRanges(linkRange, selected) &&
                [delegate respondsToSelector:@selector(textView:clickedOnLink:atIndex:)]) {
                [delegate textView:self clickedOnLink:link atIndex:selected.location];
                return;
            }
        }
    }
    [super keyDown:event];
}
@end

@interface RoamRichText : NSView <NSTextViewDelegate, NSLayoutManagerDelegate>
@property(copy) void (^openURL)(NSString *);
- (void)updateText:(NSString *)text scale:(CGFloat)scale;
- (CGFloat)heightForWidth:(CGFloat)width;
@end
@implementation RoamRichText {
    NSTextView *_textView;
    NSTextStorage *_storage;
    RoamRichLayoutManager *_manager;
    NSTextContainer *_container;
    NSString *_source;
    CGFloat _scale, _lastWidth, _height;
    CGFloat _tableWidth;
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
    _expanded = [NSMutableSet new];
    _blocks = [NSMutableArray new];
    _buttons = [NSMutableArray new];
    _storage = [NSTextStorage new];
    _manager = [RoamRichLayoutManager new];
    _manager.delegate=self;
    _container = [[NSTextContainer alloc] initWithSize:NSMakeSize(1, CGFLOAT_MAX)];
    _container.lineFragmentPadding = 0;
    _container.widthTracksTextView = NO;
    [_storage addLayoutManager:_manager];
    [_manager addTextContainer:_container];
    _textView = [[RoamRichTextView alloc] initWithFrame:NSZeroRect textContainer:_container];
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
// Keep short inline tokens such as --locked intact. TextKit can still
// character-wrap a token that exceeds an entire line without changing copy.
- (BOOL)layoutManager:(NSLayoutManager *)manager shouldBreakLineByWordBeforeCharacterAtIndex:(NSUInteger)index {
    if (!index || index>=_storage.length) return YES;
    NSRange run;
    if (![_storage attribute:RoamRichInlineCodeAttribute atIndex:index effectiveRange:&run] ||
        index==run.location) return YES;
    return [NSCharacterSet.whitespaceAndNewlineCharacterSet characterIsMember:[_storage.string characterAtIndex:index-1]];
}
- (BOOL)textView:(NSTextView *)view clickedOnLink:(id)link atIndex:(NSUInteger)index {
    NSURL *url=[link isKindOfClass:NSURL.class]?link:[NSURL URLWithString:[link description]];
    if (url.fileURL && !url.host.length) [NSWorkspace.sharedWorkspace activateFileViewerSelectingURLs:@[url]];
    else if (self.openURL && [@[@"http",@"https"] containsObject:url.scheme.lowercaseString ?: @""]) self.openURL(url.absoluteString);
    return YES;
}
- (void)appendProse:(NSString *)line to:(NSMutableAttributedString *)out {
    CGFloat s = roamChatFont * _scale;
    NSString *trim = RoamRichTrim(line);
    if (!trim.length) {
        RoamRichAppend(out, @"\n", @{NSFontAttributeName:RoamRichFont(7 * _scale, NSFontWeightRegular),
            NSParagraphStyleAttributeName:RoamRichParagraph(0, 0, 0, 0, 0)});
        return;
    }
    NSUInteger heading = 0;
    while (heading < MIN((NSUInteger)6, trim.length) && [trim characterAtIndex:heading] == '#') heading++;
    NSFont *font = RoamRichFont(s, NSFontWeightRegular);
    CGFloat indent = 0, first = 0, tail = 0, spacing = 2 * _scale;
    NSString *prefix = @"";
    NSUInteger quoteDepth = 0;
    if (heading && heading < trim.length && [trim characterAtIndex:heading] == ' ') {
        trim = RoamRichTrim([trim substringFromIndex:heading + 1]);
        font = RoamRichFont((heading == 1 ? 20 : heading == 2 ? 17 : 15) * _scale, NSFontWeightSemibold);
        spacing = 5 * _scale;
    } else if ([trim hasPrefix:@">"]) {
        while ([trim hasPrefix:@">"] && quoteDepth < 6) {
            quoteDepth++;
            trim = RoamRichTrim([trim substringFromIndex:1]);
        }
        indent = (10 + 14 * quoteDepth) * _scale;
        first = indent;
    } else {
        static NSRegularExpression *list;
        static dispatch_once_t once;
        dispatch_once(&once, ^{ list = RoamRichRegex(@"^(?:([-*+])|([0-9]+[.)]))\\s+"); });
        NSTextCheckingResult *match = [list firstMatchInString:trim options:0 range:NSMakeRange(0, trim.length)];
        if (match) {
            NSUInteger leading = [line rangeOfString:trim].location;
            CGFloat depth = MIN(leading == NSNotFound ? 0 : leading / 2, (NSUInteger)6) * 13 * _scale;
            prefix = [match rangeAtIndex:2].location != NSNotFound ?
                [[trim substringWithRange:[match rangeAtIndex:2]] stringByAppendingString:@"  "] : @"•  ";
            trim = [trim substringFromIndex:NSMaxRange(match.range)];
            if ([trim hasPrefix:@"[ ] "] || [trim hasPrefix:@"[x] "] || [trim hasPrefix:@"[X] "]) {
                prefix = [trim hasPrefix:@"[ ]"] ? @"☐  " : @"☑  ";
                trim = [trim substringFromIndex:4];
            }
            first = depth; indent = depth + 20 * _scale;
        }
    }
    NSMutableAttributedString *p = [RoamRichInline(trim, s, font) mutableCopy];
    if (prefix.length) {
        NSAttributedString *lead = [[NSAttributedString alloc] initWithString:prefix attributes:@{
            NSFontAttributeName:font, NSForegroundColorAttributeName:NSColor.secondaryLabelColor}];
        [p insertAttributedString:lead atIndex:0];
    }
    NSMutableParagraphStyle *style = [RoamRichParagraph(spacing, 0, indent, first, tail) mutableCopy];
    style.minimumLineHeight = roamChatLine * _scale;
    NSArray *quote = quoteDepth ? @[@(quoteDepth), @(_scale)] : nil;
    if (p.length) {
        [p addAttribute:NSParagraphStyleAttributeName value:style range:NSMakeRange(0, p.length)];
        if (quote) [p addAttribute:RoamRichQuoteAttribute value:quote range:NSMakeRange(0, p.length)];
    }
    [out appendAttributedString:p];
    NSMutableDictionary *end = [@{NSFontAttributeName:font, NSParagraphStyleAttributeName:style} mutableCopy];
    if (quote) end[RoamRichQuoteAttribute] = quote;
    RoamRichAppend(out, @"\n", end);
}
- (void)appendTable:(NSArray<NSString *> *)lines to:(NSMutableAttributedString *)out {
    NSMutableArray<NSString *> *header = [RoamRichCells(lines[0]) mutableCopy];
    // A single strong span can cross the column separator. Native table
    // cells parse independently and the header already uses semibold.
    if (header.count > 1 && [header.firstObject hasPrefix:@"**"] &&
        [header.lastObject hasSuffix:@"**"] &&
        ![[header.firstObject substringFromIndex:2] containsString:@"**"] &&
        ![[header.lastObject substringToIndex:header.lastObject.length-2] containsString:@"**"]) {
        header[0] = [header.firstObject substringFromIndex:2];
        header[header.count-1] = [header.lastObject substringToIndex:header.lastObject.length-2];
    }
    NSUInteger columns = header.count;
    if (!columns) return;
    // Reserve room for complete words, then distribute remaining space by content width.
    CGFloat size = 13 * _scale, padding = 8 * _scale;
    NSMutableArray<NSNumber *> *minimum = [NSMutableArray new], *desired = [NSMutableArray new];
    for (NSUInteger col = 0; col < columns; col++) {
        [minimum addObject:@(36 * _scale)];
        [desired addObject:@(36 * _scale)];
    }
    for (NSUInteger row = 0; row < lines.count; row++) {
        if (row == 1) continue;
        NSArray *cells = row ? RoamRichCells(lines[row]) : header;
        for (NSUInteger col = 0; col < MIN(columns, cells.count); col++) {
            NSFont *font = RoamRichFont(size, row ? NSFontWeightRegular : NSFontWeightSemibold);
            NSAttributedString *cell = RoamRichInline(cells[col], size, font);
            CGFloat longest = [minimum[col] doubleValue];
            for (NSString *word in [cell.string componentsSeparatedByCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet]) {
                CGFloat wordWidth = [word sizeWithAttributes:@{NSFontAttributeName:font}].width;
                longest = MAX(longest, ceil(wordWidth + 2 * _scale));
            }
            minimum[col] = @(longest);
            desired[col] = @(MAX([desired[col] doubleValue], MIN(320 * _scale, [cell size].width)));
        }
    }
    CGFloat required = padding * columns, demand = 0;
    for (NSUInteger col = 0; col < columns; col++) {
        CGFloat low = [minimum[col] doubleValue];
        required += low;
        demand += MAX(0, [desired[col] doubleValue] - low);
    }
    // Very narrow panes present each row as labeled fields before words are split.
    if (columns > 12 || required + 2 * _scale > _tableWidth) {
        if (lines.count == 2) {
            for (NSString *label in header) [self appendProse:label to:out];
        }
        for (NSUInteger row = 2; row < lines.count; row++) {
            NSArray *cells = row ? RoamRichCells(lines[row]) : header;
            for (NSUInteger col = 0; col < columns; col++) {
                NSString *label = col < header.count ? header[col] : @"";
                NSString *value = col < cells.count ? cells[col] : @"";
                if (!label.length && !value.length) continue;
                NSString *field = label.length ? [NSString stringWithFormat:@"**%@**: %@", label, value] : value;
                [self appendProse:field to:out];
            }
            RoamRichAppend(out, @"\n", @{NSFontAttributeName:RoamRichFont(7 * _scale, NSFontWeightRegular),
                NSParagraphStyleAttributeName:RoamRichParagraph(0, 0, 0, 0, 0)});
        }
        return;
    }
    CGFloat extra = MAX(0, _tableWidth - required - 2 * _scale);
    NSMutableArray<NSNumber *> *widths = [NSMutableArray new];
    for (NSUInteger col = 0; col < columns; col++) {
        CGFloat low = [minimum[col] doubleValue];
        CGFloat need = MAX(0, [desired[col] doubleValue] - low);
        CGFloat share = demand > 0 ? MIN(extra, demand) * need / demand : 0;
        CGFloat surplus = MAX(0, extra - demand) / columns;
        [widths addObject:@(low + share + surplus)];
    }
    NSTextTable *table = [NSTextTable new];
    table.numberOfColumns = columns;
    table.layoutAlgorithm = NSTextTableLayoutAlgorithmFixed;
    [table setContentWidth:100 type:NSTextBlockPercentageValueType];
    NSUInteger row = 0;
    for (NSUInteger i = 0; i < lines.count; i++) {
        if (i == 1) continue;
        NSArray *cells = i ? RoamRichCells(lines[i]) : header;
        for (NSUInteger col = 0; col < columns; col++) {
            NSTextTableBlock *block = [[NSTextTableBlock alloc] initWithTable:table startingRow:row
                rowSpan:1 startingColumn:col columnSpan:1];
            [block setContentWidth:[widths[col] doubleValue] type:NSTextBlockAbsoluteValueType];
            [block setWidth:padding type:NSTextBlockAbsoluteValueType forLayer:NSTextBlockPadding];
            [block setWidth:0 type:NSTextBlockAbsoluteValueType forLayer:NSTextBlockPadding edge:NSMinXEdge];
            if (i+1<lines.count)
                [block setWidth:.5 type:NSTextBlockAbsoluteValueType forLayer:NSTextBlockBorder edge:NSMaxYEdge];
            [block setBorderColor:NSColor.separatorColor];
            NSMutableParagraphStyle *style = [NSMutableParagraphStyle new];
            style.textBlocks = @[block];
            style.lineBreakMode = NSLineBreakByWordWrapping;
            NSFont *font = RoamRichFont(size, row ? NSFontWeightRegular : NSFontWeightSemibold);
            NSString *cell = col < cells.count ? cells[col] : @"";
            NSMutableAttributedString *p = [RoamRichInline(cell, size, font) mutableCopy];
            if (p.length) [p addAttribute:NSParagraphStyleAttributeName value:style range:NSMakeRange(0, p.length)];
            [out appendAttributedString:p];
            RoamRichAppend(out, @"\n", @{NSFontAttributeName:font, NSParagraphStyleAttributeName:style});
        }
        row++;
    }
    RoamRichAppend(out, @"\n", @{NSFontAttributeName:RoamRichFont(6 * _scale, NSFontWeightRegular),
        NSParagraphStyleAttributeName:RoamRichParagraph(0, 0, 0, 0, 0)});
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
    NSMutableParagraphStyle *headerStyle = [RoamRichParagraph(0, 0, 12 * _scale, 12 * _scale, 90 * _scale) mutableCopy];
    headerStyle.minimumLineHeight = 30 * _scale;
    headerStyle.paragraphSpacing = 6 * _scale;
    NSMutableDictionary *header = [@{NSFontAttributeName:RoamRichFont(12 * _scale, NSFontWeightMedium),
        NSForegroundColorAttributeName:NSColor.secondaryLabelColor,
        NSParagraphStyleAttributeName:headerStyle, RoamRichCodeAttribute:@(key),
        RoamRichHeaderAttribute:@(key)} mutableCopy];
    RoamRichAppend(out, [label stringByAppendingString:@"\n"], header);
    NSUInteger headerEnd = out.length;
    BOOL diff = [@[@"diff", @"patch"] containsObject:language.lowercaseString];
    NSMutableAttributedString *body = [RoamRichHighlighted(shown, _scale, diff) mutableCopy];
    if (body.length) {
        [body addAttribute:NSParagraphStyleAttributeName
                     value:RoamRichParagraph(0, 2 * _scale, 12 * _scale, 12 * _scale, 12 * _scale)
                     range:NSMakeRange(0, body.length)];
        [body addAttribute:RoamRichCodeAttribute value:@(key) range:NSMakeRange(0, body.length)];
    }
    [out appendAttributedString:body];
    RoamRichAppend(out, @"\n", @{NSFontAttributeName:RoamRichMono(roamChatCodeFont * _scale, NSFontWeightRegular),
        NSParagraphStyleAttributeName:RoamRichParagraph(0, 2 * _scale, 12 * _scale, 12 * _scale, 12 * _scale),
        RoamRichCodeAttribute:@(key)});
    [_blocks addObject:@{@"key":@(key), @"header":[NSValue valueWithRange:NSMakeRange(start, headerEnd - start)],
        @"code":code, @"collapse":@(canCollapse), @"expanded":@(expanded)}];
    RoamRichAppend(out, @"\n", @{NSFontAttributeName:RoamRichFont(7 * _scale, NSFontWeightRegular),
        NSParagraphStyleAttributeName:RoamRichParagraph(0, 0, 0, 0, 0)});
}
- (void)render {
    _lastWidth = -1;
    NSMutableAttributedString *out = [NSMutableAttributedString new];
    [_blocks removeAllObjects];
    _hasTables = NO;
    NSArray<NSString *> *lines = [(_source ?: @"") componentsSeparatedByString:@"\n"];
    NSUInteger codeKey = 0;
    for (NSUInteger i = 0; i < lines.count; i++) {
        NSString *line = lines[i], *trim = RoamRichTrim(line);
        unichar marker = 0; NSUInteger count = 0;
        if (RoamRichFence(trim, &marker, &count)) {
            NSString *language = RoamRichTrim([trim substringFromIndex:count]);
            language = [language componentsSeparatedByCharactersInSet:NSCharacterSet.whitespaceCharacterSet].firstObject ?: @"";
            NSMutableArray *code = [NSMutableArray new];
            for (i++; i < lines.count; i++) {
                NSString *candidate = RoamRichTrim(lines[i]);
                unichar m = 0; NSUInteger n = 0;
                if (RoamRichFence(candidate, &m, &n) && m == marker && n >= count &&
                    !RoamRichTrim([candidate substringFromIndex:n]).length) break;
                [code addObject:lines[i]];
            }
            [self appendCode:[code componentsJoinedByString:@"\n"] language:language key:++codeKey to:out];
        } else if (i + 1 < lines.count && [line containsString:@"|"] && RoamRichTableRule(lines[i + 1])) {
            _hasTables = YES;
            NSMutableArray *table = [NSMutableArray arrayWithObjects:line, lines[++i], nil];
            while (i + 1 < lines.count && [lines[i + 1] containsString:@"|"] && RoamRichTrim(lines[i + 1]).length)
                [table addObject:lines[++i]];
            [self appendTable:table to:out];
        } else {
            [self appendProse:line to:out];
            // The final synthetic newline would leave a blank row above actions.
            if (i+1==lines.count && out.length && [out.string hasSuffix:@"\n"])
                [out deleteCharactersInRange:NSMakeRange(out.length-1,1)];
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
    // Keep focus, hover and copy confirmation across deltas and table reflow.
    NSMutableDictionary<NSNumber *, NSButton *> *previous = [NSMutableDictionary dictionary];
    for (NSButton *button in _buttons) previous[@(button.tag)] = button;
    [_buttons removeAllObjects];
    for (NSDictionary *block in _blocks) {
        NSInteger base = [block[@"key"] integerValue] * 2;
        for (NSInteger kind = 0; kind <= [block[@"collapse"] boolValue]; kind++) {
            NSNumber *tag = @(base + kind);
            NSButton *button = previous[tag];
            if (button) {
                [previous removeObjectForKey:tag];
            } else {
                button = [RoamAgentButton buttonWithImage:[NSImage imageWithSystemSymbolName:@"doc.on.doc"
                    accessibilityDescription:nil] target:self action:@selector(codeAction:)];
                button.bordered = NO;
                button.contentTintColor = NSColor.secondaryLabelColor;
                button.imagePosition = NSImageOnly;
                button.tag = tag.integerValue;
                button.toolTip = button.accessibilityLabel = @"Copy code";
                [self addSubview:button];
            }
            if (kind) {
                BOOL expanded = [block[@"expanded"] boolValue];
                button.image = [NSImage imageWithSystemSymbolName:expanded ? @"chevron.up" : @"chevron.down"
                    accessibilityDescription:nil];
                button.toolTip = button.accessibilityLabel = expanded ? @"Collapse code" : @"Expand code";
            }
            [_buttons addObject:button];
        }
    }
    for (NSButton *button in previous.allValues) [button removeFromSuperview];
    _lastWidth = -1;
    [self setNeedsLayout:YES];
}
- (void)resetCopy:(NSButton *)button {
    button.toolTip = button.accessibilityLabel = @"Copy code";
    button.image = [NSImage imageWithSystemSymbolName:@"doc.on.doc" accessibilityDescription:nil];
}
- (void)codeAction:(NSButton *)sender {
    NSUInteger key = (NSUInteger)sender.tag / 2;
    if (sender.tag % 2) {
        NSNumber *number = @(key);
        if ([_expanded containsObject:number]) [_expanded removeObject:number];
        else [_expanded addObject:number];
        [self render];
        [self.superview setNeedsLayout:YES];
        [NSNotificationCenter.defaultCenter postNotificationName:RoamRichTextDidChangeHeight object:self];
    } else {
        for (NSDictionary *block in _blocks) if ([block[@"key"] unsignedIntegerValue] == key) {
            NSPasteboard *pasteboard = NSPasteboard.generalPasteboard;
            [pasteboard clearContents];
            [pasteboard setString:block[@"code"] forType:NSPasteboardTypeString];
            [NSObject cancelPreviousPerformRequestsWithTarget:self selector:@selector(resetCopy:) object:sender];
            sender.toolTip = sender.accessibilityLabel = @"Copied";
            sender.image = [NSImage imageWithSystemSymbolName:@"checkmark" accessibilityDescription:nil];
            [self performSelector:@selector(resetCopy:) withObject:sender afterDelay:1.5];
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
    if (width != _tableWidth) {
        _tableWidth = width;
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
        CGFloat hitWidth = MAX(32, 34 * _scale), hitHeight = MAX(28, 30 * _scale);
        CGFloat offset = button.tag % 2 ? hitWidth + 4 : 2;
        button.hidden = width < (button.tag % 2 ? 2 * hitWidth + 38 * _scale : hitWidth + 32 * _scale);
        button.frame = NSMakeRect(MAX(0, width - hitWidth - offset),
            NSMidY(rect) - hitHeight / 2 + 3 * _scale, hitWidth, hitHeight);
    }
    return _height;
}
- (void)layout {
    [super layout];
    [self heightForWidth:NSWidth(self.bounds)];
}
@end
