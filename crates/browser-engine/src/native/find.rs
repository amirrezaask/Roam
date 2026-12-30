use std::cell::RefCell;
use std::ffi::{CString, c_char};

use objc2::rc::Retained;
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSButton, NSCellImagePosition,
    NSColor, NSControl, NSControlTextEditingDelegate, NSEvent, NSEventModifierFlags, NSEventType,
    NSFont, NSImage, NSSearchField, NSSearchFieldDelegate, NSTextAlignment, NSTextField,
    NSTextFieldDelegate, NSTextView, NSView,
};
use objc2_foundation::{
    NSNotification, NSNumber, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};
use objc2_quartz_core::{CABasicAnimation, CAMediaTiming, CAMediaTimingFunction};

use super::{dark_ui, duration, emit, mtm, root};
use super::{tiles, toolbar};

define_class!(
    // SAFETY: NSObject supports subclassing and AppKit calls this target on the main thread.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct FindTarget;

    unsafe impl NSObjectProtocol for FindTarget {}
    unsafe impl NSControlTextEditingDelegate for FindTarget {
        #[unsafe(method(controlTextDidChange:))]
        fn text_changed(&self, _: &NSNotification) {
            let Some(find) = state() else { return };
            if marked(&find.field) { return }
            reset_results(&find);
            let enabled = find.field.stringValue().length() > 0;
            find.next.setEnabled(enabled);
            find.previous.setEnabled(enabled);
            emit(140, find.pane as f32, 1.0);
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        unsafe fn do_command(
            &self, _: &NSControl, editor: &NSTextView, selector: Sel,
        ) -> bool {
            do_command(editor, selector)
        }
    }
    unsafe impl NSTextFieldDelegate for FindTarget {}
    unsafe impl NSSearchFieldDelegate for FindTarget {}

    impl FindTarget {
        #[unsafe(method(findAction:))]
        fn find_action(&self, sender: &NSButton) {
            if let Some(find) = state() {
                emit(sender.tag() as i32, find.pane as f32, 1.0);
            }
        }
    }
);

#[derive(Clone)]
struct Find {
    pane: i32,
    total: i32,
    current: i32,
    view: Retained<NSView>,
    field: Retained<NSSearchField>,
    label: Retained<NSTextField>,
    previous: Retained<NSButton>,
    next: Retained<NSButton>,
    _done: Retained<NSButton>,
    _target: Retained<FindTarget>,
}

thread_local! {
    static FIND: RefCell<Option<Find>> = const { RefCell::new(None) };
    static QUERY: RefCell<CString> = RefCell::new(CString::default());
}

fn do_command(editor: &NSTextView, selector: Sel) -> bool {
    // SAFETY: The editor is AppKit's field editor and supports hasMarkedText.
    let has_marked: objc2::runtime::Bool = unsafe { msg_send![editor, hasMarkedText] };
    if has_marked.as_bool() {
        return false;
    }
    if selector == sel!(insertNewline:) || selector == sel!(insertLineBreak:) {
        let Some(find) = state() else { return false };
        let event = objc2_app_kit::NSApplication::sharedApplication(mtm()).currentEvent();
        let shift = event.is_some_and(|e| e.modifierFlags().contains(NSEventModifierFlags::Shift));
        emit(if shift { 142 } else { 141 }, find.pane as f32, 1.0);
        return true;
    }
    false
}

fn state() -> Option<Find> {
    FIND.with(|find| find.borrow().clone())
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(
        NSPoint::new(x, y),
        NSSize::new(width.max(0.0), height.max(0.0)),
    )
}

fn string(value: &str) -> Retained<NSString> {
    NSString::from_str(value)
}

fn marked(field: &NSSearchField) -> bool {
    field.currentEditor().is_some_and(|editor| {
        // SAFETY: A text field's current editor is an NSTextView.
        let marked: objc2::runtime::Bool = unsafe { msg_send![&*editor, hasMarkedText] };
        marked.as_bool()
    })
}

fn reset_results(find: &Find) {
    FIND.with(|state| {
        if let Some(current) = state.borrow_mut().as_mut() {
            current.total = 0;
            current.current = 0;
        }
    });
    find.label.setStringValue(&string(""));
}

fn button(target: &FindTarget, symbol: &str, title: &str, code: isize) -> Retained<NSButton> {
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &string(symbol),
        Some(&string(title)),
    );
    let button = NSButton::initWithFrame(NSButton::alloc(mtm()), NSRect::ZERO);
    button.setImage(image.as_deref());
    button.setImagePosition(NSCellImagePosition::ImageOnly);
    button.setBordered(false);
    button.setTag(code);
    button.setToolTip(Some(&string(title)));
    // SAFETY: The target implements findAction: and is retained for the view's lifetime.
    unsafe {
        let _: () = msg_send![&*button, setAccessibilityLabel: &*string(title)];
        button.setTarget(Some(target));
        button.setAction(Some(sel!(findAction:)));
    }
    button
}

