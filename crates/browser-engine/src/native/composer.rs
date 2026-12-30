mod widgets;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{DefinedClass, class, msg_send, sel};
use objc2_app_kit::{NSColor, NSEvent, NSResponder, NSTextView, NSView};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRange, NSRect, NSSize, NSString};
use serde_json::{Value, json};

use widgets::{ComposerEditor, ComposerPrimary, ComposerSurface, ComposerView};

type Object = Retained<AnyObject>;

// All selectors below are AppKit/Foundation selectors on the indicated objects.
// AppKit objects are created and used exclusively on the main thread.
macro_rules! send {
    ($($tokens:tt)*) => {{
        // SAFETY: Each call supplies the receiver and arguments required by its selector.
        unsafe { msg_send![$($tokens)*] }
    }};
}

mod attachments;

fn object(class_name: &CStr) -> Object {
    let class = AnyClass::get(class_name).expect("AppKit class is available");
    send![class, new]
}

fn ns(value: &str) -> Retained<NSString> {
    NSString::from_str(value)
}
fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w.max(0.0), h.max(0.0)))
}
fn color(white: f64, alpha: f64) -> Retained<NSColor> {
    NSColor::colorWithWhite_alpha(white, alpha)
}
fn frame(view: &AnyObject, frame: NSRect) {
    let _: () = send![view, setFrame: frame];
}
fn hide(view: &AnyObject, hidden: bool) {
    let _: () = send![view, setHidden: hidden];
}
fn add(parent: &AnyObject, child: &AnyObject) {
    let _: () = send![parent, addSubview: child];
}
fn text(view: &AnyObject) -> String {
    let s: Option<Retained<NSString>> = send![view, string];
    s.map_or_else(String::new, |s| s.to_string())
}
fn set_text(view: &AnyObject, value: &str) {
    let _: () = send![view, setString: &*ns(value)];
}
fn tooltip(view: &AnyObject, value: &str) {
    let s = ns(value);
    let _: () = send![view, setToolTip: &*s];
    let _: () = send![view, setAccessibilityLabel: &*s];
}
fn value_string(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}
fn array(value: &Value, key: &str) -> Vec<Value> {
    value
        .get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}
fn truth(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}
fn strings(value: &Value, key: &str) -> Vec<String> {
    array(value, key)
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}
fn effort_name(value: &str) -> String {
    match value {
        "low" => "Light".into(),
        "xhigh" => "Extra high".into(),
        "" => "Default".into(),
        _ => {
            let mut chars = value.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
                .unwrap_or_default()
        }
    }
}
fn model_name(value: &str) -> String {
    let Some(rest) = value.strip_prefix("gpt-") else {
        return value.to_owned();
    };
    let mut parts = rest.split('-');
    let mut name = format!("GPT-{}", parts.next().unwrap_or_default());
    for part in parts {
        name.push(' ');
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            name.extend(first.to_uppercase());
            name.push_str(chars.as_str());
        }
    }
    name
}

#[derive(Clone)]
enum Command {
    Options(Value),
    Run(String),
    ChooseFiles,
    Capture,
    Paste,
    Open(String),
    Dictate,
    ToggleSteer,
    Link(String),
    Model(String),
    Effort(String),
    Slider(Vec<String>),
    Permission(String),
}

#[derive(Clone)]
struct Suggestion {
    title: String,
    detail: String,
    kind: &'static str,
    path: Option<String>,
}

type FileCache = (String, std::time::Instant, Vec<(String, String, bool)>);

struct State {
    model: Value,
    attachments: Vec<String>,
    queue: Vec<Value>,
    history: HashMap<String, Vec<String>>,
    history_index: isize,
    history_draft: String,
    editing: isize,
    saved: Option<(String, Vec<String>)>,
    suggestions: Vec<Suggestion>,
    suggestion_range: Option<(usize, usize)>,
    suggestion_prefix: String,
    selected_suggestion: usize,
    file_cache: Option<FileCache>,
    changing: bool,
    focused: bool,
    dragging: bool,
    width: f64,
    editor_height: f64,
    last_height: f64,
    commands: HashMap<isize, Command>,
    next_command: isize,
    popover: Option<Object>,
    effort_slider: Option<Object>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            model: Value::Null,
            attachments: Vec::new(),
            queue: Vec::new(),
            history: HashMap::new(),
            history_index: -1,
            history_draft: String::new(),
            editing: -1,
            saved: None,
            suggestions: Vec::new(),
            suggestion_range: None,
            suggestion_prefix: String::new(),
            selected_suggestion: 0,
            file_cache: None,
            changing: false,
            focused: false,
            dragging: false,
            width: 0.0,
            editor_height: 34.0,
            last_height: 0.0,
            commands: HashMap::new(),
            next_command: 10000,
            popover: None,
            effort_slider: None,
        }
    }
}

struct Controls {
    surface: Retained<ComposerSurface>,
    editor_scroll: Object,
    chips: Object,
    collection: Object,
    attachment_source: Retained<attachments::AttachmentSource>,
    queue: Object,
    suggestions: Object,
    editing_label: Object,
    cancel: Object,
    attach: Object,
    model: Object,
    permission: Object,
    more: Object,
    voice: Object,
    send: Object,
    stop: Object,
    usage: Object,
}

struct Core {
    root: Retained<ComposerView>,
    editor: Retained<ComposerEditor>,
    controls: Controls,
    state: RefCell<State>,
    laying_out: Cell<bool>,
    send_style: Cell<u8>,
    submit: Box<dyn Fn(Value)>,
    relayout: Box<dyn Fn()>,
    capture: RefCell<Option<(std::process::Child, String, String)>>,
}

/// A conversation's native composer. The host retains this alongside its view.
pub(super) struct Composer {
    core: Rc<Core>,
}

fn button(root: &ComposerView, title: &str, symbol: Option<&str>, tip: &str, tag: isize) -> Object {
    let b: Object = if tag == 6 || tag == 7 {
        let primary = ComposerPrimary::new(MainThreadMarker::new().expect("main thread"));
        let raw = Retained::into_raw(primary).cast::<AnyObject>();
        // SAFETY: The retained NSButton subclass is an Objective-C object.
        let primary: Object = unsafe { Retained::from_raw(raw).expect("retained button") };
        let _: () = send![&*primary, setComposerPrimaryBlue: tag == 6];
        primary
    } else if (1..=4).contains(&tag) {
        let allocated: Allocated<AnyObject> = send![class!(NSPopUpButton), alloc];
        let popup: Object = send![allocated, initWithFrame: NSRect::ZERO, pullsDown: true];
        let menu = object(c"NSMenu");
        let _: () = send![&*menu, setDelegate: root];
        let _: () = send![&*menu, setAutoenablesItems: false];
        let item: Object = send![send_alloc_menu_item(), initWithTitle: &*ns(title), action: None::<objc2::runtime::Sel>, keyEquivalent: &*ns("")];
        if let Some(symbol) = symbol {
            let image: Option<Object> = send![class!(NSImage), imageWithSystemSymbolName: &*ns(symbol), accessibilityDescription: &*ns(tip)];
            if let Some(image) = image {
                let _: () = send![&*item, setImage: &*image];
            }
        }
        let _: () = send![&*menu, addItem: &*item];
        let _: () = send![&*popup, setMenu: &*menu];
        popup
    } else {
        object(c"NSButton")
    };
    let _: () = send![&*b, setBordered: false];
    let _: () = send![&*b, setTitle: &*ns(title)];
    let _: () = send![&*b, setFont: &*super::font(12.0, 0.23)];
    if !(1..=4).contains(&tag) {
        let _: () = send![&*b, setTarget: root];
        let _: () = send![&*b, setAction: sel!(composerAction:)];
    }
    let _: () = send![&*b, setTag: tag];
    if let Some(symbol) = symbol {
        let image: Option<Object> = send![class!(NSImage), imageWithSystemSymbolName: &*ns(symbol), accessibilityDescription: &*ns(tip)];
        if let Some(image) = image {
            let _: () = send![&*b, setImage: &*image];
            let _: () = send![&*b, setImagePosition: 1_isize];
        }
    }
    tooltip(&b, tip);
    b
}
fn label(title: &str) -> Object {
    let label: Object = send![class!(NSTextField), labelWithString: &*ns(title)];
    let _: () = send![&*label, setFont: &*super::font(12.0, 0.0)];
    label
}
fn scroll() -> Object {
    let scroll = object(c"NSScrollView");
    let _: () = send![&*scroll, setDrawsBackground: false];
    let _: () = send![&*scroll, setBorderType: 0_usize];
    let _: () = send![&*scroll, setAutohidesScrollers: true];
    scroll
}
fn document(scroll: &AnyObject, view: &AnyObject) {
    let _: () = send![scroll, setDocumentView: view];
}
fn flipped_document() -> Object {
    // A scroll document uses top-down coordinates through a flipped surface.
    let mtm = MainThreadMarker::new().expect("composer runs on main thread");
    let view = ComposerSurface::new(mtm, 0.0);
    // Retaining as AnyObject preserves the native subclass.
    let ptr: *mut AnyObject = Retained::into_raw(view).cast();
    // SAFETY: into_raw transferred one retained reference of an Objective-C object.
    unsafe { Retained::from_raw(ptr).expect("retained view") }
}

