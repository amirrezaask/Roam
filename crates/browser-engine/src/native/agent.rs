//! Native Agent pane, its AppKit controls and the main-thread event bridge.
use super::{emit, font, mtm, root};
use block2::RcBlock;
use objc2::{
    AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send,
    rc::{Retained, Weak},
    sel,
};
use objc2_app_kit::{
    NSAlert, NSBezelStyle, NSBezierPath, NSBorderType, NSButton, NSColor, NSEvent, NSImage, NSMenu,
    NSMenuItem, NSModalResponse, NSOpenPanel, NSScrollView, NSScrollerStyle, NSTextAlignment,
    NSTextField, NSTrackingArea, NSTrackingAreaOptions, NSView, NSWorkspace,
};
use objc2_foundation::{NSFileManager, NSPoint, NSRect, NSSize, NSString, NSURL, NSUserDefaults};
use serde_json::{Value, json};
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::{BTreeMap, VecDeque},
    ffi::{CString, c_char, c_void},
};

use super::{approval::Approval, composer::Composer, history::History, timeline::Timeline};

const CLI: &str = "RoamAgentExecutable";
const NOTIFICATIONS: &str = "RoamAgentNotifications";
const WIDTH: f64 = 768.0;

thread_local! {
    static VIEWS: RefCell<BTreeMap<i32, Weak<AgentView>>> = const { RefCell::new(BTreeMap::new()) };
    static EVENTS: RefCell<VecDeque<Value>> = const { RefCell::new(VecDeque::new()) };
    static LAST_EVENT: RefCell<CString> = RefCell::new(CString::default());
    static LAST_CLI: RefCell<CString> = RefCell::new(CString::default());
}

struct AgentIvars {
    pane: i32,
    state: OnceCell<AgentState>,
}

struct AgentState {
    model: RefCell<Value>,
    scale: Cell<f64>,
    composer: Composer,
    approval: Approval,
    timeline: Timeline,
    history: History,
    scroll: Retained<NSScrollView>,
    document: Retained<AgentDocument>,
    title: Retained<NSTextField>,
    status: Retained<NSTextField>,
    notice: Retained<NSTextField>,
    recover: Retained<NSButton>,
    dismiss: Retained<NSButton>,
    more: Retained<NSButton>,
    controls: [Retained<NSButton>; 3],
}

define_class!(
    // SAFETY: NSView supports subclassing and the ivars stay on the main thread.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[name = "RoamAgent"]
    #[ivars = AgentIvars]
    struct AgentView;

    impl AgentView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool { true }

        #[unsafe(method(layout))]
        fn layout_view(&self) {
            // SAFETY: Call the superclass implementation before laying out children.
            unsafe { let _: () = msg_send![super(self), layout]; }
            self.layout_children();
        }

        #[unsafe(method(drawRect:))]
        fn draw_view(&self, rect: NSRect) {
            let value = if super::dark_ui() { 24.0 / 255.0 } else { 1.0 };
            let color = NSColor::colorWithWhite_alpha(value, 1.0);
            color.setFill();
            objc2_app_kit::NSRectFill(rect);
        }

        #[unsafe(method_id(menuForEvent:))]
        fn contextual_menu(&self, _event: &NSEvent) -> Option<Retained<NSMenu>> {
            Some(super::surfaces::header_menu(self.ivars().pane, false, false, true))
        }

        #[unsafe(method(agentMore:))]
        fn more_clicked(&self, _sender: &NSButton) { self.options(); }
        #[unsafe(method(agentPane:))]
        fn pane_clicked(&self, sender: &NSButton) {
            let Some(s) = self.state() else { return };
            for (i, button) in s.controls.iter().enumerate() {
                if std::ptr::eq(&**button, sender) {
                    emit(132, self.ivars().pane as f32, [15, 16, 13][i] as f32);
                    return;
                }
            }
        }
        #[unsafe(method(agentRecover:))]
        fn recover_clicked(&self, _sender: &NSButton) {
            let Some(s) = self.state() else { return };
            let model = s.model.borrow();
            let action = recovery(&model).2;
            drop(model);
            if let Some(action) = action { self.route(json!({"action":action})); }
        }
        #[unsafe(method(agentDismiss:))]
        fn dismiss_clicked(&self, _sender: &NSButton) {
            let uncertain = self.state().is_some_and(|s| s.model.borrow()["uncertain"] == true);
            self.route(json!({"action":if uncertain {"discard"} else {"dismiss"}}));
        }
        #[unsafe(method(agentMenu:))]
        fn menu_clicked(&self, sender: &NSMenuItem) {
            match sender.tag() {
                1 => self.route(json!({"action":"defaults"})),
                2 => self.toggle_notifications(),
                3 => self.route(json!({"action":"retry"})),
                4 => self.choose(true),
                5 => {
                    NSUserDefaults::standardUserDefaults().removeObjectForKey(&NSString::from_str(CLI));
                    self.route(json!({"action":"retry"}));
                }
                6 => self.choose(false),
                n if n >= 100 => {
                    if let Some(s) = self.state() {
                        let path = s.model.borrow()["recent"].get((n - 100) as usize)
                            .and_then(Value::as_str).map(str::to_owned);
                        if let Some(path) = path { self.route(json!({"action":"cwd","path":path})); }
                    }
                }
                _ => {}
            }
        }
    }
);

define_class!(
    // SAFETY: This NSView supplies flipped coordinates for the scroll document.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    struct AgentDocument;
    impl AgentDocument {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool { true }
    }
);

pub(super) struct ButtonIvars {
    hovered: Cell<bool>,
    area: RefCell<Option<Retained<NSTrackingArea>>>,
}

define_class!(
    // SAFETY: This borderless NSButton subclass uses AppKit's tracking and drawing on the main thread.
    #[unsafe(super(NSButton))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ButtonIvars]
    pub(super) struct AgentButton;

    impl AgentButton {
        #[unsafe(method(updateTrackingAreas))]
        fn tracking(&self) {
            // SAFETY: Forward to the NSButton implementation first.
            unsafe { let _: () = msg_send![super(self), updateTrackingAreas]; }
            if self.ivars().area.borrow().is_none() {
                // SAFETY: The view owns the tracking area and is its owner.
                let area = unsafe {
                    NSTrackingArea::initWithRect_options_owner_userInfo(
                        NSTrackingArea::alloc(), NSRect::default(),
                        NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::ActiveInKeyWindow
                            | NSTrackingAreaOptions::InVisibleRect,
                        Some(self), None,
                    )
                };
                self.addTrackingArea(&area);
                *self.ivars().area.borrow_mut() = Some(area);
            }
            if let Some(window) = self.window() {
                let point = self.convertPoint_fromView(window.mouseLocationOutsideOfEventStream(), None);
                self.ivars().hovered.set(window.isKeyWindow() && !self.isHiddenOrHasHiddenAncestor()
                    && self.mouse_inRect(point, self.visibleRect()));
            }
        }

        #[unsafe(method(mouseEntered:))]
        fn entered(&self, event: &NSEvent) { self.track(event, true); }

        #[unsafe(method(mouseExited:))]
        fn exited(&self, event: &NSEvent) { self.track(event, false); }

        #[unsafe(method(viewDidHide))]
        fn hidden(&self) {
            // SAFETY: Forward the NSView lifecycle callback.
            unsafe { let _: () = msg_send![super(self), viewDidHide]; }
            self.ivars().hovered.set(false);
            NSView::setNeedsDisplay(self, true);
        }

        #[unsafe(method(drawRect:))]
        fn draw_button(&self, dirty: NSRect) {
            if !self.isBordered() && self.isEnabled() {
                let alpha = if self.isHighlighted() { 0.16 } else if self.ivars().hovered.get() { 0.085 } else { 0.0 };
                if alpha > 0.0 {
                    NSColor::labelColor().colorWithAlphaComponent(alpha).setFill();
                    let b = self.bounds();
                    let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                        rect(b.origin.x + 1.0, b.origin.y + 1.0, b.size.width - 2.0, b.size.height - 2.0), 8.0, 8.0,
                    );
                    path.fill();
                }
            }
            // SAFETY: Draw the standard button cell over the interaction background.
            unsafe { let _: () = msg_send![super(self), drawRect: dirty]; }
        }
    }
);

