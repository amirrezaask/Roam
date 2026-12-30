use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::{Rc, Weak};

use block2::RcBlock;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyObject, NSObjectProtocol, Sel};
use objc2::{AnyThread, ClassType, DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn,
    NSBezierPath, NSBorderType, NSButton, NSColor, NSControl, NSControlTextEditingDelegate, NSFont,
    NSFontAttributeName, NSForegroundColorAttributeName, NSGridCellPlacement, NSGridView, NSImage,
    NSImageScaling, NSImageView, NSLineBreakMode, NSPopUpButton, NSScrollView, NSSecureTextField,
    NSSegmentStyle, NSSegmentSwitchTracking, NSSegmentedControl, NSStringDrawing, NSTextField,
    NSTextFieldDelegate, NSTrackingArea, NSTrackingAreaOptions, NSView, NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSNotification, NSPoint, NSRange, NSRect, NSSize, NSString, NSURL,
};
use serde_json::{Map, Value, json};

use super::{font, mtm, text_size};

const REGULAR: f64 = 0.0;
const MEDIUM: f64 = 0.23;
const QUESTION: &str = "item/tool/requestUserInput";
const MCP: &str = "mcpServer/elicitation/request";
const COMMAND: &str = "item/commandExecution/requestApproval";
const FILE: &str = "item/fileChange/requestApproval";
const PERMISSION: &str = "item/permissions/requestApproval";

fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}
fn accessibility_label(view: &AnyObject, label: &str) {
    // SAFETY: All callers are AppKit accessibility elements.
    let _: () = unsafe { msg_send![view, setAccessibilityLabel: &*ns(label)] };
}
fn decorative(view: &AnyObject) {
    // SAFETY: The caller supplies an AppKit image view.
    let _: () = unsafe { msg_send![view, setAccessibilityElement: false] };
}
fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}
fn string(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn pretty(v: &Value) -> String {
    if v.is_null() {
        return String::new();
    }
    serde_json::to_string_pretty(v).unwrap_or_default()
}
fn field(kind: &str, name: &str) -> String {
    format!("{kind}: {name}")
}
fn identity(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        format!("s:{s}")
    } else {
        format!("n:{v}")
    }
}
fn gutter(w: f64) -> f64 {
    16.0_f64.min((w * 0.05).floor())
}
fn column(w: f64) -> f64 {
    768.0_f64.min((w - 2.0 * gutter(w)).max(1.0))
}

struct CanvasIvars {
    // 0 is the document, 1 the reply surface, 2 the approval container.
    kind: u8,
    editing: Cell<bool>,
    owner: Weak<Inner>,
}

define_class!(
    // SAFETY: NSView supports subclassing. AppKit callbacks stay on the main thread.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = CanvasIvars]
    struct ApprovalCanvas;

    impl ApprovalCanvas {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool { true }

        #[unsafe(method(drawRect:))]
        fn draw(&self, _dirty: NSRect) {
            let b = self.bounds();
            match self.ivars().kind {
                1 => {
                    let editing = self.ivars().editing.get();
                    let p = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                        rect(0.75, 0.75, b.size.width - 1.5, b.size.height - 1.5), 17.0, 17.0);
                    let color = if editing { NSColor::controlAccentColor() } else { NSColor::separatorColor() };
                    color.colorWithAlphaComponent(if editing { 0.9 } else { 0.14 }).setStroke();
                    p.setLineWidth(if editing { 1.5 } else { 1.0 });
                    p.stroke();
                }
                2 if self.ivars().owner.upgrade().is_some_and(|o| o.data.borrow().request().is_some()) => {
                    let pad = gutter(b.size.width) + 0.5;
                    if b.size.width <= 2.0 * pad || b.size.height <= 7.0 { return; }
                    let p = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                        rect(pad, 3.5, b.size.width - 2.0 * pad, b.size.height - 7.0), 22.0, 22.0);
                    NSColor::textBackgroundColor().setFill();
                    p.fill();
                    NSColor::labelColor().colorWithAlphaComponent(0.10).setStroke();
                    p.setLineWidth(1.0);
                    p.stroke();
                }
                _ => {}
            }
        }

        #[unsafe(method(layout))]
        fn layout_view(&self) {
            // SAFETY: Forward the layout notification to NSView.
            let _: () = unsafe { msg_send![super(self), layout] };
            if self.ivars().kind == 2 && let Some(owner) = self.ivars().owner.upgrade() {
                owner.layout();
            }
        }

        #[unsafe(method(setFrameSize:))]
        fn frame_size(&self, size: NSSize) {
            let old = self.bounds().size.width;
            // SAFETY: Forward AppKit's frame size to NSView.
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            if self.ivars().kind == 2 && old != size.width
                && let Some(owner) = self.ivars().owner.upgrade()
            {
                self.setNeedsLayout(true);
                self.setNeedsDisplay(true);
                owner.relayout();
            }
        }

        #[unsafe(method(approvalAction:))]
        fn action(&self, sender: &NSControl) {
            if let Some(owner) = self.ivars().owner.upgrade() { owner.action(sender); }
        }

        #[unsafe(method(controlTextDidChange:))]
        fn changed(&self, note: &NSNotification) {
            if let Some(owner) = self.ivars().owner.upgrade() { owner.changed(note); }
        }

        #[unsafe(method(controlTextDidBeginEditing:))]
        fn began(&self, note: &NSNotification) {
            if let Some(owner) = self.ivars().owner.upgrade() { owner.editing(note, true); }
        }

        #[unsafe(method(controlTextDidEndEditing:))]
        fn ended(&self, note: &NSNotification) {
            if let Some(owner) = self.ivars().owner.upgrade() { owner.editing(note, false); }
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn command(&self, _control: &NSControl, _text: &AnyObject, command: Sel) -> bool {
            self.ivars().owner.upgrade().is_some_and(|o| o.command(command))
        }
    }

    // SAFETY: The NSView subclass inherits NSObject behavior.
    unsafe impl NSObjectProtocol for ApprovalCanvas {}
    // SAFETY: The corresponding optional editing delegate selectors are implemented above.
    unsafe impl NSControlTextEditingDelegate for ApprovalCanvas {}
    // SAFETY: NSTextFieldDelegate has no additional required methods.
    unsafe impl NSTextFieldDelegate for ApprovalCanvas {}
);

impl ApprovalCanvas {
    fn create(kind: u8, owner: Weak<Inner>) -> Retained<Self> {
        let this: Allocated<Self> = Self::alloc(mtm());
        let this = this.set_ivars(CanvasIvars {
            kind,
            editing: Cell::new(false),
            owner,
        });
        // SAFETY: The allocated NSView subclass has its Rust ivars initialized.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }
}

struct PillIvars {
    pill: Cell<bool>,
    primary: bool,
    hovered: Cell<bool>,
    tracking: RefCell<Option<Retained<NSTrackingArea>>>,
}

define_class!(
    // SAFETY: NSButton supports subclassing and retains standard control behavior.
    #[unsafe(super(NSButton))]
    #[thread_kind = MainThreadOnly]
    #[ivars = PillIvars]
    struct ApprovalButton;

    impl ApprovalButton {
        #[unsafe(method(drawRect:))]
        fn draw_button(&self, dirty: NSRect) {
            if !self.ivars().pill.get() {
                // SAFETY: Draw the standard button when pill styling is inactive.
                let _: () = unsafe { msg_send![super(self), drawRect: dirty] };
                return;
            }
            let b = self.bounds();
            let r = rect(1.0, 1.0, (b.size.width - 2.0).max(0.0), (b.size.height - 2.0).max(0.0));
            let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, r.size.height / 2.0, r.size.height / 2.0);
            let highlighted = self.cell().is_some_and(|c| c.isHighlighted());
            let hovered = self.ivars().hovered.get();
            let ink = if self.ivars().primary {
                let alpha = if !self.isEnabled() { 0.45 } else if highlighted { 0.65 } else if hovered { 0.82 } else { 1.0 };
                NSColor::labelColor().colorWithAlphaComponent(alpha).setFill();
                path.fill();
                NSColor::windowBackgroundColor()
            } else {
                if self.isEnabled() && (highlighted || hovered) {
                    NSColor::labelColor().colorWithAlphaComponent(if highlighted { 0.16 } else { 0.085 }).setFill();
                    path.fill();
                }
                NSColor::separatorColor().setStroke();
                path.setLineWidth(1.0);
                path.stroke();
                NSColor::labelColor()
            };
            let f = self.font().unwrap_or_else(|| font(14.0, MEDIUM));
            // AppKit's standard text attributes hold the font and color for NSStringDrawing.
            // SAFETY: These AppKit attribute names are process-lifetime constants.
            let (font_key, ink_key) = unsafe { (NSFontAttributeName, NSForegroundColorAttributeName) };
            let attrs = NSDictionary::<NSString, AnyObject>::from_slices(
                &[font_key, ink_key], &[&*f, &*ink]);
            let title = self.title();
            // SAFETY: The dictionary contains the expected font and color attributes.
            let size = unsafe { title.sizeWithAttributes(Some(&attrs)) };
            // SAFETY: The same valid attributes are used to draw the title.
            unsafe { title.drawAtPoint_withAttributes(
                NSPoint::new((b.size.width - size.width) / 2.0, (b.size.height - size.height) / 2.0), Some(&attrs)) };
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking(&self) {
            // SAFETY: Forward the tracking update to NSButton.
            let _: () = unsafe { msg_send![super(self), updateTrackingAreas] };
            if let Some(old) = self.ivars().tracking.borrow_mut().take() { self.removeTrackingArea(&old); }
            let options = NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::ActiveInKeyWindow
                | NSTrackingAreaOptions::InVisibleRect;
            // SAFETY: This button owns the tracking area and receives its events.
            let area = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(), NSRect::ZERO, options, Some(self), None) };
            self.addTrackingArea(&area);
            *self.ivars().tracking.borrow_mut() = Some(area);
        }