impl Composer {
    pub(super) fn new(submit: impl Fn(Value) + 'static, relayout: impl Fn() + 'static) -> Self {
        let mtm = MainThreadMarker::new().expect("composer runs on main thread");
        let root = ComposerView::new(mtm);
        let editor = ComposerEditor::new(mtm);
        let surface = ComposerSurface::new(mtm, 22.0);
        let editor_scroll = scroll();
        let _: () = send![&*editor_scroll, setHasVerticalScroller: true];
        let _: () = send![&*editor, setRichText: false];
        let _: () = send![&*editor, setAllowsUndo: true];
        let _: () = send![&*editor, setImportsGraphics: false];
        let _: () = send![&*editor, setDrawsBackground: false];
        let _: () = send![&*editor, setFont: &*super::font(super::text_size(), 0.0)];
        let _: () = send![&*editor, setTextContainerInset: NSSize::new(0.0, 3.0)];
        let container: Object = send![&*editor, textContainer];
        let _: () = send![&*container, setLineFragmentPadding: 0.0_f64];
        let _: () = send![&*container, setWidthTracksTextView: true];
        let _: () = send![&*editor, setAutoresizingMask: 2_usize];
        let _: () = send![&*editor, setMaxSize: NSSize::new(f64::MAX, f64::MAX)];
        let _: () = send![&*editor, setVerticallyResizable: true];
        let _: () = send![&*editor, setHorizontallyResizable: false];
        let _: () = send![&*editor, setDelegate: &*root];
        tooltip(&editor, "Message agent");
        document(&editor_scroll, &editor);
        let chips = scroll();
        let _: () = send![&*chips, setHasHorizontalScroller: true];
        let (collection, attachment_source) = attachments::collection();
        document(&chips, &collection);
        let queue = scroll();
        let _: () = send![&*queue, setHasVerticalScroller: true];
        let suggestions = flipped_document();
        let editing_label = label("Editing queued message");
        let cancel = button(&root, "Cancel", None, "Cancel queue edit", 8);
        let attach = button(&root, "", Some("plus"), "Attach files or folders", 1);
        let model = button(&root, "Model", None, "Model and reasoning effort", 2);
        let permission = button(&root, "Permissions", None, "Choose permission mode", 3);
        let more = button(
            &root,
            "",
            Some("slider.horizontal.3"),
            "Composer options",
            4,
        );
        let voice = button(&root, "", Some("mic"), "Start dictation", 5);
        let send_button = button(&root, "", Some("arrow.up"), "Send message", 6);
        let stop = button(&root, "", Some("stop.fill"), "Stop running turn", 7);
        let usage = button(&root, "", Some("chart.pie"), "Usage and limits", 9);
        add(&root, &surface);
        add(&surface, &editor_scroll);
        add(&surface, &chips);
        for b in [
            &attach,
            &model,
            &permission,
            &more,
            &voice,
            &send_button,
            &stop,
            &usage,
        ] {
            add(&surface, b);
        }
        for b in [&queue, &suggestions, &editing_label, &cancel] {
            add(&root, b);
        }
        let core = Rc::new(Core {
            root,
            editor,
            controls: Controls {
                surface,
                editor_scroll,
                chips,
                collection,
                attachment_source,
                queue,
                suggestions,
                editing_label,
                cancel,
                attach,
                model,
                permission,
                more,
                voice,
                send: send_button,
                stop,
                usage,
            },
            state: RefCell::new(State::default()),
            laying_out: Cell::new(false),
            send_style: Cell::new(0),
            submit: Box::new(submit),
            relayout: Box::new(relayout),
            capture: RefCell::new(None),
        });
        *core.root.ivars().core.borrow_mut() = Rc::downgrade(&core);
        *core.editor.ivars().core.borrow_mut() = Rc::downgrade(&core);
        *core.controls.surface.ivars().core.borrow_mut() = Rc::downgrade(&core);
        *core.controls.attachment_source.ivars().core.borrow_mut() = Rc::downgrade(&core);
        let types = object(c"NSMutableArray");
        for name in ["public.file-url", "public.png", "public.tiff"] {
            let _: () = send![&*types, addObject: &*ns(name)];
        }
        let _: () = send![&*core.root, registerForDraggedTypes: &*types];
        let _: () = send![&*core.editor, registerForDraggedTypes: &*types];
        Self { core }
    }
    pub(super) fn view(&self) -> Retained<NSView> {
        Retained::clone(&self.core.root).into_super()
    }
    pub(super) fn editor(&self) -> Retained<NSTextView> {
        Retained::clone(&self.core.editor).into_super()
    }
    pub(super) fn is_editor(&self, responder: &NSResponder) -> bool {
        widgets::is_editor(&self.core.editor, responder)
    }
    pub(super) fn apply(&self, model: &Value) {
        self.core.apply(model);
    }
    pub(super) fn preferred_height(&self) -> f64 {
        self.core.preferred_height()
    }
    pub(super) fn focus_editor(&self) {
        self.core.focus_editor();
    }
    pub(super) fn restore_message(&self, message: &Value) {
        self.core.restore_message(message);
    }
    pub(super) fn handle_key(&self, event: &NSEvent) -> bool {
        self.core.handle_key(event)
    }
    pub(super) fn replace_editor(&self, text: &str, attachments: &Value) {
        self.core
            .replace_editor(text, strings(&json!({"paths": attachments}), "paths"));
    }
    pub(super) fn draft_snapshot(&self) -> (String, Value, isize) {
        let state = self.core.state.borrow();
        (
            text(&self.core.editor),
            json!(state.attachments),
            state.editing,
        )
    }
}

impl Core {
    fn emit(&self, event: Value) {
        (self.submit)(event);
    }
    fn key(&self) -> String {
        value_string(&self.state.borrow().model, "key")
    }
    fn draft(&self) -> String {
        text(&self.editor)
    }

    fn focus_editor(&self) {
        let window: Option<Object> = send![&*self.root, window];
        if let Some(window) = window {
            let _: bool = send![&*window, makeFirstResponder: &*self.editor];
        }
    }
    fn focus_changed(&self, focused: bool) {
        self.state.borrow_mut().focused = focused;
        let _: () = send![&*self.controls.surface, setNeedsDisplay: true];
    }
    fn is_focused(&self) -> bool {
        self.state.borrow().focused
    }
    fn resized(&self, width: f64) {
        let changed = (self.state.borrow().width - width).abs() > 0.5;
        if changed {
            self.state.borrow_mut().width = width;
            self.rebuild_queue();
            self.rebuild_chips();
            self.rebuild_suggestions();
            self.notify_layout();
        }
    }
    fn compact(&self) -> bool {
        let state = self.state.borrow();
        let width = state.width;
        let request = !array(&state.model, "requests").is_empty();
        if (!request && width >= 540.0) || width < 300.0 || !state.attachments.is_empty() {
            return false;
        }
        let draft = self.draft();
        if draft.contains('\n') {
            return false;
        }
        let running = truth(&state.model, "running");
        let queueing = running && (state.editing >= 0 || !draft.trim().is_empty());
        let actions = 2.0
            + 53.0
            + 12.0
            + 64.0
            + 41.0
            + if queueing { 41.0 } else { 0.0 }
            + if width >= 342.0 { 28.0 } else { 0.0 };
        let text_width = draft
            .chars()
            .map(|c| if c.is_ascii() { 0.53 } else { 0.95 })
            .sum::<f64>()
            * super::text_size();
        text_width.ceil() + 8.0 <= (width - actions).max(0.0)
    }
    fn preferred_height(&self) -> f64 {
        let compact = self.compact();
        let state = self.state.borrow();
        let queue = if state.queue.is_empty() {
            0.0
        } else {
            state.queue.len().min(3) as f64 * 36.0 + 6.0
        };
        let suggestions = if state.suggestions.is_empty() {
            0.0
        } else {
            state.suggestions.len().min(5) as f64 * 30.0 + 10.0
        };
        let chips = if state.attachments.is_empty() {
            0.0
        } else {
            46.0
        };
        queue
            + suggestions
            + if state.editing >= 0 { 34.0 } else { 0.0 }
            + 10.0
            + if compact {
                48.0
            } else {
                62.0 + state.editor_height + chips
            }
            + 18.0
    }
    fn notify_layout(&self) {
        if self.laying_out.replace(true) {
            return;
        }
        self.arrange();
        let changed = self.measure_editor();
        if changed {
            self.arrange();
        }
        let height = self.preferred_height();
        let notify = {
            let mut state = self.state.borrow_mut();
            let changed = (height - state.last_height).abs() > 0.5;
            if changed {
                state.last_height = height;
            }
            changed
        };
        self.laying_out.set(false);
        if notify {
            (self.relayout)();
        }
    }
    fn measure_editor(&self) -> bool {
        if self.state.borrow().changing {
            return false;
        }
        let container: Object = send![&*self.editor, textContainer];
        let layout: Object = send![&*self.editor, layoutManager];
        let _: () = send![&*layout, ensureLayoutForTextContainer: &*container];
        let used: NSRect = send![&*layout, usedRectForTextContainer: &*container];
        let height = (used.size.height + 6.0).ceil().clamp(34.0, 160.0);
        let mut state = self.state.borrow_mut();
        if (height - state.editor_height).abs() > 0.5 {
            state.editor_height = height;
            true
        } else {
            false
        }
    }
    fn arrange(&self) {
        let compact = self.compact();
        let (w, qh, sh, editing, eh, chip, running, disabled, has_draft) = {
            let s = self.state.borrow();
            (
                s.width,
                if s.queue.is_empty() {
                    0.0
                } else {
                    s.queue.len().min(3) as f64 * 36.0 + 6.0
                },
                if s.suggestions.is_empty() {
                    0.0
                } else {
                    s.suggestions.len().min(5) as f64 * 30.0 + 10.0
                },
                s.editing >= 0,
                s.editor_height,
                if s.attachments.is_empty() { 0.0 } else { 46.0 },
                truth(&s.model, "running"),
                truth(&s.model, "disabled"),
                !self.draft().trim().is_empty() || !s.attachments.is_empty(),
            )
        };
        let c = &self.controls;
        frame(&c.queue, rect(0.0, 0.0, w, qh));
        hide(&c.queue, qh == 0.0);
        frame(&c.suggestions, rect(0.0, qh, w, sh));
        hide(&c.suggestions, sh == 0.0);
        let mut y = qh + sh;
        frame(&c.editing_label, rect(12.0, y + 7.0, w - 85.0, 19.0));
        frame(&c.cancel, rect(w - 65.0, y + 3.0, 60.0, 26.0));
        hide(&c.editing_label, !editing);
        hide(&c.cancel, !editing);
        if editing {
            y += 34.0;
        }
        y += 10.0;
        let inner = (w - 2.0).max(0.0);
        let surface_h = if compact { 48.0 } else { 62.0 + eh + chip };
        frame(&c.surface, rect(1.0, y, inner, surface_h));
        hide(&c.stop, !running);
        hide(&c.send, running && !has_draft && !editing);
        hide(&c.permission, compact);
        hide(&c.model, compact);
        hide(&c.voice, false);
        hide(&c.usage, compact && inner < 340.0);
        hide(&c.more, !compact);
        hide(&c.chips, chip == 0.0);
        for b in [
            &c.attach,
            &c.model,
            &c.more,
            &c.voice,
            &c.permission,
            &c.stop,
            &c.send,
        ] {
            let _: () = send![&**b, setEnabled: !disabled];
        }
        let _: () = send![&*c.send, setEnabled: !disabled && has_draft];
        let style = if editing {
            2
        } else if running {
            1
        } else {
            0
        };
        if self.send_style.replace(style) != style {
            let _: () = send![&*c.send, setComposerPrimaryBlue: style == 0];
            let symbol = if editing {
                "checkmark"
            } else if running {
                "arrow.down"
            } else {
                "arrow.up"
            };
            let image: Option<Object> = send![class!(NSImage), imageWithSystemSymbolName: &*ns(symbol), accessibilityDescription: None::<&NSString>];
            if let Some(image) = image {
                let _: () = send![&*c.send, setImage: &*image];
            }
        }
        tooltip(
            &c.send,
            if editing {
                "Save queued message"
            } else if running {
                "Queue message"
            } else {
                "Send message"
            },
        );
        let mut right = inner - 12.0;
        if compact {
            frame(&c.attach, rect(10.0, 7.0, 34.0, 34.0));
            if running {
                right -= 38.0;
                frame(&c.stop, rect(right, 5.0, 38.0, 38.0));
                right -= 3.0;
            }
            if !running || has_draft || editing {
                right -= 38.0;
                frame(&c.send, rect(right, 5.0, 38.0, 38.0));
                right -= 3.0;
            }
            right -= 32.0;
            frame(&c.voice, rect(right, 7.0, 32.0, 34.0));
            right -= 32.0;
            frame(&c.more, rect(right, 7.0, 32.0, 34.0));
            if inner >= 340.0 {
                right -= 28.0;
                frame(&c.usage, rect(right, 7.0, 28.0, 34.0));
            }
            frame(&c.editor_scroll, rect(49.0, 12.0, right - 53.0, 24.0));
        } else {
            frame(&c.chips, rect(16.0, 13.0, inner - 32.0, chip));
            frame(&c.editor_scroll, rect(16.0, 10.0 + chip, inner - 32.0, eh));
            let by = surface_h - 42.0;
            frame(&c.attach, rect(12.0, by, 34.0, 36.0));
            let permission_title = value_string(&self.state.borrow().model, "permission");
            let pw = (permission_title.chars().count() as f64 * 7.0 + 30.0)
                .clamp(70.0, 205.0)
                .min((inner - 182.0).max(70.0));
            frame(&c.permission, rect(48.0, by + 1.0, pw, 34.0));
            if running {
                right -= 38.0;
                frame(&c.stop, rect(right, by - 1.0, 38.0, 38.0));
                right -= 3.0;
            }
            if !running || has_draft || editing {
                right -= 38.0;
                frame(&c.send, rect(right, by - 1.0, 38.0, 38.0));
                right -= 3.0;
            }
            hide(&c.voice, right < 116.0);
            if right >= 116.0 {
                right -= 32.0;
                frame(&c.voice, rect(right, by, 32.0, 36.0));
            }
            let available = (right - (48.0 + pw) - 6.0).max(0.0);
            let model_width =
                (value_string(&self.state.borrow().model, "model").len() as f64 * 7.0 + 60.0)
                    .min(245.0);
            let show_model = available >= 120.0;
            hide(&c.model, !show_model);
            hide(&c.usage, !show_model);
            hide(&c.more, show_model);
            if show_model {
                let mw = model_width.min((available - 27.0).max(0.0));
                frame(&c.model, rect(right - mw, by + 1.0, mw, 34.0));
                frame(&c.usage, rect(right - mw - 26.0, by + 2.0, 26.0, 32.0));
            } else {
                frame(&c.more, rect(right - 32.0, by, 32.0, 36.0));
                hide(&c.permission, right < 86.0 + pw);
                if inner >= 340.0 && right >= 112.0 {
                    hide(&c.usage, false);
                    frame(&c.usage, rect(right - 60.0, by + 2.0, 26.0, 32.0));
                }
            }
        }
        let _: () =
            send![&*self.editor, setFrameSize: NSSize::new((inner - 32.0).max(0.0), eh.max(34.0))];
    }
    fn apply(&self, model: &Value) {
        if !model.is_object() {
            return;
        }
        let key = value_string(model, "key");
        let (new_key, revision, queue_changed) = {
            let s = self.state.borrow();
            (
                s.model.is_null() || value_string(&s.model, "key") != key,
                s.model.get("draftRevision") != model.get("draftRevision"),
                s.queue != array(model, "queue"),
            )
        };
        {
            let mut s = self.state.borrow_mut();
            s.model = model.clone();
            if new_key || revision {
                s.attachments = strings(model, "attachments");
                s.history_index = -1;
                s.history_draft.clear();
                s.editing = -1;
                s.saved = None;
                s.suggestions.clear();
                s.suggestion_range = None;
                s.changing = true;
            }
            if queue_changed || new_key || revision {
                s.queue = array(model, "queue");
            }
        }
        if new_key || revision {
            set_text(&self.editor, &value_string(model, "draft"));
            self.set_selection_end();
            self.state.borrow_mut().changing = false;
            self.rebuild_chips();
            self.rebuild_suggestions();
        }
        if queue_changed || new_key || revision {
            self.rebuild_queue();
        }
        let selected = self.selected_model();
        let model_id = value_string(model, "model");
        let title = value_string(&selected, "displayName");
        let title = if title.is_empty() {
            model_name(&model_id)
        } else {
            model_name(&title)
        };
        let effort = value_string(model, "effort");
        let effort = if effort.is_empty() {
            value_string(&selected, "defaultReasoningEffort")
        } else {
            effort
        };
        let _: () = send![&*self.controls.model, setTitle: &*ns(&format!("{}  {}", if title.is_empty() { "Model" } else { &title }, effort_name(&effort)))];
        tooltip(&self.controls.model, "Model and reasoning effort");
        let permission = value_string(model, "permission");
        let choice = array(&model["permissionMenu"], "choices")
            .into_iter()
            .find(|v| value_string(v, "id") == permission);
        let title = choice
            .as_ref()
            .map(|v| value_string(v, "title"))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "Permissions".into());
        let _: () = send![&*self.controls.permission, setTitle: &*ns(&title)];
        if let Some(choice) = choice {
            tooltip(&self.controls.permission, &value_string(&choice, "detail"));
        }
        let label = format!(
            "Message {}",
            model
                .get("harnessName")
                .and_then(Value::as_str)
                .unwrap_or("agent")
        );
        tooltip(&self.editor, &label);
        let _: () = send![&*self.editor, setEditable: !truth(model, "disabled")];
        self.notify_layout();
    }
    fn selected_model(&self) -> Value {
        let s = self.state.borrow();
        let id = value_string(&s.model, "model");
        array(&s.model, "models")
            .into_iter()
            .find(|m| value_string(m, "model") == id || value_string(m, "id") == id)
            .unwrap_or(Value::Null)
    }
    fn supports_fast(&self) -> bool {
        let m = self.selected_model();
        strings(&m, "additionalSpeedTiers")
            .iter()
            .any(|s| s == "fast")
            || array(&m, "serviceTiers")
                .iter()
                .any(|t| value_string(t, "id") == "fast")
    }
    fn emit_draft(&self) {
        let paths = self.state.borrow().attachments.clone();
        self.emit(json!({"action":"draft", "text":self.draft(), "attachments":paths}));
    }
    fn changed(&self) {
        if self.state.borrow().changing {
            return;
        }
        self.state.borrow_mut().history_index = -1;
        self.update_suggestions();
        self.notify_layout();
        if self.state.borrow().editing < 0 {
            self.emit_draft();
        }
    }
    fn set_selection_end(&self) {
        let s: Option<Retained<NSString>> = send![&*self.editor, string];
        let len = s.map_or(0, |s| s.length());
        let _: () = send![&*self.editor, setSelectedRange: NSRange::new(len, 0)];
    }
    fn replace_editor(&self, text: &str, paths: Vec<String>) {
        self.state.borrow_mut().changing = true;
        set_text(&self.editor, text);
        self.set_selection_end();
        self.state.borrow_mut().attachments = paths;
        self.state.borrow_mut().changing = false;
        self.rebuild_chips();
        self.update_suggestions();
        self.notify_layout();
    }
    fn change_options(&self, changes: Value) {
        let mut model = self.state.borrow().model.clone();
        if !model.is_object() {
            model = json!({});
        }
        if let Value::Object(changes) = changes {
            for (key, value) in changes {
                model[key] = value;
            }
        }
        self.apply(&model);
        self.emit(json!({"action":"options", "model":value_string(&model,"model"), "effort":value_string(&model,"effort"),
            "permission":value_string(&model,"permission"), "plan":truth(&model,"plan"), "fast":truth(&model,"fast")}));
    }
}