impl AgentButton {
    pub(super) fn new() -> Retained<Self> {
        let view = Self::alloc(mtm()).set_ivars(ButtonIvars {
            hovered: Cell::new(false),
            area: RefCell::new(None),
        });
        // SAFETY: NSButton's initializer initializes the allocated subclass.
        unsafe { msg_send![super(view), initWithFrame: NSRect::default()] }
    }

    fn track(&self, event: &NSEvent, inside: bool) {
        let area = event.trackingArea();
        let own = self.ivars().area.borrow();
        if own
            .as_ref()
            .zip(area.as_ref())
            .is_some_and(|(a, b)| std::ptr::eq(&**a, &**b))
        {
            self.ivars().hovered.set(inside);
            NSView::setNeedsDisplay(self, true);
        } else {
            // SAFETY: Preserve tracking events belonging to AppKit's own areas.
            unsafe {
                if inside {
                    let _: () = msg_send![super(self), mouseEntered: event];
                } else {
                    let _: () = msg_send![super(self), mouseExited: event];
                }
            }
        }
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w.max(0.0), h.max(0.0)))
}

fn label(text: &str, size: f64, weight: f64) -> Retained<NSTextField> {
    let v = NSTextField::labelWithString(&NSString::from_str(text), mtm());
    v.setFont(Some(&font(size, weight)));
    v.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
    v
}

fn icon_button(
    name: &str,
    tip: &str,
    target: &AgentView,
    action: objc2::runtime::Sel,
) -> Retained<NSButton> {
    let description = NSString::from_str(tip);
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(name),
        Some(&description),
    );
    let button = AgentButton::new();
    button.setTitle(&NSString::from_str(""));
    button.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageOnly);
    button.setBordered(false);
    button.setBezelStyle(NSBezelStyle::Toolbar);
    button.setImage(image.as_deref());
    button.setToolTip(Some(&description));
    // SAFETY: The target implements the supplied selector and outlives the button.
    unsafe {
        button.setTarget(Some(target));
        button.setAction(Some(action));
        let _: () = msg_send![&*button, setAccessibilityLabel: &*description];
    }
    button.into_super()
}

fn find(pane: i32) -> Option<Retained<AgentView>> {
    VIEWS.with(|views| views.borrow().get(&pane).and_then(Weak::load))
}

fn submit(pane: i32, event: Value) {
    if let Some(view) = find(pane) {
        view.route(event);
    }
}

fn relayout(pane: i32) {
    if let Some(view) = find(pane) {
        view.setNeedsLayout(true);
    }
}

fn recovery(model: &Value) -> (String, Option<&'static str>, Option<&'static str>) {
    let error = model["error"].as_str().unwrap_or_default();
    if model["connected"] != true || (model["ready"] != true && model["signedOut"] != true) {
        if !error.is_empty() {
            return (error.into(), Some("Reconnect"), Some("retry"));
        }
        return (
            if model["connected"] == true {
                "Opening conversation…"
            } else {
                "Starting Codex…"
            }
            .into(),
            None,
            None,
        );
    }
    if model["signedOut"] == true {
        return (
            "Sign in with your Codex account.".into(),
            Some("Sign In"),
            Some("login"),
        );
    }
    if model["uncertain"] == true {
        return (
            "Delivery unconfirmed. Check the conversation before resending.".into(),
            Some("Restore Draft"),
            Some("restore"),
        );
    }
    if error.is_empty()
        && model["paused"] == true
        && model["queue"].as_array().is_some_and(|v| !v.is_empty())
        && model["running"] != true
    {
        return (
            "Queue paused".into(),
            Some("Resume Queue"),
            Some("runQueue"),
        );
    }
    (error.into(), None, None)
}

