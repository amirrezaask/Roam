// Native, per-conversation Agent composer. Included by macos.m under ARC.
// Colors adapt to the effective appearance, including when a window changes appearance.
static NSColor *plyComposerColor(CGFloat light, CGFloat dark, CGFloat alpha) {
    return [NSColor colorWithName:nil dynamicProvider:^NSColor *(NSAppearance *appearance) {
        BOOL isDark = [[appearance bestMatchFromAppearancesWithNames:
            @[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]] isEqual:NSAppearanceNameDarkAqua];
        CGFloat value = isDark ? dark : light;
        return [NSColor colorWithWhite:value alpha:alpha];
    }];
}

static NSColor *plyPermissionWarningColor(void) {
    return [NSColor colorWithName:nil dynamicProvider:^NSColor *(NSAppearance *appearance) {
        BOOL dark = [[appearance bestMatchFromAppearancesWithNames:
            @[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]] isEqual:NSAppearanceNameDarkAqua];
        return dark ? [NSColor colorWithSRGBRed:1 green:.65 blue:.39 alpha:1]
                    : [NSColor colorWithSRGBRed:.60 green:.22 blue:.04 alpha:1];
    }];
}

// A quiet native card for attachments, queued messages and completion results.
@interface PlyComposerPanel : NSView
@property(nonatomic) CGFloat radius;
@end
@implementation PlyComposerPanel
- (BOOL)isFlipped { return YES; }
- (void)drawRect:(NSRect)dirty {
    if (!self.radius) return;
    NSBezierPath *path = [NSBezierPath bezierPathWithRoundedRect:NSInsetRect(self.bounds, .5, .5)
        xRadius:self.radius yRadius:self.radius];
    [plyComposerColor(.985, .19, 1) setFill];
    [path fill];
    [plyComposerColor(.87, .29, 1) setStroke];
    path.lineWidth = 1;
    [path stroke];
}
@end

// A scroll can move several rows under a stationary mouse without delivering
// matching per-row exit events. The document owns exactly one highlighted row.
@class PlyComposerButton;
@interface PlyComposerList : PlyComposerPanel
@property(nonatomic) BOOL keepsSelection;
@property(nonatomic,weak) PlyComposerButton *activeRow;
- (void)activate:(PlyComposerButton *)row keyboard:(BOOL)keyboard;
- (void)pointAtWindowPosition:(NSPoint)location;
@end

typedef NS_ENUM(NSInteger, PlyComposerButtonStyle) {
    PlyComposerButtonIcon,
    PlyComposerButtonMenu,
    PlyComposerButtonFooter,
    PlyComposerButtonPrimary,
    PlyComposerButtonUsage,
    PlyComposerButtonAttachment
};

@interface PlyComposerButton : PlyAgentButton
@property(nonatomic) BOOL reservesCheckmark;
@property(nonatomic, copy) NSString *suffix;
@property(nonatomic) CGFloat fraction;
@property(nonatomic) PlyComposerButtonStyle composerStyle;
@property(nonatomic, copy) NSString *decorSymbol;
@property(nonatomic, strong) NSColor *decorColor;
@property(nonatomic, strong) NSImage *attachmentImage;
@property(nonatomic, strong) NSColor *titleColor;
@end
@implementation PlyComposerButton
- (BOOL)tracksPointer { return ![self.superview isKindOfClass:PlyComposerList.class]; }
- (void)drawRect:(NSRect)dirty {
    if (self.composerStyle == PlyComposerButtonUsage) {
        [self drawInteractionWithRadius:13];
        NSPoint center = NSMakePoint(NSMidX(self.bounds), NSMidY(self.bounds));
        NSBezierPath *ring = [NSBezierPath bezierPathWithOvalInRect:NSMakeRect(center.x - 6, center.y - 6, 12, 12)];
        ring.lineWidth = 2.5;
        [plyComposerColor(.78, .35, 1) setStroke];
        [ring stroke];
        NSBezierPath *arc = [NSBezierPath bezierPath];
        if (self.fraction>0) [arc appendBezierPathWithArcWithCenter:center radius:6 startAngle:90 endAngle:90-self.fraction*360 clockwise:YES];
        arc.lineWidth = 2.5;
        arc.lineCapStyle = NSLineCapStyleRound;
        [NSColor.secondaryLabelColor setStroke];
        [arc stroke];
        return;
    }
    if (self.composerStyle == PlyComposerButtonPrimary) {
        CGFloat inset=self.enabled && self.highlighted ? 6 : 5;
        NSRect circle = NSInsetRect(self.bounds, inset, inset);
        NSColor *fill=plyComposerColor(.78,.34,1);
        if (self.enabled) {
            if ([self.decorSymbol isEqual:@"arrow.up"]) {
                fill=[NSColor colorWithSRGBRed:58.0/255 green:131.0/255 blue:247.0/255 alpha:1];
                if (self.highlighted || self.hovered)
                    fill=[fill blendedColorWithFraction:self.highlighted ? .24 : .12 ofColor:NSColor.blackColor];
            } else {
                fill=[NSColor.labelColor colorWithAlphaComponent:self.highlighted ? .65 : self.hovered ? .82 : 1];
            }
        }
        [fill setFill];
        [[NSBezierPath bezierPathWithOvalInRect:circle] fill];
        NSImage *symbol = [NSImage imageWithSystemSymbolName:self.decorSymbol ?: @"arrow.up"
                                  accessibilityDescription:nil];
        symbol = [symbol imageWithSymbolConfiguration:
            [NSImageSymbolConfiguration configurationWithPointSize:14 weight:NSFontWeightSemibold]];
        NSColor *tint = self.enabled ? NSColor.windowBackgroundColor : NSColor.secondaryLabelColor;
        if (self.enabled && [self.decorSymbol isEqual:@"arrow.up"]) tint=NSColor.whiteColor;
        symbol = [symbol imageWithSymbolConfiguration:
            [NSImageSymbolConfiguration configurationWithPaletteColors:@[tint]]];
        NSSize size = symbol.size;
        [symbol drawInRect:NSMakeRect(NSMidX(circle) - size.width / 2, NSMidY(circle) - size.height / 2,
                                      size.width, size.height) fromRect:NSZeroRect
                 operation:NSCompositingOperationSourceOver fraction:1 respectFlipped:YES hints:nil];
        return;
    }
    if (self.composerStyle == PlyComposerButtonIcon) {
        if (self.imagePosition != NSImageOnly || !self.image) {
            [super drawRect:dirty];
            return;
        }
        [self drawInteractionWithRadius:9];
        // Center the symbol in the full hit target. A native push button cell
        // reserves bezel insets even when borderless and can clip the glyph.
        NSColor *tint=self.enabled ? (self.contentTintColor ?: NSColor.labelColor) : NSColor.tertiaryLabelColor;
        NSImageSymbolConfiguration *sizeConfig=[NSImageSymbolConfiguration configurationWithPointSize:16 weight:NSFontWeightRegular];
        NSImage *symbol=[self.image imageWithSymbolConfiguration:[sizeConfig configurationByApplyingConfiguration:
            [NSImageSymbolConfiguration configurationWithPaletteColors:@[tint]]]];
        NSSize size=symbol.size;
        [symbol drawInRect:NSMakeRect(NSMidX(self.bounds)-size.width/2,NSMidY(self.bounds)-size.height/2,
                                     size.width,size.height) fromRect:NSZeroRect
                operation:NSCompositingOperationSourceOver fraction:1 respectFlipped:YES hints:nil];
        return;
    }
    [self drawInteractionWithRadius:self.suffix ? 17 : 9];
    if (self.composerStyle == PlyComposerButtonAttachment) {
        NSSize imageSize = self.attachmentImage.size;
        CGFloat scale = imageSize.width > 0 && imageSize.height > 0 ? MIN(26 / imageSize.width, 26 / imageSize.height) : 1;
        CGFloat iw = imageSize.width * scale, ih = imageSize.height * scale;
        [self.attachmentImage drawInRect:NSMakeRect(17 - iw / 2, NSMidY(self.bounds) - ih / 2, iw, ih)
                               fromRect:NSZeroRect operation:NSCompositingOperationSourceOver
                               fraction:1 respectFlipped:YES hints:nil];
        NSMutableParagraphStyle *paragraph = [[NSMutableParagraphStyle alloc] init];
        paragraph.lineBreakMode = NSLineBreakByTruncatingTail;
        NSDictionary *attributes = @{NSFontAttributeName:self.font, NSForegroundColorAttributeName:NSColor.labelColor,
                                      NSParagraphStyleAttributeName:paragraph};
        [self.title drawWithRect:NSMakeRect(36, NSMidY(self.bounds) - 8, MAX(0, NSWidth(self.bounds) - 39), 17)
                         options:NSStringDrawingTruncatesLastVisibleLine | NSStringDrawingUsesLineFragmentOrigin
                      attributes:attributes];
        return;
    }
    if (self.composerStyle == PlyComposerButtonMenu || self.composerStyle == PlyComposerButtonFooter) {
        NSColor *color = self.enabled ? (self.titleColor ?: NSColor.secondaryLabelColor) : NSColor.tertiaryLabelColor;
        CGFloat left = 7, right = NSWidth(self.bounds) - 7;
        if (self.decorSymbol.length) {
            NSImage *symbol = [NSImage imageWithSystemSymbolName:self.decorSymbol accessibilityDescription:nil];
            symbol = [symbol imageWithSymbolConfiguration:
                [NSImageSymbolConfiguration configurationWithPointSize:12 weight:NSFontWeightRegular]];
            symbol = [symbol imageWithSymbolConfiguration:
                [NSImageSymbolConfiguration configurationWithPaletteColors:@[self.decorColor ?: color]]];
            NSSize size = symbol.size;
            [symbol drawInRect:NSMakeRect(left, NSMidY(self.bounds) - size.height / 2, size.width, size.height)
                      fromRect:NSZeroRect operation:NSCompositingOperationSourceOver fraction:1
                respectFlipped:YES hints:nil];
            left += size.width + 6;
        }
        if (self.reservesCheckmark) left=27;
        if (self.composerStyle == PlyComposerButtonMenu) {
            NSBezierPath *chevron = [NSBezierPath bezierPath];
            CGFloat x = right - 4, y = NSMidY(self.bounds);
            [chevron moveToPoint:NSMakePoint(x - 3, y - 1)];
            [chevron lineToPoint:NSMakePoint(x, y + 2)];
            [chevron lineToPoint:NSMakePoint(x + 3, y - 1)];
            chevron.lineWidth = 1.2;
            [color setStroke];
            [chevron stroke];
            right -= 13;
        }
        NSMutableParagraphStyle *paragraph = [[NSMutableParagraphStyle alloc] init];
        paragraph.lineBreakMode = NSLineBreakByTruncatingTail;
        NSDictionary *attributes = @{NSFontAttributeName:self.font ?: [NSFont systemFontOfSize:12],
            NSForegroundColorAttributeName:color, NSParagraphStyleAttributeName:paragraph};
        NSString *title = self.title ?: @"";
        CGFloat height = ceil(self.font.ascender - self.font.descender + self.font.leading);
        if (self.suffix.length) {
            NSDictionary *attrs=@{NSFontAttributeName:self.font,NSForegroundColorAttributeName:NSColor.secondaryLabelColor};
            right -= ceil([self.suffix sizeWithAttributes:attrs].width);
            [self.suffix drawAtPoint:NSMakePoint(right,NSMidY(self.bounds)-height/2) withAttributes:attrs];
            right -= 4;
        }
        [title drawWithRect:NSMakeRect(left, NSMidY(self.bounds) - height / 2, MAX(0, right - left), height)
                    options:NSStringDrawingTruncatesLastVisibleLine | NSStringDrawingUsesLineFragmentOrigin
                 attributes:attributes];
        return;
    }
}
@end

