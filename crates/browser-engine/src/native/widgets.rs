//! Native tab resource cards and extension actions.
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CString, c_char, c_void};
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::NSObject;
use objc2::{ClassType, DefinedClass, MainThreadOnly, class, define_class, msg_send, sel};
use objc2_app_kit::{NSButton, NSColor, NSEvent, NSFont, NSImage, NSTextField, NSView, NSWindow};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use serde_json::Value;

use super::{dark_ui, duration, emit, mtm, overview, root};

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn contains(r: NSRect, p: NSPoint) -> bool {
    p.x >= r.origin.x
        && p.y >= r.origin.y
        && p.x < r.origin.x + r.size.width
        && p.y < r.origin.y + r.size.height
}

#[derive(Clone, Copy, Default)]
enum Kind {
    #[default]
    Close,
    Extension,
}

#[derive(Default)]
struct ButtonIvars {
    kind: Kind,
    hovered: Cell<bool>,
}

define_class!(
    // SAFETY: AppKit creates and calls these controls on its main thread.
    #[unsafe(super(NSButton))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ButtonIvars]
    struct WidgetButton;

    impl WidgetButton {
        #[unsafe(method(mouseEntered:))]
        fn entered(&self, event: &NSEvent) {
            self.track(event, true);
        }

        #[unsafe(method(mouseExited:))]
        fn exited(&self, event: &NSEvent) {
            self.track(event, false);
        }

        #[unsafe(method(widgetActivate:))]
        fn activate(&self, _sender: &NSObject) {
            match self.ivars().kind {
                Kind::Close => { hide_usage(); emit(98, self.tag() as f32, 0.0) },
                Kind::Extension => activate_extension((self.tag() - EXTENSION_BASE) as usize, self),
            }
        }

        #[unsafe(method(selectExtension:))]
        fn select_extension(&self, item: &NSObject) {
            // SAFETY: The menu item was created with an NSString represented object.
            let value: Option<Retained<NSString>> = unsafe { msg_send![item, representedObject] };
            STATE.with_borrow_mut(|s| {
                s.pending = value.and_then(|v| CString::new(v.to_string()).ok());
                // SAFETY: The live receiver is retained for the popover anchor.
                s.anchor = unsafe { Retained::retain(self as *const _ as *mut NSView) };
            });
        }

        #[unsafe(method(drawRect:))]
        fn draw_widget(&self, dirty: NSRect) {
            if self.isEnabled() && (self.ivars().hovered.get() || self.isHighlighted()) {
                let b = self.bounds();
                // SAFETY: Drawing occurs inside AppKit's drawRect context.
                unsafe {
                    let color: Retained<NSColor> = msg_send![class!(NSColor), labelColor];
                    let color: Retained<NSColor> = msg_send![&*color, colorWithAlphaComponent: (if dark_ui() { 0.11_f64 } else { 0.055_f64 }) * if self.isHighlighted() { 2.0 } else { 1.0 }];
                    let _: () = msg_send![&*color, setFill];
                    let path: Retained<NSObject> = msg_send![class!(NSBezierPath), bezierPathWithOvalInRect: rect(b.size.width / 2.0 - 14.5, b.size.height / 2.0 - 14.5, 29.0, 29.0)];
                    let _: () = msg_send![&*path, fill];
                }
            }
            // SAFETY: The superclass implements drawRect: with this signature.
            let _: () = unsafe { msg_send![super(self), drawRect: dirty] };
        }
    }
);

impl WidgetButton {
    fn new(kind: Kind, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(ButtonIvars {
            kind,
            hovered: Cell::new(false),
        });
        // SAFETY: The NSButton initializer initializes the allocated subclass.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    fn track(&self, event: &NSEvent, inside: bool) {
        // SAFETY: Tracking events carry their originating NSTrackingArea.
        let area: Option<Retained<NSObject>> = unsafe { msg_send![event, trackingArea] };
        let row = STATE.with_borrow(|s| {
            s.closes
                .get(&(self.tag() as i64))
                .and_then(|c| c.area.as_ref())
                .is_some_and(|a| area.as_ref().is_some_and(|b| std::ptr::eq(&**a, &**b)))
        });
        if matches!(self.ivars().kind, Kind::Close) && row {
            set_row_hover(self.tag() as i64, inside);
        } else {
            self.ivars().hovered.set(inside);
            NSView::setNeedsDisplay(self, true);
        }
    }
}

define_class!(
    // SAFETY: The timer invokes this observer only on the main run loop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct UsageObserver;

    impl UsageObserver {
        #[unsafe(method(usageTick:))]
        fn tick(&self, _timer: &NSObject) {
            usage_tick();
        }
    }
);

define_class!(
    // SAFETY: The host is an ordinary NSView, with no custom storage.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    struct ExtensionHost;

    impl ExtensionHost {
        #[unsafe(method(allowsVibrancy))]
        fn allows_vibrancy(&self) -> bool { false }

        #[unsafe(method(isOpaque))]
        fn opaque(&self) -> bool { true }

        #[unsafe(method(drawRect:))]
        fn draw_host(&self, dirty: NSRect) {
            // SAFETY: AppKit supplies a valid drawing context.
            unsafe {
                let color: Retained<NSColor> = msg_send![class!(NSColor), windowBackgroundColor];
                let _: () = msg_send![&*color, setFill];
                let _: () = msg_send![class!(NSBezierPath), fillRect: dirty];
            }
        }
    }
);

struct Close {
    button: Retained<WidgetButton>,
    area: Option<Retained<NSObject>>,
    row: NSRect,
    selected: bool,
    horizontal: bool,
    title: String,
    panes: Value,
}

