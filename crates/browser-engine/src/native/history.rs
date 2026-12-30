//! Native conversation history and activity navigation.

use std::cell::RefCell;

use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSBezelStyle, NSButton, NSColor, NSControl, NSControlSize, NSControlTextEditingDelegate,
    NSEvent, NSImage, NSImageView, NSLineBreakMode, NSPopover, NSPopoverBehavior, NSScrollView,
    NSSearchField, NSSearchFieldDelegate, NSTableColumn, NSTableColumnResizingOptions, NSTableView,
    NSTableViewColumnAutoresizingStyle, NSTableViewDataSource, NSTableViewDelegate,
    NSTextAlignment, NSTextField, NSTextFieldDelegate, NSTextView, NSView, NSViewController,
};
use objc2_foundation::{
    MainThreadMarker, NSDate, NSIndexSet, NSNotification, NSObject, NSObjectProtocol, NSPoint,
    NSRect, NSRectEdge, NSRelativeDateTimeFormatter, NSRelativeDateTimeFormatterUnitsStyle, NSSize,
    NSString, ns_string,
};
use serde_json::{Value, json};

use super::font;

type Submit = Box<dyn Fn(Value)>;

#[derive(Default)]
struct State {
    model: Value,
    activity: bool,
    visible: Vec<Value>,
    records: Vec<Value>,
    ui: Option<Ui>,
}

#[derive(Clone)]
struct Ui {
    popover: Retained<NSPopover>,
    search: Retained<NSSearchField>,
    table: Retained<NSTableView>,
    count: Retained<NSTextField>,
    empty: Retained<NSTextField>,
    more: Retained<NSButton>,
    scroll: Retained<NSScrollView>,
}

struct ControllerIvars {
    state: RefCell<State>,
    submit: Submit,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and the ivars have no custom drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ControllerIvars]
    struct HistoryController;

    // SAFETY: NSObject supplies the protocol implementation.
    unsafe impl NSObjectProtocol for HistoryController {}

    // SAFETY: Delegate callbacks have the signatures declared by AppKit.
    unsafe impl NSControlTextEditingDelegate for HistoryController {
        #[unsafe(method(controlTextDidChange:))]
        fn control_text_did_change(&self, _: &NSNotification) {
            self.refresh();
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        unsafe fn control_text_view_do_command_by_selector(&self, _: &NSControl, _: &NSTextView, command: Sel) -> bool {
            if command == sel!(moveDown:) {
                self.focus_rows();
                true
            } else if command == sel!(cancelOperation:) {
                self.close();
                true
            } else if command == sel!(insertNewline:) {
                self.activate(false);
                true
            } else {
                false
            }
        }
    }

    // SAFETY: These marker protocols inherit the implemented control delegate.
    unsafe impl NSTextFieldDelegate for HistoryController {}
    // SAFETY: This marker protocol inherits NSTextFieldDelegate.
    unsafe impl NSSearchFieldDelegate for HistoryController {}
    // SAFETY: Row count and view callbacks follow the AppKit signatures.
    unsafe impl NSTableViewDataSource for HistoryController {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows_in_table_view(&self, _: &NSTableView) -> isize {
            self.ivars().state.borrow().visible.len() as isize
        }
    }
    // SAFETY: The view callback returns a newly retained AppKit view.
    unsafe impl NSTableViewDelegate for HistoryController {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn table_view_view_for_table_column_row(&self, _: &NSTableView, _: Option<&NSTableColumn>, row: isize) -> Option<Retained<NSView>> {
            let state = self.ivars().state.borrow();
            let record = usize::try_from(row).ok().and_then(|index| state.visible.get(index)).cloned();
            let activity = state.activity;
            drop(state);
            record.map(|record| row_view(&record, activity, self.mtm()))
        }
    }

    impl HistoryController {
        #[unsafe(method(historyActivate:))]
        fn table_activate(&self, _: Option<&AnyObject>) {
            self.activate(true);
        }

        #[unsafe(method(historyMore:))]
        fn more(&self, _: Option<&AnyObject>) {
            (self.ivars().submit)(json!({"action": "more"}));
        }
    }
);

