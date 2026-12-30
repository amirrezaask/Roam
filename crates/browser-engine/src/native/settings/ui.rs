use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use block2::RcBlock;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, NSObject};
use objc2::{MainThreadOnly, Message, class, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSBackingStoreType, NSColor, NSColorSpace, NSEvent, NSOpenPanel, NSSavePanel, NSView,
    NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, NSURL};
use serde_json::{Value, json};

use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSImage, NSToolbar, NSToolbarDelegate, NSToolbarDisplayMode, NSToolbarItem,
    NSWindowToolbarStyle,
};
use objc2_foundation::{NSArray, NSObjectProtocol};

use super::{chord, chrome_selection, send, snapshot, terminal};
use crate::native::{mtm, profiles, root};

// All selectors below are AppKit control, view, or delegate methods. Their
// receivers and argument types are supplied by the constructors in this module.
macro_rules! message {
    ($($tokens:tt)*) => {{
        // SAFETY: Each call uses the AppKit selector and its corresponding ABI.
        unsafe { msg_send![$($tokens)*] }
    }};
}

#[path = "layout.rs"]
mod layout;
#[path = "shortcuts.rs"]
mod shortcuts;

type Object = Retained<NSObject>;
type Action = Rc<dyn Fn(&NSObject)>;

#[derive(Clone, Default)]
struct Settings {
    window: Option<Retained<NSWindow>>,

    scope: Option<Object>,
    search: Option<Object>,
    scroll: Option<Object>,
    status: Option<Object>,
    transfer: Vec<Object>,
    reset: Option<Object>,
    footer_line: Option<Object>,
    tab: usize,
    inspector: bool,
    query: String,
    recording: Option<(String, Option<String>)>,
    record_button: Option<Object>,
    shortcut_controller: Option<Retained<shortcuts::Controller>>,
    scanning: bool,
    look: Value,
    profiles: Option<Vec<profiles::ChromeProfile>>,
    profile_index: usize,
    displayed_profile: Option<PathBuf>,
    imported_profile: Option<PathBuf>,
    import_history: bool,
    import_marks: bool,
}

thread_local! {
    static STATE: RefCell<Settings> = RefCell::default();
    static ACTIONS: RefCell<Vec<Action>> = RefCell::default();
    static TARGET: Retained<Target> = Target::new();
}

// Keep the existing section indices used by the preference store.
const PANES: [(usize, &str, &str); 5] = [
    (2, "General", "gearshape"),
    (0, "Appearance", "circle.lefthalf.filled"),
    (1, "Shortcuts", "keyboard"),
    (4, "Privacy", "hand.raised"),
    (3, "Terminal", "terminal"),
];

fn identifiers() -> Retained<NSArray<NSString>> {
    NSArray::from_retained_slice(&PANES.map(|(_, name, _)| ns(name)))
}

define_class!(
    // SAFETY: AppKit uses this object as the target and delegate on the main thread.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RoamSettingsTarget"]
    struct Target;

    // SAFETY: Target inherits NSObject and implements its toolbar callbacks on the main thread.
    unsafe impl NSObjectProtocol for Target {}
    // SAFETY: The toolbar uses the same identifiers for creation, selection and display.
    unsafe impl NSToolbarDelegate for Target {
        #[unsafe(method_id(toolbarDefaultItemIdentifiers:))]
        fn defaults(&self, _: &NSToolbar) -> Retained<NSArray<NSString>> { identifiers() }

        #[unsafe(method_id(toolbarAllowedItemIdentifiers:))]
        fn allowed(&self, _: &NSToolbar) -> Retained<NSArray<NSString>> { identifiers() }

        #[unsafe(method_id(toolbarSelectableItemIdentifiers:))]
        fn selectable(&self, _: &NSToolbar) -> Retained<NSArray<NSString>> { identifiers() }

        #[unsafe(method_id(toolbar:itemForItemIdentifier:willBeInsertedIntoToolbar:))]
        fn item(&self, _: &NSToolbar, id: &NSString, _: bool) -> Option<Retained<NSToolbarItem>> {
            self.toolbar_item(id)
        }
    }

    impl Target {
        #[unsafe(method(performSetting:))]
        fn perform(&self, sender: &NSObject) {
            let tag: isize = message![sender, tag];
            if tag < 0 {
                match tag {
                    -1 => reset_section(),
                    -2 => transfer(true),
                    -3 => transfer(false),
                    _ => {}
                }
                return;
            }
            let action = ACTIONS.with_borrow(|a| a.get(tag as usize).cloned());
            if let Some(action) = action { action(sender); }
        }

        #[unsafe(method(performShortcut:))]
        fn perform_shortcut(&self, sender: &NSObject) {
            shortcuts::perform(sender);
        }

        #[unsafe(method(selectSettingsTab:))]
        fn select_tab(&self, sender: &NSToolbarItem) {
            let index = sender.tag();
            if !(0..5).contains(&index) { return; }
            STATE.with_borrow_mut(|s| s.tab = index as usize);
            reset_scroll();
            show_selection();
        }

        #[unsafe(method(selectSettingsScope:))]
        fn select_scope(&self, sender: &NSObject) {
            let index: isize = message![sender, selectedSegment];
            if !(0..2).contains(&index) { return; }
            STATE.with_borrow_mut(|s| s.inspector = index == 1);
            reset_scroll();
            show_selection();
        }

        #[unsafe(method(controlTextDidChange:))]
        fn search_changed(&self, _notification: &NSObject) {
            let search = STATE.with_borrow(|s| s.search.clone());
            if let Some(search) = search {
                let value = string_value(&search);
                STATE.with_borrow_mut(|s| s.query = value);
                reset_scroll();
                render();
            }
        }

        #[unsafe(method(windowWillClose:))]
        fn window_close(&self, _notification: &NSObject) {
            STATE.with_borrow_mut(|s| { s.recording = None; s.profiles = None; });
        }

        #[unsafe(method(windowDidResignKey:))]
        fn resign_key(&self, _notification: &NSObject) {
            if is_recording() { render(); }
        }

        #[unsafe(method(windowDidResize:))]
        fn resized(&self, _notification: &NSObject) {
            if window().is_some() {
                layout_window();
                render();
            }
        }
    }
);

impl Target {
    fn toolbar_item(&self, id: &NSString) -> Option<Retained<NSToolbarItem>> {
        let key = id.to_string();
        let &(tag, _, symbol) = PANES.iter().find(|(_, name, _)| *name == key)?;
        let item = NSToolbarItem::initWithItemIdentifier(NSToolbarItem::alloc(mtm()), id);
        item.setLabel(id);
        item.setTag(tag as isize);
        item.setImage(
            NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(symbol), Some(id))
                .as_deref(),
        );
        // SAFETY: TARGET retains this delegate while the window and items exist.
        unsafe {
            item.setTarget(Some(self));
            item.setAction(Some(sel!(selectSettingsTab:)));
        }
        Some(item)
    }
    fn new() -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(());
        // SAFETY: NSObject's init initializes this allocated subclass.
        unsafe { msg_send![super(this), init] }
    }
}

