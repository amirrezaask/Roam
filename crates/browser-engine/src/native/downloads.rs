use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::{CString, c_char};

use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSBackingStoreType, NSBezelStyle, NSButton, NSCellImagePosition,
    NSColor, NSControlSize, NSControlTextEditingDelegate, NSEvent, NSImage, NSImageScaling,
    NSImageView, NSMenu, NSMenuItem, NSModalResponse, NSPopover, NSPopoverBehavior,
    NSProgressIndicator, NSProgressIndicatorStyle, NSSavePanel, NSScrollView, NSSearchField,
    NSSearchToolbarItem, NSTableCellView, NSTableColumn, NSTableColumnResizingOptions, NSTableView,
    NSTableViewColumnAutoresizingStyle, NSTableViewDataSource, NSTableViewDelegate,
    NSTextAlignment, NSTextField, NSToolbar, NSToolbarDelegate, NSToolbarDisplayMode,
    NSToolbarItem, NSView, NSViewController, NSWindow, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSByteCountFormatter, NSByteCountFormatterCountStyle, NSFileManager, NSIndexSet,
    NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSRectEdge, NSSize,
    NSSortDescriptor, NSString, NSURL,
};
use serde_json::Value;

use super::{font, mtm, root};

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(
        NSPoint::new(x, y),
        NSSize::new(width.max(0.0), height.max(0.0)),
    )
}

fn string(value: &str) -> Retained<NSString> {
    NSString::from_str(value)
}

define_class!(
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    struct DownloadFlippedView;
    unsafe impl NSObjectProtocol for DownloadFlippedView {}
    impl DownloadFlippedView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool { true }
    }
);

impl DownloadFlippedView {
    fn new(frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm());
        // SAFETY: NSView's initializer initializes the allocated subclass.
        unsafe { msg_send![this, initWithFrame: frame] }
    }
}

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct DownloadTarget;
    unsafe impl NSObjectProtocol for DownloadTarget {}
    unsafe impl NSToolbarDelegate for DownloadTarget {
        #[unsafe(method_id(toolbarDefaultItemIdentifiers:))]
        fn toolbar_defaults(&self, _: &NSToolbar) -> Retained<NSArray<NSString>> { toolbar_identifiers() }

        #[unsafe(method_id(toolbarAllowedItemIdentifiers:))]
        fn toolbar_allowed(&self, _: &NSToolbar) -> Retained<NSArray<NSString>> { toolbar_identifiers() }

        #[unsafe(method_id(toolbar:itemForItemIdentifier:willBeInsertedIntoToolbar:))]
        fn toolbar_item(&self, _: &NSToolbar, id: &NSString, _: bool) -> Option<Retained<NSToolbarItem>> {
            match id.to_string().as_str() {
                "RoamDownloadSearch" => {
                    let item = NSSearchToolbarItem::initWithItemIdentifier(NSSearchToolbarItem::alloc(mtm()), id);
                    item.setLabel(&string("Search"));
                    let field = NSSearchField::new(mtm());
                    field.setPlaceholderString(Some(&string("Search Downloads")));
                    field.setSendsSearchStringImmediately(true);
                    let query = UI.with(|ui| ui.borrow().manager_query.clone());
                    field.setStringValue(&string(&query));
                    // SAFETY: This retained target receives the search field's delegate callbacks.
                    unsafe { let _: () = msg_send![&*field, setDelegate: self]; }
                    item.setSearchField(&field);
                    Some(item.into_super())
                }
                "RoamClearDownloads" => {
                    let item = NSToolbarItem::initWithItemIdentifier(NSToolbarItem::alloc(mtm()), id);
                    item.setLabel(&string("Clear Finished"));
                    item.setToolTip(Some(&string("Remove finished download records")));
                    item.setImage(NSImage::imageWithSystemSymbolName_accessibilityDescription(
                        &string("trash"), Some(&string("Clear Finished"))).as_deref());
                    // SAFETY: The target implements clearFinishedDownloads:.
                    unsafe {
                        item.setTarget(Some(self));
                        item.setAction(Some(sel!(clearFinishedDownloads:)));
                    }
                    Some(item)
                }
                _ => None,
            }
        }
    }

    impl DownloadTarget {
        #[unsafe(method(showDownloadManager:))]
        fn show_manager(&self, _sender: &AnyObject) { roam_download_show(true); }

        #[unsafe(method(cancelDownload:))]
        fn cancel(&self, sender: &NSButton) { enqueue(sender.tag() as u64, 1); }

        #[unsafe(method(revealDownload:))]
        fn reveal(&self, sender: &NSButton) { enqueue(sender.tag() as u64, 2); }

        #[unsafe(method(windowDidResize:))]
        fn resized(&self, _notification: &NSNotification) { render_manager(); }

        #[unsafe(method(nextDownloadPrompt))]
        fn next_prompt(&self) { next_prompt(); }

        #[unsafe(method(controlTextDidChange:))]
        fn search_changed(&self, notification: &NSNotification) {
            let Some(field) = notification.object().and_then(|o| o.downcast::<NSSearchField>().ok()) else { return };
            let query = field.stringValue().to_string();
            UI.with(|ui| ui.borrow_mut().manager_query = query);
            render_manager();
        }

        #[unsafe(method(clearFinishedDownloads:))]
        fn clear_finished(&self, _: &AnyObject) { enqueue(0, 3); }
    }
);

