// Download UI is owned by AppKit. Rust owns transfer state and persistence.
typedef struct {
    uint64_t id;
    const char *path;
} RoamDownloadResult;
typedef struct {
    uint64_t id;
    int action;
} RoamDownloadCommand;

static NSMutableArray<NSDictionary *> *downloadPrompts, *downloadResults;
static NSMutableArray<NSValue *> *downloadCommands;
static NSArray<NSDictionary *> *downloadRecords;
static NSMutableDictionary<NSNumber *, NSMutableDictionary *> *downloadActiveRecords;
static BOOL downloadNeedsSnapshot;
static NSString *downloadResultPath;
static BOOL downloadPromptOpen;

static NSString *downloadString(const unsigned char *bytes, size_t len) {
    return [[NSString alloc] initWithBytes:bytes length:len encoding:NSUTF8StringEncoding] ?: @"";
}
static void downloadNextPrompt(void) {
    if (downloadPromptOpen || !downloadPrompts.count)
        return;
    NSDictionary *request = downloadPrompts.firstObject;
    [downloadPrompts removeObjectAtIndex:0];
    NSNumber *identifier = request[@"id"];
    NSWindow *window = root().window;
    if (!window) {
        if (!downloadResults)
            downloadResults = [NSMutableArray array];
        [downloadResults addObject:@{@"id" : identifier, @"path" : @""}];
        downloadNextPrompt();
        return;
    }
    NSSavePanel *panel = NSSavePanel.savePanel;
    panel.title = @"Save Download";
    NSString *name = [request[@"name"] lastPathComponent];
    panel.nameFieldStringValue =
        (!name.length || [name isEqual:@"."] || [name isEqual:@".."]) ? @"Download" : name;
    panel.directoryURL = [NSFileManager.defaultManager URLsForDirectory:NSDownloadsDirectory
                                                              inDomains:NSUserDomainMask]
                             .firstObject;
    downloadPromptOpen = YES;
    [panel beginSheetModalForWindow:window
                  completionHandler:^(NSModalResponse result) {
                    NSString *path = result == NSModalResponseOK ? panel.URL.path : @"";
                    if (!downloadResults)
                        downloadResults = [NSMutableArray array];
                    [downloadResults addObject:@{@"id" : identifier, @"path" : path ?: @""}];
                    downloadPromptOpen = NO;
                    dispatch_async(dispatch_get_main_queue(), ^{
                      downloadNextPrompt();
                    });
                  }];
}
void roam_download_prompt(uint64_t identifier, const unsigned char *bytes, size_t len) {
    if (!downloadPrompts)
        downloadPrompts = [NSMutableArray array];
    [downloadPrompts addObject:@{@"id" : @(identifier), @"name" : downloadString(bytes, len)}];
    downloadNextPrompt();
}
bool roam_download_result(RoamDownloadResult *result) {
    NSDictionary *entry = downloadResults.firstObject;
    if (!entry)
        return false;
    result->id = [entry[@"id"] unsignedLongLongValue];
    downloadResultPath = entry[@"path"];
    result->path = downloadResultPath.UTF8String;
    [downloadResults removeObjectAtIndex:0];
    return true;
}
bool roam_download_command(RoamDownloadCommand *command) {
    NSValue *entry = downloadCommands.firstObject;
    if (!entry)
        return false;
    [entry getValue:command size:sizeof(*command)];
    [downloadCommands removeObjectAtIndex:0];
    return true;
}
static void downloadEnqueue(uint64_t identifier, int action) {
    if (!downloadCommands)
        downloadCommands = [NSMutableArray array];
    RoamDownloadCommand command = {identifier, action};
    [downloadCommands addObject:[NSValue valueWithBytes:&command
                                               objCType:@encode(RoamDownloadCommand)]];
}
void roam_download_reveal(const unsigned char *bytes, size_t len) {
    NSString *path = downloadString(bytes, len);
    if (path.length)
        [NSWorkspace.sharedWorkspace
            activateFileViewerSelectingURLs:@[ [NSURL fileURLWithPath:path] ]];
}

