use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::{CString, c_char, c_void};
use std::sync::Mutex;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{MainThreadOnly, class, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertSecondButtonReturn, NSAlertStyle, NSAppearanceCustomization,
    NSBackingStoreType, NSBezelStyle, NSBorderType, NSButton, NSColor, NSControlStateValueOff,
    NSControlStateValueOn, NSControlTextEditingDelegate, NSLineBreakMode, NSModalResponseCancel,
    NSOpenPanel, NSPopover, NSPopoverBehavior, NSScrollView, NSSwitch, NSTableColumn,
    NSTableColumnResizingOptions, NSTableView, NSTableViewColumnAutoresizingStyle,
    NSTableViewDataSource, NSTableViewDelegate, NSTextField, NSTextFieldDelegate, NSView,
    NSViewController, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSIndexSet, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect,
    NSRectEdge, NSSize, NSString,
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
    lists: Option<ListEditor>,
    list_edit: Option<CString>,
    edit: Option<(usize, CString)>,
    last_edit: Option<CString>,
}

struct Shield {
    id: usize,
    popover: Retained<NSPopover>,
    _target: Retained<ShieldTarget>,
    host: String,
    ads: Retained<NSSwitch>,
    cookies: Retained<NSSwitch>,
    https: Retained<NSSwitch>,
    apply: Retained<NSButton>,
    status: Retained<NSTextField>,
}

struct ListEditor {
    window: Retained<NSWindow>,
    _target: Retained<ShieldTarget>,
    table: Retained<NSTableView>,
    rows: Vec<String>,
    refresh: Retained<NSButton>,
    apply: Retained<NSButton>,
    status: Retained<NSTextField>,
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

    unsafe impl NSTableViewDataSource for ShieldTarget {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows_in_table_view(&self, _: &NSTableView) -> isize {
            STATE.with_borrow(|s| s.lists.as_ref().map_or(0, |e| e.rows.len() as isize))
        }
    }

    unsafe impl NSTableViewDelegate for ShieldTarget {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn table_view_view_for_table_column(
            &self, _: &NSTableView, column: Option<&NSTableColumn>, row: isize,
        ) -> Option<Retained<NSView>> {
            table_cell(self, column, row)
        }
    }

    unsafe impl NSControlTextEditingDelegate for ShieldTarget {
        #[unsafe(method(controlTextDidChange:))]
        fn control_text_did_change(&self, notification: &NSNotification) {
            let Some(field) = notification.object().and_then(|o| o.downcast::<NSTextField>().ok()) else {
                return;
            };
            let Ok(row) = usize::try_from(field.tag()) else { return };
            let source = field.stringValue().to_string();
            let table = STATE.with_borrow_mut(|s| {
                let editor = s.lists.as_mut()?;
                editor.rows.get_mut(row)?.clone_from(&source);
                Some(editor.table.clone())
            });
            if let Some(table) = table {
                // Update the validation cell without replacing the field being edited.
                if let Some(view) = table.viewAtColumn_row_makeIfNecessary(1, row as isize, false)
                    && let Ok(label) = view.downcast::<NSTextField>()
                {
                    let message = source_status(&source);
                    label.setStringValue(&string(&message));
                    label.setToolTip(Some(&string(&message)));
                    let color = if privacy::validate_source(source.trim()).is_ok() {
                        NSColor::secondaryLabelColor()
                    } else {
                        NSColor::systemOrangeColor()
                    };
                    label.setTextColor(Some(&color));
                }
                update_list_validation();
            }
        }
    }

    unsafe impl NSTextFieldDelegate for ShieldTarget {}

    impl ShieldTarget {
        #[unsafe(method(shieldAction:))]
        fn shield_action(&self, sender: &NSButton) {
            match sender.tag() {
                1 => close_shield(),
                2 => apply_shield(),
                3 => list_action(3),
                4 => list_action(4),
                5 => list_action(5),
                6 => list_action(6),
                7 => list_action(7),
                _ => {}
            }
        }
    }
);

