//! Native bookmark editing and organization. Each sheet owns a connection to the
//! same profile database, including the private window's named in-memory store.
use super::{Record, normalize_tags, records, store};
use objc2::{
    DefinedClass, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject},
    sel,
};
use objc2_app_kit::{
    NSAppearanceCustomization, NSApplication, NSBackingStoreType, NSButton, NSColor,
    NSControlTextEditingDelegate, NSOutlineView, NSOutlineViewDataSource, NSOutlineViewDelegate,
    NSScrollView, NSSearchField, NSSearchFieldDelegate, NSTableColumn, NSTableView,
    NSTableViewDataSource, NSTableViewDelegate, NSTextField, NSTextFieldDelegate, NSTokenField,
    NSView, NSWindow, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSIndexSet, NSNotification, NSObject, NSObjectProtocol, NSPoint,
    NSRect, NSSize, NSString,
};
use rusqlite::{Connection, OpenFlags};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

thread_local! {
    static ACTIVE: RefCell<Vec<Retained<BookmarkController>>> = const { RefCell::new(Vec::new()) };
    static OPEN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static CHANGED: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn take_changed() -> bool {
    CHANGED.with(|changed| changed.replace(false))
}

pub(super) fn take_open() -> Option<String> {
    OPEN.with(|queue| {
        let mut queue = queue.borrow_mut();
        if queue.is_empty() {
            None
        } else {
            Some(queue.remove(0))
        }
    })
}

struct EditorUi {
    title: Retained<NSTextField>,
    url: Retained<NSTextField>,
    tags: Retained<NSTokenField>,
    status: Retained<NSTextField>,
}

struct OrganizerUi {
    search: Retained<NSSearchField>,
    groups: Retained<NSOutlineView>,
    table: Retained<NSTableView>,
    status: Retained<NSTextField>,
    delete: Retained<NSButton>,
    edit: Retained<NSButton>,
    open: Retained<NSButton>,
}

enum Ui {
    Editor(EditorUi),
    Organizer(OrganizerUi),
}

struct ControllerIvars {
    db: RefCell<Connection>,
    path: PathBuf,
    window: Retained<NSWindow>,
    ui: RefCell<Option<Ui>>,
    original: Option<String>,
    owner: Option<Retained<BookmarkController>>,
    records: RefCell<Vec<Record>>,
    visible: RefCell<Vec<Record>>,
    groups: RefCell<Vec<Retained<NSString>>>,
    filter: RefCell<Option<String>>,
    updating: Cell<bool>,
    confirming: Cell<bool>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements. AppKit invokes this
    // controller on the main thread and its sheets retain it in ACTIVE.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ControllerIvars]
    struct BookmarkController;

    // SAFETY: NSObject implements the base protocol.
    unsafe impl NSObjectProtocol for BookmarkController {}

    // SAFETY: The controller owns its fields and handles only its search field.
    unsafe impl NSControlTextEditingDelegate for BookmarkController {
        #[unsafe(method(controlTextDidChange:))]
        fn text_changed(&self, _: &NSNotification) {
            self.filter_rows();
        }
    }
    unsafe impl NSTextFieldDelegate for BookmarkController {}
    unsafe impl NSSearchFieldDelegate for BookmarkController {}

    // SAFETY: The outline's flat root contains the retained group strings.
    unsafe impl NSOutlineViewDataSource for BookmarkController {
        #[unsafe(method(outlineView:numberOfChildrenOfItem:))]
        unsafe fn children(&self, _: &NSOutlineView, item: Option<&AnyObject>) -> isize {
            if item.is_none() { self.ivars().groups.borrow().len() as isize } else { 0 }
        }

        #[unsafe(method_id(outlineView:child:ofItem:))]
        unsafe fn child(&self, _: &NSOutlineView, index: isize, _: Option<&AnyObject>) -> Retained<AnyObject> {
            let item = self.ivars().groups.borrow()[index as usize].clone();
            // SAFETY: NSString is an NSObject, which is an AnyObject.
            unsafe { Retained::cast_unchecked(item) }
        }

        #[unsafe(method(outlineView:isItemExpandable:))]
        unsafe fn expandable(&self, _: &NSOutlineView, _: &AnyObject) -> bool { false }

        #[unsafe(method_id(outlineView:objectValueForTableColumn:byItem:))]
        unsafe fn group_value(&self, _: &NSOutlineView, _: Option<&NSTableColumn>, item: Option<&AnyObject>) -> Option<Retained<AnyObject>> {
            item.and_then(|item| {
                // SAFETY: Retain the outline's borrowed group object for the callback.
                unsafe { Retained::retain(item as *const AnyObject as *mut AnyObject) }
            })
        }
    }

    // SAFETY: Selection changes only filter the controller's current snapshot.
    unsafe impl NSOutlineViewDelegate for BookmarkController {
        #[unsafe(method(outlineViewSelectionDidChange:))]
        fn group_selected(&self, _: &NSNotification) {
            if self.ivars().updating.get() { return; }
            let selected = match self.ivars().ui.borrow().as_ref() {
                Some(Ui::Organizer(ui)) => ui.groups.selectedRow(),
                _ => return,
            };
            let filter = if selected > 0 {
                self.ivars().groups.borrow().get(selected as usize).map(|s| s.to_string())
            } else { None };
            *self.ivars().filter.borrow_mut() = filter;
            self.filter_rows();
        }
    }

    // SAFETY: Table callbacks use the visible snapshot and edits are validated
    // and persisted through the same database as the editing sheet.
    unsafe impl NSTableViewDataSource for BookmarkController {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn rows(&self, _: &NSTableView) -> isize {
            self.ivars().visible.borrow().len() as isize
        }

        #[unsafe(method_id(tableView:objectValueForTableColumn:row:))]
        fn value(&self, _: &NSTableView, column: Option<&NSTableColumn>, row: isize) -> Option<Retained<AnyObject>> {
            self.table_value(column, row)
        }

        #[unsafe(method(tableView:setObjectValue:forTableColumn:row:))]
        unsafe fn set_value(&self, _: &NSTableView, value: Option<&AnyObject>, column: Option<&NSTableColumn>, row: isize) {
            if !column.is_some_and(|c| c.identifier().to_string() == "Title") { return; }
            let Some(title) = value.and_then(|v| v.downcast_ref::<NSString>()).map(|s| s.to_string()) else { return };
            let title = title.trim();
            if title.is_empty() { return; }
            let Some(mut record) = usize::try_from(row).ok().and_then(|i| self.ivars().visible.borrow().get(i).cloned()) else { return };
            let original = record.url.clone();
            record.title = title.into();
            let result = store(&mut self.ivars().db.borrow_mut(), Some(&original), &record);
            if result.is_ok() { CHANGED.with(|changed| changed.set(true)); self.refresh(); } else { self.status("Could not rename bookmark"); }
        }
    }

    // SAFETY: Selection is used to enable the matching toolbar actions.
    unsafe impl NSTableViewDelegate for BookmarkController {
        #[unsafe(method(tableViewSelectionDidChange:))]
        fn table_selected(&self, _: &NSNotification) {
            if !self.ivars().updating.get() {
                self.ivars().confirming.set(false);
                self.update_buttons();
            }
        }
    }

    // SAFETY: Closing a sheet removes its retained controller from ACTIVE.
    unsafe impl NSWindowDelegate for BookmarkController {
        #[unsafe(method(windowWillClose:))]
        fn window_closed(&self, _: &NSNotification) {
            let _keep_alive = self.keep_alive();
            ACTIVE.with(|active| active.borrow_mut().retain(|c| !std::ptr::eq(&**c, self)));
        }
    }

    impl BookmarkController {
        #[unsafe(method(bookmarkAction:))]
        fn action(&self, sender: &NSButton) {
            match sender.tag() {
                1 => self.save(),
                2 | 6 => self.close(),
                3 => self.edit_selected(),
                4 => self.delete_selected(),
                5 => self.open_selected(),
                7 => self.add_bookmark(),
                _ => {}
            }
        }
    }
);

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn label(body: &NSView, mtm: MainThreadMarker, frame: NSRect, text: &str) -> Retained<NSTextField> {
    let field = NSTextField::initWithFrame(NSTextField::alloc(mtm), frame);
    field.setStringValue(&NSString::from_str(text));
    field.setEditable(false);
    field.setSelectable(false);
    field.setBezeled(false);
    field.setDrawsBackground(false);
    body.addSubview(&field);
    field
}

fn button(
    body: &NSView,
    controller: &BookmarkController,
    frame: NSRect,
    title: &str,
    action: isize,
) -> Retained<NSButton> {
    let button = NSButton::initWithFrame(NSButton::alloc(controller.mtm()), frame);
    button.setTitle(&NSString::from_str(title));
    button.setTag(action);
    // SAFETY: ACTIVE retains the target while the sheet and its buttons exist.
    unsafe {
        button.setTarget(Some(controller));
        button.setAction(Some(sel!(bookmarkAction:)));
    }
    body.addSubview(&button);
    button
}

fn parent_window() -> Option<Retained<NSWindow>> {
    let app = NSApplication::sharedApplication(MainThreadMarker::new()?);
    app.mainWindow().or_else(|| app.keyWindow()).or_else(|| {
        app.windows()
            .iter()
            .find(|w| w.isVisible() && w.title().to_string() == "Roam")
    })
}

fn start(
    path: &Path,
    parent: &NSWindow,
    size: NSSize,
    title: &str,
    original: Option<String>,
    owner: Option<Retained<BookmarkController>>,
) -> Option<Retained<BookmarkController>> {
    if parent.attachedSheet().is_some() {
        return None;
    }
    let mtm = MainThreadMarker::new()?;
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_URI,
    )
    .ok()?;
    db.busy_timeout(Duration::from_millis(250)).ok()?;
    // SAFETY: The frame and style describe a standard titled sheet.
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), size),
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    window.setTitle(&NSString::from_str(title));
    window.setAppearance(parent.appearance().as_deref());
    // SAFETY: The controller retains the window until it closes.
    unsafe { window.setReleasedWhenClosed(false) };
    let alloc = BookmarkController::alloc(mtm).set_ivars(ControllerIvars {
        db: RefCell::new(db),
        path: path.into(),
        window: window.clone(),
        ui: RefCell::new(None),
        original,
        owner,
        records: RefCell::new(Vec::new()),
        visible: RefCell::new(Vec::new()),
        groups: RefCell::new(Vec::new()),
        filter: RefCell::new(None),
        updating: Cell::new(false),
        confirming: Cell::new(false),
    });
    // SAFETY: NSObject's initializer consumes the allocation.
    let controller: Retained<BookmarkController> = unsafe { msg_send![super(alloc), init] };
    window.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
    ACTIVE.with(|active| active.borrow_mut().push(controller.clone()));
    Some(controller)
}

