use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, Sel};
use objc2::{ClassType, DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSBezelStyle, NSBezierPath, NSButton, NSCellImagePosition, NSColor,
    NSControlBorderShape, NSControlSize, NSCursor, NSEvent, NSGlassEffectView, NSImage,
    NSImageScaling, NSImageSymbolConfiguration, NSSegmentDistribution, NSSegmentStyle,
    NSSegmentSwitchTracking, NSSegmentedControl, NSTextField, NSView,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use serde_json::Value;

use super::{accent, dark_ui, duration, emit, font, mtm, root};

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
        fn toolbar_action(&self, sender: &NSButton) {
            emit(sender.tag() as i32, 0.0, 0.0);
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
    groups: BTreeMap<usize, Retained<NSGlassEffectView>>,
    history: Option<Retained<NSSegmentedControl>>,
    tools: BTreeMap<usize, Retained<NSButton>>,
    tool_specs: BTreeMap<usize, (String, String)>,
    strip: Option<Retained<Tabs>>,
    private_label: Option<Retained<NSTextField>>,
    location: Option<Retained<NSButton>>,
    restore: Option<Retained<NSView>>,
    restore_button: Option<Retained<NSButton>>,
    settings: Option<Value>,
    progress: Option<Retained<objc2_quartz_core::CALayer>>,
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

fn capsule(ui: &mut Ui, tag: usize, x: f64, width: f64) -> Retained<NSView> {
    let bar = ui.bar.as_ref().unwrap();
    let group = ui.groups.entry(tag).or_insert_with(|| {
        let glass = NSGlassEffectView::initWithFrame(NSGlassEffectView::alloc(mtm()), NSRect::ZERO);
        glass.setCornerRadius(18.0);
        glass.setContentView(Some(&view(NSRect::ZERO)));
        bar.addSubview(&glass);
        glass
    });
    group.setHidden(width <= 0.0);
    group.setFrame(rect(x, 8.0, width, 36.0));
    let content = group.contentView().expect("installed glass content");
    content.setFrame(group.bounds());
    content
}

fn history_control(ui: &mut Ui, model: &Value, x: f64) {
    let bar = ui.bar.as_ref().unwrap();
    let target = ui.target.as_ref().unwrap();
    let control = ui.history.get_or_insert_with(|| {
        let control =
            NSSegmentedControl::initWithFrame(NSSegmentedControl::alloc(mtm()), NSRect::ZERO);
        control.setControlSize(NSControlSize::Large);
        control.setBorderShape(NSControlBorderShape::Capsule);
        control.setTrackingMode(NSSegmentSwitchTracking::Momentary);
        control.setSegmentDistribution(NSSegmentDistribution::FillEqually);
        control.setSegmentCount(2);
        for (index, name, title) in [(0, "chevron.left", "Back"), (1, "chevron.right", "Forward")] {
            let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &string(name),
                Some(&string(title)),
            );
            control.setImage_forSegment(image.as_deref(), index);
            control.setToolTip_forSegment(Some(&string(title)), index);
        }
        // SAFETY: Ui retains the target implementing navigateHistory: for the control's lifetime.
        unsafe {
            control.setTarget(Some(target));
            control.setAction(Some(sel!(navigateHistory:)));
        }
        bar.addSubview(&control);
        control
    });
    control.setHidden(!flag(model, "browser"));
    control.setFrame(rect(x, 8.0, 80.0, 36.0));
    control.setEnabled_forSegment(flag(model, "back"), 0);
    control.setEnabled_forSegment(flag(model, "forward"), 1);
}

fn glass_button(ui: &mut Ui, code: usize, icon: &str, title: &str, x: f64) {
    let bar = ui.bar.as_ref().unwrap();
    let target = ui.target.as_ref().unwrap();
    let b = ui.tools.entry(code).or_insert_with(|| {
        let b = NSButton::initWithFrame(NSButton::alloc(mtm()), NSRect::ZERO);
        b.setTag(code as isize);
        b.setTitle(&string(""));
        b.setBezelStyle(NSBezelStyle::Glass);
        b.setControlSize(NSControlSize::Large);
        b.setBorderShape(NSControlBorderShape::Capsule);
        b.setImagePosition(NSCellImagePosition::ImageOnly);
        set_target(&b, target, sel!(toolbarAction:));
        set_accessibility(&b, title);
        bar.addSubview(&b);
        b
    });
    b.setImage(symbol(icon).as_deref());
    let tip = super::settings::browser_shortcut(code as i32)
        .map_or_else(|| title.to_owned(), |key| format!("{title}  {key}"));
    b.setToolTip(Some(&string(&tip)));
    b.setFrame(rect(x, 8.0, 36.0, 36.0));
    b.setHidden(false);
}

// Center on the page, then constrain the field between the actual control groups.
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

fn tool(ui: &mut Ui, group: &NSView, code: usize, icon: &str, title: &str, x: f64, enabled: bool) {
    let target = ui.target.as_ref().unwrap();
    let b = ui
        .tools
        .entry(code)
        .or_insert_with(|| button(rect(0.0, 0.0, 32.0, 32.0), target, code));
    attach(group, b);
    let spec = (icon.to_owned(), title.to_owned());
    if ui.tool_specs.get(&code) != Some(&spec) {
        b.setImage(symbol(icon).as_deref());
        b.setSymbolConfiguration(Some(
            &NSImageSymbolConfiguration::configurationWithPointSize_weight(15.0, 0.0),
        ));
        set_accessibility(b, title);
        ui.tool_specs.insert(code, spec);
    }
    b.setEnabled(enabled);
    b.setHidden(false);
    b.setFrame(rect(x, 2.0, 32.0, 32.0));
    let tip = super::settings::browser_shortcut(code as i32)
        .map_or_else(|| title.to_owned(), |key| format!("{title}  {key}"));
    b.setToolTip(Some(&string(&tip)));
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

#[derive(Default)]
struct TabsIvars {
    items: RefCell<Vec<Value>>,
    frames: RefCell<Vec<NSRect>>,
}

define_class!(
    // SAFETY: NSSegmentedControl supports subclassing and the ivars stay on the main thread.
    #[unsafe(super(NSSegmentedControl))]
    #[thread_kind = MainThreadOnly]
    #[ivars = TabsIvars]
    struct Tabs;

    impl Tabs {
        #[unsafe(method(drawRect:))]
        fn draw_tabs(&self, dirty: NSRect) {
            self.draw_tracks(dirty);
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_click(&self, event: &NSEvent) {
            let p = self.convertPoint_fromView(event.locationInWindow(), None);
            let frames = self.ivars().frames.borrow();
            let items = self.ivars().items.borrow();
            for (i, frame) in frames.iter().enumerate() {
                if p.x >= frame.origin.x && p.x < frame.origin.x + frame.size.width {
                    if let Some(item) = items.get(i) {
                        emit(if num(item, 7) > 0.0 { 109 } else { 97 }, num(item, 0) as f32, 0.0);
                    }
                    break;
                }
            }
        }
    }
);

fn color(r: f64, g: f64, b: f64, a: f64) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a)
}

fn rounded(r: NSRect, radius: f64) -> Retained<NSBezierPath> {
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, radius, radius)
}