fn table_cell(
    target: &ShieldTarget,
    column: Option<&NSTableColumn>,
    row: isize,
) -> Option<Retained<NSView>> {
    let source = STATE.with_borrow(|s| {
        s.lists
            .as_ref()?
            .rows
            .get(usize::try_from(row).ok()?)
            .cloned()
    })?;
    let column = column?;
    let width = (column.width() - 4.0).max(1.0);
    let column = column.identifier().to_string();
    let field = NSTextField::textFieldWithString(
        &string(if column == "source" { &source } else { "" }),
        mtm(),
    );
    field.setFrame(rect(0.0, 0.0, width, 26.0));
    field.setFont(Some(&font(12.0, 0.0)));
    if column == "source" {
        field.setTag(row);
        field.setBezeled(true);
        field.setEditable(true);
        field.setToolTip(Some(&string("HTTPS URL or absolute file path")));
        // SAFETY: The editor retains this target and it implements the text delegate.
        unsafe { field.setDelegate(Some(ProtocolObject::from_ref(target))) };
    } else {
        let message = source_status(&source);
        field.setStringValue(&string(&message));
        field.setToolTip(Some(&string(&message)));
        let color = if privacy::validate_source(source.trim()).is_ok() {
            NSColor::secondaryLabelColor()
        } else {
            NSColor::systemOrangeColor()
        };
        field.setTextColor(Some(&color));
        field.setEditable(false);
        field.setBezeled(false);
        field.setDrawsBackground(false);
    }
    Some(field.into_super().into_super())
}

impl ShieldTarget {
    fn new() -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(());
        // SAFETY: NSObject initializes the freshly allocated target.
        unsafe { msg_send![super(this), init] }
    }
}

fn place(h: f64, x: f64, y: f64, w: f64, height: f64) -> NSRect {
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
    field.setFrame(place(h, x, y, w, height));
    field.setFont(Some(&font(if muted { 12.0 } else { 13.0 }, 0.0)));
    field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    if muted {
        field.setTextColor(Some(&NSColor::secondaryLabelColor()));
    }
    body.addSubview(&field);
    field
}

fn button(
    body: &NSView,
    h: f64,
    frame: (f64, f64, f64, f64),
    title: &str,
    target: &ShieldTarget,
    tag: isize,
    key: &str,
) -> Retained<NSButton> {
    let (x, y, w, height) = frame;
    let b = NSButton::initWithFrame(NSButton::alloc(mtm()), place(h, x, y, w, height));
    b.setTitle(&string(title));
    b.setBezelStyle(NSBezelStyle::Push);
    b.setTag(tag);
    b.setKeyEquivalent(&string(key));
    // SAFETY: The window or popover retains the target for the button's lifetime.
    unsafe {
        b.setTarget(Some(target));
        b.setAction(Some(sel!(shieldAction:)));
    }
    body.addSubview(&b);
    b
}