fn animate_open(view: &NSView) {
    let Some(layer) = view.layer() else { return };
    let seconds = duration() * 0.45;
    if seconds <= 0.0 {
        return;
    }
    let animation = CABasicAnimation::animationWithKeyPath(Some(&string("opacity")));
    animation.setDuration(seconds);
    animation.setTimingFunction(Some(&CAMediaTimingFunction::functionWithControlPoints(
        0.19, 0.84, 0.26, 1.0,
    )));
    // SAFETY: NSNumber values are valid opacity animation endpoints.
    unsafe {
        animation.setFromValue(Some(&NSNumber::numberWithFloat(0.0)));
        animation.setToValue(Some(&NSNumber::numberWithFloat(1.0)));
    }
    layer.addAnimation_forKey(&animation, Some(&string("roam.opacity")));
}

fn make_find(pane: i32) -> Find {
    let allocated = FindTarget::alloc(mtm());
    // SAFETY: NSObject's initializer returns the initialized target.
    let target: Retained<FindTarget> = unsafe { msg_send![allocated, init] };
    let view = NSView::initWithFrame(NSView::alloc(mtm()), rect(0.0, 0.0, 410.0, 44.0));
    view.setWantsLayer(true);
    if let Some(layer) = view.layer() {
        layer.setZPosition(40.0);
        layer.setCornerRadius(16.0);
        layer.setBorderWidth(1.0);
        layer.setShadowOpacity(0.18);
        layer.setShadowRadius(10.0);
        layer.setShadowOffset(NSSize::new(0.0, -3.0));
        let border = NSColor::labelColor().colorWithAlphaComponent(0.14);
        layer.setBorderColor(Some(&border.CGColor()));
    }
    let field = NSSearchField::initWithFrame(NSSearchField::alloc(mtm()), NSRect::ZERO);
    field.setPlaceholderString(Some(&string("Find on Page")));
    field.setRecentsAutosaveName(None);
    // SAFETY: The retained target implements NSSearchFieldDelegate.
    unsafe {
        let _: () = msg_send![&*field, setAccessibilityLabel: &*string("Find on Page")];
        field.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    }
    view.addSubview(&field);
    let label = NSTextField::labelWithString(&string(""), mtm());
    label.setAlignment(NSTextAlignment::Center);
    label.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
        11.0, 0.0,
    )));
    label.setTextColor(Some(&NSColor::secondaryLabelColor()));
    view.addSubview(&label);
    let previous = button(&target, "chevron.up", "Previous Match", 142);
    let next = button(&target, "chevron.down", "Next Match", 141);
    let done = button(&target, "xmark", "Close Find", 143);
    previous.setEnabled(false);
    next.setEnabled(false);
    for button in [&previous, &next, &done] {
        view.addSubview(button);
    }
    Find {
        pane,
        total: 0,
        current: 0,
        view,
        field,
        label,
        previous,
        next,
        _done: done,
        _target: target,
    }
}

fn layout(find: &Find, width: f64) {
    find.field.setFrame(rect(10.0, 10.0, width - 186.0, 24.0));
    find.label.setFrame(rect(width - 174.0, 14.0, 80.0, 16.0));
    find.previous.setFrame(rect(width - 94.0, 7.0, 28.0, 30.0));
    find.next.setFrame(rect(width - 66.0, 7.0, 28.0, 30.0));
    find._done.setFrame(rect(width - 36.0, 7.0, 28.0, 30.0));
}