define_class!(
    // SAFETY: This NSView only changes the coordinate system for the settings document.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RoamSettingsSheet"]
    struct Sheet;

    impl Sheet {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool { true }
    }
);

impl Sheet {
    fn new(frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(());
        // SAFETY: NSView's initializer accepts the provided frame.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}
fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}
fn make(class: &AnyClass, frame: NSRect) -> Object {
    let alloc: Allocated<NSObject> = message![class, alloc];
    message![alloc, initWithFrame: frame]
}
fn add(parent: &NSObject, child: &NSObject) {
    let _: () = message![parent, addSubview: child];
}
fn frame(view: &NSObject, frame: NSRect) {
    let _: () = message![view, setFrame: frame];
}
fn hidden(view: &NSObject, value: bool) {
    let _: () = message![view, setHidden: value];
}
fn enabled(view: &NSObject, value: bool) {
    let _: () = message![view, setEnabled: value];
}
fn title(control: &NSObject, text: &str) {
    let _: () = message![control, setTitle: &*ns(text)];
}
fn set_string(control: &NSObject, text: &str) {
    let _: () = message![control, setStringValue: &*ns(text)];
}
fn string_value(control: &NSObject) -> String {
    let value: Retained<NSString> = message![control, stringValue];
    value.to_string()
}
fn target(control: &NSObject, action: objc2::runtime::Sel) {
    TARGET.with(|t| {
        let _: () = message![control, setTarget: &**t];
        let _: () = message![control, setAction: action];
    });
}
fn tag(control: &NSObject, value: isize) {
    let _: () = message![control, setTag: value];
}
fn accessible(control: &NSObject, text: &str) {
    let _: () = message![control, setAccessibilityLabel: &*ns(text)];
}
fn font(control: &NSObject, size: f64, weight: f64) {
    let font = profiles::font(size, weight);
    let _: () = message![control, setFont: &*font];
}
fn register(action: impl Fn(&NSObject) + 'static) -> isize {
    ACTIONS.with_borrow_mut(|actions| {
        let index = actions.len() as isize;
        actions.push(Rc::new(action));
        index
    })
}
fn bind(control: &NSObject, action: impl Fn(&NSObject) + 'static) {
    tag(control, register(action));
    target(control, sel!(performSetting:));
}
fn button(
    parent: &NSObject,
    r: NSRect,
    text: &str,
    action: impl Fn(&NSObject) + 'static,
) -> Object {
    let b = make(class!(NSButton), r);
    title(&b, text);
    let _: () = message![&*b, setBezelStyle: 1_isize];
    bind(&b, action);
    add(parent, &b);
    b
}
fn fixed_button(parent: &NSObject, r: NSRect, text: &str, id: isize) -> Object {
    let b = make(class!(NSButton), r);
    title(&b, text);
    let _: () = message![&*b, setBezelStyle: 1_isize];
    tag(&b, id);
    target(&b, sel!(performSetting:));
    add(parent, &b);
    b
}
fn separator(parent: &NSObject, y: f64) -> Object {
    let line = make(class!(NSBox), rect(28.0, y, 564.0, 1.0));
    let _: () = message![&*line, setBoxType: objc2_app_kit::NSBoxType::Separator];
    add(parent, &line);
    line
}

fn label(parent: &NSObject, r: NSRect, text: &str, muted: bool) -> Object {
    let l: Object = message![class!(NSTextField), labelWithString: &*ns(text)];
    frame(&l, r);
    font(
        &l,
        if muted { 12.0 } else { 13.0 },
        if muted { 0.23 } else { 0.0 },
    );
    let _: () = message![&*l, setLineBreakMode: 4_isize];
    if muted {
        let color: Retained<NSColor> = message![class!(NSColor), secondaryLabelColor];
        let _: () = message![&*l, setTextColor: &*color];
    }
    add(parent, &l);
    l
}
fn segments(
    parent: &NSObject,
    r: NSRect,
    names: &[&str],
    width: f64,
    action: objc2::runtime::Sel,
) -> Object {
    let s = make(class!(NSSegmentedControl), r);
    let _: () = message![&*s, setSegmentCount: names.len() as isize];
    for (i, name) in names.iter().enumerate() {
        let _: () = message![&*s, setLabel: &*ns(name), forSegment: i as isize];
        let _: () = message![&*s, setWidth: width, forSegment: i as isize];
    }
    let _: () = message![&*s, setSelectedSegment: 0_isize];
    target(&s, action);
    add(parent, &s);
    s
}
fn popup(parent: &NSObject, r: NSRect, names: &[String], selected: &str) -> Object {
    let alloc: Allocated<NSObject> = message![class!(NSPopUpButton), alloc];
    let p: Object = message![alloc, initWithFrame: r, pullsDown: false];
    for name in names {
        let _: () = message![&*p, addItemWithTitle: &*ns(name)];
    }
    let _: () = message![&*p, selectItemWithTitle: &*ns(selected)];
    add(parent, &p);
    p
}
fn popup_value(control: &NSObject) -> String {
    let value: Option<Retained<NSString>> = message![control, titleOfSelectedItem];
    value.map_or_else(String::new, |s| s.to_string())
}
fn checkbox(
    parent: &NSObject,
    r: NSRect,
    text: &str,
    checked: bool,
    action: impl Fn(&NSObject) + 'static,
) -> Object {
    let b = make(class!(NSButton), r);
    let _: () = message![&*b, setButtonType: 3_isize];
    title(&b, text);
    set_checked(&b, checked);
    bind(&b, action);
    add(parent, &b);
    b
}
fn set_checked(control: &NSObject, checked: bool) {
    let _: () = message![control, setState: if checked { 1_isize } else { 0_isize }];
}
fn checked(control: &NSObject) -> bool {
    let state: isize = message![control, state];
    state == 1
}
fn color(s: &str) -> Retained<NSColor> {
    let rgb = s
        .strip_prefix('#')
        .and_then(|v| u32::from_str_radix(v, 16).ok())
        .unwrap_or(0);
    NSColor::colorWithSRGBRed_green_blue_alpha(
        ((rgb >> 16) & 255) as f64 / 255.0,
        ((rgb >> 8) & 255) as f64 / 255.0,
        (rgb & 255) as f64 / 255.0,
        1.0,
    )
}
fn color_well(
    parent: &NSObject,
    r: NSRect,
    value: &str,
    action: impl Fn(&NSObject) + 'static,
) -> Object {
    let well = make(class!(NSColorWell), r);
    let c = color(value);
    let _: () = message![&*well, setColor: &*c];
    bind(&well, action);
    add(parent, &well);
    well
}
fn color_value(control: &NSObject) -> Option<String> {
    let c: Retained<NSColor> = message![control, color];
    let c = c.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    Some(format!(
        "#{:02X}{:02X}{:02X}",
        (c.redComponent() * 255.0).round() as u8,
        (c.greenComponent() * 255.0).round() as u8,
        (c.blueComponent() * 255.0).round() as u8
    ))
}
pub(super) fn window() -> Option<Retained<NSWindow>> {
    STATE.with_borrow(|s| s.window.clone())
}
pub(super) fn is_recording() -> bool {
    STATE.with_borrow(|s| s.recording.is_some())
}
fn reset_scroll() {
    let scroll = STATE.with_borrow(|s| s.scroll.clone());
    if let Some(scroll) = scroll {
        let clip: Object = message![&*scroll, contentView];
        let _: () = message![&*clip, scrollToPoint: NSPoint::new(0.0, 0.0)];
        let _: () = message![&*scroll, reflectScrolledClipView: &*clip];
    }
}

pub(super) fn open() {
    let model = snapshot();
    if model.is_null() {
        return;
    }
    if model["private"].as_bool().unwrap_or(false) {
        let alert = NSAlert::new(mtm());
        alert.setMessageText(&ns("Settings are available in a normal window"));
        alert.setInformativeText(&ns("This private window keeps its data separate."));
        alert.addButtonWithTitle(&ns("OK"));
        if let Some(window) = root().window() {
            alert.beginSheetModalForWindow_completionHandler(&window, None);
        }
        return;
    }
    if window().is_none() {
        let window = create_window();
        STATE.with_borrow_mut(|s| s.window = Some(window));
    }
    let Some(window) = window() else { return };
    set_appearance(&window);
    render();
    window.makeKeyAndOrderFront(None);
}

fn create_window() -> Retained<NSWindow> {
    let window = {
        // SAFETY: The window is retained by Settings and will not release itself on close.
        unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm()),
                rect(0.0, 0.0, 620.0, 552.0),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Resizable
                    | NSWindowStyleMask::Miniaturizable,
                NSBackingStoreType::Buffered,
                false,
            )
        }
    };
    window.setTitle(&ns("General"));
    window.setContentMinSize(NSSize::new(560.0, 440.0));
    window.setToolbarStyle(NSWindowToolbarStyle::Preference);
    let toolbar = NSToolbar::initWithIdentifier(NSToolbar::alloc(mtm()), &ns("RoamSettings"));
    toolbar.setDisplayMode(NSToolbarDisplayMode::IconAndLabel);
    toolbar.setAllowsDisplayModeCustomization(false);
    TARGET.with(|target| toolbar.setDelegate(Some(ProtocolObject::from_ref(&**target))));
    window.setToolbar(Some(&toolbar));
    toolbar.setSelectedItemIdentifier(Some(&ns("General")));
    // SAFETY: The state keeps a strong reference for the window's lifetime.
    unsafe { window.setReleasedWhenClosed(false) };
    TARGET.with(|target| {
        let _: () = message![&*window, setDelegate: &**target];
    });
    let view = Sheet::new(rect(0.0, 0.0, 620.0, 552.0));
    window.setContentView(Some(&view));
    let scope = segments(
        &view,
        rect(24.0, 13.0, 208.0, 29.0),
        &["Browser", "Inspector"],
        104.0,
        sel!(selectSettingsScope:),
    );
    let search = make(class!(NSSearchField), rect(294.0, 14.0, 300.0, 26.0));
    let _: () = message![&*search, setPlaceholderString: &*ns("Find a command or shortcut")];
    TARGET.with(|target| {
        let _: () = message![&*search, setDelegate: &**target];
    });
    add(&view, &search);
    let scroll = make(class!(NSScrollView), rect(0.0, 8.0, 620.0, 448.0));
    let _: () = message![&*scroll, setDrawsBackground: false];
    let _: () = message![&*scroll, setHasVerticalScroller: true];
    let _: () = message![&*scroll, setAutohidesScrollers: true];
    add(&view, &scroll);
    let footer_line = separator(&view, 458.0);
    let status = label(&view, rect(28.0, 468.0, 563.0, 22.0), "", true);
    let reset = fixed_button(
        &view,
        rect(20.0, 502.0, 166.0, 32.0),
        "Restore Defaults…",
        -1,
    );
    let import = fixed_button(&view, rect(374.0, 502.0, 105.0, 32.0), "Import…", -2);
    let export = fixed_button(&view, rect(489.0, 502.0, 110.0, 32.0), "Export…", -3);
    STATE.with_borrow_mut(|s| {
        s.tab = 2;
        s.scope = Some(scope);
        s.search = Some(search);
        s.scroll = Some(scroll);
        s.status = Some(status);
        s.reset = Some(reset);
        s.footer_line = Some(footer_line);
        s.transfer = vec![import, export];
    });
    window.center();
    window
}