        #[unsafe(method(mouseEntered:))]
        fn entered(&self, _event: &AnyObject) { self.ivars().hovered.set(true); self.setNeedsDisplayInRect(self.bounds()); }
        #[unsafe(method(mouseExited:))]
        fn exited(&self, _event: &AnyObject) { self.ivars().hovered.set(false); self.setNeedsDisplayInRect(self.bounds()); }
    }

    // SAFETY: The NSButton subclass inherits NSObject behavior.
    unsafe impl NSObjectProtocol for ApprovalButton {}
);

impl ApprovalButton {
    fn create(title: &str, primary: bool, target: &ApprovalCanvas) -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(PillIvars {
            pill: Cell::new(false),
            primary,
            hovered: Cell::new(false),
            tracking: RefCell::new(None),
        });
        // SAFETY: The allocated NSButton subclass has its Rust ivars initialized.
        let button: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        button.setTitle(&ns(title));
        button.setKeyEquivalent(&ns(""));
        action_target(&button, target);
        button
    }
    fn set_pill(&self, pill: bool) {
        self.ivars().pill.set(pill);
        self.setNeedsDisplayInRect(self.bounds());
    }
}

#[derive(Default)]
struct Data {
    key: String,
    requests: Vec<Value>,
    index: usize,
    drafts: HashMap<(String, String), Map<String, Value>>,
    fields: Vec<Field>,
    rows: Vec<Row>,
    inline: bool,
    body: f64,
    initial_focus: Option<Retained<NSView>>,
    dictation: Option<Retained<NSTextField>>,
    reply: Option<Retained<NSTextField>>,
    deny: Option<Retained<NSButton>>,
    allow: Option<Retained<NSButton>>,
    secondary: Option<Retained<NSButton>>,
    dictate: Option<Retained<NSButton>>,
    pages: Option<Retained<NSSegmentedControl>>,
    deny_pill: Option<Retained<ApprovalButton>>,
    allow_pill: Option<Retained<ApprovalButton>>,
}
impl Data {
    fn request(&self) -> Option<&Value> {
        self.requests.get(self.index)
    }
    fn draft_key(&self) -> Option<(String, String)> {
        self.request()
            .map(|r| (self.key.clone(), identity(&r["id"])))
    }
    fn draft(&self) -> Map<String, Value> {
        self.draft_key()
            .and_then(|k| self.drafts.get(&k).cloned())
            .unwrap_or_default()
    }
    fn put(&mut self, name: String, value: Value) {
        if let Some(key) = self.draft_key() {
            self.drafts.entry(key).or_default().insert(name, value);
        }
    }
}
enum FieldKind {
    Text(Retained<NSTextField>),
    Choice(Retained<NSPopUpButton>, Vec<Value>),
}
struct Field {
    name: String,
    kind: FieldKind,
}
struct Row {
    view: Retained<NSView>,
    label: Option<Retained<NSTextField>>,
    gap: f64,
    grid: Option<(Retained<NSGridView>, Retained<NSTextField>)>,
}

type Submit = Rc<dyn Fn(Value)>;
type Relayout = Rc<dyn Fn()>;

struct Inner {
    weak: Weak<Inner>,
    root: Retained<ApprovalCanvas>,
    document: Retained<ApprovalCanvas>,
    surface: Retained<ApprovalCanvas>,
    scroll: Retained<NSScrollView>,
    title: Retained<NSTextField>,
    icon: Retained<NSImageView>,
    pencil: Retained<NSImageView>,
    data: RefCell<Data>,
    submit: RefCell<Option<Submit>>,
    relayout: RefCell<Option<Relayout>>,
}

pub(super) struct Approval(Rc<Inner>);

fn button(title: &str, target: &ApprovalCanvas) -> Retained<NSButton> {
    // SAFETY: The retained target implements the supplied action selector.
    let b = unsafe {
        NSButton::buttonWithTitle_target_action(
            &ns(title),
            Some(target),
            Some(sel!(approvalAction:)),
            mtm(),
        )
    };
    b.setKeyEquivalent(&ns(""));
    b
}
fn action_target(control: &NSControl, target: &ApprovalCanvas) {
    // SAFETY: The target implements the selector and outlives all controls.
    unsafe {
        control.setTarget(Some(target));
        control.setAction(Some(sel!(approvalAction:)));
    }
}
fn symbol(name: &str) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(name), None)
}
fn image_view() -> Retained<NSImageView> {
    let v = NSImageView::new(mtm());
    v.setImageScaling(NSImageScaling::ScaleProportionallyDown);
    v
}

impl Approval {
    pub(super) fn new() -> Self {
        let inner = Rc::new_cyclic(|weak| {
            let root = ApprovalCanvas::create(2, weak.clone());
            let document = ApprovalCanvas::create(0, Weak::new());
            let surface = ApprovalCanvas::create(1, Weak::new());
            let scroll = NSScrollView::new(mtm());
            scroll.setDrawsBackground(false);
            scroll.setHasVerticalScroller(true);
            scroll.setAutohidesScrollers(true);
            scroll.setBorderType(NSBorderType::NoBorder);
            scroll.setDocumentView(Some(&document));
            let title = NSTextField::labelWithString(&ns(""), mtm());
            title.setFont(Some(&font(14.0, MEDIUM)));
            title.setTextColor(Some(&NSColor::secondaryLabelColor()));
            let icon = image_view();
            let pencil = image_view();
            decorative(&icon);
            decorative(&pencil);
            pencil.setImage(symbol("pencil").as_deref());
            pencil.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
            root.addSubview(&title);
            root.addSubview(&icon);
            root.addSubview(&surface);
            surface.addSubview(&pencil);
            root.addSubview(&scroll);
            root.setHidden(true);
            surface.setHidden(true);
            Inner {
                weak: weak.clone(),
                root,
                document,
                surface,
                scroll,
                title,
                icon,
                pencil,
                data: RefCell::new(Data::default()),
                submit: RefCell::new(None),
                relayout: RefCell::new(None),
            }
        });
        let root = &inner.root;
        let deny_pill = ApprovalButton::create("Decline", false, root);
        let allow_pill = ApprovalButton::create("Allow once", true, root);
        let deny = deny_pill.clone().into_super();
        let allow = allow_pill.clone().into_super();
        let secondary = button("Allow for session", root);
        let dictate = button("", root);
        dictate.setBordered(false);
        dictate.setImage(symbol("mic").as_deref());
        dictate.setContentTintColor(Some(&NSColor::labelColor()));
        dictate.setToolTip(Some(&ns("Start dictation")));
        accessibility_label(&dictate, "Start dictation");
        // SAFETY: The root implements the action and outlives the segmented control.
        let pages = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &objc2_foundation::NSArray::from_retained_slice(&[ns("‹"), ns("›")]),
                NSSegmentSwitchTracking::Momentary,
                Some(root),
                Some(sel!(approvalAction:)),
                mtm(),
            )
        };
        pages.setSegmentStyle(NSSegmentStyle::Rounded);
        accessibility_label(&pages, "Browse pending requests");
        pages.setWidth_forSegment(26.0, 0);
        pages.setWidth_forSegment(26.0, 1);
        for b in [&deny, &allow, &secondary, &dictate] {
            root.addSubview(b);
        }
        root.addSubview(&pages);
        {
            let mut d = inner.data.borrow_mut();
            d.deny = Some(deny);
            d.allow = Some(allow);
            d.secondary = Some(secondary);
            d.dictate = Some(dictate);
            d.pages = Some(pages);
            d.deny_pill = Some(deny_pill);
            d.allow_pill = Some(allow_pill);
        }
        Self(inner)
    }
    pub(super) fn view(&self) -> Retained<NSView> {
        self.0.root.clone().into_super()
    }
    pub(super) fn apply(&self, model: &Value) {
        self.0.apply(model);
    }
    pub(super) fn preferred_height(&self) -> f64 {
        self.0.preferred_height()
    }
    pub(super) fn set_submit(&self, callback: Box<dyn Fn(Value)>) {
        *self.0.submit.borrow_mut() = Some(Rc::from(callback));
    }
    pub(super) fn set_relayout(&self, callback: Box<dyn Fn()>) {
        *self.0.relayout.borrow_mut() = Some(Rc::from(callback));
    }
}

