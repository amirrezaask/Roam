use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::{CString, c_char, c_void};
use std::sync::Mutex;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{MainThreadOnly, class, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertSecondButtonReturn, NSAlertStyle, NSAppearanceCustomization,
    NSBackingStoreType, NSBezelStyle, NSBorderType, NSBox, NSBoxType, NSButton, NSColor,
    NSControlStateValueOff, NSControlStateValueOn, NSFont, NSLineBreakMode, NSModalResponseCancel,
    NSScrollView, NSTextField, NSTextView, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};
use serde_json::{Value, json};

use super::{font, mtm, root};

// Link the framework before looking up UNUserNotificationCenter.
#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

#[repr(C)]
pub struct PermissionResult {
    id: u64,
    allow: bool,
}

#[derive(Default)]
struct State {
    alert: Option<(u64, Retained<NSAlert>)>,
    notification: u64,
    results: VecDeque<PermissionResult>,
    shield: Option<Shield>,
    edit: Option<(usize, CString)>,
    last_edit: Option<CString>,
}

struct Shield {
    id: usize,
    window: Retained<NSWindow>,
    _target: Retained<ShieldTarget>,
    host: String,
    ads: Retained<NSButton>,
    cookies: Retained<NSButton>,
    https: Retained<NSButton>,
    easy: Option<Retained<NSButton>>,
    privacy: Option<Retained<NSButton>>,
    custom: Option<Retained<NSTextView>>,
    update: Option<Retained<NSButton>>,
    status: Retained<NSTextField>,
    apply: Retained<NSButton>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

// Notification authorization may complete on a background queue.
static NOTIFICATIONS: Mutex<Vec<(u64, bool)>> = Mutex::new(Vec::new());

fn string(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

/// # Safety
/// The buffer must remain readable for the returned borrow.
unsafe fn input<'a>(bytes: *const u8, len: usize) -> Option<&'a str> {
    if bytes.is_null() || len == 0 {
        return None;
    }
    // SAFETY: the caller supplies a readable buffer for the duration of this call.
    std::str::from_utf8(unsafe { std::slice::from_raw_parts(bytes, len) }).ok()
}

fn window() -> Option<Retained<NSWindow>> {
    root().window()
}

fn same_window(a: &NSWindow, b: &NSWindow) -> bool {
    std::ptr::eq(a, b)
}

fn result(id: u64, allow: bool) {
    STATE.with(|s| {
        s.borrow_mut()
            .results
            .push_back(PermissionResult { id, allow })
    });
}

fn authorize_notifications(id: u64) {
    STATE.with(|s| s.borrow_mut().notification = id);
    // SAFETY: the framework supplies this class and copies the completion block.
    // The block only writes to a synchronized queue from arbitrary threads.
    unsafe {
        let center: *mut AnyObject =
            msg_send![class!(UNUserNotificationCenter), currentNotificationCenter];
        if center.is_null() {
            NOTIFICATIONS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((id, false));
            return;
        }
        let block = RcBlock::new(move |granted: Bool, error: *mut AnyObject| {
            NOTIFICATIONS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((id, granted.as_bool() && error.is_null()));
        });
        let _: () =
            msg_send![center, requestAuthorizationWithOptions: 6usize, completionHandler: &*block];
    }
}

fn notification_results() {
    let completed = {
        let mut queue = NOTIFICATIONS.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *queue)
    };
    for (id, granted) in completed {
        let current = STATE.with(|s| s.borrow().notification == id);
        if !current {
            continue;
        }
        result(id, granted);
        if !granted
            && let Some(parent) = window()
            && parent.attachedSheet().is_none()
        {
            let alert = NSAlert::new(mtm());
            alert.setMessageText(&string("Roam can’t send notifications"));
            alert.setInformativeText(&string(
                "Check System Settings → Notifications → Roam, then try again.",
            ));
            alert.addButtonWithTitle(&string("OK"));
            alert.beginSheetModalForWindow_completionHandler(&parent, None);
        }
    }
}

/// # Safety
/// On the main thread, a non-null handle must point to a live CEF NSView.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_permission_visible(handle: *mut c_void, pending: u64) -> bool {
    if handle.is_null() || MainThreadMarker::new().is_none() {
        return false;
    }
    let Some(parent) = window() else { return false };
    // SAFETY: CEF owns the live NSView while this UI-thread call runs.
    let view = unsafe { &*handle.cast::<NSView>() };
    let child = view.window();
    let docked = child.as_ref().is_some_and(|c| {
        c.isVisible()
            && c.parentWindow()
                .as_ref()
                .is_some_and(|p| same_window(p, &parent))
    });
    let key = STATE.with(|s| {
        let s = s.borrow();
        (pending != 0 && s.notification == pending)
            || parent.isKeyWindow()
            || (docked && child.as_ref().is_some_and(|c| c.isKeyWindow()))
            || s.alert.as_ref().is_some_and(|(_, alert)| {
                let w = alert.window();
                w.isKeyWindow()
                    && w.sheetParent()
                        .as_ref()
                        .is_some_and(|p| same_window(p, &parent))
            })
    });
    parent.isVisible()
        && key
        && (docked || child.as_ref().is_some_and(|c| same_window(c, &parent)))
        && !view.isHiddenOrHasHiddenAncestor()
        && view.visibleRect().size.width > 0.0
        && view.visibleRect().size.height > 0.0
}