fn clear_children(view: &AnyObject) {
    let children: Object = send![view, subviews];
    let copy: Object = send![&*children, copy];
    let count: usize = send![&*copy, count];
    for i in 0..count {
        let child: Object = send![&*copy, objectAtIndex: i];
        let _: () = send![&*child, removeFromSuperview];
    }
}
fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(path)
        .to_owned()
}

impl Core {
    fn rebuild_chips(&self) {
        let paths = self.state.borrow().attachments.clone();
        let width: f64 = paths
            .iter()
            .map(|path| attachments::item_width(path) + 6.0)
            .sum();
        frame(
            &self.controls.collection,
            rect(0.0, 0.0, width.max(1.0), 44.0),
        );
        let _: () = send![&*self.controls.collection, reloadData];
    }

    fn attachment_view(&self, index: usize, path: &str) -> Object {
        let name = file_name(path);
        let width = attachments::item_width(path);
        let panel = ComposerSurface::new(MainThreadMarker::new().expect("main thread"), 10.0);
        frame(&panel, rect(0.0, 0.0, width, 40.0));
        let preview = button(
            &self.root,
            &name,
            None,
            &format!("Preview {path}"),
            1000 + index as isize,
        );
        let _: () = send![&*preview, setImagePosition: 2_isize];
        let workspace: Object = send![class!(NSWorkspace), sharedWorkspace];
        let icon: Option<Object> = send![&*workspace, iconForFile: &*ns(path)];
        if let Some(icon) = icon {
            let _: () = send![&*preview, setImage: &*icon];
        }
        frame(&preview, rect(3.0, 3.0, width - 27.0, 34.0));
        let remove = button(
            &self.root,
            "",
            Some("xmark"),
            &format!("Remove attachment {path}"),
            100 + index as isize,
        );
        let _: () = send![&*remove, setEnabled: !truth(&self.state.borrow().model, "disabled")];
        frame(&remove, rect(width - 26.0, 8.0, 24.0, 24.0));
        add(&panel, &preview);
        add(&panel, &remove);
        // SAFETY: Transfer the retained NSView subclass as an Objective-C object.
        unsafe { Retained::from_raw(Retained::into_raw(panel).cast()).expect("retained view") }
    }
    fn rebuild_queue(&self) {
        let (queue, width, disabled) = {
            let s = self.state.borrow();
            (s.queue.clone(), s.width, truth(&s.model, "disabled"))
        };
        let doc = flipped_document();
        for (i, entry) in queue.iter().enumerate() {
            let row = ComposerSurface::new(MainThreadMarker::new().expect("main thread"), 10.0);
            frame(&row, rect(0.0, i as f64 * 36.0 + 3.0, width, 34.0));
            let mut title = value_string(entry, "text");
            if title.is_empty() && !array(entry, "attachments").is_empty() {
                title = "Attachment".into();
            }
            let label = label(&title);
            frame(&label, rect(10.0, 7.0, width - 136.0, 20.0));
            tooltip(&label, &title);
            add(&row, &label);
            for (op, (symbol, tip)) in [
                ("pencil", "Edit queued message"),
                ("chevron.up", "Move queued message up"),
                ("chevron.down", "Move queued message down"),
                ("xmark", "Remove queued message"),
            ]
            .iter()
            .enumerate()
            {
                let b = button(
                    &self.root,
                    "",
                    Some(symbol),
                    tip,
                    2000 + (i * 4 + op) as isize,
                );
                let enabled =
                    !disabled && !(op == 1 && i == 0) && !(op == 2 && i + 1 == queue.len());
                let _: () = send![&*b, setEnabled: enabled];
                frame(
                    &b,
                    rect((width - 124.0).max(0.0) + op as f64 * 29.0, 3.0, 27.0, 28.0),
                );
                add(&row, &b);
            }
            add(&doc, &row);
        }
        frame(&doc, rect(0.0, 0.0, width, queue.len() as f64 * 36.0 + 6.0));
        document(&self.controls.queue, &doc);
    }
    fn rebuild_suggestions(&self) {
        clear_children(&self.controls.suggestions);
        let (suggestions, width, selected) = {
            let s = self.state.borrow();
            (s.suggestions.clone(), s.width, s.selected_suggestion)
        };
        for (i, item) in suggestions.iter().take(5).enumerate() {
            let title = if item.detail.is_empty() {
                item.title.clone()
            } else {
                format!("{}   ·   {}", item.title, item.detail)
            };
            let b = button(&self.root, &title, None, &title, 3000 + i as isize);
            let _: () = send![&*b, setAlignment: 0_isize];
            let _: () = send![&*b, setState: (i == selected) as isize];
            if i == selected {
                let _: () = send![&*b, setBezelStyle: 1_isize];
            }
            let symbol = match item.kind {
                "file" => "doc",
                "skill" => "sparkles",
                _ => "command",
            };
            let image: Option<Object> = send![class!(NSImage), imageWithSystemSymbolName: &*ns(symbol), accessibilityDescription: None::<&NSString>];
            if let Some(image) = image {
                let _: () = send![&*b, setImage: &*image];
                let _: () = send![&*b, setImagePosition: 2_isize];
            }
            frame(&b, rect(5.0, 5.0 + i as f64 * 30.0, width - 10.0, 28.0));
            add(&self.controls.suggestions, &b);
        }
    }
    fn update_suggestions(&self) {
        if self.state.borrow().changing || truth(&self.state.borrow().model, "disabled") {
            return;
        }
        let text = self.draft();
        let selection: NSRange = send![&*self.editor, selectedRange];
        let utf16: Vec<u16> = text.encode_utf16().collect();
        if selection.length != 0 || selection.location > utf16.len() {
            self.set_suggestions(Vec::new(), None, String::new());
            return;
        }
        let end = selection.location;
        let mut start = end;
        while start > 0 && !char::from_u32(utf16[start - 1] as u32).is_some_and(char::is_whitespace)
        {
            start -= 1;
        }
        let token = String::from_utf16_lossy(&utf16[start..end]);
        let Some(marker) = token.chars().next() else {
            self.set_suggestions(Vec::new(), None, String::new());
            return;
        };
        let query = token[marker.len_utf8()..].to_lowercase();
        let mut results = Vec::new();
        if marker == '@' {
            let root = value_string(&self.state.borrow().model, "cwd");
            self.load_files(&root);
            if let Some((_, _, files)) = &self.state.borrow().file_cache {
                for (title, path, dir) in files {
                    if title.to_lowercase().contains(&query) {
                        results.push(Suggestion {
                            title: title.clone(),
                            detail: if *dir { "Folder" } else { "File" }.into(),
                            kind: "file",
                            path: Some(path.clone()),
                        });
                        if results.len() == 5 {
                            break;
                        }
                    }
                }
            }
        } else if marker == '$' {
            for skill in array(&self.state.borrow().model, "skills") {
                if skill.get("enabled").and_then(Value::as_bool) == Some(false) {
                    continue;
                }
                let name = value_string(&skill, "name");
                if name.is_empty() || !name.to_lowercase().contains(&query) {
                    continue;
                }
                let short = value_string(&skill, "shortDescription");
                let detail = if short.is_empty() {
                    value_string(&skill, "description")
                } else {
                    short
                };
                results.push(Suggestion {
                    title: name,
                    detail,
                    kind: "skill",
                    path: None,
                });
                if results.len() == 5 {
                    break;
                }
            }
        } else if marker == '/' && start == 0 {
            for (title, detail) in [
                ("/new", "New conversation"),
                ("/history", "Conversation history"),
                ("/directory", "Choose working directory"),
                ("/model", "Choose model"),
                ("/effort", "Choose reasoning effort"),
                ("/permission", "Choose permission mode"),
                ("/plan", "Toggle plan mode"),
                ("/fast", "Toggle fast mode"),
                ("/clear", "Clear draft"),
                ("/stop", "Stop current turn"),
            ] {
                if title.contains(&token.to_lowercase()) {
                    results.push(Suggestion {
                        title: title.into(),
                        detail: detail.into(),
                        kind: "command",
                        path: None,
                    });
                    if results.len() == 5 {
                        break;
                    }
                }
            }
        }
        self.set_suggestions(results, Some((start, end - start)), token);
    }
    fn set_suggestions(
        &self,
        items: Vec<Suggestion>,
        range: Option<(usize, usize)>,
        prefix: String,
    ) {
        let same = {
            let s = self.state.borrow();
            s.suggestion_range == range
                && s.suggestion_prefix == prefix
                && s.suggestions.len() == items.len()
                && s.suggestions
                    .iter()
                    .zip(&items)
                    .all(|(a, b)| a.title == b.title && a.kind == b.kind && a.detail == b.detail)
        };
        if same {
            return;
        }
        {
            let mut s = self.state.borrow_mut();
            s.suggestions = items;
            s.suggestion_range = range;
            s.suggestion_prefix = prefix;
            s.selected_suggestion = 0;
        }
        self.rebuild_suggestions();
        self.notify_layout();
    }
    fn load_files(&self, root: &str) {
        if root.is_empty() {
            return;
        }
        let fresh = self
            .state
            .borrow()
            .file_cache
            .as_ref()
            .is_some_and(|(path, time, _)| path == root && time.elapsed().as_secs() < 15);
        if fresh {
            return;
        }
        let mut files = Vec::new();
        let mut todo = vec![(PathBuf::from(root), 0_u8)];
        let mut seen = 0;
        while let Some((dir, depth)) = todo.pop() {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                seen += 1;
                if seen > 3000 {
                    break;
                }
                let path = entry.path();
                if entry.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                let is_dir = entry.file_type().is_ok_and(|f| f.is_dir());
                let title = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .into_owned();
                files.push((title, path.to_string_lossy().into_owned(), is_dir));
                if is_dir && depth < 2 {
                    todo.push((path, depth + 1));
                }
            }
            if seen > 3000 {
                break;
            }
        }
        self.state.borrow_mut().file_cache = Some((root.into(), std::time::Instant::now(), files));
    }
    fn select_suggestion(&self, index: usize) {
        let (item, range) = {
            let s = self.state.borrow();
            (s.suggestions.get(index).cloned(), s.suggestion_range)
        };
        let (Some(item), Some((start, len))) = (item, range) else {
            return;
        };
        if item.kind == "command" {
            let paths = self.state.borrow().attachments.clone();
            self.replace_editor("", paths);
            self.emit_draft();
            self.run_command(&item.title);
            return;
        }
        let insertion = format!(
            "{}{} ",
            if item.kind == "file" { "@" } else { "$" },
            item.title
        );
        let _: () = send![&*self.editor, insertText: &*ns(&insertion), replacementRange: NSRange::new(start, len)];
        if let Some(path) = item.path {
            self.add_paths(vec![path]);
        }
        self.focus_editor();
    }
    fn run_command(&self, command: &str) {
        match command {
            "/new" => self.emit(json!({"action":"new"})),
            "/history" => self.emit(json!({"action":"history"})),
            "/clear" => {
                self.replace_editor("", Vec::new());
                self.emit_draft();
            }
            "/directory" => self.emit(json!({"action":"directory"})),
            "/model" => self.model_menu(),
            "/effort" => self.effort_menu(),
            "/permission" => self.permission_menu(),
            "/plan" => {
                let plan = !truth(&self.state.borrow().model, "plan");
                self.change_options(json!({"plan":plan}));
            }
            "/fast" if self.supports_fast() => {
                let fast = !truth(&self.state.borrow().model, "fast");
                self.change_options(json!({"fast":fast}));
            }
            "/stop" if truth(&self.state.borrow().model, "running") => {
                self.emit(json!({"action":"stop"}))
            }
            _ => {}
        }
    }
}