impl Inner {
    fn relayout(&self) {
        let callback = self.relayout.borrow().clone();
        if let Some(callback) = callback {
            callback();
        }
    }

    fn apply(&self, model: &Value) {
        let key = string(&model["key"]).to_owned();
        let requests = if key.is_empty() {
            Vec::new()
        } else {
            array(&model["requests"]).to_vec()
        };
        let (same, previous, old_y) = {
            let d = self.data.borrow();
            if d.key == key && d.requests == requests {
                return;
            }
            (
                d.key == key,
                d.request().map(|r| identity(&r["id"])),
                self.scroll.contentView().bounds().origin.y,
            )
        };
        let focused = if same { self.focused_field() } else { None };
        {
            let mut d = self.data.borrow_mut();
            d.key.clone_from(&key);
            d.requests = requests;
            d.index = if same {
                previous
                    .as_ref()
                    .and_then(|id| d.requests.iter().position(|r| identity(&r["id"]) == *id))
                    .unwrap_or(0)
            } else {
                0
            };
            let active: HashSet<_> = d.requests.iter().map(|r| identity(&r["id"])).collect();
            d.drafts
                .retain(|(k, id), _| k != &key || active.contains(id));
        }
        let has_request = self.data.borrow().request().is_some();
        self.root.setHidden(!has_request);
        self.rebuild();
        let still_same = same
            && previous.is_some()
            && self
                .data
                .borrow()
                .request()
                .is_some_and(|r| Some(identity(&r["id"])) == previous);
        if still_same {
            self.restore_scroll(old_y);
            if let Some((name, selection)) = focused {
                self.restore_focus(&name, selection);
            }
        } else {
            self.focus_question();
        }
        self.relayout();
    }

    fn focused_field(&self) -> Option<(String, Option<NSRange>)> {
        let responder = self.root.window()?.firstResponder()?;
        let responder = ptr(&*responder);
        let d = self.data.borrow();
        for field in &d.fields {
            match &field.kind {
                FieldKind::Text(text) => {
                    if let Some(editor) = text.currentEditor()
                        && ptr(&*editor) == responder
                    {
                        // SAFETY: The standard AppKit field editor is an NSTextView.
                        let range: NSRange = unsafe { msg_send![&*editor, selectedRange] };
                        return Some((field.name.clone(), Some(range)));
                    }
                }
                FieldKind::Choice(choice, _) if ptr(&**choice) == responder => {
                    return Some((field.name.clone(), None));
                }
                _ => {}
            }
        }
        None
    }

    fn restore_focus(&self, name: &str, selection: Option<NSRange>) {
        let field = {
            let d = self.data.borrow();
            d.fields
                .iter()
                .find(|f| f.name == name)
                .map(|f| match &f.kind {
                    FieldKind::Text(t) => t.clone().into_super().into_super(),
                    FieldKind::Choice(p, _) => p.clone().into_super().into_super().into_super(),
                })
        };
        let (Some(field), Some(window)) = (field, self.root.window()) else {
            return;
        };
        if !window.makeFirstResponder(Some(&field)) {
            return;
        }
        if let Some(selection) = selection {
            let control = self
                .data
                .borrow()
                .fields
                .iter()
                .find_map(|f| match &f.kind {
                    FieldKind::Text(t) if f.name == name => Some(t.clone()),
                    _ => None,
                });
            if let Some(editor) = control.and_then(|t| t.currentEditor()) {
                // SAFETY: The standard field editor implements the NSTextView string accessor.
                let text: Retained<NSString> = unsafe { msg_send![&*editor, string] };
                let length = text.length();
                let start = selection.location.min(length);
                let range = NSRange::new(start, selection.length.min(length - start));
                // SAFETY: The selection is clamped to the editor's UTF-16 length.
                let _: () = unsafe { msg_send![&*editor, setSelectedRange: range] };
            }
        }
    }

    fn focus_question(&self) {
        let focus = {
            let d = self.data.borrow();
            if d.request()
                .is_some_and(|r| string(&r["method"]) == QUESTION)
            {
                d.initial_focus.clone()
            } else {
                None
            }
        };
        if let (Some(view), Some(window)) = (focus, self.root.window()) {
            window.makeFirstResponder(Some(&view));
        }
    }

    fn restore_scroll(&self, y: f64) {
        let max = (self.document.bounds().size.height - self.data.borrow().body).max(0.0);
        let clip = self.scroll.contentView();
        clip.scrollToPoint(NSPoint::new(0.0, y.min(max)));
        self.scroll.reflectScrolledClipView(&clip);
    }

    fn add_text(&self, text: &str, code: bool, muted: bool) {
        if text.is_empty() {
            return;
        }
        let label = NSTextField::wrappingLabelWithString(&ns(text), mtm());
        let f = if code {
            NSFont::monospacedSystemFontOfSize_weight(12.0, REGULAR)
        } else {
            font(if muted { 13.0 } else { text_size() }, REGULAR)
        };
        label.setFont(Some(&f));
        let color = if muted {
            NSColor::secondaryLabelColor()
        } else {
            NSColor::labelColor()
        };
        label.setTextColor(Some(&color));
        label.setSelectable(true);
        label.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
        self.document.addSubview(&label);
        self.data.borrow_mut().rows.push(Row {
            view: label.clone().into_super().into_super(),
            label: Some(label),
            gap: 4.0,
            grid: None,
        });
    }