impl AgentView {
    fn new(pane: i32) -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(AgentIvars {
            pane,
            state: OnceCell::new(),
        });
        // SAFETY: NSView's initializer initializes the allocated subclass.
        let view: Retained<Self> =
            unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 500.0, 500.0)] };
        VIEWS.with(|views| {
            let mut views = views.borrow_mut();
            views.retain(|_, view| view.load().is_some());
            views.insert(pane, Weak::new(&view));
        });
        view.setWantsLayer(true);
        view.setClipsToBounds(true);
        let composer = Composer::new(move |e| submit(pane, e), move || relayout(pane));
        let approval = Approval::new();
        approval.set_submit(Box::new(move |e| submit(pane, e)));
        approval.set_relayout(Box::new(move || relayout(pane)));
        let timeline = Timeline::new(move |e| submit(pane, e));
        let history = History::new(move |e| submit(pane, e));
        let scroll = NSScrollView::new(mtm());
        scroll.setDrawsBackground(false);
        scroll.setBorderType(NSBorderType::NoBorder);
        scroll.setScrollerStyle(NSScrollerStyle::Overlay);
        scroll.setHasVerticalScroller(true);
        scroll.setHasHorizontalScroller(true);
        scroll.setAutohidesScrollers(true);
        let doc = AgentDocument::alloc(mtm()).set_ivars(());
        // SAFETY: NSView's initializer initializes the document subclass.
        let document: Retained<AgentDocument> =
            unsafe { msg_send![super(doc), initWithFrame: rect(0.0, 0.0, 1.0, 1.0)] };
        scroll.setDocumentView(Some(&document));
        document.addSubview(&approval.view());
        document.addSubview(&composer.view());
        let title = label("New conversation", 14.0, 0.3);
        let status = label("Connecting…", 11.0, 0.23);
        status.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let notice = label("", 12.0, 0.0);
        let more = icon_button("ellipsis.circle", "Agent Options", &view, sel!(agentMore:));
        let controls = [
            icon_button("xmark", "Close Pane", &view, sel!(agentPane:)),
            icon_button(
                "arrow.up.left.and.arrow.down.right",
                "Zoom Pane",
                &view,
                sel!(agentPane:),
            ),
            icon_button("plus", "Split Pane", &view, sel!(agentPane:)),
        ];
        let recover = NSButton::new(mtm());
        recover.setBezelStyle(NSBezelStyle::AccessoryBarAction);
        let dismiss = icon_button("xmark", "Dismiss", &view, sel!(agentDismiss:));
        // SAFETY: The view implements the recover selector for this button.
        unsafe {
            recover.setTarget(Some(&view));
            recover.setAction(Some(sel!(agentRecover:)));
        }
        notice.setHidden(true);
        recover.setHidden(true);
        dismiss.setHidden(true);
        for button in &controls {
            view.addSubview(button);
        }
        for child in [
            &*title as &NSView,
            &*status,
            &*more,
            &*timeline.view(),
            &*scroll,
            &*notice,
            &*recover,
            &*dismiss,
        ] {
            view.addSubview(child);
        }
        let state = AgentState {
            model: RefCell::new(Value::Null),
            scale: Cell::new(1.0),
            composer,
            approval,
            timeline,
            history,
            scroll,
            document,
            title,
            status,
            notice,
            recover,
            dismiss,
            more,
            controls,
        };
        let _ = view.ivars().state.set(state);
        view.setNeedsLayout(true);
        view
    }

    fn state(&self) -> Option<&AgentState> {
        self.ivars().state.get()
    }

    fn layout_children(&self) {
        let Some(s) = self.state() else { return };
        let bounds = self.bounds();
        let w = bounds.size.width;
        let h = bounds.size.height;
        // SAFETY: AppKit owns the superview while this view is attached.
        let tile = unsafe { self.superview() };
        let info = tile.as_deref().and_then(super::tiles::tile_info);
        let shared = info.as_ref().is_some_and(|t| t.header && !t.floating);
        let floating = info.as_ref().is_some_and(|t| t.floating);
        let top = if shared { 0.0 } else { 44.0 };
        let zoom = super::toolbar::pane_zoom();
        let same_window = match (self.window(), root().window()) {
            (Some(a), Some(b)) => std::ptr::eq(&*a, &*b),
            _ => false,
        };
        let end = w - if zoom && same_window { 54.0 } else { 6.0 };
        let controls = !shared && !floating && end > 115.0;
        for (i, button) in s.controls.iter().enumerate() {
            button.setHidden(!controls);
            button.setFrame(rect(end - 28.0 * (i + 1) as f64, 8.0, 28.0, 28.0));
        }
        let zoom_button = &s.controls[1];
        let tip = NSString::from_str(if zoom {
            "Unzoom Pane (pane header)"
        } else {
            "Zoom Pane"
        });
        zoom_button.setToolTip(Some(&tip));
        let symbol = NSString::from_str(if zoom {
            "arrow.down.right.and.arrow.up.left"
        } else {
            "arrow.up.left.and.arrow.down.right"
        });
        zoom_button.setImage(
            NSImage::imageWithSystemSymbolName_accessibilityDescription(&symbol, Some(&tip))
                .as_deref(),
        );
        let right = (end - 28.0 - if controls { 84.0 } else { 0.0 }).max(0.0);
        let parent: &NSView = if shared {
            tile.as_deref().unwrap_or(self)
        } else {
            self
        };
        // SAFETY: The more button is retained by the pane when it is reparented.
        let current_parent = unsafe { s.more.superview() };
        if !current_parent
            .as_deref()
            .is_some_and(|p| std::ptr::eq(p, parent))
        {
            s.more.removeFromSuperview();
            parent.addSubview(&s.more);
        }
        s.more.setFrame(if shared {
            rect((w - 113.0).max(0.0), 2.0, 26.0, 26.0)
        } else {
            rect(right, 8.0, 28.0, 28.0)
        });
        s.title.setHidden(shared);
        let hide_status = shared || right < 245.0 || s.status.stringValue().to_string() == "Ready";
        s.status.setHidden(hide_status);
        s.status
            .setFrame(rect((right - 96.0).max(0.0), 14.0, 92.0, 16.0));
        s.status.setAlignment(NSTextAlignment::Right);
        s.title.setFrame(rect(
            18.0,
            11.0,
            (right - 24.0 - if hide_status { 0.0 } else { 100.0 }).max(1.0),
            22.0,
        ));
        let width = w.clamp(0.0, WIDTH + 32.0);
        let margin = ((w - width) / 2.0).floor();
        let input_width = width.max(240.0);
        let pad = (input_width * 0.05).floor().min(16.0) - 1.0;
        let editor_width = input_width - 2.0 * pad;
        s.composer.view().setFrameSize(NSSize::new(
            editor_width,
            s.composer.view().frame().size.height,
        ));
        s.approval.view().setFrameSize(NSSize::new(
            input_width,
            s.approval.view().frame().size.height,
        ));
        let banner = if s.notice.isHidden() { 0.0 } else { 34.0 };
        let remaining = (h - top - banner).max(0.0);
        let composer = s.composer.preferred_height();
        let approval = s.approval.preferred_height();
        let natural = composer + approval;
        let visible = if natural <= remaining {
            natural
        } else {
            remaining - (remaining * 0.25).floor().min(64.0)
        };
        let y = h - visible;
        let old_size = s.document.frame().size;
        let resized = s.scroll.frame().size.height != visible;
        let changed_request = s.approval.view().frame().size.height != approval;
        s.scroll.setFrame(rect(margin, y, width, visible));
        s.document.setFrame(rect(0.0, 0.0, input_width, natural));
        s.approval
            .view()
            .setFrame(rect(0.0, 0.0, input_width, approval));
        s.composer
            .view()
            .setFrame(rect(pad, approval, editor_width, composer));
        if natural > visible && (resized || changed_request || old_size.height != natural) {
            let clip = s.scroll.contentView();
            let mut origin = clip.bounds().origin;
            origin.y = if approval > 0.0 {
                0.0
            } else {
                natural - visible
            };
            clip.scrollToPoint(origin);
            s.scroll.reflectScrolledClipView(&clip);
        }
        let y = y - banner;
        if banner > 0.0 {
            let bw = if s.recover.isHidden() {
                0.0
            } else {
                (width / 2.0).min((s.recover.fittingSize().width + 8.0).max(64.0))
            };
            let end = margin + width - if s.dismiss.isHidden() { 12.0 } else { 38.0 };
            s.dismiss
                .setFrame(rect(margin + width - 34.0, y + 4.0, 26.0, 26.0));
            s.recover.setFrame(rect(end - bw, y + 4.0, bw, 26.0));
            s.notice.setFrame(rect(
                margin + 14.0,
                y + 8.0,
                (end - bw - margin - 20.0).max(1.0),
                18.0,
            ));
        }
        let overlap = if banner > 0.0 || approval > 0.0 || visible < natural {
            0.0
        } else {
            (composer - 20.0).clamp(0.0, 36.0)
        };
        // Timeline uses this overlap to keep the final message above the composer.
        s.timeline.set_bottom_overlap(overlap);
        s.timeline
            .view()
            .setFrame(rect(0.0, top, w, (y - top).max(0.0) + overlap));
    }

    fn apply(&self, incoming: Value) {
        let Some(s) = self.state() else { return };
        let old = s.model.borrow().clone();
        let same_key = old.get("key") == incoming.get("key");
        let mut model = incoming;
        let mut resync = false;
        if model.get("turnChanges").is_some() {
            let mut turns = if same_key {
                old["turns"].as_array().cloned().unwrap_or_default()
            } else {
                Vec::new()
            };
            let base = model["transcriptBase"].as_u64();
            let version = model["transcriptVersion"].as_u64();
            resync = !same_key
                || old.get("transcriptVersion") != model.get("transcriptBase")
                || base.and_then(|n| n.checked_add(1)) != version;
            if let Some(changes) = model["turnChanges"].as_array() {
                for change in changes {
                    let Some(index) = change["index"]
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                    else {
                        resync = true;
                        break;
                    };
                    let turn = &change["turn"];
                    if index > turns.len()
                        || !turn.is_object()
                        || (index < turns.len() && turns[index].get("id") != turn.get("id"))
                    {
                        resync = true;
                        break;
                    }
                    if index == turns.len() {
                        turns.push(turn.clone());
                    } else {
                        turns[index] = turn.clone();
                    }
                }
            }
            if resync {
                model["turns"] = if same_key {
                    old.get("turns").cloned().unwrap_or_else(|| json!([]))
                } else {
                    json!([])
                };
                if same_key {
                    if let Some(v) = old.get("transcriptVersion") {
                        model["transcriptVersion"] = v.clone();
                    } else {
                        model.as_object_mut().unwrap().remove("transcriptVersion");
                    }
                } else {
                    model.as_object_mut().unwrap().remove("transcriptVersion");
                }
            } else {
                model["turns"] = Value::Array(turns);
            }
            model.as_object_mut().unwrap().remove("turnChanges");
        } else if model.get("turns").is_none() {
            model["turns"] = if same_key {
                old.get("turns").cloned().unwrap_or_else(|| json!([]))
            } else {
                json!([])
            };
            if same_key && let Some(v) = old.get("transcriptVersion") {
                model["transcriptVersion"] = v.clone();
            }
        }
        *s.model.borrow_mut() = model.clone();
        let title = model["title"]
            .as_str()
            .filter(|v| !v.is_empty())
            .unwrap_or("New conversation");
        let title = NSString::from_str(title);
        s.title.setStringValue(&title);
        s.title.setToolTip(Some(&title));
        let status = if model["connected"] == true {
            model["state"].as_str().unwrap_or_default()
        } else {
            "Offline"
        };
        s.status.setStringValue(&NSString::from_str(status));
        let requests = model["requests"].as_array().is_some_and(|a| !a.is_empty());
        let status_color = if requests {
            NSColor::systemOrangeColor()
        } else {
            NSColor::secondaryLabelColor()
        };
        s.status.setTextColor(Some(&status_color));
        let (message, label, action) = recovery(&model);
        let message = NSString::from_str(&message);
        s.notice.setStringValue(&message);
        s.notice.setToolTip(Some(&message));
        s.notice.setHidden(message.length() == 0);
        s.recover.setHidden(action.is_none());
        s.recover
            .setTitle(&NSString::from_str(label.unwrap_or_default()));
        s.dismiss
            .setHidden(message.length() == 0 || action.is_some_and(|a| a != "restore"));
        let tip = NSString::from_str(if action == Some("restore") {
            "Discard unconfirmed draft"
        } else {
            "Dismiss"
        });
        s.dismiss.setToolTip(Some(&tip));
        s.history.apply(&model);
        s.approval.apply(&model);
        s.composer.apply(&model);
        if model["deferTranscript"] != true {
            let mut display = model;
            display["fontScale"] = json!(s.scale.get());
            s.timeline.apply(&display);
        }
        self.setNeedsLayout(true);
        if resync {
            self.route(json!({"action":"transcriptResync"}));
        }
    }

    fn route(&self, event: Value) {
        let Some(s) = self.state() else { return };
        let action = event["action"].as_str().unwrap_or_default();
        if action == "reuse" {
            let snapshot = s.composer.draft_snapshot();
            if snapshot.0.is_empty() && snapshot.1.as_array().is_none_or(Vec::is_empty) {
                s.composer.restore_message(&event);
                return;
            }
            let key = s.model.borrow().get("key").cloned();
            let pane = self.ivars().pane;
            let alert = NSAlert::new(mtm());
            alert.setMessageText(&NSString::from_str("Replace your current draft?"));
            alert.setInformativeText(&NSString::from_str(
                "This loads the earlier message for editing. Nothing will be sent.",
            ));
            alert.addButtonWithTitle(&NSString::from_str("Cancel"));
            alert.addButtonWithTitle(&NSString::from_str("Replace Draft"));
            if let Some(window) = self.window() {
                let completion = RcBlock::new(move |response: NSModalResponse| {
                    if response != 1001 {
                        return;
                    }
                    if let Some(view) = find(pane)
                        && let Some(state) = view.state()
                        && state.model.borrow().get("key").cloned() == key
                        && state.composer.draft_snapshot() == snapshot
                    {
                        state.composer.restore_message(&event);
                    }
                });
                alert.beginSheetModalForWindow_completionHandler(&window, Some(&completion));
            }
            return;
        }
        if action == "directory" {
            self.directory();
            return;
        }
        if action == "history" {
            s.history.show_from(&s.more, false);
        }
        let mut e = event;
        if !e.is_object() {
            return;
        }
        e["paneID"] = json!(self.ivars().pane);
        e["key"] = s
            .model
            .borrow()
            .get("key")
            .cloned()
            .unwrap_or_else(|| json!(""));
        EVENTS.with(|events| {
            let mut events = events.borrow_mut();
            if e["action"] == "draft"
                && events
                    .back()
                    .is_some_and(|last| last["paneID"] == e["paneID"] && last["action"] == "draft")
            {
                events.pop_back();
            }
            events.push_back(e);
        });
    }

    fn menu_item(&self, menu: &NSMenu, title: &str, tag: isize) -> Retained<NSMenuItem> {
        // SAFETY: This view implements agentMenu: and is retained by its tile.
        unsafe {
            let item = menu.addItemWithTitle_action_keyEquivalent(
                &NSString::from_str(title),
                Some(sel!(agentMenu:)),
                &NSString::from_str(""),
            );
            item.setTarget(Some(self));
            item.setTag(tag);
            item
        }
    }

    fn directory(&self) {
        let Some(s) = self.state() else { return };
        let model = s.model.borrow().clone();
        if model["running"] == true {
            objc2_app_kit::NSBeep();
            return;
        }
        let menu = NSMenu::new(mtm());
        self.menu_item(&menu, "Choose Folder…", 6);
        if let Some(recent) = model["recent"].as_array()
            && !recent.is_empty()
        {
            menu.addItem(&NSMenuItem::sectionHeaderWithTitle(
                &NSString::from_str("Recent Folders"),
                mtm(),
            ));
            for (i, path) in recent.iter().enumerate() {
                let Some(path) = path.as_str() else { continue };
                let display = path
                    .strip_prefix(&format!("{}/", std::env::var("HOME").unwrap_or_default()))
                    .map_or_else(|| path.to_owned(), |tail| format!("~/{tail}"));
                let item = self.menu_item(&menu, &display, 100 + i as isize);
                if model["cwd"] == path {
                    item.setState(1);
                }
            }
        }
        menu.popUpMenuPositioningItem_atLocation_inView(None, NSEvent::mouseLocation(), None);
    }

    fn choose(&self, binary: bool) {
        let Some(s) = self.state() else { return };
        let Some(window) = self.window() else { return };
        let key = s.model.borrow().get("key").cloned();
        let cwd = s.model.borrow()["cwd"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let pane = self.ivars().pane;
        let panel = NSOpenPanel::openPanel(mtm());
        panel.setCanChooseDirectories(!binary);
        panel.setCanChooseFiles(binary);
        panel.setTitle(Some(&NSString::from_str(if binary {
            "Choose Codex Executable"
        } else {
            "Working Directory"
        })));
        if !cwd.is_empty() {
            panel.setDirectoryURL(Some(&NSURL::fileURLWithPath_isDirectory(
                &NSString::from_str(&cwd),
                true,
            )));
        }
        let selected = panel.clone();
        let completion = RcBlock::new(move |response: NSModalResponse| {
            if response != 1 {
                return;
            }
            let Some(view) = find(pane) else { return };
            let Some(state) = view.state() else { return };
            if state.model.borrow().get("key").cloned() != key {
                return;
            }
            let Some(path) = selected.URL().and_then(|url| url.path()) else {
                return;
            };
            if !binary {
                view.route(json!({"action":"cwd","path":path.to_string()}));
            } else if NSFileManager::defaultManager().isExecutableFileAtPath(&path) {
                // SAFETY: Store an NSString in the app's preferences.
                unsafe {
                    NSUserDefaults::standardUserDefaults()
                        .setObject_forKey(Some(&path), &NSString::from_str(CLI));
                }
                view.route(json!({"action":"retry"}));
            } else {
                objc2_app_kit::NSBeep();
            }
        });
        panel.beginSheetModalForWindow_completionHandler(&window, &completion);
    }

    fn toggle_notifications(&self) {
        let defaults = NSUserDefaults::standardUserDefaults();
        let key = NSString::from_str(NOTIFICATIONS);
        let enable = !defaults.boolForKey(&key);
        defaults.setBool_forKey(enable, &key);
        if !enable {
            return;
        }
        if let Some(class) = objc2::runtime::AnyClass::get(c"UNUserNotificationCenter") {
            // SAFETY: The UserNotifications framework defines these selectors.
            let center: Option<Retained<objc2::runtime::AnyObject>> =
                unsafe { msg_send![class, currentNotificationCenter] };
            if let Some(center) = center {
                let completion = RcBlock::new(
                    move |granted: objc2::runtime::Bool, _error: *mut objc2::runtime::AnyObject| {
                        if !granted.as_bool() {
                            NSUserDefaults::standardUserDefaults()
                                .setBool_forKey(false, &NSString::from_str(NOTIFICATIONS));
                        }
                    },
                );
                // SAFETY: The center copies the escaping authorization callback.
                unsafe {
                    let _: () = msg_send![&*center, requestAuthorizationWithOptions: 4usize, completionHandler: &*completion];
                }
            }
        }
    }

    fn options(&self) {
        let menu = NSMenu::new(mtm());
        self.menu_item(&menu, "Use Choices for New Conversations", 1);
        let notice = self.menu_item(&menu, "Agent Notifications", 2);
        if NSUserDefaults::standardUserDefaults().boolForKey(&NSString::from_str(NOTIFICATIONS)) {
            notice.setState(1);
        }
        menu.addItem(&NSMenuItem::separatorItem(mtm()));
        menu.addItem(&NSMenuItem::sectionHeaderWithTitle(
            &NSString::from_str("Codex App Server"),
            mtm(),
        ));
        self.menu_item(&menu, "Reconnect", 3);
        self.menu_item(&menu, "Choose Executable…", 4);
        let automatic = self.menu_item(&menu, "Detect Automatically", 5);
        if NSUserDefaults::standardUserDefaults()
            .stringForKey(&NSString::from_str(CLI))
            .is_none_or(|s| s.length() == 0)
        {
            automatic.setState(1);
        }
        if let Some(s) = self.state() {
            menu.popUpMenuPositioningItem_atLocation_inView(
                None,
                NSPoint::new(0.0, s.more.bounds().size.height),
                Some(&s.more),
            );
        }
    }
}

