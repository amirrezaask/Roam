use std::cell::{Cell, RefCell};
use std::ffi::{CString, c_char};
use std::rc::Rc;

use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyObject, Bool, ProtocolObject, Sel};
use objc2::{AnyThread, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAppearance, NSApplication, NSAutoresizingMaskOptions, NSButton, NSCellImagePosition, NSColor,
    NSControl, NSControlTextEditingDelegate, NSEvent, NSEventModifierFlags, NSEventType,
    NSFocusRingType, NSImage, NSImageScaling, NSImageSymbolConfiguration, NSImageView,
    NSLineBreakMode, NSMenu, NSMenuItem, NSSearchField, NSSearchFieldDelegate, NSTextAlignment,
    NSTextField, NSTextFieldDelegate, NSTextView, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectView,
};
use objc2_foundation::{
    NSAttributedString, NSDictionary, NSMutableAttributedString, NSNotification, NSNumber, NSPoint,
    NSRange, NSRect, NSSize, NSString,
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

struct Address {
    library: Option<LibraryPanel>,
    editor_settings: Cell<Option<EditorSettings>>,
    overlay: Retained<AddressOverlay>,
    panel: Retained<NSView>,
    field: Retained<NSTextField>,
    error: Retained<NSTextField>,
    results: Retained<NSView>,
    ring: Option<Retained<NSView>>,
    symbols: Option<(Retained<NSImageView>, Retained<NSImageView>)>,
    anchored: bool,
    covers: Cell<bool>,
    chosen: Cell<usize>,
    typed: RefCell<String>,
    destinations: RefCell<Vec<String>>,
    rows: RefCell<Vec<Retained<NSButton>>>,
    deleting: Cell<bool>,
    hovered: Cell<Option<usize>>,
}

thread_local! {
    static ADDRESS: RefCell<Option<Rc<Address>>> = const { RefCell::new(None) };
    static LOCATION: RefCell<Option<Retained<NSButton>>> = const { RefCell::new(None) };
    static TEXT: RefCell<CString> = RefCell::new(CString::default());
}

fn current() -> Option<Rc<Address>> {
    ADDRESS.with(|slot| slot.borrow().clone())
}

pub(super) fn set_location(location: &NSButton) {
    // The toolbar may replace its button when the layout changes.
    if self::location()
        .as_deref()
        .is_some_and(|previous| std::ptr::eq(previous, location))
    {
        return;
    }
    let editing = anchored();
    if editing && let Some(previous) = self::location() {
        previous.setAlphaValue(1.0);
        // SAFETY: NSButton supports the accessibility hidden property.
        unsafe {
            let _: () = msg_send![&*previous, setAccessibilityHidden: Bool::new(false)];
        }
    }
    // SAFETY: The caller holds a live toolbar button.
    let retained = unsafe { Retained::retain(location as *const NSButton as *mut NSButton) };
    LOCATION.with(|slot| *slot.borrow_mut() = retained);
    if editing {
        location.setAlphaValue(0.0);
        // SAFETY: The replacement is hidden while the field is active.
        unsafe {
            let _: () = msg_send![location, setAccessibilityHidden: Bool::new(true)];
        }
    }
    relayout();
}

fn location() -> Option<Retained<NSButton>> {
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
            if let Some(ring) = &a.ring && hit.is_some_and(|v| std::ptr::eq(v, &**ring)) {
                // SAFETY: The overlay's superview is read on the AppKit main thread.
                let parent = unsafe { self.superview() };
                let local = self.convertPoint_fromView(point, parent.as_deref());
                let f = ring.frame();
                return if local.x >= f.origin.x + 37.0 && local.x <= f.origin.x + f.size.width - 37.0 {
                    hit
                } else { None };
            }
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

        #[unsafe(method(chooseAddress:))]
        fn choose_address(&self, sender: &NSButton) {
            let Some(a) = current() else { return };
            let new_tab = a.anchored && NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Command);
            submit(&a, sender.tag().max(0) as usize, if new_tab { 39 } else { 32 });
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
    // SAFETY: NSButton supports subclassing and the tracking owner lives with the row.
    #[unsafe(super(NSButton))]
    #[thread_kind = MainThreadOnly]
    struct AddressRow;

    impl AddressRow {
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            if let Some(a) = current() {
                a.hovered.set(Some(self.tag() as usize));
                highlight(&a);
            }
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            if let Some(a) = current() && a.hovered.get() == Some(self.tag() as usize) {
                a.hovered.set(None);
                highlight(&a);
            }
        }
    }
);

