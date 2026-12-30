use std::cell::{Cell, RefCell};
use std::ffi::{CString, c_char};
use std::rc::Rc;

use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyObject, Bool, ProtocolObject, Sel};
use objc2::{MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAppearance, NSApplication, NSAutoresizingMaskOptions, NSColor, NSControl,
    NSControlTextEditingDelegate, NSEvent, NSEventModifierFlags, NSEventType, NSFocusRingType,
    NSImage, NSImageScaling, NSImageView, NSLineBreakMode, NSMenu, NSMenuItem, NSScrollView,
    NSSearchField, NSSearchFieldDelegate, NSTableColumn, NSTableView, NSTableViewDataSource,
    NSTableViewDelegate, NSTableViewStyle, NSTextAlignment, NSTextField, NSTextFieldDelegate,
    NSTextView, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectView,
};
use objc2_foundation::{
    NSIndexSet, NSNotification, NSNumber, NSPoint, NSRange, NSRect, NSSize, NSString,
};
use objc2_quartz_core::{
    CABasicAnimation, CAMediaTiming, CAMediaTimingFunction, kCACornerCurveContinuous,
};

use super::{dark_ui, emit, font, mtm, root};

// AppKit lends the window's field editor to other controls after editing ends.
struct EditorSettings {
    editor: Retained<NSTextView>,
    quotes: bool,
    dashes: bool,
    spelling: bool,
}

impl EditorSettings {
    fn for_address(editor: Retained<NSTextView>) -> Self {
        let saved = Self {
            quotes: editor.isAutomaticQuoteSubstitutionEnabled(),
            dashes: editor.isAutomaticDashSubstitutionEnabled(),
            spelling: editor.isAutomaticSpellingCorrectionEnabled(),
            editor,
        };
        saved.editor.setAutomaticQuoteSubstitutionEnabled(false);
        saved.editor.setAutomaticDashSubstitutionEnabled(false);
        saved.editor.setAutomaticSpellingCorrectionEnabled(false);
        saved
    }
}

impl Drop for EditorSettings {
    fn drop(&mut self) {
        self.editor
            .setAutomaticQuoteSubstitutionEnabled(self.quotes);
        self.editor.setAutomaticDashSubstitutionEnabled(self.dashes);
        self.editor
            .setAutomaticSpellingCorrectionEnabled(self.spelling);
    }
}

#[derive(Clone, Copy)]
pub enum Library {
    Bookmarks,
    History,
}

impl Library {
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Bookmarks => "*",
            Self::History => "~",
        }
    }
}

struct LibraryPanel {
    source: Library,
    title: Retained<NSTextField>,
    empty: Retained<NSTextField>,
}

struct ResultRow {
    title: String,
    detail: Option<String>,
    symbol: Option<&'static str>,
}

struct Address {
    library: Option<LibraryPanel>,
    editor_settings: Cell<Option<EditorSettings>>,
    overlay: Retained<AddressOverlay>,
    panel: Retained<NSView>,
    field: Retained<NSTextField>,
    error: Retained<NSTextField>,
    results: Retained<NSScrollView>,
    table: Retained<AddressTable>,
    symbols: Option<(Retained<NSImageView>, Retained<NSImageView>)>,
    anchored: bool,
    covers: Cell<bool>,
    chosen: Cell<usize>,
    typed: RefCell<String>,
    destinations: RefCell<Vec<String>>,
    rows: RefCell<Vec<ResultRow>>,
    deleting: Cell<bool>,
}

thread_local! {
    static ADDRESS: RefCell<Option<Rc<Address>>> = const { RefCell::new(None) };
    static LOCATION: RefCell<Option<Retained<NSView>>> = const { RefCell::new(None) };
    static LOCATION_FIELD: RefCell<Option<Retained<NSTextField>>> = const { RefCell::new(None) };
    static LOCATION_VALUE: RefCell<String> = const { RefCell::new(String::new()) };
    static TEXT: RefCell<CString> = RefCell::new(CString::default());
}

fn current() -> Option<Rc<Address>> {
    ADDRESS.with(|slot| slot.borrow().clone())
}

define_class!(
    // SAFETY: NSTextField supports subclassing and the field is owned by AppKit's toolbar.
    #[unsafe(super(NSTextField))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    struct LocationField;

    impl LocationField {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if anchored() {
                // SAFETY: Forward the live event to the NSTextField superclass.
                let _: () = unsafe { msg_send![super(self), mouseDown: event] };
            } else {
                emit(1, 0.0, 0.0);
            }
        }

        #[unsafe(method(accessibilityPerformPress))]
        fn accessibility_press(&self) -> Bool {
            if anchored() {
                return Bool::NO;
            }
            emit(1, 0.0, 0.0);
            Bool::YES
        }
    }
);

pub(super) fn location_field() -> Retained<NSTextField> {
    LOCATION_FIELD.with_borrow_mut(|slot| {
        slot.get_or_insert_with(|| {
            let field = LocationField::alloc(mtm()).set_ivars(());
            // SAFETY: Use NSTextField's designated initializer for this subclass.
            let field: Retained<LocationField> =
                unsafe { msg_send![super(field), initWithFrame: NSRect::ZERO] };
            field.setBordered(false);
            field.setDrawsBackground(false);
            field.setFocusRingType(NSFocusRingType::None);
            field.setEditable(false);
            field.setSelectable(false);
            field.setUsesSingleLineMode(true);
            field.setAutomaticTextCompletionEnabled(false);
            field.setAlignment(NSTextAlignment::Center);
            field.setFont(Some(&font(13.0, 0.0)));
            // SAFETY: NSTextField supports accessibility labels.
            unsafe {
                let _: () = msg_send![&*field, setAccessibilityLabel: &*ns("Address or search")];
            }
            field.into_super()
        })
        .clone()
    })
}

pub(super) fn update_location(value: &str) {
    LOCATION_VALUE.with_borrow_mut(|current| value.clone_into(current));
    if !anchored() {
        let field = location_field();
        let display = display_origin(value);
        if field.stringValue().to_string() != display {
            field.setStringValue(&ns(&display));
        }
    }
}