/// # Safety
/// The view must be live and both buffers readable for their given lengths.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_permission_show(
    id: u64,
    handle: *mut c_void,
    origin: *const u8,
    origin_len: usize,
    description: *const u8,
    description_len: usize,
    notifications: bool,
) -> bool {
    // SAFETY: the caller supplies the same live CEF view and UTF-8 buffers.
    if !unsafe { roam_permission_visible(handle, 0) } || STATE.with(|s| s.borrow().alert.is_some())
    {
        return false;
    }
    let Some(parent) = window() else { return false };
    if parent.attachedSheet().is_some() {
        return false;
    }
    // SAFETY: the caller keeps both buffers readable until this function returns.
    let (Some(origin), Some(description)) = (unsafe {
        (
            input(origin, origin_len),
            input(description, description_len),
        )
    }) else {
        return false;
    };
    let alert = NSAlert::new(mtm());
    alert.setAlertStyle(NSAlertStyle::Informational);
    alert.setMessageText(&string("Website permission"));
    let message = if notifications {
        format!("Allow {origin} to send notifications? You can change this in Website Permissions.")
    } else {
        format!("{origin} wants to access {description}.")
    };
    alert.setInformativeText(&string(&message));
    let deny = alert.addButtonWithTitle(&string("Deny"));
    let allow =
        alert.addButtonWithTitle(&string(if notifications { "Allow" } else { "Allow Once" }));
    deny.setKeyEquivalent(&string("\r"));
    allow.setKeyEquivalent(&string(""));
    STATE.with(|s| s.borrow_mut().alert = Some((id, alert.clone())));
    let completion = RcBlock::new(move |response: isize| {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            if s.alert.as_ref().is_some_and(|(active, _)| *active == id) {
                s.alert = None;
            }
        });
        let allowed = response == NSAlertSecondButtonReturn;
        if notifications && allowed {
            authorize_notifications(id);
        } else {
            result(id, allowed);
        }
    });
    alert.beginSheetModalForWindow_completionHandler(&parent, Some(&completion));
    true
}

/// # Safety
/// A non-null output pointer must be writable for one PermissionResult.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_permission_result(out: *mut PermissionResult) -> bool {
    if out.is_null() || MainThreadMarker::new().is_none() {
        return false;
    }
    notification_results();
    let event = STATE.with(|s| s.borrow_mut().results.pop_front());
    if let Some(event) = event {
        // SAFETY: the caller provides writable storage for one result.
        unsafe { out.write(event) };
        true
    } else {
        false
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_permission_cancel(id: u64) {
    if MainThreadMarker::new().is_none() {
        return;
    }
    let alert = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.notification == id {
            s.notification = 0;
        }
        s.alert
            .as_ref()
            .filter(|(active, _)| *active == id)
            .map(|(_, a)| a.clone())
    });
    if let Some(alert) = alert {
        let sheet = alert.window();
        if let Some(parent) = sheet.sheetParent() {
            parent.endSheet_returnCode(&sheet, NSModalResponseCancel);
        }
    }
}

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct ShieldTarget;

    unsafe impl NSObjectProtocol for ShieldTarget {}

    impl ShieldTarget {
        #[unsafe(method(shieldAction:))]
        fn shield_action(&self, sender: &NSButton) {
            match sender.tag() {
                1 => close_shield(),
                2 => apply_shield(),
                _ => {}
            }
        }
    }
);