pub(super) fn is_agent(view: &NSView) -> bool {
    view.downcast_ref::<AgentView>().is_some()
}
pub(super) fn is_view(view: &NSView) -> bool {
    is_agent(view)
}

pub(super) fn focus(view: &NSView) {
    let Some(agent) = view.downcast_ref::<AgentView>() else {
        return;
    };
    let Some(s) = agent.state() else { return };
    let inside = agent
        .window()
        .and_then(|w| w.firstResponder())
        .and_then(|r| r.downcast::<NSView>().ok())
        .is_some_and(|r| std::ptr::eq(&*r, view) || r.isDescendantOf(view));
    if !inside {
        s.composer.focus_editor();
    }
}

pub(super) fn busy(view: &NSView) -> bool {
    view.downcast_ref::<AgentView>()
        .and_then(AgentView::state)
        .is_some_and(|s| s.model.borrow()["running"] == true)
}

fn marked(s: &AgentState) -> bool {
    let editor = s.composer.editor();
    // SAFETY: NSTextView implements NSTextInputClient's hasMarkedText.
    unsafe { msg_send![&*editor, hasMarkedText] }
}

pub(super) fn is_editor(event: &NSEvent) -> bool {
    let Some(responder) = event.window(mtm()).and_then(|w| w.firstResponder()) else {
        return false;
    };
    VIEWS.with(|views| {
        views
            .borrow()
            .values()
            .filter_map(Weak::load)
            .any(|v| v.state().is_some_and(|s| s.composer.is_editor(&responder)))
    })
}

