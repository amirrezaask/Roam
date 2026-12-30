//! Native, per-origin website permission settings. Edits are applied by the
//! browser engine against its persistent Chromium request context.
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, ProtocolObject};
use objc2::{MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSAlert, NSAlertFirstButtonReturn, NSAppearanceCustomization,
    NSBackingStoreType, NSBezelStyle, NSButton, NSColor, NSControlTextEditingDelegate, NSFont,
    NSLineBreakMode, NSPopUpButton, NSScrollView, NSTableColumn, NSTableView,
    NSTableViewDataSource, NSTableViewDelegate, NSTextField, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};

use super::{mtm, root};

pub(crate) enum Edit {
    Set {
        origin: String,
        category: usize,
        choice: isize,
    },
    Reset {
        origin: String,
    },
}

impl Edit {
    pub(crate) fn origin(&self) -> &str {
        match self {
            Self::Set { origin, .. } | Self::Reset { origin } => origin,
        }
    }
}

#[derive(Default)]
struct State {
    sites: Vec<(String, [u32; 4])>,
    ui: Option<Ui>,
    edits: VecDeque<Edit>,
    notification_requests: BTreeMap<String, u64>,
    next_request: u64,
}

struct Ui {
    window: Retained<NSWindow>,
    table: Retained<NSTableView>,
    reset: Retained<NSButton>,
    empty: Retained<NSTextField>,
    _target: Retained<WebsiteTarget>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

// UserNotifications may complete on a background queue.
#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}
static NOTIFICATION_RESULTS: Mutex<Vec<(u64, bool)>> = Mutex::new(Vec::new());

fn request_notifications(id: u64) {
    // SAFETY: The framework copies the completion block. It only writes to a
    // synchronized queue and never touches AppKit off the main thread.
    unsafe {
        let center: *mut AnyObject = AnyClass::get(c"UNUserNotificationCenter")
            .map(|class| msg_send![class, currentNotificationCenter])
            .unwrap_or(std::ptr::null_mut());
        if center.is_null() {
            NOTIFICATION_RESULTS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((id, false));
            return;
        }
        let completion = RcBlock::new(move |granted: Bool, error: *mut AnyObject| {
            NOTIFICATION_RESULTS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((id, granted.as_bool() && error.is_null()));
        });
        let _: () = msg_send![center, requestAuthorizationWithOptions: 6usize, completionHandler: &*completion];
    }
}

fn notification_results() {
    let completed = {
        let mut results = NOTIFICATION_RESULTS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *results)
    };
    for (id, allowed) in completed {
        let result = STATE.with(|s| {
            let mut s = s.borrow_mut();
            let origin = s
                .notification_requests
                .iter()
                .find(|(_, request)| **request == id)
                .map(|(origin, _)| origin.clone())?;
            s.notification_requests.remove(&origin);
            if allowed {
                s.edits.push_back(Edit::Set {
                    origin,
                    category: 3,
                    choice: 1,
                });
            }
            Some((
                s.ui.as_ref().map(|ui| ui.window.clone()),
                s.ui.as_ref().map(|ui| ui.table.clone()),
            ))
        });
        let Some((window, table)) = result else {
            continue;
        };
        if !allowed {
            if let Some(table) = table {
                table.reloadData();
            }
            if let Some(window) = window
                && window.isVisible()
                && window.attachedSheet().is_none()
            {
                let alert = NSAlert::new(mtm());
                alert.setMessageText(&string("Roam can’t send notifications"));
                alert.setInformativeText(&string(
                    "Check System Settings → Notifications → Roam, then try again.",
                ));
                alert.addButtonWithTitle(&string("OK"));
                alert.beginSheetModalForWindow_completionHandler(&window, None);
            }
        }
    }
}