fn display_origin(value: &str) -> String {
    match url::Url::parse(value) {
        Ok(url) if matches!(url.scheme(), "http" | "https") => {
            let Some(host) = url.host_str() else {
                return value.to_owned();
            };
            match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_owned(),
            }
        }
        _ => value.to_owned(),
    }
}

pub(super) fn set_location(location: &NSView) {
    // SAFETY: The caller holds a live toolbar view.
    let retained = unsafe { Retained::retain(location as *const NSView as *mut NSView) };
    LOCATION.with(|slot| *slot.borrow_mut() = retained);
    relayout();
}

fn location() -> Option<Retained<NSView>> {
    LOCATION.with(|slot| slot.borrow().clone())
}

pub(super) fn is_editing() -> bool {
    current().is_some()
}
pub(super) fn anchored() -> bool {
    current().is_some_and(|a| a.anchored)
}
pub(super) fn covers_page() -> bool {
    current().is_some_and(|a| a.covers.get())
}
pub(super) fn location_hidden() -> bool {
    location().is_none_or(|v| v.isHiddenOrHasHiddenAncestor())
}

pub(super) fn has_marked_text() -> bool {
    current()
        .and_then(|a| a.field.currentEditor())
        .is_some_and(|editor| {
            // SAFETY: The field editor implements NSTextInputClient's hasMarkedText.
            unsafe { msg_send![&*editor, hasMarkedText] }
        })
}

pub(super) fn select_all() {
    if let Some(a) = current() {
        // SAFETY: Selecting the text of the live field requires no sender.
        unsafe { a.field.selectText(None) };
    }
}

define_class!(
    // SAFETY: NSView supports subclassing and the class stores no additional ivars.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    struct AddressOverlay;

    impl AddressOverlay {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool { true }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<&NSView> {
            // SAFETY: NSView's hitTest returns a view owned by the view hierarchy.
            let hit: Option<&NSView> = unsafe { msg_send![super(self), hitTest: point] };
            let Some(a) = current() else { return hit };
            if !a.anchored { return hit }
            if hit.is_some_and(|v| std::ptr::eq(v, &**self as &NSView)) { None } else { hit }
        }

        #[unsafe(method(layout))]
        fn layout_address(&self) {
            // SAFETY: Forward the layout pass to NSView before positioning children.
            let _: () = unsafe { msg_send![super(self), layout] };
            if let Some(a) = current() { layout(&a); }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let Some(a) = current() else { return };
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            if !a.anchored && !contains(a.panel.frame(), point) {
                emit(6, 0.0, 0.0);
            } else if let Some(window) = self.window() {
                window.makeFirstResponder(Some(&a.field));
            }
        }

        #[unsafe(method(sidebarAction:))]
        fn sidebar_action(&self, item: &NSMenuItem) { emit(item.tag() as i32, 0.0, 0.0); }

        #[unsafe(method(showAddressMenu:))]
        fn show_address_menu(&self, menu: &NSMenu) {
            menu.popUpMenuPositioningItem_atLocation_inView(None, NSEvent::mouseLocation(), None);
        }
    }

    unsafe impl NSControlTextEditingDelegate for AddressOverlay {
        #[unsafe(method(controlTextDidEndEditing:))]
        fn text_ended(&self, _: &NSNotification) {
            if let Some(a) = current() {
                a.editor_settings.set(None);
            }
        }

        #[unsafe(method(controlTextDidChange:))]
        fn text_changed(&self, _note: &NSNotification) {
            let Some(a) = current() else { return };
            a.error.setHidden(true);
            a.destinations.borrow_mut().clear();
            a.chosen.set(0);
            let text = a.field.stringValue().to_string();
            a.typed.borrow_mut().clone_from(&text);
            let marked = has_marked_text();
            if a.anchored && !marked { show_direct(&a, &text); } else { show_rows(&a, &[]); }
            let app = NSApplication::sharedApplication(mtm());
            let key = app.currentEvent().filter(|e| e.r#type() == NSEventType::KeyDown)
                .map_or(0, |e| e.keyCode());
            a.deleting.set(key == 51 || key == 117);
            if !marked { emit(92, 0.0, 0.0); }
            a.overlay.setNeedsLayout(true);
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        unsafe fn control_text_view_do_command_by_selector(
            &self, _control: &NSControl, _editor: &NSTextView, selector: Sel
        ) -> bool {
            handle_command(selector)
        }
    }

    unsafe impl NSObjectProtocol for AddressOverlay {}
    unsafe impl NSTextFieldDelegate for AddressOverlay {}
    // SAFETY: NSSearchField uses the same text editing callbacks as NSTextField.
    unsafe impl NSSearchFieldDelegate for AddressOverlay {}

    unsafe impl NSTableViewDataSource for AddressOverlay {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _: &NSTableView) -> isize {
            current().map_or(0, |a| a.rows.borrow().len() as isize)
        }
    }

    unsafe impl NSTableViewDelegate for AddressOverlay {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn table_view_for_row(&self, _: &NSTableView, _: Option<&NSTableColumn>, row: isize) -> Option<Retained<NSView>> {
            result_cell_for_row(row)
        }
    }
);

fn handle_command(selector: Sel) -> bool {
    let Some(a) = current() else { return false };
    if has_marked_text() {
        return false;
    }
    if selector == sel!(insertTab:) && a.destinations.borrow().len() > 1 {
        let index = a.chosen.get().max(1);
        let value = a.destinations.borrow().get(index).cloned();
        if let Some(value) = value {
            fill(&a, &value, utf16_len(&value));
            a.destinations.borrow_mut().clear();
            show_rows(&a, &[]);
            return true;
        }
    }
    let n = a.rows.borrow().len();
    if n > 0 && (selector == sel!(moveDown:) || selector == sel!(moveUp:)) {
        let index = if selector == sel!(moveDown:) {
            (a.chosen.get() + 1) % n
        } else {
            (a.chosen.get() + n - 1) % n
        };
        a.chosen.set(index);
        let value = a.destinations.borrow().get(index).cloned();
        if let Some(value) = value {
            let start = if index == 0 { utf16_len(&value) } else { 0 };
            fill(&a, &value, start);
        }
        highlight(&a);
        return true;
    }
    if selector == sel!(insertNewline:) {
        submit(&a, a.chosen.get(), 32);
        return true;
    }
    if selector == sel!(cancelOperation:) {
        emit(6, 0.0, 0.0);
        return true;
    }
    false
}

fn overlay_view(frame: NSRect) -> Retained<AddressOverlay> {
    let this: Allocated<AddressOverlay> = AddressOverlay::alloc(mtm());
    let this = this.set_ivars(());
    // SAFETY: NSView's initializer initializes this subclass.
    unsafe { msg_send![super(this), initWithFrame: frame] }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(
        NSPoint::new(x, y),
        objc2_foundation::NSSize::new(w.max(0.0), h.max(0.0)),
    )
}
fn contains(r: NSRect, p: NSPoint) -> bool {
    p.x >= r.origin.x
        && p.y >= r.origin.y
        && p.x < r.origin.x + r.size.width
        && p.y < r.origin.y + r.size.height
}
fn utf16_len(value: &str) -> usize {
    value.encode_utf16().count()
}
fn ns(value: &str) -> Retained<NSString> {
    NSString::from_str(value)
}

fn layer_color(view: &NSView, key: Sel, color: &NSColor) {
    if let Some(layer) = view.layer() {
        let color = color.CGColor();
        if key == sel!(setBorderColor:) {
            layer.setBorderColor(Some(&color));
        } else {
            layer.setBackgroundColor(Some(&color));
        }
    }
}

fn layer_style(view: &NSView, radius: f64, border: f64) {
    view.setWantsLayer(true);
    if let Some(layer) = view.layer() {
        layer.setCornerRadius(radius);
        layer.setBorderWidth(border);
        // SAFETY: AppKit's continuous corner style is a global constant.
        unsafe {
            layer.setCornerCurve(kCACornerCurveContinuous);
        }
    }
}

fn animate_scalar(view: &NSView, key: &str, from: f64, to: f64, seconds: f64) {
    let Some(layer) = view.layer() else { return };
    let name = ns(&format!("roam.address.{key}"));
    if seconds <= 0.0 {
        layer.removeAnimationForKey(&name);
        return;
    }
    let animation = CABasicAnimation::animationWithKeyPath(Some(&ns(key)));
    animation.setDuration(seconds);
    animation.setTimingFunction(Some(&CAMediaTimingFunction::functionWithControlPoints(
        0.19, 0.84, 0.26, 1.0,
    )));
    // SAFETY: These numbers match the scalar properties being animated.
    unsafe {
        animation.setFromValue(Some(&*NSNumber::new_f64(from)));
        animation.setToValue(Some(&*NSNumber::new_f64(to)));
    }
    layer.addAnimation_forKey(&animation, Some(&name));
}

fn fill(a: &Address, value: &str, start: usize) {
    a.field.setStringValue(&ns(value));
    if let Some(editor) = a.field.currentEditor() {
        let start = start.min(utf16_len(value));
        editor.setSelectedRange(NSRange::new(start, utf16_len(value) - start));
    }
}

fn submit(a: &Address, index: usize, code: i32) {
    let value = a.destinations.borrow().get(index).cloned();
    if let Some(value) = value {
        fill(a, &value, utf16_len(&value));
        emit(code, 0.0, 0.0);
    } else {
        emit(code, index as f32, 0.0);
    }
}

define_class!(
    // SAFETY: NSTableView supports subclassing. The editor retains keyboard focus.
    #[unsafe(super(NSTableView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    struct AddressTable;

    impl AddressTable {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool { false }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let Some(a) = current() else { return };
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            let row = self.rowAtPoint(point);
            if row < 0 || row as usize >= a.rows.borrow().len() { return }
            a.chosen.set(row as usize);
            highlight(&a);
            let new_tab = a.anchored && event.modifierFlags().contains(NSEventModifierFlags::Command);
            submit(&a, row as usize, if new_tab { 39 } else { 32 });
        }
    }
);