fn present(controller: &BookmarkController, parent: &NSWindow, body: &NSView) {
    let window = &controller.ivars().window;
    window.setContentView(Some(body));
    parent.beginSheet_completionHandler(window, None);
}

pub(super) fn edit(path: &Path, record: &Record, original: Option<String>) -> bool {
    let Some(parent) = parent_window() else {
        return false;
    };
    edit_from(path, &parent, record, original, None)
}

fn edit_from(
    path: &Path,
    parent: &NSWindow,
    record: &Record,
    original: Option<String>,
    owner: Option<Retained<BookmarkController>>,
) -> bool {
    let Some(controller) = start(
        path,
        parent,
        NSSize::new(500.0, 255.0),
        "Bookmark",
        original,
        owner,
    ) else {
        return false;
    };
    let mtm = controller.mtm();
    let body = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, 500.0, 255.0));
    label(&body, mtm, rect(24.0, 217.0, 450.0, 24.0), "Bookmark");
    label(&body, mtm, rect(24.0, 175.0, 62.0, 22.0), "Title");
    label(&body, mtm, rect(24.0, 139.0, 62.0, 22.0), "URL");
    label(&body, mtm, rect(24.0, 103.0, 62.0, 22.0), "Tags");
    let title = NSTextField::initWithFrame(NSTextField::alloc(mtm), rect(90.0, 174.0, 386.0, 24.0));
    title.setStringValue(&NSString::from_str(&record.title));
    body.addSubview(&title);
    let url = NSTextField::initWithFrame(NSTextField::alloc(mtm), rect(90.0, 138.0, 386.0, 24.0));
    url.setStringValue(&NSString::from_str(&record.url));
    body.addSubview(&url);
    let tags =
        NSTokenField::initWithFrame(NSTokenField::alloc(mtm), rect(90.0, 102.0, 386.0, 26.0));
    let tokens = record
        .tags
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(NSString::from_str)
        .collect::<Vec<_>>();
    let tokens = NSArray::from_retained_slice(&tokens);
    // SAFETY: NSTokenField accepts an array of represented objects, here strings.
    unsafe { tags.setObjectValue(Some(&tokens)) };
    body.addSubview(&tags);
    let status = label(&body, mtm, rect(24.0, 65.0, 450.0, 22.0), "");
    status.setTextColor(Some(&NSColor::secondaryLabelColor()));
    let cancel = button(
        &body,
        &controller,
        rect(282.0, 19.0, 92.0, 32.0),
        "Cancel",
        2,
    );
    cancel.setKeyEquivalent(&NSString::from_str("\u{1b}"));
    let save = button(&body, &controller, rect(380.0, 19.0, 96.0, 32.0), "Save", 1);
    save.setKeyEquivalent(&NSString::from_str("\r"));
    *controller.ivars().ui.borrow_mut() = Some(Ui::Editor(EditorUi {
        title: title.clone(),
        url,
        tags,
        status,
    }));
    present(&controller, parent, &body);
    controller.ivars().window.makeFirstResponder(Some(&title));
    true
}