fn toolbar_identifiers() -> Retained<NSArray<NSString>> {
    // SAFETY: AppKit provides this standard toolbar identifier.
    let flexible = unsafe { objc2_app_kit::NSToolbarFlexibleSpaceItemIdentifier };
    NSArray::from_retained_slice(&[
        string("RoamDownloadSearch"),
        flexible.retain(),
        string("RoamClearDownloads"),
    ])
}

impl DownloadTarget {
    fn new() -> Retained<Self> {
        let this = Self::alloc(mtm());
        // SAFETY: NSObject's init initializes the allocated subclass.
        unsafe { msg_send![this, init] }
    }
}

#[repr(C)]
pub struct DownloadResult {
    id: u64,
    path: *const c_char,
}

#[repr(C)]
pub struct DownloadCommand {
    id: u64,
    action: i32,
}

// Each table owns its data source. AppKit recycles cell views as rows scroll.
struct TableState {
    rows: RefCell<Vec<Value>>,
    manager: bool,
}

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = TableState]
    struct DownloadTableSource;
    unsafe impl NSObjectProtocol for DownloadTableSource {}
    unsafe impl NSTableViewDataSource for DownloadTableSource {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn row_count(&self, _: &NSTableView) -> isize {
            self.ivars().rows.borrow().len() as isize
        }

        #[unsafe(method(tableView:sortDescriptorsDidChange:))]
        fn sort_changed(&self, _: &NSTableView, _: &NSArray<NSSortDescriptor>) {
            if self.ivars().manager {
                render_manager();
            }
        }
    }
    unsafe impl NSControlTextEditingDelegate for DownloadTableSource {}
    unsafe impl NSTableViewDelegate for DownloadTableSource {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn cell(&self, table: &NSTableView, column: Option<&NSTableColumn>, row: isize) -> Option<Retained<NSView>> {
            self.cell_view(table, column, row)
        }
    }

    impl DownloadTableSource {
        #[unsafe(method(cancelMenuDownload:))]
        fn cancel_menu(&self, sender: &NSMenuItem) { enqueue(sender.tag() as u64, 1); }

        #[unsafe(method(revealMenuDownload:))]
        fn reveal_menu(&self, sender: &NSMenuItem) { enqueue(sender.tag() as u64, 2); }

        #[unsafe(method(removeMenuDownload:))]
        fn remove_menu(&self, sender: &NSMenuItem) { enqueue(sender.tag() as u64, 4); }

        #[unsafe(method(downloadOpen:))]
        fn open(&self, sender: &NSTableView) { self.open_selected(sender); }
    }
);

impl DownloadTableSource {
    fn new(manager: bool) -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(TableState {
            rows: RefCell::default(),
            manager,
        });
        // SAFETY: NSObject initializes the source.
        unsafe { msg_send![super(this), init] }
    }

    fn open_selected(&self, sender: &NSTableView) {
        let rows = self.ivars().rows.borrow();
        if let Some(record) = usize::try_from(sender.selectedRow())
            .ok()
            .and_then(|i| rows.get(i))
            && record["status"] == "complete"
        {
            enqueue(record["id"].as_u64().unwrap_or_default(), 2);
        }
    }

    fn cell_view(
        &self,
        table: &NSTableView,
        column: Option<&NSTableColumn>,
        row: isize,
    ) -> Option<Retained<NSView>> {
        let column = column?;
        let key = column.identifier().to_string();
        let record = self
            .ivars()
            .rows
            .borrow()
            .get(usize::try_from(row).ok()?)?
            .clone();
        let identifier = string(&format!("download-{key}"));
        // SAFETY: This source creates and owns the corresponding reusable cell class.
        let cell = unsafe { table.makeViewWithIdentifier_owner(&identifier, Some(self)) }
            .and_then(|view| view.downcast::<DownloadCell>().ok())
            .unwrap_or_else(|| DownloadCell::new(&identifier));
        cell.configure(&record, &key, column.width());
        Some(cell.into_super().into_super())
    }

    fn menu(&self, row: isize) -> Option<Retained<NSMenu>> {
        let rows = self.ivars().rows.borrow();
        let record = rows.get(usize::try_from(row).ok()?)?;
        let status = record["status"].as_str()?;
        let menu = NSMenu::new(mtm());
        let id = record["id"].as_u64().unwrap_or_default() as isize;
        // SAFETY: The source implements each action and stays alive with its table.
        unsafe {
            let add = |title: &str, action| {
                let item = menu.addItemWithTitle_action_keyEquivalent(
                    &string(title),
                    Some(action),
                    &string(""),
                );
                item.setTarget(Some(self));
                item.setTag(id);
            };
            match status {
                "active" => add("Cancel Download", sel!(cancelMenuDownload:)),
                "complete" => {
                    add("Show in Finder", sel!(revealMenuDownload:));
                    menu.addItem(&NSMenuItem::separatorItem(mtm()));
                    add("Remove from Downloads", sel!(removeMenuDownload:));
                }
                "failed" | "canceled" => add("Remove from Downloads", sel!(removeMenuDownload:)),
                _ => return None,
            }
        }
        Some(menu)
    }
}

struct TableIvars {
    source: Weak<DownloadTableSource>,
}

