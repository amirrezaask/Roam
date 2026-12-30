// Native conversation navigation. Models and commands cross the same bridge as
// the Agent pane; opening this surface never changes a conversation by itself.
#import <AppKit/AppKit.h>

static NSString *roamHistoryString(id value) {
    return [value isKindOfClass:NSString.class] ? value : @"";
}

static NSString *roamHistoryTitle(NSDictionary *record) {
    NSString *name = roamHistoryString(record[@"name"]);
    NSString *preview = roamHistoryString(record[@"preview"]);
    NSString *title = name.length ? name : preview;
    if (!title.length)
        return @"Untitled conversation";
    return [[title componentsSeparatedByCharactersInSet:
        NSCharacterSet.whitespaceAndNewlineCharacterSet] componentsJoinedByString:@" "];
}

static NSString *roamHistoryOrigin(NSDictionary *record) {
    NSString *origin = roamHistoryString(record[@"originator"]);
    if (!origin.length)
        origin = roamHistoryString(record[@"source"]);
    if ([origin isEqualToString:@"roam"] || [origin isEqualToString:@"ply"])
        return @"Roam";
    if ([origin isEqualToString:@"codex_cli_rs"])
        return @"Codex CLI";
    if ([origin isEqualToString:@"codex_desktop"])
        return @"Codex Desktop";
    return origin.length ? origin : @"Unknown origin";
}

static NSString *roamHistoryTime(NSDictionary *record) {
    NSNumber *stamp = [record[@"updatedAt"] isKindOfClass:NSNumber.class] ? record[@"updatedAt"] : nil;
    if (!stamp || stamp.doubleValue <= 0)
        return @"";
    NSDate *date = [NSDate dateWithTimeIntervalSince1970:stamp.doubleValue];
    NSRelativeDateTimeFormatter *formatter = [[NSRelativeDateTimeFormatter alloc] init];
    formatter.unitsStyle = NSRelativeDateTimeFormatterUnitsStyleShort;
    return [formatter localizedStringForDate:date relativeToDate:NSDate.date] ?: @"";
}

static NSString *roamHistoryDirectory(NSDictionary *record) {
    NSString *cwd = roamHistoryString(record[@"cwd"]);
    return cwd.length ? cwd.stringByAbbreviatingWithTildeInPath : @"";
}

static BOOL roamHistoryHasOwner(NSDictionary *record) {
    return [record[@"owner"] isKindOfClass:NSNumber.class];
}

static NSTextField *roamHistoryLabel(NSFont *font, NSColor *color) {
    NSTextField *label = [NSTextField labelWithString:@""];
    label.font = font;
    label.textColor = color;
    label.lineBreakMode = NSLineBreakByTruncatingTail;
    label.maximumNumberOfLines = 1;
    label.translatesAutoresizingMaskIntoConstraints = NO;
    return label;
}

@interface RoamHistoryCell : NSTableCellView
@property(nonatomic, strong) NSTextField *titleField;
@property(nonatomic, strong) NSTextField *detailField;
@property(nonatomic, strong) NSTextField *pathField;
@end

@implementation RoamHistoryCell
- (instancetype)initWithFrame:(NSRect)frame {
    if (!(self = [super initWithFrame:frame]))
        return nil;
    _titleField = roamHistoryLabel(roamFont(13, NSFontWeightSemibold), NSColor.labelColor);
    _detailField = roamHistoryLabel(roamFont(11, NSFontWeightMedium), NSColor.secondaryLabelColor);
    _pathField = roamHistoryLabel(roamFont(11, NSFontWeightRegular), NSColor.secondaryLabelColor);
    [self addSubview:_titleField];
    [self addSubview:_detailField];
    [self addSubview:_pathField];
    [NSLayoutConstraint activateConstraints:@[
        [_titleField.leadingAnchor constraintEqualToAnchor:self.leadingAnchor constant:12],
        [_titleField.trailingAnchor constraintEqualToAnchor:self.trailingAnchor constant:-12],
        [_titleField.topAnchor constraintEqualToAnchor:self.topAnchor constant:8],
        [_detailField.leadingAnchor constraintEqualToAnchor:_titleField.leadingAnchor],
        [_detailField.trailingAnchor constraintEqualToAnchor:_titleField.trailingAnchor],
        [_detailField.topAnchor constraintEqualToAnchor:_titleField.bottomAnchor constant:2],
        [_pathField.leadingAnchor constraintEqualToAnchor:_titleField.leadingAnchor],
        [_pathField.trailingAnchor constraintEqualToAnchor:_titleField.trailingAnchor],
        [_pathField.topAnchor constraintEqualToAnchor:_detailField.bottomAnchor constant:1],
    ]];
    return self;
}
@end