impl Core {
    fn handle_key(&self, event: &NSEvent) -> bool {
        let marked: bool = send![&*self.editor, hasMarkedText];
        if marked || truth(&self.state.borrow().model, "disabled") {
            return false;
        }
        let key: u16 = send![event, keyCode];
        let flags: usize = send![event, modifierFlags];
        let shift = flags & (1 << 17) != 0;
        let control = flags & (1 << 18) != 0;
        let option = flags & (1 << 19) != 0;
        let command = flags & (1 << 20) != 0;
        if command && !control && !option {
            let letter: Option<Retained<NSString>> = send![event, charactersIgnoringModifiers];
            let letter = letter.map(|s| s.to_string().to_lowercase());
            match (letter.as_deref(), shift) {
                (Some("a"), false) => {
                    let _: () = send![&*self.editor, selectAll: None::<&AnyObject>];
                    return true;
                }
                (Some("c"), false) => {
                    let _: () = send![&*self.editor, copy: None::<&AnyObject>];
                    return true;
                }
                (Some("x"), false) => {
                    let _: () = send![&*self.editor, cut: None::<&AnyObject>];
                    return true;
                }
                (Some("v"), false) => {
                    let _: () = send![&*self.editor, paste: None::<&AnyObject>];
                    return true;
                }
                (Some("z"), _) => {
                    let undo: Option<Object> = send![&*self.editor, undoManager];
                    if let Some(undo) = undo {
                        if shift {
                            let _: () = send![&*undo, redo];
                        } else {
                            let _: () = send![&*undo, undo];
                        }
                    }
                    return true;
                }
                _ => {}
            }
        }
        let (has_suggestions, selected, prefix, items) = {
            let s = self.state.borrow();
            (
                !s.suggestions.is_empty(),
                s.selected_suggestion,
                s.suggestion_prefix.clone(),
                s.suggestions.clone(),
            )
        };
        if (key == 36 || key == 76) && !shift {
            if has_suggestions
                && (!prefix.starts_with('/')
                    || items.get(selected).is_some_and(|s| s.title == prefix))
            {
                self.select_suggestion(selected);
            } else {
                let mut steer = control || command;
                if truth(&self.state.borrow().model, "running") {
                    let defaults: Object = send![class!(NSUserDefaults), standardUserDefaults];
                    let invert: bool = send![&*defaults, boolForKey: &*ns("RoamSteerOnReturn")];
                    if invert {
                        steer = !steer;
                    }
                }
                self.send(steer);
            }
            return true;
        }
        if has_suggestions && (key == 125 || key == 126) && !option {
            let count = items.len();
            let next = if key == 125 {
                (selected + 1) % count
            } else {
                (selected + count - 1) % count
            };
            self.state.borrow_mut().selected_suggestion = next;
            self.rebuild_suggestions();
            return true;
        }
        if has_suggestions && key == 48 {
            self.select_suggestion(selected);
            return true;
        }
        if has_suggestions && key == 53 {
            self.set_suggestions(Vec::new(), None, String::new());
            return true;
        }
        let selection: NSRange = send![&*self.editor, selectedRange];
        let draft = self.draft();
        let history_index = self.state.borrow().history_index;
        if (key == 125 || key == 126)
            && (option
                || (selection.length == 0
                    && !draft.contains('\n')
                    && ((key == 126 && selection.location == 0) || history_index >= 0)))
        {
            let key_name = self.key();
            let history = self
                .state
                .borrow()
                .history
                .get(&key_name)
                .cloned()
                .unwrap_or_default();
            if history.is_empty() {
                return false;
            }
            let value = {
                let mut s = self.state.borrow_mut();
                if s.history_index < 0 {
                    s.history_draft = draft;
                }
                let next = s.history_index + if key == 126 { 1 } else { -1 };
                if next >= history.len() as isize {
                    return true;
                }
                s.history_index = next.max(-1);
                if s.history_index < 0 {
                    s.history_draft.clone()
                } else {
                    history[s.history_index as usize].clone()
                }
            };
            self.state.borrow_mut().changing = true;
            set_text(&self.editor, &value);
            self.set_selection_end();
            self.state.borrow_mut().changing = false;
            self.update_suggestions();
            self.notify_layout();
            if self.state.borrow().editing < 0 {
                self.emit_draft();
            }
            return true;
        }
        false
    }
    fn send(&self, steer: bool) {
        let (disabled, running, editing, paths) = {
            let s = self.state.borrow();
            (
                truth(&s.model, "disabled"),
                truth(&s.model, "running"),
                s.editing,
                s.attachments.clone(),
            )
        };
        let text = self.draft();
        if disabled || (text.trim().is_empty() && paths.is_empty()) {
            return;
        }
        let unreadable: Vec<_> = paths
            .iter()
            .filter(|p| !Path::new(p).is_absolute() || std::fs::File::open(p).is_err())
            .cloned()
            .collect();
        if !unreadable.is_empty() {
            self.alert("Attachment unavailable", &format!("These attachments cannot be read. Remove or replace them before sending.\n\n{}", unreadable.join("\n")));
            return;
        }
        if editing >= 0 {
            let queue = {
                let mut s = self.state.borrow_mut();
                if let Some(entry) = s.queue.get_mut(editing as usize) {
                    *entry = json!({"text":text, "attachments":paths});
                }
                s.queue.clone()
            };
            self.emit(json!({"action":"queue","queue":queue}));
            self.cancel_edit();
            return;
        }
        let key = self.key();
        {
            let mut s = self.state.borrow_mut();
            let history = s.history.entry(key.clone()).or_default();
            if !text.is_empty() && history.first() != Some(&text) {
                history.insert(0, text.clone());
            }
            history.truncate(100);
            s.history_index = -1;
            s.history_draft.clear();
        }
        self.replace_editor("", Vec::new());
        self.emit(json!({"action":if steer && running { "steer" } else { "send" }, "text":text, "attachments":paths}));
        if self.key() == key {
            self.emit_draft();
        }
        self.focus_editor();
    }
    fn queue_action(&self, index: usize, op: usize) {
        if truth(&self.state.borrow().model, "disabled") || index >= self.state.borrow().queue.len()
        {
            return;
        }
        if op == 0 {
            if self.state.borrow().editing >= 0 {
                self.cancel_edit();
            }
            let draft = self.draft();
            let (entry, paths) = {
                let mut s = self.state.borrow_mut();
                let paths = s.attachments.clone();
                s.saved = Some((draft, paths.clone()));
                s.editing = index as isize;
                (s.queue[index].clone(), paths)
            };
            drop(paths);
            self.replace_editor(
                &value_string(&entry, "text"),
                strings(&entry, "attachments"),
            );
            self.focus_editor();
            return;
        }
        if op == 3 && self.state.borrow().editing == index as isize {
            self.cancel_edit();
        }
        let queue = {
            let mut s = self.state.borrow_mut();
            match op {
                1 | 2 => {
                    let other = if op == 1 {
                        index.checked_sub(1)
                    } else {
                        index.checked_add(1)
                    };
                    let Some(other) = other.filter(|i| *i < s.queue.len()) else {
                        return;
                    };
                    s.queue.swap(index, other);
                    if s.editing == index as isize {
                        s.editing = other as isize;
                    } else if s.editing == other as isize {
                        s.editing = index as isize;
                    }
                }
                3 => {
                    if s.editing > index as isize {
                        s.editing -= 1;
                    }
                    s.queue.remove(index);
                }
                _ => return,
            }
            s.queue.clone()
        };
        self.rebuild_queue();
        self.notify_layout();
        self.emit(json!({"action":"queue","queue":queue}));
    }
    fn cancel_edit(&self) {
        let saved = {
            let mut s = self.state.borrow_mut();
            if s.editing < 0 {
                return;
            }
            s.editing = -1;
            s.saved.take().unwrap_or_default()
        };
        self.replace_editor(&saved.0, saved.1);
        self.focus_editor();
    }
    fn add_paths(&self, paths: Vec<String>) {
        if truth(&self.state.borrow().model, "disabled") {
            return;
        }
        let changed = {
            let mut s = self.state.borrow_mut();
            let mut changed = false;
            for path in paths {
                if Path::new(&path).is_absolute() && !s.attachments.contains(&path) {
                    s.attachments.push(path);
                    changed = true;
                }
            }
            changed
        };
        if !changed {
            return;
        }
        self.rebuild_chips();
        self.notify_layout();
        if self.state.borrow().editing < 0 {
            self.emit_draft();
        }
    }
    fn action(&self, tag: isize, sender: &AnyObject) {
        match tag {
            1 => self.attach_menu(),
            2 => self.effort_menu(),
            3 => self.permission_menu(),
            4 => self.options_menu(),
            5 => self.dictate(),
            6 => self.send(false),
            7 => self.emit(json!({"action":"stop"})),
            8 => self.cancel_edit(),
            9 => self.usage_menu(),
            100..=999 => {
                let index = (tag - 100) as usize;
                {
                    let mut s = self.state.borrow_mut();
                    if truth(&s.model, "disabled") || index >= s.attachments.len() {
                        return;
                    }
                    s.attachments.remove(index);
                }
                self.rebuild_chips();
                self.notify_layout();
                if self.state.borrow().editing < 0 {
                    self.emit_draft();
                }
            }
            1000..=1999 => self.preview_attachment((tag - 1000) as usize, sender),
            2000..=2999 => {
                let n = (tag - 2000) as usize;
                self.queue_action(n / 4, n % 4);
            }
            3000..=3999 => self.select_suggestion((tag - 3000) as usize),
            10000.. => {
                let cmd = self.state.borrow().commands.get(&tag).cloned();
                if let Some(cmd) = cmd {
                    self.command(cmd, sender);
                }
            }
            _ => {}
        }
    }
    fn alert(&self, title: &str, message: &str) {
        let alert = object(c"NSAlert");
        let _: () = send![&*alert, setMessageText: &*ns(title)];
        let _: () = send![&*alert, setInformativeText: &*ns(message)];
        let _: isize = send![&*alert, runModal];
    }
}