// Both lines are drawn by one button. No child label can intercept a click.
@interface PlyModelChoice : PlyAgentButton
@property(nonatomic,copy) NSString *effort;
@end
@implementation PlyModelChoice
- (BOOL)isFlipped { return YES; }
- (void)setEffort:(NSString *)effort {
    _effort=effort.copy;
    self.accessibilityLabel=[NSString stringWithFormat:@"Choose model, %@, %@",self.title,effort];
    self.needsDisplay=YES;
}
- (void)drawRect:(NSRect)dirty {
    [self drawInteractionWithRadius:11];
    NSMutableParagraphStyle *style=[NSMutableParagraphStyle new];
    style.alignment=NSTextAlignmentCenter;
    style.lineBreakMode=NSLineBreakByTruncatingTail;
    CGFloat width=NSWidth(self.bounds)-12;
    NSDictionary *heading=@{NSFontAttributeName:[NSFont systemFontOfSize:19 weight:NSFontWeightMedium],
        NSForegroundColorAttributeName:NSColor.systemBlueColor, NSParagraphStyleAttributeName:style};
    [self.effort drawInRect:NSMakeRect(6,4,width,24) withAttributes:heading];
    NSDictionary *detail=@{NSFontAttributeName:[NSFont systemFontOfSize:14],
        NSForegroundColorAttributeName:NSColor.secondaryLabelColor, NSParagraphStyleAttributeName:style};
    CGFloat textWidth=MIN(width-14,ceil([self.title sizeWithAttributes:detail].width));
    CGFloat x=floor((NSWidth(self.bounds)-textWidth-12)/2);
    [self.title drawInRect:NSMakeRect(x,30,textWidth,19) withAttributes:detail];
    NSBezierPath *arrow=[NSBezierPath bezierPath];
    CGFloat edge=x+textWidth+6;
    [arrow moveToPoint:NSMakePoint(edge,35)];
    [arrow lineToPoint:NSMakePoint(edge+3,38)];
    [arrow lineToPoint:NSMakePoint(edge,41)];
    arrow.lineCapStyle=NSLineCapStyleRound;
    arrow.lineJoinStyle=NSLineJoinStyleRound;
    arrow.lineWidth=1.5;
    [NSColor.secondaryLabelColor setStroke];
    [arrow stroke];
}
@end

@implementation PlyComposerList
- (instancetype)initWithFrame:(NSRect)frame {
    if (!(self=[super initWithFrame:frame])) return nil;
    [self addTrackingArea:[[NSTrackingArea alloc] initWithRect:NSZeroRect
        options:NSTrackingMouseEnteredAndExited|NSTrackingMouseMoved|NSTrackingActiveInKeyWindow|NSTrackingInVisibleRect
        owner:self userInfo:nil]];
    return self;
}
- (void)activate:(PlyComposerButton *)row keyboard:(BOOL)keyboard {
    if (_activeRow==row && (!row || (row.selectedTint==keyboard && row.hovered!=keyboard))) return;
    _activeRow.hovered=NO;
    _activeRow.selectedTint=NO;
    _activeRow=row;
    row.hovered=!keyboard;
    row.selectedTint=keyboard;
}
- (void)pointAtRow:(PlyComposerButton *)row {
    // Completions always keep a target for Tab and Return in the editor.
    if (!row && self.keepsSelection) [self activate:self.activeRow keyboard:YES];
    else [self activate:row keyboard:NO];
}
- (void)pointAtWindowPosition:(NSPoint)location {
    NSPoint point=[self convertPoint:location fromView:nil];
    PlyComposerButton *hit=nil;
    if ([self mouse:point inRect:self.visibleRect]) {
        for (NSView *child in self.subviews) {
            if ([child isKindOfClass:PlyComposerButton.class] && [self mouse:point inRect:child.frame]) {
                hit=(PlyComposerButton *)child;
                break;
            }
        }
    }
    [self pointAtRow:hit];
}
- (void)mouseMoved:(NSEvent *)event {
    [self pointAtWindowPosition:event.locationInWindow];
}
- (void)mouseEntered:(NSEvent *)event { [self mouseMoved:event]; }
- (void)mouseExited:(NSEvent *)event { [self pointAtRow:nil]; }
- (void)clipScrolled:(NSNotification *)note {
    if (self.hiddenOrHasHiddenAncestor || !self.window.keyWindow) return;
    [self pointAtWindowPosition:self.window.mouseLocationOutsideOfEventStream];
}
@end

@interface PlyModelRow : PlyComposerButton
@end
@implementation PlyModelRow
- (BOOL)acceptsFirstResponder { return self.enabled; }
- (BOOL)becomeFirstResponder {
    if (![super becomeFirstResponder]) return NO;
    [self scrollRectToVisible:self.bounds];
    [(PlyComposerList *)self.superview activate:self keyboard:YES];
    return YES;
}
- (BOOL)resignFirstResponder {
    if (![super resignFirstResponder]) return NO;
    if (self.selectedTint) [(PlyComposerList *)self.superview activate:nil keyboard:NO];
    return YES;
}
- (void)drawRect:(NSRect)dirty {
    [super drawRect:dirty];
    if (self.selectedTint) {
        [[NSColor.keyboardFocusIndicatorColor colorWithAlphaComponent:.65] setStroke];
        [[NSBezierPath bezierPathWithRoundedRect:NSInsetRect(self.bounds,1.5,1.5) xRadius:8 yRadius:8] stroke];
    }
}
- (void)keyDown:(NSEvent *)event {
    PlyComposerList *list=(PlyComposerList *)self.superview;
    PlyComposerButton *current=list.activeRow ?: self;
    if (event.keyCode==36 || event.keyCode==76 || event.keyCode==49) { [current performClick:nil]; return; }
    if (event.keyCode==125 || event.keyCode==126) {
        NSArray *rows=list.subviews;
        NSInteger index=[rows indexOfObjectIdenticalTo:current];
        NSInteger next=MAX(0,MIN((NSInteger)rows.count-1,index+(event.keyCode==125?1:-1)));
        PlyModelRow *row=rows[next];
        [self.window makeFirstResponder:row];
        [row scrollRectToVisible:row.bounds];
        [list activate:row keyboard:YES];
        return;
    }
    [super keyDown:event];
}
@end

@class PlyAgentComposer;
@interface PlyComposerTextView : NSTextView
@property(nonatomic, weak) PlyAgentComposer *composer;
@end

static NSString *plyEffortName(NSString *value) {
    if ([value isEqual:@"low"]) return @"Light";
    if ([value isEqual:@"xhigh"]) return @"Extra high";
    return value.capitalizedString;
}

static NSString *plyModelName(NSString *value) {
    if (![value.lowercaseString hasPrefix:@"gpt-"]) return value;
    if ([value containsString:@" "]) return [@"GPT-" stringByAppendingString:[value substringFromIndex:4]];
    NSArray<NSString *> *parts = [[value substringFromIndex:4] componentsSeparatedByString:@"-"];
    if (!parts.count) return value;
    NSMutableString *name = [NSMutableString stringWithFormat:@"GPT-%@", parts[0]];
    for (NSUInteger i = 1; i < parts.count; i++) [name appendFormat:@" %@", parts[i].capitalizedString];
    return name;
}

// Keep AppKit's slider accessibility and keyboard semantics while tracking the
// pointer continuously. The action is sent once, when tracking finishes.
@interface PlyEffortSlider : NSSlider
@property(nonatomic, copy) void (^preview)(NSInteger index);
@property(nonatomic) BOOL pointerTracking;
@property(nonatomic) CGFloat trackingFraction;
@property(nonatomic) BOOL hovered;
@end
@implementation PlyEffortSlider
- (instancetype)initWithFrame:(NSRect)frame {
    if (!(self=[super initWithFrame:frame])) return nil;
    [self addTrackingArea:[[NSTrackingArea alloc] initWithRect:NSZeroRect
        options:NSTrackingMouseEnteredAndExited|NSTrackingActiveInKeyWindow|NSTrackingInVisibleRect
        owner:self userInfo:nil]];
    return self;
}
- (void)mouseEntered:(NSEvent *)event { self.hovered=YES; self.needsDisplay=YES; }
- (void)mouseExited:(NSEvent *)event { self.hovered=NO; self.needsDisplay=YES; }
- (void)drawRect:(NSRect)dirty {
    NSRect track = NSInsetRect(self.bounds, 1, (NSHeight(self.bounds)-30)/2);
    CGFloat start = NSMinX(track)+15, end = NSMaxX(track)-15;
    CGFloat step = (end-start)/MAX(1,self.numberOfTickMarks-1);
    CGFloat fraction=self.pointerTracking ? self.trackingFraction : self.integerValue/(CGFloat)MAX(1,self.numberOfTickMarks-1);
    CGFloat x=start+fraction*(end-start);
    CGFloat radius=self.pointerTracking ? 19 : self.enabled && self.hovered ? 18 : 17;
    x=MIN(NSWidth(self.bounds)-radius-1,MAX(radius+1,x));
    [[NSColor.labelColor colorWithAlphaComponent:self.enabled && self.hovered ? .11 : .075] setFill];
    [[NSBezierPath bezierPathWithRoundedRect:track xRadius:15 yRadius:15] fill];
    if (fraction > 0) {
        [NSColor.systemBlueColor setFill];
        [[NSBezierPath bezierPathWithRoundedRect:NSMakeRect(NSMinX(track),NSMinY(track),x-NSMinX(track),NSHeight(track))
                                         xRadius:15 yRadius:15] fill];
    }
    for (NSInteger i=0; i<self.numberOfTickMarks; i++) {
        [[(i < self.integerValue ? NSColor.whiteColor : NSColor.labelColor) colorWithAlphaComponent:.24] setFill];
        [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(start+i*step-2,NSMidY(track)-2,4,4)] fill];
    }
    NSRect knob = NSMakeRect(x-radius,NSMidY(track)-radius,2*radius,2*radius);
    [NSColor.whiteColor setFill];
    NSBezierPath *path = [NSBezierPath bezierPathWithOvalInRect:knob];
    [NSGraphicsContext saveGraphicsState];
    NSShadow *shadow=[NSShadow new];
    shadow.shadowColor=[NSColor.blackColor colorWithAlphaComponent:.13];
    shadow.shadowBlurRadius=1.5;
    shadow.shadowOffset=NSMakeSize(0,-.5);
    [shadow set];
    [path fill];
    [NSGraphicsContext restoreGraphicsState];
    [[NSColor.blackColor colorWithAlphaComponent:.13] setStroke];
    [path stroke];
}
- (void)previewAtPoint:(NSPoint)point {
    CGFloat start = 16, end = NSWidth(self.bounds)-16;
    self.trackingFraction = MIN(1,MAX(0,(point.x-start)/MAX(1,end-start)));
    NSInteger index = (NSInteger)round(self.trackingFraction*MAX(0,self.numberOfTickMarks-1));
    BOOL changed = index != self.integerValue;
    if (changed) self.integerValue = index;
    self.needsDisplay = YES;
    if (changed && self.preview) self.preview(index);

}
- (void)mouseDown:(NSEvent *)event {
    if (!self.enabled) return;
    [self.window makeFirstResponder:self];
    self.pointerTracking = YES;
    [self previewAtPoint:[self convertPoint:event.locationInWindow fromView:nil]];
}
- (void)mouseDragged:(NSEvent *)event {
    if (self.pointerTracking)
        [self previewAtPoint:[self convertPoint:event.locationInWindow fromView:nil]];
}
- (void)mouseUp:(NSEvent *)event {
    if (!self.pointerTracking) return;
    [self mouseDragged:event];
    self.pointerTracking = NO;
    self.needsDisplay = YES;
    [NSApp sendAction:self.action to:self.target from:self];
}
- (void)keyDown:(NSEvent *)event {
    NSInteger index = self.integerValue, last = MAX(0,self.numberOfTickMarks-1);
    switch (event.keyCode) {
        case 123: case 125: index--; break;
        case 124: case 126: index++; break;
        case 115: index = 0; break;
        case 119: index = last; break;
        default: [super keyDown:event]; return;
    }
    index = MIN(last,MAX(0,index));
    if (index != self.integerValue) {
        self.integerValue = index;
        self.needsDisplay = YES;
        [NSApp sendAction:self.action to:self.target from:self];
    }
}
@end