    fn add_entry(&self, name: String, secret: bool, placeholder: &str) {
        let f: Retained<NSTextField> = if secret {
            NSSecureTextField::new(mtm()).into_super()
        } else {
            NSTextField::new(mtm())
        };
        let (value, inline, need_focus, need_dictation) = {
            let d = self.data.borrow();
            (
                string(d.draft().get(&name).unwrap_or(&Value::Null)).to_owned(),
                d.inline,
                d.initial_focus.is_none(),
                !secret && d.dictation.is_none(),
            )
        };
        f.setFont(Some(&font(text_size(), REGULAR)));
        f.setPlaceholderString(Some(&ns(placeholder)));
        accessibility_label(&f, placeholder);
        f.setStringValue(&ns(&value));
        // SAFETY: The root implements NSTextFieldDelegate and outlives the field.
        unsafe {
            f.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&*self.root)));
        }
        if inline {
            f.setBordered(false);
            f.setDrawsBackground(false);
            f.setFocusRingType(objc2_app_kit::NSFocusRingType::None);
            self.surface.addSubview(&f);
        } else {
            self.document.addSubview(&f);
        }
        let mut d = self.data.borrow_mut();
        if need_focus {
            d.initial_focus = Some(f.clone().into_super().into_super());
        }
        if need_dictation {
            d.dictation = Some(f.clone());
        }
        if inline {
            d.reply = Some(f.clone());
        } else {
            d.rows.push(Row {
                view: f.clone().into_super().into_super(),
                label: None,
                gap: 8.0,
                grid: None,
            });
        }
        d.fields.push(Field {
            name,
            kind: FieldKind::Text(f),
        });
    }

    fn add_choice(&self, name: String, choices: Vec<(String, Value)>) {
        let popup = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm()),
            NSRect::ZERO,
            false,
        );
        popup.addItemWithTitle(&ns("Choose an answer…"));
        let mut values = vec![Value::String(String::new())];
        for (label, value) in choices {
            popup.addItemWithTitle(&ns(&label));
            values.push(value);
        }
        let selected = self
            .data
            .borrow()
            .draft()
            .get(&name)
            .cloned()
            .unwrap_or_else(|| json!(""));
        let index = values.iter().position(|v| *v == selected).unwrap_or(0);
        popup.selectItemAtIndex(index as isize);
        action_target(&popup, &self.root);
        self.document.addSubview(&popup);
        let mut d = self.data.borrow_mut();
        if d.initial_focus.is_none() {
            d.initial_focus = Some(popup.clone().into_super().into_super().into_super());
        }
        d.rows.push(Row {
            view: popup.clone().into_super().into_super().into_super(),
            label: None,
            gap: 8.0,
            grid: None,
        });
        d.fields.push(Field {
            name,
            kind: FieldKind::Choice(popup, values),
        });
    }

    // Arrange a structured answer in a native, labeled grid. The field stays
    // registered with the same delegate and draft tracking as an inline answer.
    fn grid_last_field(&self, caption: &str) {
        let row = self.data.borrow_mut().rows.pop().expect("field row");
        row.view.removeFromSuperview();
        accessibility_label(&row.view, caption);
        let label = NSTextField::wrappingLabelWithString(&ns(caption), mtm());
        label.setFont(Some(&font(13.0, MEDIUM)));
        label.setTextColor(Some(&NSColor::secondaryLabelColor()));
        label.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
        let label_view: Retained<NSView> = label.clone().into_super().into_super();
        label_view.setTranslatesAutoresizingMaskIntoConstraints(false);
        row.view.setTranslatesAutoresizingMaskIntoConstraints(false);
        let cells = NSArray::from_retained_slice(&[label_view, row.view]);
        let rows = NSArray::from_retained_slice(&[cells]);
        let grid = NSGridView::gridViewWithViews(&rows, mtm());
        grid.setColumnSpacing(12.0);
        grid.setRowSpacing(0.0);
        grid.setXPlacement(NSGridCellPlacement::Fill);
        grid.setYPlacement(NSGridCellPlacement::Center);
        self.document.addSubview(&grid);
        self.data.borrow_mut().rows.push(Row {
            view: grid.clone().into_super(),
            label: None,
            gap: 8.0,
            grid: Some((grid, label)),
        });
    }

    fn rebuild(&self) {
        let (request, index, count, deny, allow, secondary, dictate, pages) = {
            let mut d = self.data.borrow_mut();
            d.fields.clear();
            d.rows.clear();
            d.initial_focus = None;
            d.dictation = None;
            d.reply = None;
            d.inline = false;
            d.body = 0.0;
            (
                d.request().cloned(),
                d.index,
                d.requests.len(),
                d.deny.clone().unwrap(),
                d.allow.clone().unwrap(),
                d.secondary.clone().unwrap(),
                d.dictate.clone().unwrap(),
                d.pages.clone().unwrap(),
            )
        };
        // Remove old controls after clearing field tracking so editing notifications cannot change drafts.
        let children = self.document.subviews();
        for child in children.iter() {
            child.removeFromSuperview();
        }
        for b in [&deny, &allow, &dictate] {
            b.removeFromSuperview();
            self.root.addSubview(b);
        }
        self.surface.setHidden(true);
        {
            let d = self.data.borrow();
            d.deny_pill.as_ref().unwrap().set_pill(false);
            d.allow_pill.as_ref().unwrap().set_pill(false);
        }
        self.surface.ivars().editing.set(false);
        self.surface.setNeedsDisplay(true);
        dictate.setHidden(true);
        dictate.setEnabled(true);
        deny.setHidden(false);
        allow.setHidden(false);
        secondary.setHidden(true);
        let Some(request) = request else {
            return;
        };
        let params = &request["params"];
        let method = string(&request["method"]);
        let command = method == COMMAND;
        let file = method == FILE;
        let permission = method == PERMISSION;
        let question = method == QUESTION;
        let mcp = method == MCP;
        let title = match method {
            COMMAND if params["kind"] == "writeStdin" => "Allow input to a running command?",
            COMMAND => "Allow this command?",
            FILE => "Allow these file changes?",
            PERMISSION => "Grant additional permissions?",
            QUESTION => "Question",
            MCP => "An MCP server needs your input",
            _ => "Request needs attention",
        };
        let title = if count > 1 {
            format!("{title}  ·  {} of {count}", index + 1)
        } else {
            title.to_owned()
        };
        self.title.setStringValue(&ns(&title));
        accessibility_label(&self.title, &title);
        self.icon.setImage(
            symbol(if question || mcp {
                "questionmark.bubble"
            } else {
                "lock.shield"
            })
            .as_deref(),
        );
        let color = if question || mcp {
            NSColor::secondaryLabelColor()
        } else {
            NSColor::systemOrangeColor()
        };
        self.icon.setContentTintColor(Some(&color));
        deny.setTitle(&ns(if question { "Skip" } else { "Decline" }));
        allow.setTitle(&ns(if question {
            "Send"
        } else if mcp {
            "Submit"
        } else {
            "Allow once"
        }));
        // Scope choices are made in an explicit native confirmation sheet.
        secondary.setHidden(true);
        secondary.setTitle(&ns(if permission {
            "Grant for turn"
        } else {
            "Allow for session"
        }));
        if command || file || permission {
            allow.setTitle(&ns("Review…"));
        }
        self.add_text(string(&params["reason"]), false, false);
        if command {
            let command_text = params["command"]
                .as_str()
                .unwrap_or("Command details unavailable.");
            self.add_text(command_text, true, false);
            if let Some(cwd) = params["cwd"].as_str().filter(|s| !s.is_empty()) {
                self.add_text(&format!("Directory: {cwd}"), false, true);
            }
            if params["networkApprovalContext"]
                .as_object()
                .is_some_and(|o| !o.is_empty())
            {
                self.add_text(&pretty(&params["networkApprovalContext"]), true, true);
            }
        } else if file {
            let root = string(&params["grantRoot"]);
            if !root.is_empty() {
                self.add_text(&format!("Requested write root: {root}"), false, true);
            }
            let changes = &params["changes"];
            if !array(changes).is_empty() {
                for change in array(changes) {
                    let path = string(&change["path"]);
                    let kind = &change["kind"];
                    if !path.is_empty() {
                        self.add_text(
                            &format!("{}  ·  {path}", kind["type"].as_str().unwrap_or("Change")),
                            false,
                            true,
                        );
                    }
                    if let Some(to) = kind["move_path"].as_str().filter(|s| !s.is_empty()) {
                        self.add_text(&format!("Move to: {to}"), false, true);
                    }
                    let diff = change["diff"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| pretty(change));
                    self.add_text(&diff, true, false);
                }
            } else if !changes.is_null() && !changes.is_array() {
                self.add_text(&pretty(changes), true, false);
            } else {
                self.add_text(
                    &format!(
                        "File change item: {}",
                        params["itemId"].as_str().unwrap_or("Unknown")
                    ),
                    false,
                    true,
                );
                if root.is_empty() {
                    self.add_text("Waiting for file details before approval.", false, true);
                }
            }
        } else if permission {
            if let Some(cwd) = params["cwd"].as_str().filter(|s| !s.is_empty()) {
                self.add_text(&format!("Directory: {cwd}"), false, true);
            }
            self.add_text(&pretty(&params["permissions"]), true, false);
            deny.setTitle(&ns("Deny"));
            secondary.setTitle(&ns("Grant for turn"));
        } else if question {
            let questions = array(&params["questions"]);
            let inline = questions.len() == 1
                && !string(&questions[0]["id"]).is_empty()
                && array(&questions[0]["options"]).is_empty();
            self.data.borrow_mut().inline = inline;
            if inline {
                {
                    let d = self.data.borrow();
                    d.deny_pill.as_ref().unwrap().set_pill(true);
                    d.allow_pill.as_ref().unwrap().set_pill(true);
                }
                self.surface.setHidden(false);
                deny.removeFromSuperview();
                allow.removeFromSuperview();
                self.surface.addSubview(&deny);
                self.surface.addSubview(&allow);
                deny.setFont(Some(&font(14.0, MEDIUM)));
                allow.setFont(Some(&font(14.0, MEDIUM)));
            } else {
                deny.setFont(Some(&font(13.0, REGULAR)));
                allow.setFont(Some(&font(13.0, REGULAR)));
            }
            for q in questions {
                let name = string(&q["id"]);
                if name.is_empty() {
                    continue;
                }
                let key = field("question", name);
                self.add_text(string(&q["header"]), false, true);
                self.add_text(string(&q["question"]), false, false);
                let options = array(&q["options"]);
                if !options.is_empty() {
                    let mut choices = Vec::new();
                    for option in options {
                        if let Some(label) = option["label"].as_str() {
                            choices.push((label.to_owned(), json!(label)));
                            let description = string(&option["description"]);
                            if !description.is_empty() {
                                self.add_text(&format!("{label} — {description}"), false, true);
                            }
                        }
                    }
                    if q["isOther"] == true {
                        choices.push(("Other…".into(), Value::Null));
                    }
                    self.add_choice(key.clone(), choices);
                    self.grid_last_field("Choice");
                    if self
                        .data
                        .borrow()
                        .draft()
                        .get(&key)
                        .is_some_and(Value::is_null)
                    {
                        self.add_entry(field("other", name), q["isSecret"] == true, "Other answer");
                        self.grid_last_field("Other");
                    }
                } else {
                    self.add_entry(
                        key,
                        q["isSecret"] == true,
                        if inline { "Reply…" } else { "Answer" },
                    );
                    if !inline {
                        self.grid_last_field("Answer");
                    }
                }
            }
            let has_dictation = self.data.borrow().dictation.is_some();
            dictate.setHidden(!has_dictation);
            dictate.removeFromSuperview();
            if inline {
                self.surface.addSubview(&dictate);
            } else {
                self.root.addSubview(&dictate);
            }
        } else if mcp {
            self.add_text(
                &format!(
                    "Server: {}",
                    params["serverName"].as_str().unwrap_or("Unknown")
                ),
                false,
                true,
            );
            self.add_text(string(&params["message"]), false, false);
            if params["mode"] == "url" {
                self.add_text(string(&params["url"]), true, false);
                allow.setTitle(&ns("Continue"));
                secondary.setHidden(false);
                secondary.setTitle(&ns("Open URL"));
            } else {
                let schema = &params["requestedSchema"];
                let props = if params["mode"] == "form" {
                    schema["properties"].as_object()
                } else {
                    None
                };
                if let Some(props) = props.filter(|p| !p.is_empty()) {
                    let sorted: BTreeMap<_, _> = props.iter().collect();
                    for (name, spec) in sorted {
                        let label = spec["title"].as_str().unwrap_or(name);
                        let required = array(&schema["required"]).iter().any(|v| v == name);
                        let caption = format!("{label}{}", if required { " *" } else { "" });
                        self.add_text(string(&spec["description"]), false, true);
                        let key = field("field", name);
                        let enums = array(&spec["enum"]);
                        let one_of = array(&spec["oneOf"]);
                        if !enums.is_empty() || !one_of.is_empty() || spec["type"] == "boolean" {
                            let mut choices = Vec::new();
                            if spec["type"] == "boolean" {
                                choices.push(("Yes".into(), json!("true")));
                                choices.push(("No".into(), json!("false")));
                            } else if !one_of.is_empty() {
                                for opt in one_of {
                                    if let Some(v) = opt["const"].as_str() {
                                        choices.push((
                                            opt["title"].as_str().unwrap_or(v).to_owned(),
                                            json!(v),
                                        ));
                                    }
                                }
                            } else {
                                for (i, opt) in enums.iter().enumerate() {
                                    if let Some(v) = opt.as_str() {
                                        let title = array(&spec["enumNames"])
                                            .get(i)
                                            .and_then(Value::as_str)
                                            .unwrap_or(v);
                                        choices.push((title.to_owned(), json!(v)));
                                    }
                                }
                            }
                            self.add_choice(key, choices);
                        } else if spec["type"] == "array" {
                            self.add_text(&pretty(&spec["items"]), true, true);
                            self.add_entry(key, false, "JSON array");
                        } else {
                            self.add_entry(key, false, label);
                        }
                        self.grid_last_field(&caption);
                    }
                } else {
                    self.add_text(&pretty(schema), true, true);
                    self.add_entry("__json__".into(), false, "JSON object");
                }
            }
        } else {
            self.add_text(
                &format!(
                    "Unsupported request: {}",
                    if method.is_empty() { "Unknown" } else { method }
                ),
                true,
                false,
            );
            allow.setHidden(true);
            deny.setTitle(&ns("Reject"));
        }
        pages.setHidden(count < 2);
        pages.setEnabled_forSegment(index > 0, 0);
        pages.setEnabled_forSegment(index + 1 < count, 1);
        pages.setToolTip(Some(&ns(&format!("Request {} of {count}", index + 1))));
        self.update_buttons();
        self.layout();
        let clip = self.scroll.contentView();
        clip.scrollToPoint(NSPoint::ZERO);
        self.scroll.reflectScrolledClipView(&clip);
    }
}

