//! Native, selectable conversation history and its reading position.

mod model;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Instant;

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{ClassType, DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSBezelStyle, NSBezierPath, NSButton, NSButtonType, NSCellImagePosition, NSColor,
    NSImage, NSImageView, NSMenu, NSMenuItem, NSProgressIndicator, NSScrollView, NSTextField,
    NSTextView, NSTrackingArea, NSTrackingAreaOptions, NSView,
};
use objc2_foundation::{
    NSDate, NSDateFormatter, NSNotification, NSNotificationCenter, NSObject, NSPoint, NSRect,
    NSSize, NSString, ns_string,
};
use serde_json::{Value, json};

use super::{dark_ui, duration, font, media::MediaView, mtm, rich::RichView};
use model::string;

// Link AVFoundation for the system speech synthesizer used by read aloud.
#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}

// SAFETY: These selectors are used with their documented AppKit signatures on
// main-thread objects. Some AppKit types are intentionally accessed dynamically.
macro_rules! send {
    ($($tokens:tt)*) => {{
        // SAFETY: Each caller supplies the receiver and arguments required by
        // the named AppKit selector on the main thread.
        unsafe { msg_send![$($tokens)*] }
    }};
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w.max(0.0), h.max(0.0)))
}

fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

fn set_frame(view: &NSView, frame: NSRect) {
    if view.frame() != frame {
        view.setFrame(frame);
    }
}

fn column(width: f64) -> f64 {
    (width - 2.0 * (width * 0.05).floor().min(16.0)).clamp(1.0, 768.0)
}

struct RootIvars {
    owner: Weak<Inner>,
}

define_class!(
    // SAFETY: NSView supports subclassing and the overrides forward to AppKit.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = RootIvars]
    struct TimelineRoot;

    impl TimelineRoot {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool { true }

        #[unsafe(method(setFrameSize:))]
        fn frame_size(&self, size: NSSize) {
            let _: () = send![super(self), setFrameSize: size];
            if let Some(owner) = self.ivars().owner.upgrade() { owner.resize(); }
        }

        #[unsafe(method(layout))]
        fn layout_view(&self) {
            let _: () = send![super(self), layout];
            if let Some(owner) = self.ivars().owner.upgrade() { owner.resize(); }
        }

        #[unsafe(method(timelineAction:))]
        fn action(&self, sender: &AnyObject) {
            if let Some(owner) = self.ivars().owner.upgrade() { owner.action(sender); }
        }

        #[unsafe(method(timelineScrolled:))]
        fn scrolled(&self, _: &NSNotification) {
            if let Some(owner) = self.ivars().owner.upgrade() { owner.scrolled(); }
        }

        #[unsafe(method(timelineJumpFrame:))]
        fn jump_frame(&self, _: Option<&AnyObject>) {
            if let Some(owner) = self.ivars().owner.upgrade() { owner.advance_jump(); }
        }

        #[unsafe(method(resetTimelineCopy:))]
        fn reset_copy(&self, button: &NSButton) {
            button.setImage(NSImage::imageWithSystemSymbolName_accessibilityDescription(ns_string!("doc.on.doc"), Some(ns_string!("Copy message"))).as_deref());
        }

        #[unsafe(method(speechSynthesizer:didFinishSpeechUtterance:))]
        fn speech_finished(&self, _: &AnyObject, _: &AnyObject) {
            if let Some(owner) = self.ivars().owner.upgrade() { owner.speech_finished(); }
        }

        #[unsafe(method(speechSynthesizer:didCancelSpeechUtterance:))]
        fn speech_cancelled(&self, _: &AnyObject, _: &AnyObject) {
            if let Some(owner) = self.ivars().owner.upgrade() { owner.speech_finished(); }
        }
    }
);

define_class!(
    // SAFETY: This document view only changes the coordinate system.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    struct Document;

    impl Document {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool { true }
    }
);

struct RowIvars {
    owner: Weak<Inner>,
    key: String,
    bubble: Cell<NSRect>,
    user: Cell<bool>,
    nested: Cell<bool>,
    diff: Cell<bool>,
    scale: Cell<f64>,
    hovered: Cell<bool>,
    focused: Cell<bool>,
    tracking: RefCell<Option<Retained<NSTrackingArea>>>,
}

define_class!(
    // SAFETY: Drawing and tracking use the view's main-thread AppKit context.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = RowIvars]
    struct RowView;

    impl RowView {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool { true }

        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            let iv = self.ivars();
            if iv.user.get() {
                let b = iv.bubble.get();
                if b.size.width <= 0.0 { return; }
                let color = if dark_ui() {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.10, 0.21, 0.39, 1.0)
                } else {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.905, 0.949, 0.992, 1.0)
                };
                color.setFill();
                let radius = 18.0_f64.min(b.size.height / 2.0);
                let path: Retained<AnyObject> = send![NSBezierPath::class(),
                    bezierPathWithRoundedRect: b, xRadius: radius, yRadius: radius];
                let _: () = send![&*path, fill];
            } else if iv.nested.get() {
                NSColor::separatorColor().setFill();
                let line = rect((9.0 * iv.scale.get()).round(), 0.0, 1.0, self.bounds().size.height);
                let _: () = send![NSBezierPath::class(), fillRect: line];
            } else if iv.diff.get() {
                NSColor::separatorColor().setStroke();
                let path: Retained<AnyObject> = send![NSBezierPath::class(), bezierPath];
                let _: () = send![&*path, moveToPoint: NSPoint::new(0.0, 0.5)];
                let _: () = send![&*path, lineToPoint: NSPoint::new(self.bounds().size.width, 0.5)];
                let _: () = send![&*path, stroke];
            }
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking(&self) {
            let _: () = send![super(self), updateTrackingAreas];
            let mut tracking = self.ivars().tracking.borrow_mut();
            if let Some(old) = tracking.take() { let _: () = send![self, removeTrackingArea: &*old]; }
            // Mouse entered/exited, active in key window, in visible rect.
            // SAFETY: The tracking area is owned by this view and calls its
            // mouseEntered:/mouseExited: implementations on the main thread.
            let area = unsafe {
                let alloc: objc2::rc::Allocated<NSTrackingArea> = msg_send![NSTrackingArea::class(), alloc];
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    alloc, rect(0.0, 0.0, 0.0, 0.0), NSTrackingAreaOptions(1 | 2 | 32 | 512),
                    Some(self), None,
                )
            };
            let _: () = send![self, addTrackingArea: &*area];
            *tracking = Some(area);
        }

        #[unsafe(method(mouseEntered:))]
        fn entered(&self, _: &AnyObject) {
            if let Some(owner) = self.ivars().owner.upgrade() { owner.hover(&self.ivars().key, true); }
        }

        #[unsafe(method(mouseExited:))]
        fn exited(&self, _: &AnyObject) {
            if let Some(owner) = self.ivars().owner.upgrade() { owner.hover(&self.ivars().key, false); }
        }
    }
);

struct FooterIvars {
    owner: Weak<Inner>,
    key: String,
}

define_class!(
    // SAFETY: NSButton supports subclassing and the responder methods forward
    // to the superclass before updating the row's action visibility.
    #[unsafe(super = NSButton)]
    #[thread_kind = MainThreadOnly]
    #[ivars = FooterIvars]
    struct FooterButton;

    impl FooterButton {
        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            let accepted: bool = send![super(self), becomeFirstResponder];
            if accepted && let Some(owner) = self.ivars().owner.upgrade() {
                owner.focus(&self.ivars().key, true);
            }
            accepted
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> bool {
            let accepted: bool = send![super(self), resignFirstResponder];
            if accepted && let Some(owner) = self.ivars().owner.upgrade() {
                owner.focus(&self.ivars().key, false);
            }
            accepted
        }
    }
);

impl FooterButton {
    fn create(owner: Weak<Inner>, key: String) -> Retained<NSButton> {
        let this = Self::alloc(mtm()).set_ivars(FooterIvars { owner, key });
        // SAFETY: NSButton initializes the allocated subclass and its ivars.
        let view: Retained<Self> =
            unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 0.0, 0.0)] };
        view.into_super()
    }
}

enum Content {
    Rich(RichView),
    Text(Retained<NSTextView>),
    Empty,
}

struct Row {
    view: Retained<RowView>,
    descriptor: Value,
    content: Content,
    media: Option<MediaView>,
    header: Option<Retained<NSButton>>,
    disclosure: Option<Retained<NSButton>>,
    icon: Option<Retained<NSImageView>>,
    spinner: Option<Retained<NSProgressIndicator>>,
    heading: Option<Retained<NSTextField>>,
    footer: Vec<Retained<NSButton>>,
    time: Option<Retained<NSTextField>>,
    links: Vec<Retained<NSButton>>,
    tags: Vec<isize>,
    natural_width: f64,
    height: f64,
}