void roam_download_show(bool manager);

@interface RoamDownloadDocument : NSView
@end
@implementation RoamDownloadDocument
- (BOOL)isFlipped {
    return YES;
}
@end

@interface RoamDownloadView : NSView
@property(nonatomic) BOOL manager;
@property(nonatomic, strong) NSScrollView *scroll;
@property(nonatomic, strong) NSTextField *heading;
@property(nonatomic, strong) NSMutableDictionary<NSNumber *, NSTextField *> *progressLabels;
@property(nonatomic, strong) NSMutableDictionary<NSNumber *, NSProgressIndicator *> *progressBars;
- (void)render;
- (void)updateProgress:(NSDictionary *)record;
@end
static NSPopover *downloadPopover;
static NSWindow *downloadWindow;
static RoamDownloadView *downloadPopoverView, *downloadManagerView;

static NSTextField *downloadLabel(NSView *parent, NSRect frame, NSString *text, BOOL secondary) {
    NSTextField *label = [NSTextField labelWithString:text];
    label.frame = frame;
    label.lineBreakMode = NSLineBreakByTruncatingMiddle;
    if (secondary) {
        label.font = roamFont(11, NSFontWeightRegular);
        label.textColor = NSColor.secondaryLabelColor;
    }
    [parent addSubview:label];
    return label;
}
static NSButton *downloadButton(NSView *parent, NSRect frame, NSString *title, id target,
                                SEL action) {
    NSButton *button = [[NSButton alloc] initWithFrame:frame];
    button.title = title;
    button.bezelStyle = NSBezelStyleRounded;
    button.controlSize = NSControlSizeSmall;
    button.target = target;
    button.action = action;
    [parent addSubview:button];
    return button;
}
@implementation RoamDownloadView
- (BOOL)isFlipped {
    return YES;
}
- (instancetype)initWithFrame:(NSRect)frame {
    if (!(self = [super initWithFrame:frame]))
        return nil;
    _scroll = [[NSScrollView alloc] initWithFrame:NSZeroRect];
    _scroll.hasVerticalScroller = YES;
    _scroll.autohidesScrollers = YES;
    _scroll.drawsBackground = NO;
    [self addSubview:_scroll];
    return self;
}
- (void)manage:(id)sender {
    roam_download_show(true);
}
- (void)performDownload:(NSButton *)sender {
    downloadEnqueue((uint64_t)sender.tag, [sender.identifier isEqual:@"cancel"] ? 1 : 2);
}
- (void)updateProgress:(NSDictionary *)record {
    NSNumber *identifier = record[@"id"];
    NSTextField *label = self.progressLabels[identifier];
    NSProgressIndicator *bar = self.progressBars[identifier];
    if (!label || !bar)
        return;
    long long total = [record[@"total"] longLongValue];
    long long received = [record[@"received"] longLongValue];
    bar.hidden = total <= 0;
    if (total > 0) {
        double progress = MIN(1, MAX(0, (double)received / (double)total));
        label.stringValue = [NSString stringWithFormat:@"%.0f%%", progress * 100];
        bar.doubleValue = progress;
    } else {
        label.stringValue = @"Downloading";
    }
}
- (void)render {
    CGFloat width = self.bounds.size.width;
    CGFloat height = self.bounds.size.height;
    if (width < 200 || height < 100)
        return;
    NSPoint origin = self.scroll.contentView.bounds.origin;
    self.progressLabels = [NSMutableDictionary dictionary];
    self.progressBars = [NSMutableDictionary dictionary];
    for (NSView *child in self.subviews.copy) {
        if (child != self.scroll)
            [child removeFromSuperview];
    }
    NSTextField *title = downloadLabel(self, NSMakeRect(18, 14, width - 36, 27), @"Downloads", NO);
    title.font = roamFont(19, NSFontWeightSemibold);
    CGFloat footer = self.manager ? 12 : 43;
    self.scroll.frame = NSMakeRect(0, 49, width, height - 49 - footer);
    if (!self.manager)
        downloadButton(self, NSMakeRect(width - 147, height - 34, 132, 26), @"Show All Downloads",
                       self, @selector(manage:));
    RoamDownloadDocument *doc = [[RoamDownloadDocument alloc] initWithFrame:NSZeroRect];
    CGFloat y = 0;
    for (NSDictionary *record in downloadRecords) {
        NSString *status = record[@"status"];
        BOOL active = [status isEqual:@"active"];
        BOOL complete = [status isEqual:@"complete"];
        BOOL failed = [status isEqual:@"failed"];
        if ([status isEqual:@"choosing"])
            continue;
        NSString *name = record[@"name"];
        if (complete && [record[@"path"] length])
            name = [record[@"path"] lastPathComponent];
        CGFloat right = (active || complete) ? 86 : 18;
        NSTextField *nameLabel = downloadLabel(doc, NSMakeRect(18, y + 9, width - right - 22, 21),
                                               name.length ? name : @"Download", NO);
        nameLabel.toolTip = name;
        long long received = [record[@"received"] longLongValue];
        long long total = [record[@"total"] longLongValue];
        NSString *detail =
            complete ? @"Completed"
                     : (failed ? @"Failed"
                               : ([status isEqual:@"canceled"] ? @"Canceled" : @"Downloading"));
        NSProgressIndicator *bar = nil;
        if (active) {
            bar =
                [[NSProgressIndicator alloc] initWithFrame:NSMakeRect(18, y + 54, width - 36, 5)];
            bar.style = NSProgressIndicatorStyleBar;
            bar.indeterminate = NO;
            bar.minValue = 0;
            bar.maxValue = 1;
            bar.hidden = total <= 0;
            [doc addSubview:bar];
        }
        if (active && total > 0) {
            double progress = MIN(1, MAX(0, (double)received / (double)total));
            detail = [NSString stringWithFormat:@"%.0f%%", progress * 100];
            bar.doubleValue = progress;
        }
        NSTextField *detailLabel =
            downloadLabel(doc, NSMakeRect(18, y + 31, width - right - 22, 19), detail, YES);
        if (active) {
            self.progressLabels[record[@"id"]] = detailLabel;
            self.progressBars[record[@"id"]] = bar;
        }
        if (active || complete) {
            NSButton *button =
                downloadButton(doc, NSMakeRect(width - 81, y + 13, 65, 26),
                               active ? @"Cancel" : @"Show", self, @selector(performDownload:));
            button.tag = [record[@"id"] integerValue];
            button.identifier = active ? @"cancel" : @"show";
            button.toolTip = active ? @"Cancel download" : @"Show in Finder";
        }
        NSBox *line = [[NSBox alloc] initWithFrame:NSMakeRect(18, y + 65, width - 36, 1)];
        line.boxType = NSBoxSeparator;
        [doc addSubview:line];
        y += 70;
    }
    if (!y) {
        downloadLabel(doc, NSMakeRect(18, 14, width - 36, 25), @"No downloads yet", YES);
        y = 50;
    }
    doc.frame = NSMakeRect(0, 0, width, MAX(y, self.scroll.contentSize.height));
    self.scroll.documentView = doc;
    [self.scroll.contentView scrollToPoint:origin];
    [self.scroll reflectScrolledClipView:self.scroll.contentView];
}
@end