fn set_appearance(window: &NSWindow) {
    if let Some(root_window) = root().window() {
        let appearance: Option<Retained<objc2_app_kit::NSAppearance>> =
            message![&*root_window, appearance];
        let _: () = message![window, setAppearance: appearance.as_deref()];
    }
}

fn layout_window() {
    let state = STATE.with_borrow(Clone::clone);
    let Some(content) = state
        .window
        .as_ref()
        .and_then(|window| window.contentView())
    else {
        return;
    };
    let bounds = content.bounds();
    let (width, height) = (bounds.size.width, bounds.size.height);
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    if let Some(search) = state.search {
        let search_width = (width - 264.0).min(300.0);
        frame(
            &search,
            rect(width - search_width - 24.0, 14.0, search_width, 26.0),
        );
    }
    if let Some(scroll) = state.scroll {
        let top = if state.tab == 1 { 52.0 } else { 8.0 };
        frame(
            &scroll,
            rect(0.0, top, width, (height - 96.0 - top).max(1.0)),
        );
    }
    if let Some(line) = state.footer_line {
        frame(&line, rect(28.0, height - 94.0, width - 56.0, 1.0));
    }
    if let Some(status) = state.status {
        frame(&status, rect(28.0, height - 84.0, width - 56.0, 22.0));
    }
    if let Some(reset) = state.reset {
        frame(&reset, rect(20.0, height - 50.0, 166.0, 32.0));
    }
    if let [import, export] = state.transfer.as_slice() {
        frame(import, rect(width - 246.0, height - 50.0, 105.0, 32.0));
        frame(export, rect(width - 131.0, height - 50.0, 110.0, 32.0));
    }
}

pub(super) fn sync() {
    fn active_color_well(view: &NSObject) -> bool {
        let is_well: bool = message![view, isKindOfClass: class!(NSColorWell)];
        if is_well {
            return message![view, isActive];
        }
        let children: Retained<NSArray<NSView>> = message![view, subviews];
        children.iter().any(|child| active_color_well(&child))
    }
    let Some(window) = window() else { return };
    set_appearance(&window);
    if !window.isVisible() {
        return;
    }
    let model = snapshot();
    let state = STATE.with_borrow(Clone::clone);
    if state.look == model["look"]
        && model["error"].as_str().unwrap_or_default().is_empty()
        && let Some(scroll) = state.scroll
    {
        let doc: Option<Object> = message![&*scroll, documentView];
        if doc.is_some_and(|doc| active_color_well(&doc)) {
            return;
        }
    }
    render();
}

fn section(tab: usize) -> &'static str {
    match tab {
        0 => "look",
        1 => "keys",
        2 => "startup",
        _ => "terminal",
    }
}