// Return and Escape work while a row has keyboard focus.
@interface RoamHistoryTable : NSTableView
@property(nonatomic, copy) void (^activateRow)(void);
@property(nonatomic, copy) void (^dismiss)(void);
@end
@implementation RoamHistoryTable
- (void)keyDown:(NSEvent *)event {
    if (event.keyCode == 36 || event.keyCode == 76) {
        if (self.activateRow) self.activateRow();
    } else if (event.keyCode == 53) {
        if (self.dismiss) self.dismiss();
    } else {
        [super keyDown:event];
    }
}
@end

@interface RoamHistorySearch : NSSearchField
@property(nonatomic, copy) void (^moveToRows)(void);
@property(nonatomic, copy) void (^dismiss)(void);
@end
@implementation RoamHistorySearch
- (void)keyDown:(NSEvent *)event {
    if (event.keyCode == 125 && self.moveToRows) {
        self.moveToRows();
    } else if (event.keyCode == 53 && self.dismiss) {
        self.dismiss();
    } else {
        [super keyDown:event];
    }
}
@end

@interface RoamAgentHistory : NSObject <NSTableViewDataSource, NSTableViewDelegate, NSSearchFieldDelegate>
@property(nonatomic, copy) void (^submit)(NSDictionary *event);
@property(nonatomic, strong) NSPopover *popover;
@property(nonatomic, strong) RoamHistorySearch *search;
@property(nonatomic, strong) RoamHistoryTable *table;
@property(nonatomic, strong) NSTextField *countLabel;
@property(nonatomic, strong) NSTextField *emptyLabel;
@property(nonatomic, strong) NSButton *moreButton;
@property(nonatomic, copy) NSArray<NSDictionary *> *records;
@property(nonatomic, copy) NSArray<NSDictionary *> *visible;
@property(nonatomic, copy) NSDictionary *model;
@property(nonatomic) BOOL activity;
- (void)apply:(NSDictionary *)model;
- (void)showFrom:(NSView *)anchor activity:(BOOL)activity;
- (void)close;
@end

@implementation RoamAgentHistory
- (NSArray<NSDictionary *> *)recordsForMode {
    id values = self.model[self.activity ? @"activity" : @"history"];
    if (![values isKindOfClass:NSArray.class])
        return @[];
    NSMutableArray *records = [NSMutableArray array];
    for (id value in values)
        if ([value isKindOfClass:NSDictionary.class])
            [records addObject:value];
    return records;
}

- (NSString *)identity:(NSDictionary *)record {
    if (roamHistoryHasOwner(record))
        return [NSString stringWithFormat:@"pane:%@", record[@"owner"]];
    return [@"thread:" stringByAppendingString:roamHistoryString(record[@"id"])];
}