@interface RoamDownloadWindowDelegate : NSObject <NSWindowDelegate>
@end
static RoamDownloadWindowDelegate *downloadWindowDelegate;
@implementation RoamDownloadWindowDelegate
- (void)windowDidResize:(NSNotification *)note {
    [downloadManagerView render];
}
@end

void roam_download_sync(const unsigned char *bytes, size_t len) {
    id parsed = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:bytes length:len]
                                                options:0
                                                  error:nil];
    if (![parsed isKindOfClass:NSArray.class])
        return;
    NSMutableArray *records = [NSMutableArray arrayWithCapacity:[parsed count]];
    downloadActiveRecords = [NSMutableDictionary dictionary];
    for (NSDictionary *record in parsed) {
        if ([record[@"status"] isEqual:@"active"]) {
            NSMutableDictionary *active = [record mutableCopy];
            downloadActiveRecords[record[@"id"]] = active;
            [records addObject:active];
        } else {
            [records addObject:record];
        }
    }
    downloadRecords = records;
    downloadNeedsSnapshot = NO;
    if (downloadPopover.isShown)
        [downloadPopoverView render];
    if (downloadWindow.isVisible)
        [downloadManagerView render];
}
void roam_download_progress(const unsigned char *bytes, size_t len) {
    id parsed = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:bytes length:len]
                                                options:0
                                                  error:nil];
    if (![parsed isKindOfClass:NSArray.class])
        return;
    for (NSDictionary *progress in parsed) {
        NSMutableDictionary *record = downloadActiveRecords[progress[@"id"]];
        if (!record)
            continue;
        record[@"received"] = progress[@"received"];
        record[@"total"] = progress[@"total"];
        if (downloadPopover.isShown)
            [downloadPopoverView updateProgress:record];
        if (downloadWindow.isVisible)
            [downloadManagerView updateProgress:record];
    }
}
int roam_download_view_state(void) {
    return (downloadPopover.isShown || downloadWindow.isVisible ? 1 : 0) |
           (downloadNeedsSnapshot ? 2 : 0);
}
void roam_download_show(bool manager) {
    downloadNeedsSnapshot = YES;
    if (!downloadPopover.isShown && !downloadWindow.isVisible) {
        // A closed view may belong to a different private scope on reopening.
        downloadRecords = nil;
        downloadActiveRecords = nil;
    }
    if (manager) {
        [downloadPopover close];
        if (!downloadWindow) {
            downloadWindow = [[NSWindow alloc]
                initWithContentRect:NSMakeRect(0, 0, 620, 480)
                          styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
                                    NSWindowStyleMaskResizable | NSWindowStyleMaskMiniaturizable
                            backing:NSBackingStoreBuffered
                              defer:NO];
            downloadWindow.title = @"Roam Downloads";
            downloadWindow.releasedWhenClosed = NO;
            downloadWindow.minSize = NSMakeSize(360, 240);
            downloadManagerView =
                [[RoamDownloadView alloc] initWithFrame:NSMakeRect(0, 0, 620, 480)];
            downloadManagerView.manager = YES;
            downloadManagerView.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
            downloadWindow.contentView = downloadManagerView;
            downloadWindowDelegate = [RoamDownloadWindowDelegate new];
            downloadWindow.delegate = downloadWindowDelegate;
            [downloadWindow center];
        }
        [downloadManagerView render];
        downloadWindow.appearance = root().window.appearance;
        [downloadWindow makeKeyAndOrderFront:nil];
        return;
    }
    NSView *anchor = root();
    if (!anchor.window)
        return;
    if (downloadPopover.isShown) {
        [downloadPopoverView render];
        return;
    }
    if (!downloadPopover) {
        downloadPopover = [NSPopover new];
        downloadPopover.behavior = NSPopoverBehaviorTransient;
        NSViewController *controller = [NSViewController new];
        downloadPopoverView = [[RoamDownloadView alloc] initWithFrame:NSMakeRect(0, 0, 370, 340)];
        controller.view = downloadPopoverView;
        downloadPopover.contentViewController = controller;
        downloadPopover.contentSize = NSMakeSize(370, 340);
    }
    [downloadPopoverView render];
    NSRect bounds = anchor.bounds;
    NSRect rect = NSMakeRect(NSMaxX(bounds) - 184,
                             anchor.isFlipped ? NSMinY(bounds) : NSMaxY(bounds) - 24, 24, 24);
    downloadPopover.appearance = anchor.window.appearance;
    [downloadPopover showRelativeToRect:rect
                                 ofView:anchor
                          preferredEdge:anchor.isFlipped ? NSRectEdgeMaxY : NSRectEdgeMinY];
}