#[derive(Clone)]
enum Action {
    Toggle(String),
    Copy(String),
    Reuse(Value),
    Feedback(String),
    Rate(String, String),
    Speak(String),
    More(String),
    Branch(String),
    Hooks(String),
    Open(String),
    Jump(String),
    Latest,
}

struct Jump {
    key: Option<String>,
    start: f64,
    time: Instant,
    duration: f64,
}

struct State {
    model: Value,
    expanded: HashMap<String, bool>,
    rows: HashMap<String, Row>,
    order: Vec<String>,
    actions: HashMap<isize, Action>,
    next_tag: isize,
    following: bool,
    busy: bool,
    overlap: f64,
    latest: Retained<NSButton>,
    empty_icon: Retained<objc2_app_kit::NSImageView>,
    empty_title: Retained<NSTextField>,
    empty_detail: Retained<NSTextField>,
    ticks: Vec<(Retained<NSButton>, isize)>,
    ratings: HashMap<String, String>,
    speech: Option<(String, Retained<AnyObject>)>,
    jump: Option<Jump>,
}

struct Inner {
    root: Retained<TimelineRoot>,
    scroll: Retained<NSScrollView>,
    document: Retained<Document>,
    state: RefCell<State>,
    submit: Box<dyn Fn(Value)>,
}

pub(super) struct Timeline {
    inner: Rc<Inner>,
}

fn button(title: &str, symbol: Option<&str>, size: f64, root: &TimelineRoot) -> Retained<NSButton> {
    let b = NSButton::new(mtm());
    configure_button(&b, title, symbol, size, root);
    b
}

fn configure_button(
    b: &NSButton,
    title: &str,
    symbol: Option<&str>,
    size: f64,
    root: &TimelineRoot,
) {
    b.setBordered(false);
    b.setTitle(&ns(title));
    b.setFont(Some(&font(size, 0.0)));
    b.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
    if let Some(symbol) = symbol {
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(symbol), None);
        b.setImage(image.as_deref());
        b.setImagePosition(NSCellImagePosition::ImageLeft);
    }
    // SAFETY: The root implements timelineAction: and outlives its buttons.
    unsafe {
        b.setTarget(Some(root));
        b.setAction(Some(sel!(timelineAction:)));
    }
}

fn label(text: &str, size: f64, centered: bool) -> Retained<NSTextField> {
    let l = NSTextField::labelWithString(&ns(text), mtm());
    l.setFont(Some(&font(size, 0.0)));
    l.setTextColor(Some(&NSColor::secondaryLabelColor()));
    if centered {
        let _: () = send![&*l, setAlignment: 1isize];
    }
    l
}

impl TimelineRoot {
    fn new(owner: Weak<Inner>) -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(RootIvars { owner });
        // SAFETY: NSView initializes the allocated subclass and its ivars.
        unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 0.0, 0.0)] }
    }
}

impl RowView {
    fn new(owner: Weak<Inner>, key: String, d: &Value) -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(RowIvars {
            owner,
            key,
            bubble: Cell::new(rect(0.0, 0.0, 0.0, 0.0)),
            user: Cell::new(string(&d["kind"]) == "user"),
            nested: Cell::new(d["nested"].as_bool().unwrap_or_default()),
            diff: Cell::new(string(&d["kind"]) == "diff"),
            scale: Cell::new(d["scale"].as_f64().unwrap_or(1.0)),
            hovered: Cell::new(false),
            focused: Cell::new(false),
            tracking: RefCell::new(None),
        });
        // SAFETY: NSView initializes the allocated subclass and its ivars.
        unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 0.0, 0.0)] }
    }
}

impl Row {
    fn build(owner: &Rc<Inner>, state: &mut State, descriptor: Value) -> Self {
        let key = string(&descriptor["id"]).to_owned();
        let kind = string(&descriptor["kind"]);
        let body = string(&descriptor["body"]);
        let scale = descriptor["scale"].as_f64().unwrap_or(1.0);
        let view = RowView::new(Rc::downgrade(owner), key.clone(), &descriptor);
        let mut row = Self {
            view,
            descriptor: Value::Null,
            content: Content::Empty,
            media: None,
            header: None,
            disclosure: None,
            icon: None,
            spinner: None,
            heading: None,
            footer: Vec::new(),
            time: None,
            links: Vec::new(),
            tags: Vec::new(),
            natural_width: 0.0,
            height: 0.0,
        };
        if kind == "message" {
            let open_owner = Rc::downgrade(owner);
            let height_owner = Rc::downgrade(owner);
            let mut rich = RichView::new(
                move |url| {
                    if let Some(owner) = open_owner.upgrade() {
                        (owner.submit)(json!({"action":"link","url":url}));
                    }
                },
                move || {
                    if let Some(owner) = height_owner.upgrade() {
                        owner.relayout();
                    }
                },
            );
            row.view.addSubview(&rich.view());
            rich.update_text(body, scale);
            row.content = Content::Rich(rich);
        } else if !body.is_empty() {
            let text = text_view(
                body,
                scale,
                kind,
                descriptor["prose"].as_bool().unwrap_or_default(),
            );
            // SAFETY: NSTextView exposes its text system while the view is alive.
            row.natural_width = text_width(&text);
            row.view.addSubview(&text);
            row.content = Content::Text(text);
        }
        if matches!(kind, "user" | "generated")
            && descriptor["attachments"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        {
            let media = MediaView::new();
            media.configure(&descriptor["attachments"]);
            row.view.addSubview(&media.view());
            row.media = Some(media);
        }
        if matches!(kind, "user" | "message" | "generated") {
            if !body.is_empty() {
                row.add_footer(owner, state, &descriptor);
            }
        } else {
            let title = string(&descriptor["title"]);
            let open = descriptor["expanded"].as_bool().unwrap_or_default();
            let can_disclose =
                kind != "pending" && !descriptor["leaf"].as_bool().unwrap_or_default();
            // The title remains clickable, while AppKit draws and manages the
            // disclosure triangle and exposes its expanded state to accessibility.
            let header = button(title, None, 13.0 * scale, &owner.root);
            if can_disclose {
                row.bind(state, &header, Action::Toggle(key.clone()));
                let disclosure = button("", None, 13.0 * scale, &owner.root);
                disclosure.setButtonType(NSButtonType::OnOff);
                disclosure.setBezelStyle(NSBezelStyle::Disclosure);
                disclosure.setBordered(true);
                disclosure.setState(if open { 1 } else { 0 });
                row.bind(state, &disclosure, Action::Toggle(key));
                row.view.addSubview(&disclosure);
                row.disclosure = Some(disclosure);
                header.setToolTip(Some(&ns(if open {
                    "Collapse details"
                } else {
                    "Expand details"
                })));
                // The disclosure is the accessible control for this row.
                let _: () = send![&*header, setAccessibilityElement: false];
                let _: () = send![&*header, setRefusesFirstResponder: true];
            } else {
                // SAFETY: Remove the action from a static status or leaf label.
                unsafe {
                    header.setAction(None);
                    header.setTarget(None);
                }
            }
            let full = string(&descriptor["fullTitle"]);
            if !full.is_empty() {
                let _: () = send![&*header, setAccessibilityLabel: &*ns(full)];
                header.setToolTip(Some(&ns(full)));
            } else if kind == "pending" {
                let _: () =
                    send![&*header, setAccessibilityLabel: &*ns(&format!("Agent status, {title}"))];
            }
            if let Some(disclosure) = &row.disclosure {
                let accessible_title = if full.is_empty() { title } else { full };
                let _: () = send![&**disclosure, setAccessibilityLabel: &*ns(accessible_title)];
                disclosure.setToolTip(Some(&ns(if open {
                    "Collapse details"
                } else {
                    "Expand details"
                })));
            }
            row.view.addSubview(&header);
            row.header = Some(header);
            let icon_name = if kind == "pending" {
                Some(match string(&descriptor["state"]) {
                    "working" => "circle.dotted",
                    "queued" => "clock",
                    "blocked" => "exclamationmark.circle",
                    "failed" => "xmark.circle",
                    _ => "circle",
                })
            } else {
                descriptor["symbol"].as_str()
            };
            if kind == "pending" && string(&descriptor["state"]) == "working" && duration() > 0.0 {
                let spinner = NSProgressIndicator::new(mtm());
                let _: () = send![&*spinner, setStyle: 1usize];
                let _: () = send![&*spinner, setControlSize: 1usize];
                let _: () = send![&*spinner, setIndeterminate: true];
                let _: () = send![&*spinner, setAccessibilityElement: false];
                row.view.addSubview(&spinner);
                let _: () = send![&*spinner, startAnimation: std::ptr::null::<AnyObject>()];
                row.spinner = Some(spinner);
            } else if let Some(name) = icon_name
                && let Some(image) =
                    NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(name), None)
            {
                let icon = NSImageView::new(mtm());
                icon.setImage(Some(&image));
                let color = match string(&descriptor["state"]) {
                    "failed" => NSColor::systemRedColor(),
                    "blocked" => NSColor::systemOrangeColor(),
                    _ => NSColor::secondaryLabelColor(),
                };
                let _: () = send![&*icon, setContentTintColor: &*color];
                let _: () = send![&*icon, setAccessibilityElement: false];
                row.view.addSubview(&icon);
                row.icon = Some(icon);
            }
            let heading = string(&descriptor["detailHeading"]);
            if !heading.is_empty() {
                let heading = label(heading, 13.0 * scale, false);
                row.view.addSubview(&heading);
                row.heading = Some(heading);
            }
            if kind == "agent"
                && let Some(agents) = descriptor["agents"].as_array()
            {
                for agent in agents {
                    let id = string(&agent["id"]);
                    if id.is_empty() {
                        continue;
                    }
                    let status = string(&agent["status"]);
                    let title = if status.is_empty() {
                        "Open thread".into()
                    } else {
                        format!("Open thread · {status}")
                    };
                    let link = button(
                        &title,
                        Some("arrow.up.right.square"),
                        12.0 * scale,
                        &owner.root,
                    );
                    link.setContentTintColor(Some(&NSColor::linkColor()));
                    link.setToolTip(Some(&ns(id)));
                    row.bind(state, &link, Action::Open(id.into()));
                    row.view.addSubview(&link);
                    row.links.push(link);
                }
            }
        }
        row.descriptor = descriptor;
        row
    }