fn text_attrs(
    weight: f64,
    color: &NSColor,
) -> Retained<objc2_foundation::NSDictionary<NSString, AnyObject>> {
    use objc2_app_kit::{
        NSFontAttributeName, NSForegroundColorAttributeName, NSParagraphStyleAttributeName,
    };
    // SAFETY: These are AppKit's standard text attribute keys and values.
    unsafe {
        let paragraph: Retained<AnyObject> = msg_send![objc2::class!(NSMutableParagraphStyle), new];
        let _: () = msg_send![&*paragraph, setLineBreakMode: 4isize];
        let f = font(13.0, weight);
        let keys = [
            NSFontAttributeName,
            NSForegroundColorAttributeName,
            NSParagraphStyleAttributeName,
        ];
        let values: [&AnyObject; 3] = [&f, color, &paragraph];
        objc2_foundation::NSDictionary::from_slices(&keys, &values)
    }
}

fn text_width(s: &str, attrs: &objc2_foundation::NSDictionary<NSString, AnyObject>) -> f64 {
    // SAFETY: attrs contains valid AppKit text attributes.
    unsafe {
        let size: NSSize = msg_send![&*string(s), sizeWithAttributes: attrs];
        size.width.ceil()
    }
}

fn draw_text(s: &str, frame: NSRect, attrs: &objc2_foundation::NSDictionary<NSString, AnyObject>) {
    if frame.size.width <= 0.0 {
        return;
    }
    // SAFETY: AppKit's NSString drawing category accepts this attributes dictionary.
    unsafe {
        let _: () = msg_send![&*string(s), drawInRect: frame, withAttributes: attrs];
    }
}

