// The canvas owns the view. Only immutable event copies cross the AppKit poll boundary.
#import <UserNotifications/UserNotifications.h>
// Desktop thread defaults in logical points. Keep all pane surfaces on one grid.
static const CGFloat roamChatWidth = 768;
static const CGFloat roamChatFont = 14;
static const CGFloat roamChatCodeFont = 12;
static const CGFloat roamChatLine = 22;
static CGFloat roamChatGutter(CGFloat width) { return MIN(16, floor(width * .05)); }
static CGFloat roamChatColumn(CGFloat width) {
    return MIN(roamChatWidth, MAX(1, width - 2 * roamChatGutter(width)));
}
static CFTimeInterval roamChatMotion(void) {
    return roam_reduce_motion() ? 0 : duration;
}
// Animate only new content. The native controls keep their final geometry,
// focus and selection throughout, including when a transition is interrupted.
static void roamChatReveal(NSView *view, CGFloat dx, CGFloat dy) {
    CFTimeInterval seconds=roamChatMotion()*.75;
    if (!seconds || !view.window.visible) return;
    view.wantsLayer=YES;
    animate(view.layer,@"opacity",@0,@1,seconds);
    animate(view.layer,@"transform.translation.x",@(dx),@0,seconds);
    animate(view.layer,@"transform.translation.y",@(dy),@0,seconds);
}
// Borderless Agent controls share one set of interaction states. Keep AppKit's
// own tracking areas intact (including tooltips and accessibility tracking).
@interface RoamAgentButton : NSButton
@property(nonatomic) BOOL hovered;
@property(nonatomic) BOOL selectedTint;
@property(nonatomic,strong) NSTrackingArea *pointerArea;
- (BOOL)tracksPointer;
- (void)drawInteractionWithRadius:(CGFloat)radius;
@end
@implementation RoamAgentButton
- (BOOL)tracksPointer { return YES; }
- (void)setHovered:(BOOL)value {
    if (_hovered==value) return;
    _hovered=value;
    self.needsDisplay=YES;
}
- (void)setSelectedTint:(BOOL)value {
    if (_selectedTint==value) return;
    _selectedTint=value;
    self.needsDisplay=YES;
}
- (void)updateTrackingAreas {
    [super updateTrackingAreas];
    if (![self tracksPointer]) return;
    if (!_pointerArea) {
        _pointerArea=[[NSTrackingArea alloc] initWithRect:NSZeroRect
            options:NSTrackingMouseEnteredAndExited|NSTrackingActiveInKeyWindow|NSTrackingInVisibleRect
            owner:self userInfo:nil];
        [self addTrackingArea:_pointerArea];
    }
    self.hovered=self.window.keyWindow && !self.hiddenOrHasHiddenAncestor &&
        [self mouse:[self convertPoint:self.window.mouseLocationOutsideOfEventStream fromView:nil] inRect:self.visibleRect];
}
- (void)mouseEntered:(NSEvent *)event {
    if (_pointerArea && event.trackingArea==_pointerArea) self.hovered=YES;
    else [super mouseEntered:event];
}
- (void)mouseExited:(NSEvent *)event {
    if (_pointerArea && event.trackingArea==_pointerArea) self.hovered=NO;
    else [super mouseExited:event];
}
- (void)viewDidHide {
    [super viewDidHide];
    self.hovered=NO;
}
- (void)resetCursorRects {
    [super resetCursorRects];
    if (self.enabled && self.action) [self addCursorRect:self.visibleRect cursor:NSCursor.pointingHandCursor];
}
- (void)drawInteractionWithRadius:(CGFloat)radius {
    if (!self.enabled || !self.action) return;
    CGFloat alpha=self.highlighted ? .16 : self.hovered ? .085 : self.selectedTint ? .055 : 0;
    if (!alpha) return;
    [[NSColor.labelColor colorWithAlphaComponent:alpha] setFill];
    [[NSBezierPath bezierPathWithRoundedRect:NSInsetRect(self.bounds,1,1) xRadius:radius yRadius:radius] fill];
}
- (void)drawRect:(NSRect)dirty {
    if (!self.bordered) [self drawInteractionWithRadius:8];
    [super drawRect:dirty];
}
@end

#include "agent_history.m"
#include "agent_timeline.m"
#include "agent_approval.m"
#include "agent_composer.m"

@interface RoamAgent : NSView
@property int pane;
@property CGFloat fontScale;
@property(copy) NSDictionary *model;
@property RoamAgentComposer *composer;
@property NSScrollView *inputScroll;
@property RoamAgentTimeline *timeline;
@property RoamAgentApproval *approval;
@property RoamAgentHistory *history;
@property NSTextField *titleField,*status,*notice;
@property NSButton *more,*recover,*dismiss;
@property NSArray<NSButton *> *paneButtons;
- (void)apply:(NSDictionary *)model;
- (void)route:(NSDictionary *)event;
@end
static NSMapTable<NSNumber *,RoamAgent *> *agentViews;
static NSMutableArray<NSDictionary *> *agentEvents;
static NSString *const agentCLI = @"RoamAgentExecutable";
static NSString *const agentNotifications = @"RoamAgentNotifications";