impl Core {
    fn command_tag(&self, command: Command) -> isize {
        let mut s = self.state.borrow_mut();
        let tag = s.next_command;
        s.next_command += 1;
        s.commands.insert(tag, command);
        tag
    }
    fn command(&self, command: Command, sender: &AnyObject) {
        match command {
            Command::Options(changes) => self.change_options(changes),
            Command::Run(command) => match command.as_str() {
                "models" => self.model_menu(),
                "effort" => self.effort_panel(),
                "permission" => self.permission_menu(),
                "options" => self.options_menu(),
                "usage" => self.usage_menu(),
                "directory" => self.emit(json!({"action":"directory"})),
                _ => self.run_command(&command),
            },
            Command::ChooseFiles => self.choose_files(),
            Command::Capture => self.capture_screen(),
            Command::Paste => {
                self.paste_general();
            }
            Command::Open(path) => {
                self.close_popover();
                let workspace: Object = send![class!(NSWorkspace), sharedWorkspace];
                let url: Object = send![class!(NSURL), fileURLWithPath: &*ns(&path)];
                let _: bool = send![&*workspace, openURL: &*url];
            }
            Command::Dictate => self.dictate(),
            Command::ToggleSteer => {
                let defaults: Object = send![class!(NSUserDefaults), standardUserDefaults];
                let previous: bool = send![&*defaults, boolForKey: &*ns("RoamSteerOnReturn")];
                let _: () =
                    send![&*defaults, setBool: !previous, forKey: &*ns("RoamSteerOnReturn")];
            }
            Command::Link(url) => self.emit(json!({"action":"link", "url":url})),
            Command::Model(id) => {
                let models = array(&self.state.borrow().model, "models");
                let Some(entry) = models.into_iter().find(|m| {
                    !truth(m, "hidden")
                        && (value_string(m, "model") == id || value_string(m, "id") == id)
                }) else {
                    return;
                };
                let current = value_string(&self.state.borrow().model, "effort");
                let supported = array(&entry, "supportedReasoningEfforts")
                    .iter()
                    .any(|e| value_string(e, "reasoningEffort") == current);
                let effort = if supported {
                    current
                } else {
                    value_string(&entry, "defaultReasoningEffort")
                };
                let fast = strings(&entry, "additionalSpeedTiers")
                    .iter()
                    .any(|s| s == "fast")
                    || array(&entry, "serviceTiers")
                        .iter()
                        .any(|s| value_string(s, "id") == "fast");
                let mut changes = json!({"model":id,"effort":effort});
                if !fast {
                    changes["fast"] = json!(false);
                }
                self.change_options(changes);
                self.effort_panel();
            }
            Command::Effort(effort) => {
                self.change_options(json!({"effort":effort}));
                self.effort_panel();
            }
            Command::Slider(levels) => {
                let index: isize = send![sender, integerValue];
                if let Some(level) = usize::try_from(index).ok().and_then(|i| levels.get(i)) {
                    self.change_options(json!({"effort":level}));
                    self.effort_panel();
                }
            }
            Command::Permission(id) => self.change_options(json!({"permission":id})),
        }
    }
    fn menu_item(
        &self,
        menu: &AnyObject,
        title: &str,
        checked: bool,
        enabled: bool,
        command: Option<Command>,
        detail: &str,
    ) {
        let item: Object = send![send_alloc_menu_item(), initWithTitle: &*ns(title), action: sel!(composerAction:), keyEquivalent: &*ns("")];
        let _: () = send![&*item, setTarget: &*self.root];
        if let Some(command) = command {
            let _: () = send![&*item, setTag: self.command_tag(command)];
        }
        let _: () = send![&*item, setState: if checked { 1_isize } else { 0_isize }];
        let _: () = send![&*item, setEnabled: enabled];
        if !detail.is_empty() {
            let responds: bool = send![&*item, respondsToSelector: sel!(setSubtitle:)];
            if responds {
                let _: () = send![&*item, setSubtitle: &*ns(detail)];
            }
            let _: () = send![&*item, setToolTip: &*ns(detail)];
        }
        let _: () = send![menu, addItem: &*item];
    }
    fn menu(&self, title: &str) -> Object {
        self.state.borrow_mut().commands.clear();
        let allocated: Allocated<AnyObject> = send![class!(NSMenu), alloc];
        let menu: Object = send![allocated, initWithTitle: &*ns(title)];
        let _: () = send![&*menu, setAutoenablesItems: false];
        menu
    }
    fn menu_separator(&self, menu: &AnyObject) {
        let item: Object = send![class!(NSMenuItem), separatorItem];
        let _: () = send![menu, addItem: &*item];
    }
    fn show_menu(&self, menu: &AnyObject, anchor: &AnyObject) {
        self.close_popover();
        let bounds: NSRect = send![anchor, bounds];
        let _: bool = send![menu, popUpMenuPositioningItem: None::<&AnyObject>, atLocation: bounds.origin, inView: anchor];
    }
    fn permission_choices(&self) -> Object {
        let model = self.state.borrow().model.clone();
        let spec = &model["permissionMenu"];
        let menu = self.menu(&value_string(spec, "title"));
        let help = value_string(spec, "help");
        if help.starts_with("https://") {
            self.menu_item(
                &menu,
                "Learn more",
                false,
                true,
                Some(Command::Link(help)),
                "",
            );
            self.menu_separator(&menu);
        }
        for choice in array(spec, "choices") {
            if truth(&choice, "separate") {
                self.menu_separator(&menu);
            }
            let id = value_string(&choice, "id");
            let title = value_string(&choice, "title");
            let title = if truth(&choice, "warning") {
                format!("⚠ {title} · {}", value_string(&choice, "warningTitle"))
            } else {
                title
            };
            self.menu_item(
                &menu,
                &title,
                id == value_string(&model, "permission"),
                true,
                Some(Command::Permission(id)),
                &value_string(&choice, "detail"),
            );
        }
        let footer = value_string(spec, "footer");
        if !footer.is_empty() {
            self.menu_separator(&menu);
            self.menu_item(&menu, &footer, false, false, None, "");
        }
        menu
    }
    fn permission_menu(&self) {
        let menu = self.permission_choices();
        self.show_menu(&menu, &self.controls.permission);
    }
    fn options_choices(&self) -> Object {
        let model = self.state.borrow().model.clone();
        let menu = self.menu("Composer options");
        let voice_hidden: bool = send![&*self.controls.voice, isHidden];
        if voice_hidden {
            self.menu_item(
                &menu,
                "Start dictation",
                false,
                true,
                Some(Command::Dictate),
                "",
            );
        }
        self.menu_item(
            &menu,
            "Model…",
            false,
            true,
            Some(Command::Run("models".into())),
            "",
        );
        self.menu_item(
            &menu,
            "Reasoning effort…",
            false,
            true,
            Some(Command::Run("effort".into())),
            "",
        );
        self.menu_item(
            &menu,
            "Permission mode…",
            false,
            true,
            Some(Command::Run("permission".into())),
            "",
        );
        self.menu_separator(&menu);
        let plan = truth(&model, "plan");
        self.menu_item(
            &menu,
            "Plan mode",
            plan,
            true,
            Some(Command::Options(json!({"plan":!plan}))),
            "",
        );
        let fast = truth(&model, "fast");
        self.menu_item(
            &menu,
            "Fast mode",
            fast,
            self.supports_fast(),
            Some(Command::Options(json!({"fast":!fast}))),
            "",
        );
        let defaults: Object = send![class!(NSUserDefaults), standardUserDefaults];
        let steer: bool = send![&*defaults, boolForKey: &*ns("RoamSteerOnReturn")];
        self.menu_item(
            &menu,
            "Return steers during a turn",
            steer,
            true,
            Some(Command::ToggleSteer),
            "",
        );
        self.menu_separator(&menu);
        self.menu_item(
            &menu,
            "Usage and limits…",
            false,
            true,
            Some(Command::Run("usage".into())),
            "",
        );
        self.menu_item(
            &menu,
            "Choose working directory…",
            false,
            true,
            Some(Command::Run("directory".into())),
            "",
        );
        menu
    }
    fn options_menu(&self) {
        let menu = self.options_choices();
        self.show_menu(&menu, &self.controls.more);
    }
    fn attach_choices(&self) -> Object {
        let menu = self.menu("Attach context");
        self.menu_item(
            &menu,
            "Working directory…",
            false,
            true,
            Some(Command::Run("directory".into())),
            "",
        );
        self.menu_item(
            &menu,
            "Composer settings…",
            false,
            true,
            Some(Command::Run("options".into())),
            "",
        );
        self.menu_separator(&menu);
        self.menu_item(
            &menu,
            "Files or folders…",
            false,
            true,
            Some(Command::ChooseFiles),
            "",
        );
        self.menu_item(
            &menu,
            "Take screenshot…",
            false,
            true,
            Some(Command::Capture),
            "",
        );
        let board: Object = send![class!(NSPasteboard), generalPasteboard];
        let can_image: bool = send![class!(NSImage), canInitWithPasteboard: &*board];
        self.menu_item(
            &menu,
            "Paste image",
            false,
            can_image,
            Some(Command::Paste),
            "",
        );
        menu
    }
    fn attach_menu(&self) {
        let menu = self.attach_choices();
        self.show_menu(&menu, &self.controls.attach);
    }
    fn model_choices(&self) -> Object {
        let state = self.state.borrow().model.clone();
        let menu = self.menu("Model");
        self.menu_item(
            &menu,
            "Reasoning effort…",
            false,
            true,
            Some(Command::Run("effort".into())),
            "",
        );
        self.menu_separator(&menu);
        for entry in array(&state, "models") {
            if truth(&entry, "hidden") {
                continue;
            }
            let mut id = value_string(&entry, "model");
            if id.is_empty() {
                id = value_string(&entry, "id");
            }
            if id.is_empty() {
                continue;
            }
            let name = value_string(&entry, "displayName");
            let title = model_name(if name.is_empty() { &id } else { &name });
            let selected = value_string(&state, "model") == id
                || value_string(&state, "model") == value_string(&entry, "id");
            self.menu_item(
                &menu,
                &title,
                selected,
                true,
                Some(Command::Model(id)),
                &value_string(&entry, "description"),
            );
        }
        menu
    }
    fn update_button_menu(&self, destination: &AnyObject) {
        let tag = [
            &self.controls.attach,
            &self.controls.model,
            &self.controls.permission,
            &self.controls.more,
        ]
        .iter()
        .position(|button| {
            let menu: Option<Object> = send![&***button, menu];
            menu.is_some_and(|menu| {
                std::ptr::eq(&*menu as *const AnyObject, destination as *const AnyObject)
            })
        })
        .map_or(0, |index| index + 1);
        if tag == 0 {
            return;
        }
        self.close_popover();
        let (source, button, symbol) = match tag {
            1 => (self.attach_choices(), &self.controls.attach, Some("plus")),
            2 => (self.model_choices(), &self.controls.model, None),
            3 => (self.permission_choices(), &self.controls.permission, None),
            4 => (
                self.options_choices(),
                &self.controls.more,
                Some("slider.horizontal.3"),
            ),
            _ => return,
        };
        let title: Option<Retained<NSString>> = send![&**button, title];
        let title = title.map_or_else(String::new, |s| s.to_string());
        let _: () = send![destination, removeAllItems];
        let heading: Object = send![send_alloc_menu_item(), initWithTitle: &*ns(&title), action: None::<objc2::runtime::Sel>, keyEquivalent: &*ns("")];
        if let Some(symbol) = symbol {
            let image: Option<Object> = send![class!(NSImage), imageWithSystemSymbolName: &*ns(symbol), accessibilityDescription: None::<&NSString>];
            if let Some(image) = image {
                let _: () = send![&*heading, setImage: &*image];
            }
        }
        let _: () = send![destination, addItem: &*heading];
        loop {
            let count: usize = send![&*source, numberOfItems];
            if count == 0 {
                break;
            }
            let item: Object = send![&*source, itemAtIndex: 0_isize];
            let _: () = send![&*source, removeItemAtIndex: 0_isize];
            let _: () = send![destination, addItem: &*item];
        }
    }
    fn close_popover(&self) {
        let popover = {
            let mut state = self.state.borrow_mut();
            state.effort_slider = None;
            state.popover.take()
        };
        if let Some(popover) = popover {
            let _: () = send![&*popover, close];
        }
    }
    fn show_popover(&self, content: &AnyObject, size: NSSize, anchor: &AnyObject) {
        self.close_popover();
        let controller = object(c"NSViewController");
        let _: () = send![&*controller, setView: content];
        let popover = object(c"NSPopover");
        let _: () = send![&*popover, setBehavior: 1_isize];
        let _: () = send![&*popover, setContentViewController: &*controller];
        let _: () = send![&*popover, setContentSize: size];
        let bounds: NSRect = send![anchor, bounds];
        self.state.borrow_mut().popover = Some(popover.clone());
        let _: () =
            send![&*popover, showRelativeToRect: bounds, ofView: anchor, preferredEdge: 3_usize];
    }
    fn visible_anchor<'a>(&'a self, preferred: &'a AnyObject) -> &'a AnyObject {
        let hidden: bool = send![preferred, isHidden];
        if !hidden {
            preferred
        } else {
            let more_hidden: bool = send![&*self.controls.more, isHidden];
            if more_hidden {
                &self.controls.attach
            } else {
                &self.controls.more
            }
        }
    }
    fn effort_menu(&self) {
        let shown = self.state.borrow().popover.as_ref().is_some_and(|p| {
            let visible: bool = send![&**p, isShown];
            visible
        });
        if shown {
            self.close_popover();
            return;
        }
        self.effort_panel();
    }
    fn panel_button(
        &self,
        doc: &AnyObject,
        title: &str,
        tip: &str,
        command: Command,
        frame_rect: NSRect,
    ) -> Object {
        let tag = self.command_tag(command);
        let b = button(&self.root, title, None, tip, tag);
        frame(&b, frame_rect);
        add(doc, &b);
        b
    }
    fn effort_panel(&self) {
        self.state.borrow_mut().commands.clear();
        let model = self.selected_model();
        let current = value_string(&self.state.borrow().model, "effort");
        let base = value_string(&model, "defaultReasoningEffort");
        let current = if current.is_empty() {
            base.clone()
        } else {
            current
        };
        let levels: Vec<String> = array(&model, "supportedReasoningEfforts")
            .iter()
            .map(|e| value_string(e, "reasoningEffort"))
            .filter(|s| !s.is_empty() && s != "persistent")
            .collect();
        let persistent = array(&model, "supportedReasoningEfforts")
            .iter()
            .any(|e| value_string(e, "reasoningEffort") == "persistent");
        let doc = flipped_document();
        frame(&doc, rect(0.0, 0.0, 332.0, 126.0));
        let heading = label(&effort_name(&current));
        frame(&heading, rect(45.0, 4.0, 242.0, 25.0));
        let _: () = send![&*heading, setAlignment: 1_isize];
        let _: () = send![&*heading, setFont: &*super::font(19.0, 0.23)];
        add(&doc, &heading);
        let selected = value_string(&model, "displayName");
        let selected = if selected.is_empty() {
            value_string(&self.state.borrow().model, "model")
        } else {
            selected
        };
        self.panel_button(
            &doc,
            &model_name(&selected),
            "Choose model",
            Command::Run("models".into()),
            rect(45.0, 30.0, 242.0, 24.0),
        );
        let fast = truth(&self.state.borrow().model, "fast");
        self.panel_button(
            &doc,
            if fast { "⚡" } else { "♢" },
            "Fast mode",
            Command::Options(json!({"fast":!fast})),
            rect(7.0, 15.0, 36.0, 36.0),
        );
        self.panel_button(
            &doc,
            "↺",
            "Reset reasoning effort",
            Command::Effort(base.clone()),
            rect(289.0, 15.0, 36.0, 36.0),
        );
        let mut active_slider = None;
        if !levels.is_empty() {
            let slider: Object = send![class!(NSSlider), sliderWithValue: levels.iter().position(|v| v == &current).unwrap_or(0) as f64,
                minValue: 0.0_f64, maxValue: levels.len().saturating_sub(1).max(1) as f64,
                target: &*self.root, action: sel!(composerAction:)];
            let _: () = send![&*slider, setTag: self.command_tag(Command::Slider(levels.clone()))];
            let _: () = send![&*slider, setNumberOfTickMarks: levels.len() as isize];
            let _: () = send![&*slider, setAllowsTickMarkValuesOnly: true];
            let _: () = send![&*slider, setContinuous: false];
            tooltip(&slider, "Reasoning effort");
            frame(
                &slider,
                rect(15.0, 75.0, if persistent { 253.0 } else { 302.0 }, 41.0),
            );
            add(&doc, &slider);
            active_slider = Some(slider);
        }
        if persistent {
            self.panel_button(
                &doc,
                "∞",
                "Persistent",
                Command::Effort(if current == "persistent" {
                    base
                } else {
                    "persistent".into()
                }),
                rect(279.0, 80.0, 36.0, 36.0),
            );
        }
        self.show_popover(
            &doc,
            NSSize::new(332.0, 126.0),
            self.visible_anchor(&self.controls.model),
        );
        self.state.borrow_mut().effort_slider = active_slider;
    }
    fn model_menu(&self) {
        self.state.borrow_mut().commands.clear();
        let state = self.state.borrow().model.clone();
        let models = array(&state, "models");
        let height =
            (models.iter().filter(|m| !truth(m, "hidden")).count().max(1) as f64 * 34.0).min(238.0);
        let doc = flipped_document();
        frame(&doc, rect(0.0, 0.0, 332.0, height + 50.0));
        let scroll = scroll();
        let list = flipped_document();
        let mut y = 0.0;
        for entry in models {
            if truth(&entry, "hidden") {
                continue;
            }
            let mut id = value_string(&entry, "model");
            if id.is_empty() {
                id = value_string(&entry, "id");
            }
            if id.is_empty() {
                continue;
            }
            let name = value_string(&entry, "displayName");
            let selected = value_string(&state, "model") == id
                || value_string(&state, "model") == value_string(&entry, "id");
            let title = format!(
                "{}{}",
                if selected { "✓   " } else { "     " },
                model_name(if name.is_empty() { &id } else { &name })
            );
            let row = self.panel_button(
                &list,
                &title,
                &value_string(&entry, "description"),
                Command::Model(id),
                rect(0.0, y, 316.0, 34.0),
            );
            let _: () = send![&*row, setAlignment: 0_isize];
            y += 34.0;
        }
        if y == 0.0 {
            let empty = label("No models available");
            frame(&empty, rect(10.0, 8.0, 280.0, 20.0));
            add(&list, &empty);
            y = 34.0;
        }
        frame(&list, rect(0.0, 0.0, 316.0, y));
        document(&scroll, &list);
        frame(&scroll, rect(8.0, 8.0, 316.0, height));
        let _: () = send![&*scroll, setHasVerticalScroller: true];
        add(&doc, &scroll);
        self.panel_button(
            &doc,
            "‹  Reasoning effort",
            "Back to reasoning effort",
            Command::Run("effort".into()),
            rect(8.0, height + 13.0, 316.0, 32.0),
        );
        self.show_popover(
            &doc,
            NSSize::new(332.0, height + 50.0),
            self.visible_anchor(&self.controls.model),
        );
    }
    fn usage_menu(&self) {
        self.state.borrow_mut().commands.clear();
        let model = self.state.borrow().model.clone();
        let doc = flipped_document();
        let heading = label("Usage and limits");
        let _: () = send![&*heading, setFont: &*super::font(16.0, 0.3)];
        frame(&heading, rect(16.0, 12.0, 292.0, 22.0));
        add(&doc, &heading);
        let details = &model["usageDetails"];
        let context = match (
            details["tokens"].as_f64(),
            details["contextWindow"].as_f64(),
        ) {
            (Some(used), Some(window)) if window > 0.0 => format!(
                "{used:.0} of {window:.0} tokens used ({:.1}%)",
                100.0 * used / window
            ),
            (Some(used), _) => format!("{used:.0} tokens used"),
            _ => "Token usage unavailable".into(),
        };
        let mut rows = vec![("Context".to_owned(), context)];
        for key in ["primary", "secondary"] {
            let limit = &model["limitDetails"][key];
            if let Some(used) = limit["usedPercent"].as_f64() {
                let mins = limit["windowDurationMins"].as_i64().unwrap_or(0);
                let title = if mins > 0 {
                    format!("Quota · {mins} minutes")
                } else {
                    "Quota".into()
                };
                let mut value = format!("{:.0}% remaining", (100.0 - used).clamp(0.0, 100.0));
                if let Some(reset) = limit["resetsAt"].as_f64().filter(|v| *v > 0.0) {
                    let date: Object = send![class!(NSDate), dateWithTimeIntervalSince1970: reset];
                    let formatter = object(c"NSDateFormatter");
                    let _: () = send![&*formatter, setDateStyle: 2_usize];
                    let _: () = send![&*formatter, setTimeStyle: 1_usize];
                    let formatted: Option<Retained<NSString>> =
                        send![&*formatter, stringFromDate: &*date];
                    if let Some(formatted) = formatted {
                        value.push_str(&format!(" · Resets {formatted}"));
                    }
                }
                rows.push((title, value));
            }
        }
        if rows.len() == 1 {
            rows.push(("Quota".into(), "Rate limits unavailable".into()));
        }
        let mut y = 45.0;
        for (title, value) in rows {
            let l = label(&title);
            frame(&l, rect(16.0, y, 292.0, 18.0));
            add(&doc, &l);
            let v = label(&value);
            frame(&v, rect(16.0, y + 20.0, 292.0, 18.0));
            tooltip(&v, &value);
            add(&doc, &v);
            y += 46.0;
        }
        frame(&doc, rect(0.0, 0.0, 324.0, y + 8.0));
        self.show_popover(
            &doc,
            NSSize::new(324.0, y + 8.0),
            self.visible_anchor(&self.controls.usage),
        );
    }
}

