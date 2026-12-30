#import <mach/mach_time.h>
// Included by toolbar.m. Only sample while a card is visible.
typedef struct { int64_t memory; double cpu; } TabSample;
extern TabSample roam_tab_sample(int browser);
extern void roam_end_sampling(void);
static NSPanel *usagePanel;
static NSTimer *usageTimer;
static __weak RoamTabClose *usageOwner;
static id usageMonitor;
static NSMutableDictionary *terminalSamples;

static TabSample terminalSample(NSNumber *pane) {
    RoamTerminal *view = [terminalViews objectForKey:pane];
    pid_t pid = view.surface ? (pid_t)ghostty_surface_foreground_pid(view.surface) : -1;
    struct rusage_info_v2 info = {};
    if (pid <= 0 || proc_pid_rusage(pid, RUSAGE_INFO_V2, (rusage_info_t *)&info))
        return (TabSample){-1,-1};
    // rusage CPU counters and mach_absolute_time both use Mach ticks.
    double now = mach_absolute_time();
    double ticks = info.ri_user_time + info.ri_system_time;
    NSArray *last = terminalSamples[pane];
    terminalSamples[pane] = @[@(pid), @(now), @(ticks)];
    double cpu = -1;
    if ([last[0] intValue] == pid && now > [last[1] doubleValue])
        cpu = 100 * (ticks - [last[2] doubleValue]) / (now - [last[1] doubleValue]);
    return (TabSample){info.ri_phys_footprint,cpu};
}

void roam_hide_tab_usage(void) {
    [usageTimer invalidate];
    usageTimer = nil;
    roam_end_sampling();
    usageOwner = nil;
    if (usageMonitor) [NSEvent removeMonitor:usageMonitor];
    usageMonitor = nil;
    [usagePanel.parentWindow removeChildWindow:usagePanel];
    [usagePanel orderOut:nil];
    usagePanel = nil;
    terminalSamples = nil;
}

static void usageText(NSView *view, NSString *text, CGFloat x, CGFloat y, CGFloat width,
                      BOOL bold, BOOL right) {
    NSTextField *label = [NSTextField labelWithString:text];
    label.frame = NSMakeRect(x, y, width, 18);
    label.lineBreakMode = NSLineBreakByTruncatingTail;
    label.maximumNumberOfLines = 1;
    label.alignment = right ? NSTextAlignmentRight : NSTextAlignmentLeft;
    label.font = [NSFont monospacedDigitSystemFontOfSize:13 weight:bold ? NSFontWeightSemibold : NSFontWeightRegular];
    [view addSubview:label];
}

static void usageRow(NSView *view, CGFloat y, NSString *name, TabSample sample, BOOL bold) {
    NSString *memory = sample.memory < 0 ? @"—" :
        [NSByteCountFormatter stringFromByteCount:sample.memory countStyle:NSByteCountFormatterCountStyleMemory];
    NSString *cpu = sample.cpu >= 0 && isfinite(sample.cpu) ? [NSString stringWithFormat:@"%.1f%%",sample.cpu] : @"—";
    usageText(view,name,14,y,163,bold,NO);
    usageText(view,memory,180,y,92,bold,YES);
    usageText(view,cpu,274,y,72,bold,YES);
}