static NSButton *agentButton(NSString *name,NSString *tip,id target, SEL action) {
    NSButton *button=[RoamAgentButton buttonWithImage:[NSImage imageWithSystemSymbolName:name accessibilityDescription:tip] target:target action:action];
    button.bordered=NO;
    button.bezelStyle=NSBezelStyleToolbar;
    button.accessibilityLabel=button.toolTip=tip;
    return button;
}
@implementation RoamAgent
- (BOOL)isFlipped { return YES; }
- (instancetype)initWithFrame:(NSRect)frame {
    if (!(self=[super initWithFrame:frame])) return nil;
    self.wantsLayer=YES;
    self.clipsToBounds=YES;
    _fontScale=1;
    _composer=[[RoamAgentComposer alloc] initWithFrame:NSZeroRect];
    _timeline=[[RoamAgentTimeline alloc] initWithFrame:NSZeroRect];
    _approval=[[RoamAgentApproval alloc] initWithFrame:NSZeroRect];
    // Give the controls their natural height even in a short stacked pane.
    // The transcript stays independent from this overflow region.
    _inputScroll=[[NSScrollView alloc] initWithFrame:NSZeroRect];
    _inputScroll.drawsBackground=NO;
    _inputScroll.borderType=NSNoBorder;
    _inputScroll.scrollerStyle=NSScrollerStyleOverlay;
    _inputScroll.hasVerticalScroller=YES;
    _inputScroll.hasHorizontalScroller=YES;
    _inputScroll.autohidesScrollers=YES;
    _inputScroll.documentView=[RoamComposerFlippedView new];
    [_inputScroll.documentView addSubview:_approval];
    [_inputScroll.documentView addSubview:_composer];
    _history=[RoamAgentHistory new];
    __weak RoamAgent *weak=self;
    void (^submit)(NSDictionary *)=^(NSDictionary *event){ [weak route:event]; };
    _history.submit=_composer.submit=_timeline.submit=_approval.submit=submit;
    _approval.relayout=_composer.relayout=^{ [weak setNeedsLayout:YES]; };
    _titleField=[NSTextField labelWithString:@"New conversation"];
    _titleField.font=roamFont(14, NSFontWeightSemibold);
    _titleField.lineBreakMode=NSLineBreakByTruncatingTail;
    _status=[NSTextField labelWithString:@"Connecting…"];
    _status.font=roamFont(11, NSFontWeightMedium);
    _status.textColor=NSColor.secondaryLabelColor;
    _more=agentButton(@"ellipsis.circle",@"Agent Options",self,@selector(options:));
    _paneButtons=@[agentButton(@"xmark",@"Close Pane",self,@selector(paneControl:)),
        agentButton(@"arrow.up.left.and.arrow.down.right",@"Zoom Pane",self,@selector(paneControl:)),
        agentButton(@"plus",@"Split Pane",self,@selector(paneControl:))];
    for (NSButton *button in _paneButtons) [self addSubview:button];
    _notice=[NSTextField labelWithString:@""];
    _notice.lineBreakMode=NSLineBreakByTruncatingTail;
    _notice.font=roamFont(12, NSFontWeightRegular);
    _recover=[NSButton buttonWithTitle:@"" target:self action:@selector(resolve:)];
    _recover.bezelStyle=NSBezelStyleAccessoryBarAction;
    _dismiss=agentButton(@"xmark",@"Dismiss",self,@selector(dismiss:));
    _notice.hidden=_recover.hidden=_dismiss.hidden=YES;
    for(NSView *v in @[_titleField,_status,_more,_timeline,_inputScroll,_notice,_recover,_dismiss])
        [self addSubview:v];
    return self;
}
- (void)drawRect:(NSRect)r {
    [roamComposerColor(1,24.0/255,1) setFill]; NSRectFill(NSIntersectionRect(r,self.bounds));
}
- (void)paneControl:(NSButton *)button {
    NSInteger index=[self.paneButtons indexOfObjectIdenticalTo:button];
    if (index<3) emit(132,self.pane,(int[]){15,16,13}[index]);
}
- (NSMenu *)menuForEvent:(NSEvent *)event {
    return headerMenu(self.pane, NO, NO, YES);
}
- (void)layout {
    [super layout];
    CGFloat w=NSWidth(self.bounds),h=NSHeight(self.bounds);
    CGFloat width=MIN(w,roamChatWidth+32),margin=floor((w-width)/2);
    RoamTile *tile=[self.superview isKindOfClass:RoamTile.class]?(RoamTile *)self.superview:nil;
    BOOL shared=tile.header && !tile.floating;
    CGFloat top=shared?0:44;
    CGFloat endX=w-(paneZoom && self.window==root().window ? 54 : 6);
    BOOL controls=!shared && !tile.floating && endX>115;
    for(NSUInteger i=0;i<3;i++){
        NSButton *button=_paneButtons[i];
        button.hidden=!controls;
        button.frame=NSMakeRect(endX-28*(i+1),8,28,28);
    }
    NSButton *zoom=_paneButtons[1];
    zoom.toolTip=zoom.accessibilityLabel=paneZoom?@"Unzoom Pane (pane header)":@"Zoom Pane";
    zoom.image=[NSImage imageWithSystemSymbolName:paneZoom?@"arrow.down.right.and.arrow.up.left":@"arrow.up.left.and.arrow.down.right" accessibilityDescription:zoom.toolTip];
    CGFloat right=MAX(0,endX-28-(controls?84:0));
    // Keep the shared pane drag handle and its hit regions unobstructed.
    NSView *parent=shared?tile:self;
    if(_more.superview!=parent){[_more removeFromSuperview];[parent addSubview:_more];}
    _more.frame=shared?NSMakeRect(MAX(0,w-113),2,26,26):NSMakeRect(right,8,28,28);
    _titleField.hidden=shared;
    _status.hidden=shared || right<245 || [_status.stringValue isEqual:@"Ready"];
    _status.frame=NSMakeRect(MAX(0,right-96),14,92,16);
    _status.alignment=NSTextAlignmentRight;
    _titleField.frame=NSMakeRect(18,11,MAX(1,right-24-(_status.hidden?0:100)),22);
    CGFloat inputWidth=MAX(240,width);
    CGFloat pad=roamChatGutter(inputWidth)-1;
    CGFloat editorWidth=inputWidth-2*pad;
    [_composer setFrameSize:NSMakeSize(editorWidth,NSHeight(_composer.frame))];
    [_approval setFrameSize:NSMakeSize(inputWidth,NSHeight(_approval.frame))];
    CGFloat banner=_notice.hidden?0:34;
    CGFloat remaining=MAX(0,h-top-banner);
    CGFloat composer=[_composer preferredHeight], approval=[_approval preferredHeight];
    CGFloat natural=composer+approval;
    CGFloat visible=natural<=remaining ? natural : remaining-MIN(64,floor(remaining*.25));
    CGFloat y=h-visible;
    NSSize oldSize=_inputScroll.documentView.frame.size;
    BOOL resized=NSHeight(_inputScroll.frame)!=visible;
    BOOL changedRequest=NSHeight(_approval.frame)!=approval;
    _inputScroll.frame=NSMakeRect(margin,y,width,visible);
    _inputScroll.documentView.frame=NSMakeRect(0,0,inputWidth,natural);
    _approval.frame=NSMakeRect(0,0,inputWidth,approval);
    _composer.frame=NSMakeRect(pad,approval,editorWidth,composer);
    if (natural>visible && (resized || changedRequest || oldSize.height!=natural)) {
        NSPoint origin=_inputScroll.contentView.bounds.origin;
        origin.y=approval ? 0 : natural-visible;
        [_inputScroll.contentView scrollToPoint:origin];
        [_inputScroll reflectScrolledClipView:_inputScroll.contentView];
    }
    y-=banner;
    if (banner) {
        CGFloat bw=_recover.hidden?0:MIN(width/2,MAX(64,_recover.fittingSize.width+8));
        CGFloat end=margin+width-(_dismiss.hidden?12:38);
        _dismiss.frame=NSMakeRect(margin+width-34,y+4,26,26);
        _recover.frame=NSMakeRect(end-bw,y+4,bw,26);
        _notice.frame=NSMakeRect(margin+14,y+8,MAX(1,end-bw-margin-20),18);
    }
    CGFloat overlap=(banner || approval || visible<natural) ? 0 : MIN(36,MAX(0,composer-20));
    _timeline.bottomOverlap=overlap;
    _timeline.frame=NSMakeRect(0,top,w,MAX(0,y-top)+overlap);
}
- (void)apply:(NSDictionary *)incoming {
    // Merge versioned turn replacements before presenting the model. A missing
    // base or an unexpected index requires a full snapshot from Rust.
    NSMutableDictionary *merged=[incoming mutableCopy];
    BOOL sameKey=[_model[@"key"] isEqual:incoming[@"key"]];
    BOOL resync=NO;
    if (incoming[@"turnChanges"]) {
        NSMutableArray *turns=sameKey && [_model[@"turns"] isKindOfClass:NSArray.class]
            ? [_model[@"turns"] mutableCopy] : [NSMutableArray new];
        if (!sameKey || ![_model[@"transcriptVersion"] isEqual:incoming[@"transcriptBase"]] ||
            [incoming[@"transcriptVersion"] unsignedLongLongValue] != [incoming[@"transcriptBase"] unsignedLongLongValue]+1)
            resync=YES;
        for (NSDictionary *change in incoming[@"turnChanges"]) {
            NSUInteger index=[change[@"index"] unsignedIntegerValue];
            NSDictionary *turn=change[@"turn"];
            if (index>turns.count || ![turn isKindOfClass:NSDictionary.class] ||
                (index<turns.count && ![turns[index][@"id"] isEqual:turn[@"id"]])) {
                resync=YES; break;
            }
            if (index==turns.count) [turns addObject:turn];
            else turns[index]=turn;
        }
        merged[@"turns"]=resync ? (sameKey ? _model[@"turns"]?:@[] : @[]) : turns;
        if (resync) {
            if (sameKey && _model[@"transcriptVersion"]) merged[@"transcriptVersion"]=_model[@"transcriptVersion"];
            else [merged removeObjectForKey:@"transcriptVersion"];
        }
    } else if (!incoming[@"turns"]) {
        merged[@"turns"]=sameKey ? _model[@"turns"]?:@[] : @[];
        if (sameKey && _model[@"transcriptVersion"]) merged[@"transcriptVersion"]=_model[@"transcriptVersion"];
    }
    [merged removeObjectForKey:@"turnChanges"];
    NSDictionary *model=merged;
    _model=model;
    _titleField.stringValue=[model[@"title"] length]?model[@"title"]:@"New conversation";
    _titleField.toolTip=_titleField.stringValue;
    _status.stringValue=[model[@"connected"] boolValue]?model[@"state"]:@"Offline";
    _status.textColor=[model[@"requests"] count]?NSColor.systemOrangeColor:NSColor.secondaryLabelColor;
    NSString *msg=model[@"error"], *label=nil,*action=nil;
    if (![model[@"connected"] boolValue] || (![model[@"ready"] boolValue] && ![model[@"signedOut"] boolValue])) {
        if (msg.length) {action=@"retry";label=@"Reconnect";}
        else msg=[model[@"connected"] boolValue]?@"Opening conversation…":@"Starting Codex…";
    } else if ([model[@"signedOut"] boolValue]) {
        msg=@"Sign in with your Codex account.";label=@"Sign In";action=@"login";
    } else if ([model[@"uncertain"] boolValue]) {
        msg=@"Delivery unconfirmed. Check the conversation before resending.";label=@"Restore Draft";action=@"restore";
    } else if (!msg.length && [model[@"paused"] boolValue] && [model[@"queue"] count] && ![model[@"running"] boolValue]) {
        msg=@"Queue paused";label=@"Resume Queue";action=@"runQueue";
    }
    _notice.stringValue=_notice.toolTip=msg?:@"";
    _notice.hidden=!msg.length;_recover.hidden=!action;
    _recover.identifier=action;_recover.title=label?:@"";
    _dismiss.hidden=!msg.length || (action && ![action isEqual:@"restore"]);
    _dismiss.toolTip=[action isEqual:@"restore"]?@"Discard unconfirmed draft":@"Dismiss";
    [_history apply:model];
    [_approval apply:model];
    [_composer apply:model];
    NSMutableDictionary *display=[model mutableCopy];display[@"fontScale"]=@(_fontScale);
    if (![model[@"deferTranscript"] boolValue]) [_timeline apply:display];
    self.needsLayout=YES;
    if (resync) [self route:@{@"action":@"transcriptResync"}];
}
- (void)resolve:(NSButton *)sender { if(sender.identifier)[self route:@{@"action":sender.identifier}]; }
- (void)dismiss:(id)sender { [self route:@{@"action":[_model[@"uncertain"] boolValue]?@"discard":@"dismiss"}]; }
- (void)route:(NSDictionary *)event {
    NSString *action=event[@"action"];
    if ([action isEqual:@"reuse"]) {
        NSTextView *editor=_composer.editor;
        NSString *draft=[editor.string copy];
        NSArray *attachments=_composer.attachments.copy;
        if (!draft.length && !attachments.count) {
            [_composer restoreMessage:event];
            return;
        }
        NSString *key=_model[@"key"];
        NSInteger editingIndex=_composer.editingIndex;
        NSAlert *alert=[NSAlert new];
        alert.messageText=@"Replace your current draft?";
        alert.informativeText=@"This loads the earlier message for editing. Nothing will be sent.";
        [alert addButtonWithTitle:@"Cancel"];
        [alert addButtonWithTitle:@"Replace Draft"];
        [alert beginSheetModalForWindow:self.window completionHandler:^(NSModalResponse result) {
            if (result==NSAlertSecondButtonReturn && [key isEqual:self.model[@"key"]] && [draft isEqual:editor.string] &&
                [attachments isEqual:self.composer.attachments] && editingIndex==self.composer.editingIndex)
                [self.composer restoreMessage:event];
        }];
        return;
    }
    if ([action isEqual:@"directory"]) { [self directory:nil]; return; }
    if ([action isEqual:@"history"]) [_history showFrom:_more activity:NO];
    NSMutableDictionary *e=[event mutableCopy];
    e[@"paneID"]=@(_pane);e[@"key"]=_model[@"key"]?:@"";
    if ([action isEqual:@"draft"] && [agentEvents.lastObject[@"paneID"] isEqual:@(_pane)] &&
        [agentEvents.lastObject[@"action"] isEqual:@"draft"]) [agentEvents removeLastObject];
    [agentEvents addObject:e];
}
- (void)directory:(id)sender {
    if ([_model[@"running"] boolValue]) {NSBeep();return;}
    NSMenu *m=[NSMenu new];
    [m addItemWithTitle:@"Choose Folder…" action:@selector(choose:) keyEquivalent:@""].target=self;
    if ([_model[@"recent"] count]) [m addItem:[NSMenuItem sectionHeaderWithTitle:@"Recent Folders"]];
    for (NSString *path in _model[@"recent"]) {
        NSMenuItem *item=[m addItemWithTitle:path.stringByAbbreviatingWithTildeInPath action:@selector(folder:) keyEquivalent:@""];
        item.target=self;item.representedObject=path;
        if ([path isEqual:_model[@"cwd"]]) item.state=NSControlStateValueOn;
    }
    [m popUpMenuPositioningItem:nil atLocation:NSEvent.mouseLocation inView:nil];
}
- (void)folder:(NSMenuItem *)item { [self route:@{@"action":@"cwd",@"path":item.representedObject}]; }
- (void)choose:(NSMenuItem *)item {
    BOOL binary=item.tag==1;
    NSOpenPanel *panel=NSOpenPanel.openPanel;
    panel.canChooseDirectories=!binary;panel.canChooseFiles=binary;
    panel.title=binary?@"Choose Codex Executable":@"Working Directory";
    panel.directoryURL=[NSURL fileURLWithPath:_model[@"cwd"] isDirectory:YES];
    NSString *key=_model[@"key"];
    [panel beginSheetModalForWindow:self.window completionHandler:^(NSModalResponse result){
        if (result!=NSModalResponseOK || ![key isEqual:self.model[@"key"]])return;
        if (!binary) [self route:@{@"action":@"cwd",@"path":panel.URL.path}];
        else if ([NSFileManager.defaultManager isExecutableFileAtPath:panel.URL.path]) {
            [NSUserDefaults.standardUserDefaults setObject:panel.URL.path forKey:agentCLI];
            [self route:@{@"action":@"retry"}];
        } else NSBeep();
    }];
}
- (void)automatic:(id)sender {
    [NSUserDefaults.standardUserDefaults removeObjectForKey:agentCLI];
    [self route:@{@"action":@"retry"}];
}
- (void)notify:(id)sender {
    NSUserDefaults *d=NSUserDefaults.standardUserDefaults;
    BOOL enable=![d boolForKey:agentNotifications];
    [d setBool:enable forKey:agentNotifications];
    if (enable) [UNUserNotificationCenter.currentNotificationCenter requestAuthorizationWithOptions:UNAuthorizationOptionAlert completionHandler:^(BOOL granted,__unused NSError *error){
        if(!granted)[d setBool:NO forKey:agentNotifications];
    }];
}
- (void)defaults:(id)sender { [self route:@{@"action":@"defaults"}]; }
- (void)retry:(id)sender { [self route:@{@"action":@"retry"}]; }
- (void)options:(id)sender {
    NSMenu *m=[NSMenu new];
    [m addItemWithTitle:@"Use Choices for New Conversations" action:@selector(defaults:) keyEquivalent:@""].target=self;
    NSMenuItem *notice=[m addItemWithTitle:@"Agent Notifications" action:@selector(notify:) keyEquivalent:@""];
    notice.target=self;notice.state=[NSUserDefaults.standardUserDefaults boolForKey:agentNotifications];
    [m addItem:NSMenuItem.separatorItem];
    [m addItem:[NSMenuItem sectionHeaderWithTitle:@"Codex App Server"]];
    [m addItemWithTitle:@"Reconnect" action:@selector(retry:) keyEquivalent:@""].target=self;
    NSMenuItem *select=[m addItemWithTitle:@"Choose Executable…" action:@selector(choose:) keyEquivalent:@""];
    select.target=self;select.tag=1;
    NSMenuItem *automatic=[m addItemWithTitle:@"Detect Automatically" action:@selector(automatic:) keyEquivalent:@""];
    automatic.target=self;automatic.state=![NSUserDefaults.standardUserDefaults stringForKey:agentCLI].length;
    [m popUpMenuPositioningItem:nil atLocation:NSMakePoint(0,NSHeight(_more.bounds)) inView:_more];
}
@end