fn string(value: &str) -> Retained<NSString> {
    NSString::from_str(value)
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

const COLUMNS: [&str; 5] = [
    "Website",
    "Camera",
    "Microphone",
    "Location",
    "Notifications",
];
const WIDTHS: [f64; 5] = [280.0, 115.0, 125.0, 115.0, 145.0];
const CHOICES: [&str; 3] = ["Ask", "Allow", "Deny"];

define_class!(
    // SAFETY: NSObject has no subclassing requirements and the target has no ivars.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct WebsiteTarget;

    // SAFETY: NSObject supplies the protocol implementation.
    unsafe impl NSObjectProtocol for WebsiteTarget {}

    // SAFETY: The data source and delegate use the documented AppKit signatures.
    unsafe impl NSTableViewDataSource for WebsiteTarget {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _: &NSTableView) -> isize {
            STATE.with(|s| s.borrow().sites.len() as isize)
        }
    }

    // SAFETY: This marker protocol has no additional callbacks.
    unsafe impl NSControlTextEditingDelegate for WebsiteTarget {}

    unsafe impl NSTableViewDelegate for WebsiteTarget {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view_for_column(&self, _: &NSTableView, column: Option<&NSTableColumn>, row: isize) -> Option<Retained<NSView>> {
            column_view(self, column, row)
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_changed(&self, _: &objc2_foundation::NSNotification) {
            let controls = STATE.with(|s| s.borrow().ui.as_ref().map(|ui| (ui.table.clone(), ui.reset.clone())));
            if let Some((table, reset)) = controls {
                reset.setEnabled(table.selectedRow() >= 0);
            }
        }
    }

    impl WebsiteTarget {
        #[unsafe(method(permissionChanged:))]
        fn changed(&self, sender: &NSPopUpButton) {
            let tag = sender.tag();
            let choice = sender.indexOfSelectedItem();
            let Ok(tag) = usize::try_from(tag) else { return };
            if !(0..3).contains(&choice) { return; }
            let request = STATE.with(|s| {
                let mut s = s.borrow_mut();
                let (origin, _) = s.sites.get(tag / 4)?;
                let origin = origin.clone();
                let category = tag % 4;
                if category == 3 {
                    s.notification_requests.remove(&origin);
                    if choice == 1 {
                        let id = s.next_request.checked_add(1)?;
                        s.next_request = id;
                        s.notification_requests.insert(origin, id);
                        return Some(id);
                    }
                }
                s.edits.push_back(Edit::Set { origin, category, choice });
                None
            });
            if let Some(id) = request { request_notifications(id); }
        }

        #[unsafe(method(resetWebsite:))]
        fn reset(&self, _: &NSButton) {
            let selection = STATE.with(|s| {
                let s = s.borrow();
                let ui = s.ui.as_ref()?;
                let row = usize::try_from(ui.table.selectedRow()).ok()?;
                Some((ui.window.clone(), s.sites.get(row)?.0.clone()))
            });
            let Some((window, origin)) = selection else { return };
            if window.attachedSheet().is_some() { return; }
            let alert = NSAlert::new(mtm());
            alert.setMessageText(&string("Reset website permissions?"));
            alert.setInformativeText(&string(&format!(
                "Restore the default camera, microphone, location and notification permissions for {origin}."
            )));
            alert.addButtonWithTitle(&string("Reset"));
            alert.addButtonWithTitle(&string("Cancel"));
            let completion = RcBlock::new(move |response: isize| {
                if response == NSAlertFirstButtonReturn {
                    STATE.with(|s| {
                        let mut s = s.borrow_mut();
                        s.notification_requests.remove(&origin);
                        s.edits.push_back(Edit::Reset { origin: origin.clone() });
                    });
                }
            });
            alert.beginSheetModalForWindow_completionHandler(&window, Some(&completion));
        }
    }
);

fn column_view(
    target: &WebsiteTarget,
    column: Option<&NSTableColumn>,
    row: isize,
) -> Option<Retained<NSView>> {
    let column = column?.identifier().to_string().parse::<usize>().ok()?;
    let row = usize::try_from(row).ok()?;
    let site = STATE.with(|s| s.borrow().sites.get(row).cloned())?;
    let width = *WIDTHS.get(column)?;
    let cell = NSView::initWithFrame(NSView::alloc(mtm()), rect(0.0, 0.0, width, 34.0));
    if column == 0 {
        let label = NSTextField::labelWithString(&string(&site.0), mtm());
        label.setFrame(rect(8.0, 7.0, width - 16.0, 20.0));
        label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        label.setToolTip(Some(&string(&site.0)));
        cell.addSubview(&label);
    } else {
        let category = column - 1;
        let popup = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm()),
            rect(3.0, 3.0, width - 6.0, 28.0),
            false,
        );
        for choice in CHOICES {
            popup.addItemWithTitle(&string(choice));
        }
        popup.selectItemAtIndex(i64::from(site.1[category].min(2)) as isize);
        popup.setTag((row * 4 + category) as isize);
        popup.setAccessibilityLabel(Some(&string(&format!(
            "{} for {}",
            COLUMNS[column], site.0
        ))));
        // SAFETY: The retained target implements permissionChanged:.
        unsafe {
            popup.setTarget(Some(target));
            popup.setAction(Some(sel!(permissionChanged:)));
        }
        cell.addSubview(&popup);
    }
    Some(cell)
}

impl WebsiteTarget {
    fn new() -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(());
        // SAFETY: NSObject initializes the freshly allocated target.
        unsafe { msg_send![super(this), init] }
    }
}