fn form_value(draft: &Map<String, Value>, name: &str, schema: &Value) -> Result<Option<Value>, ()> {
    let text = string(draft.get(&field("field", name)).unwrap_or(&Value::Null));
    if text.is_empty() {
        return Ok(None);
    }
    let kind = string(&schema["type"]);
    match kind {
        "boolean" => match text {
            "true" => Ok(Some(json!(true))),
            "false" => Ok(Some(json!(false))),
            _ => Err(()),
        },
        "number" | "integer" | "array" => {
            let value: Value = serde_json::from_str(text).map_err(|_| ())?;
            if kind == "array" {
                let items = value.as_array().ok_or(())?;
                let item_schema = &schema["items"];
                let enums = array(&item_schema["enum"]);
                let allowed: Vec<&Value> = if enums.is_empty() {
                    array(&item_schema["anyOf"])
                        .iter()
                        .filter_map(|v| v.get("const"))
                        .collect()
                } else {
                    enums.iter().collect()
                };
                if !allowed.is_empty() && items.iter().any(|v| !allowed.contains(&v)) {
                    return Err(());
                }
                if schema["minItems"]
                    .as_u64()
                    .is_some_and(|n| items.len() < n as usize)
                    || schema["maxItems"]
                        .as_u64()
                        .is_some_and(|n| items.len() > n as usize)
                {
                    return Err(());
                }
            } else {
                let n = value.as_f64().ok_or(())?;
                if kind == "integer" && n.fract() != 0.0 {
                    return Err(());
                }
                if schema["minimum"].as_f64().is_some_and(|min| n < min)
                    || schema["maximum"].as_f64().is_some_and(|max| n > max)
                {
                    return Err(());
                }
            }
            Ok(Some(value))
        }
        _ => {
            let len = text.encode_utf16().count();
            if schema["minLength"]
                .as_u64()
                .is_some_and(|n| len < n as usize)
                || schema["maxLength"]
                    .as_u64()
                    .is_some_and(|n| len > n as usize)
            {
                return Err(());
            }
            Ok(Some(json!(text)))
        }
    }
}

fn response(request: &Value, draft: &Map<String, Value>) -> Option<Value> {
    if draft.get("__sent__") == Some(&json!(true)) {
        return None;
    }
    let params = &request["params"];
    match string(&request["method"]) {
        QUESTION => {
            let questions = array(&params["questions"]);
            if questions.is_empty() {
                return None;
            }
            let mut answers = Map::new();
            for q in questions {
                let name = string(&q["id"]);
                if name.is_empty() {
                    return None;
                }
                let value = draft.get(&field("question", name))?;
                let answer = if value.is_null() {
                    string(draft.get(&field("other", name))?)
                } else {
                    string(value)
                };
                if answer.is_empty() {
                    return None;
                }
                answers.insert(name.to_owned(), json!({"answers": [answer]}));
            }
            Some(json!({"answers": answers}))
        }
        MCP if params["mode"] == "url" => {
            if draft.get("__opened__") != Some(&json!(true)) {
                return None;
            }
            Some(json!({"action": "accept", "content": null, "_meta": null}))
        }
        MCP => {
            let schema = &params["requestedSchema"];
            let props = if params["mode"] == "form" {
                schema["properties"].as_object()
            } else {
                None
            };
            let mut content = Map::new();
            if let Some(props) = props.filter(|p| !p.is_empty()) {
                for (name, spec) in props {
                    match form_value(draft, name, spec).ok()? {
                        Some(value) => {
                            content.insert(name.clone(), value);
                        }
                        None if array(&schema["required"]).iter().any(|v| v == name) => {
                            return None;
                        }
                        None => {}
                    }
                }
            } else {
                let value: Value = serde_json::from_str(string(draft.get("__json__")?)).ok()?;
                content.clone_from(value.as_object()?);
            }
            Some(json!({"action": "accept", "content": content, "_meta": null}))
        }
        _ => None,
    }
}

fn permission_result(request: &Value) -> Value {
    let mut permissions = Map::new();
    for key in ["network", "fileSystem"] {
        if request["params"]["permissions"][key].is_object() {
            permissions.insert(
                key.to_owned(),
                request["params"]["permissions"][key].clone(),
            );
        }
    }
    json!({"permissions": permissions, "scope": "turn"})
}

fn confirmation_result(request: &Value, response: isize) -> Option<Value> {
    let method = string(&request["method"]);
    if !matches!(method, COMMAND | FILE | PERMISSION) {
        return None;
    }
    if response == NSAlertFirstButtonReturn {
        return Some(if method == PERMISSION {
            json!({"permissions": {}, "scope": "turn"})
        } else {
            json!({"decision": "decline"})
        });
    }
    if response == NSAlertSecondButtonReturn {
        return Some(if method == PERMISSION {
            permission_result(request)
        } else {
            json!({"decision": "accept"})
        });
    }
    if response == NSAlertThirdButtonReturn && method != PERMISSION {
        return Some(json!({"decision": "acceptForSession"}));
    }
    None
}

fn same_control(a: &NSControl, b: &NSControl) -> bool {
    std::ptr::eq(a, b)
}
fn object_is(obj: &AnyObject, ptr: *const ()) -> bool {
    std::ptr::eq(obj as *const AnyObject as *const (), ptr)
}
fn ptr<T>(obj: &T) -> *const () {
    obj as *const T as *const ()
}