void *roam_agent_create(int pane) {
    if(!agentViews){agentViews=[NSMapTable strongToWeakObjectsMapTable];agentEvents=[NSMutableArray array];}
    RoamAgent *agent=[[RoamAgent alloc] initWithFrame:NSMakeRect(0,0,500,500)];
    agent.pane=pane;
    [agentViews setObject:agent forKey:@(pane)];
    [(__bridge NSView *)roam_tile(pane) addSubview:agent];
    return (__bridge void *)agent;
}
const char *roam_agent_executable(void) {
    NSString *path=NSProcessInfo.processInfo.environment[@"ROAM_CODEX_BIN"]?:[NSUserDefaults.standardUserDefaults stringForKey:agentCLI];
    return (path?:@"").UTF8String;
}
const char *roam_agent_event(void) {
    static NSString *last;
    NSDictionary *event=agentEvents.firstObject;
    if(!event)return NULL;
    [agentEvents removeObjectAtIndex:0];
    last=[[NSString alloc]initWithData:[NSJSONSerialization dataWithJSONObject:event options:0 error:nil] encoding:NSUTF8StringEncoding];
    return last.UTF8String;
}
bool roam_agent_visible(void *handle) {
    NSView *view=(__bridge NSView *)handle;
    NSView *tile=view.superview;
    // Tiles conceal immediately while their hide animation is still running.
    BOOL concealed=[tile respondsToSelector:NSSelectorFromString(@"concealed")] &&
        [[tile valueForKey:@"concealed"] boolValue];
    return view.window.isVisible && !view.hiddenOrHasHiddenAncestor && !concealed;
}
void roam_agent_model(void *handle,const unsigned char *bytes,size_t n) {
    NSData *data=[NSData dataWithBytesNoCopy:(void *)bytes length:n freeWhenDone:NO];
    NSDictionary *m=[NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
    if (m) [(__bridge RoamAgent *)handle apply:m];
}
void roam_agent_login(const unsigned char *bytes,size_t n){
    NSURL *url=[NSURL URLWithString:[[NSString alloc]initWithBytes:bytes length:n encoding:NSUTF8StringEncoding]];
    if ([url.scheme isEqual:@"https"]) [NSWorkspace.sharedWorkspace openURL:url];
}
void roam_agent_notify(int pane,const unsigned char *bytes,size_t n) {
    if (![NSUserDefaults.standardUserDefaults boolForKey:agentNotifications] || (NSApp.active && activePane==pane))return;
    UNMutableNotificationContent *content=[UNMutableNotificationContent new];
    content.title=@"Roam · Agent";
    content.body=[[NSString alloc]initWithBytes:bytes length:n encoding:NSUTF8StringEncoding];
    [UNUserNotificationCenter.currentNotificationCenter addNotificationRequest:[UNNotificationRequest requestWithIdentifier:NSUUID.UUID.UUIDString content:content trigger:nil] withCompletionHandler:nil];
}
void roam_agent_command(int pane,int code) {
    RoamAgent *view=[agentViews objectForKey:@(pane)];
    if (code==136) {
        if(!view)view=agentViews.objectEnumerator.nextObject;
        [view.history showFrom:view.window==root().window && !view.hiddenOrHasHiddenAncestor?view.more:root() activity:YES];
    } else if (code==135) [view route:@{@"action":@"history"}];
    else if (code==134) [view route:@{@"action":@"new"}];
    else if (code==137) [view route:@{@"action":@"stop"}];
    else if (code>=77 && code<=79 && view) {
        view.fontScale=code==79?1:MIN(2,MAX(.75,view.fontScale+(code==77?.1:-.1)));
        if(view.model)[view apply:view.model];
    }
}

// Optional, fixture-only native renders for comparing the same conversation across builds.
static BOOL roamCheckAgentRenders(NSDictionary *model) {
    const char *directory=getenv("ROAM_AGENT_RENDERS");
    if (!directory) return YES;
    NSMutableDictionary *sample=[model mutableCopy];
    sample[@"title"]=@"Verify the build";
    sample[@"turns"]=@[@{@"id":@"demo",@"status":@"completed",@"items":@[
        @{@"id":@"q",@"type":@"userMessage",@"content":@[@{@"type":@"text",@"text":@"How can I verify the build locally?"}]},
        @{@"id":@"work",@"type":@"agentMessage",@"phase":@"commentary",@"text":@"I’ll check the workspace."},
        @{@"id":@"a",@"type":@"agentMessage",@"text":@"Run the **workspace tests** from the project root. Add `--locked` to keep dependencies unchanged.\n\n```sh\ncargo nextest run --workspace --locked\n```\n\nThen check the output for failures before packaging."}
    ]}];
    for (NSNumber *width in @[@420,@1120]) for (NSString *theme in @[NSAppearanceNameAqua,NSAppearanceNameDarkAqua]) {
        NSRect rect=NSMakeRect(0,0,width.doubleValue,620);
        NSWindow *window=[[NSWindow alloc] initWithContentRect:rect styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO];
        window.appearance=[NSAppearance appearanceNamed:theme];
        RoamAgent *pane=[[RoamAgent alloc] initWithFrame:rect];
        window.contentView=pane;
        for (NSString *state in @[@"answer",@"draft",@"question",@"empty"]) {
            NSMutableDictionary *display=sample.mutableCopy;
            display[@"key"]=state;
            if ([state isEqual:@"draft"]) {
                display[@"running"]=@YES;
                display[@"draft"]=@"Check the output for warnings.\nThen summarize the result.";
            } else if ([state isEqual:@"question"]) {
                display[@"requests"]=@[@{@"id":@"free", @"method":@"item/tool/requestUserInput",
                    @"params":@{@"questions":@[@{@"id":@"text", @"question":@"Which target should I build?"}]}}];
            } else if ([state isEqual:@"empty"]) {
                display[@"turns"]=@[];
                display[@"title"]=@"New conversation";
                display[@"cwd"]=@"~/dev/roam";
            }
            [pane apply:display];
            [pane layoutSubtreeIfNeeded];
            NSBitmapImageRep *bitmap=[pane bitmapImageRepForCachingDisplayInRect:rect];
            [pane cacheDisplayInRect:rect toBitmapImageRep:bitmap];
            NSString *name=[NSString stringWithFormat:@"%@/%@-%@-%@.png",@(directory),width,theme,state];
            if (![[bitmap representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:name atomically:YES]) return NO;
        }
    }
    return YES;
}

// Exercise actual AppKit geometry, including the second action during a turn.
static BOOL roamCheckComposerLayouts(NSDictionary *model) {
    RoamAgentComposer *view = [RoamAgentComposer new];
    NSMutableDictionary *sample = [model mutableCopy];
    sample[@"usageDetails"] = @{@"tokens":@1, @"contextWindow":@8};
    [view apply:sample];
    if (fabs(view.usageButton.fraction - .125) > .001) return NO;
    NSArray *controls = @[view.attachButton, view.moreButton, view.permissionButton,
        view.modelButton, view.usageButton, view.voiceButton, view.stopButton,
        view.sendButton, view.editorScroll];
    CFTimeInterval start = CACurrentMediaTime();
    NSUInteger count = 0;
    for (NSNumber *running in @[@NO, @YES]) {
        view.state[@"running"] = running;
        for (NSString *draft in @[@"", @"hello", @"first\nsecond"]) {
            [view replaceEditor:draft attachments:@[]];
            for (NSNumber *width in @[@180,@238,@300,@341,@342,@380,@415,@539,@540,@600,@958]) {
                [view setFrameSize:NSMakeSize(width.doubleValue, 240)];
                [view layoutSubtreeIfNeeded];
                count++;
                if (width.intValue >= 342 && view.usageButton.hidden) return NO;
                for (NSView *control in controls) {
                    if (control.hidden) continue;
                    if (!NSContainsRect(view.surface.bounds, control.frame)) return NO;
                    for (NSView *other in controls)
                        if (other != control && !other.hidden && NSIntersectsRect(control.frame, other.frame)) return NO;
                }
            }
        }
    }
    // A short split must keep approval and draft buttons in the scrollable
    // document, including the expanded editor when the user types a newline.
    RoamAgent *pane=[[RoamAgent alloc] initWithFrame:NSMakeRect(0,0,320,208)];
    sample[@"draft"]=@"One\nTwo\nThree";
    sample[@"requests"]=@[@{@"id":@"approval",@"method":@"item/commandExecution/requestApproval",
                            @"params":@{@"command":@"echo test"}}];
    [pane apply:sample];
    [pane layoutSubtreeIfNeeded];
    NSView *document=pane.inputScroll.documentView;
    if (NSHeight(document.bounds)<=NSHeight(pane.inputScroll.bounds) ||
        NSHeight(pane.approval.frame)!=pane.approval.preferredHeight ||
        !NSContainsRect(document.bounds,pane.composer.frame) ||
        NSIntersectsRect(pane.composer.frame,pane.approval.frame)) return NO;
    [document scrollRectToVisible:NSMakeRect(0,NSMaxY(pane.composer.frame)-1,1,1)];
    if (NSMaxY(pane.inputScroll.contentView.bounds)<NSMaxY(pane.composer.frame)-1) return NO;
    [view setFrameSize:NSMakeSize(380,280)];
    [view replaceEditor:@"Hi" attachments:@[]];
    if (![view compactComposer]) return NO;
    [view replaceEditor:@"This draft is wider than the compact editor but still fits in the expanded composer on two lines." attachments:@[]];
    if ([view compactComposer] || view.editorHeight>65 || view.editorHeight<34) return NO;
    [view replaceEditor:@"Hi" attachments:@[]];
    if (![view compactComposer] || view.editorHeight!=34) return NO;
    fprintf(stderr,"M11 checked %lu native composer layouts in %.2f ms\n",
        (unsigned long)count, (CACurrentMediaTime()-start)*1000);
    return YES;
}

// Measure synchronous native work separately from AppKit presentation.
static BOOL roamCheckRichUpdates(void) {
    RoamRichText *view = [RoamRichText new];
    NSString *body = @"**Example**\n```rust\nlet value = 42;\n```\n\n| Type | Meaning |\n| --- | --- |\n| i32 | Signed |\n";
    [view updateText:body scale:1];
    [view heightForWidth:420];
    NSButton *copy = nil;
    for (NSView *child in view.subviews)
        if ([child isKindOfClass:NSButton.class] && [child.accessibilityLabel isEqual:@"Copy code"])
            copy = (NSButton *)child;
    if (!copy) return NO;
    for (int phase=0; phase<2; phase++) {
        NSMutableArray<NSNumber *> *times = [NSMutableArray array];
        for (int i=0; i<32; i++) {
            CFTimeInterval start = CACurrentMediaTime();
            if (!phase) {
                body = [body stringByAppendingString:@"More text. "];
                [view updateText:body scale:1];
            }
            CGFloat height = [view heightForWidth:phase ? 425+i*12 : 420];
            [times addObject:@((CACurrentMediaTime()-start)*1000)];
            if (copy.superview != view || copy.hidden || height <= 0) return NO;
        }
        [times sortUsingSelector:@selector(compare:)];
        fprintf(stderr,"M11 native rich text %s median %.3f ms p95 %.3f ms\n",
            phase ? "resize" : "append",times[16].doubleValue,times[30].doubleValue);
    }
    [view updateText:@"Plain text" scale:1];
    return copy.superview == nil;
}

// Inspect the pixels AppKit actually draws for custom controls. This also
// catches a native cell painting over the borderless button's feedback.
static BOOL roamCheckButtonFeedback(RoamAgentButton *button) {
    BOOL wasHovered=button.hovered;
    NSData *(^render)(BOOL,BOOL)=^(BOOL hover,BOOL press) {
        button.hovered=hover;
        [button highlight:press];
        NSBitmapImageRep *bitmap=[button bitmapImageRepForCachingDisplayInRect:button.bounds];
        [button cacheDisplayInRect:button.bounds toBitmapImageRep:bitmap];
        return [bitmap representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
    };
    NSData *idle=render(NO,NO), *hover=render(YES,NO), *press=render(YES,YES);
    [button highlight:NO];
    button.hovered=wasHovered;
    BOOL ok=idle && hover && press && (button.enabled ?
        (![idle isEqual:hover] && ![hover isEqual:press] && ![idle isEqual:press]) :
        ([idle isEqual:hover] && [hover isEqual:press]));
    if (!ok) fprintf(stderr,"M11 missing or unexpected feedback for %s\n",button.accessibilityLabel.UTF8String);
    return ok;
}

// M11 only. Exercise a list longer than the viewport without changing the
// fixture server's model or sending options to the harness.
static BOOL roamPickerRender(RoamAgentComposer *c, NSString *name) {
    const char *directory=getenv("ROAM_PICKER_RENDERS");
    if (!directory) return YES;
    NSView *view=c.effortPopover.contentView;
    [view layoutSubtreeIfNeeded];
    NSBitmapImageRep *bitmap=[view bitmapImageRepForCachingDisplayInRect:view.bounds];
    [view cacheDisplayInRect:view.bounds toBitmapImageRep:bitmap];
    NSString *mode=[view.effectiveAppearance bestMatchFromAppearancesWithNames:@[NSAppearanceNameAqua,NSAppearanceNameDarkAqua]];
    NSString *path=[NSString stringWithFormat:@"%@/%@%@.png",@(directory),name,[mode isEqual:NSAppearanceNameDarkAqua] ? @"-dark" : @""];
    return [[bitmap representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:path atomically:YES];
}

static NSEvent *roamCheckKey(NSWindow *window, unsigned short code, NSString *chars) {
    return [NSEvent keyEventWithType:NSEventTypeKeyDown location:NSZeroPoint modifierFlags:0
        timestamp:NSProcessInfo.processInfo.systemUptime windowNumber:window.windowNumber context:nil
        characters:chars charactersIgnoringModifiers:chars isARepeat:NO keyCode:code];
}

static BOOL roamCheckComposerSuggestions(RoamAgentComposer *c) {
    [c setComposerSuggestions:@[@{@"kind":@"skill",@"title":@"one"},@{@"kind":@"skill",@"title":@"two"}]
                         range:NSMakeRange(0,0) prefix:@"$"];
    [c.window.contentView layoutSubtreeIfNeeded];
    RoamComposerList *list=c.suggestView;
    NSArray *rows=list.subviews.copy;
    if (rows.count!=2) return NO;
    RoamComposerButton *first=rows[0], *second=rows[1];
    BOOL ok=list.activeRow==first && first.selectedTint;
    [list pointAtWindowPosition:[second convertPoint:NSMakePoint(20,14) toView:nil]];
    ok &= list.activeRow==second && second.hovered && !first.selectedTint && !first.hovered;
    ok &= roamCheckButtonFeedback(second);
    [c.editor keyDown:roamCheckKey(c.window,125,@"\uf701")];
    ok &= list.activeRow==first && first.selectedTint && !second.hovered && !second.selectedTint &&
          [rows isEqualToArray:list.subviews] && c.window.firstResponder==c.editor;
    [c.editor keyDown:roamCheckKey(c.window,53,@"\033")];
    ok &= list.hidden && !list.activeRow && c.window.firstResponder==c.editor;
    if (!ok) fprintf(stderr,"M11 completion highlight or editor focus mismatch\n");
    return ok;
}

static BOOL roamCheckModelPicker(RoamAgentComposer *c) {
    NSDictionary *saved=c.state.copy;
    NSMutableDictionary *sample=saved.mutableCopy;
    NSMutableArray *models=[NSMutableArray new];
    for (NSString *name in @[@"GPT-6.3 Astra",@"GPT-6.3 Sol",@"GPT-6.2 Astra",@"GPT-6.2 Sol",
                             @"GPT-6.1 Terra",@"GPT-6.1 Sol",@"GPT-6 Astra",@"GPT-6 Sol",
                             @"GPT-6 Luna",@"GPT-5.6 Luna"]) {
        NSMutableDictionary *model=[saved[@"models"][0] mutableCopy];
        model[@"model"]=model[@"id"]=model[@"displayName"]=name;
        [models addObject:model];
    }
    models[0][@"additionalSpeedTiers"]=@[@"fast"];
    sample[@"models"]=models;
    sample[@"model"]=models[0][@"id"];
    sample[@"effort"]=@"low";
    [c apply:sample];
    NSWindow *panel=c.effortPopover;
    NSScrollerStyle originalStyle=c.modelListScroll.scrollerStyle;
    NSAppearance *originalAppearance=panel.appearance;
    void (^submit)(NSDictionary *)=c.submit;
    __block NSDictionary *selection=nil;
    c.submit=^(NSDictionary *event) { if ([event[@"action"] isEqual:@"options"]) selection=event; };
    BOOL ok=YES;
    for (NSNumber *y in @[@14,@40]) {
        BOOL overlay=y.intValue==40;
        panel.appearance=[NSAppearance appearanceNamed:overlay ? NSAppearanceNameDarkAqua : NSAppearanceNameAqua];
        c.modelListScroll.scrollerStyle=overlay ? NSScrollerStyleOverlay : NSScrollerStyleLegacy;
        ok &= roamPickerRender(c,@"effort");
        for (RoamAgentButton *button in @[c.chooseModel,c.speedToggle,c.resetEffort,c.persistentButton])
            ok &= roamCheckButtonFeedback(button);
        if (!c.speedToggle.enabled || ![c.chooseModel.accessibilityLabel containsString:@"Light"] ||
            ![c.chooseModel.accessibilityLabel containsString:c.chooseModel.title]) ok=NO;
        c.chooseModel.hovered=YES;
        ok &= roamPickerRender(c,@"effort-hover");
        [c.chooseModel highlight:YES];
        ok &= roamPickerRender(c,@"effort-pressed");
        [c.chooseModel highlight:NO];
        c.chooseModel.hovered=NO;
        RoamComposerList *list=c.modelList;
        if (!roamCheckButtonClick(c.chooseModel,y.doubleValue) || c.modelContent.hidden ||
            list.subviews.count!=models.count || panel.firstResponder!=list.subviews.firstObject) {
            fprintf(stderr,"M11 model picker did not open at y=%.0f\n",y.doubleValue);
            ok=NO;
            break;
        }
        NSClipView *clip=c.modelListScroll.contentView;
        ok &= roamPickerRender(c,@"models-selected");
        NSScroller *scroller=c.modelListScroll.verticalScroller;
        CGFloat margin=NSMinX(scroller.frame)-NSMaxX([list.subviews.firstObject frame]);
        if (NSWidth(scroller.frame)<=0 || margin<4 || clip.bounds.size.height>=list.bounds.size.height) ok=NO;
        NSPoint stationary=[list convertPoint:NSMakePoint(32,17) toView:nil];
        [list pointAtWindowPosition:stationary];
        if (list.activeRow!=list.subviews.firstObject) ok=NO;
        [clip scrollToPoint:NSMakePoint(0,NSHeight(list.bounds)-NSHeight(clip.bounds))];
        [c.modelListScroll reflectScrolledClipView:clip];
        [list pointAtWindowPosition:stationary];
        if (list.activeRow!=list.subviews[3]) ok=NO;
        for (RoamModelRow *row in list.subviews) {
            if (!NSIntersectsRect(row.frame,list.visibleRect)) continue;
            NSPoint location=[list convertPoint:NSMakePoint(32,NSMidY(row.frame)) toView:nil];
            [list mouseMoved:[NSEvent mouseEventWithType:NSEventTypeMouseMoved location:location modifierFlags:0
                timestamp:NSProcessInfo.processInfo.systemUptime windowNumber:panel.windowNumber context:nil
                eventNumber:0 clickCount:0 pressure:0]];
            if (list.activeRow!=row || !row.hovered || NSMaxX(row.frame)>NSMinX(scroller.frame)-4) ok=NO;
            for (RoamModelRow *other in list.subviews)
                if (other!=row && (other.hovered || other.selectedTint)) ok=NO;
        }
        ok &= roamCheckButtonFeedback(list.activeRow);
        ok &= roamPickerRender(c,@"models-scrolled");
        [list.activeRow highlight:YES];
        ok &= roamPickerRender(c,@"models-pressed");
        [list.activeRow highlight:NO];
        if (overlay) {
            [panel sendEvent:roamCheckKey(panel,126,@"\uf700")]; // Up from the last hovered row.
            if (list.activeRow!=list.subviews[8] || !list.activeRow.selectedTint || list.activeRow.hovered) ok=NO;
            // A background catalog refresh can reorder models before Return.
            sample[@"models"]=models.reverseObjectEnumerator.allObjects;
            [c apply:sample];
            [panel sendEvent:roamCheckKey(panel,36,@"\r")];
            if (![selection[@"model"] isEqual:models[8][@"id"]] || ![c.chooseModel.title isEqual:selection[@"model"]]) ok=NO;
        } else {
            [list pointAtWindowPosition:NSMakePoint(-1,-1)];
            if (list.activeRow) ok=NO;
            if (!roamCheckButtonClick(c.modelBack,16) || !c.modelContent.hidden) { ok=NO; break; }
            // The space between the two labels belongs to the same button.
            if (!roamCheckButtonClick(c.chooseModel,28) || c.modelContent.hidden ||
                !roamCheckButtonClick((NSButton *)list.subviews[4],17) ||
                ![selection[@"model"] isEqual:models[4][@"id"]]) ok=NO;
            selection=nil;
            [c apply:sample];
        }
        if (!c.modelContent.hidden || c.effortContent.hidden) ok=NO;
    }
    c.submit=submit;
    panel.appearance=originalAppearance;
    c.modelListScroll.scrollerStyle=originalStyle;
    [c apply:saved];
    if (!ok) fprintf(stderr,"M11 picker hit testing or scroll feedback failed\n");
    else fprintf(stderr,"M11 verified both picker labels and exclusive hover across ten models\n");
    return ok;
}

// Exercise the native editor and controls only in the isolated loopback fixture.
bool roam_agent_probe(int pane,int code) {
    if (!getenv("ROAM_CHECK_M11") || !getenv("ROAM_CHECK_URL") || !getenv("ROAM_FIXTURE_DIR"))return false;
    const char *binary=getenv("ROAM_CODEX_BIN");
    if (!binary || ![@(binary) hasSuffix:@"/scripts/fixtures/codex"]) return false;
    RoamAgent *a=[agentViews objectForKey:@(pane)];
    if(!a || !a.model)return false;
    RoamAgentComposer *c=a.composer;
    if(code==0)return ![a.model[@"disabled"] boolValue] && NSHeight(c.frame)>0 && NSHeight(a.timeline.frame)>0;
    if(code==1)return [a.approval preferredHeight]>0 && [a.model[@"requests"] count]>0;
    if(code==2)return [c.editor.string isEqual:@"Saved draft"];
    if(code==3)return [a.model[@"connected"] boolValue]==NO;
    if(code==4)return [a.model[@"threadId"] isEqual:@"child-1"];
    if(code==5)return [a.model[@"queue"] count]==1;
    if(code==6)return [a.model[@"threadId"] isEqual:@"test-1"];
    if(code==7)return [a.model[@"turns"] count]>=2;
    if(code==8)return [a.model[@"queue"] count]==0 && ![a.model[@"running"] boolValue];
    if(code==9)return [a.model[@"state"] isEqual:@"Working"];
    if(code==20 || code==21) {
        NSDictionary *q=[a.model[@"requests"] firstObject];
        if(!q)return false;
        NSDictionary *result=code==20?@{@"decision":@"accept"}:@{@"answers":@{@"choice":@{@"answers":@[@"First"]}}};
        [a route:@{@"action":@"answer",@"id":q[@"id"],@"result":result}];return true;
    }
    if(code==22){[a route:@{@"action":@"open",@"threadId":@"child-1"}];return true;}
    if(code==23){[a route:@{@"action":@"resume",@"threadId":@"test-1"}];return true;}
    if(code==24){[a route:@{@"action":@"retry"}];return true;}
    if(code==28) { extern bool roam_check_agent_keys(int); return roam_check_agent_keys(pane); }
    if(code==29)return [RoamAgentApproval exerciseQuestionControls];
    if(code==31)return [a.more isKindOfClass:RoamAgentButton.class] && roamCheckAgentRenders(a.model) &&
        roamCheckComposerLayouts(a.model) && roamCheckRichUpdates();
    if(code==30) {
        RoamRichText *table=[[RoamRichText alloc] initWithFrame:NSZeroRect];
        [table updateText:@"| **Type | Meaning** |\n| --- | --- |\n| Rust | Slice |" scale:1];
        [table heightForWidth:640];
        NSTextView *text=(NSTextView *)table.subviews.firstObject;
        return [text isKindOfClass:NSTextView.class] && [text.string containsString:@"Meaning"] &&
            ![text.string containsString:@"**"] && [RoamAgentTimeline exerciseFollow] && [RoamAgentTimeline exerciseHistory];
    }
    if(code==25){[a route:@{@"action":@"cwd",@"path":@"/private/tmp"}];return true;}
    if(code==26)return [a.model[@"cwd"] isEqual:@"/private/tmp"];
    if(code==27) {
        RoamTile *tile=(RoamTile *)a.superview;
        if(!a.clipsToBounds || !tile.header || NSMinY(a.frame)<30 || !tile.controls.count) return false;
        NSMutableArray *views=[NSMutableArray arrayWithObject:a.timeline];
        BOOL rich=NO, codeBlock=NO, bubble=NO, actions=NO;
        while(views.count) {
            NSView *v=views.lastObject;
            [views removeLastObject];
            if([v isKindOfClass:RoamTLRow.class] && ((RoamTLRow *)v).responseButtons.count==3) {
                RoamTLRow *row=(RoamTLRow *)v;
                [row showActions:YES];
                actions=!row.messageCopy.hidden && !row.responseButtons.lastObject.hidden &&
                    NSMaxX(row.responseButtons.lastObject.frame)<=NSWidth(row.bounds)+0.01;
                [row showActions:NO];
            }
            if([v isKindOfClass:RoamRichText.class] && NSHeight(v.frame)>100) rich=YES;
            if([v isKindOfClass:NSButton.class] && [v.accessibilityLabel isEqual:@"Copy code"]) codeBlock=YES;
            if([v isKindOfClass:RoamTLRow.class] && [((RoamTLRow *)v).descriptor[@"body"] isEqual:@"question"])
                bubble=NSWidth(((RoamTLRow *)v).bubble)<150;
            [views addObjectsFromArray:v.subviews];
        }
        return rich && codeBlock && bubble && actions;
    }
    if(code<10 || code>19 || !c.editor.editable)return false;
    if(code==10) {
        // Exercise the real responder and Core Animation layers in the visible pane.
        [c focusEditor];
        if (c.window.firstResponder!=c.editor || !roamCheckComposerSuggestions(c)) return false;
        NSString *draft=c.editor.string.copy;
        CGFloat previous=c.preferredHeight;
        [c replaceEditor:@"one\ntwo\nthree\nfour\nfive" attachments:@[]];
        CAAnimation *growth=[c.backdrop.layer animationForKey:@"roam.transform"];
        BOOL motion=roamChatMotion()>0 && c.window.visible;
        BOOL grew=c.preferredHeight>previous && (growth!=nil)==motion &&
            (!motion || fabs(growth.duration-roamChatMotion()*.72)<.001);
        [c replaceEditor:draft attachments:@[]];
        if (!grew || c.preferredHeight!=previous || c.window.firstResponder!=c.editor) {
            fprintf(stderr,"M11 composer motion mismatch, expected %d, duration %.3f\n",motion,growth.duration);
            return false;
        }
        fprintf(stderr,"M11 composer growth %.3f s, focus retained\n",growth.duration);
        // A second harness can supply unrelated labels, IDs and no help link.
        RoamAgentComposer *other=[[RoamAgentComposer alloc] initWithFrame:c.frame];
        other.state=[@{@"permission":@"inspect",@"permissionMenu":@{@"title":@"Access",
            @"choices":@[@{@"id":@"inspect",@"title":@"Inspect",@"detail":@"View files"}]}} mutableCopy];
        NSMenuItem *custom=[[other permissionChoices] itemWithTitle:@"Inspect"];
        if(!custom || custom.state!=NSControlStateValueOn || ![custom.subtitle isEqual:@"View files"]) return false;
        NSMenu *permissions=[c permissionChoices];
        NSInteger ask=[permissions indexOfItemWithTitle:@"Ask for approval"];
        if(ask<0 || ![permissions itemAtIndex:ask].subtitle.length) return false;
        [permissions performActionForItemAtIndex:ask];
        if(![c.permissionButton.title isEqual:@"Ask for approval"] ||
           [c permissionChoices].itemArray[ask].state!=NSControlStateValueOn) return false;
        for (RoamAgentButton *button in @[c.attachButton,c.modelButton,c.usageButton,c.voiceButton,c.sendButton,c.permissionButton])
            if (!button.hidden && !roamCheckButtonFeedback(button)) return false;
        [c usageMenu:c.usageButton];
        RoamComposerButton *usageAnchor=[c visibleAnchor:c.usageButton];
        if (!c.usagePopover.shown || c.usagePopover.anchor!=usageAnchor || !usageAnchor.selectedTint) return false;
        [c effortMenu:c.modelButton];
        RoamComposerButton *anchor=[c visibleAnchor:c.modelButton];
        if (!c.effortPopover.shown || c.usagePopover.shown || c.effortLevels.count!=4 ||
            c.effortPopover.anchor!=anchor || !anchor.selectedTint ||
            (anchor!=usageAnchor && usageAnchor.selectedTint)) return false;
        NSSize original=c.frame.size;
        [c setFrameSize:NSMakeSize(238,original.height)];
        RoamComposerButton *compact=[c visibleAnchor:c.modelButton];
        BOOL followed=c.modelButton.hidden && !compact.hidden && c.effortPopover.anchor==compact && compact.selectedTint;
        [c setFrameSize:original];
        if (!followed || c.effortPopover.anchor!=anchor || !anchor.selectedTint ||
            (anchor!=compact && compact.selectedTint)) {
            fprintf(stderr,"M11 picker did not follow its visible anchor across a resize\n");
            return false;
        }
        if (!roamCheckModelPicker(c)) return false;
        [c modelMenu:nil];
        NSResponder *current=c.effortPopover.firstResponder;
        if (![current isKindOfClass:RoamModelRow.class] || ![(RoamModelRow *)current selectedTint]) return false;
        [c showEffortContent];
        if (!c.modelContent.hidden || c.effortContent.hidden) return false;
        [c adjustEffort:c.persistentButton];
        if(![c.chooseModel.effort isEqual:@"Persistent"]) return false;
        [c adjustEffort:c.resetEffort];
        if(![c.chooseModel.effort isEqual:@"Medium"] || c.resetEffort.enabled ||
           !roamCheckButtonFeedback(c.resetEffort)) return false;
        // Exercise the real popover hit target and verify preview vs commit.
        RoamEffortSlider *slider=c.effortSlider;
        NSWindow *window=slider.window;
        if (!window) return false;
        NSEvent *(^pointer)(NSEventType,CGFloat)=^NSEvent *(NSEventType type,CGFloat fraction) {
            NSPoint p=[slider convertPoint:NSMakePoint(NSWidth(slider.bounds)*fraction,NSMidY(slider.bounds)) toView:nil];
            return [NSEvent mouseEventWithType:type location:p modifierFlags:0 timestamp:NSProcessInfo.processInfo.systemUptime
                windowNumber:window.windowNumber context:nil eventNumber:0 clickCount:1 pressure:1];
        };
        NSEvent *down=pointer(NSEventTypeLeftMouseDown,.35);
        NSView *rootView=window.contentView;
        if ([rootView hitTest:[rootView.superview convertPoint:down.locationInWindow fromView:nil]]!=slider) return false;
        [window sendEvent:down];
        [window sendEvent:pointer(NSEventTypeLeftMouseDragged,.65)];
        BOOL preview=[c.chooseModel.effort isEqual:@"High"] && [c.modelButton.suffix isEqual:@"Medium"];
        [window sendEvent:pointer(NSEventTypeLeftMouseUp,.65)];
        if (!preview) return false;
        [NSApp sendEvent:roamCheckKey(c.effortPopover,53,@"\033")];
        if (![c.modelButton.suffix isEqual:@"High"] || c.effortPopover.shown ||
            c.effortPopover.anchor || anchor.selectedTint) {
            fprintf(stderr,"M11 Escape did not dismiss the picker cleanly\n");
            return false;
        }
    }
    NSString *text=@[@"approve",@"question",@"hold",@"next",@"steer",@"child",@"Saved draft",@"disconnect",@"after",@"Show a Rust example"][code-10];
    [c.editor setSelectedRange:NSMakeRange(0,c.editor.string.length)];
    [c.editor insertText:text replacementRange:c.editor.selectedRange];
    if(code!=16) {
        if(!c.sendButton.enabled)return false;
        if(code==14)[NSApp sendAction:c.sendButton.action to:c from:c];
        else [c.sendButton performClick:nil];
    }
    return true;
}
