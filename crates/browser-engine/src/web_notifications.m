// CEF 158 binds its in-process banner provider to NSUserNotificationCenter.
// macOS rejects legacy delivery after an app adopts UNUserNotificationCenter.
// Keep Chromium's origin, permission checks and action delegate, and translate
// only its desktop banner transport. No web script or IPC bridge is involved.
#import <objc/runtime.h>
#import <UserNotifications/UserNotifications.h>

// The compatibility boundary must use the same deprecated types as CEF.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"

@interface RoamBannerResponse : NSObject
@property(copy) NSDictionary *userInfo;
@property NSUserNotificationActivationType activationType;
@end
@implementation RoamBannerResponse
@end

@interface RoamBanners : NSObject <UNUserNotificationCenterDelegate>
@property(atomic, weak) id<NSUserNotificationCenterDelegate> delegate;
@end

@implementation RoamBanners {
    NSMutableDictionary<NSString *, NSUserNotification *> *_live;
    NSMutableOrderedSet<NSString *> *_order;
}
- (instancetype)init {
    if ((self = [super init])) {
        _live = [NSMutableDictionary dictionary];
        _order = [NSMutableOrderedSet orderedSet];
    }
    return self;
}
- (NSArray *)deliveredNotifications {
    @synchronized (self) { return _live.allValues; }
}
- (void)removeDeliveredNotification:(NSUserNotification *)note {
    @synchronized (self) {
        if (_live[note.identifier] != note) return;
        [_live removeObjectForKey:note.identifier];
        [_order removeObject:note.identifier];
        [UNUserNotificationCenter.currentNotificationCenter
            removeDeliveredNotificationsWithIdentifiers:@[note.identifier]];
    }
}
- (void)removeAllDeliveredNotifications {
    @synchronized (self) {
        [UNUserNotificationCenter.currentNotificationCenter
            removeDeliveredNotificationsWithIdentifiers:_live.allKeys];
        [_live removeAllObjects];
        [_order removeAllObjects];
    }
}
- (void)deliverNotification:(NSUserNotification *)note {
    if (!note.identifier.length) return;
    UNMutableNotificationContent *content = [UNMutableNotificationContent new];
    content.title = note.title ?: @"";
    content.subtitle = note.subtitle ?: @"";
    content.body = note.informativeText ?: @"";
    UNNotificationRequest *request = [UNNotificationRequest requestWithIdentifier:note.identifier
        content:content trigger:nil];
    @synchronized (self) {
        // Notification Center can discard banners without a callback. Bound
        // retained metadata even if a site continuously posts unique tags.
        [_order removeObject:note.identifier];
        if (_order.count >= 128) [self removeDeliveredNotification:_live[_order.firstObject]];
        [_order addObject:note.identifier];
        note.contentImage = nil;
        _live[note.identifier] = note;
        [UNUserNotificationCenter.currentNotificationCenter addNotificationRequest:request
            withCompletionHandler:^(NSError *error) {
                if (error) {
                    [self removeDeliveredNotification:note];
                    NSLog(@"Roam notification delivery failed (%ld)", (long)error.code);
                }
            }];
    }
}
- (void)userNotificationCenter:(UNUserNotificationCenter *)center
       willPresentNotification:(UNNotification *)notification
         withCompletionHandler:(void (^)(UNNotificationPresentationOptions))done {
    done(UNNotificationPresentationOptionBanner | UNNotificationPresentationOptionList);
}
- (void)userNotificationCenter:(UNUserNotificationCenter *)center
        didReceiveNotificationResponse:(UNNotificationResponse *)response
         withCompletionHandler:(void (^)(void))done {
    NSString *key = response.notification.request.identifier;
    NSUserNotification *note;
    @synchronized (self) {
        note = _live[key];
        [_live removeObjectForKey:key];
        [_order removeObject:key];
    }
    id<NSUserNotificationCenterDelegate> delegate = self.delegate;
    if (note && [delegate respondsToSelector:@selector(userNotificationCenter:didActivateNotification:)]) {
        // Chromium reads these two public properties for body clicks.
        RoamBannerResponse *event = [RoamBannerResponse new];
        event.userInfo = note.userInfo;
        event.activationType = [response.actionIdentifier isEqual:UNNotificationDefaultActionIdentifier]
            ? NSUserNotificationActivationTypeContentsClicked : NSUserNotificationActivationTypeNone;
        [delegate userNotificationCenter:(id)self didActivateNotification:(id)event];
    }
    done();
}
@end

static void installWebBanners(void) {
    // All of Roam's other notification producers already use UserNotifications.
    // Only the browser process needs the legacy entry point, never CEF helpers.
    static RoamBanners *banners;
    if (banners) return;
    Method factory = class_getClassMethod(NSUserNotificationCenter.class,
                                          @selector(defaultUserNotificationCenter));
    if (!factory) return;
    banners = [RoamBanners new];
    UNUserNotificationCenter.currentNotificationCenter.delegate = banners;
    method_setImplementation(factory, imp_implementationWithBlock(^id(__unused id receiver) {
        return banners;
    }));
}
#pragma clang diagnostic pop