pub(super) fn handle_key(event: &NSEvent) -> bool {
    let Some(window) = event.window(mtm()) else {
        return false;
    };
    let Some(responder) = window.firstResponder() else {
        return false;
    };
    let views: Vec<_> =
        VIEWS.with(|views| views.borrow().values().filter_map(Weak::load).collect());
    for view in views {
        let Some(s) = view.state() else { continue };
        if !s.composer.is_editor(&responder) {
            continue;
        }
        if marked(s) {
            return false;
        }
        let flags = event.modifierFlags();
        let command = objc2_app_kit::NSEventModifierFlags::Command;
        let shift = objc2_app_kit::NSEventModifierFlags::Shift;
        let relevant = flags
            & (command
                | shift
                | objc2_app_kit::NSEventModifierFlags::Control
                | objc2_app_kit::NSEventModifierFlags::Option);
        let key = event
            .charactersIgnoringModifiers()
            .map(|s| s.to_string().to_lowercase())
            .unwrap_or_default();
        let editing = (relevant == command && matches!(key.as_str(), "a" | "c" | "x" | "v" | "z"))
            || (relevant == (command | shift) && key == "z");
        if editing && s.composer.handle_key(event) {
            return true;
        }
        if root().window().is_some_and(|w| std::ptr::eq(&*w, &*window))
            && super::events::browser_shortcut(event) == Some(16)
        {
            emit(132, view.ivars().pane as f32, 16.0);
            return true;
        }
        return false;
    }
    false
}