fn show_selection() {
    render();
    let motion = snapshot()["look"]["motion"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let workspace: Object = message![class!(NSWorkspace), sharedWorkspace];
    let reduced: bool = message![&*workspace, accessibilityDisplayShouldReduceMotion];
    if motion == "Off" || reduced {
        return;
    }
    let Some(scroll) = STATE.with_borrow(|s| s.scroll.clone()) else {
        return;
    };
    let _: () = message![&*scroll, setAlphaValue: 0.25_f64];
    let _: () = message![class!(NSAnimationContext), beginGrouping];
    let context: Object = message![class!(NSAnimationContext), currentContext];
    let _: () =
        message![&*context, setDuration: if motion == "Fast" { 0.09_f64 } else { 0.16_f64 }];
    let animator: Object = message![&*scroll, animator];
    let _: () = message![&*animator, setAlphaValue: 1.0_f64];
    let _: () = message![class!(NSAnimationContext), endGrouping];
}

fn render() {
    STATE.with_borrow_mut(|s| {
        s.recording = None;
        s.record_button = None;
    });
    let state = STATE.with_borrow(Clone::clone);
    let Some(scroll) = state.scroll.clone() else {
        return;
    };
    layout_window();
    let model = snapshot();
    STATE.with_borrow_mut(|s| s.look = model["look"].clone());
    ACTIONS.with_borrow_mut(Vec::clear);
    if let Some(window) = &state.window
        && let Some((_, name, _)) = PANES.iter().find(|(tag, _, _)| *tag == state.tab)
    {
        let title = ns(name);
        window.setTitle(&title);
        if let Some(toolbar) = window.toolbar() {
            toolbar.setSelectedItemIdentifier(Some(&title));
        }
    }
    let keyboard = state.tab == 1;
    if let Some(scope) = &state.scope {
        hidden(scope, !keyboard);
    }
    if let Some(search) = &state.search {
        hidden(search, !keyboard);
    }
    for button in &state.transfer {
        hidden(button, state.tab >= 2);
    }
    if let Some(reset) = &state.reset {
        hidden(reset, state.tab == 4);
    }
    let clip: Object = message![&*scroll, contentView];
    let bounds: NSRect = message![&*clip, bounds];
    if keyboard {
        let (table, controller) = shortcuts::table(&model, &state);
        table.setFrame(rect(0.0, 0.0, bounds.size.width, bounds.size.height));
        table.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable);
        let _: () = message![&*scroll, setDocumentView: &*table];
        STATE.with_borrow_mut(|s| s.shortcut_controller = Some(controller));
        update_status(&state, &model);
        return;
    }
    STATE.with_borrow_mut(|s| s.shortcut_controller = None);
    let doc = Sheet::new(rect(0.0, 0.0, bounds.size.width, 1.0));
    let height = match state.tab {
        0 => appearance(&doc, &model),
        2 => startup(&doc, &model, &state),
        3 => terminal_controls(&doc),
        _ => privacy_controls(&doc),
    };
    frame(
        &doc,
        rect(0.0, 0.0, bounds.size.width, height.max(bounds.size.height)),
    );
    let _: () = message![&*scroll, setDocumentView: &*doc];
    let clip: Object = message![&*scroll, contentView];
    let _: () = message![&*clip, scrollToPoint: bounds.origin];
    let _: () = message![&*scroll, reflectScrolledClipView: &*clip];
    update_status(&state, &model);
}

fn update_status(state: &Settings, model: &Value) {
    if let Some(status) = &state.status {
        let error = model["error"].as_str().unwrap_or_default();
        let text = if !error.is_empty() {
            error
        } else {
            match state.tab {
                1 => "Click a shortcut to change it, or + to add another.",
                2 => "These choices apply to normal windows only.",
                3 => "Local to this Mac. Changes apply to new terminals.",
                4 => "Website permissions and filter lists are stored locally.",
                _ => "Changes apply immediately.",
            }
        };
        set_string(status, text);
        let _: () = message![&**status, setToolTip: &*ns(error)];
        let color: Retained<NSColor> = if error.is_empty() {
            message![class!(NSColor), secondaryLabelColor]
        } else {
            message![class!(NSColor), systemOrangeColor]
        };
        let _: () = message![&**status, setTextColor: &*color];
    }
}

fn confirm(message: &str, accept: &str, action: impl Fn() + 'static) {
    let Some(window) = window() else { return };
    let alert = NSAlert::new(mtm());
    alert.setMessageText(&ns(message));
    alert.addButtonWithTitle(&ns(accept));
    alert.addButtonWithTitle(&ns("Cancel"));
    let handler = RcBlock::new(move |result: isize| {
        if result == 1000 {
            action();
        } else {
            render();
        }
    });
    alert.beginSheetModalForWindow_completionHandler(&window, Some(&handler));
}

fn reset_section() {
    let tab = STATE.with_borrow(|s| s.tab);
    if tab == 3 {
        confirm("Restore all local terminal preferences?", "Reset", || {
            terminal::reset();
            render();
        });
    } else {
        confirm(
            "Restore defaults for this entire section?",
            "Reset",
            move || {
                send("reset", section(tab), Value::Null, None);
            },
        );
    }
}

fn transfer(load: bool) {
    let Some(window) = window() else { return };
    let tab = STATE.with_borrow(|s| s.tab);
    let panel: Retained<NSSavePanel> = if load {
        NSOpenPanel::openPanel(mtm()).into_super()
    } else {
        NSSavePanel::savePanel(mtm())
    };
    panel.setNameFieldStringValue(&ns(if tab == 0 {
        "theme.toml"
    } else {
        "keybindings.toml"
    }));
    let captured = panel.clone();
    let handler = RcBlock::new(move |result: isize| {
        if result != 1 {
            return;
        }
        if let Some(path) = captured.URL().and_then(|u| u.path()) {
            send(
                if load { "import" } else { "export" },
                section(tab),
                Value::Null,
                Some(&path.to_string()),
            );
        }
    });
    panel.beginSheetModalForWindow_completionHandler(&window, &handler);
}

fn look_change(key: &str, value: Value) {
    let look = STATE.with_borrow_mut(|s| {
        if let Some(map) = s.look.as_object_mut() {
            map.insert(key.to_owned(), value);
        }
        s.look.clone()
    });
    send("edit", "look", look, None);
}