impl Tabs {
    fn new(frame: NSRect, target: &ToolbarTarget) -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(TabsIvars::default());
        // SAFETY: NSSegmentedControl initializes the allocated subclass with a frame.
        let tabs: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        tabs.setTrackingMode(NSSegmentSwitchTracking::SelectOne);
        tabs.setSegmentDistribution(NSSegmentDistribution::Fill);
        tabs.setSegmentStyle(NSSegmentStyle::Separated);
        // SAFETY: ToolbarTarget implements selectTab: and is retained by Ui.
        unsafe {
            tabs.setTarget(Some(target));
            tabs.setAction(Some(sel!(selectTab:)));
        }
        tabs
    }

    fn set_items(&self, items: Vec<Value>) {
        self.setSegmentCount(items.len() as isize);
        *self.ivars().items.borrow_mut() = items;
        self.size_topics();
    }

    fn size_topics(&self) {
        let items = self.ivars().items.borrow();
        let width = self.bounds().size.width;
        let count = items.len();
        if count == 0 {
            self.ivars().frames.borrow_mut().clear();
            return;
        }
        let attrs = text_attrs(0.3, &NSColor::labelColor());
        let average = width / count as f64;
        let sizes: Vec<f64> = items
            .iter()
            .map(|item| {
                if num(item, 7) > 0.0 {
                    (text_width(txt(item, 1), &attrs) + 60.0).min(202.0)
                } else {
                    0.0
                }
            })
            .collect();
        let headers = sizes.iter().filter(|&&s| s > 0.0).count();
        let desired: f64 = sizes.iter().sum();
        let room = (width - (count - headers) as f64 * 84.0_f64.min(average)).max(0.0);
        let scale = if headers > 0 {
            (room / desired).min(1.0)
        } else {
            1.0
        };
        let regular = if headers < count {
            (width - desired * scale) / (count - headers) as f64
        } else {
            0.0
        };
        let mut edge: f64 = 0.0;
        let mut frames = Vec::with_capacity(count);
        for (i, size) in sizes.iter().enumerate() {
            let left = edge.round();
            edge += if headers == count {
                average
            } else if *size > 0.0 {
                size * scale
            } else {
                regular
            };
            let r = rect(left, 0.0, edge.round() - left, self.bounds().size.height);
            self.setWidth_forSegment(r.size.width, i as isize);
            frames.push(r);
        }
        *self.ivars().frames.borrow_mut() = frames;
    }

    fn tab_rect(&self, i: usize) -> NSRect {
        self.ivars()
            .frames
            .borrow()
            .get(i)
            .copied()
            .unwrap_or_default()
    }

    fn draw_tracks(&self, dirty: NSRect) {
        let items = self.ivars().items.borrow();
        let frames = self.ivars().frames.borrow();
        if items.len() != frames.len() {
            return;
        }
        let dark = dark_ui();
        let track = if dark {
            color(0.235, 0.235, 0.235, 1.0)
        } else {
            color(219. / 255., 219. / 255., 222. / 255., 1.0)
        };
        let mut start = 0;
        while start < items.len() {
            let mut end = start;
            while end + 1 < items.len() && items[end][6] == items[end + 1][6] {
                end += 1;
            }
            let left = frames[start].origin.x + if start > 0 { 3.0 } else { 0.0 };
            let right = frames[end].origin.x + frames[end].size.width
                - if end + 1 < items.len() { 3.0 } else { 0.0 };
            track.setFill();
            rounded(
                rect(left, 0.0, right - left, self.bounds().size.height),
                16.0,
            )
            .fill();
            start = end + 1;
        }
        let attrs = text_attrs(if dark { 0.23 } else { 0.0 }, &NSColor::labelColor());
        let bold = text_attrs(0.3, &NSColor::labelColor());
        for (i, item) in items.iter().enumerate() {
            let f = frames[i];
            if f.origin.x + f.size.width < dirty.origin.x
                || f.origin.x > dirty.origin.x + dirty.size.width
            {
                continue;
            }
            let starts = i > 0 && item[6] != items[i - 1][6];
            let ends = i + 1 < items.len() && item[6] != items[i + 1][6];
            let left = f.origin.x + if starts { 3.0 } else { 0.0 };
            let width =
                f.size.width - if starts { 3.0 } else { 0.0 } - if ends { 3.0 } else { 0.0 };
            let active = self.selectedSegment() == i as isize;
            let hovered = num(item, 7) == 0.0 && super::widgets::tab_hovered(num(item, 0) as i64);
            let pill = rounded(rect(left + 2.0, 2.0, width - 4.0, 28.0), 14.0);
            if active {
                if dark {
                    color(0.27, 0.27, 0.27, 1.0)
                } else {
                    color(245. / 255., 246. / 255., 249. / 255., 1.0)
                }
                .setFill();
                pill.fill();
                NSColor::whiteColor()
                    .colorWithAlphaComponent(if dark { 0.08 } else { 0.85 })
                    .setStroke();
                pill.stroke();
            } else if hovered {
                NSColor::whiteColor()
                    .colorWithAlphaComponent(if dark { 0.08 } else { 0.33 })
                    .setFill();
                pill.fill();
            }
            if num(item, 7) > 0.0 {
                let count = (num(item, 7) as i64).to_string();
                let count_width = text_width(&count, &attrs);
                let label_width =
                    text_width(txt(item, 1), &bold).min((width - count_width - 44.0).max(0.0));
                let x = (left + width / 2.0 - (label_width + count_width + 22.0) / 2.0).round();
                draw_text(txt(item, 1), rect(x, 8.0, label_width, 17.0), &bold);
                draw_text(
                    &count,
                    rect(x + label_width + 6.0, 8.0, count_width, 17.0),
                    &attrs,
                );
                if let Some(icon) = symbol(txt(item, 3)) {
                    icon.drawInRect(rect(x + label_width + count_width + 11.0, 11.0, 10.0, 10.0));
                }
                continue;
            }
            if i > 0
                && !starts
                && num(&items[i - 1], 7) == 0.0
                && !active
                && self.selectedSegment() != i as isize - 1
            {
                NSColor::labelColor()
                    .colorWithAlphaComponent(if dark { 0.12 } else { 0.05 })
                    .setFill();
                NSBezierPath::fillRect(rect(left, 8.0, 1.0, 16.0));
            }
            let label_width = text_width(txt(item, 1), &attrs).min((width - 48.0).max(0.0));
            let x = (left + width / 2.0 - (label_width + 20.0) / 2.0).round();
            if !hovered || x >= left + 26.0 {
                let icon_rect = rect(x, 8.0, 16.0, 16.0);
                if dark && item[5].as_bool().unwrap_or(false) {
                    NSColor::whiteColor().setFill();
                    rounded(rect(x - 1.0, 7.0, 18.0, 18.0), 3.0).fill();
                }
                if let Some(icon) = self.imageForSegment(i as isize) {
                    icon.drawInRect(icon_rect);
                }
            }
            draw_text(txt(item, 1), rect(x + 20.0, 7.0, label_width, 19.0), &attrs);
        }
    }
}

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
    UI.with_borrow(|ui| ui.tools.get(&code).cloned())
}

