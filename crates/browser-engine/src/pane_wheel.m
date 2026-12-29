// Each sector is a native button. Keep its frame tight for VoiceOver and
// use the same path for drawing, pointer tracking and keyboard focus.
@interface PlyPaneButton : NSButton
@property NSBezierPath *sector;
@property NSPoint contentCenter;
@property NSTrackingArea *tracking;
@property BOOL hovered, compact;
@end

@implementation PlyPaneButton
- (BOOL)isFlipped { return YES; }

- (void)placeAt:(NSPoint)center radius:(CGFloat)radius {
    CGFloat angle = self.tag == 1 ? -90 : self.tag == 138 ? 150 : 30;
    CGFloat dx = cos(angle * M_PI / 180), dy = sin(angle * M_PI / 180);
    NSPoint tip = NSMakePoint(center.x + 3 * dx, center.y + 3 * dy);
    NSBezierPath *sector = [NSBezierPath bezierPath];
    [sector moveToPoint:tip];
    [sector appendBezierPathWithArcWithCenter:tip radius:radius startAngle:angle-60 endAngle:angle+60];
    [sector closePath];
    NSRect frame = NSIntegralRect(NSInsetRect(sector.bounds, -10, -10));
    NSAffineTransform *local = [NSAffineTransform transform];
    [local translateXBy:-frame.origin.x yBy:-frame.origin.y];
    self.sector = [local transformBezierPath:sector];
    self.contentCenter = [local transformPoint:NSMakePoint(tip.x + radius*.58*dx, tip.y + radius*.58*dy)];
    self.compact = radius < 101;
    self.frame = frame;
    self.hidden = NO;
    self.needsDisplay = YES;
}

- (NSView *)hitTest:(NSPoint)point {
    if (self.sector && ![self.sector containsPoint:[self convertPoint:point fromView:self.superview]])
        return nil;
    return [super hitTest:point];
}

- (void)updateTrackingAreas {
    [super updateTrackingAreas];
    if (self.tracking) [self removeTrackingArea:self.tracking];
    self.tracking = nil;
    if (!self.sector) return;
    self.tracking = [[NSTrackingArea alloc] initWithRect:NSZeroRect
        options:NSTrackingMouseEnteredAndExited | NSTrackingMouseMoved |
                NSTrackingActiveInKeyWindow | NSTrackingInVisibleRect
        owner:self userInfo:nil];
    [self addTrackingArea:self.tracking];
    self.hovered = [self.sector containsPoint:[self convertPoint:self.window.mouseLocationOutsideOfEventStream fromView:nil]];
}
- (void)mouseMoved:(NSEvent *)event {
    BOOL inside = [self.sector containsPoint:[self convertPoint:event.locationInWindow fromView:nil]];
    if (inside != self.hovered) {
        self.hovered = inside;
        self.needsDisplay = YES;
    }
}
- (void)mouseEntered:(NSEvent *)event { [self mouseMoved:event]; }
- (void)mouseExited:(NSEvent *)event {
    self.hovered = NO;
    self.needsDisplay = YES;
}
- (void)drawFocusRingMask {
    if (self.sector) [self.sector fill];
    else [super drawFocusRingMask];
}

- (void)drawRect:(NSRect)dirty {
    if (!self.sector) return [super drawRect:dirty];
    BOOL active = self.hovered || self.highlighted;
    NSColor *accent = NSColor.controlAccentColor;
    NSColor *base = [NSColor.controlBackgroundColor blendedColorWithFraction:.06 ofColor:NSColor.labelColor];
    NSColor *fill = active ? [base blendedColorWithFraction:self.highlighted ? .26 : .12 ofColor:accent] : base;
    [NSGraphicsContext saveGraphicsState];
    NSShadow *shadow = [NSShadow new];
    shadow.shadowOffset = NSMakeSize(0, -2);
    shadow.shadowBlurRadius = self.hovered ? 7 : 4;
    shadow.shadowColor = [NSColor.blackColor colorWithAlphaComponent:.15];
    [shadow set];
    [[fill colorWithAlphaComponent:.96] setFill];
    [self.sector fill];
    [NSGraphicsContext restoreGraphicsState];
    [(active ? [accent colorWithAlphaComponent:.6] : NSColor.separatorColor) setStroke];
    self.sector.lineWidth = active ? 1 : .5;
    [self.sector stroke];

    NSPoint p = self.contentCenter;
    CGFloat size = self.compact ? 17 : 23;
    NSImage *icon = [self.image imageWithSymbolConfiguration:
        [NSImageSymbolConfiguration configurationWithPaletteColors:@[active ? accent : NSColor.labelColor]]];
    CGFloat scale = size / MAX(icon.size.width, icon.size.height);
    CGFloat w = icon.size.width * scale, h = icon.size.height * scale;
    [icon drawInRect:NSMakeRect(p.x-w/2, p.y-h/2-(self.compact ? 0 : 10), w, h)
            fromRect:NSZeroRect operation:NSCompositingOperationSourceOver fraction:1 respectFlipped:YES hints:nil];
    if (self.compact) return;
    NSDictionary *attrs = @{NSFontAttributeName:[NSFont systemFontOfSize:13 weight:NSFontWeightMedium],
                            NSForegroundColorAttributeName:NSColor.labelColor};
    CGFloat width = [self.title sizeWithAttributes:attrs].width;
    [self.title drawAtPoint:NSMakePoint(round(p.x-width/2), round(p.y+5)) withAttributes:attrs];
}
@end
