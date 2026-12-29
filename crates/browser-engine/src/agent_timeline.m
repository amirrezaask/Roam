// Native, selectable conversation history. The caller owns the model and supplies
// raw Codex turns. Views are reconciled by item identity as deltas arrive.
#import <AppKit/AppKit.h>
#import <AVFoundation/AVFoundation.h>

static NSString *plyTLString(id value) {
    return [value isKindOfClass:NSString.class] ? value : @"";
}
static NSArray *plyTLArray(id value) {
    return [value isKindOfClass:NSArray.class] ? value : @[];
}
static NSDictionary *plyTLDict(id value) {
    return [value isKindOfClass:NSDictionary.class] ? value : @{};
}
static NSString *plyTLJSON(id value) {
    if (!value || value == NSNull.null) return @"";
    if ([value isKindOfClass:NSString.class]) return value;
    if (![NSJSONSerialization isValidJSONObject:value]) return [value description];
    NSData *data = [NSJSONSerialization dataWithJSONObject:value
        options:NSJSONWritingPrettyPrinted | NSJSONWritingSortedKeys error:nil];
    return data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : @"";
}
static NSFont *plyTLFont(BOOL mono, CGFloat size) {
    return mono ? [NSFont monospacedSystemFontOfSize:size weight:NSFontWeightRegular]
                : [NSFont systemFontOfSize:size];
}
#import "agent_media.m"
#import "agent_rich.m"
static NSAttributedString *plyTLCode(NSString *source, BOOL diff, CGFloat scale) {
    NSMutableAttributedString *out = [NSMutableAttributedString new];
    NSArray *lines = [source componentsSeparatedByString:@"\n"];
    NSDictionary *base = @{NSFontAttributeName:plyTLFont(YES, 12 * scale),
                            NSForegroundColorAttributeName:NSColor.secondaryLabelColor};
    for (NSUInteger i = 0; i < lines.count; i++) {
        NSString *line = lines[i];
        NSColor *color = NSColor.secondaryLabelColor;
        if (diff && [line hasPrefix:@"+"] && ![line hasPrefix:@"+++"])
            color = NSColor.systemGreenColor;
        if (diff && [line hasPrefix:@"-"] && ![line hasPrefix:@"---"])
            color = NSColor.systemRedColor;
        if (diff && [line hasPrefix:@"@@"]) color = NSColor.systemBlueColor;
        NSMutableDictionary *attrs = [base mutableCopy];
        attrs[NSForegroundColorAttributeName] = color;
        [out appendAttributedString:[[NSAttributedString alloc] initWithString:line attributes:attrs]];
        if (i + 1 < lines.count)
            [out appendAttributedString:[[NSAttributedString alloc] initWithString:@"\n" attributes:base]];
    }
    return out;
}

@interface PlyTLButton : NSButton
@property(nonatomic, copy) void (^invoke)(void);
@property(nonatomic) BOOL disclosure;
@property(nonatomic) BOOL expanded;
@end
@implementation PlyTLButton
- (instancetype)initWithFrame:(NSRect)frame {
    if ((self = [super initWithFrame:frame])) {
        self.bordered = NO;
        self.buttonType = NSButtonTypeMomentaryPushIn;
        self.bezelStyle = NSBezelStyleInline;
        self.font = [NSFont systemFontOfSize:12 weight:NSFontWeightMedium];
        self.contentTintColor = NSColor.secondaryLabelColor;
        self.imagePosition = NSImageLeft;
        self.alignment = NSTextAlignmentLeft;
        self.cell.lineBreakMode = NSLineBreakByTruncatingTail;
        self.target = self;
        self.action = @selector(activated:);
    }
    return self;
}
- (void)activated:(id)sender { if (self.invoke) self.invoke(); }
- (NSString *)accessibilityRole {
    if (!self.action) return NSAccessibilityStaticTextRole;
    return self.disclosure ? NSAccessibilityDisclosureTriangleRole : NSAccessibilityButtonRole;
}
- (BOOL)accessibilityExpanded { return self.expanded; }
- (BOOL)isAccessibilityExpanded { return self.expanded; }
- (id)accessibilityValue {
    return self.disclosure ? @(self.expanded) : [super accessibilityValue];
}
@end

@interface PlyTLActionButton : NSButton
@property(nonatomic,copy) void (^focused)(BOOL);
@end
@implementation PlyTLActionButton
- (BOOL)becomeFirstResponder {
    BOOL accepted=[super becomeFirstResponder];
    if (accepted && self.focused) self.focused(YES);
    return accepted;
}
- (BOOL)resignFirstResponder {
    BOOL accepted=[super resignFirstResponder];
    if (accepted && self.focused) self.focused(NO);
    return accepted;
}
@end