struct TableIvars {
    controller: Weak<HistoryController>,
}

define_class!(
    // SAFETY: NSTableView supports subclassing and the override forwards unhandled keys.
    #[unsafe(super = NSTableView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = TableIvars]
    struct HistoryTable;

    impl HistoryTable {
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            match event.keyCode() {
                36 | 76 => {
                    if let Some(controller) = self.ivars().controller.load() {
                        controller.activate(false);
                    }
                }
                53 => {
                    if let Some(controller) = self.ivars().controller.load() {
                        controller.close();
                    }
                }
                _ => {
                    // SAFETY: The superclass implements keyDown: with this signature.
                    let _: () = unsafe { msg_send![super(self), keyDown: event] };
                }
            }
        }
    }
);

/// Owns the popover and its delegate for the lifetime of the agent pane.
pub(crate) struct History {
    controller: Retained<HistoryController>,
}

impl History {
    pub(crate) fn new(submit: impl Fn(Value) + 'static) -> Self {
        let mtm = MainThreadMarker::new().expect("history must be created on the main thread");
        let this = HistoryController::alloc(mtm).set_ivars(ControllerIvars {
            state: RefCell::new(State::default()),
            submit: Box::new(submit),
        });
        // SAFETY: NSObject's init returns the allocated instance.
        let controller = unsafe { msg_send![super(this), init] };
        Self { controller }
    }

    pub(crate) fn apply(&self, model: &Value) {
        let shown = {
            let mut state = self.controller.ivars().state.borrow_mut();
            state.model = model.clone();
            state.ui.as_ref().is_some_and(|ui| ui.popover.isShown())
        };
        if shown {
            self.controller.update_records();
            self.controller.refresh();
        }
    }

    pub(crate) fn show_from(&self, anchor: &NSView, activity: bool) {
        self.controller.show_from(anchor, activity);
    }
}

fn string(record: &Value, key: &str) -> String {
    record[key].as_str().unwrap_or_default().to_owned()
}

fn title(record: &Value) -> String {
    let name = string(record, "name");
    let preview = string(record, "preview");
    let value = if !name.is_empty() { name } else { preview };
    if value.is_empty() {
        "Untitled conversation".into()
    } else {
        value
            .chars()
            .map(|c| if c.is_whitespace() { ' ' } else { c })
            .collect()
    }
}

fn origin(record: &Value) -> String {
    let mut value = string(record, "originator");
    if value.is_empty() {
        value = string(record, "source");
    }
    match value.as_str() {
        "roam" | "ply" => "Roam".into(),
        "codex_cli_rs" => "Codex CLI".into(),
        "codex_desktop" => "Codex Desktop".into(),
        "" => "Unknown origin".into(),
        _ => value,
    }
}

fn directory(record: &Value) -> String {
    let cwd = string(record, "cwd");
    if let Some(home) = std::env::var_os("HOME").and_then(|s| s.into_string().ok()) {
        if cwd == home {
            return "~".into();
        }
        if let Some(rest) = cwd.strip_prefix(&home).filter(|s| s.starts_with('/')) {
            return format!("~{rest}");
        }
    }
    cwd
}

fn identity(record: &Value) -> String {
    if record["owner"].is_number() {
        format!("pane:{}", record["owner"])
    } else {
        format!("thread:{}", string(record, "id"))
    }
}

fn relative_time(record: &Value) -> String {
    let Some(stamp) = record["updatedAt"]
        .as_f64()
        .filter(|n| *n > 0.0 && n.is_finite())
    else {
        return String::new();
    };
    let date = NSDate::dateWithTimeIntervalSince1970(stamp);
    let formatter = NSRelativeDateTimeFormatter::new();
    formatter.setUnitsStyle(NSRelativeDateTimeFormatterUnitsStyle::Short);
    formatter
        .localizedStringForDate_relativeToDate(&date, &NSDate::date())
        .to_string()
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

fn label(
    value: &str,
    size: f64,
    weight: f64,
    color: &NSColor,
    mtm: MainThreadMarker,
) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&NSString::from_str(value), mtm);
    field.setFont(Some(&font(size, weight)));
    field.setTextColor(Some(color));
    field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    field.setMaximumNumberOfLines(1);
    field
}