#[derive(Default)]
struct Widgets {
    closes: BTreeMap<i64, Close>,
    owner: Option<i64>,
    panel: Option<Retained<NSWindow>>,
    timer: Option<Retained<NSObject>>,
    observer: Option<Retained<UsageObserver>>,
    monitor: Option<Retained<NSObject>>,
    terminal_samples: BTreeMap<i64, (i32, f64, f64)>,
    actions: Vec<Value>,
    icons: Vec<Retained<NSImage>>,
    extension_buttons: BTreeMap<String, Retained<WidgetButton>>,
    anchor: Option<Retained<NSView>>,
    pending: Option<CString>,
    selected: Option<CString>,
    popover: Option<Retained<NSObject>>,
}
thread_local! {
    static STATE: RefCell<Widgets> = RefCell::new(Widgets::default());
}
const EXTENSION_BASE: isize = 1000;

fn image_symbol(name: &str) -> Option<Retained<NSImage>> {
    let name = NSString::from_str(name);
    // SAFETY: NSImage's symbol factory accepts an NSString and nullable description.
    unsafe {
        msg_send![class!(NSImage), imageWithSystemSymbolName: &*name, accessibilityDescription: std::ptr::null::<NSString>()]
    }
}

fn configure_button(button: &WidgetButton, action: objc2::runtime::Sel) {
    button.setTitle(&NSString::from_str(""));
    button.setBordered(false);
    // SAFETY: The button implements the action selector and is retained in state.
    unsafe {
        let _: () = msg_send![button, setImagePosition: 1_isize]; // NSImageOnly
        button.setTarget(Some(button));
        button.setAction(Some(action));
    }
}

fn tracking(view: &NSView, row: NSRect, owner: &WidgetButton) -> Retained<NSObject> {
    // SAFETY: NSTrackingArea retains its geometry and uses the live button as owner.
    unsafe {
        let alloc: Allocated<NSObject> = msg_send![class!(NSTrackingArea), alloc];
        let area: Retained<NSObject> = msg_send![super_alloc(alloc), initWithRect: row,
            options: (1_usize | 0x20_usize), owner: owner, userInfo: std::ptr::null::<NSObject>()];
        let _: () = msg_send![view, addTrackingArea: &*area];
        area
    }
}

// Keeps the allocated receiver type explicit for Objective-C initializer dispatch.
fn super_alloc(a: Allocated<NSObject>) -> Allocated<NSObject> {
    a
}

pub(super) fn place_close(parent: &NSView, row: NSRect, tab: &Value, usage: &Value) {
    let Some(id) = tab[0].as_i64() else { return };
    let title = tab[1].as_str().unwrap_or_default().to_owned();
    let selected = tab[2].as_bool().unwrap_or(false);
    let horizontal = !std::ptr::eq(parent, &*root());
    let mut existing = STATE.with_borrow_mut(|s| s.closes.remove(&id));
    let button = existing
        .as_ref()
        .map(|c| c.button.clone())
        .unwrap_or_else(|| {
            let b = WidgetButton::new(Kind::Close, rect(0.0, 0.0, 22.0, 22.0));
            configure_button(&b, sel!(widgetActivate:));
            b.setTag(id as isize);
            let _area = tracking(&b, b.bounds(), &b);
            // SAFETY: These are standard NSButton/AppKit properties.
            unsafe {
                let _: () = msg_send![&*b, setImageScaling: 0_usize];
                let _: () = msg_send![&*b, setWantsLayer: true];
            }
            if let Some(layer) = b.layer() {
                layer.setZPosition(20.0);
            }
            b
        });
    // SAFETY: The button's superview is read on the AppKit thread.
    let old_parent = unsafe { button.superview() };
    let parent_changed = old_parent
        .as_ref()
        .is_none_or(|p| !std::ptr::eq(&**p, parent));
    let changed = parent_changed
        || existing
            .as_ref()
            .is_none_or(|c| c.row != row || c.horizontal != horizontal);
    let mut area = existing.as_mut().and_then(|c| c.area.take());
    if changed {
        if STATE.with_borrow(|s| s.owner == Some(id)) {
            hide_usage();
        }
        if let (Some(old_parent), Some(old_area)) = (old_parent, area.as_ref()) {
            // SAFETY: This tracking area was previously added to this view.
            unsafe {
                let _: () = msg_send![&*old_parent, removeTrackingArea: &**old_area];
            }
        }
        if parent_changed {
            parent.addSubview(&button);
        }
        area = Some(tracking(parent, row, &button));
        if let Some(image) = image_symbol(if horizontal {
            "xmark"
        } else {
            "xmark.circle.fill"
        }) {
            button.setImage(Some(&image));
        }
        // SAFETY: NSImageSymbolConfiguration is available on supported macOS versions.
        unsafe {
            let config: Retained<NSObject> = msg_send![class!(NSImageSymbolConfiguration),
                configurationWithPointSize: if horizontal { 10.0_f64 } else { 17.0_f64 }, weight: 0.0_f64];
            let _: () = msg_send![&*button, setSymbolConfiguration: &*config];
        }
        let x = if horizontal {
            row.origin.x + 4.0
        } else {
            (row.origin.x + row.size.width).round() - 29.0
        };
        button.setFrameOrigin(NSPoint::new(
            x,
            (row.origin.y + row.size.height / 2.0).round() - 11.0,
        ));
    }
    // SAFETY: The control's accessibility label follows the current tab title.
    unsafe {
        let _: () = msg_send![&*button, setAccessibilityLabel: &*NSString::from_str(&format!("Close {title}"))];
        let tint: Retained<NSColor> = msg_send![class!(NSColor), secondaryLabelColor];
        let _: () = msg_send![&*button, setContentTintColor: &*tint];
    }
    let panes = usage.get(id.to_string()).cloned().unwrap_or(Value::Null);
    STATE.with_borrow_mut(|s| {
        s.closes.insert(
            id,
            Close {
                button: button.clone(),
                area,
                row,
                selected,
                horizontal,
                title,
                panes,
            },
        );
    });
    let mouse_inside = parent.window().is_some_and(|w| {
        // SAFETY: These methods return window-relative mouse coordinates and key status.
        let (key, point): (bool, NSPoint) = unsafe {
            (
                msg_send![&*w, isKeyWindow],
                msg_send![&*w, mouseLocationOutsideOfEventStream],
            )
        };
        key && contains(row, parent.convertPoint_fromView(point, None))
    });
    set_row_hover(id, mouse_inside);
}