impl ShieldTarget {
    fn new() -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(());
        // SAFETY: NSObject initializes the freshly allocated target.
        unsafe { msg_send![super(this), init] }
    }
}

fn place(body: &NSView, h: f64, x: f64, y: f64, w: f64, height: f64) -> NSRect {
    let _ = body;
    rect(x, h - y - height, w, height)
}

fn label(
    body: &NSView,
    h: f64,
    frame: (f64, f64, f64, f64),
    title: &str,
    muted: bool,
) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&string(title), mtm());
    let (x, y, w, height) = frame;
    field.setFrame(place(body, h, x, y, w, height));
    field.setFont(Some(&font(
        if muted { 12.0 } else { 13.0 },
        if muted { 0.23 } else { 0.0 },
    )));
    field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    if muted {
        field.setTextColor(Some(&NSColor::secondaryLabelColor()));
    }
    body.addSubview(&field);
    field
}

fn check(
    body: &NSView,
    h: f64,
    frame: (f64, f64, f64, f64),
    title: &str,
    checked: bool,
) -> Retained<NSButton> {
    // SAFETY: a checkbox with no target or action has no selector requirements.
    let b = unsafe { NSButton::checkboxWithTitle_target_action(&string(title), None, None, mtm()) };
    let (x, y, w, height) = frame;
    b.setFrame(place(body, h, x, y, w, height));
    b.setState(if checked {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
    body.addSubview(&b);
    b
}

fn action_button(
    body: &NSView,
    h: f64,
    frame: (f64, f64, f64, f64),
    title: &str,
    target: &ShieldTarget,
    tag: isize,
    key: &str,
) -> Retained<NSButton> {
    let b = NSButton::initWithFrame(NSButton::alloc(mtm()), {
        let (x, y, w, height) = frame;
        place(body, h, x, y, w, height)
    });
    b.setTitle(&string(title));
    b.setBezelStyle(NSBezelStyle::Push);
    b.setTag(tag);
    b.setKeyEquivalent(&string(key));
    // SAFETY: the retained target implements shieldAction: and outlives the button.
    unsafe {
        b.setTarget(Some(target));
        b.setAction(Some(sel!(shieldAction:)));
    }
    body.addSubview(&b);
    b
}

const EASY: &str = "https://easylist.to/easylist/easylist.txt";
const PRIVACY: &str = "https://easylist.to/easylist/easyprivacy.txt";

/// # Safety
/// The input buffer must be readable for len bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_shield(bytes: *const u8, len: usize, id: usize) {
    if MainThreadMarker::new().is_none() {
        return;
    }
    let Some(parent) = window() else { return };
    if parent.attachedSheet().is_some() || STATE.with(|s| s.borrow().shield.is_some()) {
        return;
    }
    // SAFETY: the caller keeps the snapshot buffer readable for this call.
    let Some(data) =
        (unsafe { input(bytes, len) }).and_then(|s| serde_json::from_str::<Value>(s).ok())
    else {
        return;
    };
    let host = data["host"].as_str().unwrap_or_default().to_owned();
    let local = data["local"].as_bool().unwrap_or_default();
    let h = if local { 498.0 } else { 284.0 };
    // SAFETY: this creates a standard titled sheet window on the main thread.
    let sheet = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm()),
            rect(0.0, 0.0, 478.0, h),
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    sheet.setTitle(&string("Privacy"));
    sheet.setAppearance(parent.appearance().as_deref());
    // SAFETY: Rust retains the window until the sheet completion runs.
    unsafe { sheet.setReleasedWhenClosed(false) };
    let body = NSView::initWithFrame(NSView::alloc(mtm()), rect(0.0, 0.0, 478.0, h));
    sheet.setContentView(Some(&body));
    let heading = label(
        &body,
        h,
        (27.0, 18.0, 424.0, 27.0),
        if host.is_empty() {
            "Site protection"
        } else {
            &host
        },
        false,
    );
    heading.setFont(Some(&font(19.0, 0.3)));
    if !host.is_empty() {
        heading.setToolTip(Some(&string(&host)));
    }
    let blocked = data["blocked"].as_u64().unwrap_or_default();
    let detail = if host.is_empty() {
        "Open a website to change its protections.".to_owned()
    } else {
        format!(
            "{blocked} {} blocked on this page",
            if blocked == 1 { "request" } else { "requests" }
        )
    };
    label(&body, h, (28.0, 48.0, 420.0, 21.0), &detail, true);
    let exceptions = &data["exceptions"];
    let ads = check(
        &body,
        h,
        (26.0, 81.0, 414.0, 24.0),
        "Block ads and trackers",
        !exceptions["ads"].as_bool().unwrap_or_default(),
    );
    let cookies = check(
        &body,
        h,
        (26.0, 114.0, 414.0, 24.0),
        "Block third-party cookies",
        !exceptions["cookies"].as_bool().unwrap_or_default(),
    );
    let https = check(
        &body,
        h,
        (26.0, 147.0, 414.0, 24.0),
        "Prefer HTTPS",
        !exceptions["http"].as_bool().unwrap_or_default(),
    );
    for b in [&ads, &cookies, &https] {
        b.setEnabled(!host.is_empty());
    }
    let divider = NSBox::initWithFrame(
        NSBox::alloc(mtm()),
        place(&body, h, 28.0, 184.0, 420.0, 1.0),
    );
    divider.setBoxType(NSBoxType::Separator);
    body.addSubview(&divider);
    let (mut easy, mut privacy, mut custom, mut update) = (None, None, None, None);
    if local {
        let title = label(
            &body,
            h,
            (28.0, 201.0, 420.0, 21.0),
            "Filter lists for all sites",
            false,
        );
        title.setFont(Some(&font(13.0, 0.3)));
        label(
            &body,
            h,
            (28.0, 225.0, 425.0, 20.0),
            "Selected lists refresh daily. Built-in rules work offline.",
            true,
        );
        let lists = data["lists"].as_array();
        let contains =
            |s: &str| lists.is_some_and(|items| items.iter().any(|v| v.as_str() == Some(s)));
        easy = Some(check(
            &body,
            h,
            (26.0, 250.0, 135.0, 24.0),
            "EasyList",
            contains(EASY),
        ));
        privacy = Some(check(
            &body,
            h,
            (164.0, 250.0, 152.0, 24.0),
            "EasyPrivacy",
            contains(PRIVACY),
        ));
        label(
            &body,
            h,
            (28.0, 286.0, 428.0, 20.0),
            "Custom lists · one HTTPS URL or absolute file path per line",
            true,
        );
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(mtm()),
            place(&body, h, 28.0, 310.0, 420.0, 71.0),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setBorderType(NSBorderType::BezelBorder);
        let text = NSTextView::initWithFrame(NSTextView::alloc(mtm()), rect(0.0, 0.0, 400.0, 69.0));
        text.setRichText(false);
        text.setAutomaticQuoteSubstitutionEnabled(false);
        text.setAutomaticDashSubstitutionEnabled(false);
        text.setFont(Some(&NSFont::monospacedSystemFontOfSize_weight(12.0, 0.0)));
        text.setTextContainerInset(NSSize::new(5.0, 5.0));
        // SAFETY: NSTextView supports the standard accessibility label setter.
        unsafe {
            let _: () = msg_send![&*text, setAccessibilityLabel: &*string("Custom filter lists")];
        }
        let other = lists
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| *s != EASY && *s != PRIVACY)
            .collect::<Vec<_>>()
            .join("\n");
        text.setString(&string(&other));
        scroll.setDocumentView(Some(&text));
        body.addSubview(&scroll);
        custom = Some(text);
        update = Some(check(
            &body,
            h,
            (26.0, 388.0, 414.0, 24.0),
            "Refresh lists now",
            false,
        ));
    }
    let status_text = if local {
        data["status"].as_str().unwrap_or_default()
    } else {
        "Private changes last only in this window."
    };
    let status = label(&body, h, (28.0, h - 78.0, 424.0, 21.0), status_text, true);
    status.setToolTip(Some(&string(status_text)));
    let target = ShieldTarget::new();
    action_button(
        &body,
        h,
        (206.0, h - 49.0, 98.0, 32.0),
        "Cancel",
        &target,
        1,
        "\u{1b}",
    );
    let apply = action_button(
        &body,
        h,
        (310.0, h - 49.0, 145.0, 32.0),
        if host.is_empty() {
            "Apply"
        } else {
            "Apply and Reload"
        },
        &target,
        2,
        "\r",
    );
    STATE.with(|s| {
        s.borrow_mut().shield = Some(Shield {
            id,
            window: sheet.clone(),
            _target: target,
            host,
            ads,
            cookies,
            https,
            easy,
            privacy,
            custom,
            update,
            status,
            apply,
        })
    });
    let completion = RcBlock::new(move |_: isize| {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            if s.shield.as_ref().is_some_and(|shield| shield.id == id) {
                s.shield = None;
            }
        });
    });
    parent.beginSheet_completionHandler(&sheet, Some(&completion));
}

