//! Translate CEF's legacy macOS banners to UserNotifications. Chromium still
//! owns origin permissions, notification metadata and activation handling.
use std::sync::{Mutex, Once, OnceLock};

use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{AnyThread, DefinedClass, define_class, msg_send, sel};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSString};

#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {
    static UNNotificationDefaultActionIdentifier: &'static NSString;
}

struct State {
    delegate: Weak<AnyObject>,
    // In insertion order, with at most 128 retained notifications.
    live: Vec<(String, Retained<AnyObject>)>,
}

// SAFETY: Access to the weak reference and retained notifications is serialized
// by the mutex. The notifications are immutable once delivered, and Objective-C
// retain/release and weak operations are thread-safe.
unsafe impl Send for State {}

define_class!(
    #[unsafe(super(NSObject))]
    #[ivars = Mutex<State>]
    struct WebBanners;

    unsafe impl NSObjectProtocol for WebBanners {}

    impl WebBanners {
        #[unsafe(method(setDelegate:))]
        fn set_delegate(&self, delegate: Option<&AnyObject>) {
            self.ivars().lock().unwrap().delegate = delegate.map(Weak::new).unwrap_or_default();
        }

        #[unsafe(method_id(delegate))]
        fn delegate(&self) -> Option<Retained<AnyObject>> {
            self.ivars().lock().unwrap().delegate.load()
        }

        #[unsafe(method_id(deliveredNotifications))]
        fn delivered(&self) -> Retained<NSArray> {
            let state = self.ivars().lock().unwrap();
            let notes: Vec<_> = state.live.iter().map(|(_, note)| &**note).collect();
            NSArray::from_slice(&notes)
        }

        #[unsafe(method(removeDeliveredNotification:))]
        fn remove(&self, note: &AnyObject) {
            let Some(key) = identifier(note) else { return };
            self.remove_if_current(&key, note);
        }

        #[unsafe(method(removeAllDeliveredNotifications))]
        fn remove_all(&self) {
            let Some(center) = center() else { return };
            let mut state = self.ivars().lock().unwrap();
            let keys: Vec<_> = state.live.iter().map(|(key, _)| NSString::from_str(key)).collect();
            let keys = NSArray::from_retained_slice(&keys);
            // SAFETY: The center accepts an array of notification identifiers.
            unsafe { let _: () = msg_send![&*center, removeDeliveredNotificationsWithIdentifiers: &*keys]; }
            state.live.clear();
        }

        #[unsafe(method(deliverNotification:))]
        fn deliver(&self, note: &AnyObject) {
            let Some(key) = identifier(note) else { return };
            let Some(center) = center() else { return };
            let Some(content_class) = AnyClass::get(c"UNMutableNotificationContent") else { return };
            let Some(request_class) = AnyClass::get(c"UNNotificationRequest") else { return };
            // SAFETY: These are the UserNotifications content and request APIs.
            let request: Retained<AnyObject> = unsafe {
                let content: Retained<AnyObject> = msg_send![content_class, new];
                let title: Option<Retained<NSString>> = msg_send![note, title];
                let subtitle: Option<Retained<NSString>> = msg_send![note, subtitle];
                let body: Option<Retained<NSString>> = msg_send![note, informativeText];
                let empty = NSString::from_str("");
                let _: () = msg_send![&*content, setTitle: title.as_deref().unwrap_or(&empty)];
                let _: () = msg_send![&*content, setSubtitle: subtitle.as_deref().unwrap_or(&empty)];
                let _: () = msg_send![&*content, setBody: body.as_deref().unwrap_or(&empty)];
                let id = NSString::from_str(&key);
                msg_send![request_class, requestWithIdentifier: &*id, content: &*content, trigger: None::<&AnyObject>]
            };
            // SAFETY: Retain the CEF notification while its banner is live.
            let retained = unsafe { Retained::retain(note as *const AnyObject as *mut AnyObject) }.unwrap();
            // Keep the original note alive through completion, so identity checks
            // cannot mistake an address reused by a later notification.
            let live_key = key.clone();
            let note = ThreadRetained(retained);
            let live_note = note.0.clone();
            let completion: RcBlock<dyn Fn(*mut AnyObject)> = RcBlock::new(move |error: *mut AnyObject| {
                if !error.is_null() {
                    if let Some(banners) = banners() {
                        banners.remove_if_current(&key, &note.0);
                    }
                    // SAFETY: A non-null completion argument is an NSError.
                    let code: isize = unsafe { msg_send![error, code] };
                    eprintln!("Roam notification delivery failed ({code})");
                }
            });
            {
                let mut state = self.ivars().lock().unwrap();
                state.live.retain(|(id, _)| id != &live_key);
                if state.live.len() >= 128 {
                    let (old, _) = state.live.remove(0);
                    remove_from_center(&old);
                }
                // SAFETY: CEF's legacy notification supports setContentImage:.
                unsafe { let _: () = msg_send![&*live_note, setContentImage: None::<&AnyObject>]; }
                state.live.push((live_key, live_note));
                // SAFETY: The center copies the escaping completion block.
                unsafe { let _: () = msg_send![&*center, addNotificationRequest: &*request, withCompletionHandler: &*completion]; }
            }
        }

        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(&self, _center: &AnyObject, _notification: &AnyObject, done: &block2::Block<dyn Fn(usize)>) {
            // Banner | List, matching the modern presentation options.
            done.call((16 | 8,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(&self, _center: &AnyObject, response: &AnyObject, done: &block2::Block<dyn Fn()>) {
            // SAFETY: The response carries a notification and its request identifier.
            let (key, action): (Option<Retained<NSString>>, Option<Retained<NSString>>) = unsafe {
                let notification: Retained<AnyObject> = msg_send![response, notification];
                let request: Retained<AnyObject> = msg_send![&*notification, request];
                (msg_send![&*request, identifier], msg_send![response, actionIdentifier])
            };
            if let Some(key) = key {
                let key = key.to_string();
                let (note, delegate) = {
                    let mut state = self.ivars().lock().unwrap();
                    let note = state.live.iter().position(|(id, _)| id == &key)
                        .map(|index| state.live.remove(index).1);
                    (note, state.delegate.load())
                };
                if let (Some(note), Some(delegate)) = (note, delegate) {
                    // SAFETY: Chromium advertises this legacy delegate selector.
                    let responds: objc2::runtime::Bool = unsafe {
                        msg_send![&*delegate, respondsToSelector: sel!(userNotificationCenter:didActivateNotification:)]
                    };
                    if responds.as_bool() {
                        // SAFETY: The legacy delegate reads userInfo and activationType.
                        let (info, is_default): (Option<Retained<AnyObject>>, bool) = unsafe {
                            let info = msg_send![&*note, userInfo];
                            let default_action = UNNotificationDefaultActionIdentifier;
                            let matches = action.as_deref().is_some_and(|action| {
                                let matches: objc2::runtime::Bool = msg_send![action, isEqual: default_action];
                                matches.as_bool()
                            });
                            (info, matches)
                        };
                        let event = BannerResponse::new(info, if is_default { 1 } else { 0 });
                        // SAFETY: This is the selector checked above, with the
                        // same receiver and public properties as the legacy event.
                        unsafe { let _: () = msg_send![&*delegate, userNotificationCenter: self, didActivateNotification: &*event]; }
                    }
                }
            }
            done.call(());
        }
    }
);

/// Retain a notification across a UserNotifications completion on any queue.
struct ThreadRetained(Retained<AnyObject>);
// SAFETY: The retained legacy notification is immutable after delivery. Only
// reference-counting and identity comparisons occur on the completion queue.
unsafe impl Send for ThreadRetained {}

impl WebBanners {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(Mutex::new(State {
            delegate: Weak::default(),
            live: Vec::new(),
        }));
        // SAFETY: NSObject initializes the allocated subclass.
        unsafe { msg_send![super(this), init] }
    }

    fn remove_if_current(&self, key: &str, note: &AnyObject) {
        let mut state = self.ivars().lock().unwrap();
        if let Some(index) = state
            .live
            .iter()
            .position(|(id, current)| id == key && std::ptr::eq(&**current, note))
        {
            state.live.remove(index);
            remove_from_center(key);
        }
    }
}

struct ResponseIvars {
    info: Option<Retained<AnyObject>>,
    activation: isize,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[ivars = ResponseIvars]
    struct BannerResponse;

    unsafe impl NSObjectProtocol for BannerResponse {}

    impl BannerResponse {
        #[unsafe(method_id(userInfo))]
        fn user_info(&self) -> Option<Retained<AnyObject>> {
            self.ivars().info.clone()
        }

        #[unsafe(method(activationType))]
        fn activation_type(&self) -> isize {
            self.ivars().activation
        }
    }
);

impl BannerResponse {
    fn new(info: Option<Retained<AnyObject>>, activation: isize) -> Retained<Self> {
        let this = Self::alloc().set_ivars(ResponseIvars { info, activation });
        // SAFETY: NSObject initializes the allocated subclass.
        unsafe { msg_send![super(this), init] }
    }
}

fn identifier(note: &AnyObject) -> Option<String> {
    // SAFETY: CEF supplies an NSUserNotification.
    let id: Option<Retained<NSString>> = unsafe { msg_send![note, identifier] };
    id.map(|id| id.to_string()).filter(|id| !id.is_empty())
}

fn center() -> Option<Retained<AnyObject>> {
    let class = AnyClass::get(c"UNUserNotificationCenter")?;
    // SAFETY: The framework exposes its shared notification center here.
    unsafe { msg_send![class, currentNotificationCenter] }
}

fn remove_from_center(key: &str) {
    let Some(center) = center() else { return };
    let key = NSString::from_str(key);
    let keys = NSArray::from_slice(&[&*key]);
    // SAFETY: The center accepts an array of notification identifiers.
    unsafe {
        let _: () = msg_send![&*center, removeDeliveredNotificationsWithIdentifiers: &*keys];
    }
}

// The singleton is deliberately retained for the process lifetime, as the
// Objective-C factory and notification center may call it from any queue.
static BANNERS: OnceLock<usize> = OnceLock::new();
static INSTALL: Once = Once::new();

fn banners() -> Option<&'static WebBanners> {
    let ptr = *BANNERS.get()? as *const WebBanners;
    // SAFETY: BANNERS owns a process-lifetime retain of this WebBanners.
    Some(unsafe { &*ptr })
}

unsafe extern "C-unwind" fn factory(_receiver: *mut AnyObject, _selector: Sel) -> *mut AnyObject {
    BANNERS.get().copied().unwrap_or_default() as *mut AnyObject
}

pub(super) fn install_web_banners() {
    INSTALL.call_once(|| {
        let Some(class) = AnyClass::get(c"NSUserNotificationCenter") else {
            return;
        };
        let Some(method) = class.class_method(sel!(defaultUserNotificationCenter)) else {
            return;
        };
        let Some(center) = center() else { return };
        let instance = WebBanners::new();
        let ptr = Retained::into_raw(instance) as usize;
        let _ = BANNERS.set(ptr);
        let banners = banners().unwrap();
        // SAFETY: The singleton implements both UNUserNotificationCenter
        // delegate callbacks and remains retained for the process lifetime.
        unsafe {
            let _: () = msg_send![&*center, setDelegate: banners];
        }
        // SAFETY: The replacement has the Objective-C class-method ABI and
        // returns the same non-owning singleton expected by CEF.
        unsafe {
            let imp: Imp = std::mem::transmute(
                factory as unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject,
            );
            method.set_implementation(imp);
        }
    });
}