impl Inner {
    fn changed(&self, note: &NSNotification) {
        let Some(obj) = note.object() else {
            return;
        };
        let update = {
            let d = self.data.borrow();
            d.fields.iter().find_map(|f| match &f.kind {
                FieldKind::Text(t) if object_is(&obj, ptr(&**t)) => {
                    Some((f.name.clone(), json!(t.stringValue().to_string())))
                }
                _ => None,
            })
        };
        if let Some((name, value)) = update {
            self.data.borrow_mut().put(name, value);
            self.update_buttons();
        }
    }

    fn editing(&self, note: &NSNotification, editing: bool) {
        let Some(obj) = note.object() else {
            return;
        };
        let (reply, dictate, field) = {
            let d = self.data.borrow();
            let reply = d.reply.as_ref().is_some_and(|f| object_is(&obj, ptr(&**f)));
            let field = d.fields.iter().find_map(|f| match &f.kind {
                FieldKind::Text(t) if object_is(&obj, ptr(&**t)) => Some(t.clone()),
                _ => None,
            });
            (reply, d.dictate.clone(), field)
        };
        if reply {
            self.surface.ivars().editing.set(editing);
            self.surface.setNeedsDisplay(true);
        }
        if editing && let Some(field) = field {
            let secure = field.isKindOfClass(NSSecureTextField::class());
            let mut d = self.data.borrow_mut();
            d.dictation = if secure { None } else { Some(field) };
            drop(d);
            if let Some(dictate) = dictate {
                dictate.setEnabled(!secure);
            }
        }
    }

    fn command(&self, command: Sel) -> bool {
        let (question, allow, deny) = {
            let d = self.data.borrow();
            (
                d.request()
                    .is_some_and(|r| string(&r["method"]) == QUESTION),
                d.allow.clone(),
                d.deny.clone(),
            )
        };
        if !question {
            return false;
        }
        if command == sel!(insertNewline:) {
            if allow.is_some_and(|b| b.isEnabled()) {
                self.allow();
            }
            true
        } else if command == sel!(cancelOperation:) {
            if deny.is_some_and(|b| b.isEnabled()) {
                self.deny();
            }
            true
        } else {
            false
        }
    }

    fn action(&self, sender: &NSControl) {
        enum Action {
            Deny,
            Allow,
            Secondary,
            Dictate,
            Page(isize),
            Choice(String, Value),
        }
        let action = {
            let d = self.data.borrow();
            if d.deny.as_ref().is_some_and(|b| same_control(b, sender)) {
                Some(Action::Deny)
            } else if d.allow.as_ref().is_some_and(|b| same_control(b, sender)) {
                Some(Action::Allow)
            } else if d
                .secondary
                .as_ref()
                .is_some_and(|b| same_control(b, sender))
            {
                Some(Action::Secondary)
            } else if d.dictate.as_ref().is_some_and(|b| same_control(b, sender)) {
                Some(Action::Dictate)
            } else if let Some(p) = d.pages.as_ref().filter(|p| same_control(p, sender)) {
                Some(Action::Page(p.selectedSegment()))
            } else {
                d.fields.iter().find_map(|f| match &f.kind {
                    FieldKind::Choice(p, values) if same_control(p, sender) => {
                        let index = p.indexOfSelectedItem();
                        usize::try_from(index)
                            .ok()
                            .and_then(|i| values.get(i))
                            .map(|v| Action::Choice(f.name.clone(), v.clone()))
                    }
                    _ => None,
                })
            }
        };
        match action {
            Some(Action::Deny) => self.deny(),
            Some(Action::Allow) => self.allow(),
            Some(Action::Secondary) => self.session(),
            Some(Action::Dictate) => self.dictate(),
            Some(Action::Page(segment)) => {
                let changed = {
                    let mut d = self.data.borrow_mut();
                    if segment == 0 && d.index > 0 {
                        d.index -= 1;
                        true
                    } else if segment == 1 && d.index + 1 < d.requests.len() {
                        d.index += 1;
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    self.rebuild();
                    self.focus_question();
                    self.relayout();
                }
            }
            Some(Action::Choice(name, value)) => {
                let was_other = self
                    .data
                    .borrow()
                    .draft()
                    .get(&name)
                    .is_some_and(Value::is_null);
                let is_other = value.is_null();
                self.data.borrow_mut().put(name.clone(), value);
                if was_other != is_other {
                    let y = self.scroll.contentView().bounds().origin.y;
                    self.rebuild();
                    self.restore_scroll(y);
                    if is_other && let Some(name) = name.strip_prefix("question: ") {
                        let other = field("other", name);
                        let focus = {
                            let d = self.data.borrow();
                            d.fields.iter().find_map(|f| match &f.kind {
                                FieldKind::Text(t) if f.name == other => Some(t.clone()),
                                _ => None,
                            })
                        };
                        if let (Some(f), Some(w)) = (focus, self.root.window()) {
                            w.makeFirstResponder(Some(&f));
                            self.document.scrollRectToVisible(f.frame());
                        }
                    }
                    self.relayout();
                } else {
                    self.update_buttons();
                }
            }
            None => {}
        }
    }

    fn update_buttons(&self) {
        let (request, draft, deny, allow, secondary) = {
            let d = self.data.borrow();
            let Some(request) = d.request().cloned() else {
                return;
            };
            (
                request,
                d.draft(),
                d.deny.clone().unwrap(),
                d.allow.clone().unwrap(),
                d.secondary.clone().unwrap(),
            )
        };
        let method = string(&request["method"]);
        let params = &request["params"];
        let sent = draft.get("__sent__") == Some(&json!(true));
        let input = method == QUESTION || method == MCP;
        let mut valid = !sent && (!input || response(&request, &draft).is_some());
        if method == FILE
            && array(&params["changes"]).is_empty()
            && string(&params["grantRoot"]).is_empty()
        {
            valid = false;
        }
        if method == COMMAND
            && string(&params["command"]).is_empty()
            && params["networkApprovalContext"]
                .as_object()
                .is_none_or(|o| o.is_empty())
        {
            valid = false;
        }
        allow.setEnabled(valid);
        deny.setEnabled(!sent);
        let mut secondary_valid = !sent;
        if method == FILE || method == COMMAND {
            secondary_valid &= valid;
        }
        if method == MCP && params["mode"] == "url" {
            secondary_valid &= valid_url(string(&params["url"])).is_some();
        }
        secondary.setEnabled(secondary_valid);
    }

    fn send(&self, result: Option<Value>, reject: bool) {
        let event = {
            let mut d = self.data.borrow_mut();
            let Some(request) = d.request() else {
                return;
            };
            let id = request["id"].clone();
            if id.is_null()
                || d.draft().get("__sent__") == Some(&json!(true))
                || self.submit.borrow().is_none()
            {
                return;
            }
            d.put("__sent__".into(), json!(true));
            if reject {
                json!({"action": "reject", "id": id})
            } else {
                json!({"action": "answer", "id": id, "result": result.unwrap_or_else(|| json!({}))})
            }
        };
        self.update_buttons();
        let callback = self.submit.borrow().clone();
        if let Some(callback) = callback {
            callback(event);
        }
    }

    fn deny(&self) {
        let method = self
            .data
            .borrow()
            .request()
            .map(|r| string(&r["method"]).to_owned())
            .unwrap_or_default();
        let result = match method.as_str() {
            COMMAND | FILE => Some(json!({"decision": "decline"})),
            PERMISSION => Some(json!({"permissions": {}, "scope": "turn"})),
            MCP => Some(json!({"action": "decline", "content": null, "_meta": null})),
            QUESTION => Some(json!({"answers": {}})),
            _ => None,
        };
        let reject = result.is_none();
        self.send(result, reject);
    }

    fn confirm(&self) {
        let (key, request, details, enabled) = {
            let d = self.data.borrow();
            let Some(request) = d.request().cloned() else {
                return;
            };
            let details = d
                .rows
                .iter()
                .filter_map(|row| row.label.as_ref())
                .map(|label| label.stringValue().to_string())
                .collect::<Vec<_>>()
                .join("\n\n");
            (
                d.key.clone(),
                request,
                details,
                d.allow.as_ref().is_some_and(|b| b.isEnabled()),
            )
        };
        let method = string(&request["method"]);
        if !matches!(method, COMMAND | FILE | PERMISSION) || !enabled {
            return;
        }
        let Some(window) = self.root.window() else {
            return;
        };
        if window.attachedSheet().is_some() {
            return;
        }
        let alert = NSAlert::new(mtm());
        let title = match method {
            COMMAND if request["params"]["kind"] == "writeStdin" => {
                "Allow input to a running command?"
            }
            COMMAND => "Allow this command?",
            FILE => "Allow these file changes?",
            _ => "Grant additional permissions?",
        };
        alert.setMessageText(&ns(title));
        alert.setInformativeText(&ns(if method == PERMISSION {
            "Granting applies to the current turn."
        } else {
            "Choose the scope of this approval."
        }));
        if !details.is_empty() {
            let label = NSTextField::wrappingLabelWithString(&ns(&details), mtm());
            label.setFont(Some(&font(13.0, REGULAR)));
            label.setTextColor(Some(&NSColor::labelColor()));
            label.setSelectable(true);
            label.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
            let height = label
                .sizeThatFits(NSSize::new(416.0, 1.0e6))
                .height
                .ceil()
                .max(24.0)
                + 8.0;
            let document = ApprovalCanvas::create(0, Weak::new());
            document.setFrame(rect(0.0, 0.0, 432.0, height));
            label.setFrame(rect(8.0, 4.0, 416.0, height - 8.0));
            document.addSubview(&label);
            let scroll = NSScrollView::new(mtm());
            scroll.setBorderType(NSBorderType::NoBorder);
            scroll.setHasVerticalScroller(true);
            scroll.setAutohidesScrollers(true);
            scroll.setFrame(rect(0.0, 0.0, 432.0, height.min(240.0)));
            scroll.setDocumentView(Some(&document));
            alert.setAccessoryView(Some(&scroll));
        }
        // The default action refuses the request. Granting requires selecting
        // a separate, explicitly named scope.
        alert.addButtonWithTitle(&ns(if method == PERMISSION {
            "Deny"
        } else {
            "Decline"
        }));
        alert.addButtonWithTitle(&ns(if method == PERMISSION {
            "Grant for turn"
        } else {
            "Allow once"
        }));
        if method != PERMISSION {
            alert.addButtonWithTitle(&ns("Allow for session"));
        }
        let weak = self.weak.clone();
        let completion = RcBlock::new(move |response: isize| {
            let Some(owner) = weak.upgrade() else { return };
            // A request may be replaced or removed while its sheet is open.
            // Consent only applies to the exact request displayed.
            let current = {
                let d = owner.data.borrow();
                d.key == key
                    && d.request() == Some(&request)
                    && d.draft().get("__sent__") != Some(&json!(true))
                    && d.allow.as_ref().is_some_and(|b| b.isEnabled())
            };
            if !current {
                return;
            }
            if let Some(result) = confirmation_result(&request, response) {
                owner.send(Some(result), false);
            }
        });
        alert.beginSheetModalForWindow_completionHandler(&window, Some(&completion));
    }

    fn allow(&self) {
        if self
            .data
            .borrow()
            .request()
            .is_some_and(|r| matches!(string(&r["method"]), COMMAND | FILE | PERMISSION))
        {
            self.confirm();
            return;
        }
        let result = {
            let d = self.data.borrow();
            let Some(r) = d.request() else {
                return;
            };
            response(r, &d.draft())
        };
        if let Some(result) = result {
            self.send(Some(result), false);
        }
    }

    fn session(&self) {
        let request = self.data.borrow().request().cloned();
        let Some(r) = request else {
            return;
        };
        match string(&r["method"]) {
            // Confirmation scopes are only granted from the native sheet.
            COMMAND | FILE | PERMISSION => {}
            MCP if r["params"]["mode"] == "url" => {
                if let Some(url) = valid_url(string(&r["params"]["url"]))
                    && NSWorkspace::sharedWorkspace().openURL(&url)
                {
                    self.data.borrow_mut().put("__opened__".into(), json!(true));
                    self.update_buttons();
                }
            }
            _ => {}
        }
    }

    fn dictate(&self) {
        let field = self.data.borrow().dictation.clone();
        let (Some(field), Some(window)) = (field, self.root.window()) else {
            return;
        };
        window.makeFirstResponder(Some(&field));
        let app = objc2_app_kit::NSApplication::sharedApplication(mtm());
        // SAFETY: startDictation: is an AppKit responder action, with the field as sender.
        let started = unsafe { app.sendAction_to_from(sel!(startDictation:), None, Some(&field)) };
        if !started {
            let alert = NSAlert::new(mtm());
            alert.setMessageText(&ns("Start dictation"));
            alert.setInformativeText(&ns("Enable Dictation in System Settings → Keyboard, then use your configured Dictation shortcut."));
            alert.addButtonWithTitle(&ns("OK"));
            alert.beginSheetModalForWindow_completionHandler(&window, None);
        }
    }
}

fn valid_url(s: &str) -> Option<Retained<NSURL>> {
    let url = url::Url::parse(s).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return None;
    }
    NSURL::URLWithString(&ns(s))
}