fn fixture() -> bool {
    if !cfg!(debug_assertions)
        || std::env::var_os("ROAM_CHECK_M11").is_none()
        || std::env::var_os("ROAM_CHECK_URL").is_none()
        || std::env::var_os("ROAM_FIXTURE_DIR").is_none()
    {
        return false;
    }
    std::env::var("ROAM_CODEX_BIN").is_ok_and(|v| v.ends_with("/scripts/fixtures/codex"))
}

pub(super) fn check_keys(pane: i32) -> bool {
    if !fixture() {
        return false;
    }
    let Some(view) = find(pane) else { return false };
    let Some(s) = view.state() else { return false };
    let Some(window) = view.window() else {
        return false;
    };
    if !root().window().is_some_and(|w| std::ptr::eq(&*w, &*window)) {
        return false;
    }
    let previous = window.firstResponder();
    let snapshot = s.composer.draft_snapshot();
    let editor = s.composer.editor();
    // SAFETY: selectedRange is an NSTextView getter.
    let selection: objc2_foundation::NSRange = unsafe { msg_send![&*editor, selectedRange] };
    let pending = EVENTS.with(|q| q.borrow().clone());
    s.composer.replace_editor("abc", &json!([]));
    s.composer.focus_editor();
    let key = |code: u16, text: &str, flags: objc2_app_kit::NSEventModifierFlags| {
        let text = NSString::from_str(text);
        // SAFETY: The event is a synthetic key-down for the current AppKit window.
        NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            objc2_app_kit::NSEventType::KeyDown, NSPoint::new(0.0, 0.0), flags,
            objc2_foundation::NSProcessInfo::processInfo().systemUptime(),
            window.windowNumber(), None, &text, &text, false, code,
        )
    };
    let cmd = objc2_app_kit::NSEventModifierFlags::Command;
    let shift = objc2_app_kit::NSEventModifierFlags::Shift;
    let mut ok = window
        .firstResponder()
        .is_some_and(|r| s.composer.is_editor(&r));
    if let Some(a) = key(0, "a", cmd) {
        ok &= handle_key(&a);
        // SAFETY: NSTextView exposes selectedRange.
        let selected: objc2_foundation::NSRange = unsafe { msg_send![&*editor, selectedRange] };
        ok &= selected.location == 0 && selected.length == 3;
    } else {
        ok = false;
    }
    if ok {
        let z = NSString::from_str("Z");
        // SAFETY: NSTextView accepts insertText:replacementRange: with an NSString.
        unsafe {
            let _: () =
                msg_send![&*editor, insertText: &*z, replacementRange: NSRangeNotFound::range()];
        }
        editor.breakUndoCoalescing();
        if let (Some(undo), Some(redo)) = (key(6, "z", cmd), key(6, "z", cmd | shift)) {
            ok &= handle_key(&undo) && s.composer.draft_snapshot().0 == "abc";
            ok &= handle_key(&redo) && s.composer.draft_snapshot().0 == "Z";
        } else {
            ok = false;
        }
    }
    if ok {
        let count = super::events::count();
        let plain = key(36, "\r", shift).is_some_and(|e| !handle_key(&e));
        let command = key(36, "\r", cmd).is_some_and(|e| !handle_key(&e));
        let zoom = key(36, "\r", cmd | shift).is_some_and(|e| handle_key(&e));
        ok &= plain && command && zoom && super::events::count() == count + 1;
        if super::events::count() == count + 1 {
            ok &= super::events::pop_last()
                .is_some_and(|e| e.code == 132 && e.x == pane as f32 && e.y == 16.0);
        }
    }
    if ok {
        let text = NSString::from_str("に");
        let range = objc2_foundation::NSRange::new(1, 0);
        let replacement = NSRangeNotFound::range();
        // SAFETY: The text view implements the NSTextInputClient marked-text method.
        unsafe {
            let _: () = msg_send![&*editor, setMarkedText: &*text, selectedRange: range, replacementRange: replacement];
        }
        ok &= marked(s) && key(36, "\r", cmd | shift).is_some_and(|e| !handle_key(&e)) && marked(s);
        // SAFETY: NSTextView supports unmarkText after marked-text composition.
        unsafe {
            let _: () = msg_send![&*editor, unmarkText];
        }
    }
    s.composer.replace_editor(&snapshot.0, &snapshot.1);
    // SAFETY: Restore the selection after restoring the original text.
    unsafe {
        let _: () = msg_send![&*editor, setSelectedRange: selection];
    }
    window.makeFirstResponder(previous.as_deref());
    EVENTS.with(|q| *q.borrow_mut() = pending);
    ok
}