fn send_alloc_menu_item() -> Allocated<AnyObject> {
    send![class!(NSMenuItem), alloc]
}

impl Core {
    fn accepts_drag(&self, sender: &AnyObject) -> bool {
        if truth(&self.state.borrow().model, "disabled") {
            return false;
        }
        let board: Object = send![sender, draggingPasteboard];
        let accepted = self.board_has_files(&board) || {
            let yes: bool = send![class!(NSImage), canInitWithPasteboard: &*board];
            yes
        };
        if accepted {
            self.dragging(true);
        }
        accepted
    }
    fn dragging(&self, dragging: bool) {
        self.state.borrow_mut().dragging = dragging;
        let _: () = send![&*self.controls.surface, setNeedsDisplay: true];
    }
    fn perform_drag(&self, sender: &AnyObject) -> bool {
        self.dragging(false);
        let board: Object = send![sender, draggingPasteboard];
        self.take_pasteboard(&board)
    }
    fn board_urls(&self, board: &AnyObject) -> Vec<String> {
        let classes = object(c"NSMutableArray");
        let _: () = send![&*classes, addObject: class!(NSURL)];
        let urls: Option<Object> =
            send![board, readObjectsForClasses: &*classes, options: None::<&AnyObject>];
        let Some(urls) = urls else { return Vec::new() };
        let count: usize = send![&*urls, count];
        let mut paths = Vec::new();
        for i in 0..count {
            let url: Object = send![&*urls, objectAtIndex: i];
            let file: bool = send![&*url, isFileURL];
            if file {
                let path: Option<Retained<NSString>> = send![&*url, path];
                if let Some(path) = path {
                    paths.push(path.to_string());
                }
            }
        }
        paths
    }
    fn board_has_files(&self, board: &AnyObject) -> bool {
        !self.board_urls(board).is_empty()
    }
    fn paste_general(&self) -> bool {
        let board: Object = send![class!(NSPasteboard), generalPasteboard];
        self.take_pasteboard(&board)
    }
    fn take_pasteboard(&self, board: &AnyObject) -> bool {
        if truth(&self.state.borrow().model, "disabled") {
            return false;
        }
        let paths = self.board_urls(board);
        if !paths.is_empty() {
            self.add_paths(paths);
            return true;
        }
        let can_image: bool = send![class!(NSImage), canInitWithPasteboard: board];
        if !can_image {
            return false;
        }
        let allocated: Allocated<AnyObject> = send![class!(NSImage), alloc];
        let image: Option<Object> = send![allocated, initWithPasteboard: board];
        let Some(image) = image else { return false };
        let tiff: Option<Object> = send![&*image, TIFFRepresentation];
        let Some(tiff) = tiff else { return false };
        let bitmap: Option<Object> = send![class!(NSBitmapImageRep), imageRepWithData: &*tiff];
        let Some(bitmap) = bitmap else { return false };
        let properties = object(c"NSDictionary");
        let png: Option<Object> =
            send![&*bitmap, representationUsingType: 4_usize, properties: &*properties];
        let Some(png) = png else { return false };
        let Some(path) = self.new_image_path("png") else {
            return false;
        };
        let written: bool = send![&*png, writeToFile: &*ns(&path), atomically: true];
        if !written {
            return false;
        }
        self.add_paths(vec![path]);
        true
    }
    fn new_image_path(&self, extension: &str) -> Option<String> {
        let root = crate::data_dir().unwrap_or_else(|| {
            std::env::temp_dir().join(format!("roam-session-{}", std::process::id()))
        });
        let dir = root.join("Agent Attachments");
        std::fs::create_dir_all(&dir).ok()?;
        let uuid: Object = send![class!(NSUUID), UUID];
        let name: Retained<NSString> = send![&*uuid, UUIDString];
        Some(
            dir.join(format!("{name}.{extension}"))
                .to_string_lossy()
                .into_owned(),
        )
    }
    fn restore_message(&self, message: &Value) {
        let mut paths = Vec::<String>::new();
        let mut created = Vec::<String>::new();
        for entry in array(message, "attachments") {
            let kind = value_string(&entry, "type");
            if kind == "file" || kind == "localImage" {
                let path = value_string(&entry, "path");
                let path = if let Some(rest) = path.strip_prefix("~/") {
                    std::env::var_os("HOME")
                        .map(|h| PathBuf::from(h).join(rest).to_string_lossy().into_owned())
                        .unwrap_or(path)
                } else {
                    path
                };
                if Path::new(&path).is_absolute() {
                    if !paths.contains(&path) {
                        paths.push(path);
                    }
                    continue;
                }
            }
            if kind == "image" {
                let nested = &entry["image"];
                let uri = [
                    entry.get("url"),
                    nested.get("url"),
                    entry.get("data"),
                    nested.get("data"),
                    entry.get("image"),
                ]
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .find(|s| !s.is_empty())
                .unwrap_or_default();
                if let Some((header, data)) = uri
                    .split_once(',')
                    .filter(|_| uri.len() <= 16 * 1024 * 1024)
                {
                    let extension = match header.to_ascii_lowercase().as_str() {
                        "data:image/png;base64" => Some("png"),
                        "data:image/jpeg;base64" => Some("jpg"),
                        "data:image/gif;base64" => Some("gif"),
                        "data:image/webp;base64" => Some("webp"),
                        _ => None,
                    };
                    if let (Some(extension), Some(bytes)) = (extension, decode_base64(data)) {
                        let data: Object = send![class!(NSData), dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(), length: bytes.len()];
                        let bitmap: Option<Object> =
                            send![class!(NSBitmapImageRep), imageRepWithData: &*data];
                        if let Some(bitmap) = bitmap {
                            let w: isize = send![&*bitmap, pixelsWide];
                            let h: isize = send![&*bitmap, pixelsHigh];
                            if w > 0
                                && h > 0
                                && w <= 32768
                                && h <= 32768
                                && w * h <= 32_000_000
                                && let Some(path) = self.new_image_path(extension)
                                && std::fs::write(&path, bytes).is_ok()
                            {
                                created.push(path.clone());
                                paths.push(path);
                                continue;
                            }
                        }
                    }
                }
            }
            for path in created {
                let _ = std::fs::remove_file(path);
            }
            self.alert("Attachment unavailable", "This message contains an attachment that cannot be restored as a local file. Your draft was left unchanged.");
            return;
        }
        self.replace_editor(&value_string(message, "text"), paths);
        self.changed();
        self.focus_editor();
    }
    fn choose_files(&self) {
        let panel: Object = send![class!(NSOpenPanel), openPanel];
        let _: () = send![&*panel, setCanChooseFiles: true];
        let _: () = send![&*panel, setCanChooseDirectories: true];
        let _: () = send![&*panel, setAllowsMultipleSelection: true];
        let cwd = value_string(&self.state.borrow().model, "cwd");
        if !cwd.is_empty() {
            let url: Object = send![class!(NSURL), fileURLWithPath: &*ns(&cwd), isDirectory: true];
            let _: () = send![&*panel, setDirectoryURL: &*url];
        }
        let key = self.key();
        let response: isize = send![&*panel, runModal];
        if response != 1 || self.key() != key {
            return;
        }
        let urls: Object = send![&*panel, URLs];
        let count: usize = send![&*urls, count];
        let mut paths = Vec::new();
        for i in 0..count {
            let url: Object = send![&*urls, objectAtIndex: i];
            let path: Option<Retained<NSString>> = send![&*url, path];
            if let Some(path) = path {
                paths.push(path.to_string());
            }
        }
        self.add_paths(paths);
    }
    fn capture_screen(&self) {
        if self.capture.borrow().is_some() {
            return;
        }
        let Some(path) = self.new_image_path("png") else {
            return;
        };
        let Ok(child) = std::process::Command::new("/usr/sbin/screencapture")
            .args(["-i", "-x", &path])
            .spawn()
        else {
            return;
        };
        *self.capture.borrow_mut() = Some((child, path, self.key()));
        self.schedule_capture();
    }
    fn schedule_capture(&self) {
        let _: Object = send![class!(NSTimer), scheduledTimerWithTimeInterval: 0.2_f64, target: &*self.root,
            selector: sel!(captureFinished:), userInfo: None::<&AnyObject>, repeats: false];
    }
    fn capture_finished(&self, _timer: &AnyObject) {
        let complete = {
            let mut capture = self.capture.borrow_mut();
            let Some((child, _, _)) = capture.as_mut() else {
                return;
            };
            !matches!(child.try_wait(), Ok(None))
        };
        if !complete {
            self.schedule_capture();
            return;
        }
        if let Some((_, path, key)) = self.capture.borrow_mut().take()
            && Path::new(&path).exists()
        {
            if self.key() == key && !truth(&self.state.borrow().model, "disabled") {
                self.add_paths(vec![path]);
            } else {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    fn dictate(&self) {
        self.focus_editor();
        let app: Object = send![class!(NSApplication), sharedApplication];
        let sent: bool = send![&*app, sendAction: sel!(startDictation:), to: None::<&AnyObject>, from: &*self.editor];
        if !sent {
            self.alert("Start dictation", "Enable Dictation in System Settings → Keyboard, then use your configured Dictation shortcut.");
        }
    }
    fn preview_attachment(&self, index: usize, sender: &AnyObject) {
        self.state.borrow_mut().commands.clear();
        let path = self.state.borrow().attachments.get(index).cloned();
        let Some(path) = path else { return };
        let doc = flipped_document();
        frame(&doc, rect(0.0, 0.0, 320.0, 250.0));
        let image_view = object(c"NSImageView");
        let allocated: Allocated<AnyObject> = send![class!(NSImage), alloc];
        let image: Option<Object> = send![allocated, initWithContentsOfFile: &*ns(&path)];
        let image = image.or_else(|| {
            let workspace: Object = send![class!(NSWorkspace), sharedWorkspace];
            send![&*workspace, iconForFile: &*ns(&path)]
        });
        if let Some(image) = image {
            let _: () = send![&*image_view, setImage: &*image];
        }
        frame(&image_view, rect(16.0, 12.0, 288.0, 174.0));
        add(&doc, &image_view);
        let name = label(&file_name(&path));
        frame(&name, rect(16.0, 192.0, 288.0, 20.0));
        add(&doc, &name);
        let location = label(&path);
        frame(&location, rect(16.0, 214.0, 218.0, 18.0));
        add(&doc, &location);
        self.panel_button(
            &doc,
            "Open",
            "Open attachment",
            Command::Open(path),
            rect(243.0, 211.0, 60.0, 25.0),
        );
        self.show_popover(&doc, NSSize::new(320.0, 250.0), sender);
    }
}

fn decode_base64(value: &str) -> Option<Vec<u8>> {
    let mut result = Vec::with_capacity(value.len() / 4 * 3);
    let mut accumulator = 0_u32;
    let mut bits = 0_u8;
    let mut padding = false;
    for byte in value.bytes() {
        let n = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                padding = true;
                continue;
            }
            _ => return None,
        };
        if padding {
            return None;
        }
        accumulator = (accumulator << 6) | u32::from(n);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            result.push((accumulator >> bits) as u8);
        }
    }
    if bits == 6 { None } else { Some(result) }
}