fn create_ui() -> Ui {
    let target = WebsiteTarget::new();
    // SAFETY: The supplied rectangle and style describe a standard AppKit window.
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm()),
            rect(0.0, 0.0, 830.0, 420.0),
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    window.setTitle(&string("Website Permissions"));
    window.setAppearance(root().window().and_then(|w| w.appearance()).as_deref());
    // SAFETY: The UI owns the window for the process lifetime and reopens it after close.
    unsafe { window.setReleasedWhenClosed(false) };
    let body = NSView::initWithFrame(NSView::alloc(mtm()), rect(0.0, 0.0, 830.0, 420.0));
    window.setContentView(Some(&body));

    let title = NSTextField::labelWithString(&string("Website Permissions"), mtm());
    title.setFrame(rect(18.0, 380.0, 500.0, 24.0));
    title.setFont(Some(&NSFont::systemFontOfSize_weight(17.0, 0.3)));
    body.addSubview(&title);
    let subtitle = NSTextField::labelWithString(
        &string("Choose a permission for each website. Changes apply to the exact origin shown."),
        mtm(),
    );
    subtitle.setFrame(rect(18.0, 355.0, 790.0, 20.0));
    subtitle.setTextColor(Some(&NSColor::secondaryLabelColor()));
    body.addSubview(&subtitle);

    let scroll =
        NSScrollView::initWithFrame(NSScrollView::alloc(mtm()), rect(18.0, 62.0, 794.0, 280.0));
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    let table = NSTableView::initWithFrame(NSTableView::alloc(mtm()), rect(0.0, 0.0, 794.0, 280.0));
    table.setRowHeight(34.0);
    table.setAllowsMultipleSelection(false);
    table.setAllowsEmptySelection(true);
    // SAFETY: The target implements both protocols and remains retained in Ui.
    unsafe {
        table.setDataSource(Some(ProtocolObject::from_ref(&*target)));
        table.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    }
    for (index, title) in COLUMNS.iter().enumerate() {
        let column = NSTableColumn::initWithIdentifier(
            NSTableColumn::alloc(mtm()),
            &string(&index.to_string()),
        );
        column.setTitle(&string(title));
        column.setWidth(WIDTHS[index]);
        column.setMinWidth(WIDTHS[index]);
        table.addTableColumn(&column);
    }
    scroll.setDocumentView(Some(&table));
    body.addSubview(&scroll);

    let empty = NSTextField::labelWithString(
        &string("No website permissions have been requested yet."),
        mtm(),
    );
    empty.setFrame(rect(40.0, 186.0, 650.0, 22.0));
    empty.setTextColor(Some(&NSColor::secondaryLabelColor()));
    body.addSubview(&empty);
    let reset = NSButton::initWithFrame(NSButton::alloc(mtm()), rect(18.0, 16.0, 170.0, 32.0));
    reset.setTitle(&string("Reset Selected…"));
    reset.setBezelStyle(NSBezelStyle::Push);
    reset.setEnabled(false);
    // SAFETY: The retained target implements resetWebsite:.
    unsafe {
        reset.setTarget(Some(&*target));
        reset.setAction(Some(sel!(resetWebsite:)));
    }
    body.addSubview(&reset);
    window.center();
    Ui {
        window,
        table,
        reset,
        empty,
        _target: target,
    }
}

pub(crate) fn update(sites: Vec<(String, [u32; 4])>) {
    let ui = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.sites = sites;
        s.ui.as_ref().map(|ui| {
            (
                ui.table.clone(),
                ui.reset.clone(),
                ui.empty.clone(),
                s.sites.is_empty(),
            )
        })
    });
    if let Some((table, reset, empty, is_empty)) = ui {
        empty.setHidden(!is_empty);
        table.reloadData();
        reset.setEnabled(table.selectedRow() >= 0);
    }
}

pub(crate) fn show() {
    let existing = STATE.with(|s| s.borrow().ui.as_ref().map(|ui| ui.window.clone()));
    let window = if let Some(window) = existing {
        window
    } else {
        let ui = create_ui();
        let window = ui.window.clone();
        let is_empty = STATE.with(|s| {
            let mut s = s.borrow_mut();
            let empty = s.sites.is_empty();
            s.ui = Some(ui);
            empty
        });
        let (table, empty) = STATE.with(|s| {
            let s = s.borrow();
            let ui = s.ui.as_ref().unwrap();
            (ui.table.clone(), ui.empty.clone())
        });
        empty.setHidden(!is_empty);
        table.reloadData();
        window
    };
    window.makeKeyAndOrderFront(None);
}

pub(crate) fn take_edit() -> Option<Edit> {
    notification_results();
    STATE.with(|s| s.borrow_mut().edits.pop_front())
}