static void showUsage(RoamTabClose *owner) {
    NSView *parent = owner.superview;
    NSWindow *window = parent.window;
    NSRect row = owner.row.rect;
    NSRect anchor = [window convertRectToScreen:[parent convertRect:row toView:nil]];
    NSRect screen = NSInsetRect(window.screen.visibleFrame,6,6);
    NSInteger count = MIN((NSInteger)owner.panes.count, MAX(1,(NSInteger)((NSHeight(screen)-128)/24)));
    CGFloat height = 120 + 24 * count;
    CGFloat x = NSMinX(anchor), y = NSMinY(anchor)-height-6;
    if (!owner.horizontal) {
        x = NSMaxX(anchor)+8;
        if (x+360 > NSMaxX(screen)) x = NSMinX(anchor)-368;
        y = NSMaxY(anchor)-height;
    }
    NSRect frame = NSMakeRect(MAX(NSMinX(screen),MIN(x,NSMaxX(screen)-360)),
        MAX(NSMinY(screen),MIN(y,NSMaxY(screen)-height)),360,height);
    if (!usagePanel) {
        usagePanel = [[NSPanel alloc] initWithContentRect:frame styleMask:NSWindowStyleMaskBorderless |
            NSWindowStyleMaskNonactivatingPanel backing:NSBackingStoreBuffered defer:NO];
        usagePanel.opaque = NO;
        usagePanel.backgroundColor = NSColor.clearColor;
        usagePanel.hasShadow = YES;
        usagePanel.ignoresMouseEvents = YES;
        [window addChildWindow:usagePanel ordered:NSWindowAbove];
    }
    NSVisualEffectView *card = [[NSVisualEffectView alloc] initWithFrame:NSMakeRect(0,0,360,height)];
    card.material = NSVisualEffectMaterialPopover;
    card.wantsLayer = YES;
    card.layer.cornerRadius = 13;
    card.layer.masksToBounds = YES;
    usageText(card,owner.tabTitle,14,height-30,332,YES,NO);
    usageText(card,@"Pane",14,height-56,163,NO,NO);
    usageText(card,@"Memory",180,height-56,92,NO,YES);
    usageText(card,@"CPU",274,height-56,72,NO,YES);
    TabSample total = {0,0};
    NSInteger memories = 0, cpus = 0, i = 0;
    BOOL sampling = NO;
    for (NSArray *pane in owner.panes) {
        TabSample sample = {-1,-1};
        if ([pane[3] boolValue]) sample = terminalSample(pane[0]);
        else if (pane[2] != NSNull.null) {
            sample = roam_tab_sample([pane[2] intValue]);
            sampling |= sample.memory < 0;
        }
        if (sample.memory >= 0) { total.memory += sample.memory; memories++; }
        if (sample.cpu >= 0 && isfinite(sample.cpu)) { total.cpu += sample.cpu; cpus++; }
        if (i < count) usageRow(card,height-80-i*24,pane[1],sample,NO);
        i++;
    }
    if (!memories) total.memory = -1;
    if (!cpus) total.cpu = -1;
    NSBox *line = [[NSBox alloc] initWithFrame:NSMakeRect(14,55,332,1)];
    line.boxType = NSBoxSeparator;
    [card addSubview:line];
    usageRow(card,31,sampling && !usagePanel.visible ? @"Measuring…" : memories == i && cpus == i ? @"Tab estimate" : @"Partial estimate",total,YES);
    usageText(card,i > count ? [NSString stringWithFormat:@"Showing %ld of %ld panes",count,i] :
        @"Main tasks and terminal foreground processes",14,8,332,NO,NO);
    [usagePanel setFrame:frame display:NO];
    usagePanel.contentView = card;
    [usagePanel orderFront:nil];
}

static void hoverUsage(RoamTabClose *owner, BOOL inside) {
    if (!inside) {
        if (owner == usageOwner) roam_hide_tab_usage();
        return;
    }
    if (usageOwner == owner || !owner.panes.count || NSEvent.pressedMouseButtons) return;
    roam_hide_tab_usage();
    usageOwner = owner;
    terminalSamples = [NSMutableDictionary dictionary];
    usageMonitor = [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskLeftMouseDown |
        NSEventMaskRightMouseDown | NSEventMaskOtherMouseDown | NSEventMaskKeyDown | NSEventMaskScrollWheel
        handler:^NSEvent *(NSEvent *event) { roam_hide_tab_usage(); return event; }];
    usageTimer = [NSTimer scheduledTimerWithTimeInterval:1 repeats:YES block:^(__unused NSTimer *timer) {
        RoamTabClose *tab = usageOwner;
        NSView *parent = tab.superview;
        NSWindow *window = parent.window;
        NSPoint point = [parent convertPoint:window.mouseLocationOutsideOfEventStream fromView:nil];
        if (!window.keyWindow || parent.hiddenOrHasHiddenAncestor || !NSPointInRect(point,tab.row.rect))
            roam_hide_tab_usage();
        else
            showUsage(tab);
    }];
    usageTimer.fireDate = [NSDate dateWithTimeIntervalSinceNow:0.45];
}
