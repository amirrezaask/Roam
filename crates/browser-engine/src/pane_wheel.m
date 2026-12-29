// Each sector is a native button. Keep its frame tight for VoiceOver and
// use the same path for drawing, pointer tracking and keyboard focus.
@interface PlyPaneButton : NSButton
@property NSBezierPath *sector;
@property NSPoint contentCenter;
@property NSTrackingArea *tracking;
@property(nonatomic) BOOL hovered, compact;
@property NSPoint lift;
@property(nonatomic) CGFloat progress;
@end

@implementation PlyPaneButton
- (BOOL)isFlipped { return YES; }

- (void)placeAt:(NSPoint)center radius:(CGFloat)radius {
    CGFloat angle = self.tag == 1 ? -90 : self.tag == 138 ? 150 : 30;
    CGFloat dx = cos(angle * M_PI / 180), dy = sin(angle * M_PI / 180);
    self.lift = NSMakePoint(4 * dx, 4 * dy);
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
// Keep the hit path fixed while the artwork lifts away from the hub.
+ (id)defaultAnimationForKey:(NSString *)key {
    if ([key isEqual:@"progress"]) return [CABasicAnimation animation];
    return [super defaultAnimationForKey:key];
}
- (void)setProgress:(CGFloat)value {
    _progress = value;
    self.needsDisplay = YES;
}
- (void)setHovered:(BOOL)inside {
    if (_hovered == inside) return;
    _hovered = inside;
    [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
        context.duration = NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion ? 0 : duration * .75;
        context.timingFunction = [CAMediaTimingFunction functionWithName:kCAMediaTimingFunctionEaseOut];
        self.animator.progress = inside ? 1 : 0;
    } completionHandler:nil];
}
- (void)mouseMoved:(NSEvent *)event {
    self.hovered = [self.sector containsPoint:[self convertPoint:event.locationInWindow fromView:nil]];
}
- (void)mouseEntered:(NSEvent *)event { [self mouseMoved:event]; }
- (void)mouseExited:(NSEvent *)event { self.hovered = NO; }
- (void)drawFocusRingMask {
    if (self.sector) [self.sector fill];
    else [super drawFocusRingMask];
}

- (void)drawRect:(NSRect)dirty {
    if (!self.sector) return [super drawRect:dirty];
    CGFloat progress = self.highlighted ? 1 : self.progress;
    CGFloat lift = self.highlighted ? 0 : self.progress;
    NSAffineTransform *translation = [NSAffineTransform transform];
    [translation translateXBy:self.lift.x * lift yBy:self.lift.y * lift];
    [translation concat];
    NSColor *accent = NSColor.controlAccentColor;
    NSColor *base = [NSColor.controlBackgroundColor blendedColorWithFraction:.06 ofColor:NSColor.labelColor];
    NSColor *fill = [base blendedColorWithFraction:self.highlighted ? .26 : .12 * progress ofColor:accent];
    [NSGraphicsContext saveGraphicsState];
    NSShadow *shadow = [NSShadow new];
    shadow.shadowOffset = NSMakeSize(0, -2);
    shadow.shadowBlurRadius = 4 + 3 * lift;
    shadow.shadowColor = [NSColor.blackColor colorWithAlphaComponent:.15];
    [shadow set];
    [[fill colorWithAlphaComponent:.96] setFill];
    [self.sector fill];
    [NSGraphicsContext restoreGraphicsState];
    [[NSColor.separatorColor blendedColorWithFraction:progress ofColor:[accent colorWithAlphaComponent:.6]] setStroke];
    self.sector.lineWidth = .5 + .5 * progress;
    [self.sector stroke];

    NSPoint p = self.contentCenter;
    CGFloat size = (self.compact ? 17 : 23) * (1 + .12 * lift);
    NSImage *icon = [self.image imageWithSymbolConfiguration:
        [NSImageSymbolConfiguration configurationWithPaletteColors:@[[NSColor.labelColor blendedColorWithFraction:progress ofColor:accent]]]];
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