    fn bind(&mut self, state: &mut State, button: &NSButton, action: Action) {
        let tag = state.next_tag;
        state.next_tag += 1;
        state.actions.insert(tag, action);
        self.tags.push(tag);
        let _: () = send![button, setTag: tag];
    }

    fn add_footer(&mut self, owner: &Rc<Inner>, state: &mut State, descriptor: &Value) {
        let key = string(&descriptor["id"]).to_owned();
        let body = string(&descriptor["body"]).to_owned();
        let kind = string(&descriptor["kind"]);
        let mut entries = Vec::new();
        if kind != "message" {
            entries.push((
                "pencil",
                "Edit message in composer",
                Action::Reuse(
                    json!({"action":"reuse","text":body,"attachments":descriptor["attachments"]}),
                ),
            ));
        }
        entries.insert(0, ("doc.on.doc", "Copy message", Action::Copy(body)));
        if descriptor["final"].as_bool().unwrap_or_default() {
            entries.extend([
                ("hand.thumbsup", "Feedback", Action::Feedback(key.clone())),
                ("speaker.wave.2", "Read aloud", Action::Speak(key.clone())),
                ("ellipsis", "More actions", Action::More(key)),
            ]);
        }
        for (symbol, title, action) in entries {
            let b =
                FooterButton::create(Rc::downgrade(owner), string(&descriptor["id"]).to_owned());
            configure_button(&b, "", Some(symbol), 12.0, &owner.root);
            b.setImagePosition(NSCellImagePosition::ImageOnly);
            b.setToolTip(Some(&ns(title)));
            let _: () = send![&*b, setAccessibilityLabel: &*ns(title)];
            b.setAlphaValue(if descriptor["lastAnswer"].as_bool().unwrap_or_default() {
                1.0
            } else {
                0.0
            });
            self.bind(state, &b, action);
            self.view.addSubview(&b);
            self.footer.push(b);
        }
        let seconds = descriptor["time"].as_f64().unwrap_or_default();
        if seconds > 0.0 {
            let date: Retained<AnyObject> =
                send![NSDate::class(), dateWithTimeIntervalSince1970: seconds];
            let formatted: Retained<NSString> = send![NSDateFormatter::class(),
                localizedStringFromDate: &*date, dateStyle: 0isize, timeStyle: 1isize];
            let time = label(
                &formatted.to_string(),
                12.0 * descriptor["scale"].as_f64().unwrap_or(1.0),
                false,
            );
            time.setAlphaValue(if descriptor["lastAnswer"].as_bool().unwrap_or_default() {
                1.0
            } else {
                0.0
            });
            self.view.addSubview(&time);
            self.time = Some(time);
        }
    }

    /// Update a keyed activity row without discarding its controls or an
    /// unchanged selectable text view. Structural changes still rebuild it.
    fn update_activity(&mut self, descriptor: Value) -> bool {
        if self.header.is_none() || string(&descriptor["kind"]) == "pending" {
            return false;
        }
        let mutable = ["title", "body", "expanded", "fullTitle", "detailHeading"];
        let same_structure = |a: &Value, b: &Value| {
            a.as_object().is_some_and(|object| {
                object.iter().all(|(key, value)| {
                    mutable.contains(&key.as_str()) || b.get(key) == Some(value)
                })
            })
        };
        if !same_structure(&self.descriptor, &descriptor)
            || !same_structure(&descriptor, &self.descriptor)
        {
            return false;
        }
        let scale = descriptor["scale"].as_f64().unwrap_or(1.0);
        let kind = string(&descriptor["kind"]);
        let title = string(&descriptor["title"]);
        let full = string(&descriptor["fullTitle"]);
        let open = descriptor["expanded"].as_bool().unwrap_or_default();
        if let Some(header) = &self.header {
            header.setTitle(&ns(title));
            let tooltip = if !full.is_empty() {
                Some(ns(full))
            } else if self.disclosure.is_some() {
                Some(ns(if open {
                    "Collapse details"
                } else {
                    "Expand details"
                }))
            } else {
                None
            };
            header.setToolTip(tooltip.as_deref());
            if !full.is_empty() {
                let _: () = send![&**header, setAccessibilityLabel: &*ns(full)];
            }
        }
        if let Some(disclosure) = &self.disclosure {
            disclosure.setState(if open { 1 } else { 0 });
            disclosure.setToolTip(Some(&ns(if open {
                "Collapse details"
            } else {
                "Expand details"
            })));
            let _: () = send![&**disclosure, setAccessibilityLabel: &*ns(if full.is_empty() { title } else { full })];
        }
        if self.descriptor["body"] != descriptor["body"] {
            let body = string(&descriptor["body"]);
            if body.is_empty() {
                if let Content::Text(text) = &self.content {
                    text.removeFromSuperview();
                }
                self.content = Content::Empty;
            } else {
                let replacement = text_view(
                    body,
                    scale,
                    kind,
                    descriptor["prose"].as_bool().unwrap_or_default(),
                );
                if let Content::Text(text) = &self.content {
                    // SAFETY: Both text views own their initialized text storage.
                    let (old, new) = unsafe { (text.textStorage(), replacement.textStorage()) };
                    if let (Some(old), Some(new)) = (old, new) {
                        super::rich::replace_preserving_selection(text, &old, &new);
                    } else {
                        text.removeFromSuperview();
                        self.view.addSubview(&replacement);
                        self.content = Content::Text(replacement);
                    }
                } else {
                    self.view.addSubview(&replacement);
                    self.content = Content::Text(replacement);
                }
            }
        }
        let heading = string(&descriptor["detailHeading"]);
        match (&self.heading, heading.is_empty()) {
            (Some(old), true) => {
                old.removeFromSuperview();
                self.heading = None;
            }
            (Some(old), false) => old.setStringValue(&ns(heading)),
            (None, false) => {
                let heading = label(heading, 13.0 * scale, false);
                self.view.addSubview(&heading);
                self.heading = Some(heading);
            }
            (None, true) => {}
        }
        self.descriptor = descriptor;
        true
    }

    fn update_message(&mut self, owner: &Rc<Inner>, state: &mut State, descriptor: Value) -> bool {
        if string(&self.descriptor["kind"]) != "message" || string(&descriptor["kind"]) != "message"
        {
            return false;
        }
        let Content::Rich(rich) = &mut self.content else {
            return false;
        };
        rich.update_text(
            string(&descriptor["body"]),
            descriptor["scale"].as_f64().unwrap_or(1.0),
        );
        let footer_changed = ["lastAnswer", "final", "time", "scale"]
            .iter()
            .any(|k| self.descriptor[*k] != descriptor[*k]);
        if footer_changed {
            for b in self.footer.drain(..) {
                b.removeFromSuperview();
            }
            if let Some(t) = self.time.take() {
                t.removeFromSuperview();
            }
            for tag in self.tags.drain(..) {
                state.actions.remove(&tag);
            }
            if !string(&descriptor["body"]).is_empty() {
                self.add_footer(owner, state, &descriptor);
            }
        } else if let Some(tag) = self.tags.first() {
            state
                .actions
                .insert(*tag, Action::Copy(string(&descriptor["body"]).into()));
        }
        self.descriptor = descriptor;
        true
    }