fn switch_row(
    body: &NSView,
    h: f64,
    y: f64,
    title: &str,
    on: bool,
    enabled: bool,
) -> Retained<NSSwitch> {
    let field = label(body, h, (20.0, y, 246.0, 24.0), title, false);
    let control = NSSwitch::initWithFrame(NSSwitch::alloc(mtm()), place(h, 280.0, y, 40.0, 24.0));
    control.setState(if on {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
    control.setEnabled(enabled);
    // SAFETY: NSSwitch supports accessibility labels.
    unsafe {
        let _: () = msg_send![&*control, setAccessibilityLabel: &*field.stringValue()];
    }
    body.addSubview(&control);
    control
}

/// # Safety
/// The input buffer must be readable for len bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_shield(bytes: *const u8, len: usize, id: usize) {
    if MainThreadMarker::new().is_none() {
        return;
    }
    let existing = STATE.with_borrow(|s| s.shield.as_ref().map(|v| v.popover.clone()));
    if existing.as_ref().is_some_and(|p| p.isShown()) {
        return;
    }
    STATE.with_borrow_mut(|s| {
        s.shield = None;
    });
    let Some(anchor) = super::toolbar::tool_button(65)
        .filter(|b| b.window().is_some() && !b.isHiddenOrHasHiddenAncestor())
    else {
        return;
    };
    let Some(parent) = anchor.window() else {
        return;
    };
    if parent.attachedSheet().is_some() {
        return;
    }
    // SAFETY: The caller keeps the snapshot buffer readable for this call.
    let Some(data) =
        (unsafe { input(bytes, len) }).and_then(|s| serde_json::from_str::<Value>(s).ok())
    else {
        return;
    };
    let host = data["host"].as_str().unwrap_or_default().to_owned();
    let exceptions = &data["exceptions"];
    let h = 228.0;
    let body = NSView::initWithFrame(NSView::alloc(mtm()), rect(0.0, 0.0, 340.0, h));
    let heading = label(
        &body,
        h,
        (20.0, 16.0, 300.0, 26.0),
        if host.is_empty() {
            "Site protection"
        } else {
            &host
        },
        false,
    );
    heading.setFont(Some(&font(18.0, 0.3)));
    heading.setToolTip(Some(&string(&host)));
    let blocked = data["blocked"].as_u64().unwrap_or_default();
    let detail = if host.is_empty() {
        "Open a website to change its protections.".into()
    } else {
        format!(
            "{blocked} {} blocked on this page",
            if blocked == 1 { "request" } else { "requests" }
        )
    };
    label(&body, h, (20.0, 45.0, 300.0, 20.0), &detail, true);
    let enabled = !host.is_empty();
    let ads = switch_row(
        &body,
        h,
        78.0,
        "Block ads and trackers",
        !exceptions["ads"].as_bool().unwrap_or_default(),
        enabled,
    );
    let cookies = switch_row(
        &body,
        h,
        110.0,
        "Block third-party cookies",
        !exceptions["cookies"].as_bool().unwrap_or_default(),
        enabled,
    );
    let https = switch_row(
        &body,
        h,
        142.0,
        "Prefer HTTPS",
        !exceptions["http"].as_bool().unwrap_or_default(),
        enabled,
    );
    let status = label(&body, h, (20.0, 173.0, 300.0, 19.0), "", true);
    let target = ShieldTarget::new();
    let apply = button(
        &body,
        h,
        (166.0, 194.0, 154.0, 30.0),
        "Apply and Reload",
        &target,
        2,
        "\r",
    );
    apply.setEnabled(enabled);
    let controller = NSViewController::new(mtm());
    controller.setView(&body);
    let popover = NSPopover::new(mtm());
    popover.setBehavior(NSPopoverBehavior::Transient);
    popover.setContentViewController(Some(&controller));
    popover.setContentSize(NSSize::new(340.0, h));
    STATE.with_borrow_mut(|s| {
        s.shield = Some(Shield {
            id,
            popover: popover.clone(),
            _target: target,
            host,
            ads,
            cookies,
            https,
            apply,
            status,
        })
    });
    let edge = if anchor.isFlipped() {
        NSRectEdge::MaxY
    } else {
        NSRectEdge::MinY
    };
    popover.showRelativeToRect_ofView_preferredEdge(anchor.bounds(), &anchor, edge);
}

fn close_shield() {
    let popover = STATE.with_borrow_mut(|s| s.shield.take().map(|v| v.popover));
    if let Some(popover) = popover {
        popover.close();
    }
}

fn apply_shield() {
    STATE.with_borrow_mut(|s| {
        let Some(shield) = s.shield.as_ref() else { return };
        let on = |b: &NSSwitch| b.state() == NSControlStateValueOn;
        let edit = json!({
            "host": shield.host,
            "exceptions": { "ads": !on(&shield.ads), "cookies": !on(&shield.cookies), "http": !on(&shield.https) }
        });
        let id = shield.id;
        shield.apply.setEnabled(false);
        s.edit = Some((id, CString::new(edit.to_string()).expect("JSON contains no NUL")));
    });
}

fn source_status(source: &str) -> String {
    if source.trim().is_empty() {
        "Enter a source".into()
    } else {
        match privacy::validate_source(source.trim()) {
            Ok(()) => "Valid source".into(),
            Err(error) => error,
        }
    }
}

fn valid_rows(rows: &[String]) -> bool {
    rows.len() <= 8
        && rows.iter().enumerate().all(|(i, row)| {
            let source = row.trim();
            privacy::validate_source(source).is_ok()
                && !rows[..i].iter().any(|other| other.trim() == source)
        })
}

fn update_list_validation() {
    STATE.with_borrow(|s| {
        let Some(editor) = &s.lists else { return };
        let valid = valid_rows(&editor.rows);
        editor.apply.setEnabled(valid);
        let message = if editor.rows.len() > 8 {
            "Use up to eight sources."
        } else if !valid {
            "Enter a valid, unique source in every row."
        } else {
            "Built-in protection remains available offline."
        };
        editor.status.setStringValue(&string(message));
        let color = if valid {
            NSColor::secondaryLabelColor()
        } else {
            NSColor::systemOrangeColor()
        };
        editor.status.setTextColor(Some(&color));
    });
}

/// # Safety
/// The input buffer must be readable for len bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_filter_lists(bytes: *const u8, len: usize) {
    if MainThreadMarker::new().is_none() || STATE.with_borrow(|s| s.lists.is_some()) {
        return;
    }
    let Some(parent) = super::settings::window().or_else(window) else {
        return;
    };
    if parent.attachedSheet().is_some() {
        return;
    }
    // SAFETY: The caller keeps the snapshot readable until this call returns.
    let Some(data) =
        (unsafe { input(bytes, len) }).and_then(|s| serde_json::from_str::<Value>(s).ok())
    else {
        return;
    };
    let rows = data["lists"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let (w, h) = (560.0, 422.0);
    // SAFETY: The sheet is retained until its completion handler runs.
    let sheet = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm()),
            rect(0.0, 0.0, w, h),
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    sheet.setTitle(&string("Filter Lists"));
    sheet.setAppearance(parent.appearance().as_deref());
    // SAFETY: Rust owns the sheet through the editor state.
    unsafe { sheet.setReleasedWhenClosed(false) };
    let body = NSView::initWithFrame(NSView::alloc(mtm()), rect(0.0, 0.0, w, h));
    sheet.setContentView(Some(&body));
    let title = label(&body, h, (24.0, 18.0, 512.0, 26.0), "Filter Lists", false);
    title.setFont(Some(&font(19.0, 0.3)));
    label(
        &body,
        h,
        (24.0, 49.0, 512.0, 22.0),
        "Edit global sources using HTTPS URLs or absolute file paths.",
        true,
    );
    let scroll = NSScrollView::initWithFrame(
        NSScrollView::alloc(mtm()),
        place(h, 24.0, 81.0, 512.0, 210.0),
    );
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    scroll.setBorderType(NSBorderType::BezelBorder);
    let table = NSTableView::initWithFrame(NSTableView::alloc(mtm()), rect(0.0, 0.0, 510.0, 208.0));
    table.setRowHeight(28.0);
    table.setAllowsEmptySelection(true);
    table.setAllowsMultipleSelection(false);
    table.setColumnAutoresizingStyle(
        NSTableViewColumnAutoresizingStyle::UniformColumnAutoresizingStyle,
    );
    let target = ShieldTarget::new();
    // SAFETY: The editor retains the target, which implements both table protocols.
    unsafe {
        table.setDataSource(Some(ProtocolObject::from_ref(&*target)));
        table.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    }
    for (id, name, width) in [
        ("source", "Source", 348.0),
        ("validation", "Validation", 160.0),
    ] {
        let column = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm()), &string(id));
        column.setTitle(&string(name));
        column.setWidth(width);
        column.setResizingMask(NSTableColumnResizingOptions::AutoresizingMask);
        table.addTableColumn(&column);
    }
    scroll.setDocumentView(Some(&table));
    body.addSubview(&scroll);
    button(
        &body,
        h,
        (22.0, 300.0, 99.0, 30.0),
        "Add URL",
        &target,
        3,
        "",
    );
    button(
        &body,
        h,
        (120.0, 300.0, 104.0, 30.0),
        "Add File…",
        &target,
        4,
        "",
    );
    button(
        &body,
        h,
        (225.0, 300.0, 99.0, 30.0),
        "Remove",
        &target,
        5,
        "",
    );
    // SAFETY: This checkbox has no target or action.
    let refresh = unsafe {
        NSButton::checkboxWithTitle_target_action(&string("Refresh now"), None, None, mtm())
    };
    refresh.setFrame(place(h, 370.0, 303.0, 158.0, 24.0));
    body.addSubview(&refresh);
    let status = label(&body, h, (24.0, 343.0, 512.0, 20.0), "", true);
    button(
        &body,
        h,
        (320.0, 374.0, 100.0, 32.0),
        "Cancel",
        &target,
        7,
        "\u{1b}",
    );
    let apply = button(
        &body,
        h,
        (425.0, 374.0, 110.0, 32.0),
        "Save",
        &target,
        6,
        "\r",
    );
    STATE.with_borrow_mut(|s| {
        s.lists = Some(ListEditor {
            window: sheet.clone(),
            _target: target,
            table: table.clone(),
            rows,
            refresh,
            apply,
            status,
        })
    });
    table.reloadData();
    update_list_validation();
    let completion = RcBlock::new(move |_: isize| {
        STATE.with_borrow_mut(|s| {
            s.lists = None;
        });
    });
    parent.beginSheet_completionHandler(&sheet, Some(&completion));
}