@interface PlyTLRow : NSView <AVSpeechSynthesizerDelegate>
@property(nonatomic,strong) AVSpeechSynthesizer *speech;
@property(nonatomic,strong) NSTextField *timeLabel;
@property(nonatomic,strong) NSArray<NSButton *> *responseButtons;
@property(nonatomic,copy) NSString *rating;
@property(nonatomic,copy) void (^branch)(NSString *);
@property(nonatomic, copy) NSDictionary *descriptor;
@property(nonatomic, strong) NSTextView *text;
@property PlyRichText *rich;
@property PlyChatMedia *media;
@property NSButton *messageCopy,*reuseButton;
@property NSTrackingArea *hoverArea;
@property(nonatomic) NSUInteger copyGeneration;
@property(nonatomic,strong) NSProgressIndicator *statusSpinner;
@property(nonatomic,strong) NSTextField *detailHeading;
@property NSRect bubble;
@property CGFloat measuredWidth, measuredHeight, naturalTextWidth;
@property(copy) void (^openURL)(NSString *);
@property(copy) void (^reuse)(NSDictionary *);
@property(nonatomic, strong) PlyTLButton *header;
@property(nonatomic, strong) NSImageView *activityIcon;
@property(nonatomic, strong) NSMutableArray<PlyTLButton *> *links;
@property(nonatomic, copy) void (^toggle)(NSString *);
@property(nonatomic, copy) void (^openThread)(NSString *);
- (void)configure:(NSDictionary *)descriptor;
- (CGFloat)placeAtWidth:(CGFloat)width;
@end
@implementation PlyTLRow
- (BOOL)isFlipped { return YES; }
- (NSTextView *)makeText {
    NSTextView *view = [[NSTextView alloc] initWithFrame:NSZeroRect];
    view.editable = NO;
    view.selectable = YES;
    view.drawsBackground = NO;
    view.richText = YES;
    view.textContainerInset = NSZeroSize;
    view.textContainer.lineFragmentPadding = 0;
    view.textContainer.widthTracksTextView = YES;
    view.textContainer.heightTracksTextView = NO;
    view.horizontallyResizable = NO;
    view.verticallyResizable = NO;
    view.linkTextAttributes = @{NSForegroundColorAttributeName:NSColor.linkColor,
                                NSUnderlineStyleAttributeName:@1};
    [self addSubview:view];
    return view;
}
- (void)updateTrackingAreas {
    [super updateTrackingAreas];
    if (_hoverArea) [self removeTrackingArea:_hoverArea];
    _hoverArea=nil;
    if (!_messageCopy) return;
    _hoverArea=[[NSTrackingArea alloc] initWithRect:NSZeroRect options:NSTrackingMouseEnteredAndExited|NSTrackingActiveInKeyWindow|NSTrackingInVisibleRect owner:self userInfo:nil];
    [self addTrackingArea:_hoverArea];
}
- (void)showActions:(BOOL)show {
    BOOL pinned=[self.descriptor[@"lastAnswer"] boolValue];
    BOOL visible=show || pinned;
    CGFloat fadeTime=self.window.visible ? plyChatMotion() * .52 : 0;
    [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
        context.duration=fadeTime;
        self.messageCopy.animator.alphaValue=visible ? 1 : 0;
        self.reuseButton.animator.alphaValue=visible ? 1 : 0;
        self.timeLabel.animator.alphaValue=visible ? 1 : 0;
        for (NSButton *button in self.responseButtons) button.animator.alphaValue=visible ? 1 : 0;
    } completionHandler:nil];
}
- (void)mouseEntered:(NSEvent *)event { [self showActions:YES]; }
- (void)mouseExited:(NSEvent *)event {
    NSPoint point=[self convertPoint:self.window.mouseLocationOutsideOfEventStream fromView:nil];
    NSView *responder=[self.window.firstResponder isKindOfClass:NSView.class] ? (NSView *)self.window.firstResponder : nil;
    if (!NSPointInRect(point,self.bounds) && !(responder.superview==self && [responder isKindOfClass:PlyTLActionButton.class]))
        [self showActions:NO];
}
- (void)showOptions:(NSButton *)sender {
    NSMenu *menu=[NSMenu new];
    menu.autoenablesItems=NO;
    NSMenuItem *branch=[menu addItemWithTitle:@"Branch in new chat" action:@selector(branchChat:) keyEquivalent:@""];
    branch.image=[NSImage imageWithSystemSymbolName:@"arrow.triangle.branch" accessibilityDescription:nil];
    branch.target=self;
    branch.enabled=[self.descriptor[@"branchable"] boolValue];
    NSMenuItem *stats=[menu addItemWithTitle:@"Hook events in this session" action:@selector(hookStats:) keyEquivalent:@""];
    stats.image=[NSImage imageWithSystemSymbolName:@"chart.bar" accessibilityDescription:nil];
    stats.target=self;
    [menu popUpMenuPositioningItem:nil atLocation:NSMakePoint(0,NSHeight(sender.bounds)) inView:sender];
}
- (void)branchChat:(id)sender {
    if (self.branch && [self.descriptor[@"branchable"] boolValue]) self.branch(self.descriptor[@"turnId"]);
}
- (void)hookStats:(id)sender {
    NSMutableArray *lines=[NSMutableArray new];
    NSDictionary *hooks=plyTLDict(self.descriptor[@"hooks"]);
    for (NSString *key in [hooks.allKeys sortedArrayUsingSelector:@selector(compare:)]) {
        NSDictionary *run=hooks[key];
        NSString *duration=[run[@"duration"] isKindOfClass:NSNumber.class] ?
            [NSString stringWithFormat:@" · %@ ms",run[@"duration"]] : @"";
        [lines addObject:[NSString stringWithFormat:@"%@ · %@%@",plyTLString(run[@"name"]),plyTLString(run[@"status"]),duration]];
    }
    NSAlert *alert=[NSAlert new];
    alert.messageText=@"Hook events in this session";
    alert.informativeText=lines.count ? [lines componentsJoinedByString:@"\n"] : @"No hook events are available here. Earlier sessions may contain additional events.";
    [alert beginSheetModalForWindow:self.window completionHandler:nil];
}
- (void)feedback:(NSButton *)sender {
    NSMenu *menu=[NSMenu new];
    [menu addItem:[NSMenuItem sectionHeaderWithTitle:@"Local feedback · not sent"]];
    for (NSString *rating in @[@"Helpful",@"Not helpful"]) {
        NSMenuItem *item=[menu addItemWithTitle:rating action:@selector(rate:) keyEquivalent:@""];
        item.target=self;
        item.state=[rating isEqual:self.rating] ? NSControlStateValueOn : NSControlStateValueOff;
    }
    [menu popUpMenuPositioningItem:nil atLocation:NSMakePoint(0,NSHeight(sender.bounds)) inView:sender];
}
- (void)rate:(NSMenuItem *)item {
    self.rating=[self.rating isEqual:item.title] ? nil : item.title;
    NSButton *button=self.responseButtons.firstObject;
    button.image=[NSImage imageWithSystemSymbolName:!self.rating ? @"hand.thumbsup" :
        ([self.rating isEqual:@"Helpful"] ? @"hand.thumbsup.fill" : @"hand.thumbsdown.fill") accessibilityDescription:@"Feedback"];
}
- (void)readAloud:(NSButton *)sender {
    if (self.speech.speaking) {
        [self.speech stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
        return;
    }
    self.speech=[AVSpeechSynthesizer new];
    self.speech.delegate=self;
    [self.speech speakUtterance:[AVSpeechUtterance speechUtteranceWithString:self.descriptor[@"body"]]];
    sender.toolTip=sender.accessibilityLabel=@"Stop reading";
    sender.image=[NSImage imageWithSystemSymbolName:@"stop.fill" accessibilityDescription:sender.toolTip];
}
- (void)speechSynthesizer:(AVSpeechSynthesizer *)speech didFinishSpeechUtterance:(AVSpeechUtterance *)utterance {
    if (speech!=self.speech || self.responseButtons.count<2) return;
    NSButton *button=self.responseButtons[1];
    button.toolTip=button.accessibilityLabel=@"Read aloud";
    button.image=[NSImage imageWithSystemSymbolName:@"speaker.wave.2" accessibilityDescription:button.toolTip];
}
- (void)speechSynthesizer:(AVSpeechSynthesizer *)speech didCancelSpeechUtterance:(AVSpeechUtterance *)utterance {
    [self speechSynthesizer:speech didFinishSpeechUtterance:utterance];
}
- (void)viewWillMoveToWindow:(NSWindow *)window {
    if (!window) [self.speech stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
    [super viewWillMoveToWindow:window];
}
- (NSButton *)actionButton:(NSString *)symbol title:(NSString *)title action:(SEL)action {
    PlyTLActionButton *b=[[PlyTLActionButton alloc] initWithFrame:NSZeroRect];
    b.image=[NSImage imageWithSystemSymbolName:symbol accessibilityDescription:title];
    b.target=self;
    b.action=action;
    __weak typeof(self) weakSelf=self;
    b.focused=^(BOOL focused) {
        PlyTLRow *row=weakSelf;
        if (!row) return;
        NSPoint point=[row convertPoint:row.window.mouseLocationOutsideOfEventStream fromView:nil];
        [row showActions:focused || NSPointInRect(point,row.bounds)];
    };
    b.bordered=NO;
    b.bezelStyle=NSBezelStyleToolbar;
    b.contentTintColor=NSColor.secondaryLabelColor;
    b.showsBorderOnlyWhileMouseInside=YES;
    b.toolTip=b.accessibilityLabel=title;
    b.hidden=NO;
    b.alphaValue=0;
    [self addSubview:b];
    return b;
}
- (void)copyMessage:(NSButton *)sender {
    [NSPasteboard.generalPasteboard clearContents];
    [NSPasteboard.generalPasteboard setString:self.descriptor[@"body"] forType:NSPasteboardTypeString];
    NSUInteger generation=++self.copyGeneration;
    sender.image=[NSImage imageWithSystemSymbolName:@"checkmark" accessibilityDescription:@"Copied"];
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW,NSEC_PER_SEC),dispatch_get_main_queue(),^{
        if (generation==self.copyGeneration && sender==self.messageCopy)
            sender.image=[NSImage imageWithSystemSymbolName:@"doc.on.doc" accessibilityDescription:@"Copy message"];
    });
}
- (void)reuseMessage:(id)sender {
    if (self.reuse) self.reuse(@{@"text":self.descriptor[@"body"] ?: @"",
                                @"attachments":self.descriptor[@"attachments"] ?: @[]});
}
- (void)configure:(NSDictionary *)descriptor {
    if ([self.descriptor isEqual:descriptor]) return;
    NSString *kind = descriptor[@"kind"], *body = plyTLString(descriptor[@"body"]);
    CGFloat scale = [descriptor[@"scale"] doubleValue] ?: 1;
    BOOL sameFooter=[self.descriptor[@"lastAnswer"] isEqual:descriptor[@"lastAnswer"]] && [self.descriptor[@"time"] isEqual:descriptor[@"time"]] &&
        [self.descriptor[@"final"] isEqual:descriptor[@"final"]];
    self.measuredWidth=0;
    self.descriptor=descriptor;
    if (_rich && sameFooter && (_messageCopy || !body.length) && [kind isEqual:@"message"]) {
        [_rich updateText:body scale:scale];
        return;
    }
    // Completion changes the footer. Preserve the selected text, code expansion
    // and keyboard focus inside the answer while replacing only its actions.
    PlyRichText *answer=[kind isEqual:@"message"] ? _rich : nil;
    [_statusSpinner stopAnimation:nil];
    for (NSView *child in self.subviews) if (child!=answer) [child removeFromSuperview];
    _timeLabel=nil; _responseButtons=nil;
    _rich=nil; _media=nil; _messageCopy=nil; _reuseButton=nil; _statusSpinner=nil; _detailHeading=nil;
    self.text = nil; self.header = nil; self.activityIcon = nil; self.links = [NSMutableArray new];
    if ([kind isEqual:@"message"] || [kind isEqual:@"user"] || [kind isEqual:@"generated"]) {
        if ([kind isEqual:@"message"]) {
            _rich=answer ?: [[PlyRichText alloc] initWithFrame:NSZeroRect];
            _rich.openURL=self.openURL;
            if (!answer) [self addSubview:_rich];
            [_rich updateText:body scale:scale];
        } else {
            if ([descriptor[@"attachments"] count]) {
                _media=[[PlyChatMedia alloc] initWithFrame:NSZeroRect];
                [self addSubview:_media];
                [_media configure:descriptor[@"attachments"]];
            }
            _naturalTextWidth=0;
            if (body.length) {
                _text=[self makeText];
                NSMutableParagraphStyle *style=[NSMutableParagraphStyle new];
                style.minimumLineHeight=style.maximumLineHeight=round(plyChatLine*scale);
                style.lineBreakMode=NSLineBreakByWordWrapping;
                NSColor *ink=[NSColor colorWithName:nil dynamicProvider:^NSColor *(NSAppearance *appearance) {
                    return [[appearance bestMatchFromAppearancesWithNames:@[NSAppearanceNameAqua,NSAppearanceNameDarkAqua]] isEqual:NSAppearanceNameDarkAqua]
                        ? [NSColor colorWithSRGBRed:.86 green:.92 blue:1 alpha:1]
                        : [NSColor colorWithSRGBRed:.05 green:.16 blue:.30 alpha:1];
                }];
                NSString *formatted=[body stringByReplacingOccurrencesOfString:@"(?m)^[-*] " withString:@"  •  " options:NSRegularExpressionSearch range:NSMakeRange(0,body.length)];
                [_text.textStorage setAttributedString:[[NSAttributedString alloc]initWithString:formatted attributes:@{
                    NSFontAttributeName:plyTLFont(NO,plyChatFont*scale),NSForegroundColorAttributeName:ink,NSParagraphStyleAttributeName:style,NSBaselineOffsetAttributeName:@(2*scale)}]];
                _naturalTextWidth=ceil(_text.textStorage.size.width)+2;
            }
        }
        if(body.length) {
            _messageCopy=[self actionButton:@"doc.on.doc" title:@"Copy message" action:@selector(copyMessage:)];
            if (!_rich) _reuseButton=[self actionButton:@"pencil" title:@"Edit message in composer" action:@selector(reuseMessage:)];
            if ([descriptor[@"final"] boolValue]) {
                _responseButtons=@[[self actionButton:@"hand.thumbsup" title:@"Feedback" action:@selector(feedback:)],
                    [self actionButton:@"speaker.wave.2" title:@"Read aloud" action:@selector(readAloud:)],
                    [self actionButton:@"ellipsis" title:@"More actions" action:@selector(showOptions:)]];
            }
            if ([descriptor[@"time"] doubleValue]>0) {
                NSDate *date=[NSDate dateWithTimeIntervalSince1970:[descriptor[@"time"] doubleValue]];
                _timeLabel=[NSTextField labelWithString:[NSDateFormatter localizedStringFromDate:date dateStyle:NSDateFormatterNoStyle timeStyle:NSDateFormatterShortStyle]];
                _timeLabel.font=[NSFont systemFontOfSize:12*scale];
                _timeLabel.textColor=NSColor.secondaryLabelColor;
                [self addSubview:_timeLabel];
            }
            [self showActions:NO];
        }
        self.needsDisplay=YES;
        return;
    }
    if ([kind isEqual:@"pending"]) {
        NSString *state=plyTLString(descriptor[@"state"]);
        if ([state isEqual:@"working"] && plyChatMotion()>0) {
            _statusSpinner=[[NSProgressIndicator alloc] initWithFrame:NSZeroRect];
            _statusSpinner.style=NSProgressIndicatorStyleSpinning;
            _statusSpinner.controlSize=NSControlSizeSmall;
            _statusSpinner.indeterminate=YES;
            _statusSpinner.accessibilityElement=NO;
            [self addSubview:_statusSpinner];
            [_statusSpinner startAnimation:nil];
        } else {
            NSString *symbol=@{@"working":@"circle.dotted",@"queued":@"clock",@"blocked":@"exclamationmark.circle",@"failed":@"xmark.circle"}[state] ?: @"circle";
            self.activityIcon=[NSImageView imageViewWithImage:[NSImage imageWithSystemSymbolName:symbol accessibilityDescription:nil]];
            self.activityIcon.contentTintColor=[state isEqual:@"failed"] ? NSColor.systemRedColor :
                [state isEqual:@"blocked"] ? NSColor.systemOrangeColor : NSColor.secondaryLabelColor;
            self.activityIcon.accessibilityElement=NO;
            [self addSubview:self.activityIcon];
        }
        PlyTLButton *label=[[PlyTLButton alloc] initWithFrame:NSZeroRect];
        label.title=plyTLString(descriptor[@"title"]);
        label.font=[NSFont systemFontOfSize:13*scale];
        label.image=nil;
        label.action=NULL;
        label.accessibilityRole=NSAccessibilityStaticTextRole;
        label.accessibilityLabel=[@"Agent status, " stringByAppendingString:label.title];
        [(NSButtonCell *)label.cell setHighlightsBy:NSNoCellMask];
        self.header=label;
        [self addSubview:label];
        return;
    }
    if ([kind isEqual:@"fold"] || [kind isEqual:@"diff"] || [kind isEqual:@"agent"] || [kind isEqual:@"action"]) {
        PlyTLButton *button = [[PlyTLButton alloc] initWithFrame:NSZeroRect];
        button.title = plyTLString(descriptor[@"title"]);
        button.font = [NSFont systemFontOfSize:13 * scale];
        button.contentTintColor=NSColor.secondaryLabelColor;
        NSString *symbol = [descriptor[@"expanded"] boolValue] ? @"chevron.down" : @"chevron.right";
        button.image = [NSImage imageWithSystemSymbolName:symbol accessibilityDescription:nil];
        button.image = [button.image imageWithSymbolConfiguration:
            [NSImageSymbolConfiguration configurationWithPointSize:11*scale weight:NSFontWeightRegular]];
        button.imagePosition = NSImageRight;
        if (descriptor[@"symbol"]) {
            self.activityIcon = [NSImageView imageViewWithImage:[NSImage imageWithSystemSymbolName:descriptor[@"symbol"] accessibilityDescription:nil]];
            self.activityIcon.contentTintColor = NSColor.secondaryLabelColor;
            self.activityIcon.imageScaling = NSImageScaleProportionallyUpOrDown;
            self.activityIcon.accessibilityElement=NO;
            [self addSubview:self.activityIcon];
        }
        button.attributedTitle=[[NSAttributedString alloc] initWithString:[button.title stringByAppendingString:@"  "] attributes:@{NSFontAttributeName:button.font,NSForegroundColorAttributeName:NSColor.secondaryLabelColor}];
        button.toolTip = [descriptor[@"expanded"] boolValue] ? @"Collapse details" : @"Expand details";
        button.disclosure=YES;
        button.expanded=[descriptor[@"expanded"] boolValue];
        button.accessibilityLabel=plyTLString(descriptor[@"fullTitle"]).length ? descriptor[@"fullTitle"] : button.title;
        if ([descriptor[@"fullTitle"] length]) button.toolTip=descriptor[@"fullTitle"];
        NSString *key = descriptor[@"id"];
        __weak typeof(self) weakSelf = self;
        button.invoke = ^{ if (weakSelf.toggle) weakSelf.toggle(key); };
        if([kind isEqual:@"pending"] || [descriptor[@"leaf"] boolValue]) {
            button.image=nil;
            button.invoke=nil;
            button.action=NULL;
            button.toolTip=nil;
            button.accessibilityRole=NSAccessibilityStaticTextRole;
            button.disclosure=NO;
            [(NSButtonCell *)button.cell setHighlightsBy:NSNoCellMask];
        }
        self.header = button;
        [self addSubview:button];
    }
    NSString *heading=plyTLString(descriptor[@"detailHeading"]);
    if (heading.length) {
        _detailHeading=[NSTextField wrappingLabelWithString:heading];
        _detailHeading.font=plyTLFont(NO,13*scale);
        _detailHeading.textColor=NSColor.secondaryLabelColor;
        [self addSubview:_detailHeading];
    }
    if (body.length) {
        self.text = [self makeText];
        BOOL prose=[descriptor[@"prose"] boolValue];
        NSAttributedString *content=prose ? [[NSAttributedString alloc] initWithString:body attributes:@{
            NSFontAttributeName:plyTLFont(NO,plyChatFont*scale), NSForegroundColorAttributeName:NSColor.secondaryLabelColor
        }] : plyTLCode(body,[kind isEqual:@"diff"],scale);
        [self.text.textStorage setAttributedString:content];
    }
    if ([kind isEqual:@"agent"]) {
        for (NSDictionary *agent in plyTLArray(descriptor[@"agents"])) {
            NSString *tid = plyTLString(agent[@"id"]);
            if (!tid.length) continue;
            PlyTLButton *link = [[PlyTLButton alloc] initWithFrame:NSZeroRect];
            NSString *status = plyTLString(agent[@"status"]);
            link.title = status.length ? [NSString stringWithFormat:@"Open thread · %@", status] : @"Open thread";
            link.font = [NSFont systemFontOfSize:12 * scale weight:NSFontWeightMedium];
            link.toolTip = tid;
            link.contentTintColor = NSColor.linkColor;
            link.image = [NSImage imageWithSystemSymbolName:@"arrow.up.right.square" accessibilityDescription:nil];
            link.imagePosition = NSImageLeft;
            __weak typeof(self) weakSelf = self;
            link.invoke = ^{ if (weakSelf.openThread) weakSelf.openThread(tid); };
            [self.links addObject:link];
            [self addSubview:link];
        }
    }
    [self setNeedsDisplay:YES];
}
- (CGFloat)bubbleWidth:(CGFloat)available {
    CGFloat scale=[self.descriptor[@"scale"] doubleValue];
    CGFloat cap=available<510?available*.89:available*.70;
    CGFloat measured=_naturalTextWidth+28*scale;
    return MIN(cap,MAX(measured,_media?MIN(420,cap):0));
}
- (CGFloat)placeAtWidth:(CGFloat)width {
    if (_measuredWidth==width && _measuredHeight>0) return _measuredHeight;
    NSString *kind = self.descriptor[@"kind"];
    CGFloat scale = [self.descriptor[@"scale"] doubleValue] ?: 1;
    BOOL user=[kind isEqual:@"user"];
    CGFloat y=0;
    if (_media) {
        CGFloat mediaWidth=user?width:MIN(164,width);
        CGFloat h=[_media heightForWidth:mediaWidth];
        _media.frame=NSMakeRect(0,0,mediaWidth,h);
        y=h+(h && _text?8:0);
    }
    if (_rich) {
        CGFloat h=[_rich heightForWidth:width];
        _rich.frame=NSMakeRect(0,0,width,h);
        y=h;
    }
    if (self.header) {
        CGFloat headerHeight = MAX(26, ceil(28 * scale));
        CGFloat indent = [self.descriptor[@"nested"] boolValue] ? 30*scale : 0;
        if ([kind isEqual:@"pending"]) {
            _statusSpinner.frame=NSMakeRect(0,5*scale,16*scale,16*scale);
            self.activityIcon.frame=NSMakeRect(0,5*scale,16*scale,16*scale);
            indent=23*scale;
        } else if (self.activityIcon) {
            headerHeight = ceil(32 * scale);
            self.activityIcon.frame = NSMakeRect(indent,8*scale,16*scale,16*scale);
            indent += 24*scale;
        }
        self.header.frame = NSMakeRect(indent,0,MAX(0,MIN(width-indent,ceil(self.header.fittingSize.width)+8)),headerHeight);
        y = headerHeight + 1;
    }
    if (_detailHeading) {
        CGFloat inset=[self.descriptor[@"nested"] boolValue] ? 49*scale : 10;
        CGFloat w=MAX(1,width-inset-10);
        CGFloat h=ceil([_detailHeading.cell cellSizeForBounds:NSMakeRect(0,0,w,10000)].height);
        _detailHeading.frame=NSMakeRect(inset,y+3,w,h);
        y+=h+7;
    }
    if (self.text) {
        CGFloat pad=user?MIN(width*.32,14*scale):10;
        CGFloat vertical=user?round(8*scale):8;
        CGFloat inset=[self.descriptor[@"nested"] boolValue] ? 49*scale : 0;
        CGFloat w=MAX(1,width-pad*2-inset);
        if (user) w=MIN(w,_naturalTextWidth);
        CGFloat x=user?width-pad-w:pad+inset;
        self.text.frame = NSMakeRect(x, y+vertical, w, 1);
        NSLayoutManager *manager = self.text.layoutManager;
        [manager ensureLayoutForTextContainer:self.text.textContainer];
        CGFloat h = ceil(NSMaxY([manager usedRectForTextContainer:self.text.textContainer]));
        self.text.frame = NSMakeRect(x,y+vertical,w,MAX(1,h));
        _bubble=NSMakeRect(x-pad,y,w+2*pad,h+2*vertical);
        y=NSMaxY(_bubble);
    }
    if (_messageCopy) {
        if (_rich) y+=4;
        CGFloat step=MIN(29,width/(user?2:1+_responseButtons.count));
        _messageCopy.frame=NSMakeRect(user?width-2*step:0,y,step,28);
        _reuseButton.frame=NSMakeRect(width-step,y,step,28);
        for (NSUInteger i=0;i<_responseButtons.count;i++)
            _responseButtons[i].frame=NSMakeRect((1+i)*step,y,step,28);
        CGFloat used=(user?2:1+_responseButtons.count)*step;
        CGFloat tw=_timeLabel.fittingSize.width;
        _timeLabel.frame=NSMakeRect(user?MAX(0,width-used-tw-4):used+4,y+4,width>=used+tw+4?tw:0,21);
        y+=28;
    }
    for (PlyTLButton *link in self.links) {
        CGFloat h = MAX(24, ceil(22 * scale));
        link.frame = NSMakeRect(12, y, MAX(20, width - 12), h);
        y += h;
    }
    _measuredWidth=width;
    _measuredHeight=MAX(y,1);
    return _measuredHeight;
}
- (void)drawRect:(NSRect)dirty {
    if ([self.descriptor[@"kind"] isEqual:@"user"]) {
        if (!self.text) return;
        BOOL dark=[[self.effectiveAppearance bestMatchFromAppearancesWithNames:@[NSAppearanceNameAqua,NSAppearanceNameDarkAqua]] isEqual:NSAppearanceNameDarkAqua];
        NSColor *bubble=dark?[NSColor colorWithSRGBRed:.10 green:.21 blue:.39 alpha:1]:[NSColor colorWithSRGBRed:.905 green:.949 blue:.992 alpha:1];
        [bubble setFill];
        CGFloat radius=MIN(18,NSHeight(_bubble)/2);
        [[NSBezierPath bezierPathWithRoundedRect:_bubble xRadius:radius yRadius:radius] fill];
    } else if ([self.descriptor[@"nested"] boolValue]) {
        [NSColor.separatorColor setFill];
        NSRectFill(NSMakeRect(round(9*[self.descriptor[@"scale"] doubleValue]),0,1,NSHeight(self.bounds)));
    } else if ([self.descriptor[@"kind"] isEqual:@"diff"]) {
        [NSColor.separatorColor setStroke];
        NSBezierPath *line = [NSBezierPath bezierPath];
        [line moveToPoint:NSMakePoint(0, .5)];
        [line lineToPoint:NSMakePoint(self.bounds.size.width, .5)];
        [line stroke];
    }
}
@end