- (void)refreshRows {
    if (!self.table)
        return;
    NSInteger selected = self.table.selectedRow;
    NSString *selection = selected >= 0 && selected < (NSInteger)self.visible.count
        ? [self identity:self.visible[selected]] : nil;
    NSPoint scroll = self.table.enclosingScrollView.contentView.bounds.origin;
    NSString *query = [self.search.stringValue stringByTrimmingCharactersInSet:
        NSCharacterSet.whitespaceAndNewlineCharacterSet];
    NSMutableArray *filtered = [NSMutableArray array];
    for (NSDictionary *record in self.records) {
        NSString *searchable = [@[roamHistoryTitle(record), roamHistoryString(record[@"preview"]),
            roamHistoryOrigin(record), roamHistoryDirectory(record), roamHistoryString(record[@"state"])]
            componentsJoinedByString:@" "];
        if (!query.length || [searchable rangeOfString:query
            options:NSCaseInsensitiveSearch | NSDiacriticInsensitiveSearch].location != NSNotFound)
            [filtered addObject:record];
    }
    if (![self.visible isEqualToArray:filtered]) {
        self.visible = filtered;
        [self.table reloadData];
        if (selection) {
            NSUInteger index = [self.visible indexOfObjectPassingTest:
                ^BOOL(NSDictionary *record, NSUInteger idx __unused, BOOL *stop __unused) {
                    return [[self identity:record] isEqualToString:selection];
                }];
            if (index != NSNotFound)
                [self.table selectRowIndexes:[NSIndexSet indexSetWithIndex:index] byExtendingSelection:NO];
        }
        NSClipView *clip = self.table.enclosingScrollView.contentView;
        NSRect bounds = clip.bounds;
        bounds.origin = scroll;
        [clip scrollToPoint:[clip constrainBoundsRect:bounds].origin];
        [self.table.enclosingScrollView reflectScrolledClipView:clip];
    }
    self.countLabel.stringValue = query.length
        ? [NSString stringWithFormat:@"%lu of %lu", (unsigned long)self.visible.count, (unsigned long)self.records.count]
        : [NSString stringWithFormat:@"%lu %@", (unsigned long)self.visible.count,
            self.activity ? @"active" : (self.visible.count == 1 ? @"conversation" : @"conversations")];
    self.emptyLabel.hidden = self.visible.count > 0;
    self.emptyLabel.stringValue = query.length ? @"No matching conversations" :
        (self.activity ? @"No active agents" : @"No conversations yet");
    self.moreButton.hidden = self.activity || ![self.model[@"more"] boolValue];
    self.moreButton.enabled = !self.moreButton.hidden;
}

- (void)apply:(NSDictionary *)model {
    self.model = [model isKindOfClass:NSDictionary.class] ? model : @{};
    if (!self.popover.isShown)
        return;
    self.records = [self recordsForMode];
    [self refreshRows];
}

- (NSInteger)numberOfRowsInTableView:(NSTableView *)tableView {
    return (NSInteger)self.visible.count;
}

- (NSView *)tableView:(NSTableView *)tableView viewForTableColumn:(NSTableColumn *)column row:(NSInteger)row {
    if (row < 0 || row >= (NSInteger)self.visible.count)
        return nil;
    NSDictionary *record = self.visible[row];
    RoamHistoryCell *cell = [tableView makeViewWithIdentifier:@"RoamHistoryCell" owner:self];
    if (!cell) {
        cell = [[RoamHistoryCell alloc] initWithFrame:NSZeroRect];
        cell.identifier = @"RoamHistoryCell";
    }
    cell.titleField.stringValue = roamHistoryTitle(record);
    NSMutableArray *details = [NSMutableArray array];
    [details addObject:roamHistoryOrigin(record)];
    NSString *state = roamHistoryString(record[@"state"]);
    if (!state.length && roamHistoryHasOwner(record))
        state = [NSString stringWithFormat:@"Open in pane %@", record[@"owner"]];
    if (!state.length && self.activity)
        state = @"Active";
    if (state.length)
        [details addObject:state];
    NSString *time = roamHistoryTime(record);
    if (time.length)
        [details addObject:time];
    cell.detailField.stringValue = [details componentsJoinedByString:@" · "];
    NSString *cwd = roamHistoryDirectory(record);
    cell.pathField.stringValue = cwd.length ? cwd : @"Working directory unavailable";
    cell.toolTip = [@[cell.titleField.stringValue, cell.detailField.stringValue, cell.pathField.stringValue]
        componentsJoinedByString:@"\n"];
    return cell;
}

- (void)activate:(id)sender {
    NSInteger row = self.table.selectedRow;
    if (sender == self.table) {
        if (self.table.clickedRow < 0)
            return;
        row = self.table.clickedRow;
    }
    if (row < 0 && self.visible.count)
        row = 0;
    if (row < 0 || row >= (NSInteger)self.visible.count)
        return;
    NSDictionary *record = self.visible[row];
    NSDictionary *event = nil;
    if (roamHistoryHasOwner(record)) {
        event = @{@"action": @"jump", @"pane": record[@"owner"]};
    } else {
        NSString *thread = roamHistoryString(record[@"id"]);
        if (thread.length)
            event = @{@"action": @"resume", @"threadId": thread};
    }
    if (!event)
        return;
    [self close];
    if (self.submit) self.submit(event);
}