fn highlight(a: &Address) {
    for (index, row) in a.rows.borrow().iter().enumerate() {
        let chosen = index == a.chosen.get();
        let color = if chosen {
            NSColor::controlAccentColor().colorWithAlphaComponent(if dark_ui() {
                0.32
            } else {
                0.16
            })
        } else if a.hovered.get() == Some(index) {
            NSColor::labelColor().colorWithAlphaComponent(0.08)
        } else {
            NSColor::clearColor()
        };
        layer_color(row, sel!(setBackgroundColor:), &color);
        // SAFETY: NSButton supports the accessibility selected property.
        unsafe {
            let _: () = msg_send![row, setAccessibilitySelected: Bool::new(chosen)];
        }
    }
}

fn row_height(a: &Address) -> f64 {
    if a.library.is_some() {
        40.0
    } else if a.anchored {
        36.0
    } else {
        32.0
    }
}

fn show_rows(a: &Address, labels: &[String]) {
    let old = std::mem::take(&mut *a.rows.borrow_mut());
    for row in old {
        row.removeFromSuperview();
    }
    a.hovered.set(None);
    a.chosen.set(0);
    a.destinations.borrow_mut().clear();
    let height = a.overlay.bounds().size.height;
    let mut rows = Vec::new();
    for (index, label) in labels.iter().enumerate() {
        let reserve = if a.library.is_some() { 134. } else { 104. };
        if row_height(a) * (index + 1) as f64 > height - reserve {
            break;
        }
        // SAFETY: AddressRow is an NSButton subclass initialized with NSButton's initializer.
        let row: Retained<AddressRow> =
            unsafe { msg_send![AddressRow::alloc(mtm()), initWithFrame: NSRect::ZERO] };
        row.setBordered(false);
        row.setAlignment(NSTextAlignment::Left);
        row.setTitle(&ns(&format!("   {label}")));
        row.setFont(Some(&font(13.0, 0.0)));
        if let Some(library) = &a.library {
            let icon = match library.source {
                Library::Bookmarks => "bookmark",
                Library::History => "clock.arrow.circlepath",
            };
            row.setImage(
                NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(icon), None)
                    .as_deref(),
            );
            row.setImagePosition(NSCellImagePosition::ImageLeading);
            row.setContentTintColor(Some(&NSColor::controlAccentColor()));
            if let Some((title, url)) = label.rsplit_once("   ·   ") {
                suggestion_title(&row, title, url);
            } else {
                row.setToolTip(Some(&ns(label)));
            }
        }
        row.setTag(index as isize);
        row.setWantsLayer(true);
        layer_style(&row, 8.0, 0.0);
        // SAFETY: The retained overlay implements chooseAddress:, and the row owns its tracking area.
        unsafe {
            row.setTarget(Some(&*a.overlay));
            row.setAction(Some(sel!(chooseAddress:)));
            row.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            let tracking = NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveInKeyWindow
                    | NSTrackingAreaOptions::InVisibleRect,
                Some(&*row),
                None,
            );
            row.addTrackingArea(&tracking);
        }
        a.results.addSubview(&row);
        let row: Retained<NSButton> = Retained::into_super(row);
        rows.push(row);
    }
    *a.rows.borrow_mut() = rows;
    highlight(a);
    a.overlay.setNeedsLayout(true);
}

fn style_suggestion(button: &NSButton, index: usize) {
    let symbol = if index == 0 {
        "magnifyingglass"
    } else {
        "clock.arrow.circlepath"
    };
    let label = if index == 0 {
        "Open or search"
    } else {
        "Browsing history"
    };
    let image =
        NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(symbol), Some(&ns(label)));
    button.setImage(image.as_deref());
    let color = if index == 0 {
        NSColor::labelColor()
    } else {
        NSColor::secondaryLabelColor()
    };
    button.setContentTintColor(Some(&color));
    button.setImagePosition(NSCellImagePosition::ImageLeft);
    button.setImageScaling(NSImageScaling::ScaleProportionallyDown);
    let config = NSImageSymbolConfiguration::configurationWithPointSize_weight(13.0, 0.23);
    button.setSymbolConfiguration(Some(&config));
    // SAFETY: NSButton supports the accessibility label property.
    unsafe {
        let _: () = msg_send![button, setAccessibilityLabel: &*ns(label)];
    }
}

fn attributed_part(
    text: &str,
    size: f64,
    weight: f64,
    color: &NSColor,
) -> Retained<NSAttributedString> {
    let font = font(size, weight);
    let keys = [ns("NSFont"), ns("NSColor")];
    let attributes =
        NSDictionary::<NSString, AnyObject>::from_slices(&[&*keys[0], &*keys[1]], &[&*font, color]);
    // SAFETY: The dictionary contains AppKit font and foreground color attributes.
    unsafe {
        NSAttributedString::initWithString_attributes(
            NSAttributedString::alloc(),
            &ns(text),
            Some(&attributes),
        )
    }
}