fn make_results(overlay: &AddressOverlay) -> (Retained<NSScrollView>, Retained<AddressTable>) {
    let scroll = NSScrollView::new(mtm());
    scroll.setDrawsBackground(false);
    scroll.setHasVerticalScroller(true);
    scroll.setHasHorizontalScroller(false);
    scroll.setAutohidesScrollers(true);
    let table = AddressTable::alloc(mtm()).set_ivars(());
    // SAFETY: Initialize the allocated subclass with NSTableView's initializer.
    let table: Retained<AddressTable> =
        unsafe { msg_send![super(table), initWithFrame: NSRect::ZERO] };
    table.setBackgroundColor(&NSColor::clearColor());
    table.setStyle(NSTableViewStyle::FullWidth);
    table.setRowHeight(44.0);
    table.setIntercellSpacing(NSSize::new(0.0, 0.0));
    table.setAllowsMultipleSelection(false);
    table.setAllowsEmptySelection(true);
    table.setFocusRingType(NSFocusRingType::None);
    // SAFETY: The header is intentionally absent from this single-column results list.
    unsafe {
        let _: () = msg_send![&*table, setHeaderView: None::<&AnyObject>];
    }
    let column = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm()), &ns("results"));
    column.setWidth(400.0);
    table.addTableColumn(&column);
    // SAFETY: The overlay outlives the table and supplies both protocols.
    unsafe {
        table.setDataSource(Some(ProtocolObject::from_ref(overlay)));
        table.setDelegate(Some(ProtocolObject::from_ref(overlay)));
    }
    scroll.setDocumentView(Some(&table));
    (scroll, table)
}

fn result_cell_for_row(row: isize) -> Option<Retained<NSView>> {
    let a = current()?;
    let rows = a.rows.borrow();
    let row = rows.get(usize::try_from(row).ok()?)?;
    Some(result_cell(row, a.table.bounds().size.width))
}

