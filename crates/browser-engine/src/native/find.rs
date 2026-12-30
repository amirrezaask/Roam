use std::cell::RefCell;
use std::ffi::{CString, c_char};

use objc2::rc::Retained;
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSBezelStyle, NSBox, NSBoxType,
    NSButton, NSColor, NSControl, NSControlBorderShape, NSControlTextEditingDelegate, NSEvent,
    NSEventModifierFlags, NSEventType, NSFont, NSImage, NSSearchField, NSSearchFieldDelegate,
    NSSegmentDistribution, NSSegmentSwitchTracking, NSSegmentedControl, NSTextAlignment,
    NSTextField, NSTextFieldDelegate, NSTextView, NSView, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectView,
};
use objc2_foundation::{
    NSNotification, NSNumber, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};
use objc2_quartz_core::{CABasicAnimation, CAMediaTiming, CAMediaTimingFunction};

use super::{dark_ui, duration, emit, mtm};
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
            find.navigation.setEnabled(enabled);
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
        #[unsafe(method(navigateFind:))]
        fn navigate(&self, sender: &NSSegmentedControl) {
            let code = match sender.selectedSegment() {
                0 => 142,
                1 => 141,
                _ => return,
            };
            if let Some(find) = state() {
                emit(code, find.pane as f32, 1.0);
            }
        }

        #[unsafe(method(closeFind:))]
        fn close(&self, _: &NSButton) {
            if let Some(find) = state() {
                emit(143, find.pane as f32, 1.0);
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
    navigation: Retained<NSSegmentedControl>,
    done: Retained<NSButton>,
    separator: Retained<NSBox>,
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

pub(super) fn result_label() -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&string(""), mtm());
    label.setAlignment(NSTextAlignment::Center);
    label.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
        12.0, 0.0,
    )));
    label.setTextColor(Some(&NSColor::secondaryLabelColor()));
    label
}

pub(super) fn navigation() -> Retained<NSSegmentedControl> {
    let navigation =
        NSSegmentedControl::initWithFrame(NSSegmentedControl::alloc(mtm()), NSRect::ZERO);
    navigation.setTrackingMode(NSSegmentSwitchTracking::Momentary);
    navigation.setSegmentDistribution(NSSegmentDistribution::FillEqually);
    navigation.setBorderShape(NSControlBorderShape::Capsule);
    navigation.setSegmentCount(2);
    for (index, symbol, title) in [
        (0, "chevron.left", "Previous Match (⇧⌘G)"),
        (1, "chevron.right", "Next Match (⌘G)"),
    ] {
        let title = string(title);
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &string(symbol),
            Some(&title),
        );
        navigation.setImage_forSegment(image.as_deref(), index);
        navigation.setToolTip_forSegment(Some(&title), index);
    }
    navigation.setEnabled(false);
    navigation
}

fn make_find(pane: i32) -> Find {
    let allocated = FindTarget::alloc(mtm());
    // SAFETY: NSObject's initializer returns the initialized target.
    let target: Retained<FindTarget> = unsafe { msg_send![allocated, init] };
    let material =
        NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm()), NSRect::ZERO);
    material.setMaterial(NSVisualEffectMaterial::HeaderView);
    material.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
    let view: Retained<NSView> = material.into_super();
    view.setWantsLayer(true);
    if let Some(layer) = view.layer() {
        layer.setZPosition(40.0);
    }
    let separator = NSBox::new(mtm());
    separator.setBoxType(NSBoxType::Separator);
    view.addSubview(&separator);
    let field = NSSearchField::initWithFrame(NSSearchField::alloc(mtm()), NSRect::ZERO);
    field.setPlaceholderString(Some(&string("Find on Page")));
    field.setRecentsAutosaveName(None);
    // SAFETY: The retained target implements NSSearchFieldDelegate.
    unsafe {
        let _: () = msg_send![&*field, setAccessibilityLabel: &*string("Find on Page")];
        field.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    }
    view.addSubview(&field);
    let label = result_label();
    view.addSubview(&label);
    let navigation = navigation();
    let done = NSButton::initWithFrame(NSButton::alloc(mtm()), NSRect::ZERO);
    done.setTitle(&string("Done"));
    done.setToolTip(Some(&string("Close Find (Esc)")));
    done.setBezelStyle(NSBezelStyle::Glass);
    done.setBorderShape(NSControlBorderShape::Capsule);
    // SAFETY: Find retains the target implementing both actions until the bar is removed.
    unsafe {
        navigation.setTarget(Some(&target));
        navigation.setAction(Some(sel!(navigateFind:)));
        done.setTarget(Some(&target));
        done.setAction(Some(sel!(closeFind:)));
    }
    view.addSubview(&navigation);
    view.addSubview(&done);
    Find {
        pane,
        total: 0,
        current: 0,
        view,
        field,
        label,
        navigation,
        done,
        separator,
        _target: target,
    }
}