pub(super) fn pane() -> Option<i32> {
    state().map(|f| f.pane)
}

pub(super) fn can_navigate() -> bool {
    state().is_some_and(|f| f.field.stringValue().length() > 0 && f.total != 0)
}

pub(super) fn position_find() {
    let Some(find) = state() else { return };
    let Some(canvas) = tiles::canvas() else {
        return;
    };
    let parent = root();
    let area = canvas.frame();
    let mut page = area;
    for tile in &*canvas.subviews() {
        let Some(info) = tiles::tile_info(&tile) else {
            continue;
        };
        if info.pane != find.pane || info.concealed {
            continue;
        }
        if let Some(body) = tile.subviews().firstObject()
            && !body.isHidden()
        {
            page = parent.convertRect_fromView(body.bounds(), Some(&body));
        }
        break;
    }
    let inset = if toolbar::pane_zoom() { 56.0 } else { 10.0 };
    let width = (page.size.width - inset - 10.0).clamp(292.0, 410.0);
    let x = (page.origin.x + page.size.width - inset - width)
        .min(area.origin.x + area.size.width - width - 10.0)
        .max(area.origin.x + 10.0);
    let y = if parent.isFlipped() {
        page.origin.y + 8.0
    } else {
        page.origin.y + page.size.height - 52.0
    };
    let y = y
        .min(area.origin.y + area.size.height - 52.0)
        .max(area.origin.y + 8.0);
    let frame = rect(x, y, width, 44.0);
    if find.view.frame() != frame {
        find.view.setFrame(frame);
        layout(&find, width);
    }
    // SAFETY: Appearance names are immutable AppKit framework constants.
    let appearance = NSAppearance::appearanceNamed(unsafe {
        if dark_ui() {
            NSAppearanceNameDarkAqua
        } else {
            NSAppearanceNameAqua
        }
    });
    // SAFETY: NSView conforms to NSAppearanceCustomization.
    unsafe {
        let _: () = msg_send![&*find.view, setAppearance: appearance.as_deref()];
    }
    if let Some(layer) = find.view.layer() {
        let color = NSColor::colorWithWhite_alpha(if dark_ui() { 0.16 } else { 1.0 }, 1.0);
        layer.setBackgroundColor(Some(&color.CGColor()));
    }
}

pub(super) fn dismiss_find() {
    let Some(find) = state() else { return };
    emit(144, find.pane as f32, 0.0);
    roam_find_hide(find.pane);
}

pub(super) fn contains_event(event: &NSEvent) -> bool {
    if event.r#type() != NSEventType::LeftMouseDown {
        return false;
    }
    let Some(find) = state() else { return false };
    let Some(window) = find.view.window() else {
        return false;
    };
    if !event
        .window(mtm())
        .is_some_and(|w| std::ptr::eq(&*w, &*window))
    {
        return false;
    }
    let point = find
        .view
        .convertPoint_fromView(event.locationInWindow(), None);
    let bounds = find.view.bounds();
    point.x >= bounds.origin.x
        && point.x < bounds.origin.x + bounds.size.width
        && point.y >= bounds.origin.y
        && point.y < bounds.origin.y + bounds.size.height
}