fn result_cell(row: &ResultRow, width: f64) -> Retained<NSView> {
    let cell = NSView::initWithFrame(NSView::alloc(mtm()), rect(0.0, 0.0, width, 44.0));
    let inset = if let Some(name) = row.symbol {
        if let Some(icon) = symbol(name) {
            icon.setFrame(rect(10.0, 12.0, 20.0, 20.0));
            cell.addSubview(&icon);
        }
        40.0
    } else {
        12.0
    };
    let title = NSTextField::labelWithString(&ns(&row.title), mtm());
    title.setFont(Some(&font(13.0, 0.23)));
    title.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    title.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    if let Some(detail) = &row.detail {
        title.setFrame(rect(inset, 22.0, width - inset - 10.0, 17.0));
        let subtitle = NSTextField::labelWithString(&ns(detail), mtm());
        subtitle.setFont(Some(&font(11.0, 0.0)));
        subtitle.setTextColor(Some(&NSColor::secondaryLabelColor()));
        subtitle.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        subtitle.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        subtitle.setFrame(rect(inset, 5.0, width - inset - 10.0, 15.0));
        cell.addSubview(&subtitle);
        title.setToolTip(Some(&ns(detail)));
    } else {
        title.setFrame(rect(inset, 13.0, width - inset - 10.0, 18.0));
    }
    cell.addSubview(&title);
    cell
}

fn highlight(a: &Address) {
    if a.rows.borrow().is_empty() {
        // SAFETY: The table is owned by this address panel.
        unsafe { a.table.deselectAll(None) };
    } else {
        let index = a.chosen.get().min(a.rows.borrow().len() - 1);
        let indexes = NSIndexSet::indexSetWithIndex(index);
        a.table
            .selectRowIndexes_byExtendingSelection(&indexes, false);
        a.table.scrollRowToVisible(index as isize);
    }
}

fn show_entries(a: &Address, rows: Vec<ResultRow>) {
    *a.rows.borrow_mut() = rows;
    a.chosen.set(0);
    a.destinations.borrow_mut().clear();
    a.table.reloadData();
    highlight(a);
    a.overlay.setNeedsLayout(true);
}

fn show_rows(a: &Address, labels: &[String]) {
    let symbol = a.library.as_ref().map(|library| match library.source {
        Library::Bookmarks => "bookmark",
        Library::History => "clock.arrow.circlepath",
    });
    let rows = labels
        .iter()
        .map(|label| {
            let (title, detail) = label
                .rsplit_once("   ·   ")
                .map_or((label.as_str(), None), |(title, detail)| {
                    (title, Some(detail.to_owned()))
                });
            ResultRow {
                title: title.to_owned(),
                detail,
                symbol,
            }
        })
        .collect();
    show_entries(a, rows);
}

fn show_direct(a: &Address, value: &str) {
    let query = value.trim().replace('\n', " ");
    if query.is_empty() {
        show_rows(a, &[]);
    } else {
        show_entries(
            a,
            vec![ResultRow {
                title: query,
                detail: None,
                symbol: Some("magnifyingglass"),
            }],
        );
    }
}

fn symbol(name: &str) -> Option<Retained<NSImageView>> {
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(name), None)?;
    let view = NSImageView::imageViewWithImage(&image, mtm());
    view.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
    view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
    Some(view)
}

fn layout(a: &Address) {
    let bounds = a.overlay.bounds();
    let width = bounds.size.width;
    let height = bounds.size.height;
    let full_results = a.rows.borrow().len() as f64 * 44.0;
    let error = !a.error.isHidden();
    if a.anchored {
        let target = location()
            .filter(|v| !v.isHiddenOrHasHiddenAncestor())
            .map_or(rect(100.0, 10.0, width - 200.0, 32.0), |v| {
                a.overlay.convertRect_fromView(v.bounds(), Some(&v))
            });
        let w = (width - 20.0)
            .min(390.0_f64.max(target.size.width))
            .max(0.0);
        let x = (target.origin.x + target.size.width / 2.0 - w / 2.0)
            .round()
            .clamp(10.0, (width - w - 10.0).max(10.0));
        let top = (target.origin.y + target.size.height + 6.0).max(0.0);
        let extra =
            full_results.min((height - top - 22.0 - if error { 32.0 } else { 0.0 }).max(0.0));
        let h = extra + if error { 40.0 } else { 12.0 };
        let open = extra > 0.0 || error;
        let opening = a.panel.isHidden() && open;
        a.panel.setHidden(!open);
        let changed = a.covers.replace(open) != open;
        a.panel.setFrame(rect(x, top, w, h));
        a.results
            .setFrame(rect(6.0, if error { 34.0 } else { 6.0 }, w - 12.0, extra));
        a.error.setFrame(rect(14.0, 8.0, w - 28.0, 20.0));
        if opening {
            animate_scalar(&a.panel, "opacity", 0.0, 1.0, super::duration() * 0.45);
        }
        if changed {
            super::tiles::sync_all_docks();
        }
    } else {
        let w = 600.0_f64.min(width - 48.0).max(0.0);
        let empty = a.library.is_some() && full_results == 0.0 && !error;
        let chrome = if a.library.is_some() { 94.0 } else { 60.0 };
        let bottom = if error {
            28.0
        } else if empty {
            40.0
        } else {
            0.0
        };
        let extra = full_results.min((height - chrome - bottom - 20.0).max(0.0));
        let h = extra + chrome + bottom;
        a.panel.setFrame(rect(
            ((width - w) / 2.0).round(),
            ((height - 60.0) * 0.32)
                .min(height - h - 10.0)
                .max(0.0)
                .round(),
            w,
            h,
        ));
        a.results
            .setFrame(rect(10.0, if error { 34.0 } else { 6.0 }, w - 20.0, extra));
        if let Some(library) = &a.library {
            let inner = (w - 32.0).max(0.0);
            library.title.setFrame(rect(16.0, h - 37.0, inner, 24.0));
            a.field.setFrame(rect(16.0, h - 77.0, inner, 30.0));
            library.empty.setFrame(rect(16.0, 15.0, inner, 22.0));
            library.empty.setHidden(!empty);
        } else {
            a.field.setFrame(rect(48.0, h - 43.0, w - 96.0, 26.0));
        }
        a.error.setFrame(rect(49.0, 12.0, w - 64.0, 20.0));
        if let Some((search, enter)) = &a.symbols {
            search.setFrame(rect(18.0, h - 40.0, 20.0, 20.0));
            enter.setFrame(rect(w - 34.0, h - 38.0, 16.0, 16.0));
        }
    }
    // The table is the scroll view's document. Keep its column and document
    // width aligned with the viewport as the window or split pane changes.
    let viewport = a.results.contentSize();
    a.table.setFrameSize(NSSize::new(
        viewport.width,
        full_results.max(viewport.height),
    ));
    if let Some(column) = a.table.tableColumnWithIdentifier(&ns("results")) {
        column.setWidth(viewport.width);
    }
}