fn close_lists() {
    let sheet = STATE.with_borrow(|s| s.lists.as_ref().map(|e| e.window.clone()));
    if let Some(sheet) = sheet
        && let Some(parent) = sheet.sheetParent()
    {
        parent.endSheet(&sheet);
    }
}

fn insert_source(source: String) {
    let table = STATE.with_borrow_mut(|s| {
        let e = s.lists.as_mut()?;
        if e.rows.len() >= 8 {
            return None;
        }
        e.rows.push(source);
        Some((e.table.clone(), e.rows.len() - 1))
    });
    if let Some((table, row)) = table {
        table.reloadData();
        table.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(row), false);
        table.scrollRowToVisible(row as isize);
        if STATE.with_borrow(|s| s.lists.as_ref().is_some_and(|e| e.rows[row].is_empty())) {
            table.editColumn_row_withEvent_select(0, row as isize, None, true);
        }
        update_list_validation();
    }
}

fn list_action(action: isize) {
    match action {
        3 => insert_source(String::new()),
        4 => {
            let sheet = STATE.with_borrow(|s| s.lists.as_ref().map(|e| e.window.clone()));
            let Some(sheet) = sheet else { return };
            let panel = NSOpenPanel::openPanel(mtm());
            panel.setCanChooseDirectories(false);
            panel.setCanChooseFiles(true);
            panel.setAllowsMultipleSelection(false);
            let selected = panel.clone();
            let original = sheet.clone();
            let completion = RcBlock::new(move |response: isize| {
                if response == 1
                    && STATE.with_borrow(|s| {
                        s.lists
                            .as_ref()
                            .is_some_and(|e| std::ptr::eq(&*e.window, &*original))
                    })
                    && let Some(path) = selected.URL().and_then(|url| url.path())
                {
                    insert_source(path.to_string());
                }
            });
            panel.beginSheetModalForWindow_completionHandler(&sheet, &completion);
        }
        5 => {
            let table = STATE.with_borrow_mut(|s| {
                let e = s.lists.as_mut()?;
                let row = usize::try_from(e.table.selectedRow()).ok()?;
                if row >= e.rows.len() {
                    return None;
                }
                e.rows.remove(row);
                Some(e.table.clone())
            });
            if let Some(table) = table {
                table.reloadData();
                update_list_validation();
            }
        }
        6 => {
            // End editing so the field delegate publishes the latest text first.
            let window = STATE.with_borrow(|s| s.lists.as_ref().map(|e| e.window.clone()));
            if let Some(window) = window {
                window.makeFirstResponder(None);
            }
            STATE.with_borrow_mut(|s| {
                let Some(e) = &s.lists else { return };
                if !valid_rows(&e.rows) {
                    return;
                }
                let lists = e.rows.iter().map(|r| r.trim()).collect::<Vec<_>>();
                let force = e.refresh.state() == NSControlStateValueOn;
                let edit = json!({"lists": lists, "force": force}).to_string();
                e.apply.setEnabled(false);
                s.list_edit = Some(CString::new(edit).expect("JSON contains no NUL"));
            });
        }
        7 => close_lists(),
        _ => {}
    }
}