@interface PlyTLDocument : NSView
@end
@implementation PlyTLDocument
- (BOOL)isFlipped { return YES; }
@end

static NSString *plyTLShortPath(NSString *path, NSString *cwd) {
    if (!path.length) return @"";
    if (cwd.length && [path hasPrefix:[cwd stringByAppendingString:@"/"]])
        return [path substringFromIndex:cwd.length + 1];
    return path;
}
// Separate the quoted path references emitted by Session::turn from ordinary prose.
static NSString *plyTLInput(NSArray *content, NSMutableArray *attachments) {
    NSMutableArray *parts = [NSMutableArray new];
    for (NSDictionary *entry in content) {
        if (![entry isKindOfClass:NSDictionary.class]) continue;
        NSString *type = plyTLString(entry[@"type"]);
        if ([type isEqual:@"text"]) {
            NSMutableArray *lines=[[plyTLString(entry[@"text"]) componentsSeparatedByString:@"\n"] mutableCopy];
            NSUInteger referenceIndex=attachments.count;
            while ([lines.lastObject hasPrefix:@"Referenced path: "]) {
                NSString *encoded=[lines.lastObject substringFromIndex:@"Referenced path: ".length];
                NSString *path=plyTLString([NSJSONSerialization JSONObjectWithData:[encoded dataUsingEncoding:NSUTF8StringEncoding] options:NSJSONReadingFragmentsAllowed error:nil]);
                if (!path.isAbsolutePath) break;
                [attachments insertObject:@{@"type":@"file",@"path":path} atIndex:referenceIndex];
                [lines removeLastObject];
            }
            [parts addObject:[lines componentsJoinedByString:@"\n"]];
        } else if ([type isEqual:@"skill"] || [type isEqual:@"mention"]) {
            NSString *token=[([type isEqual:@"skill"]?@"$":@"@") stringByAppendingString:plyTLString(entry[@"name"])];
            if (![[parts componentsJoinedByString:@" "] containsString:token]) [parts addObject:token];
        } else [attachments addObject:entry];
    }
    return [parts componentsJoinedByString:@"\n"];
}
static NSString *plyTLActionTitle(NSDictionary *item, NSString *cwd) {
    NSString *type = plyTLString(item[@"type"]);
    BOOL live = [item[@"status"] isEqual:@"inProgress"];
    if ([type isEqual:@"commandExecution"]) {
        NSString *command = plyTLString(item[@"command"]);
        for (NSString *prefix in @[@"/bin/zsh -lc '",@"/bin/bash -lc '",@"/bin/sh -c '", @"zsh -lc '", @"bash -lc '"]) {
            if (command.length > prefix.length && [command hasPrefix:prefix] && [command hasSuffix:@"'"]) {
                command = [command substringWithRange:NSMakeRange(prefix.length,command.length-prefix.length-1)];
                break;
            }
        }
        return [(live ? @"Running " : @"Ran ") stringByAppendingString:command];
    }
    if ([type isEqual:@"mcpToolCall"] || [type isEqual:@"dynamicToolCall"]) {
        NSString *title = plyTLString(item[@"title"]);
        if (!title.length) title = plyTLString(plyTLDict(item[@"arguments"])[@"title"]);
        if (title.length) return title;
        NSString *server = plyTLString(item[@"server"]), *tool = plyTLString(item[@"tool"]);
        if (!tool.length) tool=@"Tool";
        return server.length ? [NSString stringWithFormat:@"%@ · %@", server, tool] : tool;
    }
    if ([type isEqual:@"webSearch"]) return [(live ? @"Searching the web for " : @"Searched the web for ") stringByAppendingString:plyTLString(item[@"query"])];
    if ([type isEqual:@"imageView"]) return [@"View  " stringByAppendingString:plyTLShortPath(plyTLString(item[@"path"]), cwd)];
    if ([type isEqual:@"imageGeneration"]) return @"Generate image";
    if ([type isEqual:@"sleep"]) return @"Wait";
    if ([type isEqual:@"reasoning"]) {
        NSString *summary = [plyTLArray(item[@"summary"]) componentsJoinedByString:@"\n"];
        return [[summary stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet]
            stringByReplacingOccurrencesOfString:@"**" withString:@""];
    }
    if ([type isEqual:@"plan"]) return @"Plan";
    if ([type isEqual:@"contextCompaction"]) return @"Compact conversation";
    if ([type isEqual:@"enteredReviewMode"] || [type isEqual:@"exitedReviewMode"]) return @"Review";
    return type.length ? type : @"Activity";
}
static NSString *plyTLActionBody(NSDictionary *item) {
    NSString *type = plyTLString(item[@"type"]);
    if ([type isEqual:@"commandExecution"]) {
        NSMutableArray *parts = [NSMutableArray new];
        NSString *command = plyTLString(item[@"command"]);
        if (command.length) [parts addObject:[@"$ " stringByAppendingString:command]];
        NSString *output = plyTLString(item[@"aggregatedOutput"]);
        if (output.length) [parts addObject:[@"Output\n" stringByAppendingString:output]];
        return [parts componentsJoinedByString:@"\n"];
    }
    if ([type isEqual:@"reasoning"]) return [plyTLArray(item[@"summary"]) componentsJoinedByString:@"\n"];
    if ([type isEqual:@"plan"]) return plyTLString(item[@"text"]);
    if ([type isEqual:@"functionCallOutput"]) return plyTLJSON(item[@"output"]);
    if ([type isEqual:@"mcpToolCall"] || [type isEqual:@"dynamicToolCall"]) {
        NSMutableArray *parts = [NSMutableArray new];
        for (NSString *key in @[@"arguments", @"progress", @"result", @"contentItems", @"error"]) {
            NSString *value = plyTLJSON(item[key]);
            if (value.length) [parts addObject:[NSString stringWithFormat:@"%@\n%@", key.capitalizedString, value]];
        }
        return [parts componentsJoinedByString:@"\n\n"];
    }
    return plyTLString(item[@"text"]);
}
static NSString *plyTLStatusTitle(NSString *status) {
    NSDictionary *names=@{@"inProgress":@"In progress",@"completed":@"Completed",
        @"failed":@"Failed",@"declined":@"Declined",@"interrupted":@"Interrupted"};
    return names[status] ?: status;
}
static NSString *plyTLDetailHeading(NSDictionary *item) {
    NSMutableArray *parts=[NSMutableArray new];
    NSString *status=plyTLStatusTitle(plyTLString(item[@"status"]));
    if (status.length) [parts addObject:[NSString stringWithFormat:@"Status: %@",status]];
    if ([item[@"exitCode"] isKindOfClass:NSNumber.class])
        [parts addObject:[NSString stringWithFormat:@"Exit code: %@",item[@"exitCode"]]];
    return [parts componentsJoinedByString:@" · "];
}
static NSString *plyTLDiffTitle(NSString *path, NSString *diff) {
    NSInteger added = 0, removed = 0;
    for (NSString *line in [diff componentsSeparatedByString:@"\n"]) {
        if ([line hasPrefix:@"+"] && ![line hasPrefix:@"+++"]) added++;
        if ([line hasPrefix:@"-"] && ![line hasPrefix:@"---"]) removed++;
    }
    return [NSString stringWithFormat:@"%@   +%ld −%ld", path.length ? path : @"Changes", (long)added, (long)removed];
}

