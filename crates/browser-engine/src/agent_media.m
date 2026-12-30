// Native, bounded previews for attachments in a Codex user message.
#import <AppKit/AppKit.h>
#import <ImageIO/ImageIO.h>

static NSString *roamMediaString(id value) {
    return [value isKindOfClass:NSString.class] ? value : @"";
}

static NSString *roamMediaPath(id value) {
    NSString *path = roamMediaString(value);
    if ([path hasPrefix:@"~/"]) path = path.stringByExpandingTildeInPath;
    return path.isAbsolutePath ? path : @"";
}

// Only accept inline data of the expected media type. Remote URLs are never loaded.
static NSData *roamMediaData(NSString *uri, NSString *kind) {
    if (uri.length > 16 * 1024 * 1024 || ![uri hasPrefix:@"data:"]) return nil;
    NSRange comma = [uri rangeOfString:@","];
    if (comma.location == NSNotFound || comma.location > 128) return nil;
    NSString *header = [[uri substringToIndex:comma.location] lowercaseString];
    if (![header hasPrefix:[NSString stringWithFormat:@"data:%@/", kind]] ||
        ![header hasSuffix:@";base64"]) return nil;
    NSString *encoded = [uri substringFromIndex:comma.location + 1];
    return [[NSData alloc] initWithBase64EncodedString:encoded options:0];
}

static BOOL roamMediaReadableFile(NSString *path) {
    if (!path.length) return NO;
    NSDictionary *attrs = [NSFileManager.defaultManager attributesOfItemAtPath:path error:nil];
    return [attrs[NSFileType] isEqual:NSFileTypeRegular] &&
        [attrs[NSFileSize] unsignedLongLongValue] <= 32 * 1024 * 1024;
}

// ImageIO downsamples before creating the bitmap. Reject oversized source dimensions.
static NSImage *roamMediaImage(NSString *path, NSString *uri, size_t maxPixel) {
    CGImageSourceRef source = NULL;
    if (roamMediaReadableFile(path)) {
        source = CGImageSourceCreateWithURL((__bridge CFURLRef)[NSURL fileURLWithPath:path],
            (__bridge CFDictionaryRef)@{(__bridge NSString *)kCGImageSourceShouldCache:@NO});
    } else if (uri.length) {
        NSData *data = roamMediaData(uri, @"image");
        if (data) source = CGImageSourceCreateWithData((__bridge CFDataRef)data,
            (__bridge CFDictionaryRef)@{(__bridge NSString *)kCGImageSourceShouldCache:@NO});
    }
    if (!source) return nil;
    NSDictionary *props = CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(source, 0, NULL));
    unsigned long long w = [props[(__bridge NSString *)kCGImagePropertyPixelWidth] unsignedLongLongValue];
    unsigned long long h = [props[(__bridge NSString *)kCGImagePropertyPixelHeight] unsignedLongLongValue];
    CGImageRef image = NULL;
    if (w && h && w <= 32768 && h <= 32768 && w * h <= 64 * 1024 * 1024) {
        NSDictionary *options = @{
            (__bridge NSString *)kCGImageSourceCreateThumbnailFromImageAlways:@YES,
            (__bridge NSString *)kCGImageSourceCreateThumbnailWithTransform:@YES,
            (__bridge NSString *)kCGImageSourceThumbnailMaxPixelSize:@(maxPixel),
            (__bridge NSString *)kCGImageSourceShouldCacheImmediately:@YES
        };
        image = CGImageSourceCreateThumbnailAtIndex(source, 0, (__bridge CFDictionaryRef)options);
    }
    CFRelease(source);
    if (!image) return nil;
    NSImage *result = [[NSImage alloc] initWithCGImage:image
        size:NSMakeSize(CGImageGetWidth(image), CGImageGetHeight(image))];
    CGImageRelease(image);
    return result;
}

@interface RoamMediaCard : RoamAgentButton
@property(nonatomic, copy) NSString *mediaKind;
@property(nonatomic, copy) NSString *mediaPath;
@property(nonatomic, copy) NSString *mediaURI;
@property(nonatomic, strong) NSImage *thumbnail;
@end

