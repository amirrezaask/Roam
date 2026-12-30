// The transparent sky leaves AppKit’s favorites interactive.
@interface RoamLandscape : NSView
@property BOOL night, moving;
@end
@implementation RoamLandscape
- (BOOL)isFlipped { return YES; }
- (NSView *)hitTest:(NSPoint)point { return nil; }
@end

static NSColor *summitColor(unsigned rgb) {
    return [NSColor colorWithSRGBRed:(rgb >> 16) / 255. green:((rgb >> 8) & 255) / 255.
                                blue:(rgb & 255) / 255. alpha:1];
}

// Subdivide each slope with reproducible detail so the outline stays put on resize.
static void slope(CGMutablePathRef path, CGPoint a, CGPoint b, CGFloat roughness,
                  unsigned seed, int depth) {
    if (!depth) {
        CGPathAddLineToPoint(path, NULL, b.x, b.y);
        return;
    }
    seed = seed * 1664525u + 1013904223u;
    CGPoint mid = CGPointMake((a.x + b.x) / 2,
        (a.y + b.y) / 2 + roughness * ((seed >> 16) / 32768. - 1));
    slope(path, a, mid, roughness * .57, seed, depth - 1);
    slope(path, mid, b, roughness * .57, seed ^ 0x92ac31u, depth - 1);
}

static void paintLandscape(RoamLandscape *scene) {
    BOOL night = scene.night;
    CGFloat w = NSWidth(scene.bounds), h = NSHeight(scene.bounds);
    scene.layer.sublayers = nil;
    CAGradientLayer *sky = [CAGradientLayer layer];
    sky.frame = scene.bounds;
    NSColor *haze = summitColor(night ? 0x534773 : 0xffcda3);
    sky.colors = @[(__bridge id)[haze colorWithAlphaComponent:0].CGColor, (__bridge id)haze.CGColor];
    sky.endPoint = CGPointMake(.5, .67);
    [scene.layer addSublayer:sky];

    CGFloat radius = MIN(h * .105, w * .045);
    CALayer *sun = [CALayer layer];
    sun.frame = CGRectMake(w * .72 - radius, h * .33 - radius, 2 * radius, 2 * radius);
    sun.cornerRadius = radius;
    sun.backgroundColor = summitColor(night ? 0xefeaff : 0xfff8d4).CGColor;
    sun.shadowColor = sun.backgroundColor;
    sun.shadowOpacity = .85;
    sun.shadowRadius = radius;
    [scene.layer addSublayer:sun];

    // Heights run from the top of the sky down to the valley floor.
    static const int ridge[][13] = {
        {43,32,40,23,39,48,36,47,38,46,29,39,28},
        {51,48,36,46,50,59,57,51,60,54,49,42,55},
        {52,48,57,52,62,69,65,68,64,59,62,55,49},
        {58,64,61,73,71,77,82,74,71,68,61,67,62},
        {71,73,79,80,87,89,85,81,83,78,76,71,69}
    };
    static const unsigned day[] = {0xdba398,0xb38fa0,0x807e99,0x516886,0x2c475e};
    static const unsigned dusk[] = {0x625980,0x47486f,0x32395c,0x222944,0x11182c};
    for (int i = 0; i < 5; i++) {
        CGMutablePathRef path = CGPathCreateMutable();
        CGPoint a = CGPointMake(-w * .1, ridge[i][0] * h / 100);
        CGPathMoveToPoint(path, NULL, a.x, a.y);
        for (int j = 1; j <= 12; j++) {
            CGPoint b = CGPointMake(w * (j - 1) / 10, ridge[i][j] * h / 100);
            slope(path, a, b, h * (.045 - i * .006), 12341 * j + 527 * i, 6);
            a = b;
        }
        CGPathAddLineToPoint(path, NULL, 1.1 * w, h);
        CGPathAddLineToPoint(path, NULL, -.1 * w, h);
        CGPathCloseSubpath(path);
        CAShapeLayer *layer = [CAShapeLayer layer];
        layer.path = path;
        CGPathRelease(path);
        layer.fillColor = summitColor(night ? dusk[i] : day[i]).CGColor;
        [scene.layer addSublayer:layer];
        if (scene.moving) {
            CABasicAnimation *drift = [CABasicAnimation animationWithKeyPath:@"transform.translation.x"];
            drift.fromValue = @(-w * .009 * (i + 1));
            drift.toValue = @(w * .009 * (i + 1));
            drift.duration = 34 - i * 4;
            drift.timingFunction = [CAMediaTimingFunction functionWithName:kCAMediaTimingFunctionEaseInEaseOut];
            drift.autoreverses = YES;
            drift.repeatCount = HUGE_VALF;
            [layer addAnimation:drift forKey:@"drift"];
        }
    }
}

void roam_landscape(bool visible, bool night, bool moving) {
    static RoamLandscape *scene;
    if (!visible || !canvas) {
        [scene removeFromSuperview];
        scene = nil;
        return;
    }
    NSRect frame = canvas.frame;
    CGFloat height = floor(NSHeight(frame) * .50);
    if (root().isFlipped) frame.origin.y += NSHeight(frame) - height;
    frame.size.height = height;
    if (scene && NSEqualRects(scene.frame, frame) && scene.night == night && scene.moving == moving)
        return;
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    if (!scene) {
        scene = [RoamLandscape new];
        scene.wantsLayer = YES;
        scene.layer.masksToBounds = YES;
        scene.layer.zPosition = 5;
        [root() addSubview:scene positioned:NSWindowBelow relativeTo:canvas];
    }
    scene.frame = frame;
    scene.night = night;
    scene.moving = moving;
    paintLandscape(scene);
    [CATransaction commit];
}
