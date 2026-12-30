use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;

mod items;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{ClassType, DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSBezierPath, NSButton, NSCellImagePosition, NSColor, NSCursor,
    NSImage, NSImageScaling, NSSegmentedControl, NSView,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use serde_json::Value;

use super::{dark_ui, emit, font, mtm, root};

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w.max(0.0), h.max(0.0)))
}

fn string(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

fn symbol(name: &str) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(&string(name), None)
}

// A retained target lets AppKit use its normal button and accessibility actions.
define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct ToolbarTarget;
    unsafe impl NSObjectProtocol for ToolbarTarget {}
    impl ToolbarTarget {
        #[unsafe(method(toolbarAction:))]
        fn toolbar_action(&self, sender: &AnyObject) {
            items::action(sender);
        }

        #[unsafe(method(groupAction:))]
        fn group_action(&self, sender: &AnyObject) {
            items::group_action(sender);
        }

        #[unsafe(method(navigateHistory:))]
        fn navigate_history(&self, sender: &NSSegmentedControl) {
            match sender.selectedSegment() {
                0 => emit(2, 0.0, 0.0),
                1 => emit(3, 0.0, 0.0),
                _ => {}
            }
        }

        #[unsafe(method(closeTab:))]
        fn close_tab(&self, sender: &NSButton) {
            emit(98, sender.tag() as f32, 0.0);
        }

        #[unsafe(method(selectTab:))]
        fn select_tab(&self, sender: &AnyObject) {
            // SAFETY: the target is installed only on the segmented control.
            let index: isize = unsafe { msg_send![sender, selectedSegment] };
            UI.with(|ui| {
                let ui = ui.borrow();
                if let Some(tab) = ui.tabs.get(index as usize) {
                    emit(if num(tab, 7) > 0.0 { 99 } else { 96 }, num(tab, 0) as f32, 0.0);
                }
            });
        }
    }
);

impl ToolbarTarget {
    fn new() -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(());
        // SAFETY: NSObject's init takes the allocated instance and returns it.
        unsafe { msg_send![super(this), init] }
    }
}

fn num(v: &Value, i: usize) -> f64 {
    v.get(i).and_then(Value::as_f64).unwrap_or_default()
}

fn txt(v: &Value, i: usize) -> &str {
    v.get(i).and_then(Value::as_str).unwrap_or_default()
}

fn flag(v: &Value, k: &str) -> bool {
    v[k].as_bool().unwrap_or_default()
}

fn number(v: &Value, k: &str) -> f64 {
    v[k].as_f64().unwrap_or_default()
}

fn list(v: &Value, k: &str) -> Vec<Value> {
    v[k].as_array().cloned().unwrap_or_default()
}

fn label(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_owned()
}

#[derive(Default)]
struct Ui {
    target: Option<Retained<ToolbarTarget>>,
    bar: Option<Retained<NSView>>,
    row: Option<Retained<NSView>>,
    strip: Option<Retained<Tabs>>,
    restore: Option<Retained<NSView>>,
    restore_button: Option<Retained<NSButton>>,
    settings: Option<Value>,
    pane: i64,
    tabs: Vec<Value>,
    model: Option<Value>,
    bytes: Vec<u8>,
    current: bool,
}

thread_local! {
    static UI: RefCell<Ui> = RefCell::new(Ui::default());
}

pub(super) fn invalidate() {
    UI.with(|ui| ui.borrow_mut().current = false);
}

fn view(frame: NSRect) -> Retained<NSView> {
    NSView::initWithFrame(NSView::alloc(mtm()), frame)
}

fn set_target(button: &NSButton, target: &ToolbarTarget, action: Sel) {
    // SAFETY: the retained target implements the supplied selector.
    unsafe {
        button.setTarget(Some(target));
        button.setAction(Some(action));
    }
}

fn button(frame: NSRect, target: &ToolbarTarget, code: usize) -> Retained<NSButton> {
    let b = hover_button(frame);
    b.setBordered(false);
    b.setTitle(&string(""));
    b.setTag(code as isize);
    b.setImagePosition(NSCellImagePosition::ImageOnly);
    b.setImageScaling(NSImageScaling::ScaleProportionallyDown);
    set_target(&b, target, sel!(toolbarAction:));
    b
}