define_class!(
    #[unsafe(super = NSTableView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = TableIvars]
    struct DownloadTable;

    impl DownloadTable {
        #[unsafe(method_id(menuForEvent:))]
        fn context_menu(&self, event: &NSEvent) -> Option<Retained<NSMenu>> {
            self.menu_for_event(event)
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            if matches!(event.keyCode(), 36 | 76) {
                if let Some(source) = self.ivars().source.load() {
                    source.open_selected(self);
                }
            } else {
                // SAFETY: Forward unhandled keyboard events to NSTableView.
                unsafe { let _: () = msg_send![super(self), keyDown: event]; }
            }
        }
    }
);

impl DownloadTable {
    fn menu_for_event(&self, event: &NSEvent) -> Option<Retained<NSMenu>> {
        let point = self.convertPoint_fromView(event.locationInWindow(), None);
        let row = self.rowAtPoint(point);
        if row < 0 {
            return None;
        }
        self.selectRowIndexes_byExtendingSelection(
            &NSIndexSet::indexSetWithIndex(row as usize),
            false,
        );
        self.ivars().source.load()?.menu(row)
    }
}

struct CellState {
    icon: Retained<NSImageView>,
    name: Retained<NSTextField>,
    detail: Retained<NSTextField>,
    bar: Retained<NSProgressIndicator>,
    button: Retained<NSButton>,
    id: RefCell<u64>,
}

define_class!(
    #[unsafe(super = NSTableCellView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = CellState]
    struct DownloadCell;

    impl DownloadCell {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool { true }

        #[unsafe(method(downloadCellButton:))]
        fn button_clicked(&self, sender: &NSButton) {
            let action = sender.tag() as u64;
            enqueue(*self.ivars().id.borrow(), action as i32);
        }
    }
);

impl DownloadCell {
    fn new(identifier: &NSString) -> Retained<Self> {
        let icon = NSImageView::initWithFrame(NSImageView::alloc(mtm()), NSRect::ZERO);
        let name = NSTextField::labelWithString(&string(""), mtm());
        let detail = NSTextField::labelWithString(&string(""), mtm());
        let bar =
            NSProgressIndicator::initWithFrame(NSProgressIndicator::alloc(mtm()), NSRect::ZERO);
        bar.setStyle(NSProgressIndicatorStyle::Bar);
        bar.setControlSize(NSControlSize::Small);
        bar.setMinValue(0.);
        bar.setMaxValue(1.);
        let button = NSButton::initWithFrame(NSButton::alloc(mtm()), NSRect::ZERO);
        let this = Self::alloc(mtm()).set_ivars(CellState {
            icon,
            name,
            detail,
            bar,
            button,
            id: RefCell::new(0),
        });
        // SAFETY: NSTableCellView initializes the allocated subclass.
        let cell: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        // SAFETY: NSTableCellView adopts NSUserInterfaceItemIdentification.
        unsafe {
            let _: () = msg_send![&*cell, setIdentifier: identifier];
        }
        let state = cell.ivars();
        state.name.setFont(Some(&font(13., 0.23)));
        state.detail.setFont(Some(&font(11., 0.)));
        state
            .detail
            .setTextColor(Some(&NSColor::secondaryLabelColor()));
        state
            .icon
            .setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        // SAFETY: The cell implements the action and owns the button.
        unsafe {
            let _: () = msg_send![&*state.name, setLineBreakMode: 5isize];
            let _: () = msg_send![&*state.detail, setLineBreakMode: 5isize];
            let _: () = msg_send![&*state.button, setTarget: &*cell];
            let _: () = msg_send![&*state.button, setAction: sel!(downloadCellButton:)];
        }
        for child in [&*state.name as &NSView, &*state.detail, &*state.bar] {
            child.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        }
        state
            .button
            .setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
        state.button.setBordered(false);
        for child in [
            &*state.icon as &NSView,
            &*state.name,
            &*state.detail,
            &*state.bar,
            &*state.button,
        ] {
            cell.addSubview(child);
        }
        cell
    }