impl Inner {
    fn measure_body(&self, width: f64, place: bool) -> f64 {
        let d = self.data.borrow();
        let mut y = 0.0;
        for row in &d.rows {
            let height = if let Some((grid, label)) = &row.grid {
                let caption_width = (width * 0.32).clamp(64.0, 144.0);
                if place {
                    grid.columnAtIndex(0).setWidth(caption_width);
                    grid.columnAtIndex(1)
                        .setWidth((width - caption_width - 12.0).max(1.0));
                }
                label
                    .sizeThatFits(NSSize::new(caption_width, 1.0e6))
                    .height
                    .ceil()
                    .max(26.0)
            } else {
                row.label.as_ref().map_or(26.0, |label| {
                    label
                        .sizeThatFits(NSSize::new(width.max(1.0), 1.0e6))
                        .height
                        .ceil()
                        .max(18.0)
                        + 3.0
                })
            };
            if place {
                row.view.setFrame(rect(0.0, y, width.max(1.0), height));
            }
            y += height + row.gap;
        }
        (y - 4.0).max(0.0)
    }

    fn place_buttons(&self, top: f64, width: f64, left: f64, place: bool) -> f64 {
        let (allow, secondary, deny, dictate, inline) = {
            let d = self.data.borrow();
            (
                d.allow.clone().unwrap(),
                d.secondary.clone().unwrap(),
                d.deny.clone().unwrap(),
                d.dictate.clone().unwrap(),
                d.inline,
            )
        };
        let mut x = width;
        let mut y = top;
        let mut has_button = false;
        for (button, is_dictate) in [
            (&allow, false),
            (&secondary, false),
            (&deny, false),
            (&dictate, true),
        ] {
            if button.isHidden() || (is_dictate && inline) {
                continue;
            }
            let w = if is_dictate {
                34.0
            } else {
                (button.sizeThatFits(NSSize::new(1.0e6, 28.0)).width.ceil() + 8.0).max(60.0)
            }
            .min(width);
            if has_button && x - w < 0.0 {
                x = width;
                y += 33.0;
            }
            if place {
                button.setFrame(rect(left + x - w, y, w, 28.0));
            }
            x -= w + 6.0;
            has_button = true;
        }
        if has_button { y + 28.0 - top } else { 0.0 }
    }

    fn preferred_height(&self) -> f64 {
        let d = self.data.borrow();
        if d.request().is_none() {
            return 0.0;
        }
        let inline = d.inline;
        drop(d);
        let width = column(self.root.bounds().size.width);
        let content = (width - 44.0).max(1.0);
        let body = self
            .measure_body((content - 14.0).max(1.0), false)
            .min(200.0);
        let actions = if inline {
            if width < 360.0 { 88.0 } else { 54.0 }
        } else {
            self.place_buttons(0.0, content, 0.0, false)
        };
        50.0 + body + 10.0 + actions + 13.0
    }

    fn layout(&self) {
        let (has_request, inline, deny, allow, pages, dictate) = {
            let d = self.data.borrow();
            (
                d.request().is_some(),
                d.inline,
                d.deny.clone(),
                d.allow.clone(),
                d.pages.clone(),
                d.dictate.clone(),
            )
        };
        if !has_request {
            return;
        }
        let (Some(deny), Some(allow), Some(pages), Some(dictate)) = (deny, allow, pages, dictate)
        else {
            return;
        };
        let bounds_width = self.root.bounds().size.width;
        let width = column(bounds_width);
        let left = gutter(bounds_width);
        let content = (width - 44.0).max(1.0);
        let page_width = if pages.isHidden() { 0.0 } else { 64.0 };
        self.icon.setFrame(rect(left + 22.0, 18.0, 18.0, 18.0));
        self.title
            .setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        self.title.setFrame(rect(
            left + 47.0,
            14.0,
            (width - page_width - 73.0).max(1.0),
            26.0,
        ));
        if !pages.isHidden() {
            pages.setFrame(rect(left + width - 82.0, 14.0, 60.0, 26.0));
        }
        let body = self.measure_body((content - 14.0).max(1.0), true);
        let body_height = body.min(200.0);
        self.data.borrow_mut().body = body_height;
        self.scroll
            .setFrame(rect(left + 22.0, 50.0, content, body_height));
        self.document.setFrame(rect(
            0.0,
            0.0,
            (content - 14.0).max(1.0),
            body.max(body_height),
        ));
        if inline {
            let reply_width = (width - 20.0).max(1.0);
            let stacked = width < 360.0;
            self.surface.setFrame(rect(
                left + 10.0,
                60.0 + body_height,
                reply_width,
                if stacked { 88.0 } else { 54.0 },
            ));
            self.pencil
                .setFrame(rect(16.0, if stacked { 12.0 } else { 18.0 }, 17.0, 17.0));
            allow.setFrame(rect(
                (reply_width - 74.0).max(0.0),
                if stacked { 46.0 } else { 8.0 },
                64.0,
                38.0,
            ));
            deny.setFrame(rect(
                (reply_width - 136.0).max(0.0),
                if stacked { 46.0 } else { 8.0 },
                56.0,
                38.0,
            ));
            dictate.setFrame(rect(
                if stacked {
                    10.0
                } else {
                    (reply_width - 182.0).max(0.0)
                },
                if stacked { 48.0 } else { 10.0 },
                32.0,
                34.0,
            ));
            let reply = self.data.borrow().reply.clone();
            if let Some(reply) = reply {
                let inset = if stacked {
                    58.0
                } else if dictate.isHidden() {
                    205.0
                } else {
                    240.0
                };
                reply.setFrame(rect(
                    46.0,
                    if stacked { 4.0 } else { 10.0 },
                    (reply_width - inset).max(1.0),
                    34.0,
                ));
            }
        } else {
            self.place_buttons(60.0 + body_height, content, left + 22.0, true);
        }
    }
}