pub(super) fn location() -> Option<Retained<NSButton>> {
    UI.with_borrow(|ui| ui.location.clone())
}

pub(super) fn restore_button() -> Option<Retained<NSButton>> {
    UI.with_borrow(|ui| ui.restore_button.clone())
}

fn layer_animation(
    layer: &objc2_quartz_core::CALayer,
    key: &str,
    from: f64,
    to: f64,
    seconds: f64,
) {
    use objc2_foundation::NSNumber;
    use objc2_quartz_core::{CABasicAnimation, CAMediaTiming, CAMediaTimingFunction};
    let name = string(&format!("roam.{key}"));
    if seconds <= 0.0 || from == to {
        layer.removeAnimationForKey(&name);
        return;
    }
    let animation = CABasicAnimation::animationWithKeyPath(Some(&string(key)));
    animation.setDuration(seconds);
    animation.setTimingFunction(Some(&CAMediaTimingFunction::functionWithControlPoints(
        0.19, 0.84, 0.26, 1.0,
    )));
    let from = NSNumber::new_f64(from);
    let to = NSNumber::new_f64(to);
    // SAFETY: these numbers match the scalar properties being animated.
    unsafe {
        animation.setFromValue(Some(&from));
        animation.setToValue(Some(&to));
    }
    layer.addAnimation_forKey(&animation, Some(&name));
}