fn set_accessibility(view: &NSView, title: &str) {
    // SAFETY: NSView conforms to NSAccessibility and accepts an NSString label.
    unsafe {
        let _: () = msg_send![view, setAccessibilityLabel: &*string(title)];
    }
}

fn attach(parent: &NSView, child: &NSView) {
    // SAFETY: the retained child keeps its superview alive during this check.
    if unsafe { child.superview() }
        .as_deref()
        .is_none_or(|v| !std::ptr::eq(v, parent))
    {
        parent.addSubview(child);
    }
}

// Keep the geometry regression test for the legacy layout.
#[cfg(test)]
fn address_frame(left: f64, right: f64, width: f64, rail: f64, right_sidebar: bool) -> (f64, f64) {
    let page = width - rail;
    let field = (page * 0.56)
        .round()
        .clamp(360.0, 720.0)
        .min((right - left).max(0.0));
    let center = page / 2.0 + if right_sidebar { 0.0 } else { rail };
    let x = (center - field / 2.0).round().min(right - field).max(left);
    (x, field)
}

#[derive(Default)]
struct HoverIvars {
    inside: Cell<bool>,
    pressed: Cell<bool>,
}

define_class!(
    #[unsafe(super = NSButton)]
    #[thread_kind = MainThreadOnly]
    #[ivars = HoverIvars]
    struct HoverButton;

    unsafe impl NSObjectProtocol for HoverButton {}

    impl HoverButton {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: &AnyObject) -> bool {
            matches!(self.tag(), 1 | 2 | 3 | 4 | 67)
        }

        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            if self.tag() == 1 {
                self.addCursorRect_cursor(self.bounds(), &NSCursor::IBeamCursor());
            } else {
                // SAFETY: Forward cursor reset to NSButton for ordinary controls.
                unsafe { let _: () = msg_send![super(self), resetCursorRects]; }
            }
        }

        #[unsafe(method(highlight:))]
        fn highlight_button(&self, pressed: bool) {
            self.ivars().pressed.set(pressed);
            // SAFETY: NSButton implements highlight: with a Boolean argument.
            unsafe { let _: () = msg_send![super(self), highlight: pressed]; }
        }

        #[unsafe(method(setRoamHover:))]
        fn set_roam_hover(&self, value: bool) {
            self.ivars().inside.set(value);
            self.setNeedsDisplayInRect(self.bounds());
        }

        #[unsafe(method(roamHover))]
        fn roam_hover(&self) -> bool { self.ivars().inside.get() }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &AnyObject) {
            self.ivars().inside.set(true);
            self.setNeedsDisplayInRect(self.bounds());
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &AnyObject) {
            self.ivars().inside.set(false);
            self.setNeedsDisplayInRect(self.bounds());
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, dirty: NSRect) {
            if self.isEnabled() && (self.ivars().inside.get() || self.ivars().pressed.get()) {
                let b = self.bounds();
                let diameter = 29.0_f64.min(b.size.width - 2.0).max(0.0);
                let alpha = if dark_ui() { 0.11 } else { 0.055 };
                let color = NSColor::labelColor().colorWithAlphaComponent(
                    if self.ivars().pressed.get() { alpha * 2.0 } else { alpha }
                );
                color.setFill();
                NSBezierPath::bezierPathWithOvalInRect(rect(
                    b.origin.x + (b.size.width - diameter) / 2.0,
                    b.origin.y + (b.size.height - diameter) / 2.0,
                    diameter, diameter,
                )).fill();
            }
            // SAFETY: forward the same draw request to NSButton.
            unsafe { let _: () = msg_send![super(self), drawRect: dirty]; }
        }
    }
);