fn set_row_hover(id: i64, inside: bool) {
    if inside {
        start_usage(id);
    } else if STATE.with_borrow(|s| s.owner == Some(id)) {
        // Allow the pointer to cross the gap between the row and its preview.
        let timer = STATE.with_borrow(|s| s.timer.clone());
        if let Some(timer) = timer {
            // SAFETY: The timer belongs to the main run loop.
            unsafe {
                let date: Retained<NSObject> =
                    msg_send![class!(NSDate), dateWithTimeIntervalSinceNow: 0.18_f64];
                let _: () = msg_send![&*timer, setFireDate: &*date];
            }
        }
    }
    let info = STATE.with_borrow(|s| {
        s.closes
            .get(&id)
            .map(|c| (c.button.clone(), c.horizontal, c.selected))
    });
    if let Some((button, horizontal, selected)) = info {
        let visible = inside || (!horizontal && selected);
        if visible
            && button.isHidden()
            && let Some(layer) = button.layer()
        {
            let seconds = duration() * 0.4;
            let key = NSString::from_str("roam.opacity");
            if seconds > 0.0 {
                use objc2_foundation::NSNumber;
                use objc2_quartz_core::{CABasicAnimation, CAMediaTiming, CAMediaTimingFunction};
                let animation =
                    CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("opacity")));
                animation.setDuration(seconds);
                animation.setTimingFunction(Some(
                    &CAMediaTimingFunction::functionWithControlPoints(0.19, 0.84, 0.26, 1.0),
                ));
                // SAFETY: NSNumber values are valid opacity animation endpoints.
                unsafe {
                    animation.setFromValue(Some(&NSNumber::numberWithFloat(0.0)));
                    animation.setToValue(Some(&NSNumber::numberWithFloat(1.0)));
                }
                layer.addAnimation_forKey(&animation, Some(&key));
            } else {
                layer.removeAnimationForKey(&key);
            }
        }
        button.setHidden(!visible);
        if horizontal {
            // SAFETY: Invalidate the tab strip after changing its hover appearance.
            if let Some(parent) = unsafe { button.superview() } {
                parent.setNeedsDisplay(true);
            }
        }
    }
}

pub(super) fn is_close(view: &NSView) -> bool {
    view.downcast_ref::<WidgetButton>()
        .is_some_and(|b| matches!(b.ivars().kind, Kind::Close))
}

pub(super) fn capture_close_at_point(point: NSPoint) -> Option<Retained<NSButton>> {
    let entries = STATE.with_borrow(|s| {
        s.closes
            .iter()
            .map(|(&id, c)| (id, c.button.clone(), c.horizontal, c.selected))
            .collect::<Vec<_>>()
    });
    for (id, button, horizontal, selected) in entries {
        if !(horizontal || !selected) {
            continue;
        }
        // SAFETY: The superview is read on the main thread.
        let Some(parent) = (unsafe { button.superview() }) else {
            continue;
        };
        if parent.isHiddenOrHasHiddenAncestor() {
            continue;
        }
        if contains(button.frame(), parent.convertPoint_fromView(point, None)) {
            set_row_hover(id, true);
            return Some(Retained::into_super(button));
        }
    }
    None
}

pub(super) fn retain_closes(ids: &BTreeSet<i64>) {
    let removed = STATE.with_borrow_mut(|s| {
        let keys = s
            .closes
            .keys()
            .filter(|id| !ids.contains(id))
            .copied()
            .collect::<Vec<_>>();
        keys.into_iter()
            .filter_map(|id| s.closes.remove(&id).map(|c| (id, c)))
            .collect::<Vec<_>>()
    });
    for (id, close) in removed {
        if STATE.with_borrow(|s| s.owner == Some(id)) {
            hide_usage();
        }
        // SAFETY: The button's superview is read on the AppKit thread.
        let parent = unsafe { close.button.superview() };
        if let (Some(parent), Some(area)) = (parent, close.area) {
            // SAFETY: The row tracking area is attached to the button's parent.
            unsafe {
                let _: () = msg_send![&*parent, removeTrackingArea: &*area];
            }
        }
        close.button.removeFromSuperview();
    }
}

// A recycled collection item must release the old row's tracking area before
// its view is reused for another tab.
pub(super) fn detach_close(id: i64, view: &NSView) {
    let owned = STATE.with_borrow(|s| {
        s.closes.get(&id).is_some_and(|c| {
            // SAFETY: AppKit accesses the button's parent on the main thread.
            unsafe { c.button.superview() }
                .as_deref()
                .is_some_and(|parent| std::ptr::eq(parent, view))
        })
    });
    if !owned {
        return;
    }
    let close = STATE.with_borrow_mut(|s| s.closes.remove(&id));
    if let Some(close) = close {
        if STATE.with_borrow(|s| s.owner == Some(id)) {
            hide_usage();
        }
        if let Some(area) = close.area {
            // SAFETY: This tracking area belongs to the supplied view.
            unsafe {
                let _: () = msg_send![view, removeTrackingArea: &*area];
            }
        }
        close.button.removeFromSuperview();
    }
}