/// # Safety
/// The pointer remains valid until the next successful edit dequeue.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_filter_edit() -> *const c_char {
    if MainThreadMarker::new().is_none() {
        return std::ptr::null();
    }
    STATE.with_borrow_mut(|s| {
        let Some(edit) = s.list_edit.take() else {
            return std::ptr::null();
        };
        s.last_edit = Some(edit);
        s.last_edit
            .as_ref()
            .map_or(std::ptr::null(), |v| v.as_ptr())
    })
}

/// # Safety
/// The input buffer must be readable for len bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_filter_result(bytes: *const u8, len: usize) {
    if MainThreadMarker::new().is_none() {
        return;
    }
    if len == 0 {
        close_lists();
        return;
    }
    // SAFETY: The caller keeps the message readable during this call.
    let Some(message) = (unsafe { input(bytes, len) }) else {
        return;
    };
    STATE.with_borrow(|s| {
        if let Some(e) = &s.lists {
            e.apply.setEnabled(true);
            e.status.setStringValue(&string(message));
            e.status.setTextColor(Some(&NSColor::systemOrangeColor()));
        }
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
    STATE.with_borrow_mut(|s| {
        let Some((pane, edit)) = s.edit.take() else {
            return std::ptr::null();
        };
        // SAFETY: The caller supplies writable storage for the pane identifier.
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
    // SAFETY: The caller keeps the message readable during this call.
    let Some(message) = (unsafe { input(bytes, len) }) else {
        return;
    };
    STATE.with_borrow(|s| {
        if let Some(shield) = &s.shield {
            shield.apply.setEnabled(true);
            shield.status.setStringValue(&string(message));
            shield
                .status
                .setTextColor(Some(&NSColor::systemOrangeColor()));
        }
    });
}