fn progress(ui: &mut Ui, context: &NSView, m: &Value) {
    use objc2_quartz_core::{CALayer, CATransaction};
    let loading = flag(m, "browser") && flag(m, "loading");
    if !loading && ui.progress.is_none() {
        return;
    }
    let line = ui.progress.get_or_insert_with(|| {
        let line = CALayer::layer();
        line.setCornerRadius(1.0);
        line.setAnchorPoint(NSPoint::new(0.0, 0.5));
        line.setOpacity(0.0);
        context.setWantsLayer(true);
        if let Some(layer) = context.layer() {
            layer.addSublayer(&line);
        }
        line
    });
    let next = number(m, "paneID") as i64;
    let available = (context.bounds().size.width - 32.0).max(0.0);
    let fraction = (number(m, "progress") / 100.0).clamp(0.04, 1.0);
    let reset = next != ui.pane || line.opacity() == 0.0;
    let old = if reset {
        0.0
    } else {
        // SAFETY: The presentation layer is read while the model layer is retained.
        unsafe { line.presentationLayer() }
            .unwrap_or_else(|| line.clone())
            .bounds()
            .size
            .width
    };
    let width = if loading {
        available * fraction
    } else {
        available
    };
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    line.setBackgroundColor(Some(&accent().CGColor()));
    line.setPosition(NSPoint::new(
        16.0,
        if context.isFlipped() { 34.0 } else { 2.0 },
    ));
    line.setBounds(rect(0.0, 0.0, width, 2.0));
    line.setOpacity(if loading { 1.0 } else { 0.0 });
    CATransaction::commit();
    if loading || !reset {
        layer_animation(line, "bounds.size.width", old, width, duration() * 0.48);
    }
    if !loading && !reset {
        layer_animation(line, "opacity", 1.0, 0.0, duration() * 0.75);
    } else if loading || next != ui.pane || duration() == 0.0 {
        line.removeAnimationForKey(&string("roam.opacity"));
    }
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
    if let Some(layer) = bar.layer() {
        layer.setZPosition(20.0);
    }
    parent.addSubview(&bar);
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
    let private = NSTextField::labelWithString(&string("Private"), mtm());
    private.setTextColor(Some(&NSColor::systemPurpleColor()));
    private.setFont(Some(&font(12.0, 0.3)));
    bar.addSubview(&private);
    ui.target = Some(target);
    ui.bar = Some(bar);
    ui.row = Some(row);
    ui.strip = Some(strip);
    ui.private_label = Some(private);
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
    strip.setFrame(rect(8.0, height - 32.0, w - 16.0, 32.0));
    strip.set_items(tabs.clone());
    strip.setNeedsDisplayInRect(strip.bounds());
    for (i, tab) in tabs.iter().enumerate() {
        let index = i as isize;
        if num(tab, 7) > 0.0 {
            let name = format!("{}, {} tabs", txt(tab, 1), num(tab, 7) as i64);
            strip.setLabel_forSegment(&string(&name), index);
            strip.setToolTip_forSegment(Some(&string(&name)), index);
            strip.setImage_forSegment(None, index);
        } else {
            let frame = strip.convertRect_toView(strip.tab_rect(i), Some(&row));
            super::widgets::place_close(&row, frame, tab, &m["usage"]);
            let icon = tab[4]
                .as_i64()
                .and_then(|id| super::tiles::tile_icon(id as i32))
                .or_else(|| symbol(txt(tab, 3)));
            strip.setImage_forSegment(icon.as_deref(), index);
            strip.setImageScaling_forSegment(NSImageScaling::ScaleProportionallyDown, index);
            strip.setLabel_forSegment(&string(txt(tab, 1)), index);
            strip.setToolTip_forSegment(None, index);
        }
        if tab[2].as_bool().unwrap_or(false) {
            strip.setSelectedSegment(index);
        }
    }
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
    let location = UI.with_borrow_mut(|ui| {
        initialize(ui, &parent);
        ui.model = Some(m.clone());
        ui.bytes = bytes.to_vec();
        ui.settings = Some(settings);
        ui.current = true;
        let private = ui.private_label.as_ref().unwrap().clone();
        for b in ui.tools.values() {
            b.setHidden(true);
        }
        restore_control(ui, &parent, &m);
        let width = number(&m, "width");
        let rail = number(&m, "sidebar");
        let compact = (browser || !list(&m, "tabs").is_empty()) && width < 780.0;
        let agent = flag(&m, "agent");
        let terminal = flag(&m, "terminal");
        let working = number(&m, "working") > 0.0;
        let active_agents = !agent && working;
        let dev_tools = browser && !compact && width >= 900.0;
        let right_width = if compact { 72.0 } else { 144.0 }
            + if active_agents { 36.0 } else { 0.0 }
            + if zoom { 36.0 } else { 0.0 }
            + if dev_tools { 36.0 } else { 0.0 };
        let right = width - right_width - 26.0;
        let private_mode = flag(&m, "private");
        private.setHidden(!private_mode);
        // Reserve 36 points on either side of at least 96 points of editable text.
        let sidebar = flag(&m, "canToggleSidebar")
            && (!browser || right - 228.0 - if private_mode { 66.0 } else { 0.0 } >= 168.0);
        if sidebar {
            glass_button(
                ui,
                28,
                if flag(&m, "rightSidebar") {
                    "sidebar.right"
                } else {
                    "sidebar.left"
                },
                "Toggle Sidebar",
                96.0,
            );
        }
        let leading = if sidebar { 140.0 } else { 96.0 };
        let minimum = 88.0 + if private_mode { 66.0 } else { 0.0 } + 184.0;
        let history_x = if !compact && !flag(&m, "rightSidebar") && right - rail - 8.0 >= minimum {
            f64::max(leading, rail + 8.0)
        } else {
            leading
        };
        history_control(ui, &m, history_x);
        let mut start = if browser { history_x + 88.0 } else { leading };
        private.setFrame(rect(start, 17.0, 62.0, 18.0));
        if private_mode {
            start += 66.0;
        }
        let room = right - start - 174.0;
        let slots = if browser {
            super::widgets::extension_count()
                .min(4)
                .min(((room - 8.0).max(0.0) / 36.0).floor() as usize)
        } else {
            0
        };
        let extension_width = if slots > 0 {
            slots as f64 * 36.0 + 8.0
        } else {
            0.0
        };
        start += extension_width;
        let mut context_width = if agent {
            108.0
        } else if terminal {
            if width > 820.0 { 268.0 } else { 108.0 }
        } else {
            36.0
        };
        if browser {
            (start, context_width) =
                address_frame(start, right, width, rail, flag(&m, "rightSidebar"));
        }
        let extensions = capsule(ui, 5, start - extension_width, slots as f64 * 36.0);
        super::widgets::extension_buttons(&extensions, slots);
        let context = capsule(ui, 1, start, context_width);
        progress(ui, &context, &m);
        if let Some(b) = ui.location.as_ref() {
            b.setHidden(!browser);
        }
        if agent {
            tool(
                ui,
                &context,
                134,
                "square.and.pencil",
                "New Conversation",
                2.0,
                true,
            );
            tool(
                ui,
                &context,
                135,
                "clock",
                "Conversation History",
                38.0,
                true,
            );
            tool(
                ui,
                &context,
                136,
                if working {
                    "waveform.circle.fill"
                } else {
                    "waveform.circle"
                },
                "Agent Activity",
                74.0,
                true,
            );
        } else if terminal {
            tool(
                ui,
                &context,
                111,
                "magnifyingglass",
                "Find in Terminal",
                2.0,
                true,
            );
            tool(ui, &context, 112, "eraser", "Clear Terminal", 38.0, true);
            tool(
                ui,
                &context,
                113,
                "folder",
                "Terminal Directory",
                74.0,
                true,
            );
            if let Some(folder) = ui.tools.get(&113) {
                folder.setFrame(rect(74.0, 2.0, context_width - 76.0, 32.0));
                folder.setImagePosition(if width > 820.0 {
                    NSCellImagePosition::ImageLeft
                } else {
                    NSCellImagePosition::ImageOnly
                });
                folder.setFont(Some(&font(12.0, 0.23)));
                folder.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
                let directory = label(&m, "directory");
                let name = std::path::Path::new(&directory)
                    .file_name()
                    .and_then(|v| v.to_str())
                    .unwrap_or_default();
                folder.setTitle(&string(&format!("  {name}  ·  {}", label(&m, "shell"))));
                folder.setToolTip(Some(&string(&directory)));
            }
        } else if browser {
            let target = ui.target.as_ref().unwrap().clone();
            let b = ui
                .location
                .get_or_insert_with(|| {
                    let b = NSButton::initWithFrame(NSButton::alloc(mtm()), NSRect::ZERO);
                    b.setBordered(false);
                    b.setTag(1);
                    set_target(&b, &target, sel!(toolbarAction:));
                    b.setImagePosition(NSCellImagePosition::NoImage);
                    b.setFont(Some(&font(13.0, 0.0)));
                    b.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingMiddle);
                    set_accessibility(&b, "Search or enter an address");
                    b
                })
                .clone();
            attach(&context, &b);
            let address = label(&m, "address");
            let title = if address.is_empty() {
                "Search or enter website name"
            } else {
                &address
            };
            if address.is_empty() {
                b.setImage(symbol("magnifyingglass").as_deref());
                b.setImagePosition(NSCellImagePosition::ImageLeft);
                b.setSymbolConfiguration(Some(
                    &NSImageSymbolConfiguration::configurationWithPointSize_weight(12.0, 0.0),
                ));
            } else {
                b.setImage(None);
                b.setImagePosition(NSCellImagePosition::NoImage);
            }
            b.setTitle(&string(title));
            b.setToolTip(Some(&string(title)));
            let tint = if address.is_empty() {
                NSColor::secondaryLabelColor()
            } else {
                NSColor::labelColor()
            };
            b.setContentTintColor(Some(&tint));
            b.setFrame(rect(36.0, 2.0, context_width - 72.0, 32.0));
            b.setHidden(false);
            tool(
                ui,
                &context,
                65,
                "shield.lefthalf.filled",
                "Privacy",
                2.0,
                true,
            );
            if flag(&m, "loading") {
                tool(
                    ui,
                    &context,
                    67,
                    "xmark",
                    "Stop",
                    context_width - 34.0,
                    true,
                );
            } else {
                tool(
                    ui,
                    &context,
                    4,
                    "arrow.clockwise",
                    "Reload",
                    context_width - 34.0,
                    !address.is_empty(),
                );
            }
        } else if flag(&m, "metal") {
            tool(ui, &context, 74, "eraser", "Clear Test Text", 2.0, true);
        } else {
            tool(ui, &context, 5, "xmark", "Close Developer Tools", 2.0, true);
        }
        glass_button(ui, 33, "plus", "New Tab", width - 46.0);
        let actions = capsule(ui, 2, width - right_width - 18.0, right_width - 36.0);
        tool(
            ui,
            &actions,
            13,
            "rectangle.split.2x1",
            "Split Right",
            right_width - 70.0,
            true,
        );
        if !compact {
            tool(
                ui,
                &actions,
                14,
                "rectangle.split.1x2",
                "Split Down",
                right_width - 106.0,
                true,
            );
            tool(
                ui,
                &actions,
                61,
                "arrow.down.circle",
                "Downloads",
                right_width - 142.0,
                true,
            );
        }
        if dev_tools {
            tool(
                ui,
                &actions,
                5,
                "chevron.left.forwardslash.chevron.right",
                "Developer Tools",
                right_width - 178.0,
                true,
            );
        }
        if active_agents {
            tool(
                ui,
                &actions,
                136,
                "waveform.circle.fill",
                "Agent Activity",
                if zoom { 38.0 } else { 2.0 },
                true,
            );
        }
        if zoom {
            tool(
                ui,
                &actions,
                16,
                "arrow.down.right.and.arrow.up.left",
                "Unzoom Pane (toolbar)",
                2.0,
                true,
            );
        }
        update_tabs(ui, &parent, &m);
        ui.pane = pane;
        ui.location.clone()
    });
    if let Some(location) = location
        && browser
    {
        super::address::set_location(&location);
        location.setAlphaValue(if super::address::anchored() { 0.0 } else { 1.0 });
        // SAFETY: NSButton supports the AppKit accessibility hidden property.
        unsafe {
            let _: () = msg_send![&*location, setAccessibilityHidden: Bool::new(super::address::anchored())];
        }
    }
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
    let Some(button) = location() else {
        eprintln!("Toolbar location probe failed: missing button");
        return false;
    };
    let Some(history) = UI.with_borrow(|ui| ui.history.clone()) else {
        return false;
    };
    let Some(model) = model() else {
        return false;
    };
    if history.isHidden()
        || history.segmentCount() != 2
        || history.isEnabledForSegment(0) != flag(&model, "back")
        || history.isEnabledForSegment(1) != flag(&model, "forward")
        || history.trackingMode() != NSSegmentSwitchTracking::Momentary
        || !tool_button(33).is_some_and(|b| b.bezelStyle() == NSBezelStyle::Glass && !b.isHidden())
    {
        eprintln!("Toolbar navigation controls out of sync");
        return false;
    }
    let valid = super::probes::check_action(&button, 1, 0);
    if !valid {
        eprintln!("Toolbar location probe failed: button action");
    }
    valid
}