struct NSRangeNotFound;
impl NSRangeNotFound {
    fn range() -> objc2_foundation::NSRange {
        objc2_foundation::NSRange::new(isize::MAX as usize, 0)
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_agent_create(pane: i32) -> *mut c_void {
    let tile = super::tiles::roam_tile(pane).cast::<NSView>();
    if tile.is_null() {
        return std::ptr::null_mut();
    }
    let view = AgentView::new(pane);
    // SAFETY: roam_tile returns the live NSView for this pane. It retains the agent.
    unsafe { &*tile }.addSubview(&view);
    Retained::as_ptr(&view) as *mut c_void
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_agent_visible(handle: *mut c_void) -> bool {
    if handle.is_null() {
        return false;
    }
    // SAFETY: The handle is the live AgentView returned by roam_agent_create.
    let view = unsafe { &*handle.cast::<AgentView>() };
    // SAFETY: The live view retains its superview relationship through this call.
    let concealed = unsafe { view.superview() }
        .as_deref()
        .and_then(super::tiles::tile_info)
        .is_some_and(|t| t.concealed);
    view.window().is_some_and(|w| w.isVisible())
        && !view.isHiddenOrHasHiddenAncestor()
        && !concealed
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_agent_model(handle: *mut c_void, bytes: *const u8, n: usize) {
    if handle.is_null() || bytes.is_null() {
        return;
    }
    // SAFETY: The caller lends n bytes and a live AgentView for this synchronous call.
    let bytes = unsafe { std::slice::from_raw_parts(bytes, n) };
    // SAFETY: The handle is the live AgentView returned by roam_agent_create.
    let view = unsafe { &*handle.cast::<AgentView>() };
    if let Ok(model) = serde_json::from_slice::<Value>(bytes)
        && model.is_object()
    {
        view.apply(model);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_agent_event() -> *const c_char {
    let Some(event) = EVENTS.with(|q| q.borrow_mut().pop_front()) else {
        return std::ptr::null();
    };
    let Ok(data) = serde_json::to_string(&event) else {
        return std::ptr::null();
    };
    let Ok(data) = CString::new(data) else {
        return std::ptr::null();
    };
    LAST_EVENT.with(|last| {
        *last.borrow_mut() = data;
        last.borrow().as_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_agent_executable() -> *const c_char {
    let path = std::env::var("ROAM_CODEX_BIN")
        .ok()
        .or_else(|| {
            NSUserDefaults::standardUserDefaults()
                .stringForKey(&NSString::from_str(CLI))
                .map(|s| s.to_string())
        })
        .unwrap_or_default();
    LAST_CLI.with(|last| {
        *last.borrow_mut() = CString::new(path).unwrap_or_default();
        last.borrow().as_ptr()
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_agent_login(bytes: *const u8, n: usize) {
    if bytes.is_null() {
        return;
    }
    // SAFETY: The caller lends n bytes for this synchronous call.
    let bytes = unsafe { std::slice::from_raw_parts(bytes, n) };
    let Ok(text) = std::str::from_utf8(bytes) else {
        return;
    };
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(text))
        && url.scheme().is_some_and(|s| s.to_string() == "https")
    {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_agent_notify(pane: i32, bytes: *const u8, n: usize) {
    if bytes.is_null()
        || !NSUserDefaults::standardUserDefaults().boolForKey(&NSString::from_str(NOTIFICATIONS))
        || (objc2_app_kit::NSApplication::sharedApplication(mtm()).isActive()
            && super::toolbar::active_pane() == pane)
    {
        return;
    }
    // SAFETY: The caller lends n bytes for this synchronous call.
    let bytes = unsafe { std::slice::from_raw_parts(bytes, n) };
    let Ok(body) = std::str::from_utf8(bytes) else {
        return;
    };
    use objc2::runtime::{AnyClass, AnyObject};
    let (Some(center), Some(content), Some(request)) = (
        AnyClass::get(c"UNUserNotificationCenter"),
        AnyClass::get(c"UNMutableNotificationContent"),
        AnyClass::get(c"UNNotificationRequest"),
    ) else {
        return;
    };
    // SAFETY: These selectors are the public UserNotifications APIs.
    unsafe {
        let center: Retained<AnyObject> = msg_send![center, currentNotificationCenter];
        let content: Retained<AnyObject> = msg_send![content, new];
        let title = NSString::from_str("Roam · Agent");
        let body = NSString::from_str(body);
        let _: () = msg_send![&*content, setTitle: &*title];
        let _: () = msg_send![&*content, setBody: &*body];
        let id = objc2_foundation::NSUUID::UUID().UUIDString();
        let request: Retained<AnyObject> = msg_send![request, requestWithIdentifier: &*id,
            content: &*content, trigger: std::ptr::null::<AnyObject>()];
        let _: () = msg_send![&*center, addNotificationRequest: &*request,
            withCompletionHandler: std::ptr::null::<AnyObject>()];
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_agent_command(pane: i32, code: i32) {
    let view = find(pane);
    if code == 136 {
        if let Some(view) =
            view.or_else(|| VIEWS.with(|v| v.borrow().values().find_map(Weak::load)))
            && let Some(s) = view.state()
        {
            let in_root = view
                .window()
                .zip(root().window())
                .is_some_and(|(a, b)| std::ptr::eq(&*a, &*b))
                && !view.isHiddenOrHasHiddenAncestor();
            if in_root {
                s.history.show_from(&s.more, true);
            } else {
                s.history.show_from(&root(), true);
            }
        }
        return;
    }
    let Some(view) = view else { return };
    match code {
        135 => view.route(json!({"action":"history"})),
        134 => view.route(json!({"action":"new"})),
        137 => view.route(json!({"action":"stop"})),
        77..=79 => {
            let Some(s) = view.state() else { return };
            let scale = if code == 79 {
                1.0
            } else {
                (s.scale.get() + if code == 77 { 0.1 } else { -0.1 }).clamp(0.75, 2.0)
            };
            s.scale.set(scale);
            let mut display = s.model.borrow().clone();
            if display.is_object() {
                display["fontScale"] = json!(scale);
                s.timeline.apply(&display);
            }
        }
        _ => {}
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_agent_probe(pane: i32, code: i32) -> bool {
    if !fixture() {
        return false;
    }
    let Some(view) = find(pane) else { return false };
    let Some(s) = view.state() else { return false };
    let model = s.model.borrow().clone();
    if model.is_null() {
        return false;
    }
    let count = |key: &str| model[key].as_array().map_or(0, Vec::len);
    match code {
        0 => {
            model["disabled"] != true
                && s.composer.view().frame().size.height > 0.0
                && s.timeline.view().frame().size.height > 0.0
        }
        1 => s.approval.preferred_height() > 0.0 && count("requests") > 0,
        2 => s.composer.draft_snapshot().0 == "Saved draft",
        3 => model["connected"] == false,
        4 => model["threadId"] == "child-1",
        5 => count("queue") == 1,
        6 => model["threadId"] == "test-1",
        7 => count("turns") >= 2,
        8 => count("queue") == 0 && model["running"] != true,
        9 => model["state"] == "Working",
        20 | 21 => {
            let Some(q) = model["requests"].as_array().and_then(|q| q.first()) else {
                return false;
            };
            let result = if code == 20 {
                json!({"decision":"accept"})
            } else {
                json!({"answers":{"choice":{"answers":["First"]}}})
            };
            view.route(json!({"action":"answer","id":q["id"],"result":result}));
            true
        }
        22 => {
            view.route(json!({"action":"open","threadId":"child-1"}));
            true
        }
        23 => {
            view.route(json!({"action":"resume","threadId":"test-1"}));
            true
        }
        24 => {
            view.route(json!({"action":"retry"}));
            true
        }
        25 => {
            view.route(json!({"action":"cwd","path":"/private/tmp"}));
            true
        }
        26 => model["cwd"] == "/private/tmp",
        27 => {
            let frame = view.frame();
            // SAFETY: The live pane owns the view's superview relationship.
            let tile = unsafe { view.superview() }
                .as_deref()
                .and_then(super::tiles::tile_info);
            tile.is_some_and(|t| t.header && !t.concealed)
                && frame.origin.y >= 30.0
                && frame.size.width > 0.0
                && s.timeline.view().frame().size.height > 0.0
                && s.timeline.exercise_visible()
        }
        28 => check_keys(pane),
        29 => Approval::exercise_question_controls(),
        30 => {
            super::rich::RichView::exercise_table()
                && Timeline::exercise_follow()
                && Timeline::exercise_history()
        }
        31 => {
            render_samples(&model)
                && check_short_layout(&model)
                && s.composer.exercise_controls()
                && super::rich::RichView::exercise_updates()
                && !s.more.isBordered()
        }
        10..=19 => {
            if code == 10 && !(s.composer.exercise_controls() && s.composer.exercise_effort()) {
                return false;
            }
            let text = [
                "approve",
                "question",
                "hold",
                "next",
                "steer",
                "child",
                "Saved draft",
                "disconnect",
                "after",
                "Show a Rust example",
            ][(code - 10) as usize];
            if !s.composer.editor().isEditable() {
                return false;
            }
            s.composer.focus_editor();
            let editor = s.composer.editor();
            let range = objc2_foundation::NSRange::new(
                0,
                s.composer.draft_snapshot().0.encode_utf16().count(),
            );
            let text = NSString::from_str(text);
            // SAFETY: NSTextView accepts this replacement range and NSString. Using
            // its editing path sends the same change notification as typed text.
            unsafe {
                let _: () = msg_send![&*editor, setSelectedRange: range];
                let _: () = msg_send![&*editor, insertText: &*text, replacementRange: range];
            }
            if code == 16 {
                true
            } else if code == 14 {
                s.composer.exercise_steer()
            } else {
                s.composer.exercise_send()
            }
        }
        _ => false,
    }
}

fn contains(outer: NSRect, inner: NSRect) -> bool {
    inner.origin.x >= outer.origin.x - 0.01
        && inner.origin.y >= outer.origin.y - 0.01
        && inner.origin.x + inner.size.width <= outer.origin.x + outer.size.width + 0.01
        && inner.origin.y + inner.size.height <= outer.origin.y + outer.size.height + 0.01
}

fn check_short_layout(model: &Value) -> bool {
    // Use a separate real pane to exercise the scrollable input region without
    // changing the user's draft or the live conversation.
    let pane = i32::MIN;
    let pending = EVENTS.with(|q| q.borrow().clone());
    let view = AgentView::new(pane);
    let mut sample = model.clone();
    sample["draft"] = json!("One\nTwo\nThree");
    sample["requests"] = json!([{
        "id":"approval", "method":"item/commandExecution/requestApproval",
        "params":{"command":"echo test"}
    }]);
    view.setFrame(rect(0.0, 0.0, 320.0, 208.0));
    view.apply(sample);
    view.layoutSubtreeIfNeeded();
    let result = view.state().is_some_and(|s| {
        let document = s.document.bounds();
        let scroll = s.scroll.bounds();
        let composer = s.composer.view().frame();
        let approval = s.approval.view().frame();
        let separated = approval.origin.y + approval.size.height <= composer.origin.y + 0.01;
        if document.size.height <= scroll.size.height
            || approval.size.height != s.approval.preferred_height()
            || !contains(document, composer)
            || !contains(document, approval)
            || !separated
        {
            return false;
        }
        let bottom = composer.origin.y + composer.size.height;
        s.document
            .scrollRectToVisible(rect(0.0, bottom - 1.0, 1.0, 1.0));
        let clip = s.scroll.contentView().bounds();
        clip.origin.y + clip.size.height >= bottom - 1.0
    });
    VIEWS.with(|views| {
        views.borrow_mut().remove(&pane);
    });
    EVENTS.with(|q| *q.borrow_mut() = pending);
    result
}

fn render_samples(model: &Value) -> bool {
    let Some(directory) = std::env::var_os("ROAM_AGENT_RENDERS") else {
        return true;
    };
    use objc2_app_kit::{
        NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
        NSBackingStoreType, NSBitmapImageFileType, NSWindow, NSWindowStyleMask,
    };
    struct RestoreDark(bool);
    impl Drop for RestoreDark {
        fn drop(&mut self) {
            super::DARK.set(self.0);
        }
    }
    let _dark = RestoreDark(super::DARK.get());
    let pending = EVENTS.with(|q| q.borrow().clone());
    let mut sample = model.clone();
    sample["title"] = json!("Verify the build");
    sample["turns"] = json!([{
        "id":"demo","status":"completed","items":[
            {"id":"q","type":"userMessage","content":[{"type":"text","text":"How can I verify the build locally?"}]},
            {"id":"work","type":"agentMessage","phase":"commentary","text":"I’ll check the workspace."},
            {"id":"a","type":"agentMessage","text":"Run the **workspace tests** from the project root. Add `--locked` to keep dependencies unchanged.\n\n```sh\ncargo nextest run --workspace --locked\n```\n\nThen check the output for failures before packaging."}
        ]
    }]);
    let result = (|| {
        for width in [420, 1120] {
            for dark in [false, true] {
                super::DARK.set(dark);
                let frame = rect(0.0, 0.0, width as f64, 620.0);
                // SAFETY: This fixture owns the window and releases it after rendering.
                let window = unsafe {
                    let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                        NSWindow::alloc(mtm()),
                        frame,
                        NSWindowStyleMask::Borderless,
                        NSBackingStoreType::Buffered,
                        false,
                    );
                    window.setReleasedWhenClosed(false);
                    let appearance = NSAppearance::appearanceNamed(if dark {
                        NSAppearanceNameDarkAqua
                    } else {
                        NSAppearanceNameAqua
                    });
                    window.setAppearance(appearance.as_deref());
                    window
                };
                let view = AgentView::new(i32::MIN);
                view.setFrame(frame);
                window.setContentView(Some(&view));
                for state in ["answer", "draft", "question", "empty"] {
                    let mut display = sample.clone();
                    display["key"] = json!(state);
                    match state {
                        "draft" => {
                            display["running"] = json!(true);
                            display["draft"] =
                                json!("Check the output for warnings.\nThen summarize the result.");
                        }
                        "question" => {
                            display["requests"] = json!([{
                                "id":"free", "method":"item/tool/requestUserInput",
                                "params":{"questions":[{"id":"text","question":"Which target should I build?"}]}
                            }])
                        }
                        "empty" => {
                            display["turns"] = json!([]);
                            display["title"] = json!("New conversation");
                            display["cwd"] = json!("~/dev/roam");
                        }
                        _ => {}
                    }
                    view.apply(display);
                    view.layoutSubtreeIfNeeded();
                    let Some(bitmap) = view.bitmapImageRepForCachingDisplayInRect(frame) else {
                        return false;
                    };
                    view.cacheDisplayInRect_toBitmapImageRep(frame, &bitmap);
                    // SAFETY: An empty image-properties dictionary is valid for PNG encoding.
                    let data = unsafe {
                        bitmap.representationUsingType_properties(
                            NSBitmapImageFileType::PNG,
                            &objc2_foundation::NSDictionary::new(),
                        )
                    };
                    let Some(data) = data else { return false };
                    let theme = if dark {
                        "NSAppearanceNameDarkAqua"
                    } else {
                        "NSAppearanceNameAqua"
                    };
                    let path = std::path::Path::new(&directory)
                        .join(format!("{width}-{theme}-{state}.png"));
                    if !data
                        .writeToFile_atomically(&NSString::from_str(&path.to_string_lossy()), true)
                    {
                        return false;
                    }
                }
                window.setContentView(None);
            }
        }
        true
    })();
    VIEWS.with(|views| {
        views.borrow_mut().remove(&i32::MIN);
    });
    EVENTS.with(|q| *q.borrow_mut() = pending);
    result
}