    fn configure(&self, record: &Value, key: &str, width: f64) {
        let state = self.ivars();
        *state.id.borrow_mut() = record["id"].as_u64().unwrap_or_default();
        let status = record["status"].as_str().unwrap_or_default();
        let received = record["received"].as_i64().unwrap_or_default();
        let total = record["total"].as_i64().unwrap_or_default();
        let active = status == "active";
        let complete = status == "complete";
        let primary = key == "name";
        for child in [
            &*state.icon as &NSView,
            &*state.detail,
            &*state.bar,
            &*state.button,
        ] {
            child.setHidden(!primary);
        }
        if !primary {
            state
                .name
                .setFrame(rect(7., 17., (width - 14.).max(0.), 20.));
            state.name.setStringValue(&string(match key {
                "status" => status_label(status),
                "size" => {
                    state.name.setStringValue(&string(&file_size(if total > 0 {
                        total
                    } else {
                        received
                    })));
                    return;
                }
                _ => "",
            }));
            return;
        }
        let path = record["path"].as_str().unwrap_or_default();
        let name = display_name(record);
        let icon = if complete && !path.is_empty() {
            Some(NSWorkspace::sharedWorkspace().iconForFile(&string(path)))
        } else {
            NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &string(match status {
                    "failed" => "exclamationmark.triangle",
                    "canceled" => "xmark.circle",
                    _ => "doc.badge.arrow.down",
                }),
                None,
            )
        };
        state.icon.setImage(icon.as_deref());
        let tint = icon
            .as_ref()
            .filter(|i| i.isTemplate())
            .map(|_| NSColor::secondaryLabelColor());
        state.icon.setContentTintColor(tint.as_deref());
        state.icon.setFrame(rect(10., 13., 34., 34.));
        let text_width = (width - 100.).max(0.);
        state.name.setFrame(rect(54., 8., text_width, 19.));
        state.name.setStringValue(&string(name));
        state.name.setToolTip(Some(&string(name)));
        state.detail.setFrame(rect(54., 28., text_width, 17.));
        state.bar.setFrame(rect(54., 47., text_width, 5.));
        state.bar.setHidden(!active);
        state.button.setHidden(!active && !complete);
        if active {
            self.progress(received, total);
        } else {
            let detail = if complete && received > 0 {
                file_size(received)
            } else {
                status_label(status).to_owned()
            };
            state.detail.setStringValue(&string(&detail));
        }
        let title = if active {
            "Cancel download"
        } else {
            "Show in Finder"
        };
        let symbol = if active {
            "xmark.circle.fill"
        } else {
            "magnifyingglass"
        };
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &string(symbol),
            Some(&string(title)),
        );
        state
            .button
            .setFrame(rect((width - 37.).max(0.), 15., 28., 28.));
        state.button.setImage(image.as_deref());
        state
            .button
            .setImagePosition(NSCellImagePosition::ImageOnly);
        state
            .button
            .setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        state.button.setToolTip(Some(&string(title)));
        state.button.setTag(if active { 1 } else { 2 });
    }

    fn progress(&self, received: i64, total: i64) {
        let state = self.ivars();
        if total > 0 {
            if state.bar.isIndeterminate() {
                // SAFETY: AppKit allows a nil animation sender.
                unsafe { state.bar.stopAnimation(None) };
                state.bar.setIndeterminate(false);
            }
            let fraction = (received as f64 / total as f64).clamp(0., 1.);
            state.bar.setDoubleValue(fraction);
            state.detail.setStringValue(&string(&format!(
                "{} of {} · {:.0}%",
                file_size(received),
                file_size(total),
                fraction * 100.
            )));
        } else {
            state.bar.setIndeterminate(true);
            // SAFETY: AppKit allows a nil animation sender.
            unsafe { state.bar.startAnimation(None) };
            state
                .detail
                .setStringValue(&string(&format!("{} received", file_size(received))));
        }
    }
}

fn display_name(record: &Value) -> &str {
    let path = record["path"].as_str().unwrap_or_default();
    let name = if record["status"] == "complete" && !path.is_empty() {
        path.rsplit('/').next().unwrap_or_default()
    } else {
        record["name"].as_str().unwrap_or_default()
    };
    if name.is_empty() { "Download" } else { name }
}

fn status_label(status: &str) -> &str {
    match status {
        "complete" => "Completed",
        "active" => "Downloading",
        "failed" => "Failed",
        "canceled" => "Canceled",
        _ => "",
    }
}

struct View {
    container: Retained<DownloadFlippedView>,
    scroll: Retained<NSScrollView>,
    table: Retained<DownloadTable>,
    source: Retained<DownloadTableSource>,
    manager: bool,
}