/// Stable identifiers for the individual toolbar items.
pub(super) fn extension_ids() -> Vec<String> {
    STATE.with_borrow(|s| {
        s.actions
            .iter()
            .filter_map(|a| a["id"].as_str().map(str::to_owned))
            .collect()
    })
}

pub(super) fn extension_button(id: &str) -> Option<Retained<NSButton>> {
    let (index, name, icon) = STATE.with_borrow(|s| {
        let index = s
            .actions
            .iter()
            .position(|a| a["id"].as_str() == Some(id))?;
        Some((
            index,
            s.actions[index]["name"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            s.icons.get(index).cloned(),
        ))
    })?;
    let button = STATE
        .with_borrow(|s| s.extension_buttons.get(id).cloned())
        .unwrap_or_else(|| {
            let b = WidgetButton::new(Kind::Extension, rect(0.0, 0.0, 32.0, 32.0));
            configure_button(&b, sel!(widgetActivate:));
            let _area = tracking(&b, b.bounds(), &b);
            STATE.with_borrow_mut(|s| {
                s.extension_buttons.insert(id.to_owned(), b.clone());
            });
            b
        });
    button.setTag(EXTENSION_BASE + index as isize);
    button.setImage(icon.as_deref());
    // SAFETY: These are standard NSView accessibility and tooltip setters.
    unsafe {
        let name = NSString::from_str(&name);
        let _: () = msg_send![&*button, setAccessibilityLabel: &*name];
        let _: () = msg_send![&*button, setToolTip: &*name];
    }
    Some(button.into_super())
}

pub(super) fn extension_menu_item(id: &str) -> Option<Retained<objc2_app_kit::NSMenuItem>> {
    let button = extension_button(id)?;
    let (name, icon) = STATE.with_borrow(|s| {
        let index = s
            .actions
            .iter()
            .position(|a| a["id"].as_str() == Some(id))?;
        Some((
            s.actions[index]["name"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            s.icons.get(index).cloned(),
        ))
    })?;
    // SAFETY: The retained widget implements selectExtension: and remains in STATE.
    unsafe {
        let item = objc2_app_kit::NSMenuItem::initWithTitle_action_keyEquivalent(
            objc2_app_kit::NSMenuItem::alloc(mtm()),
            &NSString::from_str(&name),
            Some(sel!(selectExtension:)),
            &NSString::from_str(""),
        );
        item.setTarget(Some(&button));
        item.setRepresentedObject(Some(&NSString::from_str(id)));
        item.setImage(icon.as_deref());
        Some(item)
    }
}

fn activate_extension(index: usize, button: &WidgetButton) {
    STATE.with_borrow_mut(|s| {
        s.pending = s
            .actions
            .get(index)
            .and_then(|a| a["id"].as_str())
            .and_then(|id| CString::new(id).ok());
        // SAFETY: The button is retained in STATE and is an NSView.
        s.anchor = unsafe { Retained::retain(button as *const _ as *mut NSView) };
    });
}

/// Receives the Chromium extension action list on the AppKit thread.
///
/// # Safety
/// `bytes` must point to `length` readable bytes for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_extension_actions(bytes: *const u8, length: usize) {
    if bytes.is_null() && length != 0 {
        return;
    }
    let data = if length == 0 {
        &[][..]
    } else {
        // SAFETY: The caller guarantees the input buffer is readable.
        unsafe { std::slice::from_raw_parts(bytes, length) }
    };
    let actions: Vec<Value> = serde_json::from_slice(data).unwrap_or_default();
    let icons = actions
        .iter()
        .filter_map(|entry| {
            let icon = entry["icon"]
                .as_str()
                .and_then(|path| {
                    // SAFETY: NSImage's file initializer accepts a path string.
                    unsafe {
                        let a: Allocated<NSImage> = msg_send![class!(NSImage), alloc];
                        let img: Option<Retained<NSImage>> =
                            msg_send![a, initWithContentsOfFile: &*NSString::from_str(path)];
                        img
                    }
                })
                .filter(|img| {
                    // SAFETY: NSImage reports whether it has valid representations.
                    unsafe { msg_send![&**img, isValid] }
                })
                .or_else(|| image_symbol("puzzlepiece.extension"));
            if let Some(img) = &icon {
                // SAFETY: NSImage accepts an NSSize.
                unsafe {
                    let _: () = msg_send![&**img, setSize: NSSize::new(18.0, 18.0)];
                }
            }
            icon
        })
        .collect();
    STATE.with_borrow_mut(|s| {
        s.actions = actions;
        s.icons = icons;
        s.pending = None;
    });
    super::toolbar::refresh_toolbar();
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_extension_click() -> *const c_char {
    STATE.with_borrow_mut(|s| {
        s.selected = s.pending.take();
        s.selected.as_ref().map_or(std::ptr::null(), |v| v.as_ptr())
    })
}

pub(super) fn close_extension() {
    let popup = STATE.with_borrow_mut(|s| s.popover.take());
    if let Some(popup) = popup {
        // SAFETY: This is an NSPopover created by roam_extension_show.
        unsafe {
            let _: () = msg_send![&*popup, close];
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_extension_close() {
    close_extension();
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_extension_show(width: i32, height: i32) -> *mut c_void {
    let Some(button) = STATE.with_borrow(|s| s.anchor.clone()) else {
        return std::ptr::null_mut();
    };
    // A clipped toolbar item can be invoked from its native overflow menu.
    let visible = button.visibleRect().size;
    let anchor = if button.window().is_some()
        && !button.isHiddenOrHasHiddenAncestor()
        && visible.width > 0.0
        && visible.height > 0.0
    {
        button
    } else {
        root()
    };
    if anchor.window().is_none() {
        return std::ptr::null_mut();
    }
    STATE.with_borrow_mut(|s| s.anchor = Some(anchor.clone()));
    close_extension();
    let this = ExtensionHost::alloc(mtm()).set_ivars(());
    // SAFETY: NSView's initializer initializes the host subclass.
    let host: Retained<ExtensionHost> = unsafe {
        msg_send![super(this), initWithFrame: rect(0.0, 0.0, f64::from(width), f64::from(height))]
    };
    // SAFETY: The view controller and popover retain the host for their lifetime.
    unsafe {
        let _: () = msg_send![&*host, setWantsLayer: true];
        let controller: Retained<NSObject> = msg_send![class!(NSViewController), new];
        let _: () = msg_send![&*controller, setView: &*host];
        let popover: Retained<NSObject> = msg_send![class!(NSPopover), new];
        let window = anchor.window().expect("checked above");
        let appearance: Option<Retained<NSObject>> = msg_send![&*window, effectiveAppearance];
        let _: () = msg_send![&*popover, setAppearance: appearance.as_deref()];
        let _: () = msg_send![&*popover, setBehavior: 1_isize]; // NSPopoverBehaviorTransient
        let workspace: Retained<NSObject> = msg_send![class!(NSWorkspace), sharedWorkspace];
        let reduced: bool = msg_send![&*workspace, accessibilityDisplayShouldReduceMotion];
        let _: () = msg_send![&*popover, setAnimates: !reduced];
        let _: () = msg_send![&*popover, setContentViewController: &*controller];
        let bounds = anchor.bounds();
        let anchor_rect = if std::ptr::eq(&*anchor, &*root()) {
            rect(
                bounds.size.width / 2.0,
                if anchor.isFlipped() {
                    0.0
                } else {
                    bounds.size.height - 1.0
                },
                1.0,
                1.0,
            )
        } else {
            bounds
        };
        let _: () = msg_send![&*popover, showRelativeToRect: anchor_rect, ofView: &*anchor, preferredEdge: 1_usize];
        STATE.with_borrow_mut(|s| s.popover = Some(popover));
    }
    Retained::as_ptr(&host).cast_mut().cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_extension_visible() -> bool {
    STATE.with_borrow(|s| {
        let (Some(popover), Some(anchor)) = (&s.popover, &s.anchor) else {
            return false;
        };
        // SAFETY: The stored object is an NSPopover.
        let shown: bool = unsafe { msg_send![&**popover, isShown] };
        shown && !anchor.isHiddenOrHasHiddenAncestor()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_extension_probe_host() -> bool {
    let popup = STATE.with_borrow(|s| s.popover.clone());
    let Some(popup) = popup else { return false };
    // SAFETY: The popover owns its controller and host view.
    unsafe {
        let controller: Option<Retained<NSObject>> = msg_send![&*popup, contentViewController];
        let Some(controller) = controller else {
            return false;
        };
        let host: Option<Retained<NSObject>> = msg_send![&*controller, view];
        let Some(host) = host else { return false };
        let opaque: bool = msg_send![&*host, isOpaque];
        let vibrant: bool = msg_send![&*host, allowsVibrancy];
        let appearance: Option<Retained<NSObject>> = msg_send![&*host, effectiveAppearance];
        let appearance_vibrant = appearance.is_some_and(|a| {
            let value: bool = msg_send![&*a, allowsVibrancy];
            value
        });
        opaque && !vibrant && !appearance_vibrant
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_extension_probe() -> bool {
    let button = extension_ids().first().and_then(|id| extension_button(id));
    let Some(button) = button else { return false };
    if button.window().is_none() || button.isHiddenOrHasHiddenAncestor() {
        return false;
    }
    // SAFETY: AppKit dispatches the button's configured action.
    unsafe {
        let _: () = msg_send![&*button, performClick: std::ptr::null::<NSObject>()];
    }
    STATE.with_borrow(|s| s.pending.is_some())
}

#[repr(C)]
struct RusageV2 {
    uuid: [u8; 16],
    counters: [u64; 16],
}

unsafe extern "C" {
    fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut *mut c_void) -> i32;
    fn mach_absolute_time() -> u64;
}

fn terminal_sample(pane: i64) -> crate::TabSample {
    let unknown = || crate::TabSample {
        memory: -1,
        cpu: -1.0,
    };
    let Some(pid) = super::terminal::foreground_pid(pane) else {
        return unknown();
    };
    let mut info = RusageV2 {
        uuid: [0; 16],
        counters: [0; 16],
    };
    // SAFETY: RUSAGE_INFO_V2 writes exactly the SDK's rusage_info_v2 layout.
    let result = unsafe { proc_pid_rusage(pid, 2, (&mut info as *mut RusageV2).cast()) };
    if result != 0 {
        return unknown();
    }
    // SAFETY: mach_absolute_time is a monotonic Mach tick count.
    let now = unsafe { mach_absolute_time() } as f64;
    let ticks = info.counters[0].saturating_add(info.counters[1]) as f64;
    let cpu = STATE.with_borrow_mut(|s| {
        let last = s.terminal_samples.insert(pane, (pid, now, ticks));
        last.filter(|(old_pid, old_now, _)| *old_pid == pid && now > *old_now)
            .map_or(-1.0, |(_, old_now, old_ticks)| {
                100.0 * (ticks - old_ticks) / (now - old_now)
            })
    });
    crate::TabSample {
        memory: info.counters[7] as i64,
        cpu,
    }
}

fn hide_usage() {
    let (timer, monitor, panel) = STATE.with_borrow_mut(|s| {
        s.owner = None;
        s.terminal_samples.clear();
        (s.timer.take(), s.monitor.take(), s.panel.take())
    });
    if let Some(timer) = timer {
        // SAFETY: The stored timer was scheduled on the main run loop.
        unsafe {
            let _: () = msg_send![&*timer, invalidate];
        }
    }
    crate::roam_end_sampling();
    if let Some(monitor) = monitor {
        // SAFETY: This token was returned by NSEvent's local monitor factory.
        unsafe {
            let _: () = msg_send![class!(NSEvent), removeMonitor: &*monitor];
        }
    }
    if let Some(panel) = panel {
        // SAFETY: The panel may be a child of the owning window.
        unsafe {
            let parent: Option<Retained<NSWindow>> = msg_send![&*panel, parentWindow];
            if let Some(parent) = parent {
                let _: () = msg_send![&*parent, removeChildWindow: &*panel];
            }
            let _: () = msg_send![&*panel, orderOut: std::ptr::null::<NSObject>()];
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_hide_tab_usage() {
    hide_usage();
}

fn start_usage(id: i64) {
    let should = STATE.with_borrow(|s| {
        s.owner != Some(id)
            && s.closes
                .get(&id)
                .is_some_and(|c| c.panes.as_array().is_some_and(|p| !p.is_empty()))
    });
    // SAFETY: NSEvent provides the current pressed mouse-button bit mask.
    let pressed: usize = unsafe { msg_send![class!(NSEvent), pressedMouseButtons] };
    if !should || pressed != 0 {
        return;
    }
    let browser = STATE.with_borrow(|s| {
        s.closes
            .get(&id)
            .filter(|c| c.selected)
            .and_then(|c| c.panes.as_array())
            .and_then(|p| p.iter().find_map(|pane| pane[2].as_i64()))
    });
    if let Some(browser) = browser.and_then(|id| i32::try_from(id).ok()) {
        overview::capture(browser, crate::private_window());
    }
    hide_usage();
    // SAFETY: The observer and timer live on the AppKit main run loop.
    unsafe {
        let observer: Retained<UsageObserver> = msg_send![UsageObserver::class(), new];
        let timer: Retained<NSObject> = msg_send![class!(NSTimer),
            scheduledTimerWithTimeInterval: 1.0_f64, target: &*observer,
            selector: sel!(usageTick:), userInfo: std::ptr::null::<NSObject>(), repeats: true];
        let date: Retained<NSObject> =
            msg_send![class!(NSDate), dateWithTimeIntervalSinceNow: 0.45_f64];
        let _: () = msg_send![&*timer, setFireDate: &*date];
        let block = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
            hide_usage();
            event.as_ptr()
        });
        let mask =
            (1_usize << 1) | (1_usize << 3) | (1_usize << 25) | (1_usize << 10) | (1_usize << 22);
        let monitor: Option<Retained<NSObject>> = msg_send![class!(NSEvent),
            addLocalMonitorForEventsMatchingMask: mask, handler: &*block];
        STATE.with_borrow_mut(|s| {
            s.owner = Some(id);
            s.observer = Some(observer);
            s.timer = Some(timer);
            s.monitor = monitor;
        });
    }
}

fn usage_tick() {
    let info = STATE.with_borrow(|s| {
        s.owner
            .and_then(|id| s.closes.get(&id).map(|c| (c.button.clone(), c.row)))
    });
    let Some((button, row)) = info else {
        hide_usage();
        return;
    };
    // SAFETY: The button's parent and window are queried on the main thread.
    let Some(parent) = (unsafe { button.superview() }) else {
        hide_usage();
        return;
    };
    let Some(window) = parent.window() else {
        hide_usage();
        return;
    };
    // SAFETY: These selectors return the window's current key and pointer state.
    let (key, point): (bool, NSPoint) = unsafe {
        (
            msg_send![&*window, isKeyWindow],
            msg_send![&*window, mouseLocationOutsideOfEventStream],
        )
    };
    // SAFETY: NSEvent supplies screen coordinates for pointer travel into the child panel.
    let over_panel = STATE
        .with_borrow(|s| s.panel.clone())
        .is_some_and(|panel| unsafe {
            let mouse: NSPoint = msg_send![class!(NSEvent), mouseLocation];
            let visible: bool = msg_send![&*panel, isVisible];
            visible && contains(panel.frame(), mouse)
        });
    if !key
        || parent.isHiddenOrHasHiddenAncestor()
        || (!contains(row, parent.convertPoint_fromView(point, None)) && !over_panel)
    {
        hide_usage();
    } else {
        show_usage();
    }
}

fn usage_text(view: &NSView, text: &str, x: f64, y: f64, width: f64, bold: bool, right: bool) {
    let label = NSTextField::labelWithString(&NSString::from_str(text), mtm());
    label.setFrame(rect(x, y, width, 18.0));
    // SAFETY: These are NSTextField and NSCell's standard presentation setters.
    unsafe {
        let _: () = msg_send![&*label, setLineBreakMode: 4_isize]; // truncating tail
        let _: () = msg_send![&*label, setMaximumNumberOfLines: 1_isize];
        let _: () = msg_send![&*label, setAlignment: if right { 2_isize } else { 0_isize }];
        let font: Retained<NSFont> = msg_send![class!(NSFont),
            monospacedDigitSystemFontOfSize: 13.0_f64, weight: if bold { 0.3_f64 } else { 0.0_f64 }];
        let _: () = msg_send![&*label, setFont: &*font];
    }
    view.addSubview(&label);
}

fn usage_row(view: &NSView, y: f64, name: &str, sample: &crate::TabSample, bold: bool) {
    let memory = if sample.memory < 0 {
        "—".to_owned()
    } else {
        // SAFETY: NSByteCountFormatter returns an NSString for any byte count.
        let formatted: Retained<NSString> = unsafe {
            msg_send![class!(NSByteCountFormatter),
            stringFromByteCount: sample.memory, countStyle: 1_isize]
        };
        formatted.to_string()
    };
    let cpu = if sample.cpu >= 0.0 && sample.cpu.is_finite() {
        format!("{:.1}%", sample.cpu)
    } else {
        "—".to_owned()
    };
    usage_text(view, name, 14.0, y, 163.0, bold, false);
    usage_text(view, &memory, 180.0, y, 92.0, bold, true);
    usage_text(view, &cpu, 274.0, y, 72.0, bold, true);
}

fn show_usage() {
    let owner = STATE.with_borrow(|s| {
        s.owner.and_then(|id| {
            s.closes.get(&id).map(|c| {
                (
                    c.button.clone(),
                    c.row,
                    c.horizontal,
                    c.title.clone(),
                    c.panes.clone(),
                )
            })
        })
    });
    let Some((button, row, horizontal, title, panes)) = owner else {
        return;
    };
    // SAFETY: The button's parent and window are queried on the main thread.
    let Some(parent) = (unsafe { button.superview() }) else {
        return;
    };
    let Some(window) = parent.window() else {
        return;
    };
    let Some(panes) = panes.as_array() else {
        return;
    };
    let preview = panes.iter().find_map(|pane| {
        pane[2]
            .as_i64()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(|id| overview::image(id, crate::private_window()))
    });
    // SAFETY: The window and screen methods use AppKit's coordinate conventions.
    unsafe {
        let local: NSRect =
            msg_send![&*parent, convertRect: row, toView: std::ptr::null::<NSView>()];
        let anchor: NSRect = msg_send![&*window, convertRectToScreen: local];
        let screen: Option<Retained<NSObject>> = msg_send![&*window, screen];
        let Some(screen) = screen else { return };
        let visible: NSRect = msg_send![&*screen, visibleFrame];
        let sx = visible.origin.x + 6.0;
        let sy = visible.origin.y + 6.0;
        let sw = visible.size.width - 12.0;
        let sh = visible.size.height - 12.0;
        let preview_height = if preview.is_some() { 125.0 } else { 0.0 };
        let count = panes
            .len()
            .min((((sh - 128.0 - preview_height) / 24.0) as usize).max(1));
        let height = 120.0 + 24.0 * count as f64;
        let full_height = height + preview_height;
        let (mut x, mut y) = (anchor.origin.x, anchor.origin.y - full_height - 6.0);
        if !horizontal {
            x = anchor.origin.x + anchor.size.width + 8.0;
            if x + 360.0 > sx + sw {
                x = anchor.origin.x - 368.0;
            }
            y = anchor.origin.y + anchor.size.height - full_height;
        }
        let frame = rect(
            x.max(sx).min(sx + sw - 360.0),
            y.max(sy).min(sy + sh - full_height),
            360.0,
            full_height,
        );
        let old_panel = STATE.with_borrow(|s| s.panel.clone());
        let was_visible: bool = old_panel
            .as_ref()
            .is_some_and(|p| msg_send![&**p, isVisible]);
        let panel = old_panel.unwrap_or_else(|| {
            let alloc: Allocated<NSWindow> = msg_send![class!(NSPanel), alloc];
            let panel: Retained<NSWindow> = msg_send![alloc, initWithContentRect: frame,
                styleMask: (1_usize << 7), backing: 2_usize, defer: false];
            let _: () = msg_send![&*panel, setOpaque: false];
            let clear: Retained<NSColor> = msg_send![class!(NSColor), clearColor];
            let _: () = msg_send![&*panel, setBackgroundColor: &*clear];
            let _: () = msg_send![&*panel, setHasShadow: true];
            let _: () = msg_send![&*panel, setIgnoresMouseEvents: true];
            let _: () = msg_send![&*panel, setBecomesKeyOnlyIfNeeded: true];
            let _: () = msg_send![&*window, addChildWindow: &*panel, ordered: 1_isize];
            panel
        });
        let alloc: Allocated<NSView> = msg_send![class!(NSVisualEffectView), alloc];
        let card: Retained<NSView> =
            msg_send![alloc, initWithFrame: rect(0.0, 0.0, 360.0, full_height)];
        let _: () = msg_send![&*card, setMaterial: 6_isize];
        let _: () = msg_send![&*card, setWantsLayer: true];
        let layer: Option<Retained<NSObject>> = msg_send![&*card, layer];
        if let Some(layer) = layer {
            let _: () = msg_send![&*layer, setCornerRadius: 13.0_f64];
            let _: () = msg_send![&*layer, setMasksToBounds: true];
        }
        if let Some(preview) = preview.as_deref() {
            card.addSubview(&overview::preview_view(
                preview,
                rect(14.0, height + 5.0, 332.0, 112.0),
            ));
        }
        usage_text(&card, &title, 14.0, height - 30.0, 332.0, true, false);
        usage_text(&card, "Pane", 14.0, height - 56.0, 163.0, false, false);
        usage_text(&card, "Memory", 180.0, height - 56.0, 92.0, false, true);
        usage_text(&card, "CPU", 274.0, height - 56.0, 72.0, false, true);
        let mut total = crate::TabSample {
            memory: 0,
            cpu: 0.0,
        };
        let (mut memories, mut cpus, mut sampling) = (0, 0, false);
        for (i, pane) in panes.iter().enumerate() {
            let sample = if pane[3].as_bool().unwrap_or(false) {
                terminal_sample(pane[0].as_i64().unwrap_or_default())
            } else if let Some(browser) = pane[2].as_i64() {
                let sample = crate::roam_tab_sample(browser as i32);
                sampling |= sample.memory < 0;
                sample
            } else {
                crate::TabSample {
                    memory: -1,
                    cpu: -1.0,
                }
            };
            if sample.memory >= 0 {
                total.memory = total.memory.saturating_add(sample.memory);
                memories += 1;
            }
            if sample.cpu >= 0.0 && sample.cpu.is_finite() {
                total.cpu += sample.cpu;
                cpus += 1;
            }
            if i < count {
                usage_row(
                    &card,
                    height - 80.0 - i as f64 * 24.0,
                    pane[1].as_str().unwrap_or_default(),
                    &sample,
                    false,
                );
            }
        }
        if memories == 0 {
            total.memory = -1;
        }
        if cpus == 0 {
            total.cpu = -1.0;
        }
        let alloc: Allocated<NSView> = msg_send![class!(NSBox), alloc];
        let line: Retained<NSView> = msg_send![alloc, initWithFrame: rect(14.0, 55.0, 332.0, 1.0)];
        let _: () = msg_send![&*line, setBoxType: 2_isize]; // separator
        card.addSubview(&line);
        let name = if sampling && !was_visible {
            "Measuring…"
        } else if memories == panes.len() && cpus == panes.len() {
            "Tab estimate"
        } else {
            "Partial estimate"
        };
        usage_row(&card, 31.0, name, &total, true);
        let footer = if panes.len() > count {
            format!("Showing {count} of {} panes", panes.len())
        } else {
            "Main tasks and terminal foreground processes".to_owned()
        };
        usage_text(&card, &footer, 14.0, 8.0, 332.0, false, false);
        let _: () = msg_send![&*panel, setFrame: frame, display: false];
        let _: () = msg_send![&*panel, setContentView: &*card];
        let _: () = msg_send![&*panel, orderFront: std::ptr::null::<NSObject>()];
        STATE.with_borrow_mut(|s| s.panel = Some(panel));
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_check_tab_close() -> bool {
    macro_rules! fail {
        ($($arg:tt)*) => {{
            eprintln!("Tab close check failed: {}", format_args!($($arg)*));
            return false;
        }};
    }
    if !super::toolbar::check_crowded_strip() {
        fail!("crowded strip");
    }
    if !super::toolbar::check_location_action() {
        fail!("location action");
    }
    let shell = root();
    // SAFETY: Layout is requested on the main-thread workspace view.
    unsafe {
        let _: () = msg_send![&*shell, layoutSubtreeIfNeeded];
    }
    let entries = STATE.with_borrow(|s| {
        s.closes
            .iter()
            .map(|(&id, c)| {
                (
                    id,
                    c.button.clone(),
                    c.row,
                    c.selected,
                    c.horizontal,
                    c.panes.clone(),
                )
            })
            .collect::<Vec<_>>()
    });
    if entries.len() != 2 || entries.iter().filter(|e| e.3).count() != 1 {
        fail!(
            "{} close controls, {} selected",
            entries.len(),
            entries.iter().filter(|e| e.3).count()
        );
    }
    for (id, button, row, selected, horizontal, panes) in entries {
        set_row_hover(id, false);
        if button.isHiddenOrHasHiddenAncestor() != (horizontal || !selected) {
            fail!("visibility for {id}, horizontal={horizontal}, selected={selected}");
        }
        if horizontal && (button.frame().origin.x - row.origin.x - 4.0).abs() > 0.01 {
            fail!("horizontal position for {id}");
        }
        if !panes.as_array().is_some_and(|p| !p.is_empty()) {
            fail!("missing pane usage for {id}");
        }
        // Exercise the same reveal path used by the mouse-down event monitor.
        set_row_hover(id, true);
        let timer_valid = STATE.with_borrow(|s| {
            s.owner == Some(id)
                && s.timer.as_ref().is_some_and(|t|
            // SAFETY: The stored object is an NSTimer.
            unsafe { msg_send![&**t, isValid] })
        });
        if !timer_valid {
            fail!("timer not valid for {id}");
        }
        show_usage();
        let panel_ok = STATE.with_borrow(|s| {
            s.panel.as_ref().is_some_and(|panel| {
                // SAFETY: The panel is an NSPanel owned by the active tab window.
                unsafe {
                    let visible: bool = msg_send![&**panel, isVisible];
                    let ignores: bool = msg_send![&**panel, ignoresMouseEvents];
                    let parent: Option<Retained<NSWindow>> = msg_send![&**panel, parentWindow];
                    visible
                        && ignores
                        && parent.as_ref().is_some_and(|w| {
                            button
                                .window()
                                .as_ref()
                                .is_some_and(|bw| std::ptr::eq(&**w, &**bw))
                        })
                }
            })
        });
        if !panel_ok {
            fail!("usage panel for {id}");
        }
        // SAFETY: The shell and button belong to the same view hierarchy.
        let hit_ok = unsafe {
            let outer = shell.superview();
            let p = button.convertPoint_toView(NSPoint::new(11.0, 11.0), outer.as_deref());
            let hit: Option<Retained<NSView>> = msg_send![&*shell, hitTest: p];
            let button_view: &NSView = &button;
            hit.as_ref()
                .is_some_and(|v| std::ptr::eq(&**v, button_view))
        };
        if !hit_ok {
            fail!("hit test for {id}");
        }
        if !super::probes::check_action(&button, 98, id as i32) {
            fail!("click action for {id}");
        }
        set_row_hover(id, false);
        if STATE.with_borrow(|s| s.panel.is_some() || s.timer.is_some()) {
            fail!("usage remained visible for {id}");
        }
    }
    true
}