pub(super) fn organize(path: &Path) -> bool {
    let Some(parent) = parent_window() else {
        return false;
    };
    let Some(controller) = start(
        path,
        &parent,
        NSSize::new(760.0, 470.0),
        "Bookmarks",
        None,
        None,
    ) else {
        return false;
    };
    let mtm = controller.mtm();
    let body = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, 760.0, 470.0));
    label(&body, mtm, rect(20.0, 432.0, 710.0, 24.0), "Bookmarks");
    let search =
        NSSearchField::initWithFrame(NSSearchField::alloc(mtm), rect(190.0, 395.0, 550.0, 26.0));
    search.setPlaceholderString(Some(&NSString::from_str("Search title, URL or tags")));
    search.setSendsSearchStringImmediately(true);
    // SAFETY: The controller implements the field delegate and outlives it.
    unsafe { search.setDelegate(Some(ProtocolObject::from_ref(&*controller))) };
    body.addSubview(&search);

    let sidebar =
        NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(20.0, 65.0, 154.0, 356.0));
    sidebar.setHasVerticalScroller(true);
    let groups =
        NSOutlineView::initWithFrame(NSOutlineView::alloc(mtm), rect(0.0, 0.0, 154.0, 356.0));
    let group_column =
        NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), &NSString::from_str("Tags"));
    group_column.setWidth(154.0);
    group_column.setTitle(&NSString::from_str("Tags"));
    groups.addTableColumn(&group_column);
    // SAFETY: The outline uses this column and its retained controller.
    unsafe {
        groups.setOutlineTableColumn(Some(&group_column));
        groups.setDataSource(Some(ProtocolObject::from_ref(&*controller)));
        groups.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
    }
    sidebar.setDocumentView(Some(&groups));
    body.addSubview(&sidebar);

    let scroll =
        NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(190.0, 65.0, 550.0, 320.0));
    scroll.setHasVerticalScroller(true);
    scroll.setHasHorizontalScroller(true);
    let table = NSTableView::initWithFrame(NSTableView::alloc(mtm), rect(0.0, 0.0, 550.0, 320.0));
    table.setAllowsMultipleSelection(true);
    table.setAllowsEmptySelection(true);
    table.setUsesAlternatingRowBackgroundColors(true);
    for (name, width, editable) in [
        ("Title", 160.0, true),
        ("URL", 245.0, false),
        ("Tags", 140.0, false),
    ] {
        let column =
            NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), &NSString::from_str(name));
        column.setTitle(&NSString::from_str(name));
        column.setWidth(width);
        column.setEditable(editable);
        table.addTableColumn(&column);
    }
    // SAFETY: The controller implements both protocols and remains retained.
    unsafe {
        table.setDataSource(Some(ProtocolObject::from_ref(&*controller)));
        table.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
    }
    scroll.setDocumentView(Some(&table));
    body.addSubview(&scroll);
    let status = label(&body, mtm, rect(20.0, 38.0, 720.0, 21.0), "");
    status.setTextColor(Some(&NSColor::secondaryLabelColor()));
    let open = button(&body, &controller, rect(20.0, 4.0, 80.0, 32.0), "Open", 5);
    let edit = button(&body, &controller, rect(104.0, 4.0, 80.0, 32.0), "Edit…", 3);
    let delete = button(
        &body,
        &controller,
        rect(188.0, 4.0, 110.0, 32.0),
        "Delete",
        4,
    );
    button(&body, &controller, rect(302.0, 4.0, 88.0, 32.0), "Add…", 7);
    let done = button(&body, &controller, rect(650.0, 4.0, 90.0, 32.0), "Done", 6);
    done.setKeyEquivalent(&NSString::from_str("\u{1b}"));
    *controller.ivars().ui.borrow_mut() = Some(Ui::Organizer(OrganizerUi {
        search: search.clone(),
        groups,
        table,
        status,
        delete,
        edit,
        open,
    }));
    controller.refresh();
    present(&controller, &parent, &body);
    controller.ivars().window.makeFirstResponder(Some(&search));
    true
}