// The rail is an index of user messages. Native buttons give each tick a
// keyboard-accessible destination and a tooltip without obscuring the text.
@interface PlyChatTick : NSButton
@property BOOL hovered;
@property NSTrackingArea *tracking;
@end
@implementation PlyChatTick
- (void)updateTrackingAreas {
    [super updateTrackingAreas];
    if (_tracking) [self removeTrackingArea:_tracking];
    _tracking=[[NSTrackingArea alloc]initWithRect:NSZeroRect options:NSTrackingInVisibleRect|NSTrackingActiveInKeyWindow|NSTrackingMouseEnteredAndExited owner:self userInfo:nil];
    [self addTrackingArea:_tracking];
}
- (void)mouseEntered:(NSEvent *)event {self.hovered=YES;self.needsDisplay=YES;}
- (void)mouseExited:(NSEvent *)event {self.hovered=NO;self.needsDisplay=YES;}
- (void)drawRect:(NSRect)dirty {
    CGFloat width=self.hovered?14:8;
    [(self.hovered?NSColor.labelColor:self.state?NSColor.secondaryLabelColor:NSColor.tertiaryLabelColor) setFill];
    [[NSBezierPath bezierPathWithRoundedRect:NSMakeRect(floor((NSWidth(self.bounds)-width)/2),floor(NSMidY(self.bounds)-1.5),width,3) xRadius:1 yRadius:1] fill];
}
@end