impl View {
    fn new(frame: NSRect, manager: bool) -> Self {
        let container = DownloadFlippedView::new(frame);
        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm()), NSRect::ZERO);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setDrawsBackground(false);
        let source = DownloadTableSource::new(manager);
        let allocated = DownloadTable::alloc(mtm()).set_ivars(TableIvars {
            source: Weak::new(&source),
        });
        // SAFETY: NSTableView initializes the allocated subclass.
        let table: Retained<DownloadTable> =
            unsafe { msg_send![super(allocated), initWithFrame: NSRect::ZERO] };
        table.setRowHeight(60.);
        table.setIntercellSpacing(NSSize::new(0., 1.));
        table.setBackgroundColor(&NSColor::clearColor());
        table.setAllowsEmptySelection(true);
        table.setAllowsMultipleSelection(false);
        table.setAllowsColumnReordering(false);
        table.setColumnAutoresizingStyle(
            NSTableViewColumnAutoresizingStyle::FirstColumnOnlyAutoresizingStyle,
        );
        table.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        // SAFETY: The source implements the table protocols and lives as long as the view.
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(&*source)));
            table.setDelegate(Some(ProtocolObject::from_ref(&*source)));
            table.setTarget(Some(&*source));
            table.setDoubleAction(Some(sel!(downloadOpen:)));
            if !manager {
                let _: () = msg_send![&*table, setHeaderView: None::<&AnyObject>];
            }
        }
        let columns: &[(&str, &str, f64)] = if manager {
            &[
                ("name", "Name", 340.),
                ("status", "Status", 105.),
                ("size", "Size", 90.),
            ]
        } else {
            &[("name", "Name", 340.)]
        };
        for &(key, title, width) in columns {
            let column =
                NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm()), &string(key));
            column.setTitle(&string(title));
            column.setWidth(width);
            column.setMinWidth(if key == "name" { 120. } else { 60. });
            column.setResizingMask(NSTableColumnResizingOptions::AutoresizingMask);
            if manager {
                let sort =
                    NSSortDescriptor::sortDescriptorWithKey_ascending(Some(&string(key)), true);
                column.setSortDescriptorPrototype(Some(&sort));
            }
            table.addTableColumn(&column);
        }
        scroll.setDocumentView(Some(&*table));
        container.addSubview(&scroll);
        Self {
            container,
            scroll,
            table,
            source,
            manager,
        }
    }

    fn render(&mut self, records: &[Value], query: &str, target: &DownloadTarget) {
        let bounds = self.container.bounds();
        let (width, height) = (bounds.size.width, bounds.size.height);
        if width < 200. || height < 100. {
            return;
        }
        let selected = self
            .source
            .ivars()
            .rows
            .borrow()
            .get(self.table.selectedRow() as usize)
            .and_then(|r| r["id"].as_u64());
        let origin = self.scroll.contentView().bounds().origin;
        for child in self.container.subviews().iter() {
            if !std::ptr::eq(&*child, &*self.scroll as &NSView) {
                child.removeFromSuperview();
            }
        }
        let top = if self.manager { 8. } else { 50. };
        self.scroll
            .setFrame(rect(0., top, width, height - top - 6.));
        let table_height = self.table.frame().size.height;
        self.table
            .setFrame(rect(0., 0., self.scroll.contentSize().width, table_height));
        if !self.manager {
            let title = label(
                &self.container,
                rect(16., 13., width - 132., 24.),
                "Downloads",
                false,
            );
            title.setFont(Some(&font(16., 0.35)));
            let all = button(
                &self.container,
                rect(width - 96., 10., 82., 28.),
                "Show All",
                target,
                sel!(showDownloadManager:),
            );
            all.setToolTip(Some(&string("Show All Downloads")));
        }
        let sorts: Vec<_> = if self.manager {
            self.table
                .sortDescriptors()
                .iter()
                .filter_map(|s| Some((s.key()?.to_string(), s.ascending())))
                .collect()
        } else {
            Vec::new()
        };
        let rows = visible_records(records, query, &sorts);
        let empty = rows.is_empty();
        let new_selection =
            selected.and_then(|id| rows.iter().position(|r| r["id"].as_u64() == Some(id)));
        *self.source.ivars().rows.borrow_mut() = rows;
        self.table.reloadData();
        if let Some(index) = new_selection {
            self.table.selectRowIndexes_byExtendingSelection(
                &NSIndexSet::indexSetWithIndex(index),
                false,
            );
        }
        self.scroll.contentView().scrollToPoint(origin);
        self.scroll
            .reflectScrolledClipView(&self.scroll.contentView());
        if empty {
            let mid = top + (height - top) / 2.;
            if let Some(icon) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &string("arrow.down.circle"),
                None,
            ) {
                let view = NSImageView::imageViewWithImage(&icon, mtm());
                view.setFrame(rect(width / 2. - 19., mid - 38., 38., 38.));
                view.setContentTintColor(Some(&NSColor::tertiaryLabelColor()));
                self.container.addSubview(&view);
            }
            let empty = label(
                &self.container,
                rect(12., mid + 9., width - 24., 22.),
                if query.is_empty() {
                    "No Downloads"
                } else {
                    "No Matching Downloads"
                },
                true,
            );
            empty.setFont(Some(&font(14., 0.23)));
            empty.setAlignment(NSTextAlignment::Center);
        }
    }

    fn progress(&self, id: u64, received: i64, total: i64) {
        let mut rows = self.source.ivars().rows.borrow_mut();
        let Some(index) = rows.iter().position(|r| r["id"].as_u64() == Some(id)) else {
            return;
        };
        rows[index]["received"] = received.into();
        rows[index]["total"] = total.into();
        drop(rows);
        if let Some(cell) = self
            .table
            .viewAtColumn_row_makeIfNecessary(0, index as isize, false)
            .and_then(|v| v.downcast::<DownloadCell>().ok())
            && *cell.ivars().id.borrow() == id
        {
            cell.progress(received, total);
        }
    }
}

fn visible_records(records: &[Value], query: &str, sorts: &[(String, bool)]) -> Vec<Value> {
    let query = query.trim().to_lowercase();
    let mut rows: Vec<_> = records
        .iter()
        .filter(|r| {
            r["status"] != "choosing"
                && (query.is_empty()
                    || [
                        display_name(r),
                        r["name"].as_str().unwrap_or_default(),
                        r["path"].as_str().unwrap_or_default(),
                        r["status"].as_str().unwrap_or_default(),
                        status_label(r["status"].as_str().unwrap_or_default()),
                    ]
                    .iter()
                    .any(|value| value.to_lowercase().contains(&query)))
        })
        .cloned()
        .collect();
    if !sorts.is_empty() {
        rows.sort_by(|a, b| {
            for (key, ascending) in sorts {
                let order = match key.as_str() {
                    "name" => display_name(a)
                        .to_lowercase()
                        .cmp(&display_name(b).to_lowercase()),
                    "status" => status_label(a["status"].as_str().unwrap_or_default())
                        .to_lowercase()
                        .cmp(
                            &status_label(b["status"].as_str().unwrap_or_default()).to_lowercase(),
                        ),
                    "size" => {
                        let size = |r: &Value| {
                            r["total"]
                                .as_i64()
                                .filter(|n| *n > 0)
                                .unwrap_or_else(|| r["received"].as_i64().unwrap_or_default())
                        };
                        size(a).cmp(&size(b))
                    }
                    _ => std::cmp::Ordering::Equal,
                };
                if !order.is_eq() {
                    return if *ascending { order } else { order.reverse() };
                }
            }
            b["id"].as_u64().cmp(&a["id"].as_u64())
        });
    }
    rows
}