impl BookmarkController {
    fn table_value(
        &self,
        column: Option<&NSTableColumn>,
        row: isize,
    ) -> Option<Retained<AnyObject>> {
        let column = column?.identifier().to_string();
        let visible = self.ivars().visible.borrow();
        let record = visible.get(usize::try_from(row).ok()?)?;
        let value = match column.as_str() {
            "Title" => &record.title,
            "URL" => &record.url,
            _ => &record.tags,
        };
        // SAFETY: NSString is an NSObject, which is an AnyObject.
        Some(unsafe { Retained::cast_unchecked(NSString::from_str(value)) })
    }

    fn status(&self, message: &str) {
        let ui = self.ivars().ui.borrow();
        let field = match ui.as_ref() {
            Some(Ui::Editor(ui)) => &ui.status,
            Some(Ui::Organizer(ui)) => &ui.status,
            None => return,
        };
        field.setStringValue(&NSString::from_str(message));
    }

    fn keep_alive(&self) -> Option<Retained<Self>> {
        ACTIVE.with(|active| {
            active
                .borrow()
                .iter()
                .find(|c| std::ptr::eq(&***c, self))
                .cloned()
        })
    }

    fn close(&self) {
        let _keep_alive = self.keep_alive();
        let window = self.ivars().window.clone();
        if let Some(parent) = window.sheetParent() {
            parent.endSheet(&window);
        }
        window.orderOut(None);
        window.close();
    }