fn row_view(record: &Value, activity: bool, mtm: MainThreadMarker) -> Retained<NSView> {
    let row = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, 396.0, 66.0));
    let title = title(record);
    let mut parts = vec![origin(record)];
    let mut state = string(record, "state");
    if state.is_empty() && record["owner"].is_number() {
        state = format!("Open in pane {}", record["owner"]);
    }
    if state.is_empty() && activity {
        state = "Active".into();
    }
    if !state.is_empty() {
        parts.push(state);
    }
    let time = relative_time(record);
    if !time.is_empty() {
        parts.push(time);
    }
    let detail = parts.join(" · ");
    let mut path = directory(record);
    if path.is_empty() {
        path = "Working directory unavailable".into();
    }
    let title_field = label(&title, 13.0, 0.3, &NSColor::labelColor(), mtm);
    let detail_field = label(&detail, 11.0, 0.23, &NSColor::secondaryLabelColor(), mtm);
    let path_field = label(&path, 11.0, 0.0, &NSColor::secondaryLabelColor(), mtm);
    title_field.setFrame(rect(12.0, 41.0, 372.0, 17.0));
    detail_field.setFrame(rect(12.0, 25.0, 372.0, 15.0));
    path_field.setFrame(rect(12.0, 9.0, 372.0, 15.0));
    for field in [&*title_field, &*detail_field, &*path_field] {
        field.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable);
        row.addSubview(field);
    }
    row.setToolTip(Some(&NSString::from_str(&format!(
        "{title}\n{detail}\n{path}"
    ))));
    row
}

impl HistoryController {
    fn update_records(&self) {
        let mut state = self.ivars().state.borrow_mut();
        let key = if state.activity {
            "activity"
        } else {
            "history"
        };
        state.records = state.model[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|value| value.is_object())
            .cloned()
            .collect();
    }

    fn refresh(&self) {
        let ui = self.ivars().state.borrow().ui.clone();
        let Some(ui) = ui else { return };
        let row = ui.table.selectedRow();
        let (selection, records, activity, more) = {
            let state = self.ivars().state.borrow();
            let selection = usize::try_from(row)
                .ok()
                .and_then(|index| state.visible.get(index))
                .map(identity);
            (
                selection,
                state.records.clone(),
                state.activity,
                state.model["more"].as_bool().unwrap_or(false),
            )
        };
        let scroll = ui.scroll.contentView().bounds().origin;
        let query = ui.search.stringValue().to_string().trim().to_owned();
        let visible: Vec<_> = records
            .iter()
            .filter(|record| {
                if query.is_empty() {
                    return true;
                }
                let searchable = [
                    title(record),
                    string(record, "preview"),
                    origin(record),
                    directory(record),
                    string(record, "state"),
                ]
                .join(" ");
                let range = NSString::from_str(&searchable).rangeOfString_options(
                    &NSString::from_str(&query),
                    objc2_foundation::NSStringCompareOptions::CaseInsensitiveSearch
                        | objc2_foundation::NSStringCompareOptions::DiacriticInsensitiveSearch,
                );
                range.length != 0
            })
            .cloned()
            .collect();
        let changed = {
            let mut state = self.ivars().state.borrow_mut();
            if state.visible == visible {
                false
            } else {
                state.visible.clone_from(&visible);
                true
            }
        };
        if changed {
            ui.table.reloadData();
            if let Some(selection) = selection
                && let Some(index) = visible
                    .iter()
                    .position(|record| identity(record) == selection)
            {
                ui.table.selectRowIndexes_byExtendingSelection(
                    &NSIndexSet::indexSetWithIndex(index),
                    false,
                );
            }
            let clip = ui.scroll.contentView();
            let mut bounds = clip.bounds();
            bounds.origin = scroll;
            clip.scrollToPoint(clip.constrainBoundsRect(bounds).origin);
            ui.scroll.reflectScrolledClipView(&clip);
        }
        let count = if !query.is_empty() {
            format!("{} of {}", visible.len(), records.len())
        } else if activity {
            format!("{} active", visible.len())
        } else if visible.len() == 1 {
            "1 conversation".into()
        } else {
            format!("{} conversations", visible.len())
        };
        ui.count.setStringValue(&NSString::from_str(&count));
        ui.empty.setHidden(!visible.is_empty());
        ui.empty
            .setStringValue(&NSString::from_str(if !query.is_empty() {
                "No matching conversations"
            } else if activity {
                "No active agents"
            } else {
                "No conversations yet"
            }));
        ui.more.setHidden(activity || !more);
        ui.more.setEnabled(!activity && more);
    }