enum LookRow {
    Choice(&'static str, &'static str, &'static [&'static str]),
    Range(&'static str, &'static str, i32, i32),
    Color(&'static str, &'static str),
}
fn appearance(doc: &NSObject, model: &Value) -> f64 {
    use LookRow::*;
    let sections = [
        (
            "Panes and tabs",
            vec![
                Choice(
                    "New split",
                    "split",
                    &["Browser", "Terminal", "Agent", "Same type"],
                ),
                Choice("Tab layout", "tabs", &["Vertical", "Horizontal"]),
                Choice(
                    "Organize tabs",
                    "topics",
                    &["Automatically Create Topics", "Show Related Tabs", "Never"],
                ),
            ],
        ),
        (
            "Appearance",
            vec![
                Choice("Mode", "mode", &["System", "Light", "Dark"]),
                Color("Accent", "accent"),
                Color("Background", "background"),
                Choice(
                    "Interface font",
                    "font",
                    &["Anthropic Sans", "System", "Monospaced"],
                ),
                Range("Text size", "size", 11, 17),
            ],
        ),
        (
            "Sidebar and panes",
            vec![
                Choice(
                    "Sidebar density",
                    "density",
                    &["Compact", "Regular", "Relaxed"],
                ),
                Range("Sidebar tint (%)", "tint", 0, 20),
                Range("Sidebar blur", "blur", 0, 32),
                Range("Pane gap", "gap", 4, 24),
                Range("Corner radius", "radius", 0, 24),
                Choice("Motion", "motion", &["Normal", "Fast", "Off"]),
            ],
        ),
    ];
    let mut y = 12.0;
    for (heading, fields) in sections {
        let mut rows = Vec::new();
        for row in fields {
            let (name, key) = match &row {
                Choice(name, key, _) | Range(name, key, _, _) | Color(name, key) => (*name, *key),
            };
            let caption = layout::caption(doc, name);
            let control = match row {
                Color(_, _) => {
                    let value = model["look"][key]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| {
                            if model["dark"].as_bool().unwrap_or(false) {
                                "#000000"
                            } else {
                                "#FFFFFF"
                            }
                        });
                    let well = color_well(doc, rect(0.0, 0.0, 53.0, 28.0), value, move |control| {
                        if let Some(value) = color_value(control) {
                            look_change(key, json!(value));
                        }
                    });
                    if key == "background" {
                        let automatic =
                            button(doc, rect(0.0, 0.0, 110.0, 28.0), "Automatic", |_| {
                                look_change("background", json!(""))
                            });
                        layout::stack(&[(well, 53.0, 28.0), (automatic, 110.0, 28.0)], false, 8.0)
                    } else {
                        well
                    }
                }
                Choice(_, _, choices) => {
                    let choices: Vec<String> = choices.iter().map(|s| (*s).to_owned()).collect();
                    let p = popup(
                        doc,
                        rect(0.0, 0.0, 270.0, 29.0),
                        &choices,
                        &display(&model["look"][key]),
                    );
                    bind(&p, move |control| {
                        look_change(key, json!(popup_value(control)))
                    });
                    p
                }
                Range(_, _, low, high) => {
                    let choices: Vec<String> = (low..=high).map(|n| n.to_string()).collect();
                    let p = popup(
                        doc,
                        rect(0.0, 0.0, 270.0, 29.0),
                        &choices,
                        &display(&model["look"][key]),
                    );
                    bind(&p, move |control| {
                        if let Ok(value) = popup_value(control).parse::<i64>() {
                            look_change(key, json!(value));
                        }
                    });
                    p
                }
            };
            accessible(&control, name);
            rows.push((caption, control));
        }
        y += layout::section(doc, y, Some(heading), &rows) + 12.0;
    }
    y
}

fn display(value: &Value) -> String {
    value.as_str().map(str::to_owned).unwrap_or_else(|| {
        if value.is_null() {
            String::new()
        } else {
            value.to_string()
        }
    })
}

fn context(inspector: bool) -> &'static str {
    if inspector { "inspector" } else { "browser" }
}

fn assign(updates: Value, reset: bool) {
    let model = snapshot();
    let inspector = STATE.with_borrow(|s| s.inspector);
    let context = context(inspector);
    let mut keys = model["keys"].clone();
    let Some(map) = keys[context].as_object_mut() else {
        return;
    };
    let Value::Object(updates) = updates else {
        return;
    };
    let claimed: Vec<String> = updates
        .values()
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut owners = Vec::new();
    for (name, value) in map.iter_mut() {
        if updates.contains_key(name) {
            continue;
        }
        if let Some(list) = value.as_array_mut() {
            let before = list.len();
            list.retain(|v| {
                !v.as_str()
                    .is_some_and(|s| claimed.iter().any(|key| key == s))
            });
            if list.len() != before {
                owners.push(name.clone());
            }
        }
    }
    for (name, value) in updates {
        map.insert(name, value);
    }
    let apply = move || send("edit", "keys", keys.clone(), None);
    if !owners.is_empty() {
        confirm(
            &format!("Reassign shortcuts from {}?", owners.join(", ")),
            "Reassign",
            apply,
        );
    } else if reset {
        confirm("Restore this category’s shortcuts?", "Reset", apply);
    } else {
        apply();
    }
}

pub(super) fn record(event: &NSEvent) {
    let recording = STATE.with_borrow_mut(|s| {
        s.record_button = None;
        s.recording.take()
    });
    let Some((name, previous)) = recording else {
        return;
    };
    if event.keyCode() == 53 {
        render();
        return;
    }
    let state = STATE.with_borrow(Clone::clone);
    let model = snapshot();
    let mut keys = model["keys"][context(state.inspector)][&name]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if let Some(previous) = previous {
        keys.retain(|k| k.as_str() != Some(&previous));
    }
    if !matches!(event.keyCode(), 51 | 117) {
        let chord = json!(chord(event));
        if !keys.contains(&chord) {
            keys.push(chord);
        }
    }
    assign(json!({name: keys}), false);
}

fn start_recording(button: &NSObject, name: String, previous: Option<String>) {
    let state = STATE.with_borrow(Clone::clone);
    if let Some(window) = state.window {
        let _: bool = message![&*window, makeFirstResponder: std::ptr::null::<NSObject>()];
    }
    if let Some(old) = state.record_button {
        title(
            &old,
            state
                .recording
                .as_ref()
                .and_then(|(_, p)| p.as_deref())
                .unwrap_or("+"),
        );
    }
    title(button, "Press keys…");
    if let Some(status) = state.status {
        set_string(
            &status,
            "Press a shortcut    ·    Delete removes a binding    ·    Esc cancels",
        );
    }
    STATE.with_borrow_mut(|s| {
        s.recording = Some((name, previous));
        s.record_button = Some(button.retain());
    });
}

fn start_scan() {
    let start = STATE.with_borrow_mut(|s| {
        if s.scanning {
            false
        } else {
            s.scanning = true;
            true
        }
    });
    if !start {
        return;
    }
    std::thread::spawn(|| {
        let root = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join("Library/Application Support/Google/Chrome");
        let profiles = profiles::discover(&root);
        let handler = RcBlock::new(move || {
            STATE.with_borrow_mut(|s| {
                s.scanning = false;
                s.profile_index = 0;
                s.displayed_profile = None;
                s.profiles = Some(profiles.clone());
            });
            if STATE.with_borrow(|s| s.tab == 2) {
                render();
            }
        });
        // SAFETY: The block owns the discovered data and runs on the main queue.
        unsafe { objc2_foundation::NSOperationQueue::mainQueue().addOperationWithBlock(&handler) };
    });
}