// A transient, anchored panel lets the model list replace the effort controls
// in place. It has no native popover arrow and never stacks a menu on a popover.
@interface PlyComposerPopup : NSPanel
@property(nonatomic, weak) NSView *anchor;
@property(nonatomic, strong) id eventMonitor;
@property(nonatomic, readonly, getter=isShown) BOOL shown;
- (void)showAt:(NSView *)anchor size:(NSSize)size;
@end
@implementation PlyComposerPopup
- (BOOL)canBecomeKeyWindow { return YES; }
- (BOOL)isShown { return self.isVisible; }
- (void)showAt:(NSView *)anchor size:(NSSize)size {
    NSWindow *parent = anchor.window;
    if (!parent) return;
    self.anchor = anchor;
    NSRect rect = [anchor convertRect:anchor.bounds toView:nil];
    rect = [parent convertRectToScreen:rect];
    NSRect visible = (parent.screen ?: NSScreen.mainScreen).visibleFrame;
    CGFloat x = MIN(NSMaxX(visible)-size.width-6, MAX(NSMinX(visible)+6, NSMinX(rect)));
    CGFloat y = NSMaxY(rect)+6;
    if (y+size.height > NSMaxY(visible)-6) y = MAX(NSMinY(visible)+6, NSMinY(rect)-size.height-6);
    NSRect frame=NSMakeRect(x,y,size.width,size.height);
    if (!NSEqualRects(frame,self.frame)) [self setFrame:frame display:YES];
    if (self.isShown) return;
    [parent addChildWindow:self ordered:NSWindowAbove];
    [self makeKeyAndOrderFront:nil];
    plyChatReveal(self.contentView,0,-4);
    [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(applicationResigned:)
        name:NSApplicationDidResignActiveNotification object:nil];
    __weak PlyComposerPopup *weakSelf = self;
    self.eventMonitor = [NSEvent addLocalMonitorForEventsMatchingMask:
        NSEventMaskLeftMouseDown | NSEventMaskRightMouseDown | NSEventMaskKeyDown
        handler:^NSEvent *(NSEvent *event) {
            PlyComposerPopup *panel = weakSelf;
            if (!panel) return event;
            if (event.type == NSEventTypeKeyDown && event.keyCode == 53 && event.window == panel) {
                [panel close];
                return nil;
            }
            if ((event.type == NSEventTypeLeftMouseDown || event.type == NSEventTypeRightMouseDown) && event.window != panel) {
                NSView *anchor = panel.anchor;
                NSPoint point = anchor ? [anchor convertPoint:event.locationInWindow fromView:nil] : NSZeroPoint;
                if (event.window != anchor.window || !NSPointInRect(point, anchor.bounds)) [panel close];
            }
            return event;
        }];
}
- (void)applicationResigned:(NSNotification *)note { [self close]; }
- (void)close {
    [NSNotificationCenter.defaultCenter removeObserver:self name:NSApplicationDidResignActiveNotification object:nil];
    if (self.eventMonitor) { [NSEvent removeMonitor:self.eventMonitor]; self.eventMonitor = nil; }
    self.anchor=nil;
    [self.parentWindow removeChildWindow:self];
    [super close];
}
@end

@interface PlyComposerPopupBackground : NSView
@end
@implementation PlyComposerPopupBackground
- (void)drawRect:(NSRect)dirty {
    NSBezierPath *path = [NSBezierPath bezierPathWithRoundedRect:NSInsetRect(self.bounds,.5,.5) xRadius:14 yRadius:14];
    [plyComposerColor(.985,.19,1) setFill];
    [path fill];
    [plyComposerColor(.85,.34,1) setStroke];
    [path stroke];
}
@end

@interface PlyAgentComposer : NSView <NSWindowDelegate, NSTextViewDelegate, NSDraggingDestination>
@property(nonatomic, copy) void (^submit)(NSDictionary *event);
@property(nonatomic, copy) void (^relayout)(void);
@property(nonatomic, strong) PlyComposerTextView *editor;
@property(nonatomic, strong) NSScrollView *editorScroll, *chipScroll, *queueScroll;
@property(nonatomic, strong) NSView *surface, *backdrop;
@property(nonatomic, strong) PlyComposerList *suggestView;
@property(nonatomic, strong) PlyComposerButton *attachButton, *modelButton, *moreButton;
@property(nonatomic, weak) PlyComposerButton *menuAnchor;
@property(nonatomic,strong) PlyComposerPopup *effortPopover;
@property(nonatomic,strong) PlyComposerPopup *usagePopover;
@property(nonatomic,strong) NSView *effortContent, *modelContent;
@property(nonatomic,strong) NSScrollView *modelListScroll;
@property(nonatomic,strong) PlyComposerList *modelList;
@property(nonatomic,strong) NSButton *modelBack;
@property(nonatomic,strong) PlyEffortSlider *effortSlider;
@property(nonatomic,strong) PlyComposerButton *speedToggle, *resetEffort, *persistentButton;
@property(nonatomic,strong) PlyModelChoice *chooseModel;
@property(nonatomic,copy) NSArray<NSString *> *effortLevels;
@property(nonatomic, strong) PlyComposerButton *sendButton, *stopButton, *voiceButton, *directoryButton, *permissionButton, *usageButton;
@property(nonatomic, strong) NSPopover *attachmentPopover;
@property(nonatomic, strong) NSTextField *editingLabel;
@property(nonatomic, strong) PlyComposerButton *cancelEditButton;
@property(nonatomic, strong) NSMutableDictionary *state;
@property(nonatomic, strong) NSMutableArray<NSString *> *attachments;
@property(nonatomic, strong) NSMutableArray<NSDictionary *> *queue;
@property(nonatomic, strong) NSArray<NSString *> *history;
@property(nonatomic, strong) NSUndoManager *editorUndo;
@property(nonatomic, strong) NSMutableDictionary<NSString *, NSArray<NSString *> *> *historyByKey;
@property(nonatomic, strong) NSArray<NSDictionary *> *suggestions;
@property(nonatomic, strong) NSArray<NSDictionary *> *fileCache;
@property(nonatomic, strong) NSDate *fileCacheTime;
@property(nonatomic, copy) NSString *fileCacheRoot, *conversationKey, *suggestPrefix;
@property(nonatomic) NSRange suggestRange;
@property(nonatomic) NSInteger historyIndex, editingIndex;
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
- (void)restoreMessage:(NSDictionary *)message;
- (NSURL *)newImageURL;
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
        button.image = [button.image imageWithSymbolConfiguration:
            [NSImageSymbolConfiguration configurationWithPointSize:16 weight:NSFontWeightRegular]];
        button.imagePosition = NSImageOnly;
        button.contentTintColor = NSColor.labelColor;
    }
    button.toolTip = tip;
    [button setAccessibilityLabel:tip ?: title];
    button.target = target;
    button.action = action;
    return button;
}
static CGFloat plyComposerButtonWidth(NSButton *button, CGFloat maxWidth) {
    CGFloat icon = [button isKindOfClass:PlyComposerButton.class] && ((PlyComposerButton *)button).decorSymbol.length ? 18 : 0;
    return MIN(maxWidth, MAX(30, ceil([button.title sizeWithAttributes:@{NSFontAttributeName:button.font}].width) + 22 + icon));
}