struct BarLayout {
    height: f64,
    field: NSRect,
    label: NSRect,
    navigation: NSRect,
    done: NSRect,
}

fn bar_layout(width: f64, zoom: bool) -> BarLayout {
    // Leave the pane's zoom control reachable at the trailing edge.
    let right = (width - if zoom { 54. } else { 10. }).max(0.);
    let compact = right < 390.;
    let height = if compact { 76. } else { 44. };
    let done_width = 62_f64.min(right * 0.36);
    let done = rect(right - done_width, height - 36., done_width, 28.);
    let end = if compact {
        width - 10.
    } else {
        done.origin.x - 8.
    };
    let nav_width = 72_f64.min(end * 0.48);
    let navigation = rect(end - nav_width, 8., nav_width, 28.);
    let count_width = 100_f64.min((navigation.origin.x - 18.).max(0.));
    let label = rect(
        navigation.origin.x - 8. - count_width,
        13.,
        count_width,
        18.,
    );
    let field_end = if compact {
        done.origin.x - 8.
    } else {
        label.origin.x - 8.
    };
    let field_width = 320_f64.min((field_end - 10.).max(0.));
    let field = rect(field_end - field_width, height - 35., field_width, 26.);
    BarLayout {
        height,
        field,
        label,
        navigation,
        done,
    }
}

pub(super) fn pane() -> Option<i32> {
    state().map(|f| f.pane)
}

pub(super) fn can_navigate() -> bool {
    state().is_some_and(|f| f.field.stringValue().length() > 0 && f.total != 0)
}

pub(super) fn header_height(width: f64, zoom: bool) -> f64 {
    bar_layout(width, zoom).height
}

pub(super) fn position_find() {
    let Some(find) = state() else { return };
    let Some((host, page, concealed)) = tiles::find_host(find.pane) else {
        find.view.setHidden(true);
        return;
    };
    // SAFETY: The view remains retained while its current parent is inspected.
    if !unsafe { find.view.superview() }.is_some_and(|parent| std::ptr::eq(&*parent, &*host)) {
        find.view.removeFromSuperview();
        host.addSubview(&find.view);
    }
    find.view.setHidden(concealed);
    let width = page.size.width.max(0.);
    let layout = bar_layout(width, toolbar::pane_zoom());
    let height = layout.height.min(page.size.height.max(0.));
    let y = if host.isFlipped() {
        page.origin.y
    } else {
        page.origin.y + page.size.height - height
    };
    let frame = rect(page.origin.x, y, width, height);
    if find.view.frame() != frame {
        find.view.setFrame(frame);
    }
    find.field.setFrame(layout.field);
    find.label.setFrame(layout.label);
    find.navigation.setFrame(layout.navigation);
    find.done.setFrame(layout.done);
    find.separator.setFrame(rect(0., 0., width, 1.));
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
    find.navigation.setEnabled(total > 0);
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
    let Some((host, page, concealed)) = tiles::find_host(pane) else {
        return -1;
    };
    let frame = find.view.frame();
    // SAFETY: The retained Find view is live throughout the probe.
    let attached =
        unsafe { find.view.superview() }.is_some_and(|parent| std::ptr::eq(&*parent, &*host));
    if concealed
        || !attached
        || frame.origin.x < page.origin.x
        || frame.origin.y < page.origin.y
        || frame.origin.x + frame.size.width > page.origin.x + page.size.width
        || frame.origin.y + frame.size.height > page.origin.y + page.size.height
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
                && !find.navigation.isEnabled()
                && super::probes::check_action(&find.done, 143, pane),
        );
    }
    if find.total == 11 {
        if step == 1 {
            if !super::probes::check_action_at(&find.navigation, 0.25, 142, pane)
                || !super::probes::check_action_at(&find.navigation, 0.75, 141, pane)
            {
                return -1;
            }
            find.total
        } else {
            find.current
        }
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_controls_fit_the_pane_and_leave_zoom_clear() {
        for zoom in [false, true] {
            for width in [180., 240., 292., 399., 400., 443., 444., 620., 1200.] {
                let bar = bar_layout(width, zoom);
                let controls = [bar.field, bar.label, bar.navigation, bar.done];
                for (i, frame) in controls.iter().enumerate() {
                    assert!(frame.origin.x >= 0. && frame.origin.y >= 0.);
                    assert!(frame.origin.x + frame.size.width <= width);
                    assert!(frame.origin.y + frame.size.height <= bar.height);
                    for other in &controls[..i] {
                        assert!(
                            frame.origin.x >= other.origin.x + other.size.width
                                || other.origin.x >= frame.origin.x + frame.size.width
                                || frame.origin.y >= other.origin.y + other.size.height
                                || other.origin.y >= frame.origin.y + frame.size.height
                        );
                    }
                }
                assert!(bar.field.size.width >= 60.);
                if zoom {
                    assert!(bar.done.origin.x + bar.done.size.width <= width - 54.);
                }
            }
        }
    }
}