pub(super) fn relayout() {
    if let Some(a) = current() {
        a.overlay.setNeedsLayout(true);
    }
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn roam_address_show(bytes: *const u8, n: usize, anchored: bool) {
    // SAFETY: The FFI caller supplies a readable buffer for this call.
    show(unsafe { read_bytes(bytes, n) }, anchored, None);
}

impl crate::Engine {
    pub fn show_library(&self, source: Library) {
        show(String::new(), false, Some(source));
    }
}

fn show(value: String, anchored: bool, source: Option<Library>) {
    super::find::dismiss_find();
    roam_address_hide();
    let parent = root();
    let overlay = overlay_view(parent.bounds());
    overlay.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    overlay.setWantsLayer(true);
    // SAFETY: AppKit owns these appearance names.
    let name = unsafe {
        if dark_ui() {
            objc2_app_kit::NSAppearanceNameDarkAqua
        } else {
            objc2_app_kit::NSAppearanceNameAqua
        }
    };
    let appearance = NSAppearance::appearanceNamed(name);
    // SAFETY: NSView supports setting its appearance.
    unsafe {
        let _: () = msg_send![&*overlay, setAppearance: appearance.as_deref()];
    }
    if let Some(layer) = overlay.layer() {
        layer.setZPosition(1000.0);
    }
    if !anchored {
        layer_color(
            &overlay,
            sel!(setBackgroundColor:),
            &NSColor::colorWithWhite_alpha(0.0, 0.22),
        );
    }
    let panel = NSView::new(mtm());
    layer_style(&panel, 16.0, 1.0);
    if anchored || source.is_some() {
        // Keep the material clipped to the popover while the parent casts its shadow.
        let material =
            NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm()), panel.bounds());
        material.setMaterial(NSVisualEffectMaterial::Popover);
        material.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        material.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        layer_style(&material, 16.0, 0.0);
        if let Some(layer) = material.layer() {
            layer.setMasksToBounds(true);
        }
        panel.addSubview(&material);
    } else {
        layer_color(
            &panel,
            sel!(setBackgroundColor:),
            &NSColor::windowBackgroundColor(),
        );
    }
    layer_color(&panel, sel!(setBorderColor:), &NSColor::separatorColor());
    if let Some(layer) = panel.layer() {
        layer.setShadowOpacity(if anchored { 0.25 } else { 0.35 });
        layer.setShadowRadius(if anchored { 14.0 } else { 26.0 });
        layer.setShadowOffset(NSSize::new(0.0, if anchored { -5.0 } else { -8.0 }));
    }
    overlay.addSubview(&panel);
    let symbols = if anchored || source.is_some() {
        None
    } else {
        match (symbol("magnifyingglass"), symbol("return")) {
            (Some(search), Some(enter)) => {
                panel.addSubview(&search);
                panel.addSubview(&enter);
                Some((search, enter))
            }
            _ => None,
        }
    };
    let library = source.map(|source| {
        let title = NSTextField::labelWithString(
            &ns(match source {
                Library::Bookmarks => "Bookmarks",
                Library::History => "History",
            }),
            mtm(),
        );
        title.setFont(Some(&font(17., 0.35)));
        panel.addSubview(&title);
        let empty = NSTextField::labelWithString(&ns("Searching…"), mtm());
        empty.setAlignment(NSTextAlignment::Center);
        empty.setTextColor(Some(&NSColor::secondaryLabelColor()));
        panel.addSubview(&empty);
        LibraryPanel {
            source,
            title,
            empty,
        }
    });
    let field = if anchored {
        let field = location_field();
        field.setEditable(true);
        field.setSelectable(true);
        field.setFocusRingType(NSFocusRingType::Default);
        field
    } else if library.is_some() {
        let search = NSSearchField::new(mtm());
        search.setControlSize(objc2_app_kit::NSControlSize::Large);
        search.into_super()
    } else {
        let field = NSTextField::new(mtm());
        field.setBordered(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(NSFocusRingType::None);
        field
    };
    field.setUsesSingleLineMode(true);
    // Roam supplies history completions and handles Tab, Return and marked text.
    field.setAutomaticTextCompletionEnabled(false);
    field.setFont(Some(&font(
        if anchored || library.is_some() {
            13.0
        } else {
            18.0
        },
        0.0,
    )));
    if anchored {
        field.setAlignment(NSTextAlignment::Left);
    }
    field.setPlaceholderString(Some(&ns(if anchored {
        "Search or enter website name"
    } else {
        "Search Google or enter an address"
    })));
    field.setStringValue(&ns(&value));
    // SAFETY: The field supports accessibility labels and the overlay is its retained delegate.
    unsafe {
        let _: () = msg_send![&*field, setAccessibilityLabel: &*ns("Address or search")];
        field.setDelegate(Some(ProtocolObject::from_ref(&*overlay)));
    }
    if !anchored {
        panel.addSubview(&field);
    }
    let (results, table) = make_results(&overlay);
    panel.addSubview(&results);
    let error = NSTextField::labelWithString(&ns(""), mtm());
    error.setHidden(true);
    error.setTextColor(Some(&NSColor::systemOrangeColor()));
    panel.addSubview(&error);
    if anchored {
        panel.setHidden(true);
    }
    let a = Rc::new(Address {
        library,
        editor_settings: Cell::new(None),
        overlay,
        panel,
        field,
        error,
        results,
        table,
        symbols,
        anchored,
        covers: Cell::new(!anchored),
        chosen: Cell::new(0),
        typed: RefCell::new(value),
        destinations: RefCell::new(Vec::new()),
        rows: RefCell::new(Vec::new()),
        deleting: Cell::new(false),
    });
    ADDRESS.with(|slot| *slot.borrow_mut() = Some(a.clone()));
    parent.addSubview(&a.overlay);
    layout(&a);
    // SAFETY: The live field may select its contents without a sender.
    unsafe {
        a.field.selectText(None);
    }
    if anchored {
        if let Some(editor) = a
            .field
            .currentEditor()
            .and_then(|v| v.downcast::<NSTextView>().ok())
        {
            a.editor_settings
                .set(Some(EditorSettings::for_address(editor)));
        }
    } else {
        animate_scalar(
            &a.panel,
            "transform.scale",
            0.97,
            1.0,
            super::duration() * 0.68,
        );
        animate_scalar(&a.overlay, "opacity", 0.0, 1.0, super::duration() * 0.55);
    }
    super::tiles::sync_all_docks();
}