fn import_chrome() {
    let state = STATE.with_borrow(Clone::clone);
    let Some(profile) = state
        .profiles
        .as_ref()
        .and_then(|p| p.get(state.profile_index))
    else {
        return;
    };
    if snapshot()["importing"].as_bool().unwrap_or(false)
        || !(state.import_history || state.import_marks)
    {
        return;
    }
    STATE.with_borrow_mut(|s| s.imported_profile = s.displayed_profile.clone());
    send(
        "chrome",
        "startup",
        chrome_selection(state.import_history, state.import_marks),
        profile.path.to_str(),
    );
}

fn chrome_controls(doc: &NSObject, y: f64, state: &Settings, model: &Value) -> f64 {
    let mut rows = Vec::new();
    if state.profiles.as_ref().is_none_or(Vec::is_empty) {
        let hint = if state.scanning {
            "Looking for Chrome profiles…"
        } else if state.profiles.is_none() {
            "Find a profile to import bookmarks or history."
        } else {
            "No Chrome history or bookmarks found on this Mac."
        };
        let detail = label(doc, rect(0.0, 0.0, 310.0, 22.0), hint, true);
        rows.push((layout::caption(doc, "Profiles"), detail));
        if !state.scanning {
            let find = button(doc, rect(0.0, 0.0, 145.0, 28.0), "Find Profiles…", |_| {
                start_scan();
                render();
            });
            rows.push((layout::caption(doc, ""), find));
        }
    } else if let Some(profile) = state
        .profiles
        .as_ref()
        .and_then(|p| p.get(state.profile_index))
    {
        let profiles = state.profiles.as_ref().unwrap();
        let picker = if profiles.len() > 1 {
            let names: Vec<_> = profiles.iter().map(|p| p.name.clone()).collect();
            let picker = popup(doc, rect(0.0, 0.0, 260.0, 28.0), &names, &profile.name);
            accessible(&picker, "Chrome profile");
            enabled(&picker, !model["importing"].as_bool().unwrap_or(false));
            bind(&picker, |sender| {
                let index: isize = message![sender, indexOfSelectedItem];
                if index >= 0 {
                    STATE.with_borrow_mut(|s| s.profile_index = index as usize);
                    render();
                }
            });
            picker
        } else {
            label(doc, rect(0.0, 0.0, 260.0, 22.0), &profile.name, true)
        };
        rows.push((layout::caption(doc, "Chrome profile"), picker));
        if state.displayed_profile.as_ref() != Some(&profile.path) {
            STATE.with_borrow_mut(|s| {
                s.displayed_profile = Some(profile.path.clone());
                s.import_history = profile.history;
                s.import_marks = profile.bookmarks;
            });
        }
        let (history, marks) = STATE.with_borrow(|s| (s.import_history, s.import_marks));
        let idle = !model["importing"].as_bool().unwrap_or(false);
        let history_control = checkbox(
            doc,
            rect(0.0, 0.0, 160.0, 24.0),
            "Browsing history",
            history,
            |b| {
                let history = checked(b);
                STATE.with_borrow_mut(|s| s.import_history = history);
                render();
            },
        );
        enabled(&history_control, idle && profile.history);
        rows.push((layout::caption(doc, "History"), history_control));
        let marks_control = checkbox(doc, rect(0.0, 0.0, 160.0, 24.0), "Bookmarks", marks, |b| {
            let marks = checked(b);
            STATE.with_borrow_mut(|s| s.import_marks = marks);
            render();
        });
        enabled(&marks_control, idle && profile.bookmarks);
        rows.push((layout::caption(doc, "Bookmarks"), marks_control));
        let import = button(
            doc,
            rect(0.0, 0.0, 120.0, 28.0),
            if idle { "Import" } else { "Importing…" },
            |_| import_chrome(),
        );
        enabled(&import, idle && (history || marks));
        rows.push((layout::caption(doc, ""), import));
    }
    let height = layout::section(doc, y, Some("Import from Chrome"), &rows);
    label(
        doc,
        rect(28.0, y + height + 5.0, 550.0, 22.0),
        "History stays local. Eligible bookmarks may sync through Git Sync.",
        true,
    );
    let status = if state.imported_profile == state.displayed_profile {
        model["chromeStatus"].as_str().filter(|s| !s.is_empty())
    } else {
        None
    };
    if let Some(status) = status {
        label(
            doc,
            rect(28.0, y + height + 28.0, 550.0, 22.0),
            status,
            true,
        );
        y + height + 52.0
    } else {
        y + height + 29.0
    }
}

fn startup(doc: &NSObject, model: &Value, state: &Settings) -> f64 {
    let width: NSRect = message![doc, bounds];
    let width = (width.size.width - 56.0).max(480.0);
    let mut items = Vec::new();
    for (key, name, description) in [
        (
            "restore",
            "Restore tabs on launch",
            "Restores one page per tab. Split layouts are temporary.",
        ),
        (
            "remember",
            "Keep website logins between launches",
            "Uses macOS Keychain after restarting Roam. Rebuilds may prompt again.",
        ),
        (
            "suspend",
            "Suspend inactive tabs after 15 minutes",
            "Pauses page timers until you return. All panes in your active tab stay live.",
        ),
        (
            "memory_saver",
            "Memory Saver — keep 12 recent tabs live",
            "Older idle pages may reload after a minute. Unsaved changes can be lost.",
        ),
    ] {
        let control = checkbox(
            doc,
            rect(0.0, 0.0, width, 24.0),
            name,
            model["startup"][key].as_bool().unwrap_or(false),
            move |b| {
                let mut values = snapshot()["startup"].clone();
                if let Some(map) = values.as_object_mut() {
                    map.insert(key.into(), json!(checked(b)));
                }
                send("edit", "startup", values, None);
            },
        );
        let detail = label(doc, rect(0.0, 0.0, width, 22.0), description, true);
        let row = layout::stack(&[(control, width, 24.0), (detail, width, 22.0)], true, 0.0);
        items.push((row, width, 46.0));
    }
    let startup = layout::stack(&items, true, 13.0);
    let height = 4.0 * 46.0 + 3.0 * 13.0;
    frame(&startup, rect(28.0, 12.0, width, height));
    add(doc, &startup);
    let y = height + 26.0;
    separator(doc, y);
    label(
        doc,
        rect(30.0, y + 12.0, width, 23.0),
        "Private windows always start fresh and discard their website data on quit.",
        true,
    );
    if model["private"].as_bool().unwrap_or(false) {
        y + 42.0
    } else {
        chrome_controls(doc, y + 43.0, state, model)
    }
}

fn privacy_controls(doc: &NSObject) -> f64 {
    let filter = button(
        doc,
        rect(0.0, 0.0, 160.0, 28.0),
        "Edit Filter Lists…",
        |_| {
            send("filters", "privacy", Value::Null, None);
        },
    );
    let websites = button(
        doc,
        rect(0.0, 0.0, 190.0, 28.0),
        "Website Permissions…",
        |_| {
            send("websites", "privacy", Value::Null, None);
        },
    );
    let rows = [
        (layout::caption(doc, "Content blocking"), filter),
        (layout::caption(doc, "Site permissions"), websites),
    ];
    let height = layout::section(doc, 12.0, Some("Website privacy"), &rows);
    label(
        doc,
        rect(28.0, height + 23.0, 550.0, 24.0),
        "Manage global filter lists and permissions saved for individual websites.",
        true,
    );
    height + 52.0
}