impl Composer {
    pub(super) fn exercise_effort(&self) -> bool {
        let model = self.core.selected_model();
        let levels: Vec<String> = array(&model, "supportedReasoningEfforts")
            .iter()
            .map(|entry| value_string(entry, "reasoningEffort"))
            .filter(|level| !level.is_empty() && level != "persistent")
            .collect();
        let Some(high) = levels.iter().position(|level| level == "high") else {
            return false;
        };
        let choices = array(&self.core.state.borrow().model["permissionMenu"], "choices");
        let Some(ask) = choices
            .iter()
            .find(|choice| value_string(choice, "id") == "ask")
        else {
            return false;
        };
        let menu = self.core.permission_choices();
        let index: isize = send![&*menu, indexOfItemWithTitle: &*ns(&value_string(ask, "title"))];
        if index < 0 {
            return false;
        }
        let _: () = send![&*menu, performActionForItemAtIndex: index];
        if value_string(&self.core.state.borrow().model, "permission") != "ask" {
            return false;
        }

        self.core.effort_panel();
        let slider = self.core.state.borrow().effort_slider.clone();
        let Some(slider) = slider else { return false };
        let _: () = send![&*slider, setIntegerValue: high as isize];
        let sent: bool = send![&*slider, sendAction: sel!(composerAction:), to: &*self.core.root];
        self.core.close_popover();
        sent && value_string(&self.core.state.borrow().model, "effort") == "high"
    }