    fn show_actions(&self, visible: bool) {
        let shown = visible || self.descriptor["lastAnswer"].as_bool().unwrap_or_default();
        for b in &self.footer {
            b.setAlphaValue(if shown { 1.0 } else { 0.0 });
        }
        if let Some(t) = &self.time {
            t.setAlphaValue(if shown { 1.0 } else { 0.0 });
        }
    }

    fn bubble_width(&self, available: f64) -> f64 {
        let scale = self.descriptor["scale"].as_f64().unwrap_or(1.0);
        let cap = available * if available < 510.0 { 0.89 } else { 0.70 };
        (self.natural_width + 28.0 * scale)
            .max(if self.media.is_some() {
                420.0_f64.min(cap)
            } else {
                0.0
            })
            .min(cap)
    }

    fn place(&mut self, width: f64) -> f64 {
        let kind = string(&self.descriptor["kind"]);
        let scale = self.descriptor["scale"].as_f64().unwrap_or(1.0);
        let user = kind == "user";
        let nested = self.descriptor["nested"].as_bool().unwrap_or_default();
        let mut y = 0.0;
        if let Some(media) = &self.media {
            let media_width = if user { width } else { width.min(164.0) };
            let h = media.height_for_width(media_width);
            set_frame(&media.view(), rect(0.0, 0.0, media_width, h));
            y = h + if h > 0.0 && !matches!(self.content, Content::Empty) {
                8.0
            } else {
                0.0
            };
        }
        if let Content::Rich(rich) = &mut self.content {
            let h = rich.height_for_width(width);
            set_frame(&rich.view(), rect(0.0, 0.0, width, h));
            y = h;
        }
        if let Some(header) = &self.header {
            let mut height = (28.0 * scale).ceil().max(26.0);
            let mut indent = if nested { 30.0 * scale } else { 0.0 };
            if let Some(spinner) = &self.spinner {
                spinner.setFrame(rect(0.0, 5.0 * scale, 16.0 * scale, 16.0 * scale));
                indent = 23.0 * scale;
            }
            if let Some(icon) = &self.icon {
                if kind == "pending" {
                    icon.setFrame(rect(0.0, 5.0 * scale, 16.0 * scale, 16.0 * scale));
                    indent = 23.0 * scale;
                } else {
                    height = (32.0 * scale).ceil();
                    icon.setFrame(rect(indent, 8.0 * scale, 16.0 * scale, 16.0 * scale));
                    indent += 24.0 * scale;
                }
            }
            if let Some(disclosure) = &self.disclosure {
                let side = (16.0 * scale).clamp(14.0, 24.0);
                disclosure.setFrame(rect(indent, (height - side) / 2.0, side, side));
                indent += side + 4.0 * scale;
            }
            let fitting: NSSize = send![&**header, fittingSize];
            header.setFrame(rect(
                indent,
                0.0,
                (fitting.width + 8.0).ceil().min((width - indent).max(0.0)),
                height,
            ));
            y = height + 1.0;
        }
        if let Some(heading) = &self.heading {
            let inset = if nested { 49.0 * scale } else { 10.0 };
            let w = (width - inset - 10.0).max(1.0);
            let size: NSSize = send![&**heading, fittingSize];
            let h = size.height.ceil().max(18.0);
            heading.setFrame(rect(inset, y + 3.0, w, h));
            y += h + 7.0;
        }
        if let Content::Text(text) = &self.content {
            let pad = if user {
                (width * 0.32).min(14.0 * scale)
            } else {
                10.0
            };
            let vertical = if user { (8.0 * scale).round() } else { 8.0 };
            let inset = if nested { 49.0 * scale } else { 0.0 };
            let mut w = (width - pad * 2.0 - inset).max(1.0);
            if user {
                w = w.min(self.natural_width.max(1.0));
            }
            let x = if user { width - pad - w } else { pad + inset };
            let h = text_height(text, w);
            text.setFrame(rect(x, y + vertical, w, h.max(1.0)));
            if user {
                self.view
                    .ivars()
                    .bubble
                    .set(rect(x - pad, y, w + 2.0 * pad, h + 2.0 * vertical));
                self.view.setNeedsDisplay(true);
                y += h + 2.0 * vertical;
            } else {
                y += h + 2.0 * vertical;
            }
        }
        if !self.footer.is_empty() {
            if kind == "message" {
                y += 4.0;
            }
            let step = (width / self.footer.len() as f64).min(29.0);
            for (index, b) in self.footer.iter().enumerate() {
                let x = if user {
                    width - (self.footer.len() - index) as f64 * step
                } else {
                    index as f64 * step
                };
                b.setFrame(rect(x, y, step, 28.0));
            }
            if let Some(time) = &self.time {
                let size: NSSize = send![&**time, fittingSize];
                let used = step * self.footer.len() as f64;
                let x = if user {
                    (width - used - size.width - 4.0).max(0.0)
                } else {
                    used + 4.0
                };
                time.setFrame(rect(
                    x,
                    y + 4.0,
                    if width >= used + size.width + 4.0 {
                        size.width
                    } else {
                        0.0
                    },
                    21.0,
                ));
            }
            y += 28.0;
        }
        for link in &self.links {
            let h = (22.0 * scale).ceil().max(24.0);
            link.setFrame(rect(12.0, y, (width - 12.0).max(20.0), h));
            y += h;
        }
        self.height = y.max(1.0);
        self.height
    }
}