pub(super) fn check_crowded_strip() -> bool {
    let strip = UI.with_borrow(|ui| ui.strip.clone());
    let Some(strip) = strip else {
        eprintln!("Toolbar strip probe failed: missing strip");
        return false;
    };
    if strip.isHidden() {
        return true;
    }
    if strip
        .imageForSegment(0)
        .is_none_or(|image| image.isTemplate())
    {
        eprintln!("Toolbar strip probe failed: missing favicon or template image");
        return false;
    }
    let target = ToolbarTarget::new();
    let test = Tabs::new(rect(0.0, 0.0, 1181.0, 32.0), &target);
    let mut tabs = (0..8)
        .map(|i| {
            serde_json::json!([
                -1 - i,
                if i % 2 == 0 {
                    "New Tab"
                } else {
                    "A long tab title that needs truncation"
                },
                i == 4,
                "globe",
                null,
                false,
                null,
                0
            ])
        })
        .collect::<Vec<_>>();
    tabs[6] = serde_json::json!([-8, "Research", false, "chevron.down", null, false, -8, 2]);
    tabs[7] = serde_json::json!([-8, "Example", false, "globe", null, false, -8, 0]);
    test.set_items(tabs);
    test.setSelectedSegment(4);
    let last = test.tab_rect(7);
    if last.origin.x + last.size.width != 1181.0 || test.tab_rect(6).size.width == last.size.width {
        eprintln!(
            "Toolbar strip probe failed: segment geometry {:?} {:?}",
            test.tab_rect(6),
            last
        );
        return false;
    }
    let bounds = test.bounds();
    let Some(image) = test.bitmapImageRepForCachingDisplayInRect(bounds) else {
        eprintln!("Toolbar strip probe failed: bitmap unavailable");
        return false;
    };
    test.cacheDisplayInRect_toBitmapImageRep(bounds, &image);
    let scale = image.pixelsWide() as f64 / bounds.size.width;
    let sample = |i: usize, inset: f64| {
        let x = ((test.tab_rect(i).origin.x + inset) * scale).floor() as isize;
        image.colorAtX_y(x, image.pixelsHigh() / 2)
    };
    let track = sample(1, 5.0);
    let checks = [
        !equal_color(track.clone(), sample(1, 0.0)),
        !equal_color(track.clone(), sample(6, 0.0)),
        equal_color(track.clone(), sample(7, 0.0)),
        equal_color(track.clone(), sample(5, 0.0)),
        !equal_color(track, sample(4, 6.0)),
    ];
    if checks.contains(&false) {
        eprintln!("Toolbar strip probe failed: track samples {checks:?}");
    }
    checks.into_iter().all(|ok| ok)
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