    fn save(&self) {
        if !self.ivars().window.makeFirstResponder(None) {
            return;
        }
        let (title, raw_url, tags) = {
            let ui = self.ivars().ui.borrow();
            let Some(Ui::Editor(ui)) = ui.as_ref() else {
                return;
            };
            let title = ui.title.stringValue().to_string().trim().to_owned();
            let url = ui.url.stringValue().to_string().trim().to_owned();
            let tokens = ui
                .tags
                .objectValue()
                .and_then(|value| value.downcast::<NSArray>().ok());
            let tags = tokens.map_or_else(
                || ui.tags.stringValue().to_string(),
                |array| {
                    array
                        .iter()
                        .filter_map(|v| v.downcast_ref::<NSString>().map(ToString::to_string))
                        .collect::<Vec<_>>()
                        .join(",")
                },
            );
            (title, url, normalize_tags(&tags))
        };
        if title.is_empty() {
            self.status("Enter a title.");
            return;
        }
        let parsed = url::Url::parse(&raw_url)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https" | "file"));
        if parsed.is_none() {
            self.status("Enter a valid web or local file URL.");
            return;
        }
        let Ok(url) = super::super::super::destination(&raw_url) else {
            self.status("Enter a valid web or local file URL without credentials.");
            return;
        };
        let record = Record { title, url, tags };
        let result = store(
            &mut self.ivars().db.borrow_mut(),
            self.ivars().original.as_deref(),
            &record,
        );
        match result {
            Ok(()) => {
                CHANGED.with(|changed| changed.set(true));
                if let Some(owner) = &self.ivars().owner {
                    owner.refresh();
                }
                self.close();
            }
            Err(rusqlite::Error::SqliteFailure(error, _))
                if error.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                self.status("A bookmark already uses this URL.");
            }
            Err(_) => self.status("Could not save bookmark."),
        }
    }

    fn refresh(&self) {
        let result = records(&self.ivars().db.borrow());
        let Ok(records) = result else {
            self.status("Bookmarks unavailable.");
            return;
        };
        let tags: BTreeSet<String> = records
            .iter()
            .flat_map(|record| record.tags.split(','))
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .map(str::to_owned)
            .collect();
        let groups = std::iter::once("All Bookmarks".to_owned())
            .chain(tags)
            .map(|s| NSString::from_str(&s))
            .collect::<Vec<_>>();
        let filter = self.ivars().filter.borrow().clone();
        let index = filter
            .as_ref()
            .and_then(|f| {
                groups
                    .iter()
                    .enumerate()
                    .skip(1)
                    .find(|(_, g)| g.to_string() == *f)
                    .map(|(i, _)| i)
            })
            .unwrap_or(0);
        if index == 0 {
            *self.ivars().filter.borrow_mut() = None;
        }
        *self.ivars().records.borrow_mut() = records;
        *self.ivars().groups.borrow_mut() = groups;
        self.ivars().updating.set(true);
        if let Some(Ui::Organizer(ui)) = self.ivars().ui.borrow().as_ref() {
            ui.groups.reloadData();
            ui.groups.selectRowIndexes_byExtendingSelection(
                &NSIndexSet::indexSetWithIndex(index),
                false,
            );
        }
        self.filter_rows();
        self.ivars().updating.set(false);
        self.update_buttons();
    }

    fn filter_rows(&self) {
        let ui = self.ivars().ui.borrow();
        let Some(Ui::Organizer(ui)) = ui.as_ref() else {
            return;
        };
        let query = ui.search.stringValue().to_string().trim().to_lowercase();
        let filter = self.ivars().filter.borrow();
        let visible = self
            .ivars()
            .records
            .borrow()
            .iter()
            .filter(|record| {
                let matches_tag = filter
                    .as_ref()
                    .is_none_or(|tag| record.tags.split(',').any(|s| s.trim() == tag));
                let matches_query = query.is_empty()
                    || [&record.title, &record.url, &record.tags]
                        .iter()
                        .any(|s| s.to_lowercase().contains(&query));
                matches_tag && matches_query
            })
            .cloned()
            .collect::<Vec<_>>();
        let count = visible.len();
        *self.ivars().visible.borrow_mut() = visible;
        ui.table.reloadData();
        ui.status.setStringValue(&NSString::from_str(&format!(
            "{count} bookmark{}",
            if count == 1 { "" } else { "s" }
        )));
        self.update_buttons();
    }

    fn selected(&self) -> Vec<Record> {
        let ui = self.ivars().ui.borrow();
        let Some(Ui::Organizer(ui)) = ui.as_ref() else {
            return Vec::new();
        };
        let selection = ui.table.selectedRowIndexes();
        self.ivars()
            .visible
            .borrow()
            .iter()
            .enumerate()
            .filter(|(index, _)| selection.containsIndex(*index))
            .map(|(_, record)| record.clone())
            .collect()
    }

    fn update_buttons(&self) {
        let count = self.selected().len();
        let ui = self.ivars().ui.borrow();
        if let Some(Ui::Organizer(ui)) = ui.as_ref() {
            ui.open.setEnabled(count == 1);
            ui.edit.setEnabled(count == 1);
            ui.delete.setEnabled(count > 0);
            if !self.ivars().confirming.get() {
                ui.delete.setTitle(&NSString::from_str("Delete"));
            }
        }
    }

    fn edit_selected(&self) {
        let selected = self.selected();
        let [record] = selected.as_slice() else {
            return;
        };
        let Some(owner) = self.keep_alive() else {
            return;
        };
        let _ = edit_from(
            &self.ivars().path,
            &self.ivars().window,
            record,
            Some(record.url.clone()),
            Some(owner),
        );
    }

    fn add_bookmark(&self) {
        let Some(owner) = self.keep_alive() else {
            return;
        };
        let _ = edit_from(
            &self.ivars().path,
            &self.ivars().window,
            &Record {
                title: String::new(),
                url: String::new(),
                tags: String::new(),
            },
            None,
            Some(owner),
        );
    }

    fn delete_selected(&self) {
        let selected = self.selected();
        if selected.is_empty() {
            return;
        }
        if !self.ivars().confirming.replace(true) {
            if let Some(Ui::Organizer(ui)) = self.ivars().ui.borrow().as_ref() {
                ui.delete.setTitle(&NSString::from_str("Confirm Delete"));
            }
            self.status("Select Confirm Delete to remove the selected bookmarks.");
            return;
        }
        let result = (|| -> rusqlite::Result<()> {
            let mut db = self.ivars().db.borrow_mut();
            let transaction = db.transaction()?;
            for record in &selected {
                transaction.execute("DELETE FROM bookmarks WHERE url=?", [&record.url])?;
            }
            transaction.commit()
        })();
        self.ivars().confirming.set(false);
        if result.is_ok() {
            CHANGED.with(|changed| changed.set(true));
            self.refresh();
        } else {
            self.update_buttons();
            self.status("Could not delete bookmarks.");
        }
    }

    fn open_selected(&self) {
        let selected = self.selected();
        let [record] = selected.as_slice() else {
            return;
        };
        OPEN.with(|queue| queue.borrow_mut().push(record.url.clone()));
        self.close();
    }
}