@implementation RoamMediaCard
- (BOOL)isFlipped { return YES; }
- (void)drawRect:(NSRect)dirtyRect {
    NSRect bounds = NSInsetRect(self.bounds, 0.5, 0.5);
    NSBezierPath *outline = [NSBezierPath bezierPathWithRoundedRect:bounds xRadius:12 yRadius:12];
    [NSColor.controlBackgroundColor setFill];
    [outline fill];
    [self drawInteractionWithRadius:12];
    [(self.window.firstResponder == self ? NSColor.keyboardFocusIndicatorColor :
        [NSColor.separatorColor colorWithAlphaComponent:0.65]) setStroke];
    outline.lineWidth = self.window.firstResponder == self ? 2 : 1;
    [outline stroke];
    BOOL imageKind = [self.mediaKind isEqual:@"image"];
    NSRect iconRect;
    if (imageKind && self.thumbnail) {
        NSRect area = bounds;
        NSSize size = self.thumbnail.size;
        CGFloat scale = MAX(NSWidth(area) / MAX(1, size.width), NSHeight(area) / MAX(1, size.height));
        NSRect dest = NSMakeRect(NSMidX(area) - size.width * scale / 2,
            NSMidY(area) - size.height * scale / 2, size.width * scale, size.height * scale);
        [NSGraphicsContext saveGraphicsState];
        [outline addClip];
        [self.thumbnail drawInRect:dest fromRect:NSZeroRect operation:NSCompositingOperationSourceOver
            fraction:1 respectFlipped:YES hints:nil];
        [NSGraphicsContext restoreGraphicsState];
        [self drawInteractionWithRadius:12];
        return;
    } else {
        NSString *symbol = imageKind ? @"photo" :
            ([self.mediaKind isEqual:@"audio"] ? @"waveform" : @"doc");
        NSImage *icon = [NSImage imageWithSystemSymbolName:symbol accessibilityDescription:nil];
        CGFloat side = imageKind ? 28 : 23;
        iconRect = imageKind ? NSMakeRect((NSWidth(bounds) - side) / 2,
            (NSHeight(bounds) - 20 - side) / 2, side, side) : NSMakeRect(10, (NSHeight(bounds) - side) / 2, side, side);
        [NSGraphicsContext saveGraphicsState];
        [[NSColor secondaryLabelColor] set];
        [icon drawInRect:iconRect fromRect:NSZeroRect operation:NSCompositingOperationSourceOver
            fraction:0.8 respectFlipped:YES hints:nil];
        [NSGraphicsContext restoreGraphicsState];
    }
    NSString *label = self.title ?: @"Attachment";
    NSDictionary *attrs = @{NSFontAttributeName:roamFont(11, NSFontWeightMedium),
        NSForegroundColorAttributeName:NSColor.secondaryLabelColor};
    NSMutableParagraphStyle *paragraph = [NSMutableParagraphStyle new];
    paragraph.lineBreakMode = NSLineBreakByTruncatingMiddle;
    paragraph.alignment = imageKind ? NSTextAlignmentCenter : NSTextAlignmentLeft;
    NSMutableDictionary *labelAttrs = [attrs mutableCopy];
    labelAttrs[NSParagraphStyleAttributeName] = paragraph;
    NSRect labelRect = imageKind ? NSMakeRect(7, NSHeight(bounds) - 21, MAX(1, NSWidth(bounds) - 14), 15)
        : NSMakeRect(40, (NSHeight(bounds) - 15) / 2, MAX(1, NSWidth(bounds) - 48), 15);
    [label drawInRect:labelRect withAttributes:labelAttrs];
}
@end

@interface RoamChatMedia : NSView <NSWindowDelegate, NSSoundDelegate>
@property(nonatomic, copy) NSArray *content;
@property(nonatomic, strong) NSMutableArray<RoamMediaCard *> *cards;
@property(nonatomic, strong) NSPanel *previewPanel;
@property(nonatomic, strong) NSSound *previewSound;
@property(nonatomic, weak) NSButton *playButton;
- (void)configure:(NSArray *)content;
- (CGFloat)heightForWidth:(CGFloat)width;
@end