fn suggestion_title(button: &NSButton, title: &str, url: &str) {
    let first = attributed_part(
        &format!("   {title}   "),
        13.0,
        0.23,
        &NSColor::labelColor(),
    );
    let last = attributed_part(url, 12.0, 0.0, &NSColor::secondaryLabelColor());
    let label = NSMutableAttributedString::initWithAttributedString(
        NSMutableAttributedString::alloc(),
        &first,
    );
    label.appendAttributedString(&last);
    button.setAttributedTitle(&label);
    button.setToolTip(Some(&ns(url)));
}

fn show_direct(a: &Address, value: &str) {
    let query = value.trim().replace('\n', " ");
    if query.is_empty() {
        show_rows(a, &[]);
    } else {
        show_rows(a, &[query]);
        if let Some(row) = a.rows.borrow().first() {
            style_suggestion(row, 0);
        }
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
    let extra = a.rows.borrow().len() as f64 * row_height(a);
    let error = !a.error.isHidden();
    if a.anchored {
        let target = location()
            .filter(|v| !v.isHiddenOrHasHiddenAncestor())
            .map_or(rect(100.0, 10.0, width - 200.0, 32.0), |v| {
                a.overlay.convertRect_fromView(v.bounds(), Some(&v))
            });
        if let Some(ring) = &a.ring {
            ring.setFrame(rect(
                target.origin.x - 37.0,
                7.0,
                target.size.width + 74.0,
                38.0,
            ));
        }
        a.field.setFrame(rect(
            target.origin.x + 3.0,
            17.0,
            target.size.width - 6.0,
            19.0,
        ));
        let w = (width - 20.0)
            .min(390.0_f64.max(target.size.width + 72.0))
            .max(0.0);
        let x = (target.origin.x + target.size.width / 2.0 - w / 2.0)
            .round()
            .clamp(10.0, (width - w - 10.0).max(10.0));
        let h = extra + if error { 40.0 } else { 12.0 };
        let open = extra > 0.0 || error;
        let opening = a.panel.isHidden() && open;
        a.panel.setHidden(!open);
        let changed = a.covers.replace(open) != open;
        a.panel.setFrame(rect(x, 50.0, w, h));
        a.results
            .setFrame(rect(6.0, h - extra - 6.0, w - 12.0, extra));
        for (i, row) in a.rows.borrow().iter().enumerate() {
            row.setFrame(rect(
                0.0,
                extra - row_height(a) * (i + 1) as f64,
                w - 12.0,
                row_height(a) - 1.0,
            ));
        }
        a.error.setFrame(rect(14.0, 8.0, w - 28.0, 20.0));
        if opening {
            animate_scalar(&a.panel, "opacity", 0.0, 1.0, super::duration() * 0.45);
        }
        if changed {
            super::tiles::sync_all_docks();
        }
    } else {
        let w = 600.0_f64.min(width - 48.0).max(0.0);
        let empty = a.library.is_some() && extra == 0. && !error;
        let h = extra
            + if a.library.is_some() { 94. } else { 60. }
            + if error {
                28.
            } else if empty {
                40.
            } else {
                0.
            };
        a.panel.setFrame(rect(
            ((width - w) / 2.0).round(),
            ((height - 60.0) * 0.32)
                .min(height - h - 10.0)
                .max(0.)
                .round(),
            w,
            h,
        ));
        a.results
            .setFrame(rect(10.0, if error { 34.0 } else { 6.0 }, w - 20.0, extra));
        for (i, row) in a.rows.borrow().iter().enumerate() {
            row.setFrame(rect(
                0.0,
                extra - row_height(a) * (i + 1) as f64,
                (w - 20.0).max(0.),
                row_height(a) - 1.,
            ));
        }
        if let Some(library) = &a.library {
            let inner = (w - 32.).max(0.);
            library.title.setFrame(rect(16., h - 37., inner, 24.));
            a.field.setFrame(rect(16., h - 77., inner, 30.));
            library.empty.setFrame(rect(16., 15., inner, 22.));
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
    let ring = if anchored {
        let ring = NSView::new(mtm());
        layer_style(&ring, 19.0, 2.0);
        layer_color(
            &ring,
            sel!(setBorderColor:),
            &NSColor::keyboardFocusIndicatorColor().colorWithAlphaComponent(0.72),
        );
        overlay.addSubview(&ring);
        Some(ring)
    } else {
        None
    };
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
        let empty = NSTextField::labelWithString(&ns("No matching pages"), mtm());
        empty.setAlignment(NSTextAlignment::Center);
        empty.setTextColor(Some(&NSColor::secondaryLabelColor()));
        panel.addSubview(&empty);
        LibraryPanel {
            source,
            title,
            empty,
        }
    });
    let field = if library.is_some() {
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
    if anchored {
        overlay.addSubview(&field);
    } else {
        panel.addSubview(&field);
    }
    let results = NSView::new(mtm());
    panel.addSubview(&results);
    let error = NSTextField::labelWithString(&ns(""), mtm());
    error.setHidden(true);
    error.setTextColor(Some(&NSColor::systemOrangeColor()));
    panel.addSubview(&error);
    if anchored {
        panel.setHidden(true);
        if let Some(location) = location() {
            location.setAlphaValue(0.0);
            // SAFETY: NSButton supports the accessibility hidden property.
            unsafe {
                let _: () = msg_send![&*location, setAccessibilityHidden: Bool::new(true)];
            }
        }
    }
    let a = Rc::new(Address {
        library,
        editor_settings: Cell::new(None),
        overlay,
        panel,
        field,
        error,
        results,
        ring,
        symbols,
        anchored,
        covers: Cell::new(!anchored),
        chosen: Cell::new(0),
        typed: RefCell::new(value),
        destinations: RefCell::new(Vec::new()),
        rows: RefCell::new(Vec::new()),
        deleting: Cell::new(false),
        hovered: Cell::new(None),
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
        a.field.setWantsLayer(true);
        animate_scalar(&a.field, "opacity", 0.0, 1.0, super::duration() * 0.35);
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
        if let Some(location) = location() {
            location.setAlphaValue(1.0);
            // SAFETY: NSButton supports the accessibility hidden property.
            unsafe {
                let _: () = msg_send![&*location, setAccessibilityHidden: Bool::new(false)];
            }
        }
        a.editor_settings.set(None);
        // SAFETY: Clearing the delegate releases the field's reference to the overlay.
        unsafe {
            a.field.setDelegate(None);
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
    let mut labels = vec![query.replace('\n', " ")];
    let mut history = Vec::new();
    for row in rows {
        let (Some(title), Some(url)) = (row[0].as_str(), row[1].as_str()) else {
            continue;
        };
        values.push(url.to_owned());
        labels.push(format!("{url}   ·   {title}"));
        history.push((title.to_owned(), url.to_owned()));
    }
    show_rows(&a, &labels);
    let count = a.rows.borrow().len();
    values.truncate(count);
    *a.destinations.borrow_mut() = values;
    for (index, button) in a.rows.borrow().iter().enumerate() {
        style_suggestion(button, index);
        if index == 0 {
            continue;
        }
        let Some((title, url)) = history.get(index - 1) else {
            continue;
        };
        let title: String = if title.chars().count() > 32 {
            format!("{}…", title.chars().take(32).collect::<String>())
        } else {
            title.clone()
        };
        suggestion_title(button, &title, url);
    }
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
    let menu = NSMenu::new(mtm());
    menu.setAutoenablesItems(false);
    // AppKit retains the target and argument while the delayed selector is pending.
    let target = overlay_view(NSRect::ZERO);
    for (index, title) in list.split('\n').enumerate() {
        let checked = title.starts_with("✓  ");
        let title = title.strip_prefix("✓  ").unwrap_or(title);
        // SAFETY: sidebarAction: is implemented by the retained target.
        let item = unsafe {
            menu.addItemWithTitle_action_keyEquivalent(
                &ns(title),
                Some(sel!(sidebarAction:)),
                &ns(""),
            )
        };
        item.setTag(1000 + index as isize);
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
    let Some(window) = a.overlay.window() else {
        return false;
    };
    let Some(first) = window.firstResponder() else {
        return false;
    };
    if !a.anchored
        || location.isHiddenOrHasHiddenAncestor()
        || Retained::as_ptr(&first).cast::<()>() != Retained::as_ptr(&editor).cast::<()>()
    {
        return false;
    }
    let target = a
        .overlay
        .convertRect_fromView(location.bounds(), Some(&location));
    // SAFETY: The overlay's superview is read on the AppKit main thread.
    let parent = unsafe { a.overlay.superview() };
    let field = a.field.frame();
    field.size.width >= 90.0
        && field.origin.x >= target.origin.x
        && field.origin.x + field.size.width <= target.origin.x + target.size.width
        && field.origin.y >= 0.0
        && field.origin.y + field.size.height <= 52.0
        && a.overlay
            .hitTest(parent.map_or(NSPoint::ZERO, |v| {
                a.overlay.convertPoint_toView(
                    NSPoint::new(
                        field.origin.x + field.size.width / 2.0,
                        field.origin.y + field.size.height / 2.0,
                    ),
                    Some(&v),
                )
            }))
            .is_some()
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
    let Some(row) = a.rows.borrow().get(1).cloned() else {
        return false;
    };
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
    if !super::probes::check_action(&row, 32, 0) || a.field.stringValue().to_string() != url {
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
        let row = a.rows.borrow()[1].clone();
        assert!(row.image().is_some());
        assert!(super::probes::check_action(&row, 32, 1));
    }
}