    pub(super) fn exercise_send(&self) -> bool {
        let enabled: bool = send![&*self.core.controls.send, isEnabled];
        if !enabled || self.core.draft().trim().is_empty() {
            return false;
        }
        let _: () = send![&*self.core.controls.send, performClick: None::<&AnyObject>];
        self.core.draft().is_empty()
    }

    pub(super) fn exercise_steer(&self) -> bool {
        if truth(&self.core.state.borrow().model, "disabled") || self.core.draft().trim().is_empty()
        {
            return false;
        }
        self.core.send(true);
        self.core.draft().is_empty()
    }

    pub(super) fn exercise_controls(&self) -> bool {
        // Use an isolated composer for geometry and interaction tests so the user's
        // live draft, history and options remain unchanged.
        let events = Rc::new(RefCell::new(Vec::<Value>::new()));
        let log = Rc::clone(&events);
        let probe = Composer::new(move |event| log.borrow_mut().push(event), || {});
        let mut model = self.core.state.borrow().model.clone();
        if !model.is_object() {
            model = json!({});
        }
        model["disabled"] = json!(false);
        model["usageDetails"] = json!({"tokens":1, "contextWindow":8});
        model["queue"] = json!([{"text":"queued", "attachments":[]}]);
        probe.apply(&model);
        let c = &probe.core.controls;
        for running in [false, true] {
            probe.core.state.borrow_mut().model["running"] = json!(running);
            for draft in ["", "hello", "first\nsecond"] {
                probe.replace_editor(draft, &json!([]));
                for width in [
                    180.0, 238.0, 300.0, 341.0, 342.0, 380.0, 415.0, 539.0, 540.0, 600.0, 958.0,
                ] {
                    let _: () = send![&*probe.core.root, setFrameSize: NSSize::new(width, 240.0)];
                    probe.core.resized(width);
                    probe.core.notify_layout();
                    let controls = [
                        &c.attach,
                        &c.more,
                        &c.permission,
                        &c.model,
                        &c.usage,
                        &c.voice,
                        &c.stop,
                        &c.send,
                        &c.editor_scroll,
                    ];
                    let bounds: NSRect = send![&*c.surface, bounds];
                    let mut visible = Vec::new();
                    for control in controls {
                        let hidden: bool = send![&**control, isHidden];
                        if hidden {
                            continue;
                        }
                        let r: NSRect = send![&**control, frame];
                        if r.origin.x < -0.5
                            || r.origin.y < -0.5
                            || r.origin.x + r.size.width > bounds.size.width + 0.5
                            || r.origin.y + r.size.height > bounds.size.height + 0.5
                        {
                            return false;
                        }
                        if visible.iter().any(|other: &NSRect| {
                            r.origin.x < other.origin.x + other.size.width - 0.5
                                && r.origin.x + r.size.width > other.origin.x + 0.5
                                && r.origin.y < other.origin.y + other.size.height - 0.5
                                && r.origin.y + r.size.height > other.origin.y + 0.5
                        }) {
                            return false;
                        }
                        visible.push(r);
                    }
                    let usage_hidden: bool = send![&*c.usage, isHidden];
                    if width >= 342.0 && usage_hidden {
                        return false;
                    }
                }
            }
        }
        let _: () = send![&*probe.core.root, setFrameSize: NSSize::new(380.0, 280.0)];
        probe.core.resized(380.0);
        probe.replace_editor("Hi", &json!([]));
        if !probe.core.compact() {
            return false;
        }
        probe.replace_editor("This draft is wider than the compact editor but still fits in the expanded composer on two lines.", &json!([]));
        if probe.core.compact() || probe.core.state.borrow().editor_height > 65.0 {
            return false;
        }
        probe.replace_editor("/plan", &json!([]));
        let has_plan = probe
            .core
            .state
            .borrow()
            .suggestions
            .iter()
            .any(|s| s.title == "/plan");
        if !has_plan {
            return false;
        }
        let index = probe
            .core
            .state
            .borrow()
            .suggestions
            .iter()
            .position(|s| s.title == "/plan")
            .unwrap_or(0);
        let plan = truth(&probe.core.state.borrow().model, "plan");
        probe.core.select_suggestion(index);
        if truth(&probe.core.state.borrow().model, "plan") == plan {
            return false;
        }
        probe.replace_editor("draft", &json!([]));
        probe.core.queue_action(0, 0);
        if probe.core.draft() != "queued" || probe.core.state.borrow().editing != 0 {
            return false;
        }
        probe.core.cancel_edit();
        if probe.core.draft() != "draft" {
            return false;
        }
        if !probe.exercise_send() {
            return false;
        }
        if !events.borrow().iter().any(|e| e["action"] == "send") {
            return false;
        }
        let window: Option<Object> = send![&*self.core.root, window];
        if let Some(window) = window {
            self.focus_editor();
            let responder: Option<Object> = send![&*window, firstResponder];
            if !responder.is_some_and(|r| {
                std::ptr::eq(
                    &*r as *const AnyObject as *const (),
                    &*self.core.editor as *const ComposerEditor as *const (),
                )
            }) {
                return false;
            }
        }
        true
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        if let Some((mut child, path, _)) = self.capture.get_mut().take() {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(path);
        }
        if let Some(popover) = self.state.get_mut().popover.take() {
            let _: () = send![&*popover, close];
        }
    }
}