impl Approval {
    // The probe creates an offscreen window and captures all answers locally.
    pub(super) fn exercise_question_controls() -> bool {
        use objc2_app_kit::{NSBackingStoreType, NSWindow, NSWindowStyleMask};
        // SAFETY: This main-thread fixture owns its offscreen window.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm()),
                rect(0.0, 0.0, 640.0, 480.0),
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        // SAFETY: Rust retains the window until the fixture finishes.
        unsafe {
            window.setReleasedWhenClosed(false);
        }
        let view = Self::new();
        view.0.root.setFrame(rect(0.0, 0.0, 640.0, 400.0));
        window.setContentView(Some(&view.view()));
        let events = Rc::new(RefCell::new(Vec::<Value>::new()));
        let captured = events.clone();
        view.set_submit(Box::new(move |event| captured.borrow_mut().push(event)));
        let free = json!({"id":"free","method":QUESTION,"params":{"questions":[{"id":"text","question":"What should change?"}]}});
        let multiple = json!({"id":"multiple","method":QUESTION,"params":{"questions":[
            {"id":"choice","question":"Choose","isOther":true,"options":[{"label":"First"},{"label":"Second"}]},
            {"id":"detail","question":"Explain"}]}});
        let approval = json!({"id":"approval","method":COMMAND,"params":{"command":"echo test"}});
        let skip = json!({"id":"skip","method":QUESTION,"params":{"questions":[{"id":"skip","question":"Skip this?"}]}});
        view.apply(&json!({"key":"fixture","requests":[free,multiple,approval,skip]}));
        // A momentary segment is selected only during a physical click. The fixture
        // selects it programmatically, so use persistent selection for this window.
        view.0
            .data
            .borrow()
            .pages
            .as_ref()
            .unwrap()
            .setTrackingMode(NSSegmentSwitchTracking::SelectOne);
        let mut ok = {
            let d = view.0.data.borrow();
            d.inline
                && !d.dictate.as_ref().unwrap().isHidden()
                && !d.deny.as_ref().unwrap().isHidden()
                && !d.allow.as_ref().unwrap().isEnabled()
        };
        let Some(reply) = view.0.data.borrow().reply.clone() else {
            return false;
        };
        ok &= window.makeFirstResponder(Some(&reply)) && reply.currentEditor().is_some();
        fn change(view: &Approval, field: &NSTextField, value: &str) {
            field.setStringValue(&ns(value));
            // SAFETY: The notification carries the text field it describes.
            let note = unsafe {
                NSNotification::notificationWithName_object(
                    &ns("NSControlTextDidChangeNotification"),
                    Some(field),
                )
            };
            view.0.changed(&note);
        }
        fn page(view: &Approval) {
            let pages = view.0.data.borrow().pages.clone().unwrap();
            pages.setSelectedSegment(1);
            view.0.action(&pages);
        }
        change(&view, &reply, "A free reply");
        ok &= view.0.data.borrow().allow.as_ref().unwrap().isEnabled();
        view.0.command(sel!(insertNewline:));
        ok &= events
            .borrow()
            .first()
            .is_some_and(|e| e["result"]["answers"]["text"]["answers"] == json!(["A free reply"]));
        page(&view);
        let choice = {
            let d = view.0.data.borrow();
            ok &= !d.inline && !d.allow.as_ref().unwrap().isEnabled();
            let Some(control) = d.fields.iter().find_map(|f| match &f.kind {
                FieldKind::Choice(p, _) if f.name == "question: choice" => Some(p.clone()),
                _ => None,
            }) else {
                return false;
            };
            control
        };
        choice.selectItemAtIndex(3);
        view.0.action(&choice);
        let other = {
            let d = view.0.data.borrow();
            ok &= !d.allow.as_ref().unwrap().isEnabled();
            let Some(control) = d.fields.iter().find_map(|f| match &f.kind {
                FieldKind::Text(t) if f.name == "other: choice" => Some(t.clone()),
                _ => None,
            }) else {
                return false;
            };
            control
        };
        change(&view, &other, "Custom");
        let choice = {
            let d = view.0.data.borrow();
            let Some(control) = d.fields.iter().find_map(|f| match &f.kind {
                FieldKind::Choice(p, _) => Some(p.clone()),
                _ => None,
            }) else {
                return false;
            };
            control
        };
        choice.selectItemAtIndex(1);
        view.0.action(&choice);
        let detail = {
            let d = view.0.data.borrow();
            let Some(control) = d.fields.iter().find_map(|f| match &f.kind {
                FieldKind::Text(t) if f.name == "question: detail" => Some(t.clone()),
                _ => None,
            }) else {
                return false;
            };
            control
        };
        change(&view, &detail, "More detail");
        ok &= view.0.data.borrow().allow.as_ref().unwrap().isEnabled();
        view.0.allow();
        ok &= events
            .borrow()
            .get(1)
            .is_some_and(|e| e["result"]["answers"]["choice"]["answers"] == json!(["First"]));
        page(&view);
        view.0.deny();
        ok &= events
            .borrow()
            .get(2)
            .is_some_and(|e| e["result"]["decision"] == "decline");
        page(&view);
        view.0.command(sel!(cancelOperation:));
        ok &= events
            .borrow()
            .get(3)
            .is_some_and(|e| e["result"]["answers"] == json!({}));
        window.close();
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmations_preserve_scope_and_refuse_unknown_responses() {
        for method in [COMMAND, FILE] {
            let request = json!({"method": method});
            assert_eq!(
                confirmation_result(&request, NSAlertFirstButtonReturn),
                Some(json!({"decision": "decline"}))
            );
            assert_eq!(
                confirmation_result(&request, NSAlertSecondButtonReturn),
                Some(json!({"decision": "accept"}))
            );
            assert_eq!(
                confirmation_result(&request, NSAlertThirdButtonReturn),
                Some(json!({"decision": "acceptForSession"}))
            );
            assert_eq!(confirmation_result(&request, -1), None);
        }
        let request = json!({"method": PERMISSION, "params": {"permissions": {
            "network": {"enabled": true}, "fileSystem": {"read": ["/tmp"]}, "unknown": {"enabled": true}
        }}});
        assert_eq!(
            confirmation_result(&request, NSAlertFirstButtonReturn),
            Some(json!({"permissions": {}, "scope": "turn"}))
        );
        assert_eq!(
            confirmation_result(&request, NSAlertSecondButtonReturn),
            Some(json!({
                "permissions": {"network": {"enabled": true}, "fileSystem": {"read": ["/tmp"]}}, "scope": "turn"
            }))
        );
        assert_eq!(
            confirmation_result(&request, NSAlertThirdButtonReturn),
            None
        );
        assert_eq!(
            confirmation_result(&json!({"method": QUESTION}), NSAlertSecondButtonReturn),
            None
        );
    }

    #[test]
    fn secret_question_requires_an_explicit_answer() {
        let request = json!({"method": QUESTION, "params": {"questions": [
            {"id": "secret", "isSecret": true, "question": "Enter a value"}
        ]}});
        let mut draft = Map::new();
        assert_eq!(response(&request, &draft), None);
        draft.insert(field("question", "secret"), json!("private"));
        assert_eq!(
            response(&request, &draft),
            Some(json!({"answers": {"secret": {"answers": ["private"]}}}))
        );
        draft.insert("__sent__".into(), json!(true));
        assert_eq!(response(&request, &draft), None);
    }
}