fn hover_button(frame: NSRect) -> Retained<NSButton> {
    let allocated = HoverButton::alloc(mtm()).set_ivars(HoverIvars::default());
    // SAFETY: NSButton's designated view initializer accepts a frame.
    let b: Retained<HoverButton> = unsafe { msg_send![super(allocated), initWithFrame: frame] };
    if let Some(cls) = objc2::runtime::AnyClass::get(c"NSTrackingArea") {
        // SAFETY: NSTrackingArea uses the standard rect/options/owner initializer.
        // The view retains the area and is its owner. Options request enter/exit
        // notifications while the window is key.
        let area: Retained<AnyObject> = unsafe {
            let a: objc2::rc::Allocated<AnyObject> = msg_send![cls, alloc];
            msg_send![a, initWithRect: b.bounds(), options: 0x21usize, owner: &*b, userInfo: std::ptr::null::<AnyObject>()]
        };
        // SAFETY: area is an NSTrackingArea.
        unsafe {
            let _: () = msg_send![&*b, addTrackingArea: &*area];
        }
    }
    b.into_super()
}

mod tabs;
use tabs::Tabs;

pub(super) fn model() -> Option<Value> {
    UI.with_borrow(|ui| ui.model.clone())
}

pub(super) fn active_pane() -> i32 {
    UI.with_borrow(|ui| ui.pane as i32)
}

pub(super) fn pane_zoom() -> bool {
    model().is_some_and(|m| flag(&m, "zoom"))
}

pub(super) fn tool_button(code: usize) -> Option<Retained<NSButton>> {
    items::button_for(code)
}

pub(super) fn location() -> Option<Retained<NSButton>> {
    items::button_for(65)
}

pub(super) fn restore_button() -> Option<Retained<NSButton>> {
    UI.with_borrow(|ui| ui.restore_button.clone())
}

fn restore_control(ui: &mut Ui, parent: &NSView, m: &Value) {
    let zoom = flag(m, "zoom");
    if zoom && ui.restore.is_none() {
        let group: Retained<NSView> =
            if let Some(cls) = objc2::runtime::AnyClass::get(c"NSGlassEffectView") {
                // SAFETY: the class is an NSView subclass on supported macOS versions.
                unsafe { msg_send![cls, new] }
            } else {
                view(rect(0.0, 0.0, 36.0, 36.0))
            };
        let content = view(rect(0.0, 0.0, 36.0, 36.0));
        if objc2::runtime::AnyClass::get(c"NSGlassEffectView")
            .is_some_and(|c| group.isKindOfClass(c))
        {
            // SAFETY: the receiver is an NSGlassEffectView.
            unsafe {
                let _: () = msg_send![&*group, setCornerRadius: 18.0_f64];
                let _: () = msg_send![&*group, setContentView: &*content];
            }
        } else {
            group.addSubview(&content);
        }
        group.setWantsLayer(true);
        if let Some(layer) = group.layer() {
            layer.setZPosition(15.0);
        }
        parent.addSubview(&group);
        let b = button(rect(0.0, 0.0, 36.0, 36.0), ui.target.as_ref().unwrap(), 16);
        b.setImage(symbol("arrow.down.right.and.arrow.up.left").as_deref());
        set_accessibility(&b, "Unzoom Pane (floating control)");
        b.setToolTip(Some(&string("Unzoom Pane (floating control)")));
        content.addSubview(&b);
        ui.restore = Some(group);
        ui.restore_button = Some(b);
    }
    if let Some(group) = &ui.restore {
        if zoom {
            let top = number(m, "paneTop") + 12.0;
            let y = if parent.isFlipped() {
                top
            } else {
                parent.bounds().size.height - top - 36.0
            };
            group.setFrame(rect(number(m, "paneRight") - 48.0, y, 36.0, 36.0));
            group.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewMinXMargin
                    | if parent.isFlipped() {
                        NSAutoresizingMaskOptions::ViewMaxYMargin
                    } else {
                        NSAutoresizingMaskOptions::ViewMinYMargin
                    },
            );
        }
        group.setHidden(!zoom);
    }
}