- (void)loadMore:(id)sender {
    if (self.submit) self.submit(@{@"action": @"more"});
}

- (void)controlTextDidChange:(NSNotification *)notification {
    [self refreshRows];
}

- (BOOL)control:(NSControl *)control textView:(NSTextView *)textView
    doCommandBySelector:(SEL)command {
    if (control != self.search)
        return NO;
    if (command == @selector(moveDown:)) {
        if (self.search.moveToRows) self.search.moveToRows();
        return YES;
    }
    if (command == @selector(cancelOperation:)) {
        [self close];
        return YES;
    }
    if (command == @selector(insertNewline:)) {
        [self activate:nil];
        return YES;
    }
    return NO;
}

- (void)close {
    [self.popover performClose:nil];
}

- (void)showFrom:(NSView *)anchor activity:(BOOL)activity {
    if (!anchor.window)
        return;
    [self close];
    self.activity = activity;
    self.visible = @[];
    self.records = [self recordsForMode];

    NSViewController *controller = [[NSViewController alloc] init];
    NSView *body = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 420, 438)];
    controller.view = body;
    controller.preferredContentSize = NSMakeSize(420, 438);

    NSImageView *icon = [[NSImageView alloc] init];
    icon.translatesAutoresizingMaskIntoConstraints = NO;
    icon.image = [NSImage imageWithSystemSymbolName:activity ? @"waveform.path" : @"clock.arrow.circlepath"
                            accessibilityDescription:nil];
    icon.contentTintColor = NSColor.secondaryLabelColor;
    [body addSubview:icon];
    NSTextField *heading = roamHistoryLabel(roamFont(16, NSFontWeightSemibold), NSColor.labelColor);
    heading.stringValue = activity ? @"Agent activity" : @"Conversation history";
    [body addSubview:heading];

    RoamHistorySearch *search = [[RoamHistorySearch alloc] init];
    search.translatesAutoresizingMaskIntoConstraints = NO;
    search.placeholderString = activity ? @"Search active agents" : @"Search conversations";
    search.sendsSearchStringImmediately = YES;
    search.delegate = self;
    [search setAccessibilityLabel:search.placeholderString];
    [body addSubview:search];
    self.search = search;

    NSView *listArea = [[NSView alloc] init];
    listArea.translatesAutoresizingMaskIntoConstraints = NO;
    [body addSubview:listArea];
    NSScrollView *scroll = [[NSScrollView alloc] init];
    scroll.translatesAutoresizingMaskIntoConstraints = NO;
    scroll.hasVerticalScroller = YES;
    scroll.autohidesScrollers = YES;
    scroll.drawsBackground = NO;
    [listArea addSubview:scroll];
    RoamHistoryTable *table = [[RoamHistoryTable alloc] initWithFrame:NSMakeRect(0, 0, 396, 350)];
    table.headerView = nil;
    table.rowHeight = 66;
    table.intercellSpacing = NSMakeSize(0, 2);
    table.backgroundColor = NSColor.clearColor;
    table.selectionHighlightStyle = NSTableViewSelectionHighlightStyleRegular;
    table.allowsEmptySelection = YES;
    table.allowsMultipleSelection = NO;
    table.usesAlternatingRowBackgroundColors = NO;
    table.dataSource = self;
    table.delegate = self;
    table.target = self;
    table.action = @selector(activate:);
    table.columnAutoresizingStyle = NSTableViewUniformColumnAutoresizingStyle;
    NSTableColumn *column = [[NSTableColumn alloc] initWithIdentifier:@"Conversation"];
    column.resizingMask = NSTableColumnAutoresizingMask;
    [table addTableColumn:column];
    table.autoresizingMask = NSViewWidthSizable;
    scroll.documentView = table;
    self.table = table;

    NSTextField *empty = roamHistoryLabel(roamFont(13, NSFontWeightRegular), NSColor.secondaryLabelColor);
    empty.alignment = NSTextAlignmentCenter;
    [listArea addSubview:empty];
    self.emptyLabel = empty;

    NSBox *separator = [[NSBox alloc] init];
    separator.translatesAutoresizingMaskIntoConstraints = NO;
    separator.boxType = NSBoxSeparator;
    [body addSubview:separator];
    NSTextField *count = roamHistoryLabel(roamFont(11, NSFontWeightRegular), NSColor.secondaryLabelColor);
    [body addSubview:count];
    self.countLabel = count;
    NSButton *more = [NSButton buttonWithTitle:@"Load More" target:self action:@selector(loadMore:)];
    more.translatesAutoresizingMaskIntoConstraints = NO;
    more.bezelStyle = NSBezelStyleRounded;
    more.controlSize = NSControlSizeSmall;
    [body addSubview:more];
    self.moreButton = more;

    [NSLayoutConstraint activateConstraints:@[
        [icon.leadingAnchor constraintEqualToAnchor:body.leadingAnchor constant:16],
        [icon.topAnchor constraintEqualToAnchor:body.topAnchor constant:16],
        [icon.widthAnchor constraintEqualToConstant:19],
        [icon.heightAnchor constraintEqualToConstant:19],
        [heading.leadingAnchor constraintEqualToAnchor:icon.trailingAnchor constant:8],
        [heading.centerYAnchor constraintEqualToAnchor:icon.centerYAnchor],
        [heading.trailingAnchor constraintLessThanOrEqualToAnchor:body.trailingAnchor constant:-16],
        [search.leadingAnchor constraintEqualToAnchor:body.leadingAnchor constant:16],
        [search.trailingAnchor constraintEqualToAnchor:body.trailingAnchor constant:-16],
        [search.topAnchor constraintEqualToAnchor:icon.bottomAnchor constant:12],
        [search.heightAnchor constraintEqualToConstant:26],
        [listArea.leadingAnchor constraintEqualToAnchor:body.leadingAnchor constant:8],
        [listArea.trailingAnchor constraintEqualToAnchor:body.trailingAnchor constant:-8],
        [listArea.topAnchor constraintEqualToAnchor:search.bottomAnchor constant:10],
        [listArea.bottomAnchor constraintEqualToAnchor:separator.topAnchor constant:-8],
        [scroll.leadingAnchor constraintEqualToAnchor:listArea.leadingAnchor],
        [scroll.trailingAnchor constraintEqualToAnchor:listArea.trailingAnchor],
        [scroll.topAnchor constraintEqualToAnchor:listArea.topAnchor],
        [scroll.bottomAnchor constraintEqualToAnchor:listArea.bottomAnchor],
        [empty.centerXAnchor constraintEqualToAnchor:listArea.centerXAnchor],
        [empty.centerYAnchor constraintEqualToAnchor:listArea.centerYAnchor],
        [separator.leadingAnchor constraintEqualToAnchor:body.leadingAnchor constant:16],
        [separator.trailingAnchor constraintEqualToAnchor:body.trailingAnchor constant:-16],
        [separator.bottomAnchor constraintEqualToAnchor:body.bottomAnchor constant:-43],
        [separator.heightAnchor constraintEqualToConstant:1],
        [count.leadingAnchor constraintEqualToAnchor:body.leadingAnchor constant:20],
        [count.centerYAnchor constraintEqualToAnchor:more.centerYAnchor],
        [more.trailingAnchor constraintEqualToAnchor:body.trailingAnchor constant:-16],
        [more.bottomAnchor constraintEqualToAnchor:body.bottomAnchor constant:-10],
        [more.heightAnchor constraintEqualToConstant:24],
    ]];

    __weak typeof(self) weakSelf = self;
    search.moveToRows = ^{
        typeof(self) strongSelf = weakSelf;
        if (!strongSelf.visible.count) return;
        [strongSelf.table selectRowIndexes:[NSIndexSet indexSetWithIndex:0] byExtendingSelection:NO];
        [strongSelf.table.window makeFirstResponder:strongSelf.table];
    };
    search.dismiss = ^{ [weakSelf close]; };
    table.dismiss = ^{ [weakSelf close]; };
    table.activateRow = ^{ [weakSelf activate:nil]; };

    NSPopover *popover = [[NSPopover alloc] init];
    popover.behavior = NSPopoverBehaviorTransient;
    popover.contentViewController = controller;
    popover.contentSize = NSMakeSize(420, 438);
    self.popover = popover;
    [self refreshRows];
    [popover showRelativeToRect:anchor.bounds ofView:anchor preferredEdge:NSRectEdgeMaxY];
    [body.window makeFirstResponder:search];
}
@end