fn close_shield() {
    let sheet = STATE.with(|s| s.borrow().shield.as_ref().map(|s| s.window.clone()));
    if let Some(sheet) = sheet
        && let Some(parent) = sheet.sheetParent()
    {
        parent.endSheet(&sheet);
    }
}

fn apply_shield() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(shield) = s.shield.as_ref() else { return };
        let checked = |b: &NSButton| b.state() == NSControlStateValueOn;
        let mut urls = Vec::<String>::new();
        if shield.easy.as_ref().is_some_and(|b| checked(b)) { urls.push(EASY.to_owned()); }
        if shield.privacy.as_ref().is_some_and(|b| checked(b)) { urls.push(PRIVACY.to_owned()); }
        if let Some(text) = &shield.custom {
            for line in text.string().to_string().lines() {
                let url = line.trim();
                if !url.is_empty() && !urls.iter().any(|u| u == url) { urls.push(url.to_owned()); }
            }
        }
        let edit = json!({
            "host": shield.host, "lists": urls,
            "force": shield.update.as_ref().is_some_and(|b| checked(b)),
            "exceptions": { "ads": !checked(&shield.ads), "cookies": !checked(&shield.cookies), "http": !checked(&shield.https) }
        });
        let id = shield.id;
        shield.apply.setEnabled(false);
        // JSON escapes embedded NULs.
        let edit = CString::new(edit.to_string()).expect("JSON contains no NUL");
        s.edit = Some((id, edit));
    });
}