fn initialize(ui: &mut Ui, parent: &NSView) {
    if ui.bar.is_some() {
        return;
    }
    let bounds = parent.bounds();
    let y = if parent.isFlipped() {
        0.0
    } else {
        bounds.size.height - 52.0
    };
    let bar = view(rect(0.0, y, bounds.size.width, 52.0));
    let mask = NSAutoresizingMaskOptions::ViewWidthSizable
        | if parent.isFlipped() {
            NSAutoresizingMaskOptions::ViewMaxYMargin
        } else {
            NSAutoresizingMaskOptions::ViewMinYMargin
        };
    bar.setAutoresizingMask(mask);
    bar.setWantsLayer(true);
    // The titlebar is hosted by NSToolbar. Keep the 52-point geometry for the tab row.
    let row = view(rect(0.0, 0.0, 0.0, 0.0));
    row.setAutoresizingMask(mask);
    row.setWantsLayer(true);
    if let Some(layer) = row.layer() {
        layer.setZPosition(19.0);
    }
    parent.addSubview(&row);
    let target = ToolbarTarget::new();
    let strip = Tabs::new(rect(0.0, 0.0, 0.0, 0.0), &target);
    strip.setAutoresizingMask(if bar.isFlipped() {
        NSAutoresizingMaskOptions::ViewMaxYMargin
    } else {
        NSAutoresizingMaskOptions::ViewMinYMargin
    });
    ui.target = Some(target);
    ui.bar = Some(bar);
    ui.row = Some(row);
    ui.strip = Some(strip);
}

fn update_tabs(ui: &mut Ui, parent: &NSView, m: &Value) {
    let tabs = list(m, "tabs");
    let horizontal = !tabs.is_empty();
    let row = ui.row.as_ref().unwrap().clone();
    let strip = ui.strip.as_ref().unwrap().clone();
    row.setHidden(!horizontal);
    strip.setHidden(!horizontal);
    let rows = if horizontal {
        tabs.clone()
    } else {
        list(m, "rail")
    };
    let ids: BTreeSet<i64> = rows
        .iter()
        .filter(|t| !horizontal || num(t, 7) == 0.0)
        .filter_map(|t| t[0].as_i64())
        .collect();
    super::widgets::retain_closes(&ids);
    ui.tabs.clone_from(&tabs);
    if !horizontal {
        for tab in rows {
            let h = num(&tab, 6);
            let y = if parent.isFlipped() {
                num(&tab, 4)
            } else {
                parent.bounds().size.height - num(&tab, 4) - h
            };
            super::widgets::place_close(
                parent,
                rect(num(&tab, 3), y, num(&tab, 5), h),
                &tab,
                &m["usage"],
            );
        }
        return;
    }
    let top = ui.bar.as_ref().unwrap().bounds().size.height;
    let height = (number(m, "chromeHeight") - top).max(0.0);
    let y = if parent.isFlipped() {
        top
    } else {
        parent.bounds().size.height - top - height
    };
    let w = number(m, "width");
    row.setFrame(rect(0.0, y, w, height));
    attach(&row, &strip);
    strip.setFrame(rect(8.0, (height - 32.0) / 2.0, w - 16.0, 32.0));
    strip.set_items(tabs, &m["usage"]);
}

fn apply(bytes: &[u8]) {
    let Ok(m) = serde_json::from_slice::<Value>(bytes) else {
        return;
    };
    let settings = super::settings::snapshot();
    let unchanged = UI.with_borrow(|ui| {
        ui.current && ui.bytes == bytes && ui.settings.as_ref() == Some(&settings)
    });
    if unchanged {
        super::find::position_find();
        return;
    }
    let parent = root();
    let pane = number(&m, "paneID") as i64;
    let zoom = flag(&m, "zoom");
    let browser = flag(&m, "browser");
    let (zoom_changed, pane_changed, bindings_changed) = UI.with_borrow(|ui| {
        (
            ui.model
                .as_ref()
                .is_some_and(|old| flag(old, "zoom") != zoom),
            ui.pane != pane,
            ui.settings.as_ref() != Some(&settings),
        )
    });
    super::surfaces::set_state(zoom, flag(&m, "multiple"), flag(&m, "canDetach"));
    super::menus::sync_browser_menus(&m, bindings_changed);
    if pane_changed || !browser {
        super::widgets::close_extension();
    }
    if super::find::pane().is_some_and(|p| i64::from(p) != pane || !browser) {
        super::find::dismiss_find();
    }
    UI.with_borrow_mut(|ui| {
        initialize(ui, &parent);
        ui.model = Some(m.clone());
        ui.bytes = bytes.to_vec();
        ui.settings = Some(settings);
        ui.current = true;
        restore_control(ui, &parent, &m);
        items::install(ui.target.as_ref().unwrap(), &m);
        items::update(&m);
        update_tabs(ui, &parent, &m);
        ui.pane = pane;
    });
    if zoom_changed {
        super::terminal::layout_all_finds();
    }
    super::address::relayout();
    super::find::position_find();
}