fn file_size(bytes: i64) -> String {
    NSByteCountFormatter::stringFromByteCount_countStyle(
        bytes.max(0),
        NSByteCountFormatterCountStyle::File,
    )
    .to_string()
}

fn label(parent: &NSView, frame: NSRect, text: &str, secondary: bool) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&string(text), mtm());
    label.setFrame(frame);
    // SAFETY: NSLineBreakByTruncatingMiddle has the NSInteger value 5.
    unsafe {
        let _: () = msg_send![&*label, setLineBreakMode: 5isize];
    }
    if secondary {
        label.setFont(Some(&font(11.0, 0.0)));
        label.setTextColor(Some(&NSColor::secondaryLabelColor()));
    }
    parent.addSubview(&label);
    label
}

fn button(
    parent: &NSView,
    frame: NSRect,
    title: &str,
    target: &DownloadTarget,
    action: objc2::runtime::Sel,
) -> Retained<NSButton> {
    let button = NSButton::initWithFrame(NSButton::alloc(mtm()), frame);
    button.setTitle(&string(title));
    button.setBezelStyle(NSBezelStyle::Push);
    button.setControlSize(NSControlSize::Small);
    // SAFETY: target is retained by UI for the lifetime of the button and implements action.
    unsafe {
        let _: () = msg_send![&*button, setTarget: target];
        let _: () = msg_send![&*button, setAction: action];
    }
    parent.addSubview(&button);
    button
}

#[derive(Default)]
struct Ui {
    target: Option<Retained<DownloadTarget>>,
    popover: Option<Retained<NSPopover>>,
    window: Option<Retained<NSWindow>>,
    popover_view: Option<View>,
    manager_view: Option<View>,
    manager_query: String,
    records: Vec<Value>,
    needs_snapshot: bool,
    prompts: VecDeque<(u64, String)>,
    results: VecDeque<(u64, String)>,
    commands: VecDeque<DownloadCommand>,
    result_path: Option<CString>,
    prompt_open: bool,
}

thread_local! {
    static UI: RefCell<Ui> = RefCell::new(Ui::default());
}

fn target() -> Retained<DownloadTarget> {
    UI.with(|ui| {
        ui.borrow_mut()
            .target
            .get_or_insert_with(DownloadTarget::new)
            .clone()
    })
}

fn enqueue(id: u64, action: i32) {
    UI.with(|ui| {
        ui.borrow_mut()
            .commands
            .push_back(DownloadCommand { id, action })
    });
}

fn bytes<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if ptr.is_null() || len == 0 {
        return &[];
    }
    // SAFETY: FFI callers provide a readable buffer for the duration of the call.
    unsafe { std::slice::from_raw_parts(ptr, len) }
}