unsafe fn read_bytes(bytes: *const u8, n: usize) -> String {
    if bytes.is_null() || n == 0 {
        return String::new();
    }
    // SAFETY: FFI callers provide a readable buffer of n bytes for this call.
    String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(bytes, n) }).into_owned()
}

#[unsafe(no_mangle)]
pub(super) extern "C" fn roam_address_hide() {
    let a = ADDRESS.with(|slot| slot.borrow_mut().take());
    if let Some(a) = a {
        a.editor_settings.set(None);
        // SAFETY: The field and table have weak delegates owned by the overlay.
        unsafe {
            a.field.setDelegate(None);
            a.table.setDelegate(None);
            a.table.setDataSource(None);
        }
        if a.anchored {
            if let Some(window) = a.field.window()
                && let Some(editor) = a.field.currentEditor()
                && window.firstResponder().is_some_and(|first| {
                    Retained::as_ptr(&first).cast::<()>() == Retained::as_ptr(&editor).cast::<()>()
                })
            {
                window.makeFirstResponder(None);
            }
            a.field.setEditable(false);
            a.field.setSelectable(false);
            a.field.setFocusRingType(NSFocusRingType::None);
            a.field.setAlignment(NSTextAlignment::Center);
            LOCATION_VALUE.with_borrow(|value| a.field.setStringValue(&ns(&display_origin(value))));
        }
        a.overlay.removeFromSuperview();
        super::tiles::sync_all_docks();
    }
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn roam_results(bytes: *const u8, n: usize) {
    let Some(a) = current() else { return };
    // SAFETY: The FFI caller supplies a readable buffer for this call.
    let list = unsafe { read_bytes(bytes, n) };
    if a.library.is_none()
        && let Some(editor) = a.field.currentEditor()
    {
        let selection = editor.selectedRange();
        if n != 0 && selection.length == 1 && utf16_len(&a.field.stringValue().to_string()) == 1 {
            editor.setSelectedRange(NSRange::new(1, 0));
        }
    }
    let labels: Vec<String> = if n == 0 {
        Vec::new()
    } else {
        list.split('\n').map(str::to_owned).collect()
    };
    show_rows(&a, &labels);
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn roam_library_status(bytes: *const u8, n: usize) {
    let Some(a) = current() else { return };
    let Some(library) = &a.library else { return };
    // SAFETY: The FFI caller supplies a readable buffer for this call.
    let text = unsafe { read_bytes(bytes, n) };
    library.empty.setStringValue(&ns(&text));
    a.overlay.setNeedsLayout(true);
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn roam_suggestions(bytes: *const u8, n: usize) {
    let Some(a) = current() else { return };
    if !a.destinations.borrow().is_empty() || !a.error.isHidden() || has_marked_text() {
        return;
    }
    // SAFETY: The FFI caller supplies a readable buffer for this call.
    let json = unsafe { read_bytes(bytes, n) };
    let Ok(model) = serde_json::from_str::<serde_json::Value>(&json) else {
        return;
    };
    let Some(query) = model["query"].as_str() else {
        return;
    };
    let Some(rows) = model["rows"].as_array() else {
        return;
    };
    let Some(editor) = a.field.currentEditor() else {
        return;
    };
    if rows.is_empty() || query != *a.typed.borrow() || query != a.field.stringValue().to_string() {
        return;
    }
    let mut values = vec![query.to_owned()];
    let mut entries = vec![ResultRow {
        title: query.replace('\n', " "),
        detail: None,
        symbol: Some("magnifyingglass"),
    }];
    for row in rows {
        let (Some(title), Some(url)) = (row[0].as_str(), row[1].as_str()) else {
            continue;
        };
        values.push(url.to_owned());
        entries.push(ResultRow {
            title: if title.is_empty() {
                url.to_owned()
            } else {
                title.to_owned()
            },
            detail: Some(url.to_owned()),
            symbol: Some("clock.arrow.circlepath"),
        });
    }
    show_entries(&a, entries);
    let count = a.rows.borrow().len();
    *a.destinations.borrow_mut() = values;
    let selection = editor.selectedRange();
    if let Some(host) = model["inline"].as_str()
        && !a.deleting.get()
        && count > 1
        && selection.location == utf16_len(query)
        && selection.length == 0
        && let Some(prefix) = host.get(..query.len())
        && prefix.eq_ignore_ascii_case(query)
        && let Some(suffix) = host.get(query.len()..)
    {
        let completed = format!("{query}{suffix}");
        fill(&a, &completed, utf16_len(query));
        a.chosen.set(1);
        highlight(&a);
    }
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn roam_prompt(bytes: *const u8, n: usize) {
    let Some(a) = current() else { return };
    // SAFETY: The FFI caller supplies a readable buffer for this call.
    let value = ns(&unsafe { read_bytes(bytes, n) });
    a.field.setPlaceholderString(Some(&value));
    // SAFETY: NSTextField supports the accessibility label property.
    unsafe {
        let _: () = msg_send![&*a.field, setAccessibilityLabel: &*value];
    }
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn roam_menu(bytes: *const u8, n: usize) {
    // SAFETY: The FFI caller supplies a readable buffer for this call.
    let list = unsafe { read_bytes(bytes, n) };
    let Ok(entries) = serde_json::from_str::<Vec<serde_json::Value>>(&list) else {
        return;
    };
    let menu = NSMenu::new(mtm());
    menu.setAutoenablesItems(false);
    // AppKit retains the target and argument while the delayed selector is pending.
    let target = overlay_view(NSRect::ZERO);
    for entry in entries {
        if entry["separator"].as_bool() == Some(true) {
            menu.addItem(&NSMenuItem::separatorItem(mtm()));
            continue;
        }
        let (Some(title), Some(action)) = (entry["title"].as_str(), entry["action"].as_i64())
        else {
            continue;
        };
        let checked = entry["checked"].as_bool().unwrap_or_default();
        // SAFETY: sidebarAction: is implemented by the retained target.
        let item = unsafe {
            menu.addItemWithTitle_action_keyEquivalent(
                &ns(title),
                Some(sel!(sidebarAction:)),
                &ns(""),
            )
        };
        item.setTag(action as isize);
        item.setEnabled(entry["enabled"].as_bool().unwrap_or(true));
        if let Some(icon) = entry["icon"].as_str().filter(|icon| !icon.is_empty()) {
            let image =
                NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(icon), None);
            item.setImage(image.as_deref());
        }
        if let Some(code) = entry["shortcutCode"].as_i64() {
            super::menus::set_shortcut(
                &item,
                super::settings::browser_shortcut(code as i32)
                    .as_deref()
                    .unwrap_or_default(),
            );
        }
        // SAFETY: The target implements sidebarAction: and the state values are valid.
        unsafe {
            item.setTarget(Some(&target));
            let _: () = msg_send![&*item, setState: if checked { 1isize } else { 0isize }];
        }
    }
    // SAFETY: The target implements showAddressMenu: and AppKit retains the delayed arguments.
    unsafe {
        let _: () = msg_send![&*target, performSelector: sel!(showAddressMenu:), withObject: &*menu, afterDelay: 0.0f64];
    }
}

#[unsafe(no_mangle)]
pub(super) extern "C" fn roam_address_error(bytes: *const u8, n: usize) {
    let Some(a) = current() else { return };
    // SAFETY: the caller supplies n readable bytes for the duration of this call.
    let text = unsafe { read_bytes(bytes, n) };
    a.error.setStringValue(&ns(&text));
    a.error.setHidden(false);
    a.overlay.setNeedsLayout(true);
}

#[unsafe(no_mangle)]
pub(super) extern "C" fn roam_address_text() -> *const c_char {
    let Some(a) = current() else {
        return std::ptr::null();
    };
    let mut text = a.field.stringValue().to_string().replace('\0', "");
    if let Some(library) = &a.library {
        text.insert_str(0, library.source.prefix());
    }
    TEXT.with(|slot| {
        let mut slot = slot.borrow_mut();
        *slot = CString::new(text).unwrap_or_default();
        slot.as_ptr()
    })
}

pub(super) fn handle_event(event: &NSEvent) -> bool {
    let Some(a) = current() else { return false };
    let event_type = event.r#type();
    if a.anchored
        && (event_type == NSEventType::LeftMouseDown || event_type == NSEventType::RightMouseDown)
    {
        // SAFETY: The overlay's superview is read on the AppKit main thread.
        let point = unsafe { a.overlay.superview() }
            .map(|view| view.convertPoint_fromView(event.locationInWindow(), None));
        if point.is_none_or(|point| a.overlay.hitTest(point).is_none()) {
            roam_address_hide();
            emit(6, 0.0, 0.0);
        }
        return false;
    }
    if event_type != NSEventType::KeyDown {
        return false;
    }
    let mask = NSEventModifierFlags::Command
        | NSEventModifierFlags::Control
        | NSEventModifierFlags::Option
        | NSEventModifierFlags::Shift;
    let mods = event.modifierFlags() & mask;
    if (event.keyCode() == 36 || event.keyCode() == 76)
        && mods == NSEventModifierFlags::Command
        && !has_marked_text()
    {
        submit(&a, a.chosen.get(), 39);
        return true;
    }
    if mods == NSEventModifierFlags::Command {
        let key = event
            .charactersIgnoringModifiers()
            .map(|s| s.to_string().to_lowercase())
            .unwrap_or_default();
        if key == "q" {
            emit(30, 0.0, 0.0);
            return true;
        }
        let action = match key.as_str() {
            "a" => Some(sel!(selectAll:)),
            "v" => Some(sel!(paste:)),
            "c" => Some(sel!(copy:)),
            "x" => Some(sel!(cut:)),
            "z" => Some(sel!(undo:)),
            "l" if !a.anchored => Some(sel!(selectAll:)),
            _ => None,
        };
        if let Some(action) = action {
            // SAFETY: The selector is one of the known standard editing actions above.
            unsafe {
                NSApplication::sharedApplication(mtm()).sendAction_to_from(action, None, None);
            }
            return true;
        }
    }
    if a.anchored && !has_marked_text() && !mods.is_empty() {
        let code = if event.keyCode() == 48 && mods.contains(NSEventModifierFlags::Control) {
            Some(if mods.contains(NSEventModifierFlags::Shift) {
                94
            } else {
                93
            })
        } else {
            super::events::browser_shortcut(event)
        };
        if let Some(code) = code {
            super::events::dispatch_browser_command(code);
            return true;
        }
    }
    false
}

// Exercise the actual AppKit mouse handlers using a window-coordinate event.
fn mouse_down_event(view: &NSView, point: NSPoint) -> Option<Retained<NSEvent>> {
    let window = view.window()?;
    NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        NSEventType::LeftMouseDown,
        view.convertPoint_toView(point, None),
        NSEventModifierFlags(0),
        objc2_foundation::NSProcessInfo::processInfo().systemUptime(),
        window.windowNumber(),
        None,
        0,
        1,
        1.0,
    )
}

fn check_table_action(a: &Address, index: usize, code: i32, key: i32) -> bool {
    if index >= a.rows.borrow().len() {
        return false;
    }
    a.table.scrollRowToVisible(index as isize);
    let frame = a.table.rectOfRow(index as isize);
    let point = NSPoint::new(
        frame.origin.x + frame.size.width / 2.0,
        frame.origin.y + frame.size.height / 2.0,
    );
    let Some(event) = mouse_down_event(&a.table, point) else {
        return false;
    };
    let count = super::events::count();
    // SAFETY: The live table implements mouseDown: and the event belongs to its window.
    unsafe {
        let _: () = msg_send![&*a.table, mouseDown: &*event];
    };
    if super::events::count() <= count {
        return false;
    }
    super::events::pop_last().is_some_and(|event| event.code == code && event.x == key as f32)
}

pub(super) fn check_location_action() -> bool {
    let field = location_field();
    if field.isHiddenOrHasHiddenAncestor() || !field.isEnabled() || anchored() {
        return false;
    }
    let bounds = field.bounds();
    let Some(event) = mouse_down_event(
        &field,
        NSPoint::new(bounds.size.width / 2.0, bounds.size.height / 2.0),
    ) else {
        return false;
    };
    let count = super::events::count();
    // SAFETY: The persistent field implements mouseDown:.
    unsafe {
        let _: () = msg_send![&*field, mouseDown: &*event];
    };
    super::events::count() > count
        && super::events::pop_last().is_some_and(|event| event.code == 1 && event.x == 0.0)
}

#[unsafe(no_mangle)]
pub(super) extern "C" fn roam_check_address() -> bool {
    let Some(a) = current() else { return false };
    let Some(location) = location() else {
        return false;
    };
    root().layoutSubtreeIfNeeded();
    a.overlay.layoutSubtreeIfNeeded();
    let Some(editor) = a.field.currentEditor() else {
        return false;
    };
    let Some(window) = a.field.window() else {
        return false;
    };
    let Some(first) = window.firstResponder() else {
        return false;
    };
    if !a.anchored
        || location.isHiddenOrHasHiddenAncestor()
        || a.field.isHiddenOrHasHiddenAncestor()
        || Retained::as_ptr(&first).cast::<()>() != Retained::as_ptr(&editor).cast::<()>()
    {
        return false;
    }
    let field = a
        .field
        .convertRect_toView(a.field.bounds(), Some(&location));
    let target = location.bounds();
    field.size.width >= 90.0
        && field.origin.x >= -1.0
        && field.origin.x + field.size.width <= target.size.width + 1.0
        && field.origin.y >= -1.0
        && field.origin.y + field.size.height <= target.size.height + 1.0
}

#[unsafe(no_mangle)]
pub(super) extern "C" fn roam_check_suggestions() -> bool {
    let Some(a) = current() else { return false };
    let Some(editor) = a.field.currentEditor() else {
        return false;
    };
    if !a.anchored {
        return false;
    }
    let query = "nav";
    query.clone_into(&mut a.typed.borrow_mut());
    a.deleting.set(false);
    fill(&a, query, utf16_len(query));
    show_direct(&a, query);
    a.overlay.layoutSubtreeIfNeeded();
    if a.panel.isHidden() || a.rows.borrow().len() != 1 {
        return false;
    }
    let fixture = br#"{"query":"nav","rows":[["Navigation check","https://example.test/one"]]}"#;
    // SAFETY: The fixture is a live byte slice for the duration of the call.
    unsafe {
        roam_suggestions(fixture.as_ptr(), fixture.len());
    }
    a.overlay.layoutSubtreeIfNeeded();
    if a.rows.borrow().len() != 2 || a.destinations.borrow().len() != 2 {
        return false;
    }
    let url = "https://example.test/one";
    if !handle_command(sel!(moveDown:))
        || a.field.stringValue().to_string() != url
        || a.chosen.get() != 1
    {
        return false;
    }
    if !handle_command(sel!(moveUp:))
        || a.field.stringValue().to_string() != query
        || a.chosen.get() != 0
    {
        return false;
    }
    if !check_table_action(&a, 1, 32, 0) || a.field.stringValue().to_string() != url {
        return false;
    }
    fill(&a, query, utf16_len(query));
    if !handle_command(sel!(insertTab:))
        || a.field.stringValue().to_string() != url
        || !a.rows.borrow().is_empty()
    {
        return false;
    }
    // SAFETY: The fixture is a live byte slice for the duration of the call.
    unsafe {
        roam_suggestions(fixture.as_ptr(), fixture.len());
    }
    a.rows.borrow().is_empty()
        && a.field.stringValue().to_string() == url
        && editor.selectedRange().location <= utf16_len(url)
}

use objc2_foundation::NSObjectProtocol;

impl crate::Engine {
    /// Exercise the live search field and row actions in the isolated browser fixture.
    pub fn check_library(&self, prefix: &str) {
        let a = current().expect("library panel");
        assert!(a.field.downcast_ref::<NSSearchField>().is_some());
        assert!(a.field.currentEditor().is_some());
        assert_eq!(a.field.stringValue().length(), 0);
        assert_eq!(self.address_text().as_deref(), Some(prefix));
        fill(&a, "文", 1);
        assert_eq!(self.address_text(), Some(format!("{prefix}文")));
        self.results("First   ·   https://example.org/\nSecond   ·   https://example.com/");
        layout(&a);
        assert!(handle_command(sel!(moveDown:)));
        assert_eq!(a.chosen.get(), 1);
        assert_eq!(
            a.rows.borrow()[1].symbol,
            Some(match a.library.as_ref().unwrap().source {
                Library::Bookmarks => "bookmark",
                Library::History => "clock.arrow.circlepath",
            })
        );
        assert!(check_table_action(&a, 1, 32, 1));
    }
}

#[cfg(test)]
mod tests {
    use super::display_origin;

    #[test]
    fn address_display_preserves_nondefault_ports() {
        assert_eq!(
            display_origin("https://example.com:8443/path?q=1"),
            "example.com:8443"
        );
        assert_eq!(
            display_origin("https://example.com:443/path"),
            "example.com"
        );
        assert_eq!(display_origin("http://[::1]:8080/path"), "[::1]:8080");
        assert_eq!(display_origin("about:blank"), "about:blank");
    }
}