@implementation PlyComposerTextView
- (void)drawRect:(NSRect)dirty {
    [super drawRect:dirty];
    if (!self.string.length) {
        NSString *hint = [@"Work with " stringByAppendingString:self.composer.state[@"harnessName"] ?: @"agent"];
        [hint drawAtPoint:NSMakePoint(0, 3) withAttributes:@{
            NSFontAttributeName:self.font ?: [NSFont systemFontOfSize:14],
            NSForegroundColorAttributeName:[NSColor.labelColor colorWithAlphaComponent:.48]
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
    if (result) { self.composer.editorFocused = YES; [self.composer.backdrop setNeedsDisplay:YES]; }
    return result;
}
- (BOOL)resignFirstResponder {
    BOOL result = [super resignFirstResponder];
    if (result) { self.composer.editorFocused = NO; [self.composer.backdrop setNeedsDisplay:YES]; }
    return result;
}
@end

@interface PlyComposerSurface : NSView
@property(nonatomic, weak) PlyAgentComposer *composer;
@end
@implementation PlyComposerSurface
- (void)mouseDown:(NSEvent *)event {
    if (self.composer.editor.editable) [self.composer focusEditor];
}
- (BOOL)isFlipped { return YES; }
- (void)drawRect:(NSRect)dirty {
    NSRect rect = NSInsetRect(self.bounds, .5, .5);
    NSBezierPath *path = [NSBezierPath bezierPathWithRoundedRect:rect xRadius:22 yRadius:22];
    [plyComposerColor(.995, .16, 1) setFill];
    [path fill];
    NSColor *border = self.composer.editorFocused ? [NSColor.controlAccentColor colorWithAlphaComponent:.40] : plyComposerColor(.86, .28, 1);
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

static NSImage *plyComposerAttachmentImage(NSString *path) {
    NSString *extension = path.pathExtension.lowercaseString;
    NSSet *imageExtensions = [NSSet setWithArray:@[@"png", @"jpg", @"jpeg", @"gif", @"heic", @"webp", @"tiff", @"tif", @"bmp"]];
    NSImage *image = [imageExtensions containsObject:extension] ? [[NSImage alloc] initWithContentsOfFile:path] : nil;
    return image ?: [NSWorkspace.sharedWorkspace iconForFile:path];
}

@implementation PlyAgentComposer
- (BOOL)isFlipped { return YES; }
- (void)viewWillMoveToWindow:(NSWindow *)window {
    if (self.window && self.window != window) {
        [self.effortPopover close];
        [self.usagePopover close];
    }
    [super viewWillMoveToWindow:window];
}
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
    _editorHeight = 34;
    _lastHeight = 0;
    _lastWidth = 0;

    NSView *surface=[PlyComposerFlippedView new];
    surface.wantsLayer=YES;
    _surface=surface;
    [self addSubview:surface];
    PlyComposerSurface *backdrop=[PlyComposerSurface new];
    backdrop.wantsLayer=YES;
    backdrop.layer.shadowColor=NSColor.blackColor.CGColor;
    backdrop.layer.shadowOpacity=.07;
    backdrop.layer.shadowRadius=9;
    backdrop.layer.shadowOffset=CGSizeMake(0,-2);
    backdrop.composer=self;
    _backdrop=backdrop;
    [surface addSubview:backdrop];

    _editorScroll = [[NSScrollView alloc] initWithFrame:NSZeroRect];
    _editorScroll.wantsLayer=YES;
    _editorScroll.borderType = NSNoBorder;
    _editorScroll.drawsBackground = NO;
    _editorScroll.hasVerticalScroller = YES;
    _editorScroll.autohidesScrollers = YES;
    _editor = [[PlyComposerTextView alloc] initWithFrame:NSZeroRect];
    _editor.composer = self;
    _editor.delegate = self;
    _editor.richText = NO;
    _editor.allowsUndo = YES;
    _editorUndo = [NSUndoManager new];
    _editor.importsGraphics = NO;
    _editor.drawsBackground = NO;
    _editor.font = [NSFont systemFontOfSize:plyChatFont];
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
    [_editor setAccessibilityLabel:@"Message agent"];
    _editorScroll.documentView = _editor;
    [surface addSubview:_editorScroll];

    _chipScroll = [[NSScrollView alloc] initWithFrame:NSZeroRect];
    _chipScroll.drawsBackground = NO;
    _chipScroll.borderType = NSNoBorder;
    _chipScroll.hasHorizontalScroller = YES;
    _chipScroll.autohidesScrollers = YES;
    [surface addSubview:_chipScroll];

    _attachButton = plyComposerButton(@"", @"plus", @"Attach files or folders", self, @selector(attach:));
    _modelButton = plyComposerButton(@"Model", nil, @"Model and reasoning effort", self, @selector(effortMenu:));
    _moreButton = plyComposerButton(@"", @"slider.horizontal.3", @"Composer options", self, @selector(optionsMenu:));
    _voiceButton = plyComposerButton(@"", @"mic", @"Start dictation", self, @selector(dictate:));
    _sendButton = plyComposerButton(@"", @"arrow.up", @"Send message", self, @selector(send:));
    _stopButton = plyComposerButton(@"", @"stop.fill", @"Stop running turn", self, @selector(stop:));
    _modelButton.composerStyle = PlyComposerButtonFooter;
    _modelButton.font = [NSFont systemFontOfSize:13 weight:NSFontWeightRegular];
    _permissionButton = plyComposerButton(@"Default", nil, @"Choose permission mode", self, @selector(permissionMenu:));
    _permissionButton.composerStyle = PlyComposerButtonFooter;
    _permissionButton.font = [NSFont systemFontOfSize:13 weight:NSFontWeightRegular];
    _modelButton.titleColor = NSColor.labelColor;
    _permissionButton.titleColor = NSColor.labelColor;
    _sendButton.composerStyle = _stopButton.composerStyle = PlyComposerButtonPrimary;
    _sendButton.decorSymbol = @"arrow.up";
    _stopButton.decorSymbol = @"stop.fill";
    _usageButton = plyComposerButton(@"", nil, @"Usage and limits", self, @selector(usageMenu:));
    _usageButton.composerStyle = PlyComposerButtonUsage;
    _stopButton.contentTintColor = NSColor.secondaryLabelColor;
    for (NSView *view in @[_attachButton,_modelButton,_moreButton,_voiceButton,_sendButton,_stopButton,_permissionButton,_usageButton])
        [surface addSubview:view];

    _directoryButton = plyComposerButton(@"Directory", nil, @"Choose working directory", self, @selector(directory:));
    [self addSubview:_directoryButton];

    _queueScroll = [[NSScrollView alloc] initWithFrame:NSZeroRect];
    _queueScroll.borderType = NSNoBorder;
    _queueScroll.drawsBackground = NO;
    _queueScroll.hasVerticalScroller = YES;
    _queueScroll.autohidesScrollers = YES;
    [self addSubview:_queueScroll];
    _suggestView = [[PlyComposerList alloc] initWithFrame:NSZeroRect];
    _suggestView.radius = 14;
    _suggestView.keepsSelection = YES;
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
// Compact only when the draft fits the space left by the actions. A pending
// request also uses this layout so the request remains visible above the reply.
- (BOOL)compactComposer {
    CGFloat width = self.bounds.size.width;
    BOOL request = [plyComposerArray(self.state[@"requests"]) count] > 0;
    if ((!request && width >= 540) || width < 300 || self.attachments.count) return NO;
    NSString *draft = self.editor.string ?: @"";
    if ([draft rangeOfCharacterFromSet:NSCharacterSet.newlineCharacterSet].location != NSNotFound) return NO;
    // Use the same inset and action widths as arrangeComposer, including
    // the disabled send control and the second action while queueing.
    BOOL running = [self.state[@"running"] boolValue];
    BOOL queueing = running && (self.editingIndex >= 0 ||
        [draft stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].length);
    CGFloat actions = 2 + 53 + 12 + 64 + 41 + (queueing ? 41 : 0) + (width >= 342 ? 28 : 0);
    CGFloat textWidth = ceil([draft sizeWithAttributes:@{NSFontAttributeName:self.editor.font ?: [NSFont systemFontOfSize:plyChatFont]}].width);
    return textWidth + 8 <= MAX(0, width - actions);
}
- (CGFloat)queueHeight {
    return self.queue.count ? MIN(self.queue.count, 3) * 36 + 6 : 0;
}
- (CGFloat)suggestionHeight {
    return self.suggestions.count ? MIN(self.suggestions.count, 5) * 30 + 10 : 0;
}
- (CGFloat)chipHeight { return self.attachments.count ? 46 : 0; }
- (CGFloat)surfaceHeight {
    if ([self compactComposer]) return 48;
    return 62 + self.editorHeight + [self chipHeight];
}
- (CGFloat)preferredHeight {
    return [self queueHeight] + [self suggestionHeight] + (self.editingIndex >= 0 ? 34 : 0)
        + 10 + [self surfaceHeight] + 18;
}
- (void)notifyLayout {
    // A compact draft can switch to a wider multiline editor in one edit.
    // Always measure against the resulting text container, not the previous one.
    [self arrangeComposer];
    if ([self measureEditor]) [self arrangeComposer];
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
        [self rebuildQueue];
        for (NSView *row in self.suggestView.subviews)
            [row setFrameSize:NSMakeSize(MAX(0,size.width-10),28)];
        [self notifyLayout];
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
        self.editingLabel.frame = NSMakeRect(12, y + 7, MAX(0, w - 85), 19);
        self.cancelEditButton.frame = NSMakeRect(MAX(0, w - 65), y + 3, 60, 26);
        y += 34;
    }
    y += 10;
    BOOL compact = [self compactComposer];
    CGFloat surfaceH = [self surfaceHeight], chip = [self chipHeight];
    NSSize previous=self.surface.frame.size;
    CGFloat delta=surfaceH-previous.height;
    BOOL animateHeight=delta!=0 && previous.height>0 && previous.width==w-2 &&
        self.window.visible && self.editorFocused && !self.window.inLiveResize &&
        !self.editor.hasMarkedText && plyChatMotion()>0;
    NSRect oldEditor=self.editorScroll.frame;
    self.surface.frame = NSMakeRect(1, y, MAX(0, w - 2), surfaceH);
    if (!NSEqualSizes(previous,self.surface.frame.size)) {
        self.backdrop.frame=self.surface.bounds;
        CGPathRef shadowPath = CGPathCreateWithRoundedRect(NSRectToCGRect(self.surface.bounds), 22, 22, NULL);
        self.backdrop.layer.shadowPath = shadowPath;
        CGPathRelease(shadowPath);
    }
    CGFloat innerW = MAX(0, w - 2);
    BOOL running = [self.state[@"running"] boolValue];
    BOOL hasDraft = [self.editor.string stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].length || self.attachments.count;
    self.stopButton.hidden = !running;
    self.sendButton.hidden = running && !hasDraft && !editing;
    self.directoryButton.hidden = YES;
    self.permissionButton.hidden = compact;
    self.modelButton.hidden = compact;
    self.voiceButton.hidden = NO;
    self.usageButton.hidden = compact && innerW < 340;
    self.moreButton.hidden = !compact;
    self.chipScroll.hidden = !chip;
    if (compact) {
        self.attachButton.frame = NSMakeRect(10, 7, 34, 34);
        CGFloat right = innerW - 12;
        if (!self.stopButton.hidden) {
            right -= 38; self.stopButton.frame = NSMakeRect(right, 5, 38, 38); right -= 3;
        }
        if (!self.sendButton.hidden) {
            right -= 38; self.sendButton.frame = NSMakeRect(right, 5, 38, 38); right -= 3;
        }
        right -= 32; self.voiceButton.frame = NSMakeRect(right, 7, 32, 34);
        right -= 32; self.moreButton.frame = NSMakeRect(right, 7, 32, 34);
        if (!self.usageButton.hidden) {
            right -= 28; self.usageButton.frame = NSMakeRect(right, 7, 28, 34);
        }
        self.editorScroll.frame = NSMakeRect(49, 12, MAX(0, right - 53), 24);
    } else {
        self.chipScroll.frame = NSMakeRect(16, 13, MAX(0, innerW - 32), chip);
        self.editorScroll.frame = NSMakeRect(16, 10 + chip, MAX(0, innerW - 32), self.editorHeight);
        CGFloat by = surfaceH - 42;
        self.attachButton.frame = NSMakeRect(12, by, 34, 36);
        CGFloat permissionLimit = MIN(205,MAX(90,innerW-182));
        CGFloat permissionW = MIN(permissionLimit, plyComposerButtonWidth(self.permissionButton, 205));
        self.permissionButton.frame = NSMakeRect(48, by + 1, permissionW, 34);
        CGFloat right = innerW - 12;
        if (!self.stopButton.hidden) {
            right -= 38; self.stopButton.frame = NSMakeRect(right, by - 1, 38, 38); right -= 3;
        }
        if (!self.sendButton.hidden) {
            right -= 38; self.sendButton.frame = NSMakeRect(right, by - 1, 38, 38); right -= 3;
        }
        // Preserve the primary actions first. Dictation remains in the menu.
        self.voiceButton.hidden = right < 116;
        if (!self.voiceButton.hidden) {
            right -= 32; self.voiceButton.frame = NSMakeRect(right, by, 32, 36);
        }
        CGFloat available = MAX(0, right - (48 + permissionW) - 6);
        CGFloat effortW = ceil([self.modelButton.suffix sizeWithAttributes:@{NSFontAttributeName:self.modelButton.font}].width)+5;
        CGFloat ideal = plyComposerButtonWidth(self.modelButton,245)-6+(self.modelButton.decorSymbol.length?20:0);
        CGFloat ring = available >= MIN(92,ideal) + effortW + 27 ? 27 : 0;
        self.usageButton.hidden = !ring;
        CGFloat modelW = MIN(ideal, MAX(0, available - effortW - ring));
        self.modelButton.frame = NSMakeRect(right - effortW - modelW, by + 1, modelW + effortW, 34);
        self.usageButton.frame = NSMakeRect(right - effortW - modelW - 26, by + 2, 26, 32);
        if (!ring) {
            self.usageButton.hidden = self.modelButton.hidden = YES;
            self.moreButton.hidden = right < 82;
            if (right < 86+permissionW) self.permissionButton.hidden=YES;
            self.moreButton.frame = NSMakeRect(right - 32, by, 32, 36);
            if (right >= 112) {
                if (right < 114 + permissionW) self.permissionButton.hidden = YES;
                self.usageButton.hidden = NO;
                self.usageButton.frame = NSMakeRect(right - 60, by + 2, 26, 32);
            }
        }
    }
    // Keep the bottom controls anchored. Only the background stretches.
    // The text and insertion point translate together at their native scale.
    if (!animateHeight && !NSEqualSizes(previous,self.surface.frame.size)) {
        [self.backdrop.layer removeAnimationForKey:@"ply.transform"];
        [self.editorScroll.layer removeAnimationForKey:@"ply.transform.translation.y"];
        [self.editorScroll.layer removeAnimationForKey:@"ply.transform.translation.x"];
    }
    if (animateHeight) {
        CFTimeInterval seconds=plyChatMotion()*.72;
        CALayer *background=self.backdrop.layer;
        CGRect oldBackground=background.presentationLayer ? background.presentationLayer.frame :
            CGRectMake(0,0,previous.width,previous.height);
        // A single edit can change both density and measured line count.
        // Anchor to the displayed height even when the first pass has not painted.
        CGFloat displayedDelta=surfaceH-oldBackground.size.height;
        oldBackground.origin.y=displayedDelta;
        moveFrom(background,oldBackground,seconds);
        CALayer *editor=self.editorScroll.layer;
        if (editor.presentationLayer) oldEditor=editor.presentationLayer.frame;
        animate(editor,@"transform.translation.y",@(displayedDelta+NSMinY(oldEditor)-NSMinY(self.editorScroll.frame)),@0,seconds);
        animate(editor,@"transform.translation.x",@(NSMinX(oldEditor)-NSMinX(self.editorScroll.frame)),@0,seconds);
    }
    self.editor.frame = NSMakeRect(0, 0, MAX(0, self.editorScroll.contentSize.width),
                                   MAX(self.editorScroll.contentSize.height, ceil([self.editor.layoutManager usedRectForTextContainer:self.editor.textContainer].size.height+6)));
    // Resizing a split may move the active control into Composer options.
    PlyComposerPopup *open=self.effortPopover.shown ? self.effortPopover : self.usagePopover;
    if (open.shown) [self showPopup:open size:open.frame.size];
}
- (BOOL)measureEditor {
    if (!self.editor || self.changing) return NO;
    NSLayoutManager *layout = self.editor.layoutManager;
    [layout ensureLayoutForTextContainer:self.editor.textContainer];
    CGFloat h = ceil([layout usedRectForTextContainer:self.editor.textContainer].size.height + 6);
    CGFloat next = MIN(160, MAX(34, h));
    if (fabs(next - self.editorHeight) > .5) {
        self.editorHeight = next;
        return YES;
    }
    return NO;
}
- (void)rebuildChips {
    PlyComposerFlippedView *doc = [[PlyComposerFlippedView alloc] initWithFrame:NSZeroRect];
    __block CGFloat x = 0;
    [self.attachments enumerateObjectsUsingBlock:^(NSString *path, NSUInteger idx, __unused BOOL *stop) {
        NSString *name = path.lastPathComponent ?: path;
        PlyComposerPanel *panel = [[PlyComposerPanel alloc] initWithFrame:NSZeroRect];
        panel.radius = 10;
        CGFloat textWidth = ceil([name sizeWithAttributes:@{NSFontAttributeName:[NSFont systemFontOfSize:12 weight:NSFontWeightMedium]}].width);
        CGFloat width = MIN(220, MAX(82, textWidth + 67));
        panel.frame = NSMakeRect(x, 2, width, 40);
        PlyComposerButton *preview = plyComposerButton(name, nil, [@"Preview " stringByAppendingString:path],
                                                        self, @selector(previewAttachment:));
        preview.composerStyle = PlyComposerButtonAttachment;
        preview.font = [NSFont systemFontOfSize:12 weight:NSFontWeightMedium];
        preview.attachmentImage = plyComposerAttachmentImage(path);
        preview.tag = idx;
        preview.frame = NSMakeRect(3, 3, width - 27, 34);
        [panel addSubview:preview];
        PlyComposerButton *remove = plyComposerButton(@"", @"xmark", [@"Remove attachment " stringByAppendingString:path],
                                                       self, @selector(removeAttachment:));
        remove.tag = idx;
        remove.frame = NSMakeRect(width - 26, 8, 24, 24);
        [panel addSubview:remove];
        [doc addSubview:panel];
        x += width + 6;
    }];
    doc.frame = NSMakeRect(0, 0, MAX(x, self.chipScroll.contentSize.width), 44);
    self.chipScroll.documentView = doc;
}
- (void)previewAttachment:(NSButton *)sender {
    if (sender.tag < 0 || (NSUInteger)sender.tag >= self.attachments.count) return;
    NSString *path = self.attachments[sender.tag];
    NSViewController *controller = [[NSViewController alloc] init];
    NSView *view = [[PlyComposerFlippedView alloc] initWithFrame:NSMakeRect(0, 0, 320, 250)];
    NSImageView *image = [[NSImageView alloc] initWithFrame:NSMakeRect(16, 12, 288, 174)];
    image.image = plyComposerAttachmentImage(path);
    image.imageScaling = NSImageScaleProportionallyDown;
    [view addSubview:image];
    NSTextField *name = plyComposerLabel(path.lastPathComponent, 14, NSColor.labelColor);
    name.font = [NSFont systemFontOfSize:14 weight:NSFontWeightSemibold];
    name.frame = NSMakeRect(16, 192, 288, 20);
    [view addSubview:name];
    NSTextField *location = plyComposerLabel(path, 11, NSColor.secondaryLabelColor);
    location.toolTip = path;
    location.frame = NSMakeRect(16, 214, 218, 18);
    [view addSubview:location];
    PlyComposerButton *open = plyComposerButton(@"Open", nil, @"Open attachment", self, @selector(openAttachment:));
    open.composerStyle = PlyComposerButtonFooter;
    open.tag = sender.tag;
    open.frame = NSMakeRect(243, 211, 60, 25);
    [view addSubview:open];
    controller.view = view;
    NSPopover *popover = [[NSPopover alloc] init];
    popover.behavior = NSPopoverBehaviorTransient;
    popover.contentViewController = controller;
    self.attachmentPopover = popover;
    [popover showRelativeToRect:sender.bounds ofView:sender preferredEdge:NSRectEdgeMaxY];
}
- (void)openAttachment:(NSButton *)sender {
    if (sender.tag < 0 || (NSUInteger)sender.tag >= self.attachments.count) return;
    [self.attachmentPopover close];
    [NSWorkspace.sharedWorkspace openURL:[NSURL fileURLWithPath:self.attachments[sender.tag]]];
}
- (void)rebuildQueue {
    PlyComposerFlippedView *doc = [[PlyComposerFlippedView alloc] initWithFrame:NSZeroRect];
    CGFloat w = MAX(0, self.bounds.size.width);
    [self.queue enumerateObjectsUsingBlock:^(NSDictionary *item, NSUInteger idx, __unused BOOL *stop) {
        CGFloat y = idx * 36 + 3;
        PlyComposerPanel *row = [[PlyComposerPanel alloc] initWithFrame:NSMakeRect(0, y, w, 34)];
        row.radius = 10;
        NSString *text = plyComposerString(item[@"text"]);
        if (!text.length && [plyComposerArray(item[@"attachments"]) count]) text = @"Attachment";
        NSTextField *label = plyComposerLabel(text, 12, NSColor.labelColor);
        label.frame = NSMakeRect(10, 7, MAX(0, w - 136), 20);
        label.toolTip = text;
        [row addSubview:label];
        NSArray *icons = @[@"pencil", @"chevron.up", @"chevron.down", @"xmark"];
        NSArray *tips = @[@"Edit queued message", @"Move queued message up", @"Move queued message down", @"Remove queued message"];
        for (NSUInteger op = 0; op < icons.count; op++) {
            PlyComposerButton *button = plyComposerButton(@"", icons[op], tips[op], self, @selector(queueAction:));
            button.tag = (NSInteger)(idx * 4 + op);
            button.enabled = !(op == 1 && idx == 0) && !(op == 2 && idx + 1 == self.queue.count);
            button.frame = NSMakeRect(MAX(0, w - 124) + op * 29, 3, 27, 28);
            [row addSubview:button];
        }
        [doc addSubview:row];
    }];
    doc.frame = NSMakeRect(0, 0, w, self.queue.count * 36 + 6);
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
        NSString *kind = plyComposerString(s[@"kind"]);
        NSString *symbol = [kind isEqual:@"file"] ? @"doc" : [kind isEqual:@"skill"] ? @"sparkles" : @"command";
        button.image = [NSImage imageWithSystemSymbolName:symbol accessibilityDescription:nil];
        button.imagePosition = NSImageLeft;
        button.cell.lineBreakMode = NSLineBreakByTruncatingTail;
        button.tag = i;
        button.frame = NSMakeRect(5, 5 + i * 30, MAX(0, w - 10), 28);
        [self.suggestView addSubview:button];
    }
    [self.suggestView activate:(PlyComposerButton *)self.suggestView.subviews.firstObject keyboard:YES];
}
- (void)apply:(NSDictionary *)model {
    if (![model isKindOfClass:NSDictionary.class]) return;
    NSString *key = plyComposerString(model[@"key"]);
    BOOL newKey = !self.conversationKey || ![self.conversationKey isEqual:key];
    BOOL revisionChanged = !newKey && ![(self.state[@"draftRevision"] ?: @0) isEqual:(model[@"draftRevision"] ?: @0)];
    NSArray *incomingQueue = plyComposerArray(model[@"queue"]);
    BOOL queueChanged = ![self.queue isEqual:incomingQueue];
    self.state = [model mutableCopy];
    self.editor.accessibilityLabel=[@"Message " stringByAppendingString:model[@"harnessName"] ?: @"agent"];
    if (newKey || revisionChanged) {
        [self.editorUndo removeAllActions];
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
        [self rebuildSuggestions];
        self.suggestRange = NSMakeRange(NSNotFound, 0);
        [self rebuildChips];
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
    self.modelButton.title = modelName.length ? plyModelName(modelName) : @"Model";
    self.modelButton.decorSymbol = [model[@"fast"] boolValue] ? @"bolt.fill" : nil;
    self.modelButton.decorColor = NSColor.systemBlueColor;
    NSString *effort = plyComposerString(model[@"effort"]);
    if (self.effortPopover.shown && (newKey || [model[@"disabled"] boolValue])) [self.effortPopover close];
    if (newKey && self.usagePopover.shown) [self.usagePopover close];
    if (!effort.length) effort=plyComposerString([self selectedModel][@"defaultReasoningEffort"]);
    self.modelButton.suffix = plyEffortName(effort);
    self.modelButton.accessibilityLabel = [NSString stringWithFormat:@"%@ %@, model and reasoning effort", self.modelButton.title,self.modelButton.suffix];
    [self.modelButton setNeedsDisplay:YES];
    if (self.effortPopover.shown) [self refreshEffort];
    if (self.usagePopover.shown) [self refreshUsage];
    NSString *cwd = plyComposerString(model[@"cwd"]);
    self.directoryButton.title = cwd.length ? (cwd.lastPathComponent.length ? cwd.lastPathComponent : cwd) : @"Directory";
    self.directoryButton.toolTip = cwd.length ? cwd : @"Choose working directory";
    self.directoryButton.accessibilityLabel = self.directoryButton.toolTip;
    NSDictionary *selected=nil;
    for (NSDictionary *option in plyComposerArray(model[@"permissionMenu"][@"choices"]))
        if ([option[@"id"] isEqual:model[@"permission"]]) { selected=option; break; }
    self.permissionButton.title = selected[@"title"] ?: @"Permissions";
    self.permissionButton.accessibilityLabel=self.permissionButton.title;
    self.permissionButton.suffix=@"";
    BOOL unrestricted = [selected[@"warning"] boolValue];
    self.permissionButton.titleColor = unrestricted ? plyPermissionWarningColor() : NSColor.labelColor;
    self.permissionButton.accessibilityLabel = [NSString stringWithFormat:@"%@, %@",
        self.permissionButton.title, selected[@"detail"] ?: @"Choose permission mode"];
    self.moreButton.contentTintColor = unrestricted ? plyPermissionWarningColor() : NSColor.labelColor;
    if (self.moreButton.tag != unrestricted) {
        self.moreButton.tag = unrestricted;
        NSImage *symbol = [NSImage imageWithSystemSymbolName:unrestricted ? @"exclamationmark.shield" : @"slider.horizontal.3"
                                   accessibilityDescription:nil];
        self.moreButton.image = [symbol imageWithSymbolConfiguration:
            [NSImageSymbolConfiguration configurationWithPointSize:16 weight:NSFontWeightRegular]];
    }
    self.moreButton.toolTip = unrestricted ? @"Composer options, unrestricted access" : @"Composer options";
    self.moreButton.accessibilityLabel = self.moreButton.toolTip;
    NSDictionary *details = [model[@"usageDetails"] isKindOfClass:NSDictionary.class] ? model[@"usageDetails"] : nil;
    NSNumber *used = details[@"tokens"], *limit = details[@"contextWindow"];
    BOOL known = [used isKindOfClass:NSNumber.class] && [limit isKindOfClass:NSNumber.class] && limit.doubleValue > 0;
    self.usageButton.fraction = known ? MIN(1, MAX(0, used.doubleValue / limit.doubleValue)) : 0;
    NSString *context = known ? [NSString stringWithFormat:@"%.1f%% context used", self.usageButton.fraction*100] : @"Context usage unavailable";
    self.usageButton.accessibilityLabel = [@"Usage and limits, " stringByAppendingString:context];
    self.usageButton.needsDisplay=YES;
    BOOL running = [model[@"running"] boolValue], disabled = [model[@"disabled"] boolValue];
    self.editor.editable = !disabled;
    for (NSButton *button in @[self.attachButton,self.modelButton,self.moreButton,self.voiceButton,
                               self.directoryButton,self.permissionButton,self.stopButton,self.sendButton])
        button.enabled = !disabled;
    self.sendButton.toolTip = self.editingIndex >= 0 ? @"Save queued message" : running ? @"Queue message" : @"Send message";
    self.sendButton.accessibilityLabel = self.sendButton.toolTip;
    self.sendButton.decorSymbol = self.editingIndex >= 0 ? @"checkmark" : running ? @"arrow.down" : @"arrow.up";
    [self.sendButton setNeedsDisplay:YES];
    self.sendButton.enabled = !disabled && ([self.editor.string stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].length > 0 || self.attachments.count > 0);
    [self updateMenuHighlights];
    self.usageButton.toolTip = [context stringByAppendingString:@" · Show usage and limits"];
    self.permissionButton.toolTip = selected
        ? [NSString stringWithFormat:@"%@ · Changes apply to the next turn", selected[@"detail"] ?: selected[@"title"]]
        : @"Choose permission mode";
    self.permissionButton.enabled = !disabled && selected!=nil;
    [self.permissionButton setNeedsDisplay:YES];
    self.modelButton.toolTip = @"Model and reasoning effort";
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
    [self updateSuggestions];
    [self updateSend];
    [self notifyLayout];
    if (self.editingIndex < 0) [self emitDraft];
}
- (void)textDidChange:(NSNotification *)notification {
    [self changed];
}
- (NSUndoManager *)undoManagerForTextView:(NSTextView *)view {
    return self.editorUndo;
}
- (void)textViewDidChangeSelection:(NSNotification *)notification {
    if (!self.changing) [self updateSuggestions];
}
- (void)replaceEditor:(NSString *)text attachments:(NSArray *)paths {
    [self.editorUndo removeAllActions];
    self.changing = YES;
    self.editor.string = text ?: @"";
    [self.editor setSelectedRange:NSMakeRange(self.editor.string.length, 0)];
    self.attachments = [plyComposerArray(paths) mutableCopy];
    self.changing = NO;
    [self rebuildChips];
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
    BOOL same = [self.suggestions isEqual:items] && NSEqualRanges(self.suggestRange, range) &&
                [self.suggestPrefix isEqual:prefix];
    if (same) return;
    self.suggestions = items;
    self.suggestRange = range;
    self.suggestPrefix = prefix;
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
    else if ([command isEqual:@"/clear"]) {
        [self replaceEditor:@"" attachments:@[]];
        [self emitDraft];
    }
    else if ([command isEqual:@"/directory"]) [self directory:nil];
    else if ([command isEqual:@"/model"]) [self modelMenu:self.modelButton];
    else if ([command isEqual:@"/effort"]) [self effortMenu:self.modelButton];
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
    PlyComposerButton *suggestion = self.suggestView.activeRow;
    if ((key == 36 || key == 76) && !(flags & NSEventModifierFlagShift)) {
        if (suggestion && self.suggestPrefix.length && ![self.suggestPrefix hasPrefix:@"/"]) {
            [self selectSuggestion:suggestion];
        } else if (suggestion && [self.suggestPrefix hasPrefix:@"/"]) {
            NSDictionary *item = self.suggestions[suggestion.tag];
            if ([item[@"title"] isEqual:self.suggestPrefix])
                [self selectSuggestion:suggestion];
            else [self send:nil];
        } else {
            BOOL steer = (flags & (NSEventModifierFlagCommand | NSEventModifierFlagControl)) != 0;
            if ([self.state[@"running"] boolValue] && [NSUserDefaults.standardUserDefaults boolForKey:@"PlySteerOnReturn"])
                steer = !steer;
            [self send:steer ? self : nil];
        }
        return YES;
    }
    if (suggestion && (key == 126 || key == 125) && !(flags & NSEventModifierFlagOption)) {
        NSArray *rows=self.suggestView.subviews;
        NSInteger next=(suggestion.tag + (key == 125 ? 1 : rows.count - 1)) % rows.count;
        [self.suggestView activate:rows[next] keyboard:YES];
        return YES;
    }
    if (suggestion && key == 48) {
        [self selectSuggestion:suggestion];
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
        [self.editorUndo removeAllActions];
        self.changing = YES;
        self.editor.string = value;
        [self.editor setSelectedRange:NSMakeRange(value.length, 0)];
        self.changing = NO;
        [self updateSuggestions];
        [self updateSend];
        [self notifyLayout];
        if (self.editingIndex < 0) [self emitDraft];
        return YES;
    }
    return NO;
}
- (void)showAttachmentError:(NSString *)message {
    NSAlert *alert=[NSAlert new];
    alert.alertStyle=NSAlertStyleWarning;
    alert.messageText=@"Attachment unavailable";
    alert.informativeText=message;
    [alert addButtonWithTitle:@"OK"];
    if (self.window) [alert beginSheetModalForWindow:self.window completionHandler:nil];
    else [alert runModal];
}
// Inline images from history have no local path. Save supported data images to
// the same durable attachment directory used for pasted images. Never fetch URLs.
- (void)restoreMessage:(NSDictionary *)message {
    NSMutableArray<NSString *> *paths=[NSMutableArray new];
    NSMutableArray<NSURL *> *created=[NSMutableArray new];
    for (id value in plyComposerArray(message[@"attachments"])) {
        if (![value isKindOfClass:NSDictionary.class]) continue;
        NSDictionary *entry=value;
        NSString *type=plyComposerString(entry[@"type"]);
        if ([type isEqual:@"file"] || [type isEqual:@"localImage"]) {
            NSString *path=plyComposerString(entry[@"path"]);
            if ([path hasPrefix:@"~/"]) path=path.stringByExpandingTildeInPath;
            if (path.isAbsolutePath) { if (![paths containsObject:path]) [paths addObject:path]; continue; }
        }
        if ([type isEqual:@"image"]) {
            NSDictionary *nested=[entry[@"image"] isKindOfClass:NSDictionary.class] ? entry[@"image"] : @{};
            NSString *uri=plyComposerString(entry[@"url"]);
            if (!uri.length) uri=plyComposerString(nested[@"url"]);
            if (!uri.length) uri=plyComposerString(entry[@"data"]);
            if (!uri.length) uri=plyComposerString(nested[@"data"]);
            if (!uri.length) uri=plyComposerString(entry[@"image"]);
            NSRange comma=[uri rangeOfString:@","];
            if (uri.length <= 16*1024*1024 && comma.location != NSNotFound && comma.location < 64) {
                NSString *header=[[uri substringToIndex:comma.location] lowercaseString];
                NSDictionary *formats=@{@"data:image/png;base64":@[@"png",@"public.png"],
                    @"data:image/jpeg;base64":@[@"jpg",@"public.jpeg"],
                    @"data:image/gif;base64":@[@"gif",@"com.compuserve.gif"],
                    @"data:image/webp;base64":@[@"webp",@"org.webmproject.webp"]};
                NSArray *format=formats[header];
                NSData *data=format ? [[NSData alloc] initWithBase64EncodedString:[uri substringFromIndex:comma.location+1] options:0] : nil;
                CGImageSourceRef source=data ? CGImageSourceCreateWithData((__bridge CFDataRef)data,NULL) : NULL;
                if (source) {
                    NSString *actual=(__bridge NSString *)CGImageSourceGetType(source);
                    NSDictionary *props=CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(source,0,NULL));
                    unsigned long long width=[props[(__bridge NSString *)kCGImagePropertyPixelWidth] unsignedLongLongValue];
                    unsigned long long height=[props[(__bridge NSString *)kCGImagePropertyPixelHeight] unsignedLongLongValue];
                    BOOL valid=[actual isEqual:format[1]] && width && height && width <= 32768 && height <= 32768 && width*height <= 32000000;
                    CFRelease(source);
                    NSURL *url=valid ? [[[[self newImageURL] URLByDeletingPathExtension] URLByAppendingPathExtension:format[0]] copy] : nil;
                    if (url && [data writeToURL:url options:NSDataWritingAtomic error:nil]) {
                        [created addObject:url]; [paths addObject:url.path]; continue;
                    }
                }
            }
        }
        for (NSURL *url in created) [NSFileManager.defaultManager removeItemAtURL:url error:nil];
        [self showAttachmentError:@"This message contains an attachment that cannot be restored as a local file. Your draft was left unchanged."];
        return;
    }
    [self replaceEditor:plyComposerString(message[@"text"]) attachments:paths];
    [self changed];
    [self focusEditor];
}
- (void)send:(id)sender {
    if ([self.state[@"disabled"] boolValue] || !self.sendButton.enabled) return;
    NSString *text = [self.editor.string copy] ?: @"";
    NSArray *paths = self.attachments.copy;
    NSMutableArray *unreadable=[NSMutableArray new];
    for (NSString *path in paths) {
        if (![path isKindOfClass:NSString.class] || !path.isAbsolutePath || ![NSFileManager.defaultManager isReadableFileAtPath:path])
            [unreadable addObject:[path isKindOfClass:NSString.class] ? path : @"Invalid path"];
    }
    if (unreadable.count) {
        [self showAttachmentError:[NSString stringWithFormat:@"These attachments cannot be read. Remove or replace them before sending.\n\n%@", [unreadable componentsJoinedByString:@"\n"]]];
        return;
    }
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
- (PlyComposerButton *)visibleAnchor:(PlyComposerButton *)preferred {
    if (preferred && !preferred.hidden) return preferred;
    return self.moreButton.hidden ? self.attachButton : self.moreButton;
}
- (void)updateMenuHighlights {
    NSView *active=self.menuAnchor ?: self.effortPopover.anchor ?: self.usagePopover.anchor;
    self.attachButton.selectedTint=active==self.attachButton;
    self.moreButton.selectedTint=active==self.moreButton;
    self.usageButton.selectedTint=active==self.usageButton;
    self.permissionButton.selectedTint=active==self.permissionButton;
    self.modelButton.selectedTint=active==self.modelButton || [self.state[@"plan"] boolValue];
}
- (void)showPopup:(PlyComposerPopup *)panel size:(NSSize)size {
    PlyComposerButton *button=panel==self.effortPopover ? self.modelButton : self.usageButton;
    [panel showAt:[self visibleAnchor:button] size:size];
    [self updateMenuHighlights];
}
- (void)showComposerMenu:(NSMenu *)menu at:(PlyComposerButton *)button above:(BOOL)above {
    [self.effortPopover close];
    [self.usagePopover close];
    PlyComposerButton *previous=self.menuAnchor;
    PlyComposerButton *anchor=[self visibleAnchor:button];
    self.menuAnchor=anchor;
    [self updateMenuHighlights];
    NSPoint location=NSZeroPoint;
    if (above) location.y=anchor.isFlipped ? -menu.size.height-5 : NSHeight(anchor.bounds)+menu.size.height+5;
    [menu popUpMenuPositioningItem:nil atLocation:location inView:anchor];
    self.menuAnchor=previous;
    [self updateMenuHighlights];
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
    if (!self.effortPopover.shown) [self effortMenu:nil];
    if (!self.effortPopover.shown) return;
    [self.modelList activate:nil keyboard:NO];
    self.effortContent.hidden = YES;
    self.modelContent.hidden = NO;
    for (NSView *view in self.modelList.subviews.copy) [view removeFromSuperview];
    NSString *current = plyComposerString(self.state[@"model"]);
    CGFloat y = 0;
    PlyModelRow *active=nil;
    for (NSDictionary *entry in plyComposerArray(self.state[@"models"])) {
        if ([entry[@"hidden"] boolValue]) continue;
        NSString *identifier = plyComposerString(entry[@"model"]);
        if (!identifier.length) identifier = plyComposerString(entry[@"id"]);
        if (!identifier.length) continue;
        NSString *name = plyComposerString(entry[@"displayName"]);
        BOOL selected = [current isEqual:identifier] || [current isEqual:entry[@"id"]];
        PlyModelRow *row=[[PlyModelRow alloc] initWithFrame:NSZeroRect];
        row.target=self;
        row.action=@selector(selectModel:);
        row.bordered=NO;
        row.focusRingType=NSFocusRingTypeNone;
        row.font=[NSFont systemFontOfSize:13];
        row.title=plyModelName(name.length ? name : identifier);
        row.composerStyle=PlyComposerButtonFooter;
        row.titleColor=NSColor.labelColor;
        row.reservesCheckmark=YES;
        if (selected) { row.decorSymbol=@"checkmark"; active=row; }
        if (!active) active=row;
        row.toolTip = plyComposerString(entry[@"description"]);
        row.accessibilityLabel = [NSString stringWithFormat:@"%@%@", plyModelName(name.length ? name : identifier), selected ? @", selected" : @""];
        row.identifier=identifier;
        row.frame = NSMakeRect(0,y,0,34);
        [self.modelList addSubview:row];
        y += 34;
    }
    if (!y) {
        NSTextField *empty = plyComposerLabel(@"No models available", 14, NSColor.secondaryLabelColor);
        empty.frame = NSMakeRect(10, 8, 280, 20);
        [self.modelList addSubview:empty];
        y = 34;
    }
    CGFloat listHeight=MIN(238,MAX(34,y));
    self.modelListScroll.frame=NSMakeRect(8,8,316,listHeight);
    self.modelBack.frame=NSMakeRect(8,listHeight+13,316,32);
    // Leave room for both overlay and always-visible system scrollers.
    self.modelList.frame=NSMakeRect(0,0,316,y);
    [self.modelListScroll tile];
    CGFloat width=NSWidth(self.modelListScroll.contentView.bounds);
    CGFloat gutter=0;
    if (y>listHeight) {
        gutter=4;
        if (self.modelListScroll.scrollerStyle==NSScrollerStyleOverlay)
            gutter+=[NSScroller scrollerWidthForControlSize:self.modelListScroll.verticalScroller.controlSize
                                            scrollerStyle:NSScrollerStyleOverlay];
    }
    [self.modelList setFrameSize:NSMakeSize(width,y)];
    for (NSView *child in self.modelList.subviews)
        if ([child isKindOfClass:PlyModelRow.class]) [child setFrameSize:NSMakeSize(width-gutter,34)];
    [self.modelListScroll.contentView scrollToPoint:NSZeroPoint];
    [self.modelListScroll reflectScrolledClipView:self.modelListScroll.contentView];
    [self showPopup:self.effortPopover size:NSMakeSize(332, listHeight+50)];
    plyChatReveal(self.modelContent,8,0);
    [self.effortPopover makeFirstResponder:active ?: self.modelBack];
}
- (void)selectModel:(NSButton *)sender {
    // Options can refresh while the panel is open. Never select by stale index.
    NSString *model=sender.identifier;
    NSDictionary *entry=nil;
    for (NSDictionary *candidate in plyComposerArray(self.state[@"models"])) {
        if ([candidate[@"hidden"] boolValue]) continue;
        NSString *identifier=plyComposerString(candidate[@"model"]);
        if ([model isEqual:identifier.length ? identifier : candidate[@"id"]]) {
            entry=candidate;
            break;
        }
    }
    if (!entry) { [self modelMenu:nil]; return; }
    NSString *effort = plyComposerString(self.state[@"effort"]);
    BOOL supported = NO, fast = [plyComposerArray(entry[@"additionalSpeedTiers"]) containsObject:@"fast"];
    for (NSDictionary *option in plyComposerArray(entry[@"supportedReasoningEfforts"]))
        if ([option[@"reasoningEffort"] isEqual:effort]) supported = YES;
    for (NSDictionary *tier in plyComposerArray(entry[@"serviceTiers"])) if ([tier[@"id"] isEqual:@"fast"]) fast = YES;
    if (!supported) effort = plyComposerString(entry[@"defaultReasoningEffort"]);
    NSMutableDictionary *updates = [@{@"model":model, @"effort":effort} mutableCopy];
    if (!fast) updates[@"fast"] = @NO;
    [self changeOptions:updates];
    [self showEffortContent];
}
- (void)showEffortContent {
    [self.modelList activate:nil keyboard:NO];
    BOOL returning=!self.modelContent.hidden;
    self.modelContent.hidden = YES;
    self.effortContent.hidden = NO;
    [self refreshEffort];
    [self showPopup:self.effortPopover size:NSMakeSize(332,126)];
    if (returning) plyChatReveal(self.effortContent,-8,0);
    [self.effortPopover makeFirstResponder:self.effortSlider.enabled ? self.effortSlider : self.chooseModel];
}
- (void)usageMenu:(id)sender {
    if (self.usagePopover.shown) { [self.usagePopover close]; return; }
    [self.effortPopover close];
    if (!self.usagePopover) self.usagePopover = [self composerPopupWithSize:NSMakeSize(324,220)];
    [self refreshUsage];
}
- (void)refreshUsage {
    NSView *root = self.usagePopover.contentView;
    for (NSView *view in root.subviews.copy) [view removeFromSuperview];
    NSDictionary *details = [self.state[@"usageDetails"] isKindOfClass:NSDictionary.class] ? self.state[@"usageDetails"] : @{};
    NSDictionary *limits = [self.state[@"limitDetails"] isKindOfClass:NSDictionary.class] ? self.state[@"limitDetails"] : @{};
    NSNumber *tokens = [details[@"tokens"] isKindOfClass:NSNumber.class] ? details[@"tokens"] : nil;
    NSNumber *window = [details[@"contextWindow"] isKindOfClass:NSNumber.class] ? details[@"contextWindow"] : nil;
    NSNumberFormatter *numbers = [NSNumberFormatter new];
    numbers.numberStyle = NSNumberFormatterDecimalStyle;
    NSString *context = @"Token usage unavailable";
    if (tokens) {
        context = [NSString stringWithFormat:@"%@ tokens used", [numbers stringFromNumber:tokens]];
        if (window.doubleValue > 0) context = [NSString stringWithFormat:@"%@ of %@ tokens used (%.1f%%)",
            [numbers stringFromNumber:tokens], [numbers stringFromNumber:window], 100 * tokens.doubleValue / window.doubleValue];
    }
    NSMutableArray<NSArray<NSString *> *> *rows = [NSMutableArray arrayWithObject:@[@"Context", context]];
    for (NSString *key in @[@"primary", @"secondary"]) {
        NSDictionary *limit = [limits[key] isKindOfClass:NSDictionary.class] ? limits[key] : nil;
        NSNumber *used = [limit[@"usedPercent"] isKindOfClass:NSNumber.class] ? limit[@"usedPercent"] : nil;
        if (!used) continue;
        NSNumber *minutes = [limit[@"windowDurationMins"] isKindOfClass:NSNumber.class] ? limit[@"windowDurationMins"] : nil;
        NSString *title = @"Quota";
        if (minutes.integerValue > 0) {
            NSInteger m = minutes.integerValue;
            title = m % 1440 == 0 ? [NSString stringWithFormat:@"Quota · %ld days", (long)(m/1440)] :
                m % 60 == 0 ? [NSString stringWithFormat:@"Quota · %ld hours", (long)(m/60)] :
                [NSString stringWithFormat:@"Quota · %ld minutes", (long)m];
        }
        NSString *value = [NSString stringWithFormat:@"%.0f%% remaining", MIN(100, MAX(0, 100-used.doubleValue))];
        NSNumber *reset = [limit[@"resetsAt"] isKindOfClass:NSNumber.class] ? limit[@"resetsAt"] : nil;
        NSString *resetText;
        if (reset.doubleValue > 0) {
            NSDateFormatter *date = [NSDateFormatter new];
            date.dateStyle = NSDateFormatterMediumStyle;
            date.timeStyle = NSDateFormatterShortStyle;
            resetText = [NSString stringWithFormat:@"Resets %@", [date stringFromDate:[NSDate dateWithTimeIntervalSince1970:reset.doubleValue]]];
        } else resetText = @"Reset time unavailable";
        [rows addObject:@[title, value, resetText]];
    }
    if (rows.count == 1) [rows addObject:@[@"Quota", @"Rate limits unavailable"]];
    CGFloat height = 48;
    for (NSArray *row in rows) height += row.count > 2 ? 66 : 46;
    NSTextField *heading = plyComposerLabel(@"Usage and limits", 16, NSColor.labelColor);
    heading.font = [NSFont systemFontOfSize:16 weight:NSFontWeightSemibold];
    heading.frame = NSMakeRect(16,height-35,292,22);
    [root addSubview:heading];
    CGFloat y = height-63;
    for (NSArray<NSString *> *row in rows) {
        NSTextField *label = plyComposerLabel(row[0], 13, NSColor.labelColor);
        label.font = [NSFont systemFontOfSize:13 weight:NSFontWeightMedium];
        label.frame = NSMakeRect(16,y,292,18);
        [root addSubview:label];
        NSTextField *value = plyComposerLabel(row[1], 12, NSColor.secondaryLabelColor);
        value.frame = NSMakeRect(16,y-20,292,18);
        value.selectable = YES;
        value.toolTip = row[1];
        [root addSubview:value];
        if (row.count > 2) {
            NSTextField *reset = plyComposerLabel(row[2], 12, NSColor.secondaryLabelColor);
            reset.frame = NSMakeRect(16,y-38,292,18);
            reset.selectable = YES;
            [root addSubview:reset];
        }
        y -= row.count > 2 ? 66 : 46;
    }
    [self showPopup:self.usagePopover size:NSMakeSize(324,height)];
}
- (void)refreshEffort {
    NSDictionary *model = [self selectedModel];
    NSMutableArray *levels = [NSMutableArray new];
    for (NSDictionary *option in plyComposerArray(model[@"supportedReasoningEfforts"])) {
        NSString *level = plyComposerString(option[@"reasoningEffort"]);
        if (level.length) [levels addObject:level];
    }
    BOOL persistent = [levels containsObject:@"persistent"];
    [levels removeObject:@"persistent"];
    self.effortLevels = levels;
    NSString *base = plyComposerString(model[@"defaultReasoningEffort"]);
    NSString *current = plyComposerString(self.state[@"effort"]);
    if (!current.length) current = base;
    NSUInteger index = [levels indexOfObject:current];
    self.chooseModel.title=self.modelButton.title;
    if (!self.effortSlider.pointerTracking)
        self.chooseModel.effort = !levels.count && !persistent ? @"Reasoning unavailable" :
            current.length ? plyEffortName(current) : @"Default";
    self.effortSlider.enabled = levels.count > 1;
    self.effortSlider.hidden = !levels.count;
    self.effortSlider.maxValue = MAX(1,(NSInteger)levels.count-1);
    self.effortSlider.numberOfTickMarks = levels.count;
    if (index == NSNotFound) index = [levels indexOfObject:base];
    if (!self.effortSlider.pointerTracking) self.effortSlider.integerValue = index == NSNotFound ? 0 : index;
    self.effortSlider.accessibilityValueDescription = self.chooseModel.effort;
    self.speedToggle.enabled = self.supportsFast;
    BOOL fast = [self.state[@"fast"] boolValue];
    NSImage *bolt = [NSImage imageWithSystemSymbolName:fast ? @"bolt.fill" : @"bolt" accessibilityDescription:@"Fast mode"];
    bolt = [bolt imageWithSymbolConfiguration:[NSImageSymbolConfiguration configurationWithPointSize:16 weight:NSFontWeightRegular]];
    self.speedToggle.image = bolt;
    self.speedToggle.contentTintColor = fast ? NSColor.systemBlueColor : NSColor.secondaryLabelColor;
    self.speedToggle.state = fast ? NSControlStateValueOn : NSControlStateValueOff;
    self.speedToggle.toolTip = !self.speedToggle.enabled ? @"Fast mode is unavailable for this model" :
        fast ? @"Disable fast mode" : @"Enable fast mode";
    self.resetEffort.enabled = [levels containsObject:base] && ![base isEqual:current];
    self.persistentButton.hidden = !persistent;
    self.persistentButton.selectedTint=[current isEqual:@"persistent"];
    self.persistentButton.state=self.persistentButton.selectedTint ? NSControlStateValueOn : NSControlStateValueOff;
    self.speedToggle.selectedTint=fast;
    self.persistentButton.contentTintColor = [current isEqual:@"persistent"] ? NSColor.systemBlueColor : NSColor.secondaryLabelColor;
    self.effortSlider.frame = NSMakeRect(15,10,persistent ? 253 : 302,41);
    [self.effortSlider setNeedsDisplay:YES];
}
- (void)adjustEffort:(id)sender {
    if (sender == self.speedToggle) {
        [self changeOptions:@{@"fast":@(![self.state[@"fast"] boolValue])}];
        return;
    }
    NSInteger index = self.effortSlider.integerValue;
    if (sender == self.persistentButton) {
        NSString *base = plyComposerString([self selectedModel][@"defaultReasoningEffort"]);
        [self changeOptions:@{@"effort":[self.state[@"effort"] isEqual:@"persistent"] ? base : @"persistent"}];
        return;
    }
    if (sender == self.resetEffort) index = [self.effortLevels indexOfObject:[self selectedModel][@"defaultReasoningEffort"]];
    if (index >= 0 && index < (NSInteger)self.effortLevels.count && ![self.effortLevels[index] isEqual:self.state[@"effort"]])
        [self changeOptions:@{@"effort":self.effortLevels[index]}];
}
- (PlyComposerPopup *)composerPopupWithSize:(NSSize)size {
    PlyComposerPopup *panel = [[PlyComposerPopup alloc] initWithContentRect:NSMakeRect(0,0,size.width,size.height)
        styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
        backing:NSBackingStoreBuffered defer:NO];
    panel.opaque = NO;
    panel.backgroundColor = NSColor.clearColor;
    panel.hasShadow = YES;
    panel.acceptsMouseMovedEvents = YES;
    panel.releasedWhenClosed = NO;
    panel.delegate = self;
    NSViewController *vc = [NSViewController new];
    vc.view = [[PlyComposerPopupBackground alloc] initWithFrame:NSMakeRect(0,0,size.width,size.height)];
    panel.contentViewController = vc;
    return panel;
}
- (void)windowWillClose:(NSNotification *)note {
    if (note.object == self.effortPopover) {
        [self.modelList activate:nil keyboard:NO];
        self.effortSlider.pointerTracking = NO;
        self.effortSlider.hovered = NO;
    }
    [self updateMenuHighlights];
}
- (void)effortMenu:(id)sender {
    if (self.effortPopover.shown) { [self.effortPopover close]; return; }
    if (!self.effortPopover) {
        self.effortPopover = [self composerPopupWithSize:NSMakeSize(332,126)];
        NSView *root = self.effortPopover.contentView;
        self.effortContent = [[NSView alloc] initWithFrame:NSMakeRect(0,0,332,126)];
        self.effortContent.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        [root addSubview:self.effortContent];
        self.modelContent = [[NSView alloc] initWithFrame:NSMakeRect(0,0,332,126)];
        self.modelContent.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        self.modelContent.hidden = YES;
        [root addSubview:self.modelContent];
        self.modelListScroll = [[NSScrollView alloc] initWithFrame:NSZeroRect];
        self.modelListScroll.borderType = NSNoBorder;
        self.modelListScroll.drawsBackground = NO;
        self.modelListScroll.hasVerticalScroller = YES;
        self.modelListScroll.autohidesScrollers = YES;
        self.modelListScroll.horizontalScrollElasticity=NSScrollElasticityNone;
        self.modelListScroll.verticalScroller.controlSize=NSControlSizeSmall;
        self.modelList=[[PlyComposerList alloc] initWithFrame:NSZeroRect];
        self.modelListScroll.contentView.postsBoundsChangedNotifications=YES;
        [NSNotificationCenter.defaultCenter addObserver:self.modelList selector:@selector(clipScrolled:)
            name:NSViewBoundsDidChangeNotification object:self.modelListScroll.contentView];
        self.modelListScroll.documentView = self.modelList;
        [self.modelContent addSubview:self.modelListScroll];
        PlyComposerButton *back=plyComposerButton(@"Reasoning effort",nil,@"Back to reasoning effort",self,@selector(showEffortContent));
        back.composerStyle=PlyComposerButtonFooter;
        back.decorSymbol=@"chevron.left";
        back.font=[NSFont systemFontOfSize:14 weight:NSFontWeightMedium];
        self.modelBack=back;
        [self.modelContent addSubview:back];
        self.chooseModel=[[PlyModelChoice alloc] initWithFrame:NSMakeRect(45,59,242,56)];
        self.chooseModel.target=self;
        self.chooseModel.action=@selector(modelMenu:);
        self.chooseModel.bordered=NO;
        self.chooseModel.toolTip=@"Choose model";
        [self.effortContent addSubview:self.chooseModel];
        PlyComposerButton *(^control)(NSString *,NSString *,CGFloat,CGFloat) = ^PlyComposerButton *(NSString *icon,NSString *name,CGFloat x,CGFloat y) {
            PlyComposerButton *button=plyComposerButton(@"",icon,name,self,@selector(adjustEffort:));
            button.frame=NSMakeRect(x,y,36,36);
            [self.effortContent addSubview:button];
            return button;
        };
        self.speedToggle = control(@"bolt",@"Fast mode",7,75);
        self.resetEffort = control(@"arrow.counterclockwise",@"Reset reasoning effort",289,75);
        self.persistentButton = control(@"infinity",@"Persistent · Keep working on long-running tasks",279,13);

        self.effortSlider = [[PlyEffortSlider alloc] initWithFrame:NSZeroRect];
        self.effortSlider.target = self;
        self.effortSlider.action = @selector(adjustEffort:);
        self.effortSlider.frame = NSMakeRect(15,10,253,41);
        self.effortSlider.controlSize = NSControlSizeLarge;
        self.effortSlider.continuous = NO;
        self.effortSlider.allowsTickMarkValuesOnly = YES;
        self.effortSlider.accessibilityLabel = @"Reasoning effort";
        __weak PlyAgentComposer *weakSelf = self;
        self.effortSlider.preview = ^(NSInteger index) {
            PlyAgentComposer *composer = weakSelf;
            if (index >= 0 && index < (NSInteger)composer.effortLevels.count) {
                composer.chooseModel.effort = plyEffortName(composer.effortLevels[index]);
                composer.effortSlider.accessibilityValueDescription = composer.chooseModel.effort;
                [composer.chooseModel displayIfNeeded];
            }
        };
        [self.effortContent addSubview:self.effortSlider];
    }
    [self.usagePopover close];
    [self showEffortContent];
}
- (NSMenu *)permissionChoices {
    NSDictionary *spec=self.state[@"permissionMenu"];
    NSArray *choices=plyComposerArray(spec[@"choices"]);
    if (!choices.count) return nil;
    NSMenu *menu=[[NSMenu alloc] initWithTitle:spec[@"title"]];
    menu.autoenablesItems=NO;
    menu.font=[NSFont systemFontOfSize:16];
    menu.minimumWidth=410;
    __weak typeof(self) weakSelf=self;
    NSString *key=self.conversationKey;
    NSURL *help=[NSURL URLWithString:plyComposerString(spec[@"help"])];
    if ([help.scheme isEqual:@"https"]) {
        [self addMenuItem:menu title:spec[@"title"] checked:NO enabled:YES handler:^{
            [weakSelf emit:@{@"action":@"link",@"url":help.absoluteString}];
        }];
        NSMutableAttributedString *heading=[[NSMutableAttributedString alloc] initWithString:spec[@"title"]
            attributes:@{NSForegroundColorAttributeName:NSColor.secondaryLabelColor}];
        [heading appendAttributedString:[[NSAttributedString alloc] initWithString:@"          "
            attributes:@{}]];
        [heading appendAttributedString:[[NSAttributedString alloc] initWithString:@"Learn more"
            attributes:@{NSForegroundColorAttributeName:NSColor.secondaryLabelColor,NSUnderlineStyleAttributeName:@1}]];
        menu.itemArray.lastObject.attributedTitle=heading;
    } else [menu addItem:[NSMenuItem sectionHeaderWithTitle:spec[@"title"]]];
    for (NSDictionary *choice in choices) {
        if ([choice[@"separate"] boolValue]) [menu addItem:NSMenuItem.separatorItem];
        NSString *identifier=choice[@"id"];
        [self addMenuItem:menu title:choice[@"title"] checked:[identifier isEqual:self.state[@"permission"]]
            enabled:YES handler:^{
                if ([weakSelf.conversationKey isEqual:key])
                    [weakSelf changeOptions:@{@"permission":identifier}];
            }];
        NSMenuItem *item=menu.itemArray.lastObject;
        item.subtitle=choice[@"detail"];
        if ([choice[@"warning"] boolValue]) {
            BOOL checked = [identifier isEqual:self.state[@"permission"]];
            NSString *warning = plyComposerString(choice[@"warningTitle"]);
            NSString *title = [NSString stringWithFormat:@"⚠ %@%@%@%@", item.title,
                warning.length ? @" · " : @"", warning, checked ? @"  ✓" : @""];
            item.attributedTitle = [[NSAttributedString alloc] initWithString:title attributes:@{
                NSFontAttributeName:menu.font, NSForegroundColorAttributeName:plyPermissionWarningColor()}];
            // Keep the native checked state for accessibility and draw its mark at the end.
            item.onStateImage = [NSImage imageWithSize:NSMakeSize(14, 14) flipped:NO
                drawingHandler:^BOOL(__unused NSRect rect) { return YES; }];
        }
    }
    NSString *footer = plyComposerString(spec[@"footer"]);
    if (footer.length) {
        [menu addItem:NSMenuItem.separatorItem];
        [self addMenuItem:menu title:footer checked:NO enabled:NO handler:nil];
    }
    return menu;
}
- (void)permissionMenu:(id)sender {
    NSMenu *menu=[self permissionChoices];
    if (!menu) return;
    [self showComposerMenu:menu at:self.permissionButton above:YES];
}
- (void)optionsMenu:(id)sender {
    __weak PlyAgentComposer *weakSelf = self;
    NSMenu *menu = [[NSMenu alloc] initWithTitle:@"Composer options"];
    if (self.voiceButton.hidden)
        [self addMenuItem:menu title:@"Start dictation" checked:NO enabled:self.voiceButton.enabled handler:^{ [weakSelf dictate:nil]; }];
    [self addMenuItem:menu title:@"Model…" checked:NO enabled:YES handler:^{ [weakSelf modelMenu:nil]; }];
    [self addMenuItem:menu title:@"Reasoning effort…" checked:NO enabled:YES handler:^{ [weakSelf effortMenu:nil]; }];
    BOOL unrestricted = NO;
    for (NSDictionary *choice in plyComposerArray(self.state[@"permissionMenu"][@"choices"]))
        if ([choice[@"id"] isEqual:self.state[@"permission"]]) unrestricted = [choice[@"warning"] boolValue];
    NSString *permissionTitle = unrestricted ? @"Permission mode… · ⚠ Unrestricted access" : @"Permission mode…";
    [self addMenuItem:menu title:permissionTitle checked:NO enabled:self.permissionButton.enabled handler:^{ [weakSelf permissionMenu:nil]; }];
    if (unrestricted) menu.itemArray.lastObject.attributedTitle = [[NSAttributedString alloc]
        initWithString:permissionTitle attributes:@{NSForegroundColorAttributeName:plyPermissionWarningColor()}];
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
    [menu addItem:NSMenuItem.separatorItem];
    [self addMenuItem:menu title:@"Usage and limits…" checked:NO enabled:YES handler:^{ [weakSelf usageMenu:nil]; }];
    [self showComposerMenu:menu at:[sender isKindOfClass:PlyComposerButton.class] ? sender : self.moreButton above:NO];
}
- (void)attach:(id)sender {
    __weak PlyAgentComposer *weakSelf = self;
    NSMenu *menu = [[NSMenu alloc] initWithTitle:@"Attach context"];
    [self addMenuItem:menu title:@"Working directory…" checked:NO enabled:YES handler:^{ [weakSelf directory:nil]; }];
    [self addMenuItem:menu title:@"Composer settings…" checked:NO enabled:YES handler:^{ [weakSelf optionsMenu:weakSelf.attachButton]; }];
    [menu addItem:NSMenuItem.separatorItem];
    [self addMenuItem:menu title:@"Files or folders…" checked:NO enabled:YES handler:^{ [weakSelf chooseFiles:nil]; }];
    [self addMenuItem:menu title:@"Take screenshot…" checked:NO enabled:YES handler:^{ [weakSelf captureScreen:nil]; }];
    [self addMenuItem:menu title:@"Paste image" checked:NO enabled:[NSImage canInitWithPasteboard:NSPasteboard.generalPasteboard]
             handler:^{ [weakSelf pasteImage:nil]; }];
    [self showComposerMenu:menu at:self.attachButton above:NO];
}
@end