enum TerminalRow {
    Heading(&'static str),
    Text(&'static str, &'static str),
    Toggle(&'static str, &'static str),
    Color(&'static str, &'static str),
    Choice(&'static str, &'static str, Vec<String>),
    Range(&'static str, &'static str, i32, i32),
    Environment,
    Editor,
}

fn terminal_change(key: &str, value: Value) {
    terminal::set(key, Some(value));
}

fn terminal_controls(doc: &NSObject) -> f64 {
    use TerminalRow::*;
    let choices = |s: &[&str]| s.iter().map(|s| (*s).to_owned()).collect();
    let rows = vec![
        Heading("Typography"),
        Text("Font family", "font"),
        Range("Font size", "size", 8, 36),
        Choice(
            "Font weight",
            "weight",
            choices(&["Regular", "Medium", "Semibold", "Bold"]),
        ),
        Toggle("Programming ligatures", "ligatures"),
        Range("Line height adjustment", "height", -4, 16),
        Range("Letter spacing adjustment", "spacing", -4, 8),
        Heading("Cursor"),
        Choice(
            "Shape",
            "cursor",
            choices(&["Bar", "Block", "Underline", "Hollow"]),
        ),
        Toggle("Blink", "blink"),
        Toggle("Animate cursor", "animation"),
        Heading("Colors"),
        Color("Text", "foreground"),
        Color("Background", "background"),
        Color("Cursor", "cursorColor"),
        Color("Selection", "selection"),
        Range("Background opacity (%)", "opacity", 20, 100),
        Heading("Shell and history"),
        Choice("Shell", "shell", terminal::shell_choices()),
        Text("Startup command", "startup"),
        Choice(
            "Scrollback (MiB)",
            "scrollback",
            choices(&["10", "25", "50", "100", "250", "512", "1024"]),
        ),
        Environment,
        Heading("Layout and input"),
        Range("Horizontal padding", "paddingX", 0, 24),
        Range("Vertical padding", "paddingY", 0, 24),
        Toggle("System bell", "bell"),
        Toggle("Allow mouse reporting", "mouse"),
        Choice("Scroll speed", "scroll", choices(&["0.5", "1", "2", "3"])),
        Heading("Links and notifications"),
        Toggle("Open web links externally", "webExternal"),
        Toggle("Notify after long commands", "notify"),
        Editor,
    ];
    let mut y = 12.0;
    let mut heading = None;
    let mut fields = Vec::new();
    for row in rows {
        if let Heading(name) = row {
            if let Some(previous) = heading {
                y += layout::section(doc, y, Some(previous), &fields) + 12.0;
                fields.clear();
            }
            heading = Some(name);
            continue;
        }
        let (name, key) = match &row {
            Text(name, key)
            | Toggle(name, key)
            | Color(name, key)
            | Choice(name, key, _)
            | Range(name, key, _, _) => (*name, *key),
            Environment => ("Environment variables", "environment"),
            Editor => ("File editor", "editor"),
            Heading(_) => unreachable!(),
        };
        let value = terminal::value(key);
        let caption = layout::caption(doc, name);
        let control = match row {
            Toggle(_, _) => checkbox(
                doc,
                rect(0.0, 0.0, 120.0, 24.0),
                "Enabled",
                value.as_bool().unwrap_or(false),
                move |b| terminal_change(key, json!(checked(b))),
            ),
            Color(_, _) => color_well(
                doc,
                rect(0.0, 0.0, 53.0, 28.0),
                value.as_str().unwrap_or("#000000"),
                move |b| {
                    if let Some(color) = color_value(b) {
                        terminal_change(key, json!(color));
                    }
                },
            ),
            Text(_, _) => {
                let field = make(class!(NSTextField), rect(0.0, 0.0, 247.0, 28.0));
                set_string(&field, value.as_str().unwrap_or_default());
                let placeholder = if key == "startup" {
                    "Optional shell command"
                } else {
                    "Font family"
                };
                let _: () = message![&*field, setPlaceholderString: &*ns(placeholder)];
                bind(&field, move |b| {
                    let text = string_value(b);
                    if if key == "font" {
                        terminal::font_valid(&text)
                    } else {
                        terminal::single_line(&text)
                    } {
                        terminal_change(key, json!(text));
                    } else {
                        set_string(b, &display(&terminal::value(key)));
                    }
                });
                field
            }
            Choice(_, _, choices) => {
                let p = popup(doc, rect(0.0, 0.0, 247.0, 28.0), &choices, &display(&value));
                bind(&p, move |b| {
                    let text = popup_value(b);
                    let value = if terminal::defaults(key).is_some_and(|v| v.is_number()) {
                        text.parse::<i64>().ok().map_or(Value::Null, |v| json!(v))
                    } else {
                        json!(text)
                    };
                    if !value.is_null() {
                        terminal_change(key, value);
                    }
                });
                p
            }
            Range(_, _, low, high) => {
                let choices: Vec<_> = (low..=high).map(|v| v.to_string()).collect();
                let p = popup(doc, rect(0.0, 0.0, 247.0, 28.0), &choices, &display(&value));
                bind(&p, move |b| {
                    if let Ok(n) = popup_value(b).parse::<i64>() {
                        terminal_change(key, json!(n));
                    }
                });
                p
            }
            Environment => button(
                doc,
                rect(0.0, 0.0, 160.0, 28.0),
                "Edit Environment…",
                |_| edit_environment(),
            ),
            Editor => {
                let choose = button(doc, rect(0.0, 0.0, 145.0, 28.0), "Choose App…", |_| {
                    choose_editor()
                });
                let clear = button(doc, rect(0.0, 0.0, 80.0, 28.0), "Default", |_| {
                    terminal::set("editor", None);
                    render();
                });
                enabled(&clear, !display(&value).is_empty());
                let _: () = message![&*choose, setToolTip: &*ns(if display(&value).is_empty() { "Reveal in Finder" } else { value.as_str().unwrap_or_default() })];
                layout::stack(&[(choose, 145.0, 28.0), (clear, 80.0, 28.0)], false, 8.0)
            }
            Heading(_) => unreachable!(),
        };
        accessible(&control, name);
        fields.push((caption, control));
    }
    if let Some(heading) = heading {
        y += layout::section(doc, y, Some(heading), &fields) + 12.0;
    }
    y
}

fn edit_environment() {
    let Some(window) = window() else { return };
    let alert = NSAlert::new(mtm());
    alert.setMessageText(&ns("Terminal environment"));
    alert.setInformativeText(&ns(
        "Enter one NAME=value per line. Values stay on this Mac and are excluded from Git Sync.",
    ));
    let scroll = make(class!(NSScrollView), rect(0.0, 0.0, 400.0, 180.0));
    let _: () = message![&*scroll, setHasVerticalScroller: true];
    let text = make(class!(NSTextView), rect(0.0, 0.0, 400.0, 180.0));
    let font: Retained<objc2_app_kit::NSFont> =
        message![class!(NSFont), monospacedSystemFontOfSize: 12.0_f64, weight: 0.0_f64];
    let _: () = message![&*text, setFont: &*font];
    let _: () = message![&*text, setString: &*ns(&display(&terminal::value("environment")))];
    let _: () = message![&*scroll, setDocumentView: &*text];
    let _: () = message![&*alert, setAccessoryView: &*scroll];
    alert.addButtonWithTitle(&ns("Save"));
    alert.addButtonWithTitle(&ns("Cancel"));
    let handler = RcBlock::new(move |result: isize| {
        if result != 1000 {
            return;
        }
        let text: Retained<NSString> = message![&*text, string];
        let value = text.to_string();
        if terminal::valid_environment(&value) {
            terminal_change("environment", json!(value));
        } else if let Some(status) = STATE.with_borrow(|s| s.status.clone()) {
            set_string(
                &status,
                "Invalid environment entry. Use NAME=value on each line.",
            );
        }
    });
    alert.beginSheetModalForWindow_completionHandler(&window, Some(&handler));
}

fn choose_editor() {
    let Some(window) = window() else { return };
    let panel = NSOpenPanel::openPanel(mtm());
    panel.setCanChooseDirectories(false);
    panel.setCanChooseFiles(true);
    panel.setDirectoryURL(Some(&NSURL::fileURLWithPath(&ns("/Applications"))));
    let types: Retained<objc2_foundation::NSArray<NSString>> =
        message![class!(NSArray), arrayWithObject: &*ns("app")];
    let _: () = message![&*panel, setAllowedFileTypes: &*types];
    let captured = panel.clone();
    let handler = RcBlock::new(move |result: isize| {
        if result != 1 {
            return;
        }
        let Some(path) = captured.URL().and_then(|u| u.path()) else {
            return;
        };
        let path = path.to_string();
        if PathBuf::from(&path)
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("app"))
        {
            terminal_change("editor", json!(path));
            render();
        }
    });
    panel.beginSheetModalForWindow_completionHandler(&window, &handler);
}