pub(super) fn handle_event(event: &NSEvent) -> bool {
    let Some(find) = state() else { return false };
    if event.r#type() != NSEventType::KeyDown || event.keyCode() != 53 || marked(&find.field) {
        return false;
    }
    let Some(window) = find.view.window() else {
        return false;
    };
    if !event
        .window(mtm())
        .is_some_and(|w| std::ptr::eq(&*w, &*window))
    {
        return false;
    }
    emit(143, find.pane as f32, 1.0);
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_find_show(pane: i32) {
    if state().is_some_and(|find| find.pane != pane) {
        dismiss_find();
    }
    if state().is_none() {
        let find = make_find(pane);
        FIND.with(|state| *state.borrow_mut() = Some(find.clone()));
        tiles::set_find_pane(pane);
        root().addSubview(&find.view);
        position_find();
        animate_open(&find.view);
    }
    if let Some(find) = state() {
        if let Some(window) = find.view.window()
            && !window.isKeyWindow()
        {
            window.makeKeyWindow();
        }
        // SAFETY: Select the live field's text on the main thread.
        unsafe {
            find.field.selectText(None);
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_find_query(pane: i32) -> *const c_char {
    let Some(find) = state().filter(|find| find.pane == pane) else {
        return std::ptr::null();
    };
    let value = find.field.stringValue().to_string().replace('\0', "");
    QUERY.with(|query| {
        *query.borrow_mut() = CString::new(value).expect("NULs removed");
        query.borrow().as_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_find_hide(pane: i32) {
    let find = FIND.with(|state| {
        let mut state = state.borrow_mut();
        if state.as_ref().is_some_and(|find| find.pane == pane) {
            state.take()
        } else {
            None
        }
    });
    if let Some(find) = find {
        find.view.removeFromSuperview();
        tiles::set_find_pane(-1);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_find_result(pane: i32, current: i32, total: i32) {
    let Some(find) = state().filter(|f| f.pane == pane && f.field.stringValue().length() > 0)
    else {
        return;
    };
    let (total, current) = FIND.with(|state| {
        let mut state = state.borrow_mut();
        let find = state.as_mut().expect("find exists on main thread");
        if total >= 0 {
            find.total = total;
        }
        if current >= 0 {
            find.current = current;
        }
        (find.total, find.current)
    });
    let text = if total == 0 {
        "No results".to_owned()
    } else if current <= 0 || current > total {
        format!("{total} {}", if total == 1 { "match" } else { "matches" })
    } else {
        format!("{current} of {total}")
    };
    find.label.setStringValue(&string(&text));
    find.next.setEnabled(total > 0);
    find.previous.setEnabled(total > 0);
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_find_probe(pane: i32, step: i32) -> i32 {
    if step == 6 {
        if state().is_some() {
            return -1;
        }
        let Some(canvas) = tiles::canvas() else {
            return 0;
        };
        for tile in &*canvas.subviews() {
            let Some(info) = tiles::tile_info(&tile) else {
                continue;
            };
            if info.pane != pane {
                continue;
            }
            let body = if info.web_window {
                tiles::docked_window(&tile).and_then(|window| window.contentView())
            } else {
                Some(tile)
            };
            let Some(body) = body else { return 0 };
            let Some(focus) = body.window().and_then(|w| w.firstResponder()) else {
                return 0;
            };
            let focused = focus
                .downcast::<NSView>()
                .is_ok_and(|view| view.isDescendantOf(&body));
            return i32::from(focused);
        }
        return 0;
    }
    let Some(find) = state().filter(|f| f.pane == pane) else {
        return -1;
    };
    let Some(editor) = find.field.currentEditor() else {
        return -1;
    };
    let Some(window) = find.view.window() else {
        return -1;
    };
    if !window.firstResponder().is_some_and(|r| {
        std::ptr::eq(
            &*r as *const _ as *const (),
            &*editor as *const _ as *const (),
        )
    }) {
        return -1;
    }
    let Some(canvas) = tiles::canvas() else {
        return -1;
    };
    let area = canvas.frame();
    let frame = find.view.frame();
    if frame.origin.x < area.origin.x
        || frame.origin.y < area.origin.y
        || frame.origin.x + frame.size.width > area.origin.x + area.size.width
        || frame.origin.y + frame.size.height > area.origin.y + area.size.height
    {
        return -1;
    }
    if step == 0 || step == -1 {
        find.field.setStringValue(&string(if step == 0 {
            "Roam scrolling test 99"
        } else {
            "no-such-roam-match"
        }));
        reset_results(&find);
        return 0;
    }
    if step == 5 {
        return i32::from(
            find.label
                .stringValue()
                .isEqualToString(&string("No results"))
                && !find.next.isEnabled()
                && !find.previous.isEnabled(),
        );
    }
    if find.total == 11 {
        if step == 1 { find.total } else { find.current }
    } else {
        0
    }
}