@interface PlyAgentTimeline : NSView
@property CGFloat bottomOverlap;
+ (BOOL)exerciseFollow;
+ (BOOL)exerciseHistory;
@property(nonatomic, copy) void (^submit)(NSDictionary *event);
- (void)apply:(NSDictionary *)model;
@end

@implementation PlyAgentTimeline {
    NSMutableArray<PlyChatTick *> *_ticks;
    NSMutableArray<PlyTLRow *> *_prompts;
    NSScrollView *_scroll;
    PlyTLDocument *_document;
    PlyTLButton *_latest;
    NSTextField *_emptyTitle;
    NSTextField *_emptyDetail;
    NSImageView *_emptyIcon;
    NSMutableDictionary<NSString *, PlyTLRow *> *_rows;
    NSMutableDictionary<NSString *, NSNumber *> *_expanded;
    NSArray<NSString *> *_order;
    NSDictionary *_model;
    BOOL _following, _layingOut, _scrolling;
    CADisplayLink *_jumpLink;
    NSString *_jumpKey;
    CGFloat _jumpStart;
    CFTimeInterval _jumpTime, _jumpDuration;
}
+ (BOOL)exerciseHistory {
    PlyAgentTimeline *view=[[self alloc] initWithFrame:NSMakeRect(0,0,760,560)];
    [view resizeSubviewsWithOldSize:NSZeroSize];
    NSMutableArray *turns=[NSMutableArray new];
    for (NSUInteger i=0;i<100;i++) {
        [turns addObject:@{@"id":@(i).stringValue,@"status":@"completed",@"items":@[
            @{@"id":@"q",@"type":@"userMessage",@"content":@[@{@"type":@"text",@"text":@"Check the workspace build."}]},
            @{@"id":@"a",@"type":@"agentMessage",@"text":@"The **workspace** builds successfully."}
        ]}];
    }
    NSMutableDictionary *model=[@{@"key":@"history",@"running":@YES} mutableCopy];
    NSMutableString *body=[NSMutableString stringWithString:@"Selected text"];
    NSMutableArray<NSNumber *> *samples=[NSMutableArray array];
    PlyRichText *answer=nil;
    NSTextView *text=nil;
    for (NSUInteger i=0;i<=21;i++) {
        @autoreleasepool {
            BOOL done=i==21;
            [body appendString:@" more"];
            NSDictionary *last=@{@"id":@"live",@"status":done?@"completed":@"inProgress",@"items":@[
                @{@"id":@"response",@"type":@"agentMessage",@"text":body.copy}
            ]};
            model[@"turns"]=[turns arrayByAddingObject:last];
            model[@"running"]=@(!done);
            CFTimeInterval start=CACurrentMediaTime();
            [view apply:model];
            if (i && !done) [samples addObject:@((CACurrentMediaTime()-start)*1000)];
            PlyTLRow *row=view->_rows[@"message:live/response"];
            if (!i) {
                answer=row.rich;
                text=(NSTextView *)answer.subviews.firstObject;
                text.selectedRange=NSMakeRange(0,8);
                [view scrollToY:400];
                [view clipChanged:nil];
            } else if (row.rich!=answer || !NSEqualRanges(text.selectedRange,NSMakeRange(0,8)) ||
                       NSMinY(view->_scroll.contentView.bounds)!=400) return NO;
            if (done && row.responseButtons.count!=3) return NO;
        }
    }
    view->_jumpStart=400;
    [view advanceJump:.5];
    if (NSMinY(view->_scroll.contentView.bounds)<=400 || view->_following) return NO;
    [view advanceJump:1];
    if (!view->_following || !view->_latest.hidden) return NO;
    [view navigateToPrompt:@"message:0/q"];
    if (view->_following || NSMinY(view->_scroll.contentView.bounds)>3) return NO;
    [samples sortUsingSelector:@selector(compare:)];
    fprintf(stderr,"M11 100-turn native append median %.3f ms p95 %.3f ms\n",samples[10].doubleValue,samples[18].doubleValue);
    return YES;
}
// Isolated M11 fixture: a send resumes following, subsequent reading pauses it.
+ (BOOL)exerciseFollow {
    PlyAgentTimeline *view=[[self alloc] initWithFrame:NSMakeRect(0,0,420,210)];
    [view resizeSubviewsWithOldSize:NSZeroSize];
    NSString *longText=[@"One paragraph.\n" stringByPaddingToLength:800 withString:@"Another paragraph.\n" startingAtIndex:0];
    NSMutableDictionary *model=[@{@"key":@"fixture",@"submission":@0,@"running":@NO,
        @"turns":@[@{@"id":@"old",@"status":@"completed",@"items":@[@{@"type":@"agentMessage",@"id":@"a",@"text":longText}]}]} mutableCopy];
    [view apply:model];
    [view scrollToY:0];
    [view clipChanged:nil];
    if(view->_following)return NO;
    model[@"submission"]=@1;
    model[@"preview"]=@{@"text":@"New question"};
    model[@"running"]=@YES;
    [view apply:model];
    if(!view->_following || !view->_rows[@"sending"] || !view->_latest.hidden)return NO;
    [view scrollToY:0];
    [view clipChanged:nil];
    model[@"preview"]=NSNull.null;
    [view apply:model];
    return !view->_following && !view->_rows[@"sending"] && NSMinY(view->_scroll.contentView.bounds)==0;
}
- (BOOL)isFlipped { return YES; }
- (instancetype)initWithFrame:(NSRect)frame {
    if (!(self = [super initWithFrame:frame])) return nil;
    self.clipsToBounds=YES;
    _ticks=[NSMutableArray new];
    _prompts=[NSMutableArray new];
    _rows = [NSMutableDictionary new];
    _expanded = [NSMutableDictionary new];
    _order = @[];
    _following = YES;
    _scroll = [[NSScrollView alloc] initWithFrame:NSZeroRect];
    _scroll.drawsBackground = NO;
    _scroll.borderType = NSNoBorder;
    _scroll.hasVerticalScroller = YES;
    _scroll.autohidesScrollers = YES;
    _scroll.scrollerStyle = NSScrollerStyleOverlay;
    _scroll.horizontalScrollElasticity = NSScrollElasticityNone;
    _scroll.contentView.postsBoundsChangedNotifications = YES;
    _document = [[PlyTLDocument alloc] initWithFrame:NSZeroRect];
    _scroll.documentView = _document;
    [self addSubview:_scroll];
    [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(clipChanged:)
        name:NSViewBoundsDidChangeNotification object:_scroll.contentView];
    _latest = [[PlyTLButton alloc] initWithFrame:NSZeroRect];
    [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(richChanged:) name:PlyRichTextDidChangeHeight object:nil];
    _latest.title = @"";
    _latest.accessibilityLabel=_latest.toolTip=@"Jump to latest";
    _latest.image = [NSImage imageWithSystemSymbolName:@"arrow.down" accessibilityDescription:nil];
    _latest.imagePosition = NSImageOnly;
    _latest.bezelStyle = NSBezelStyleCircular;
    _latest.bordered = YES;
    _latest.hidden = YES;
    __weak typeof(self) weakSelf = self;
    _latest.invoke = ^{ [weakSelf navigateToPrompt:nil]; };
    [self addSubview:_latest];
    _emptyIcon = [NSImageView new];
    _emptyIcon.image = [NSImage imageWithSystemSymbolName:@"sparkle" accessibilityDescription:nil];
    _emptyIcon.symbolConfiguration = [NSImageSymbolConfiguration configurationWithPointSize:26 weight:NSFontWeightRegular];
    _emptyIcon.contentTintColor = NSColor.tertiaryLabelColor;
    [self addSubview:_emptyIcon];
    _emptyTitle = [NSTextField labelWithString:@"What should we work on?"];
    _emptyTitle.font = [NSFont systemFontOfSize:17 weight:NSFontWeightSemibold];
    _emptyTitle.alignment = NSTextAlignmentCenter;
    [self addSubview:_emptyTitle];
    _emptyDetail = [NSTextField wrappingLabelWithString:@""];
    _emptyDetail.font = [NSFont systemFontOfSize:13];
    _emptyDetail.textColor = NSColor.secondaryLabelColor;
    _emptyDetail.alignment = NSTextAlignmentCenter;
    [self addSubview:_emptyDetail];
    [self resizeSubviewsWithOldSize:NSZeroSize];
    return self;
}
- (instancetype)initWithCoder:(NSCoder *)coder {
    if (!(self = [super initWithCoder:coder])) return nil;
    return self;
}
- (void)dealloc { [NSNotificationCenter.defaultCenter removeObserver:self]; }
- (void)cancelJump {
    [_jumpLink invalidate];
    _jumpLink=nil;
    _jumpKey=nil;
}
- (void)viewWillMoveToWindow:(NSWindow *)window {
    if (window!=self.window) [self cancelJump];
    [super viewWillMoveToWindow:window];
}
- (void)advanceJump:(CFTimeInterval)progress {
    CGFloat end=MAX(0, NSHeight(_document.bounds)-NSHeight(_scroll.contentView.bounds));
    // Resolve the destination again as text streams or wraps during navigation.
    PlyTLRow *row=_jumpKey ? _rows[_jumpKey] : nil;
    if (_jumpKey && !row) { [self cancelJump]; return; }
    CGFloat goal=row ? MIN(end,MAX(0,NSMinY(row.frame)-14)) : end;
    CGFloat remaining=1-MIN(1,MAX(0,progress));
    [self scrollToY:goal+(_jumpStart-goal)*remaining*remaining*remaining];
    _following=remaining==0 && goal==end;
    _latest.hidden=_following || !row;
    if (!remaining) [self cancelJump];
    [self positionTicks];
}
- (void)jumpFrame:(CADisplayLink *)link {
    if (_jumpLink!=link) return;
    CGFloat progress=(link.targetTimestamp-_jumpTime)/_jumpDuration;
    [self advanceJump:plyChatMotion()>0 && self.window.visible ? progress : 1];
}
- (void)navigateToPrompt:(NSString *)key {
    [self cancelJump];
    _jumpKey=key;
    _jumpStart=NSMinY(_scroll.contentView.bounds);
    _jumpTime=CACurrentMediaTime();
    _jumpDuration=plyChatMotion();
    if (!_jumpDuration || !self.window.visible) { [self advanceJump:1]; return; }
    _following=NO;
    _jumpLink=[self displayLinkWithTarget:self selector:@selector(jumpFrame:)];
    [_jumpLink addToRunLoop:NSRunLoop.mainRunLoop forMode:NSRunLoopCommonModes];
}
- (void)jump:(PlyChatTick *)sender {
    if (sender.tag<0 || (NSUInteger)sender.tag>=_prompts.count) return;
    [self navigateToPrompt:_prompts[sender.tag].descriptor[@"id"]];
}
- (void)positionTicks {
    CGFloat h=MAX(0,NSHeight(self.bounds)-self.bottomOverlap),w=NSWidth(self.bounds);
    NSUInteger capacity=h>40 && w>=600 && _prompts.count>1 ? (NSUInteger)((h-40)/14) : 0;
    NSUInteger count=MIN(capacity,_prompts.count);
    NSUInteger current=0;
    CGFloat top=NSMinY(_scroll.contentView.bounds)+18;
    while (current+1<_prompts.count && NSMinY(_prompts[current+1].frame)<=top) current++;
    if (_following && _prompts.count) current=_prompts.count-1;
    NSUInteger start=MIN(_prompts.count-count,current>count/2?current-count/2:0);
    while(_ticks.count>count) {[_ticks.lastObject removeFromSuperview];[_ticks removeLastObject];}
    for (NSUInteger i=0;i<count;i++) {
        if(i==_ticks.count) {
            PlyChatTick *tick=[[PlyChatTick alloc]initWithFrame:NSZeroRect];
            tick.bordered=NO;
            tick.title=@"";
            tick.target=self;
            tick.action=@selector(jump:);
            [self addSubview:tick];
            [_ticks addObject:tick];
        }
        PlyChatTick *tick=_ticks[i];
        CGFloat left=MAX(0,MIN(10,floor((w-plyChatColumn(w))/2)-19));
        NSRect frame=NSMakeRect(left,round((h-count*14)/2)+i*14,MIN(19,floor((w-plyChatColumn(w))/2)),14);
        if (!NSEqualRects(tick.frame,frame)) tick.frame=frame;
        tick.tag=start+i;
        if (tick.state!=(tick.tag==(NSInteger)current)) tick.state=tick.tag==(NSInteger)current;
        NSString *body=_prompts[start+i].descriptor[@"body"];
        if(body.length>120)body=[body substringWithRange:[body rangeOfComposedCharacterSequencesForRange:NSMakeRange(0,120)]];
        NSString *label=body.length?body:@"Attachment";
        if (![tick.toolTip isEqual:label]) tick.toolTip=tick.accessibilityLabel=label;
    }
}
- (void)richChanged:(NSNotification *)note {
    PlyTLRow *row=(PlyTLRow *)[note.object superview];
    if ([row isKindOfClass:PlyTLRow.class] && row.superview==_document) {
        row.measuredWidth=0;
        [self placeRowsWithAnchor:[self anchor]];
    }
}
- (void)clipChanged:(NSNotification *)note {
    if (_layingOut || _scrolling) return;
    [self cancelJump];
    CGFloat distance = NSHeight(_document.bounds) - NSMaxY(_scroll.contentView.bounds);
    _following = distance < 36;
    [self positionTicks];
    _latest.hidden = _following || !_order.count || (_jumpLink && !_jumpKey);
}
- (NSDictionary *)anchor {
    CGFloat top = NSMinY(_scroll.contentView.bounds);
    NSString *previous = nil;
    for (NSString *key in _order) {
        PlyTLRow *row = _rows[key];
        if (NSMaxY(row.frame) > top)
            return @{@"key":key, @"offset":@(top - NSMinY(row.frame)), @"top":@(top),
                @"previous":previous ?: @"", @"previousOffset": previous ?
                    @(top - NSMinY(_rows[previous].frame)) : @0};
        previous = key;
    }
    return @{@"top":@(top)};
}
- (void)scrollToY:(CGFloat)y {
    NSClipView *clip = _scroll.contentView;
    CGFloat max = MAX(0, NSHeight(_document.bounds) - NSHeight(clip.bounds));
    NSPoint origin = NSMakePoint(0, MIN(MAX(0, y), max));
    _scrolling = YES;
    [clip scrollToPoint:origin];
    [_scroll reflectScrolledClipView:clip];
    _scrolling = NO;
}
- (void)placeRowsWithAnchor:(NSDictionary *)anchor {
    if (_layingOut) return;
    _layingOut = YES;
    NSSize size = _scroll.contentSize;
    CGFloat width = MAX(1, size.width);
    CGFloat contentWidth = plyChatColumn(width);
    CGFloat y = 16;
    [_prompts removeAllObjects];
    for (NSString *key in _order) {
        PlyTLRow *row = _rows[key];
        BOOL user = [row.descriptor[@"kind"] isEqual:@"user"];
        if(user) [_prompts addObject:row];
        CGFloat w = user ? MAX(MIN(176,contentWidth),[row bubbleWidth:contentWidth]) : contentWidth;
        CGFloat x = user ? (width + contentWidth) / 2 - w : (width - contentWidth) / 2;
        CGFloat h = [row placeAtWidth:w];
        NSRect frame=NSMakeRect(floor(x), y, w, h);
        if (!NSEqualRects(row.frame,frame)) row.frame=frame;
        y += h + (user ? 6 : (row.descriptor[@"symbol"] ? 0 : 12));
    }
    _document.frame = NSMakeRect(0, 0, width, MAX(size.height, y + 8 + self.bottomOverlap));
    if (_following) [self scrollToY:NSHeight(_document.bounds)];
    else {
        PlyTLRow *row = _rows[anchor[@"key"]];
        PlyTLRow *previous = _rows[anchor[@"previous"]];
        CGFloat target = row ? NSMinY(row.frame) + [anchor[@"offset"] doubleValue] :
            previous ? NSMinY(previous.frame) + [anchor[@"previousOffset"] doubleValue] : [anchor[@"top"] doubleValue];
        [self scrollToY:target];
        // Collapsing work or enlarging the viewport may reveal the end.
        _following=!_jumpLink && NSHeight(_document.bounds)-NSMaxY(_scroll.contentView.bounds)<2;
    }
    [self positionTicks];
    _latest.hidden = _following || !_order.count || (_jumpLink && !_jumpKey);
    _layingOut = NO;
}
- (void)resizeSubviewsWithOldSize:(NSSize)oldSize {
    NSDictionary *anchor = [self anchor];
    _layingOut = YES;
    _scroll.frame = self.bounds;
    if (self.bottomOverlap>0 && NSHeight(self.bounds)>0) {
        _scroll.wantsLayer=YES;
        CAGradientLayer *fade=[CAGradientLayer layer];
        fade.frame=_scroll.bounds;
        fade.colors=@[(id)NSColor.blackColor.CGColor,(id)NSColor.clearColor.CGColor];
        CGFloat fraction=MIN(1,(self.bottomOverlap+10)/NSHeight(self.bounds));
        BOOL flipped=_scroll.isFlipped;
        fade.startPoint=CGPointMake(.5,flipped?1-fraction:fraction);
        fade.endPoint=CGPointMake(.5,flipped?1:0);
        _scroll.layer.mask=fade;
    } else _scroll.layer.mask=nil;
    _layingOut = NO;
    [self placeRowsWithAnchor:anchor];
    CGFloat width = NSWidth(self.bounds), height = NSHeight(self.bounds);
    _latest.frame = NSMakeRect(MAX(0, (width - 42) / 2), MAX(0, height - 50 - self.bottomOverlap), 42, 42);
    [self placeEmpty];
}
- (void)placeEmpty {
    CGFloat width = NSWidth(self.bounds), height = NSHeight(self.bounds);
    id fontScale = _model[@"fontScale"];
    CGFloat scale = [fontScale isKindOfClass:NSNumber.class] ? [fontScale doubleValue] : 1;
    scale = MAX(.75, MIN(2, scale));
    _emptyTitle.font = [NSFont systemFontOfSize:23 * scale weight:NSFontWeightSemibold];
    _emptyDetail.font = [NSFont systemFontOfSize:13 * scale];
    CGFloat center = (height-self.bottomOverlap) * .42;
    _emptyIcon.frame = NSMakeRect((width - 36) / 2, MAX(0, center - 43), 36, 36);
    CGFloat titleHeight = ceil(31 * scale);
    _emptyTitle.frame = NSMakeRect(8, MAX(0, center), MAX(1, width - 16), titleHeight);
    CGFloat detailWidth = MAX(1, MIN(300 * scale, width - 32));
    _emptyDetail.frame = NSMakeRect((width - detailWidth) / 2, MAX(0, center + titleHeight + 4),
                                    detailWidth, ceil(60 * scale));
}
- (BOOL)expanded:(NSString *)key fallback:(BOOL)fallback {
    NSNumber *state = _expanded[key];
    return state ? state.boolValue : fallback;
}
- (void)toggle:(NSString *)key {
    [self cancelJump];
    // A disclosure is an explicit reading action. Keep it under the pointer.
    NSRect oldFrame = _rows[key].frame;
    CGFloat offset = NSMinY(oldFrame)-NSMinY(_scroll.contentView.bounds);
    _following = NO;
    NSDictionary *d = _rows[key].descriptor;
    _expanded[key] = @(![d[@"expanded"] boolValue]);
    NSDictionary *before=_rows;
    [self render];
    if (_rows[key]) [self scrollToY:NSMinY(_rows[key].frame)-offset];
    for (NSString *identifier in _order) {
        PlyTLRow *row=_rows[identifier];
        if (!before[identifier] && NSIntersectsRect(row.frame,_scroll.contentView.bounds))
            plyChatReveal(row,0,-4);
    }
    [self positionTicks];
    _following = NSHeight(_document.bounds)-NSMaxY(_scroll.contentView.bounds)<2;
    _latest.hidden = _following;
}
- (void)addDescriptor:(NSMutableArray *)list key:(NSString *)key kind:(NSString *)kind
                title:(NSString *)title body:(NSString *)body expanded:(BOOL)expanded extra:(NSDictionary *)extra {
    id fontScale = _model[@"fontScale"];
    CGFloat scale = [fontScale isKindOfClass:NSNumber.class] ? [fontScale doubleValue] : 1;
    scale = MAX(.75, MIN(2, scale));
    NSMutableDictionary *d = [@{@"id":key, @"kind":kind, @"title":title ?: @"",
        @"body":body ?: @"", @"expanded":@(expanded), @"scale":@(scale)} mutableCopy];
    if (extra) [d addEntriesFromDictionary:extra];
    [list addObject:d];
}
- (void)appendRelatedGroup:(NSArray *)group key:(NSString *)key active:(BOOL)active
                       cwd:(NSString *)cwd to:(NSMutableArray *)list {
    if (!group.count) return;
    NSString *gid = [@"group:" stringByAppendingString:key];
    NSDictionary *first = group.firstObject;
    BOOL nested = group.count > 1;
    BOOL summary = [first[@"type"] isEqual:@"reasoning"];
    if (nested) {
        BOOL open = [self expanded:gid fallback:active];
        NSString *title = plyTLActionTitle(first,cwd);
        if (!summary && [first[@"type"] isEqual:@"commandExecution"]) {
            BOOL live=NO;
            for (NSDictionary *item in group) if ([item[@"status"] isEqual:@"inProgress"]) live=YES;
            title=[NSString stringWithFormat:live ? @"Running %lu commands" : @"Ran %lu commands",(unsigned long)group.count];
        } else if (!summary) {
            title=[title stringByAppendingFormat:@" · %lu actions",(unsigned long)group.count];
        }
        NSString *heading=[title componentsSeparatedByString:@"\n"].firstObject;
        NSString *more=summary && (title.length>60 || ![title isEqual:heading]) ? title : @"";
        [self addDescriptor:list key:gid kind:@"fold" title:heading body:open ? more : @"" expanded:open
                      extra:@{@"symbol":@"display",@"fullTitle":title,@"prose":@YES}];
        if (!open) return;
    }
    for (NSDictionary *item in group) {
        NSString *type = plyTLString(item[@"type"]);
        NSString *idKey = [@"action:" stringByAppendingString:plyTLString(item[@"_timelineId"])];
        NSString *body = plyTLActionBody(item);
        NSString *title = plyTLActionTitle(item, cwd);
        if (nested && summary && item == first) {
            // The group heading already contains this summary. Its complete text
            // is available above the actions when the group is expanded.
            continue;
        }
        BOOL prose=[type isEqual:@"reasoning"] || [type isEqual:@"plan"];
        NSString *heading=plyTLDetailHeading(item);
        if (!body.length && (title.length>60 || [title containsString:@"\n"])) {
            body=title;
            prose=YES;
        }
        BOOL hasDetail=body.length || heading.length;
        BOOL detail = hasDetail && [self expanded:idKey fallback:NO];
        NSString *status = plyTLString(item[@"status"]);
        if ([status isEqual:@"failed"] || [status isEqual:@"declined"])
            title = [title stringByAppendingFormat:@" · %@", plyTLStatusTitle(status)];
        NSString *symbol = @{@"commandExecution":@"terminal", @"webSearch":@"magnifyingglass",
            @"imageView":@"photo", @"imageGeneration":@"photo", @"plan":@"checklist"}[type] ?: @"display";
        [self addDescriptor:list key:idKey kind:@"action" title:[title componentsSeparatedByString:@"\n"].firstObject
                   body:detail ? body : @"" expanded:detail
                   extra:@{@"symbol":symbol,@"nested":@(nested),@"leaf":@(!hasDetail),
                           @"fullTitle":title,@"prose":@(prose),@"detailHeading":detail ? heading : @""}];
    }
}
- (void)appendGroup:(NSArray *)group key:(NSString *)key active:(BOOL)active
                 cwd:(NSString *)cwd to:(NSMutableArray *)list {
    // A public reasoning summary introduces its following actions. Otherwise
    // consecutive calls of the same kind share a disclosure.
    NSUInteger start=0;
    while (start<group.count) {
        NSDictionary *first=group[start];
        NSString *type=plyTLString(first[@"type"]);
        BOOL summary=[type isEqual:@"reasoning"];
        NSUInteger end=start+1;
        while (end<group.count) {
            NSString *next=plyTLString(group[end][@"type"]);
            if ([next isEqual:@"reasoning"] || (!summary && ![next isEqual:type])) break;
            end++;
        }
        NSArray *related=[group subarrayWithRange:NSMakeRange(start,end-start)];
        NSString *relatedKey=plyTLString(first[@"_timelineId"]);
        [self appendRelatedGroup:related key:relatedKey.length ? relatedKey : key active:active cwd:cwd to:list];
        start=end;
    }
}
- (void)appendDiff:(NSString *)diff path:(NSString *)path key:(NSString *)key to:(NSMutableArray *)list {
    NSString *did = [@"diff:" stringByAppendingString:key];
    BOOL open = [self expanded:did fallback:NO];
    [self addDescriptor:list key:did kind:@"diff" title:plyTLDiffTitle(path, diff)
                   body:open ? diff : @"" expanded:open extra:nil];
}
- (void)appendAgent:(NSDictionary *)item key:(NSString *)key to:(NSMutableArray *)list {
    NSMutableArray *agents = [NSMutableArray new];
    NSDictionary *states = plyTLDict(item[@"agentsStates"]);
    NSArray *ids = plyTLArray(item[@"receiverThreadIds"]);
    NSString *single = plyTLString(item[@"agentThreadId"]);
    if (single.length) ids = @[single];
    for (NSString *tid in ids) {
        if (![tid isKindOfClass:NSString.class] || !tid.length) continue;
        NSDictionary *state = plyTLDict(states[tid]);
        [agents addObject:@{@"id":tid, @"status":plyTLString(state[@"status"])}];
    }
    NSString *aid = [@"agent:" stringByAppendingString:key];
    BOOL open = [self expanded:aid fallback:NO];
    NSString *title = @"Subagent activity";
    if (agents.count > 1) title = [title stringByAppendingFormat:@" · %lu agents", (unsigned long)agents.count];
    else if (agents.count == 1 && [agents[0][@"status"] length])
        title = [title stringByAppendingFormat:@" · %@", agents[0][@"status"]];
    NSMutableArray *parts = [NSMutableArray new];
    NSString *prompt = plyTLString(item[@"prompt"]);
    if (prompt.length) [parts addObject:prompt];
    for (NSDictionary *agent in agents) {
        NSString *message = plyTLString(plyTLDict(states[agent[@"id"]])[@"message"]);
        if (message.length) [parts addObject:message];
    }
    if (single.length) {
        NSString *kind = plyTLString(item[@"kind"]);
        if (kind.length) [parts addObject:[NSString stringWithFormat:@"%@ · %@", kind.capitalizedString,
                                          plyTLString(item[@"agentPath"])]];
    }
    [self addDescriptor:list key:aid kind:@"agent" title:title
                   body:open ? [parts componentsJoinedByString:@"\n\n"] : @"" expanded:open
                  extra:@{@"agents":open ? agents : @[],@"prose":@YES}];
}
- (void)render {
    NSDictionary *anchor = [self anchor];
    NSMutableArray *list = [NSMutableArray new];
    NSString *cwd = plyTLString(_model[@"cwd"]);
    NSArray *turns = plyTLArray(_model[@"turns"]);
    NSUInteger turnIndex = 0;
    for (NSDictionary *turn in turns) {
        if (![turn isKindOfClass:NSDictionary.class]) continue;
        NSString *turnID = plyTLString(turn[@"id"]);
        if (!turnID.length) turnID = [NSString stringWithFormat:@"turn-%lu", (unsigned long)turnIndex];
        turnIndex++;
        NSArray *items = plyTLArray(turn[@"items"]);
        NSMutableArray *group = [NSMutableArray new];
        NSString *groupKey = nil;
        BOOL hasFileDiff = NO;
        NSUInteger index = 0;
        BOOL active = [plyTLString(turn[@"status"]) isEqual:@"inProgress"];
        // Keep the final answer in view, with one disclosure for the preceding work.
        NSDictionary *answer=nil;
        for (NSDictionary *item in items.reverseObjectEnumerator)
            if ([item isKindOfClass:NSDictionary.class] && [item[@"type"] isEqual:@"agentMessage"] &&
                ![item[@"phase"] isEqual:@"commentary"]) {answer=item;break;}
        BOOL fold=NO;
        if (!active && answer) {
            for (NSDictionary *item in items) {
                if (item==answer) break;
                if (![item isKindOfClass:NSDictionary.class] || [item[@"type"] isEqual:@"userMessage"]) continue;
                if ([item[@"type"] isEqual:@"reasoning"] && !plyTLActionTitle(item,cwd).length) continue;
                fold=YES;
                break;
            }
        }
        BOOL showing=YES, added=NO;
        for (NSDictionary *raw in items) {
            if (![raw isKindOfClass:NSDictionary.class]) continue;
            NSString *itemID = plyTLString(raw[@"id"]);
            if (!itemID.length) itemID = [NSString stringWithFormat:@"item-%lu", (unsigned long)index];
            index++;
            NSString *key = [NSString stringWithFormat:@"%@/%@", turnID, itemID];
            NSString *type = plyTLString(raw[@"type"]);
            if ([type isEqual:@"reasoning"] && !plyTLActionTitle(raw,cwd).length) continue;
            if ([type isEqual:@"imageGeneration"]) {
                NSString *result=plyTLString(raw[@"result"]);
                NSString *path=plyTLString(raw[@"savedPath"]);
                if (path.length || result.length) {
                    NSString *uri=([result hasPrefix:@"data:"]||!result.length)?result:[@"data:image/png;base64," stringByAppendingString:result];
                    [self addDescriptor:list key:key kind:@"generated" title:nil body:nil expanded:NO
                        extra:@{@"attachments":@[@{@"type":@"image",@"path":path,@"url":uri}]}];
                    continue;
                }
            }
            if (fold && raw!=answer && ![type isEqual:@"userMessage"] && ![type isEqual:@"fileChange"] &&
                ![type isEqual:@"collabAgentToolCall"] && ![type isEqual:@"subAgentActivity"]) {
                if (!added) {
                    NSString *work=[@"work:" stringByAppendingString:turnID];
                    showing=[self expanded:work fallback:NO];
                    NSInteger seconds=[turn[@"durationMs"] isKindOfClass:NSNumber.class]?[turn[@"durationMs"] integerValue]/1000:0;
                    NSString *title=seconds>=60?[NSString stringWithFormat:@"Worked for %ldm %lds",(long)seconds/60,(long)seconds%60]:
                        seconds>0?[NSString stringWithFormat:@"Worked for %lds",(long)seconds]:@"View work";
                    [self addDescriptor:list key:work kind:@"fold" title:title body:nil expanded:showing extra:nil];
                    added=YES;
                }
                if (!showing) continue;
            }
            BOOL message = [type isEqual:@"userMessage"] || [type isEqual:@"agentMessage"];
            BOOL diff = [type isEqual:@"fileChange"];
            BOOL agent = [type isEqual:@"collabAgentToolCall"] || [type isEqual:@"subAgentActivity"];
            if (raw==answer) fold=NO;
            if (message || diff || agent) {
                if (group.count) {
                    [self appendGroup:group key:groupKey active:NO cwd:cwd to:list];
                    [group removeAllObjects]; groupKey = nil;
                }
                if (message) {
                    BOOL user = [type isEqual:@"userMessage"];
                    NSMutableArray *attachments=[NSMutableArray new];
                    NSString *body = user ? plyTLInput(plyTLArray(raw[@"content"]),attachments) : plyTLString(raw[@"text"]);
                    id timestamp=raw[user?@"startedAtMs":@"completedAtMs"];
                    id fallback=turn[user?@"startedAt":@"completedAt"];
                    double seconds=[timestamp isKindOfClass:NSNumber.class] ? [timestamp doubleValue]/1000 :
                        ([fallback isKindOfClass:NSNumber.class] ? [fallback doubleValue] : 0);
                    if (body.length || attachments.count)
                        [self addDescriptor:list key:[@"message:" stringByAppendingString:key]
                            kind:user ? @"user" : @"message" title:nil body:body expanded:NO extra:@{@"attachments":attachments,@"time":@(seconds),
                                @"lastAnswer":@(raw==answer && !active && turn==plyTLArray(_model[@"turns"]).lastObject),
                                @"final":@(raw==answer && !active),@"turnId":turnID,@"hooks":plyTLDict(turn[@"hookStats"]),
                                @"branchable":@([turn[@"status"] isEqual:@"completed"] && ![_model[@"running"] boolValue])}];
                } else if (diff) {
                    NSUInteger fileIndex = 0;
                    for (NSDictionary *change in plyTLArray(raw[@"changes"])) {
                        if (![change isKindOfClass:NSDictionary.class]) continue;
                        NSString *patch = plyTLString(change[@"diff"]);
                        NSString *path = plyTLShortPath(plyTLString(change[@"path"]), cwd);
                        if (patch.length) {
                            hasFileDiff = YES;
                            NSString *fileKey = [NSString stringWithFormat:@"%@/%lu", key, (unsigned long)fileIndex];
                            [self appendDiff:patch path:path key:fileKey to:list];
                        }
                        fileIndex++;
                    }
                } else {
                    [self appendAgent:raw key:key to:list];
                }
            } else {
                if (!groupKey) groupKey = key;
                NSMutableDictionary *item = [raw mutableCopy];
                item[@"_timelineId"] = key;
                [group addObject:item];
            }
        }
        if (group.count)
            [self appendGroup:group key:groupKey active:active cwd:cwd to:list];
        NSArray *plan = plyTLArray(turn[@"plan"]);
        if (plan.count) {
            NSMutableArray *steps = [NSMutableArray new];
            NSString *explanation = plyTLString(turn[@"planExplanation"]);
            if (explanation.length) [steps addObject:explanation];
            for (NSDictionary *entry in plan) {
                if (![entry isKindOfClass:NSDictionary.class]) continue;
                NSString *status = plyTLString(entry[@"status"]);
                NSString *mark = [status isEqual:@"completed"] ? @"✓" :
                    [status isEqual:@"inProgress"] ? @"◉" : @"○";
                [steps addObject:[NSString stringWithFormat:@"%@  %@", mark, plyTLString(entry[@"step"])]];
            }
            NSString *pid = [@"plan:" stringByAppendingString:turnID];
            BOOL open = [self expanded:pid fallback:active];
            [self addDescriptor:list key:pid kind:@"action" title:@"Plan"
                body:open ? [steps componentsJoinedByString:@"\n"] : @"" expanded:open extra:@{@"prose":@YES}];
        }
        NSString *patch = plyTLString(turn[@"diff"]);
        if (patch.length && !hasFileDiff)
            [self appendDiff:patch path:@"Turn changes" key:turnID to:list];
        NSString *error = plyTLString(plyTLDict(turn[@"error"])[@"message"]);
        if (error.length)
            [self addDescriptor:list key:[@"error:" stringByAppendingString:turnID] kind:@"message"
                title:nil body:[@"**Error**\n\n" stringByAppendingString:error] expanded:NO extra:nil];
        else if ([plyTLString(turn[@"status"]) isEqual:@"interrupted"])
            [self addDescriptor:list key:[@"interrupted:" stringByAppendingString:turnID] kind:@"message"
                title:nil body:@"*Turn interrupted.*" expanded:NO extra:nil];
    }
    NSString *statusState=nil, *statusTitle=nil;
    if ([_model[@"requests"] count]) {
        statusState=@"blocked"; statusTitle=@"Waiting for your response";
    } else if ([_model[@"running"] boolValue]) {
        statusState=@"working";
        statusTitle=[_model[@"state"] isEqual:@"Stopping"] ? @"Stopping" :
            (!list.count || [list.lastObject[@"kind"] isEqual:@"user"] ? @"Thinking" : @"Working");
    } else if ([_model[@"queue"] count]) {
        statusState=@"queued";
        statusTitle=[_model[@"paused"] boolValue] ? @"Queue paused" : @"Message queued";
    } else if ([plyTLDict(turns.lastObject)[@"status"] isEqual:@"failed"]) {
        statusState=@"failed"; statusTitle=@"Turn failed";
    }
    if (statusState) [self addDescriptor:list key:@"status" kind:@"pending" title:statusTitle body:nil
                               expanded:NO extra:@{@"state":statusState}];
    NSDictionary *preview=plyTLDict(_model[@"preview"]);
    if (preview.count) {
        NSString *body=plyTLString(preview[@"text"]);
        for (NSString *path in plyTLArray(preview[@"attachments"]))
            body=[body stringByAppendingFormat:@"%@%@",body.length?@"\n":@"",path.lastPathComponent];
        NSUInteger pos=list.count;
        if ([list.lastObject[@"kind"] isEqual:@"pending"]) pos--;
        [list insertObject:@{@"id":@"sending",@"kind":@"user",@"body":body,@"scale":_model[@"fontScale"] ?: @1,
            @"attachments":@[],@"time":@0,@"expanded":@NO} atIndex:pos];
    }
    NSMutableDictionary *next = [NSMutableDictionary new];
    NSMutableArray *order = [NSMutableArray new];
    __weak typeof(self) weakSelf = self;
    for (NSDictionary *d in list) {
        NSString *key = d[@"id"];
        PlyTLRow *row = _rows[key];
        if (!row) {
            row = [[PlyTLRow alloc] initWithFrame:NSZeroRect];
            row.toggle = ^(NSString *identifier) { [weakSelf toggle:identifier]; };
            row.openURL = ^(NSString *url) {
                if (weakSelf.submit) weakSelf.submit(@{@"action":@"link",@"url":url});
            };
            row.branch = ^(NSString *turnID) {
                if (weakSelf.submit) weakSelf.submit(@{@"action":@"branch",@"turnId":turnID});
            };
            row.reuse = ^(NSDictionary *message) {
                if (weakSelf.submit) {
                    NSMutableDictionary *event=[message mutableCopy];
                    event[@"action"]=@"reuse";
                    weakSelf.submit(event);
                }
            };
            row.openThread = ^(NSString *threadID) {
                if (weakSelf.submit) weakSelf.submit(@{@"action":@"open", @"threadId":threadID});
            };
            [_document addSubview:row];
        }
        [row configure:d];
        next[key] = row;
        [order addObject:key];
    }
    for (NSString *key in _rows) if (!next[key]) [_rows[key] removeFromSuperview];
    // Reused streaming rows must stay in reading order for accessibility.
    if (![_order isEqual:order]) _document.subviews = [next objectsForKeys:order notFoundMarker:NSNull.null];
    _rows = next;
    _order = order;
    BOOL empty = !order.count;
    _emptyIcon.hidden = !empty;
    _emptyTitle.hidden = !empty;
    _emptyDetail.hidden = !empty;
    [self placeRowsWithAnchor:anchor];
}
- (void)apply:(NSDictionary *)model {
    NSString *key = plyTLString(model[@"key"]);
    if (![_model[@"key"] isEqual:key]) {
        for (PlyTLRow *row in _rows.allValues) [row removeFromSuperview];
        [_rows removeAllObjects];
        [_expanded removeAllObjects];
        _order = @[];
        _following = YES;
    }
    BOOL submitted=[model[@"submission"] unsignedLongLongValue]>[_model[@"submission"] unsignedLongLongValue];
    if (submitted) _following=YES;
    if (submitted || ![_model[@"key"] isEqual:key]) [self cancelJump];
    BOOL unchanged=!submitted;
    for (NSString *field in @[@"preview",@"turns",@"fontScale",@"cwd",@"key",@"running",@"requests",@"queue",@"paused",@"state"]) {
        id before=_model[field] ?: NSNull.null, after=model[field] ?: NSNull.null;
        if (![before isEqual:after]) { unchanged=NO; break; }
    }
    _model = [model copy];
    if (unchanged) return;
    NSString *cwd=plyTLString(model[@"cwd"]);
    _emptyDetail.stringValue=cwd.stringByAbbreviatingWithTildeInPath;
    _emptyDetail.toolTip=cwd;
    [self placeEmpty];
    BOOL beganWorking=!_rows[@"status"] && [model[@"running"] boolValue];
    [self render];
    if (submitted) plyChatReveal(_rows[@"sending"],0,6);
    if (beganWorking && _following) plyChatReveal(_rows[@"status"],0,3);
}
@end