fn next_prompt() {
    let request = UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        if ui.prompt_open {
            return None;
        }
        ui.prompts.pop_front()
    });
    let Some((id, name)) = request else { return };
    let Some(window) = root().window() else {
        UI.with(|ui| ui.borrow_mut().results.push_back((id, String::new())));
        next_prompt();
        return;
    };
    let panel = NSSavePanel::savePanel(mtm());
    panel.setTitle(Some(&string("Save Download")));
    let name = name.rsplit('/').next().unwrap_or_default();
    panel.setNameFieldStringValue(&string(if name.is_empty() || name == "." || name == ".." {
        "Download"
    } else {
        name
    }));
    // NSDownloadsDirectory and NSUserDomainMask.
    let dirs = NSFileManager::defaultManager().URLsForDirectory_inDomains(
        objc2_foundation::NSSearchPathDirectory(15),
        objc2_foundation::NSSearchPathDomainMask(1),
    );
    panel.setDirectoryURL(dirs.firstObject().as_deref());
    UI.with(|ui| ui.borrow_mut().prompt_open = true);
    let callback_panel = panel.clone();
    let completion = RcBlock::new(move |response: NSModalResponse| {
        let path = if response == 1 {
            callback_panel
                .URL()
                .and_then(|url| url.path())
                .map(|p| p.to_string())
                .unwrap_or_default()
        } else {
            String::new()
        };
        UI.with(|ui| {
            let mut ui = ui.borrow_mut();
            ui.results.push_back((id, path));
            ui.prompt_open = false;
        });
        let target = target();
        // SAFETY: target implements nextDownloadPrompt and the run loop retains it.
        unsafe {
            let _: () = msg_send![&*target, performSelector: sel!(nextDownloadPrompt),
                withObject: Option::<&AnyObject>::None, afterDelay: 0.0f64];
        }
    });
    panel.beginSheetModalForWindow_completionHandler(&window, &completion);
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_download_prompt(id: u64, ptr: *const u8, len: usize) {
    let name = String::from_utf8_lossy(bytes(ptr, len)).into_owned();
    UI.with(|ui| ui.borrow_mut().prompts.push_back((id, name)));
    next_prompt();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_download_result(result: *mut DownloadResult) -> bool {
    if result.is_null() {
        return false;
    }
    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        let Some((id, path)) = ui.results.pop_front() else {
            return false;
        };
        ui.result_path = CString::new(path.replace('\0', "")).ok();
        // SAFETY: caller provides a writable result; the CString lives until the next result.
        unsafe {
            *result = DownloadResult {
                id,
                path: ui.result_path.as_ref().map_or(c"".as_ptr(), |p| p.as_ptr()),
            };
        }
        true
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_download_command(command: *mut DownloadCommand) -> bool {
    if command.is_null() {
        return false;
    }
    UI.with(|ui| {
        let Some(entry) = ui.borrow_mut().commands.pop_front() else {
            return false;
        };
        // SAFETY: caller provides a writable command.
        unsafe {
            *command = entry;
        }
        true
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_download_reveal(ptr: *const u8, len: usize) {
    let path = String::from_utf8_lossy(bytes(ptr, len));
    if path.is_empty() {
        return;
    }
    let url = NSURL::fileURLWithPath(&string(&path));
    let urls = NSArray::arrayWithObject(&*url);
    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&urls);
}

fn render_visible() {
    // AppKit may synchronously notify the window delegate during layout.
    UI.with(|ui| {
        let Ok(mut ui) = ui.try_borrow_mut() else {
            return;
        };
        let Some(target) = ui.target.clone() else {
            return;
        };
        let records = ui.records.clone();
        let query = ui.manager_query.clone();
        let popover_visible = ui.popover.as_ref().is_some_and(|p| p.isShown());
        let manager_visible = ui.window.as_ref().is_some_and(|w| w.isVisible());
        if popover_visible && let Some(view) = &mut ui.popover_view {
            view.render(&records, "", &target);
        }
        if manager_visible && let Some(view) = &mut ui.manager_view {
            view.render(&records, &query, &target);
        }
    });
}

fn render_manager() {
    UI.with(|ui| {
        let Ok(mut ui) = ui.try_borrow_mut() else {
            return;
        };
        let Some(target) = ui.target.clone() else {
            return;
        };
        let records = ui.records.clone();
        let query = ui.manager_query.clone();
        if let Some(view) = &mut ui.manager_view {
            view.render(&records, &query, &target);
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_download_sync(ptr: *const u8, len: usize) {
    let Ok(records) = serde_json::from_slice::<Vec<Value>>(bytes(ptr, len)) else {
        return;
    };
    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        ui.records = records;
        ui.needs_snapshot = false;
    });
    render_visible();
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_download_progress(ptr: *const u8, len: usize) {
    let Ok(progress) = serde_json::from_slice::<Vec<Value>>(bytes(ptr, len)) else {
        return;
    };
    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        for p in progress {
            let id = p["id"].as_u64().unwrap_or_default();
            let received = p["received"].as_i64().unwrap_or_default();
            let total = p["total"].as_i64().unwrap_or_default();
            if let Some(record) = ui
                .records
                .iter_mut()
                .find(|r| r["id"].as_u64() == Some(id) && r["status"] == "active")
            {
                record["received"] = received.into();
                record["total"] = total.into();
            }
            if let Some(view) = &ui.popover_view {
                view.progress(id, received, total);
            }
            if let Some(view) = &ui.manager_view {
                view.progress(id, received, total);
            }
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_download_view_state() -> i32 {
    UI.with(|ui| {
        let ui = ui.borrow();
        let visible = ui.popover.as_ref().is_some_and(|p| p.isShown())
            || ui.window.as_ref().is_some_and(|w| w.isVisible());
        i32::from(visible) | if ui.needs_snapshot { 2 } else { 0 }
    })
}

pub(super) fn window() -> Option<Retained<NSWindow>> {
    UI.with(|ui| ui.borrow().window.clone())
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_download_show(manager: bool) {
    let target = target();
    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        ui.needs_snapshot = true;
        if !ui.popover.as_ref().is_some_and(|p| p.isShown())
            && !ui.window.as_ref().is_some_and(|w| w.isVisible())
        {
            ui.records.clear();
        }
    });
    if manager {
        let popover = UI.with(|ui| ui.borrow().popover.clone());
        if let Some(popover) = popover {
            popover.close();
        }
        let existing = UI.with(|ui| ui.borrow().window.clone());
        let window = existing.unwrap_or_else(|| {
            // SAFETY: AppKit is initialized on the main thread and the window owns its content view.
            let window = unsafe {
                NSWindow::initWithContentRect_styleMask_backing_defer(
                    NSWindow::alloc(mtm()),
                    rect(0.0, 0.0, 620.0, 480.0),
                    NSWindowStyleMask::Titled
                        | NSWindowStyleMask::Closable
                        | NSWindowStyleMask::Resizable
                        | NSWindowStyleMask::Miniaturizable,
                    NSBackingStoreType::Buffered,
                    false,
                )
            };
            window.setTitle(&string("Downloads"));
            // SAFETY: The retained Rust window must not release itself on close.
            unsafe {
                window.setReleasedWhenClosed(false);
            }
            window.setMinSize(NSSize::new(480.0, 240.0));
            let toolbar =
                NSToolbar::initWithIdentifier(NSToolbar::alloc(mtm()), &string("RoamDownloads"));
            toolbar.setDisplayMode(NSToolbarDisplayMode::IconOnly);
            toolbar.setAllowsUserCustomization(false);
            toolbar.setDelegate(Some(ProtocolObject::from_ref(&*target)));
            window.setToolbar(Some(&toolbar));
            let view = View::new(rect(0.0, 0.0, 620.0, 480.0), true);
            // SAFETY: NSView autoresizing uses the standard width and height flags.
            unsafe {
                let _: () = msg_send![&*view.container, setAutoresizingMask: 18usize];
            }
            window.setContentView(Some(&view.container));
            // SAFETY: The target implements windowDidResize: and is retained in UI.
            unsafe {
                let _: () = msg_send![&*window, setDelegate: &*target];
            }
            window.center();
            UI.with(|ui| {
                let mut ui = ui.borrow_mut();
                ui.manager_view = Some(view);
                ui.window = Some(window.clone());
            });
            window
        });
        render_manager();
        // SAFETY: NSWindow implements NSAppearanceCustomization.
        unsafe {
            if let Some(root_window) = root().window() {
                let appearance: Option<Retained<AnyObject>> = msg_send![&*root_window, appearance];
                let _: () = msg_send![&*window, setAppearance: appearance.as_deref()];
            }
        }
        window.makeKeyAndOrderFront(None);
        return;
    }
    let anchor = root();
    let Some(window) = anchor.window() else {
        return;
    };
    let existing = UI.with(|ui| ui.borrow().popover.clone());
    if existing.as_ref().is_some_and(|p| p.isShown()) {
        render_visible();
        return;
    }
    let popover = existing.unwrap_or_else(|| {
        let popover = NSPopover::new(mtm());
        popover.setBehavior(NSPopoverBehavior::Transient);
        let controller = NSViewController::new(mtm());
        let view = View::new(rect(0.0, 0.0, 370.0, 340.0), false);
        controller.setView(&view.container);
        popover.setContentViewController(Some(&controller));
        popover.setContentSize(NSSize::new(370.0, 340.0));
        UI.with(|ui| {
            let mut ui = ui.borrow_mut();
            ui.popover_view = Some(view);
            ui.popover = Some(popover.clone());
        });
        popover
    });
    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        let records = ui.records.clone();
        if let Some(view) = &mut ui.popover_view {
            view.render(&records, "", &target);
        }
    });
    // SAFETY: NSWindow implements NSAppearanceCustomization.
    unsafe {
        let appearance: Option<Retained<AnyObject>> = msg_send![&*window, appearance];
        let _: () = msg_send![&*popover, setAppearance: appearance.as_deref()];
    }
    if let Some(button) = super::toolbar::tool_button(61)
        .filter(|b| !b.isHiddenOrHasHiddenAncestor() && b.window().is_some())
    {
        popover.showRelativeToRect_ofView_preferredEdge(
            button.bounds(),
            &button,
            if button.isFlipped() {
                NSRectEdge::MaxY
            } else {
                NSRectEdge::MinY
            },
        );
        return;
    }
    let bounds = anchor.bounds();
    let position = rect(
        bounds.origin.x + bounds.size.width - 184.0,
        if anchor.isFlipped() {
            bounds.origin.y
        } else {
            bounds.origin.y + bounds.size.height - 24.0
        },
        24.0,
        24.0,
    );
    popover.showRelativeToRect_ofView_preferredEdge(
        position,
        &anchor,
        if anchor.isFlipped() {
            NSRectEdge::MaxY
        } else {
            NSRectEdge::MinY
        },
    );
}

impl crate::Engine {
    /// Check both download surfaces without starting a transfer or touching user files.
    pub fn check_download_views(&self) {
        let records = [
            serde_json::json!({"status":"active","id":1,"name":"example.zip","received":50,"total":0}),
            serde_json::json!({"status":"complete","id":2,"name":"example.pdf","received":100}),
            serde_json::json!({"status":"failed","id":3,"name":"example.txt"}),
        ];
        let target = target();
        for manager in [false, true] {
            let mut view = View::new(rect(0., 0., 560., 240.), manager);
            view.render(&records, "", &target);
            assert_eq!(view.source.ivars().rows.borrow().len(), 3);
            view.progress(1, 50, 100);
            assert_eq!(view.source.ivars().rows.borrow()[0]["received"], 50);
            view.render(&[], "", &target);
            assert!(view.source.ivars().rows.borrow().is_empty());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::visible_records;
    use serde_json::json;

    #[test]
    fn manager_search_and_sort_preserve_download_ids() {
        let records = [
            json!({"id": 1, "name": "Beta.pdf", "status": "complete", "total": 20}),
            json!({"id": 2, "name": "Alpha.pdf", "status": "active", "total": 100}),
            json!({"id": 3, "name": "Other.zip", "status": "complete", "total": 10}),
            json!({"id": 4, "name": "Hidden.pdf", "status": "choosing"}),
        ];
        let names = visible_records(&records, " PDF ", &[("name".into(), true)]);
        assert_eq!(
            names
                .iter()
                .map(|r| r["id"].as_u64().unwrap())
                .collect::<Vec<_>>(),
            [2, 1]
        );
        let sizes = visible_records(&records, "", &[("size".into(), false)]);
        assert_eq!(
            sizes
                .iter()
                .map(|r| r["id"].as_u64().unwrap())
                .collect::<Vec<_>>(),
            [2, 1, 3]
        );
    }
}