    fn focus_rows(&self) {
        let ui = {
            let state = self.ivars().state.borrow();
            if state.visible.is_empty() {
                return;
            }
            state.ui.clone()
        };
        if let Some(ui) = ui {
            ui.table
                .selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(0), false);
            if let Some(window) = ui.table.window() {
                window.makeFirstResponder(Some(&ui.table));
            }
        }
    }

    fn activate(&self, clicked: bool) {
        let ui = self.ivars().state.borrow().ui.clone();
        let Some(ui) = ui else { return };
        let row = if clicked {
            ui.table.clickedRow()
        } else {
            ui.table.selectedRow()
        };
        if clicked && row < 0 {
            return;
        }
        let event = {
            let state = self.ivars().state.borrow();
            let index = if row < 0 { 0 } else { row as usize };
            let Some(record) = state.visible.get(index) else {
                return;
            };
            if record["owner"].is_number() {
                json!({"action": "jump", "pane": record["owner"]})
            } else {
                let thread = string(record, "id");
                if thread.is_empty() {
                    return;
                }
                json!({"action": "resume", "threadId": thread})
            }
        };
        self.close();
        (self.ivars().submit)(event);
    }

    fn close(&self) {
        let popover = self
            .ivars()
            .state
            .borrow()
            .ui
            .as_ref()
            .map(|ui| ui.popover.clone());
        if let Some(popover) = popover {
            // SAFETY: A nil sender is valid for closing this popover.
            unsafe { popover.performClose(None) };
        }
    }

    fn show_from(&self, anchor: &NSView, activity: bool) {
        if anchor.window().is_none() {
            return;
        }
        self.close();
        {
            let mut state = self.ivars().state.borrow_mut();
            state.activity = activity;
            state.visible.clear();
            state.ui = None;
        }
        self.update_records();

        let mtm = self.mtm();
        let body = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, 420.0, 438.0));
        let controller = NSViewController::new(mtm);
        controller.setView(&body);
        controller.setPreferredContentSize(NSSize::new(420.0, 438.0));

        let icon = NSImageView::new(mtm);
        icon.setFrame(rect(16.0, 403.0, 19.0, 19.0));
        let symbol = if activity {
            ns_string!("waveform.path")
        } else {
            ns_string!("clock.arrow.circlepath")
        };
        icon.setImage(
            NSImage::imageWithSystemSymbolName_accessibilityDescription(symbol, None).as_deref(),
        );
        icon.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        body.addSubview(&icon);

        let heading = label(
            if activity {
                "Agent activity"
            } else {
                "Conversation history"
            },
            16.0,
            0.3,
            &NSColor::labelColor(),
            mtm,
        );
        heading.setFrame(rect(43.0, 401.0, 350.0, 23.0));
        body.addSubview(&heading);

        let search = NSSearchField::new(mtm);
        search.setFrame(rect(16.0, 365.0, 388.0, 26.0));
        search.setPlaceholderString(Some(if activity {
            ns_string!("Search active agents")
        } else {
            ns_string!("Search conversations")
        }));
        search.setSendsSearchStringImmediately(true);
        // SAFETY: The controller implements NSSearchFieldDelegate and outlives the search field.
        unsafe { search.setDelegate(Some(ProtocolObject::from_ref(self))) };
        body.addSubview(&search);

        let scroll =
            NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(8.0, 52.0, 404.0, 303.0));
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setDrawsBackground(false);
        let table_alloc = HistoryTable::alloc(mtm).set_ivars(TableIvars {
            controller: Weak::new(self),
        });
        // SAFETY: The superclass initializer accepts an NSRect.
        let table: Retained<HistoryTable> =
            unsafe { msg_send![super(table_alloc), initWithFrame: rect(0.0, 0.0, 404.0, 303.0)] };
        table.setRowHeight(66.0);
        table.setIntercellSpacing(NSSize::new(0.0, 2.0));
        table.setBackgroundColor(&NSColor::clearColor());
        table
            .setSelectionHighlightStyle(objc2_app_kit::NSTableViewSelectionHighlightStyle::Regular);
        table.setAllowsEmptySelection(true);
        table.setAllowsMultipleSelection(false);
        table.setUsesAlternatingRowBackgroundColors(false);
        table.setColumnAutoresizingStyle(
            NSTableViewColumnAutoresizingStyle::UniformColumnAutoresizingStyle,
        );
        // SAFETY: The controller implements both protocols and remains owned by History.
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(self)));
            table.setDelegate(Some(ProtocolObject::from_ref(self)));
            table.setTarget(Some(self));
            table.setAction(Some(sel!(historyActivate:)));
            let _: () = msg_send![&*table, setHeaderView: None::<&AnyObject>];
        }
        let column = NSTableColumn::initWithIdentifier(
            NSTableColumn::alloc(mtm),
            ns_string!("Conversation"),
        );
        column.setWidth(404.0);
        column.setResizingMask(NSTableColumnResizingOptions::AutoresizingMask);
        table.addTableColumn(&column);
        table.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable);
        scroll.setDocumentView(Some(&table));
        body.addSubview(&scroll);

        let empty = label("", 13.0, 0.0, &NSColor::secondaryLabelColor(), mtm);
        empty.setAlignment(NSTextAlignment::Center);
        empty.setFrame(rect(18.0, 192.0, 384.0, 22.0));
        body.addSubview(&empty);

        let separator = objc2_app_kit::NSBox::new(mtm);
        separator.setBoxType(objc2_app_kit::NSBoxType::Separator);
        separator.setFrame(rect(16.0, 43.0, 388.0, 1.0));
        body.addSubview(&separator);
        let count = label("", 11.0, 0.0, &NSColor::secondaryLabelColor(), mtm);
        count.setFrame(rect(20.0, 13.0, 210.0, 18.0));
        body.addSubview(&count);
        // SAFETY: The target implements historyMore:.
        let more = unsafe {
            NSButton::buttonWithTitle_target_action(
                ns_string!("Load More"),
                Some(self),
                Some(sel!(historyMore:)),
                mtm,
            )
        };
        more.setBezelStyle(NSBezelStyle::Push);
        more.setControlSize(NSControlSize::Small);
        more.setFrame(rect(310.0, 10.0, 94.0, 24.0));
        body.addSubview(&more);

        let popover = NSPopover::new(mtm);
        popover.setBehavior(NSPopoverBehavior::Transient);
        popover.setContentViewController(Some(&controller));
        popover.setContentSize(NSSize::new(420.0, 438.0));
        {
            let mut state = self.ivars().state.borrow_mut();
            state.ui = Some(Ui {
                popover: popover.clone(),
                search: search.clone(),
                table: table.into_super(),
                count,
                empty,
                more,
                scroll,
            });
        }
        self.refresh();
        popover.showRelativeToRect_ofView_preferredEdge(anchor.bounds(), anchor, NSRectEdge::MaxY);
        if let Some(window) = search.window() {
            window.makeFirstResponder(Some(&search));
        }
    }
}