// Called only by the disposable packaged workspace fixture on the main thread.
pub(in crate::native) fn check_controls(path: &std::path::Path) -> bool {
    use objc2_app_kit::{NSButton, NSPopUpButton};
    fn controls() -> Vec<Retained<NSView>> {
        fn descendants(view: &NSView, found: &mut Vec<Retained<NSView>>) {
            for child in view.subviews().iter() {
                descendants(&child, found);
                found.push(child);
            }
        }
        let scroll = STATE
            .with_borrow(|s| s.scroll.clone())
            .expect("open settings");
        let doc: Retained<NSView> = message![&*scroll, documentView];
        let mut found = Vec::new();
        descendants(&doc, &mut found);
        found
    }
    fn button(title: &str) -> Retained<NSButton> {
        controls()
            .into_iter()
            .filter_map(|v| v.downcast::<NSButton>().ok())
            .find(|b| b.title().to_string() == title)
            .expect("settings button")
    }
    fn select(title: &str) -> bool {
        let Some(picker) = controls()
            .into_iter()
            .filter_map(|v| v.downcast::<NSPopUpButton>().ok())
            .find(|p| p.indexOfItemWithTitle(&ns(title)) >= 0)
        else {
            return false;
        };
        picker.selectItemWithTitle(&ns(title));
        // SAFETY: The popup owns the action and its target lives throughout this fixture.
        unsafe { picker.sendAction_to(picker.action(), picker.target().as_deref()) }
    }
    let Some(window) = window() else { return false };
    let Some(toolbar) = window.toolbar() else {
        return false;
    };
    let items = toolbar.items();
    if items.count() != PANES.len() || window.title().to_string() != "General" {
        return false;
    }
    for (item, (tag, name, _)) in items.iter().zip(PANES) {
        if item.image().is_none() || item.label().to_string() != name {
            return false;
        }
        let Some(action) = item.action() else {
            return false;
        };
        // SAFETY: These items and their target are retained by the settings fixture.
        let sent = unsafe {
            objc2_app_kit::NSApplication::sharedApplication(mtm()).sendAction_to_from(
                action,
                item.target().as_deref(),
                Some(&item),
            )
        };
        if !sent
            || STATE.with_borrow(|s| s.tab) != tag
            || window.title().to_string() != name
            || toolbar.selectedItemIdentifier().as_deref() != Some(&*ns(name))
        {
            return false;
        }
    }
    let changed = select("18") && terminal::config().contains("font-size = 18\n");
    terminal::reset();
    if !changed || !terminal::config().contains("font-size = 13\n") {
        return false;
    }
    let profiles = profiles::discover(path);
    if profiles.len() != 2 || profiles[0].name != "Work" {
        return false;
    }
    STATE.with_borrow_mut(|s| {
        s.tab = 2;
        s.profiles = Some(profiles);
    });
    render();
    if !button("Browsing history").isEnabled() || button("Bookmarks").isEnabled() {
        return false;
    }
    // SAFETY: The fixture owns the rendered controls and AppKit permits a nil sender.
    unsafe { button("Browsing history").performClick(None) };
    render();
    if button("Import").isEnabled() || !select("Default") || !button("Bookmarks").isEnabled() {
        return false;
    }
    // SAFETY: Reacquire each control after its predecessor rerenders the sheet.
    unsafe {
        button("Browsing history").performClick(None);
        button("Import").performClick(None);
    }
    let request = super::roam_settings_request();
    if request.is_null() {
        return false;
    }
    // SAFETY: The request stays alive until the next queue read on this thread.
    let bytes = unsafe { std::ffi::CStr::from_ptr(request) }.to_bytes();
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return false;
    };
    value["path"] == json!(path.join("Default")) && value["value"] == chrome_selection(false, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_chrome_import_tracks_selection_and_ignores_busy_requests() {
        let path = PathBuf::from("/fixture/Default");
        STATE.with_borrow_mut(|state| {
            state.profiles = Some(vec![profiles::ChromeProfile {
                name: "Work".into(),
                path: path.clone(),
                history: true,
                bookmarks: true,
            }]);
            state.displayed_profile = Some(path.clone());
            state.import_history = false;
            state.import_marks = false;
        });
        import_chrome();
        assert!(super::super::roam_settings_request().is_null());
        STATE.with_borrow_mut(|state| state.import_marks = true);
        super::super::SNAPSHOT.set(json!({"importing": true}));
        import_chrome();
        assert!(super::super::roam_settings_request().is_null());
        super::super::SNAPSHOT.set(Value::Null);
        import_chrome();
        let request = super::super::roam_settings_request();
        assert!(!request.is_null());
        // SAFETY: The queue retains this request until the next call on this thread.
        let bytes = unsafe { std::ffi::CStr::from_ptr(request) }.to_bytes();
        let actual: Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(
            actual,
            json!({
                "action":"chrome", "section":"startup", "path":path,
                "value":{"history":false,"bookmarks":true}
            })
        );
        assert!(super::super::roam_settings_request().is_null());
    }
}