@implementation RoamChatMedia
- (BOOL)isFlipped { return YES; }
- (void)viewWillMoveToWindow:(NSWindow *)window {
    if (!window) [self.previewPanel close];
    [super viewWillMoveToWindow:window];
}
- (void)dealloc {
    self.previewPanel.delegate = nil;
    self.previewSound.delegate = nil;
    [self.previewSound stop];
    [self.previewPanel close];
}
- (void)configure:(NSArray *)content {
    if (![content isKindOfClass:NSArray.class]) content = @[];
    if ([self.content isEqual:content]) return;
    self.content = content;
    for (NSView *view in self.subviews.copy) [view removeFromSuperview];
    self.cards = [NSMutableArray new];
    NSUInteger thumbnails = 0;
    for (id value in content) {
        if (![value isKindOfClass:NSDictionary.class]) continue;
        NSDictionary *entry = value;
        NSString *type = roamMediaString(entry[@"type"]);
        NSString *kind = nil;
        if ([type isEqual:@"localImage"] || [type isEqual:@"image"]) kind = @"image";
        else if ([type isEqual:@"localAudio"] || [type isEqual:@"audio"]) kind = @"audio";
        else if ([type isEqual:@"file"]) kind = @"file";
        if (!kind) continue;
        NSString *path = roamMediaPath(entry[@"path"]);
        NSDictionary *nested = [entry[kind] isKindOfClass:NSDictionary.class] ? entry[kind] : @{};
        NSString *uri = roamMediaString(entry[@"url"]);
        if (!uri.length) uri = roamMediaString(nested[@"url"]);
        if (!uri.length) uri = roamMediaString(entry[@"data"]);
        if (!uri.length) uri = roamMediaString(nested[@"data"]);
        if (!uri.length) uri = roamMediaString(entry[kind]);
        if (![uri hasPrefix:@"data:"] && [kind isEqual:@"audio"] && uri.length <= 16 * 1024 * 1024) {
            NSString *format = roamMediaString(entry[@"format"]);
            if (!format.length) format = roamMediaString(nested[@"format"]);
            NSSet *formats = [NSSet setWithArray:@[@"wav", @"mp3", @"m4a", @"aac", @"aiff", @"aif", @"ogg", @"flac"]];
            if ([formats containsObject:format.lowercaseString] && uri.length)
                uri = [NSString stringWithFormat:@"data:audio/%@;base64,%@", format.lowercaseString, uri];
        }
        if (![uri hasPrefix:@"data:"] || uri.length > 16 * 1024 * 1024) uri = @"";
        RoamMediaCard *card = [[RoamMediaCard alloc] initWithFrame:NSZeroRect];
        card.mediaKind = kind;
        card.mediaPath = path;
        card.mediaURI = uri;
        card.title = path.lastPathComponent.length ? path.lastPathComponent : kind.capitalizedString;
        card.bordered = NO;
        card.target = self;
        card.action = @selector(openCard:);
        card.toolTip = path.length ? path : card.title;
        [card setAccessibilityLabel:card.title];
        [card setAccessibilityHelp:[kind isEqual:@"file"] ? @"Reveal in Finder" : @"Open preview"];
        if ([kind isEqual:@"image"] && thumbnails < 24) {
            thumbnails++;
            card.thumbnail = roamMediaImage(path, uri, 480);
        }
        [self.cards addObject:card];
        [self addSubview:card];
    }
    [self setNeedsDisplay:YES];
}
- (CGFloat)heightForWidth:(CGFloat)width {
    if (!self.cards.count || width <= 0) return 0;
    BOOL imagesOnly = YES;
    for (RoamMediaCard *card in self.cards)
        if (![card.mediaKind isEqual:@"image"]) imagesOnly = NO;
    CGFloat gap = 8, cardWidth = MIN(imagesOnly ? 100 : 164, width);
    NSUInteger columns = MAX(1, MIN(4, (NSUInteger)floor((width + gap) / (cardWidth + gap))));
    CGFloat y = 0;
    for (NSUInteger start = 0; start < self.cards.count; start += columns) {
        NSUInteger count = MIN(columns, self.cards.count - start);
        CGFloat rowHeight = 52;
        for (NSUInteger j = 0; j < count; j++)
            if ([self.cards[start + j].mediaKind isEqual:@"image"]) rowHeight = 100;
        CGFloat x = width - count * cardWidth - (count - 1) * gap;
        for (NSUInteger j = 0; j < count; j++) {
            RoamMediaCard *card = self.cards[start + j];
            CGFloat h = [card.mediaKind isEqual:@"image"] ? 100 : 52;
            card.frame = NSMakeRect(x, y + rowHeight - h, cardWidth, h);
            x += cardWidth + gap;
        }
        y += rowHeight;
        if (start + count < self.cards.count) y += gap;
    }
    return y;
}
- (void)openCard:(RoamMediaCard *)card {
    if ([card.mediaKind isEqual:@"file"]) {
        if (card.mediaPath.length && [NSFileManager.defaultManager fileExistsAtPath:card.mediaPath])
            [NSWorkspace.sharedWorkspace selectFile:card.mediaPath inFileViewerRootedAtPath:@""];
        else NSBeep();
        return;
    }
    BOOL isImage = [card.mediaKind isEqual:@"image"];
    NSImage *image = isImage ? roamMediaImage(card.mediaPath, card.mediaURI, 2048) : nil;
    NSSound *sound = nil;
    if (!isImage) {
        if (roamMediaReadableFile(card.mediaPath))
            sound = [[NSSound alloc] initWithContentsOfFile:card.mediaPath byReference:YES];
        else {
            NSData *data = roamMediaData(card.mediaURI, @"audio");
            if (data) sound = [[NSSound alloc] initWithData:data];
        }
    }
    if (!image && !sound) { NSBeep(); return; }
    [self.previewPanel close];
    NSPanel *panel = [[NSPanel alloc] initWithContentRect:NSMakeRect(0, 0, isImage ? 640 : 340, isImage ? 480 : 110)
        styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskResizable
        backing:NSBackingStoreBuffered defer:NO];
    panel.releasedWhenClosed = NO;
    panel.title = card.title;
    panel.delegate = self;
    self.previewPanel = panel;
    self.previewSound = sound;
    sound.delegate = self;
    if (image) {
        NSImageView *view = [[NSImageView alloc] initWithFrame:panel.contentView.bounds];
        view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        view.imageScaling = NSImageScaleProportionallyUpOrDown;
        view.image = image;
        panel.contentView = view;
    } else {
        NSButton *button = [NSButton buttonWithTitle:@"Pause" target:self action:@selector(toggleSound:)];
        button.frame = NSMakeRect(120, 35, 100, 32);
        button.autoresizingMask = NSViewMinXMargin | NSViewMaxXMargin | NSViewMinYMargin | NSViewMaxYMargin;
        [panel.contentView addSubview:button];
        self.playButton = button;
    }
    [panel center];
    [panel makeKeyAndOrderFront:nil];
    if (sound) [sound play];
}
- (void)toggleSound:(NSButton *)sender {
    if (self.previewSound.isPlaying) {
        [self.previewSound pause];
        sender.title = @"Play";
    } else {
        if (![self.previewSound resume]) [self.previewSound play];
        sender.title = @"Pause";
    }
}
- (void)windowWillClose:(NSNotification *)notification {
    if (notification.object != self.previewPanel) return;
    self.previewSound.delegate = nil;
    [self.previewSound stop];
    self.previewSound = nil;
    self.previewPanel = nil;
}
- (void)sound:(NSSound *)sound didFinishPlaying:(BOOL)finished {
    if (sound == self.previewSound) self.playButton.title = @"Play";
}
@end