/// # Safety
/// A non-null id pointer must be writable for one usize. The returned pointer
/// remains valid until the next successful dequeue.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_shield_edit(id: *mut usize) -> *const c_char {
    if id.is_null() || MainThreadMarker::new().is_none() {
        return std::ptr::null();
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some((pane, edit)) = s.edit.take() else {
            return std::ptr::null();
        };
        // SAFETY: the caller supplies writable storage for the pane identifier.
        unsafe { id.write(pane) };
        s.last_edit = Some(edit);
        s.last_edit
            .as_ref()
            .map_or(std::ptr::null(), |e| e.as_ptr())
    })
}

/// # Safety
/// The input buffer must be readable for len bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_shield_result(bytes: *const u8, len: usize) {
    if MainThreadMarker::new().is_none() {
        return;
    }
    if len == 0 {
        close_shield();
        return;
    }
    // SAFETY: the caller keeps the message buffer readable for this call.
    let Some(message) = (unsafe { input(bytes, len) }) else {
        return;
    };
    STATE.with(|s| {
        if let Some(shield) = &s.borrow().shield {
            shield.apply.setEnabled(true);
            shield.status.setStringValue(&string(message));
            shield
                .status
                .setTextColor(Some(&NSColor::systemOrangeColor()));
        }
    });
}