fn text_view(body: &str, scale: f64, kind: &str, prose: bool) -> Retained<NSTextView> {
    let text = NSTextView::new(mtm());
    text.setEditable(false);
    text.setSelectable(true);
    text.setDrawsBackground(false);
    text.setRichText(true);
    text.setTextContainerInset(NSSize::new(0.0, 0.0));
    {
        let container: Option<Retained<objc2_app_kit::NSTextContainer>> =
            send![&*text, textContainer];
        if let Some(container) = container {
            let _: () = send![&*container, setLineFragmentPadding: 0.0f64];
        }
        let _: () = send![&*text, setHorizontallyResizable: false];
        let _: () = send![&*text, setVerticallyResizable: false];
        let f = if kind == "user" || prose {
            font(14.0 * scale, 0.0)
        } else {
            objc2_app_kit::NSFont::monospacedSystemFontOfSize_weight(12.0 * scale, 0.0)
        };
        let _: () = send![&*text, setFont: &*f];
        let _: () = send![&*text, setTextColor: &*if kind == "user" { NSColor::labelColor() } else { NSColor::secondaryLabelColor() }];
        let formatted = if kind == "user" {
            body.lines()
                .map(|line| {
                    if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* "))
                    {
                        format!("  •  {rest}")
                    } else {
                        line.into()
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            body.into()
        };
        let _: () = send![&*text, setString: &*ns(&formatted)];
        if kind == "diff" {
            // SAFETY: The storage belongs to this initialized text view. Each
            // UTF-16 range covers a complete line in the supplied string.
            if let Some(storage) = unsafe { text.textStorage() } {
                let mut offset = 0;
                for line in formatted.split_inclusive('\n') {
                    let content = line.trim_end_matches('\n');
                    let length = content.encode_utf16().count();
                    let color = if content.starts_with('+') && !content.starts_with("+++") {
                        Some(NSColor::systemGreenColor())
                    } else if content.starts_with('-') && !content.starts_with("---") {
                        Some(NSColor::systemRedColor())
                    } else if content.starts_with("@@") {
                        Some(NSColor::systemBlueColor())
                    } else {
                        None
                    };
                    if let Some(color) = color
                        && length > 0
                    {
                        // SAFETY: AppKit provides the attribute key and NSColor
                        // is the expected foreground value.
                        unsafe {
                            storage.addAttribute_value_range(
                                objc2_app_kit::NSForegroundColorAttributeName,
                                &color,
                                objc2_foundation::NSRange::new(offset, length),
                            );
                        }
                    }
                    offset += line.encode_utf16().count();
                }
            }
        }
    }
    text
}

fn text_height(text: &NSTextView, width: f64) -> f64 {
    text.setFrame(rect(0.0, 0.0, width.max(1.0), 1.0));
    {
        let container: Option<Retained<objc2_app_kit::NSTextContainer>> =
            send![text, textContainer];
        let manager: Option<Retained<objc2_app_kit::NSLayoutManager>> = send![text, layoutManager];
        if let (Some(container), Some(manager)) = (container, manager) {
            manager.ensureLayoutForTextContainer(&container);
            return manager
                .usedRectForTextContainer(&container)
                .size
                .height
                .ceil();
        }
    }
    1.0
}

fn text_width(text: &NSTextView) -> f64 {
    text.setFrame(rect(0.0, 0.0, 10000.0, 1.0));
    {
        let container: Option<Retained<objc2_app_kit::NSTextContainer>> =
            send![text, textContainer];
        let manager: Option<Retained<objc2_app_kit::NSLayoutManager>> = send![text, layoutManager];
        if let (Some(container), Some(manager)) = (container, manager) {
            manager.ensureLayoutForTextContainer(&container);
            return manager
                .usedRectForTextContainer(&container)
                .size
                .width
                .ceil()
                + 2.0;
        }
    }
    1.0
}

impl Timeline {
    pub(super) fn new(submit: impl Fn(Value) + 'static) -> Self {
        let inner = Rc::new_cyclic(|weak| {
            let root = TimelineRoot::new(weak.clone());
            root.setClipsToBounds(true);
            let scroll = NSScrollView::new(mtm());
            scroll.setDrawsBackground(false);
            scroll.setHasVerticalScroller(true);
            scroll.setAutohidesScrollers(true);
            let _: () = send![&*scroll, setScrollerStyle: 1usize];
            let _: () = send![&*scroll, setBorderType: 0usize];
            let _: () = send![&*scroll, setHorizontalScrollElasticity: 1isize];
            // SAFETY: NSView initializes the allocated document subclass.
            let document: Retained<Document> = unsafe {
                msg_send![Document::alloc(mtm()), initWithFrame: rect(0.0, 0.0, 0.0, 0.0)]
            };
            scroll.setDocumentView(Some(&document));
            root.addSubview(&scroll);
            let latest = button("", Some("arrow.down"), 13.0, &root);
            latest.setBordered(true);
            let _: () = send![&*latest, setBezelStyle: 7usize];
            latest.setImagePosition(NSCellImagePosition::ImageOnly);
            latest.setToolTip(Some(ns_string!("Jump to latest")));
            let _: () = send![&*latest, setAccessibilityLabel: ns_string!("Jump to latest")];
            latest.setHidden(true);
            latest.setTag(1);
            root.addSubview(&latest);
            let empty_icon = NSImageView::new(mtm());
            empty_icon.setImage(
                NSImage::imageWithSystemSymbolName_accessibilityDescription(
                    ns_string!("sparkle"),
                    None,
                )
                .as_deref(),
            );
            let _: () = send![&*empty_icon, setContentTintColor: &*NSColor::tertiaryLabelColor()];
            root.addSubview(&empty_icon);
            let empty_title = label("What should we work on?", 23.0, true);
            empty_title.setFont(Some(&font(23.0, 0.3)));
            root.addSubview(&empty_title);
            let empty_detail = label("", 13.0, true);
            root.addSubview(&empty_detail);
            let mut actions = HashMap::new();
            actions.insert(1, Action::Latest);
            Inner {
                root,
                scroll,
                document,
                submit: Box::new(submit),
                state: RefCell::new(State {
                    model: Value::Null,
                    expanded: HashMap::new(),
                    rows: HashMap::new(),
                    order: Vec::new(),
                    actions,
                    next_tag: 2,
                    following: true,
                    busy: false,
                    overlap: 0.0,
                    latest,
                    empty_icon,
                    empty_title,
                    empty_detail,
                    ticks: Vec::new(),
                    ratings: HashMap::new(),
                    speech: None,
                    jump: None,
                }),
            }
        });
        let clip = inner.scroll.contentView();
        clip.setPostsBoundsChangedNotifications(true);
        // SAFETY: The root implements timelineScrolled:, and the observed clip
        // belongs to the scroll view retained by the same controller.
        unsafe {
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                &inner.root,
                sel!(timelineScrolled:),
                Some(ns_string!("NSViewBoundsDidChangeNotification")),
                Some(&clip),
            );
        }
        Self { inner }
    }

    pub(super) fn view(&self) -> Retained<NSView> {
        self.inner.root.clone().into_super()
    }

    pub(super) fn apply(&self, model: &Value) {
        self.inner.apply(model);
    }

    pub(super) fn set_bottom_overlap(&self, overlap: f64) {
        let changed = {
            let mut state = self.inner.state.borrow_mut();
            let changed = state.overlap != overlap;
            state.overlap = overlap.max(0.0);
            changed
        };
        if changed {
            self.inner.resize();
        }
    }

    pub(super) fn exercise_follow() -> bool {
        let timeline = Self::new(|_| {});
        timeline.view().setFrame(rect(0.0, 0.0, 420.0, 210.0));
        let long = "One paragraph.\nAnother paragraph.\n".repeat(32);
        let mut model = json!({"key":"fixture","submission":0,"running":false,
            "turns":[{"id":"old","status":"completed","items":[{"type":"agentMessage","id":"a","text":long}]}]});
        timeline.apply(&model);
        timeline.inner.scroll_to(0.0);
        timeline.inner.scrolled();
        if timeline.inner.state.borrow().following {
            return false;
        }
        model["submission"] = json!(1);
        model["preview"] = json!({"text":"New question"});
        model["running"] = json!(true);
        timeline.apply(&model);
        if !timeline.inner.state.borrow().following
            || !timeline.inner.state.borrow().rows.contains_key("sending")
        {
            return false;
        }
        timeline.inner.scroll_to(0.0);
        timeline.inner.scrolled();
        model["preview"] = Value::Null;
        timeline.apply(&model);
        let state = timeline.inner.state.borrow();
        !state.following && !state.rows.contains_key("sending") && timeline.inner.top() == 0.0
    }

    fn exercise_activity_reuse() -> bool {
        let timeline = Self::new(|_| {});
        let mut state = timeline.inner.state.borrow_mut();
        let mut descriptor = json!({
            "id": "activity", "kind": "action", "title": "Run",
            "body": "Selected text", "expanded": true, "scale": 1.0, "prose": true
        });
        let mut row = Row::build(&timeline.inner, &mut state, descriptor.clone());
        let Some(disclosure) = row.disclosure.as_ref() else {
            return false;
        };
        if disclosure.bezelStyle() != NSBezelStyle::Disclosure {
            return false;
        }
        let disclosure = disclosure.clone();
        let Content::Text(text) = &row.content else {
            return false;
        };
        let text = text.clone();
        text.setSelectedRange(objc2_foundation::NSRange::new(0, 8));
        descriptor["body"] = json!("Selected text continued");
        descriptor["title"] = json!("Running");
        if !row.update_activity(descriptor.clone()) {
            return false;
        }
        let Content::Text(updated) = &row.content else {
            return false;
        };
        let selected: objc2_foundation::NSRange = send![&**updated, selectedRange];
        if !std::ptr::eq(&**updated, &*text)
            || selected != objc2_foundation::NSRange::new(0, 8)
            || !row
                .disclosure
                .as_ref()
                .is_some_and(|d| std::ptr::eq(&**d, &*disclosure))
        {
            return false;
        }
        descriptor["body"] = json!("");
        descriptor["expanded"] = json!(false);
        row.update_activity(descriptor)
            && matches!(row.content, Content::Empty)
            && disclosure.state() == 0
    }

    pub(super) fn exercise_history() -> bool {
        if !Self::exercise_activity_reuse() {
            return false;
        }
        let mut table = RichView::new(|_| {}, || {});
        table.update_text(
            "| **Type | Meaning** |\n| --- | --- |\n| Rust | Slice |",
            1.0,
        );
        table.height_for_width(640.0);
        let Some(text) = table
            .view()
            .subviews()
            .firstObject()
            .and_then(|v| v.downcast::<NSTextView>().ok())
        else {
            return false;
        };
        let rendered: Option<Retained<NSString>> = send![&*text, string];
        if !rendered
            .is_some_and(|s| s.to_string().contains("Meaning") && !s.to_string().contains("**"))
        {
            return false;
        }
        let timeline = Self::new(|_| {});
        timeline.view().setFrame(rect(0.0, 0.0, 760.0, 560.0));
        let turns: Vec<Value> = (0..100).map(|i| json!({"id":i.to_string(),"status":"completed","items":[
            {"id":"q","type":"userMessage","content":[{"type":"text","text":"Check the workspace build."}]},
            {"id":"a","type":"agentMessage","text":"The **workspace** builds successfully."}
        ]})).collect();
        let mut body = "Selected text".to_owned();
        let mut rich_identity = None;
        let mut selected_text: Option<Retained<NSTextView>> = None;
        for i in 0..=21 {
            body.push_str(" more");
            let mut snapshot = turns.clone();
            snapshot.push(
                json!({"id":"live","status":if i == 21 { "completed" } else { "inProgress" },
                "items":[{"id":"response","type":"agentMessage","text":body}]}),
            );
            timeline.apply(&json!({"key":"history","running":i != 21,"turns":snapshot}));
            let (identity, text, footer_count) = {
                let state = timeline.inner.state.borrow();
                let Some(row) = state.rows.get("message:live/response") else {
                    return false;
                };
                let Content::Rich(rich) = &row.content else {
                    return false;
                };
                let view = rich.view();
                let Some(text) = view
                    .subviews()
                    .firstObject()
                    .and_then(|v| v.downcast::<NSTextView>().ok())
                else {
                    return false;
                };
                (&*view as *const NSView as usize, text, row.footer.len())
            };
            if let Some(previous) = rich_identity {
                let selected: objc2_foundation::NSRange = send![&*text, selectedRange];
                if previous != identity
                    || timeline.inner.top() != 400.0
                    || selected != objc2_foundation::NSRange::new(0, 8)
                {
                    return false;
                }
                if i == 21 && footer_count != 4 {
                    return false;
                }
            } else {
                rich_identity = Some(identity);
                text.setSelectedRange(objc2_foundation::NSRange::new(0, 8));
                selected_text = Some(text);
                timeline.inner.scroll_to(400.0);
                timeline.inner.scrolled();
            }
        }
        drop(selected_text);
        timeline.inner.navigate(None);
        if !timeline.inner.state.borrow().following {
            return false;
        }
        timeline.inner.navigate(Some("message:0/q"));
        !timeline.inner.state.borrow().following && timeline.inner.top() < 3.0
    }
}

impl Inner {
    fn top(&self) -> f64 {
        self.scroll.contentView().bounds().origin.y
    }

    fn max_top(&self) -> f64 {
        (self.document.bounds().size.height - self.scroll.contentView().bounds().size.height)
            .max(0.0)
    }

    fn scroll_to(&self, y: f64) {
        let clip = self.scroll.contentView();
        clip.scrollToPoint(NSPoint::new(0.0, y.clamp(0.0, self.max_top())));
        self.scroll.reflectScrolledClipView(&clip);
    }

    fn anchor(state: &State, top: f64) -> (Option<String>, f64, f64) {
        for key in &state.order {
            if let Some(row) = state.rows.get(key) {
                let frame = row.view.frame();
                if frame.origin.y + frame.size.height > top {
                    return (Some(key.clone()), top - frame.origin.y, top);
                }
            }
        }
        (None, 0.0, top)
    }

    fn apply(self: &Rc<Self>, model: &Value) {
        let Ok(mut state) = self.state.try_borrow_mut() else {
            return;
        };
        let changed_key = state.model["key"] != model["key"];
        let submitted = model["submission"].as_u64().unwrap_or_default()
            > state.model["submission"].as_u64().unwrap_or_default();
        if changed_key || submitted {
            state.jump = None;
        }
        if changed_key {
            for (_, row) in state.rows.drain() {
                row.view.removeFromSuperview();
            }
            state.order.clear();
            state.expanded.clear();
            state.actions.retain(|tag, _| *tag == 1);
            state.following = true;
        }
        if submitted {
            state.following = true;
        }
        let unchanged = !submitted
            && [
                "preview",
                "turns",
                "fontScale",
                "cwd",
                "key",
                "running",
                "requests",
                "queue",
                "paused",
                "state",
            ]
            .iter()
            .all(|key| state.model[*key] == model[*key]);
        state.model = model.clone();
        if unchanged {
            return;
        }
        let cwd = string(&model["cwd"]);
        state.empty_detail.setStringValue(&ns(cwd));
        state.empty_detail.setToolTip(Some(&ns(cwd)));
        self.render(&mut state);
    }

    fn render(self: &Rc<Self>, state: &mut State) {
        let anchor = Self::anchor(state, self.top());
        let descriptors = model::rows(&state.model, &state.expanded);
        let mut old = std::mem::take(&mut state.rows);
        let mut rows = HashMap::new();
        let mut order = Vec::new();
        for descriptor in descriptors {
            let key = string(&descriptor["id"]).to_owned();
            let row = if let Some(mut row) = old.remove(&key) {
                if row.descriptor == descriptor
                    || row.update_message(self, state, descriptor.clone())
                    || row.update_activity(descriptor.clone())
                {
                    row
                } else {
                    row.view.removeFromSuperview();
                    for tag in row.tags {
                        state.actions.remove(&tag);
                    }
                    let row = Row::build(self, state, descriptor);
                    self.document.addSubview(&row.view);
                    row
                }
            } else {
                let row = Row::build(self, state, descriptor);
                self.document.addSubview(&row.view);
                row
            };
            order.push(key.clone());
            rows.insert(key, row);
        }
        for (_, row) in old {
            row.view.removeFromSuperview();
            for tag in row.tags {
                state.actions.remove(&tag);
            }
        }
        // Keep accessibility traversal in conversation order while preserving
        // the actual text views and their current selections.
        if state.order != order {
            let views: Vec<&NSView> = order
                .iter()
                .filter_map(|key| rows.get(key))
                .map(|row| &**row.view as &NSView)
                .collect();
            let array = objc2_foundation::NSArray::from_slice(&views);
            self.document.setSubviews(&array);
        }
        state.rows = rows;
        state.order = order;
        let empty = state.order.is_empty();
        state.empty_icon.setHidden(!empty);
        state.empty_title.setHidden(!empty);
        state.empty_detail.setHidden(!empty);
        self.layout(state, &anchor);
    }

    fn layout(&self, state: &mut State, anchor: &(Option<String>, f64, f64)) {
        if state.busy {
            return;
        }
        state.busy = true;
        let bounds = self.root.bounds();
        set_frame(
            &self.scroll,
            rect(0.0, 0.0, bounds.size.width, bounds.size.height),
        );
        let size = self.scroll.contentSize();
        let width = size.width.max(1.0);
        let content = column(width);
        let mut y = 16.0;
        for key in &state.order {
            let Some(row) = state.rows.get_mut(key) else {
                continue;
            };
            let user = string(&row.descriptor["kind"]) == "user";
            let w = if user {
                row.bubble_width(content).max(176.0_f64.min(content))
            } else {
                content
            };
            let x = if user {
                (width + content) / 2.0 - w
            } else {
                (width - content) / 2.0
            };
            let h = row.place(w);
            set_frame(&row.view, rect(x.floor(), y, w, h));
            y += h + if user {
                6.0
            } else if row.descriptor["symbol"].is_string() {
                0.0
            } else {
                12.0
            };
        }
        set_frame(
            &self.document,
            rect(0.0, 0.0, width, size.height.max(y + 8.0 + state.overlap)),
        );
        if state.following {
            self.scroll_to(self.max_top());
        } else {
            let target = anchor
                .0
                .as_ref()
                .and_then(|key| state.rows.get(key))
                .map_or(anchor.2, |row| row.view.frame().origin.y + anchor.1);
            self.scroll_to(target);
            state.following = self.max_top() - self.top() < 2.0;
        }
        let scale = state.model["fontScale"]
            .as_f64()
            .unwrap_or(1.0)
            .clamp(0.75, 2.0);
        let center = (bounds.size.height - state.overlap) * 0.42;
        state.empty_icon.setFrame(rect(
            (bounds.size.width - 36.0) / 2.0,
            (center - 43.0).max(0.0),
            36.0,
            36.0,
        ));
        state.empty_title.setFont(Some(&font(23.0 * scale, 0.3)));
        state.empty_detail.setFont(Some(&font(13.0 * scale, 0.0)));
        state.empty_title.setFrame(rect(
            8.0,
            center.max(0.0),
            (bounds.size.width - 16.0).max(1.0),
            (31.0 * scale).ceil(),
        ));
        let dw = (300.0 * scale).min(bounds.size.width - 32.0).max(1.0);
        state.empty_detail.setFrame(rect(
            (bounds.size.width - dw) / 2.0,
            (center + 31.0 * scale + 4.0).max(0.0),
            dw,
            (60.0 * scale).ceil(),
        ));
        state.latest.setFrame(rect(
            ((bounds.size.width - 42.0) / 2.0).max(0.0),
            (bounds.size.height - 50.0 - state.overlap).max(0.0),
            42.0,
            42.0,
        ));
        self.position_ticks(state);
        state
            .latest
            .setHidden(state.following || state.order.is_empty());
        state.busy = false;
    }

    fn resize(&self) {
        let Ok(mut state) = self.state.try_borrow_mut() else {
            return;
        };
        let anchor = Self::anchor(&state, self.top());
        self.layout(&mut state, &anchor);
    }

    fn relayout(&self) {
        self.resize();
    }

    fn scrolled(&self) {
        let Ok(mut state) = self.state.try_borrow_mut() else {
            return;
        };
        if state.busy {
            return;
        }
        state.jump = None;
        state.following = self.max_top() - self.top() < 36.0;
        state
            .latest
            .setHidden(state.following || state.order.is_empty());
        self.position_ticks(&mut state);
    }

    fn hover(&self, key: &str, visible: bool) {
        let Ok(state) = self.state.try_borrow() else {
            return;
        };
        if let Some(row) = state.rows.get(key) {
            row.view.ivars().hovered.set(visible);
            row.show_actions(visible || row.view.ivars().focused.get());
        }
    }

    fn focus(&self, key: &str, focused: bool) {
        let Ok(state) = self.state.try_borrow() else {
            return;
        };
        if let Some(row) = state.rows.get(key) {
            row.view.ivars().focused.set(focused);
            row.show_actions(focused || row.view.ivars().hovered.get());
        }
    }

    fn navigate(&self, key: Option<&str>) {
        let Ok(mut state) = self.state.try_borrow_mut() else {
            return;
        };
        if key.is_some_and(|key| !state.rows.contains_key(key)) {
            return;
        }
        let seconds = duration();
        let visible = self.root.window().is_some_and(|window| {
            let visible: bool = send![&*window, isVisible];
            visible
        });
        state.jump = Some(Jump {
            key: key.map(str::to_owned),
            start: self.top(),
            time: Instant::now(),
            duration: if visible { seconds } else { 0.0 },
        });
        drop(state);
        self.advance_jump();
    }

    fn advance_jump(&self) {
        let Ok(mut state) = self.state.try_borrow_mut() else {
            return;
        };
        let Some(jump) = state.jump.as_ref() else {
            return;
        };
        let goal = match jump.key.as_deref() {
            Some(key) => match state.rows.get(key) {
                Some(row) => (row.view.frame().origin.y - 14.0).clamp(0.0, self.max_top()),
                None => {
                    state.jump = None;
                    return;
                }
            },
            None => self.max_top(),
        };
        let progress = if jump.duration > 0.0 {
            (jump.time.elapsed().as_secs_f64() / jump.duration).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let remaining = 1.0 - progress;
        let y = goal + (jump.start - goal) * remaining.powi(3);
        let has_key = jump.key.is_some();
        state.busy = true;
        self.scroll_to(y);
        state.busy = false;
        state.following = progress >= 1.0 && self.max_top() - self.top() < 2.0;
        state
            .latest
            .setHidden(state.following || !has_key || state.order.is_empty());
        self.position_ticks(&mut state);
        if progress >= 1.0 {
            state.jump = None;
        } else {
            // Schedule one frame at a time. A new navigation replaces any
            // pending frame, and user scrolling cancels the active jump.
            let _: () = send![NSObject::class(), cancelPreviousPerformRequestsWithTarget: &*self.root,
                selector: sel!(timelineJumpFrame:), object: std::ptr::null::<AnyObject>()];
            let _: () = send![&*self.root, performSelector: sel!(timelineJumpFrame:),
                withObject: std::ptr::null::<AnyObject>(), afterDelay: 1.0f64 / 60.0];
        }
    }

    fn position_ticks(&self, state: &mut State) {
        let bounds = self.root.bounds();
        let h = (bounds.size.height - state.overlap).max(0.0);
        let w = bounds.size.width;
        let prompts: Vec<String> = state
            .order
            .iter()
            .filter(|key| {
                state
                    .rows
                    .get(*key)
                    .is_some_and(|row| string(&row.descriptor["kind"]) == "user")
            })
            .cloned()
            .collect();
        let capacity = if h > 40.0 && w >= 600.0 && prompts.len() > 1 {
            ((h - 40.0) / 14.0) as usize
        } else {
            0
        };
        let count = capacity.min(prompts.len());
        let top = self.top() + 18.0;
        let mut current = 0;
        while current + 1 < prompts.len()
            && state.rows[&prompts[current + 1]].view.frame().origin.y <= top
        {
            current += 1;
        }
        if state.following && !prompts.is_empty() {
            current = prompts.len() - 1;
        }
        let start = prompts
            .len()
            .saturating_sub(count)
            .min(current.saturating_sub(count / 2));
        while state.ticks.len() > count {
            if let Some((tick, tag)) = state.ticks.pop() {
                tick.removeFromSuperview();
                state.actions.remove(&tag);
            }
        }
        for i in 0..count {
            let key = &prompts[start + i];
            if i == state.ticks.len() {
                let tick = button("", None, 12.0, &self.root);
                tick.setBordered(false);
                let tag = state.next_tag;
                state.next_tag += 1;
                tick.setTag(tag);
                self.root.addSubview(&tick);
                state.ticks.push((tick, tag));
            }
            let (tick, tag) = &state.ticks[i];
            state.actions.insert(*tag, Action::Jump(key.clone()));
            let gutter = ((w - column(w)) / 2.0).floor();
            tick.setFrame(rect(
                (gutter - 19.0).clamp(0.0, 10.0),
                ((h - count as f64 * 14.0) / 2.0).round() + i as f64 * 14.0,
                gutter.min(19.0),
                14.0,
            ));
            let label = string(&state.rows[key].descriptor["body"])
                .chars()
                .take(120)
                .collect::<String>();
            let label = if label.is_empty() {
                "Attachment"
            } else {
                &label
            };
            tick.setToolTip(Some(&ns(label)));
            let _: () = send![&**tick, setAccessibilityLabel: &*ns(label)];
            let _: () =
                send![&**tick, setState: if start + i == current { 1isize } else { 0isize }];
            // A short native line makes the rail legible at all display scales.
            tick.setTitle(&ns(if start + i == current {
                "━━"
            } else {
                "─"
            }));
        }
    }

    fn action(self: &Rc<Self>, sender: &AnyObject) {
        let tag: isize = send![sender, tag];
        let action = self.state.borrow().actions.get(&tag).cloned();
        let Some(action) = action else { return };
        match action {
            Action::Toggle(key) => {
                let mut state = self.state.borrow_mut();
                let offset = state
                    .rows
                    .get(&key)
                    .map(|row| row.view.frame().origin.y - self.top());
                let open = state
                    .rows
                    .get(&key)
                    .and_then(|row| row.descriptor["expanded"].as_bool())
                    .unwrap_or_default();
                state.expanded.insert(key.clone(), !open);
                state.following = false;
                self.render(&mut state);
                let goal = offset.and_then(|offset| {
                    state
                        .rows
                        .get(&key)
                        .map(|row| row.view.frame().origin.y - offset)
                });
                if let Some(goal) = goal {
                    state.busy = true;
                    self.scroll_to(goal);
                    state.busy = false;
                }
                state.following = self.max_top() - self.top() < 2.0;
                state.latest.setHidden(state.following);
                self.position_ticks(&mut state);
            }
            Action::Copy(body) => {
                let pasteboard = objc2_app_kit::NSPasteboard::generalPasteboard();
                pasteboard.clearContents();
                // SAFETY: AppKit exports NSPasteboardTypeString for the process lifetime.
                pasteboard.setString_forType(&ns(&body), unsafe {
                    objc2_app_kit::NSPasteboardTypeString
                });
                if let Some(button) = sender.downcast_ref::<NSButton>() {
                    button.setImage(
                        NSImage::imageWithSystemSymbolName_accessibilityDescription(
                            ns_string!("checkmark"),
                            Some(ns_string!("Copied")),
                        )
                        .as_deref(),
                    );
                    let _: () = send![&*self.root, performSelector: sel!(resetTimelineCopy:), withObject: button, afterDelay: 1.0f64];
                }
            }
            Action::Reuse(event) => (self.submit)(event),
            Action::Open(id) => (self.submit)(json!({"action":"open","threadId":id})),
            Action::Jump(key) => self.navigate(Some(&key)),
            Action::Latest => self.navigate(None),
            Action::Feedback(key) => {
                let current = self.state.borrow().ratings.get(&key).cloned();
                self.menu(
                    sender,
                    "Local feedback · not sent",
                    vec![
                        (
                            "Helpful".into(),
                            Action::Rate(key.clone(), "Helpful".into()),
                            current.as_deref() == Some("Helpful"),
                        ),
                        (
                            "Not helpful".into(),
                            Action::Rate(key, "Not helpful".into()),
                            current.as_deref() == Some("Not helpful"),
                        ),
                    ],
                );
            }
            Action::Rate(key, rating) => {
                let mut state = self.state.borrow_mut();
                let value = if state.ratings.get(&key) == Some(&rating) {
                    state.ratings.remove(&key);
                    "hand.thumbsup"
                } else {
                    state.ratings.insert(key.clone(), rating.clone());
                    if rating == "Helpful" {
                        "hand.thumbsup.fill"
                    } else {
                        "hand.thumbsdown.fill"
                    }
                };
                if let Some(button) = state.rows.get(&key).and_then(|row| row.footer.get(1)) {
                    button.setImage(
                        NSImage::imageWithSystemSymbolName_accessibilityDescription(
                            &ns(value),
                            Some(ns_string!("Feedback")),
                        )
                        .as_deref(),
                    );
                }
            }
            Action::More(key) => {
                let branchable = self
                    .state
                    .borrow()
                    .rows
                    .get(&key)
                    .and_then(|row| row.descriptor["branchable"].as_bool())
                    .unwrap_or_default();
                let turn_id = self
                    .state
                    .borrow()
                    .rows
                    .get(&key)
                    .map(|row| string(&row.descriptor["turnId"]).to_owned())
                    .unwrap_or_default();
                let mut entries = Vec::new();
                if branchable {
                    entries.push(("Branch in new chat".into(), Action::Branch(turn_id), false));
                }
                entries.push((
                    "Hook events in this session".into(),
                    Action::Hooks(key),
                    false,
                ));
                self.menu(sender, "", entries);
            }
            Action::Branch(turn_id) => (self.submit)(json!({"action":"branch","turnId":turn_id})),
            Action::Hooks(key) => self.hooks(&key),
            Action::Speak(key) => self.speak(&key),
        }
    }

    fn menu(
        self: &Rc<Self>,
        sender: &AnyObject,
        heading: &str,
        entries: Vec<(String, Action, bool)>,
    ) {
        let Some(button) = sender.downcast_ref::<NSButton>() else {
            return;
        };
        let menu: Retained<AnyObject> = send![NSMenu::class(), new];
        let _: () = send![&*menu, setAutoenablesItems: false];
        if !heading.is_empty() {
            let item: Retained<AnyObject> =
                send![NSMenuItem::class(), sectionHeaderWithTitle: &*ns(heading)];
            let _: () = send![&*menu, addItem: &*item];
        }
        let mut tags = Vec::new();
        {
            let mut state = self.state.borrow_mut();
            for (title, action, selected) in entries {
                let tag = state.next_tag;
                state.next_tag += 1;
                state.actions.insert(tag, action);
                tags.push(tag);
                let item = objc2_app_kit::NSMenuItem::new(mtm());
                item.setTitle(&ns(&title));
                // SAFETY: The root implements timelineAction: and remains live
                // while the synchronous menu is displayed.
                unsafe {
                    item.setTarget(Some(&self.root));
                    item.setAction(Some(sel!(timelineAction:)));
                }
                item.setTag(tag);
                item.setState(if selected { 1 } else { 0 });
                let _: () = send![&*menu, addItem: &*item];
            }
        }
        let _: bool = send![&*menu, popUpMenuPositioningItem: std::ptr::null::<AnyObject>(),
            atLocation: NSPoint::new(0.0, button.bounds().size.height), inView: button];
        let mut state = self.state.borrow_mut();
        for tag in tags {
            state.actions.remove(&tag);
        }
    }

    fn hooks(&self, key: &str) {
        let hooks = self
            .state
            .borrow()
            .rows
            .get(key)
            .map(|row| row.descriptor["hooks"].clone())
            .unwrap_or(Value::Null);
        let mut lines = Vec::new();
        if let Some(hooks) = hooks.as_object() {
            for run in hooks.values() {
                let duration = run["duration"]
                    .as_f64()
                    .map(|n| format!(" · {n} ms"))
                    .unwrap_or_default();
                lines.push(format!(
                    "{} · {}{duration}",
                    string(&run["name"]),
                    string(&run["status"])
                ));
            }
        }
        let detail = if lines.is_empty() {
            "No hook events are available here. Earlier sessions may contain additional events."
                .into()
        } else {
            lines.join("\n")
        };
        let alert: Retained<AnyObject> = send![NSAlert::class(), new];
        let _: () = send![&*alert, setMessageText: ns_string!("Hook events in this session")];
        let _: () = send![&*alert, setInformativeText: &*ns(&detail)];
        if let Some(window) = self.root.window() {
            let _: () = send![&*alert, beginSheetModalForWindow: &*window, completionHandler: std::ptr::null::<AnyObject>()];
        }
    }

    fn speak(&self, key: &str) {
        let current = self.state.borrow_mut().speech.take();
        if let Some((_, speech)) = current {
            let _: bool = send![&*speech, stopSpeakingAtBoundary: 0isize];
            self.speech_finished();
            return;
        }
        let body = self
            .state
            .borrow()
            .rows
            .get(key)
            .map(|row| string(&row.descriptor["body"]).to_owned())
            .unwrap_or_default();
        let Some(class) = AnyClass::get(c"AVSpeechSynthesizer") else {
            return;
        };
        let Some(utterance_class) = AnyClass::get(c"AVSpeechUtterance") else {
            return;
        };
        let speech: Retained<AnyObject> = send![class, new];
        let utterance: Retained<AnyObject> =
            send![utterance_class, speechUtteranceWithString: &*ns(&body)];
        let _: () = send![&*speech, setDelegate: &*self.root];
        {
            let mut state = self.state.borrow_mut();
            if let Some(button) = state.rows.get(key).and_then(|row| row.footer.get(2)) {
                button.setImage(
                    NSImage::imageWithSystemSymbolName_accessibilityDescription(
                        ns_string!("stop.fill"),
                        Some(ns_string!("Stop reading")),
                    )
                    .as_deref(),
                );
                button.setToolTip(Some(ns_string!("Stop reading")));
            }
            state.speech = Some((key.into(), speech.clone()));
        }
        let _: () = send![&*speech, speakUtterance: &*utterance];
    }

    fn speech_finished(&self) {
        let Ok(mut state) = self.state.try_borrow_mut() else {
            return;
        };
        if let Some((key, _)) = state.speech.take()
            && let Some(button) = state.rows.get(&key).and_then(|row| row.footer.get(2))
        {
            button.setImage(
                NSImage::imageWithSystemSymbolName_accessibilityDescription(
                    ns_string!("speaker.wave.2"),
                    Some(ns_string!("Read aloud")),
                )
                .as_deref(),
            );
            button.setToolTip(Some(ns_string!("Read aloud")));
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        // SAFETY: The observer is the root registered in Timeline::new.
        unsafe {
            NSNotificationCenter::defaultCenter().removeObserver(&self.root);
        }
        if let Some((_, speech)) = self.state.get_mut().speech.take() {
            let _: () = send![&*speech, setDelegate: std::ptr::null::<AnyObject>()];
            let _: bool = send![&*speech, stopSpeakingAtBoundary: 0isize];
        }
    }
}

impl Timeline {
    /// Inspect the live timeline controls used by the visible pane.
    pub(super) fn exercise_visible(&self) -> bool {
        fn has_copy_code(view: &NSView) -> bool {
            let label: Option<Retained<NSString>> = send![view, accessibilityLabel];
            if label.is_some_and(|s| s.to_string() == "Copy code") {
                return true;
            }
            view.subviews().iter().any(|child| has_copy_code(&child))
        }
        let state = self.inner.state.borrow();
        let mut rich = false;
        let mut code = false;
        let mut bubble = false;
        let mut actions = false;
        for row in state.rows.values() {
            if let Content::Rich(view) = &row.content {
                let view = view.view();
                rich |= view.frame().size.height > 100.0;
                code |= has_copy_code(&view);
            }
            if string(&row.descriptor["body"]) == "question" {
                let b = row.view.ivars().bubble.get();
                bubble |= b.size.width > 0.0 && b.size.width < 150.0;
            }
            if string(&row.descriptor["kind"]) == "message" && row.footer.len() == 4 {
                row.show_actions(true);
                let last = &row.footer[3];
                let frame = last.frame();
                actions |= row.footer[0].alphaValue() > 0.0
                    && last.alphaValue() > 0.0
                    && frame.origin.x + frame.size.width <= row.view.bounds().size.width + 0.01;
                row.show_actions(false);
            }
        }
        rich && code && bubble && actions
    }
}