pub(super) fn refresh_toolbar() {
    let bytes = UI.with_borrow_mut(|ui| {
        ui.current = false;
        ui.bytes.clone()
    });
    if !bytes.is_empty() {
        apply(&bytes);
    }
}

#[unsafe(no_mangle)]
pub(super) extern "C" fn roam_toolbar_current() -> bool {
    let settings = super::settings::snapshot();
    let current = UI.with_borrow(|ui| ui.current && ui.settings.as_ref() == Some(&settings));
    if current {
        super::find::position_find();
    }
    current
}

/// The supplied bytes must point to a readable JSON model for this call.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn roam_toolbar(bytes: *const u8, n: usize) {
    if bytes.is_null() || n == 0 {
        return;
    }
    // SAFETY: the caller supplies n readable bytes for the duration of this call.
    let bytes = unsafe { std::slice::from_raw_parts(bytes, n) };
    apply(bytes);
}

fn equal_color(a: Option<Retained<NSColor>>, b: Option<Retained<NSColor>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.isEqual(Some(&b)),
        _ => false,
    }
}

pub(super) fn check_hover() -> bool {
    let Some(button) = tool_button(61) else {
        return false;
    };
    if !button.isKindOfClass(HoverButton::class()) || button.trackingAreas().count() == 0 {
        return false;
    }
    // SAFETY: The class check above establishes the custom hover methods.
    let saved: bool = unsafe { msg_send![&*button, roamHover] };
    let paint = |inside: bool| {
        // SAFETY: This is a HoverButton and the method changes only its hover state.
        unsafe {
            let _: () = msg_send![&*button, setRoamHover: inside];
        }
        let bounds = button.bounds();
        let image = button.bitmapImageRepForCachingDisplayInRect(bounds)?;
        button.cacheDisplayInRect_toBitmapImageRep(bounds, &image);
        Some(image)
    };
    let idle = paint(false);
    let hover = paint(true);
    // SAFETY: Restore the button's previous hover state.
    unsafe {
        let _: () = msg_send![&*button, setRoamHover: saved];
    }
    let (Some(idle), Some(hover)) = (idle, hover) else {
        return false;
    };
    let x = hover.pixelsWide() / 2;
    let y = hover.pixelsHigh() / 6;
    !equal_color(idle.colorAtX_y(x, y), hover.colorAtX_y(x, y))
        && equal_color(idle.colorAtX_y(1, 1), hover.colorAtX_y(1, 1))
}

pub(super) fn check_location_action() -> bool {
    super::address::check_location_action() && items::check_navigation()
}

pub(super) fn check_crowded_strip() -> bool {
    let strip = UI.with_borrow(|ui| ui.strip.clone());
    strip.is_some_and(|strip| strip.isHidden() || strip.check())
}

#[cfg(test)]
mod tests {
    use super::address_frame;

    #[test]
    fn address_centers_on_the_page_and_respects_both_control_groups() {
        for (rail, right_sidebar, center) in
            [(0., false, 720.), (240., false, 840.), (240., true, 600.)]
        {
            let (x, w) = address_frame(228., 1234., 1440., rail, right_sidebar);
            assert_eq!(x + w / 2., center);
        }
        assert_eq!(address_frame(228., 370., 540., 0., false), (228., 142.));
        assert_eq!(address_frame(384., 850., 1100., 240., false), (384., 466.));
        assert_eq!(address_frame(228., 2240., 2500., 0., false), (890., 720.));
    }
}
