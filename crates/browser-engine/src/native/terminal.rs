//! Native terminal view and Ghostty embedding.
#[path = "terminal/ffi.rs"]
mod ffi;

use super::{emit, mtm, root, settings, surfaces};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Sel};
use objc2::{AnyThread, ClassType, DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAlert, NSBezelStyle, NSButton, NSControlBorderShape, NSEvent, NSMenu, NSMenuItem,
    NSPasteboard, NSPathControl, NSSearchField, NSSegmentedControl, NSTextField, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectView, NSWorkspace,
};
use objc2_foundation::{NSNotification, NSPoint, NSRange, NSRect, NSSize, NSString, NSURL};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU64, Ordering};

thread_local! {
    static APP: Cell<ffi::App> = const { Cell::new(null_mut()) };
    static INITIALIZED: Cell<bool> = const { Cell::new(false) };
    static VIEWS: RefCell<HashMap<i32, *const RoamTerminal>> = RefCell::new(HashMap::new());
    static LINKS: RefCell<HashMap<i32, String>> = RefCell::new(HashMap::new());
    static RETURN_TEXT: RefCell<CString> = RefCell::new(CString::default());
    static TEST_BOARD: RefCell<Option<Retained<NSPasteboard>>> = const { RefCell::new(None) };
    // Ghostty may retain the runtime callback table for the lifetime of the app.
    static CALLBACKS: ffi::RuntimeConfig = ffi::RuntimeConfig {
        userdata: null_mut(), supports_selection_clipboard: false,
        wakeup: Some(wake), action: Some(action), read: Some(read_clipboard),
        confirm: Some(confirm_clipboard), write: Some(write_clipboard), close: Some(closed), tmux: None,
    };
}

#[derive(Default)]
struct TerminalState {
    surface: Cell<ffi::Surface>,
    pane: Cell<i32>,
    speed: Cell<f64>,
    pixels: Cell<f64>,
    row: Cell<u64>,
    revision: Cell<u64>,
    scale: Cell<f64>,
    display: Cell<u32>,
    passthrough: Cell<bool>,
    exited: Cell<bool>,
    interpreting: Cell<bool>,
    clicked_link: Cell<bool>,
    matches: Cell<isize>,
    selected_match: Cell<isize>,
    presented: AtomicU64,
    directory: RefCell<String>,
    title: RefCell<String>,
    marked: RefCell<String>,
    committed: RefCell<Option<String>>,
    last_command: RefCell<String>,
    last_status: RefCell<String>,
    search: RefCell<Option<FindBar>>,
    escape_button: RefCell<Option<Retained<NSButton>>>,
}

#[derive(Clone)]
struct FindBar {
    view: Retained<NSView>,
    field: Retained<NSSearchField>,
    label: Retained<NSTextField>,
    navigation: Retained<NSSegmentedControl>,
    done: Retained<NSButton>,
}

define_class!(
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = TerminalState]
    struct RoamTerminal;

    impl RoamTerminal {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool { true }

        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool { true }

        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            let surface = self.ivars().surface.get();
            if !surface.is_null() {
            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe { ffi::ghostty_surface_set_focus(surface, true) }; }
            true
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> bool {
            let surface = self.ivars().surface.get();
            if !surface.is_null() {
            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe { ffi::ghostty_surface_set_focus(surface, false) }; }
            true
        }

        #[unsafe(method(viewDidChangeBackingProperties))]
        fn backing_changed(&self) {

            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe { let _: () = msg_send![super(self), viewDidChangeBackingProperties]; }
            self.resize();
        }

        #[unsafe(method(viewDidMoveToWindow))]
        fn moved_to_window(&self) {

            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe { let _: () = msg_send![super(self), viewDidMoveToWindow]; }
            self.observe_screen();
            self.resize();
        }

        #[unsafe(method(screenChanged:))]
        fn screen_changed(&self, _: &NSNotification) { self.resize(); }

        #[unsafe(method(requestTestRender:))]
        fn request_test_render(&self, _: Option<&AnyObject>) {
            let surface = self.ivars().surface.get();
            if !surface.is_null() {
            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe { ffi::ghostty_surface_request_render_with_token(surface, 1); } }
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {

            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe { let _: () = msg_send![super(self), setFrameSize: size]; }
            self.resize();
            self.layout_find();
            if let Some(button) = self.ivars().escape_button.borrow().as_ref() {
                button.setFrame(rect(8.0, 8.0, 180.0, 28.0));
            }
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {

            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe {
                let _: () = msg_send![super(self), updateTrackingAreas];
                // AppKit removes tracking areas when their owning view is destroyed.
                let areas: Retained<objc2_foundation::NSArray<objc2_app_kit::NSTrackingArea>> =
                    msg_send![self, trackingAreas];
                for area in areas.iter() {
                    let owner: Option<Retained<AnyObject>> = msg_send![&*area, owner];
                    if owner.as_deref().is_some_and(|o| std::ptr::eq(o as *const _ as *const (), self as *const _ as *const ())) {
                        let _: () = msg_send![self, removeTrackingArea: &*area];
                    }
                }
                let area: Retained<objc2_app_kit::NSTrackingArea> = msg_send![
                    objc2_app_kit::NSTrackingArea::alloc(),
                    initWithRect: rect(0.0, 0.0, 0.0, 0.0),
                    options: (0x02usize | 0x20 | 0x200),
                    owner: self,
                    userInfo: null::<AnyObject>()
                ];
                let _: () = msg_send![self, addTrackingArea: &*area];
            }
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) { self.move_mouse(event); }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            self.first_responder();
            self.move_mouse(event);
            let surface = self.ivars().surface.get();
            if !surface.is_null() {
            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe { ffi::ghostty_surface_mouse_button(surface, 1, 1, mods(event)); } }
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) { self.move_mouse(event); }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            self.move_mouse(event);
            let surface = self.ivars().surface.get();
            if surface.is_null() { return; }
            self.ivars().clicked_link.set(false);

            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe { ffi::ghostty_surface_mouse_button(surface, 0, 1, mods(event)); }
            if !self.ivars().clicked_link.get() && mods(event) == 8 &&
                !
                // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
                unsafe { ffi::ghostty_surface_has_selection(surface) } {
                let mut word = empty_text();
                if
                // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
                unsafe { ffi::ghostty_surface_quicklook_word(surface, &mut word) } {
                    let value =
                    // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
                    unsafe { bytes_string(word.text, word.text_len) };

                    // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
                    unsafe { ffi::ghostty_surface_free_text(surface, &mut word); }
                    if value.contains('/') || value.contains('.') { self.open_link(&value); }
                }
            }
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            self.move_mouse(event);
            let surface = self.ivars().surface.get();
            if !surface.is_null() &&
            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe { ffi::ghostty_surface_mouse_captured(surface) } {

                // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
                unsafe { ffi::ghostty_surface_mouse_button(surface, 1, 2, mods(event)); }
                return;
            }
            self.context_menu(event);
        }

        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, event: &NSEvent) {
            let surface = self.ivars().surface.get();
            if !surface.is_null() &&
            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe { ffi::ghostty_surface_mouse_captured(surface) } {

                // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
                unsafe { ffi::ghostty_surface_mouse_button(surface, 0, 2, mods(event)); }
            }
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let surface = self.ivars().surface.get();
            if surface.is_null() { return; }
            let precise: bool =
            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe { msg_send![event, hasPreciseScrollingDeltas] };
            let x: f64 =
            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe { msg_send![event, scrollingDeltaX] };
            let y: f64 =
            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe { msg_send![event, scrollingDeltaY] };
            if precise && y != 0.0 && !
            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe { ffi::ghostty_surface_mouse_captured(surface) }
                && !
                // SAFETY: The receiver is live and the selector arguments match the AppKit API.
                unsafe { ffi::ghostty_surface_is_alternate_screen(surface) } && self.scroll_history(y) { return; }
            let phase: usize =
            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe { msg_send![event, momentumPhase] };
            let momentum = match phase { 1 => 1, 2 => 2, 4 => 3, 8 => 4, 16 => 5, 32 => 6, _ => 0 };
            let scale = if precise { self.ivars().scale.get() } else { 1.0 };

            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe { ffi::ghostty_surface_mouse_scroll(surface, x * scale, y * scale, (momentum << 1) | i32::from(precise)); }
        }

        #[unsafe(method(copy:))]
        fn copy(&self, _: Option<&AnyObject>) { self.run("copy_to_clipboard"); }
        #[unsafe(method(paste:))]
        fn paste(&self, _: Option<&AnyObject>) { self.run("paste_from_clipboard"); }
        #[unsafe(method(selectAll:))]
        fn select_all(&self, _: Option<&AnyObject>) { self.run("select_all"); }
        #[unsafe(method(togglePass:))]
        fn toggle_pass_action(&self, _: Option<&AnyObject>) { self.toggle_pass(); }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) { self.send_key_down(event); }

        #[unsafe(method(keyUp:))]
        fn key_up(&self, event: &NSEvent) {
            let surface = self.ivars().surface.get();
            if surface.is_null() { return; }
            let keycode: u16 =
            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe { msg_send![event, keyCode] };

            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe { ffi::ghostty_surface_key(surface, ffi::Key {
                action: 0, mods: mods(event), consumed_mods: 0, keycode: keycode.into(),
                text: null(), unshifted_codepoint: 0, composing: false
            }); }
        }

        #[unsafe(method(controlTextDidChange:))]
        fn search_changed(&self, _: &NSNotification) {
            let search = self.ivars().search.borrow().clone();
            if let Some(search) = search && !search_marked(&search.field) {
                search.navigation.setEnabled(false);
                search.label.setStringValue(&NSString::from_str(""));
                self.ivars().matches.set(0);
                self.ivars().selected_match.set(-1);
                self.cancel_search_submission();
                let text = search.field.stringValue().to_string();
                if text.is_empty() || text.chars().count() >= 3 {
                    self.send_search();
                } else {
                    // SAFETY: The selector takes one object argument and runs on the main thread.
                    unsafe {
                        let _: () = msg_send![self, performSelector: objc2::sel!(submitSearch:),
                            withObject: null::<AnyObject>(), afterDelay: 0.3f64];
                    }
                }
            }
        }

        #[unsafe(method(submitSearch:))]
        fn submit_search(&self, _: Option<&AnyObject>) {
            self.send_search();
        }

        #[unsafe(method(navigateSearch:))]
        fn navigate_search(&self, sender: &NSSegmentedControl) {
            match sender.selectedSegment() {
                0 => self.run("navigate_search:previous"),
                1 => self.run("navigate_search:next"),
                _ => {}
            }
        }

        #[unsafe(method(closeSearch:))]
        fn close_search(&self, _: Option<&AnyObject>) {
            self.finish_search();
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn search_command(&self, _: &AnyObject, editor: &AnyObject, command: Sel) -> objc2::runtime::Bool {
            // SAFETY: AppKit supplies the field editor, which implements hasMarkedText.
            let marked: objc2::runtime::Bool = unsafe { msg_send![editor, hasMarkedText] };
            if marked.as_bool() { return objc2::runtime::Bool::new(false); }
            if command == objc2::sel!(cancelOperation:) {
                let empty = self.ivars().search.borrow().as_ref()
                    .is_none_or(|search| search.field.stringValue().length() == 0);
                if empty { self.finish_search(); } else { self.first_responder(); }
                return objc2::runtime::Bool::new(true);
            }
            if command == objc2::sel!(insertNewline:) || command == objc2::sel!(insertLineBreak:) {
                let app: Retained<AnyObject> =
                // SAFETY: The receiver is live and the selector arguments match the AppKit API.
                unsafe { msg_send![AnyClass::get(c"NSApplication").unwrap(), sharedApplication] };
                let event: Option<Retained<NSEvent>> =
                // SAFETY: The receiver is live and the selector arguments match the AppKit API.
                unsafe { msg_send![&*app, currentEvent] };
                let shift = event.as_deref().is_some_and(|e| mods(e) & 1 != 0);
                self.run(if shift { "navigate_search:previous" } else { "navigate_search:next" });
                return objc2::runtime::Bool::new(true);
            }
            objc2::runtime::Bool::new(false)
        }

        #[unsafe(method(directoryPathAction:))]
        fn directory_path_action(&self, path: &NSPathControl) {
            if let Some(item) = path.clickedPathItem() && let Some(url) = item.URL() {
                workspace_open(&url);
            }
        }

        #[unsafe(method(directoryAction:))]
        fn directory_action(&self, item: &NSMenuItem) {
            let tag: isize =
            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe { msg_send![item, tag] };
            match tag {
                1 => { let url = file_url(&self.ivars().directory.borrow()); workspace_open(&url); }
                2 => { let _ = write_board(&self.ivars().directory.borrow()); }
                3 => self.run("jump_to_prompt:-1"),
                4 => self.select_output(),
                5 => self.copy_last(),
                6 => self.toggle_pass(),
                _ => {}
            }
        }

        #[unsafe(method(showDirectory:))]
        fn show_directory(&self, _: Option<&AnyObject>) {
            let menu = self.directory_menu();

            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe { let _: () = msg_send![&*menu, popUpMenuPositioningItem: null::<NSMenuItem>(),
                atLocation: mouse_location(), inView: null::<NSView>()]; }
        }
    }

    // SAFETY: The view maintains marked and committed text and supplies the IME geometry.
    unsafe impl NSTextInputClient for RoamTerminal {
        #[unsafe(method(insertText:replacementRange:))]
        unsafe fn insert_text_replacement_range(&self, value: &AnyObject, _: NSRange) {
            self.unmark_text();
            let text = object_string(value);
            *self.ivars().committed.borrow_mut() = Some(text.clone());
            if !self.ivars().interpreting.get() { self.input(&text); }
        }

        #[unsafe(method(doCommandBySelector:))]
        unsafe fn do_command_by_selector(&self, _: Sel) {}

        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        unsafe fn set_marked_text_selected_range_replacement_range(&self, value: &AnyObject, _: NSRange, _: NSRange) {
            let text = object_string(value);
            self.ivars().marked.borrow_mut().clone_from(&text);
            let surface = self.ivars().surface.get();
            if !surface.is_null() {
                let text = cstring(&text);

                // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
                unsafe { ffi::ghostty_surface_preedit(surface, text.as_ptr(), text.as_bytes().len()); }
            }
        }

        #[unsafe(method(unmarkText))]
        fn unmark_text_method(&self) { self.unmark_text(); }

        #[unsafe(method(selectedRange))]
        fn selected_range(&self) -> NSRange { NSRange::new(usize::MAX, 0) }

        #[unsafe(method(markedRange))]
        fn marked_range(&self) -> NSRange {
            let length = self.ivars().marked.borrow().encode_utf16().count();
            NSRange::new(if length == 0 { usize::MAX } else { 0 }, length)
        }

        #[unsafe(method(hasMarkedText))]
        fn has_marked_text_method(&self) -> bool { !self.ivars().marked.borrow().is_empty() }

        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        unsafe fn attributed_substring_for_proposed_range_actual_range(&self, _: NSRange, _: *mut NSRange)
            -> Option<Retained<objc2_foundation::NSAttributedString>> { None }

        #[unsafe(method_id(validAttributesForMarkedText))]
        fn valid_attributes_for_marked_text(&self) -> Retained<objc2_foundation::NSArray<objc2_foundation::NSAttributedStringKey>> {
            objc2_foundation::NSArray::new()
        }

        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        unsafe fn first_rect_for_character_range_actual_range(&self, _: NSRange, _: *mut NSRange) -> NSRect {
            let (mut x, mut y, mut w, mut h) = (0.0, 0.0, 0.0, 0.0);
            let surface = self.ivars().surface.get();
            if !surface.is_null() {
            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe { ffi::ghostty_surface_ime_point(surface, &mut x, &mut y, &mut w, &mut h); } }
            let local = self.convertRect_toView(rect(x, y, w, h), None);
            self.window().map_or(local, |window| window.convertRectToScreen(local))
        }

        #[unsafe(method(characterIndexForPoint:))]
        fn character_index_for_point(&self, _: NSPoint) -> usize { usize::MAX }
    }
);

use objc2_app_kit::NSTextInputClient;

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}
fn cstring(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}
fn empty_text() -> ffi::Text {
    ffi::Text {
        tl_px_x: 0.0,
        tl_px_y: 0.0,
        offset_start: 0,
        offset_len: 0,
        text: null(),
        text_len: 0,
    }
}
unsafe fn bytes_string(ptr: *const c_char, len: usize) -> String {
    if ptr.is_null() || len == 0 {
        return String::new();
    }
    String::from_utf8_lossy(
        // SAFETY: Ghostty supplies this buffer and length until it is released.
        unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) },
    )
    .into_owned()
}
fn object_string(value: &AnyObject) -> String {
    let is_string: bool =
    // SAFETY: The receiver is live and the selector arguments match the AppKit API.
    unsafe { msg_send![value, isKindOfClass: NSString::class()] };
    if is_string {
        // The class check above establishes the NSString layout.

        // SAFETY: The receiver is live and the selector arguments match the AppKit API.
        unsafe { &*(value as *const AnyObject as *const NSString) }.to_string()
    } else {
        let string: Option<Retained<NSString>> =
        // SAFETY: The receiver is live and the selector arguments match the AppKit API.
        unsafe { msg_send![value, string] };
        string.map_or_else(String::new, |s| s.to_string())
    }
}
fn mods(event: &NSEvent) -> u32 {
    let flags: usize =
    // SAFETY: The receiver is live and the selector arguments match the AppKit API.
    unsafe { msg_send![event, modifierFlags] };
    ((flags & (1 << 17) != 0) as u32)
        | (((flags & (1 << 18) != 0) as u32) << 1)
        | (((flags & (1 << 19) != 0) as u32) << 2)
        | (((flags & (1 << 20) != 0) as u32) << 3)
}
fn mouse_location() -> NSPoint {
    // SAFETY: The receiver is live and the selector arguments match the AppKit API.
    unsafe { msg_send![NSEvent::class(), mouseLocation] }
}
fn checking() -> bool {
    std::env::var_os("ROAM_CHECK_M10").is_some() && std::env::var_os("ROAM_CHECK_URL").is_some()
}
fn board() -> Retained<NSPasteboard> {
    if !checking() {
        return NSPasteboard::generalPasteboard();
    }
    TEST_BOARD.with(|b| {
        b.borrow_mut()
            .get_or_insert_with(NSPasteboard::pasteboardWithUniqueName)
            .clone()
    })
}
fn board_string() -> Option<String> {
    board()
        .stringForType(&NSString::from_str("public.utf8-plain-text"))
        .map(|s| s.to_string())
}
fn write_board(value: &str) -> bool {
    let board = board();
    board.clearContents();
    board.setString_forType(
        &NSString::from_str(value),
        &NSString::from_str("public.utf8-plain-text"),
    )
}
fn file_url(path: &str) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(path))
}
fn workspace_open(url: &NSURL) {
    NSWorkspace::sharedWorkspace().openURL(url);
}

fn search_marked(field: &NSSearchField) -> bool {
    field.currentEditor().is_some_and(|editor| {
        // SAFETY: AppKit's field editor implements hasMarkedText.
        let marked: objc2::runtime::Bool = unsafe { msg_send![&*editor, hasMarkedText] };
        marked.as_bool()
    })
}

impl RoamTerminal {
    fn move_mouse(&self, event: &NSEvent) {
        let surface = self.ivars().surface.get();
        if surface.is_null() {
            return;
        }
        let point: NSPoint =
        // SAFETY: The receiver is live and the selector arguments match the AppKit API.
        unsafe { msg_send![event, locationInWindow] };
        let mut point = self.convertPoint_fromView(point, None);
        if self.current_offset() {
            point.y += self.ivars().pixels.get() / self.ivars().scale.get().max(1.0);
        }

        // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
        unsafe {
            ffi::ghostty_surface_mouse_pos(surface, point.x, point.y, mods(event));
        }
    }

    fn send_key_down(&self, event: &NSEvent) {
        let surface = self.ivars().surface.get();
        if surface.is_null() {
            return;
        }
        let modifiers = mods(event);
        let keycode: u16 =
        // SAFETY: The receiver is live and the selector arguments match the AppKit API.
        unsafe { msg_send![event, keyCode] };
        if !self.ivars().passthrough.get() && modifiers == 8 {
            match keycode {
                8 if
                // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
                unsafe { ffi::ghostty_surface_has_selection(surface) } => {
                    self.run("copy_to_clipboard");
                    return;
                }
                9 => {
                    self.run("paste_from_clipboard");
                    return;
                }
                0 => {
                    self.run("select_all");
                    return;
                }
                3 => {
                    self.find("");
                    return;
                }
                _ => {}
            }
        }
        if keycode == 36 && self.ivars().marked.borrow().is_empty() {
            self.capture_command();
        }
        let composing = !self.ivars().marked.borrow().is_empty();
        self.ivars().committed.borrow_mut().take();
        self.ivars().interpreting.set(true);
        if modifiers & 10 == 0 {
            // SAFETY: The pointer is valid under the AppKit or Ghostty callback lifetime.
            unsafe {
                let events: Retained<objc2_foundation::NSArray<NSEvent>> =
                    objc2_foundation::NSArray::from_slice(&[event]);
                let _: () = msg_send![self, interpretKeyEvents: &*events];
            }
        }
        self.ivars().interpreting.set(false);
        if !self.ivars().marked.borrow().is_empty() {
            return;
        }
        let committed = self.ivars().committed.borrow().clone();
        if composing {
            if let Some(text) = committed {
                self.input(&text);
            }
            return;
        }
        let characters: Option<Retained<NSString>> =
        // SAFETY: The receiver is live and the selector arguments match the AppKit API.
        unsafe { msg_send![event, characters] };
        let text =
            committed.unwrap_or_else(|| characters.map_or_else(String::new, |s| s.to_string()));
        let base: Option<Retained<NSString>> =

            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe { msg_send![event, charactersByApplyingModifiers: 0usize] };
        let base = base
            .and_then(|s| s.to_string().chars().next())
            .map_or(0, |c| c as u32);
        let first = text.chars().next().map_or(0, |c| c as u32);
        let text = cstring(&text);
        let repeat: bool =
        // SAFETY: The receiver is live and the selector arguments match the AppKit API.
        unsafe { msg_send![event, isARepeat] };
        let key = ffi::Key {
            action: if repeat { 2 } else { 1 },
            mods: modifiers,
            consumed_mods: modifiers & 1,
            keycode: u32::from(keycode),
            text: if first >= 32 && first != 127 && !(0xf700..=0xf8ff).contains(&first) {
                text.as_ptr()
            } else {
                null()
            },
            unshifted_codepoint: base,
            composing: false,
        };

        // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
        unsafe {
            ffi::ghostty_surface_key(surface, key);
        }
    }
}

impl RoamTerminal {
    fn new_view(pane: i32, directory: String) -> Retained<Self> {
        let state = TerminalState {
            pane: Cell::new(pane),
            speed: Cell::new(settings::terminal_scroll_speed()),
            directory: RefCell::new(directory),
            ..Default::default()
        };
        let this = Self::alloc(mtm()).set_ivars(state);
        // NSView's designated initializer initializes the superclass.

        // SAFETY: The receiver is live and the selector arguments match the AppKit API.
        unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 640.0, 400.0)] }
    }
    fn observe_screen(&self) {
        // SAFETY: The receiver is live and the selector arguments match the AppKit API.
        unsafe {
            let center: Retained<AnyObject> = msg_send![
                AnyClass::get(c"NSNotificationCenter").unwrap(),
                defaultCenter
            ];
            let _: () = msg_send![&*center, removeObserver: self, name: &*NSString::from_str("NSWindowDidChangeScreenNotification"), object: null::<AnyObject>()];
            if let Some(window) = self.window() {
                let _: () = msg_send![&*center, addObserver: self, selector: objc2::sel!(screenChanged:),
                    name: &*NSString::from_str("NSWindowDidChangeScreenNotification"), object: &*window];
            }
        }
    }
    fn first_responder(&self) {
        if let Some(window) = self.window() {
            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe {
                let _: bool = msg_send![&*window, makeFirstResponder: self];
            }
        }
    }
    fn resize(&self) {
        let surface = self.ivars().surface.get();
        let Some(window) = self.window() else {
            return;
        };
        if surface.is_null() {
            return;
        }
        let scale = window.backingScaleFactor();
        if self.ivars().scale.replace(scale) != scale {
            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe {
                ffi::ghostty_surface_set_content_scale(surface, scale, scale);
            }
        }
        self.ivars().pixels.set(0.0);
        let bounds = self.bounds();

        // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
        unsafe {
            ffi::ghostty_surface_set_size(
                surface,
                (bounds.size.width * scale).round().max(1.0) as u32,
                (bounds.size.height * scale).round().max(1.0) as u32,
            );
            let screen: Option<Retained<AnyObject>> = msg_send![&*window, screen];
            if let Some(screen) = screen {
                let info: Retained<AnyObject> = msg_send![&*screen, deviceDescription];
                let key = NSString::from_str("NSScreenNumber");
                let number: Option<Retained<AnyObject>> = msg_send![&*info, objectForKey: &*key];
                if let Some(number) = number {
                    let display: u32 = msg_send![&*number, unsignedIntValue];
                    if display != 0 && self.ivars().display.replace(display) != display {
                        ffi::ghostty_surface_set_display_id(surface, display);
                    }
                }
            }
            ffi::ghostty_surface_refresh(surface);
        }
    }
    fn layout_find(&self) {
        let search = self.ivars().search.borrow().clone();
        if let Some(search) = search {
            // Reserve room for the pane's zoom control when it is present.
            let inset = if super::toolbar::pane_zoom()
                && self.window().as_deref().map(|w| w as *const _)
                    == root().window().as_deref().map(|w| w as *const _)
            {
                56.0
            } else {
                10.0
            };
            let right = (self.bounds().size.width - inset).max(0.0);
            let width = 560.0_f64.min(right);
            let compact = width < 380.0;
            let height = if compact { 76.0 } else { 44.0 };
            search
                .view
                .setFrame(rect(right - width, 0.0, width, height));
            let done_width = 56.0_f64.min(width * 0.30);
            let done = rect(
                (width - 10.0 - done_width).max(0.0),
                height - 36.0,
                done_width,
                28.0,
            );
            let nav_right = if compact {
                width - 10.0
            } else {
                done.origin.x - 8.0
            };
            let nav_width = 72.0_f64.min((nav_right * 0.48).max(0.0));
            let nav = rect(nav_right - nav_width, 8.0, nav_width, 28.0);
            let label_width = 92.0_f64.min((nav.origin.x - 18.0).max(0.0));
            let label = rect(nav.origin.x - 8.0 - label_width, 13.0, label_width, 18.0);
            let field_right = if compact {
                done.origin.x - 8.0
            } else {
                label.origin.x - 8.0
            };
            let field_width = 300.0_f64.min((field_right - 10.0).max(0.0));
            search.field.setFrame(rect(
                field_right - field_width,
                height - 35.0,
                field_width,
                26.0,
            ));
            search.label.setFrame(label);
            search.navigation.setFrame(nav);
            search.done.setFrame(done);
        }
    }
    fn current_offset(&self) -> bool {
        let surface = self.ivars().surface.get();
        if surface.is_null() {
            return false;
        }
        let mut bar = ffi::Scrollbar::default();
        if !
        // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
        unsafe { ffi::ghostty_surface_scrollbar(surface, &mut bar) }
            || bar.offset != self.ivars().row.get()
            || bar.revision != self.ivars().revision.get()
        {
            self.ivars().pixels.set(0.0);
        }
        self.ivars().pixels.get() != 0.0
    }
    fn scroll_history(&self, points: f64) -> bool {
        let surface = self.ivars().surface.get();
        if surface.is_null() {
            return false;
        }
        let mut bar = ffi::Scrollbar::default();
        if !
        // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
        unsafe { ffi::ghostty_surface_scrollbar(surface, &mut bar) }
            || bar.total <= bar.len
        {
            return false;
        }
        let height = f64::from(
            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe { ffi::ghostty_surface_size(surface) }.cell_height_px,
        );
        if height == 0.0 {
            return false;
        }
        if bar.offset != self.ivars().row.get() || bar.revision != self.ivars().revision.get() {
            self.ivars().pixels.set(0.0);
        }
        let end = (bar.total - bar.len) as f64 * height;
        let current = bar.offset as f64 * height + self.ivars().pixels.get();
        let next = (current - points * self.ivars().scale.get() * self.ivars().speed.get())
            .clamp(0.0, end);
        if next == current {
            return true;
        }
        let row = (next / height).floor() as u64;
        let pixels = next - row as f64 * height;
        if !
        // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
        unsafe {
            ffi::ghostty_surface_scroll_to_row_pixel_if_revision(
                surface,
                row,
                pixels as f32,
                bar.revision,
                &mut bar,
            )
        } {
            return false;
        }
        self.ivars().pixels.set(pixels);
        self.ivars().row.set(bar.offset);
        self.ivars().revision.set(bar.revision);
        true
    }
    fn run(&self, action: &str) {
        let surface = self.ivars().surface.get();
        if !surface.is_null() {
            let action = cstring(action);

            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe {
                ffi::ghostty_surface_binding_action(
                    surface,
                    action.as_ptr(),
                    action.as_bytes().len(),
                );
            }
        }
    }
    fn input(&self, text: &str) {
        let surface = self.ivars().surface.get();
        if !surface.is_null() {
            let text = cstring(text);

            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe {
                ffi::ghostty_surface_text_input(surface, text.as_ptr(), text.as_bytes().len());
            }
        }
    }
    fn unmark_text(&self) {
        self.ivars().marked.borrow_mut().clear();
        let surface = self.ivars().surface.get();
        if !surface.is_null() {
            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe {
                ffi::ghostty_surface_preedit(surface, null(), 0);
            }
        }
    }
    fn cancel_search_submission(&self) {
        // SAFETY: NSObject cancels pending requests for this live receiver and selector.
        unsafe {
            let _: () = msg_send![AnyClass::get(c"NSObject").unwrap(),
                cancelPreviousPerformRequestsWithTarget: self, selector: objc2::sel!(submitSearch:),
                object: null::<AnyObject>()];
        }
    }
    fn send_search(&self) {
        let search = self.ivars().search.borrow().clone();
        if let Some(search) = search {
            self.run(&format!("search:{}", search.field.stringValue()));
        }
    }
    fn finish_search(&self) {
        self.cancel_search_submission();
        self.run("end_search");
        self.hide_search();
        self.first_responder();
    }
    fn hide_search(&self) {
        self.cancel_search_submission();
        let search = self.ivars().search.borrow_mut().take();
        if let Some(search) = search {
            search.view.removeFromSuperview();
        }
        self.ivars().matches.set(0);
        self.ivars().selected_match.set(-1);
    }
    fn update_search_results(&self) {
        let Some(search) = self.ivars().search.borrow().clone() else {
            return;
        };
        let total = self.ivars().matches.get();
        let selected = self.ivars().selected_match.get();
        let text = if search.field.stringValue().length() == 0 {
            String::new()
        } else if total == 0 {
            "No results".into()
        } else if selected >= 0 && selected < total {
            format!("{} of {total}", selected + 1)
        } else {
            format!("{total} {}", if total == 1 { "match" } else { "matches" })
        };
        search.label.setStringValue(&NSString::from_str(&text));
        search.navigation.setEnabled(total > 0);
    }
    fn find(&self, text: &str) {
        let existing = self.ivars().search.borrow().clone();
        let search = if let Some(search) = existing {
            search
        } else {
            let material =
                NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm()), NSRect::ZERO);
            material.setMaterial(NSVisualEffectMaterial::HeaderView);
            material.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
            let view: Retained<NSView> = material.into_super();
            view.setWantsLayer(true);
            if let Some(layer) = view.layer() {
                layer.setZPosition(40.0);
            }
            let field = NSSearchField::new(mtm());
            let label = super::find::result_label();
            let navigation = super::find::navigation();
            let done = NSButton::new(mtm());
            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe {
                let _: () = msg_send![&*field, setDelegate: self];
                let _: () = msg_send![&*field, setPlaceholderString: &*NSString::from_str("Find in Terminal")];
                let _: () = msg_send![&*field, setAccessibilityLabel: &*NSString::from_str("Find in Terminal")];
                navigation.setTarget(Some(self));
                navigation.setAction(Some(objc2::sel!(navigateSearch:)));
                done.setTarget(Some(self));
                done.setAction(Some(objc2::sel!(closeSearch:)));
            }
            field.setRecentsAutosaveName(None);
            done.setTitle(&NSString::from_str("Done"));
            done.setToolTip(Some(&NSString::from_str("Close Find (Esc)")));
            done.setBezelStyle(NSBezelStyle::Glass);
            done.setBorderShape(NSControlBorderShape::Capsule);
            view.addSubview(&field);
            view.addSubview(&label);
            view.addSubview(&navigation);
            view.addSubview(&done);
            let search = FindBar {
                view,
                field,
                label,
                navigation,
                done,
            };
            self.addSubview(&search.view);
            *self.ivars().search.borrow_mut() = Some(search.clone());
            self.layout_find();
            search
        };
        if !text.is_empty() || search.field.stringValue().length() == 0 {
            search.field.setStringValue(&NSString::from_str(text));
            self.cancel_search_submission();
            self.run(&format!("search:{text}"));
        }
        if let Some(window) = self.window() {
            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe {
                let _: bool = msg_send![&*window, makeFirstResponder: &*search.field];
                search.field.selectText(None);
            }
        }
    }
    fn toggle_pass(&self) {
        let active = !self.ivars().passthrough.get();
        self.ivars().passthrough.set(active);
        let existing = self.ivars().escape_button.borrow().clone();
        let button = if let Some(button) = existing {
            button
        } else {
            let button: Retained<NSButton> =
            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe {
                msg_send![NSButton::class(),
                buttonWithTitle: &*NSString::from_str("Exit Passthrough  ⌃⇧Esc"),
                target: self, action: objc2::sel!(togglePass:)]
            };
            button.setFrame(rect(8.0, 8.0, 180.0, 28.0));
            self.addSubview(&button);
            *self.ivars().escape_button.borrow_mut() = Some(button.clone());
            button
        };
        button.setHidden(!active);
        self.first_responder();
    }
    fn capture_command(&self) {
        let surface = self.ivars().surface.get();
        let mut input = ffi::PromptInput::default();
        if
        // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
        unsafe { ffi::ghostty_surface_prompt_input(surface, &mut input) }
            && input.length != 0
            &&
            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe { ffi::ghostty_surface_select_prompt_input(surface, 0, input.length) }
        {
            let mut value = empty_text();
            if
            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe { ffi::ghostty_surface_read_selection(surface, &mut value) } {
                *self.ivars().last_command.borrow_mut() =

                    // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
                    unsafe { bytes_string(value.text, value.text_len) };

                // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
                unsafe {
                    ffi::ghostty_surface_free_text(surface, &mut value);
                }
            }

            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe {
                ffi::ghostty_surface_clear_selection(surface);
            }
        }
    }
    fn contents(&self) -> String {
        let surface = self.ivars().surface.get();
        if surface.is_null() {
            return String::new();
        }
        let range = ffi::Selection {
            top_left: ffi::Point {
                tag: 2,
                coord: 1,
                x: 0,
                y: 0,
            },
            bottom_right: ffi::Point {
                tag: 2,
                coord: 2,
                x: 0,
                y: 0,
            },
            rectangle: false,
        };
        let mut result = empty_text();
        if !
        // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
        unsafe { ffi::ghostty_surface_read_text(surface, range, &mut result) }
        {
            return String::new();
        }
        let value =
        // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
        unsafe { bytes_string(result.text, result.text_len) };

        // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
        unsafe {
            ffi::ghostty_surface_free_text(surface, &mut result);
        }
        value
    }
    fn copy_last(&self) {
        let command = self.ivars().last_command.borrow();
        if command.is_empty() {
            objc2_app_kit::NSBeep();
            return;
        }
        write_board(&command);
    }
    fn select_output(&self) {
        let surface = self.ivars().surface.get();
        let command = self.ivars().last_command.borrow().clone();
        if surface.is_null() || command.is_empty() {
            return;
        }
        let contents = self.contents();
        let rows: Vec<_> = contents.split('\n').collect();
        let mut last = rows.len().saturating_sub(1);
        while last > 0 && rows[last].is_empty() {
            last -= 1;
        }
        for i in (0..last).rev() {
            if rows[i].contains(&command) {
                if i + 1 < last {
                    // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
                    unsafe {
                        ffi::ghostty_surface_select_screen_rows(
                            surface,
                            (i + 1) as u32,
                            (last - 1) as u32,
                        );
                    }
                }
                return;
            }
        }
    }
    fn directory_menu(&self) -> Retained<NSMenu> {
        let menu = NSMenu::new(mtm());
        menu.setAutoenablesItems(false);
        let directory = self.ivars().directory.borrow().clone();
        let heading = add_label(&menu, "Working Directory");
        heading.setEnabled(true);
        let container = NSView::initWithFrame(NSView::alloc(mtm()), rect(0.0, 0.0, 360.0, 30.0));
        let path =
            NSPathControl::initWithFrame(NSPathControl::alloc(mtm()), rect(12.0, 2.0, 336.0, 26.0));
        path.setURL(Some(&file_url(&directory)));
        path.setToolTip(Some(&NSString::from_str(&directory)));
        // SAFETY: The terminal remains alive while the menu is displayed.
        unsafe {
            path.setTarget(Some(self));
            path.setAction(Some(objc2::sel!(directoryPathAction:)));
            let _: () =
                msg_send![&*path, setAccessibilityLabel: &*NSString::from_str("Working Directory")];
        }
        container.addSubview(&path);
        heading.setView(Some(&container));
        for (index, label) in [
            "Show in Finder",
            "Copy Path",
            "Previous Prompt",
            "Select Last Output",
            "Copy Last Command",
            "Toggle Passthrough",
        ]
        .iter()
        .enumerate()
        {
            let index = index + 1;
            let item: Retained<NSMenuItem> =
            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe {
                msg_send![&*menu,
                addItemWithTitle: &*NSString::from_str(label),
                action: Some(objc2::sel!(directoryAction:)),
                keyEquivalent: &*NSString::from_str("")]
            };

            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe {
                let _: () = msg_send![&*item, setTarget: self];
            }
            item.setTag(index as isize);
        }
        if let Some(pid) = self.pid()
            && let Some(name) = process_name(pid)
        {
            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe {
                let _: () = msg_send![&*menu, addItem: &*separator()];
            }
            let status = self.ivars().last_status.borrow();
            let text = if status.is_empty() {
                format!("{name}  ·  PID {pid}")
            } else {
                format!("{name}  ·  PID {pid}  ·  {status}")
            };
            add_label(&menu, &text).setEnabled(false);
        }
        menu
    }
    fn context_menu(&self, event: &NSEvent) {
        let menu = NSMenu::new(mtm());
        menu.setAutoenablesItems(false);
        for (label, action) in [
            ("Copy", objc2::sel!(copy:)),
            ("Paste", objc2::sel!(paste:)),
            ("Select All", objc2::sel!(selectAll:)),
        ] {
            let item: Retained<NSMenuItem> =
            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe {
                msg_send![&*menu, addItemWithTitle: &*NSString::from_str(label),
                action: action, keyEquivalent: &*NSString::from_str("")]
            };

            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe {
                let _: () = msg_send![&*item, setTarget: self];
            }
            if label == "Copy" {
                let surface = self.ivars().surface.get();

                // SAFETY: The receiver is live and the selector arguments match the AppKit API.
                unsafe {
                    let _: () = msg_send![&*item, setEnabled: objc2::runtime::Bool::new(!surface.is_null() && ffi::ghostty_surface_has_selection(surface))];
                }
            }
        }
        menu.addItem(&separator());
        let pane = self.ivars().pane.get();
        surfaces::pane_item(&menu, pane, 111, "Find in Terminal…", "magnifyingglass");
        surfaces::pane_item(&menu, pane, 112, "Clear Terminal", "eraser");
        surfaces::pane_item(&menu, pane, 133, "Open Agent Here", "sparkles");
        let shell = add_label(&menu, "Shell");
        shell.setSubmenu(Some(&self.directory_menu()));
        surfaces::append_pane_actions(&menu, pane);
        NSMenu::popUpContextMenu_withEvent_forView(&menu, event, self);
    }
    fn pid(&self) -> Option<i32> {
        let surface = self.ivars().surface.get();
        if surface.is_null() {
            return None;
        }
        let pid =
        // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
        unsafe { ffi::ghostty_surface_foreground_pid(surface) };
        i32::try_from(pid).ok().filter(|pid| *pid > 0)
    }
    fn open_link(&self, value: &str) {
        if value.is_empty() {
            return;
        }
        self.ivars().clicked_link.set(true);
        if let Ok(url) = url::Url::parse(value) {
            if matches!(url.scheme(), "http" | "https") && url.host_str().is_some() {
                if settings::terminal_web_external() {
                    let url: Option<Retained<NSURL>> =
                    // SAFETY: The receiver is live and the selector arguments match the AppKit API.
                    unsafe {
                        msg_send![NSURL::class(), URLWithString: &*NSString::from_str(value)]
                    };
                    if let Some(url) = url {
                        workspace_open(&url);
                    }
                } else {
                    LINKS.with(|links| {
                        links
                            .borrow_mut()
                            .insert(self.ivars().pane.get(), value.to_owned());
                    });
                    emit(129, self.ivars().pane.get() as f32, 0.0);
                }
                return;
            }
            if url.scheme() != "file" || url.host_str().is_some_and(|host| host != "localhost") {
                return;
            }
        }
        let path = if value.starts_with("file:") {
            match url::Url::parse(value)
                .ok()
                .and_then(|u| u.to_file_path().ok())
            {
                Some(path) => path,
                None => return,
            }
        } else if let Some(rest) = value.strip_prefix("~/") {
            match std::env::var_os("HOME") {
                Some(home) => std::path::PathBuf::from(home).join(rest),
                None => return,
            }
        } else {
            std::path::PathBuf::from(value)
        };
        let path = if path.is_absolute() {
            path
        } else {
            std::path::Path::new(&*self.ivars().directory.borrow()).join(path)
        };
        let Ok(metadata) = std::fs::metadata(&path) else {
            return;
        };
        let path = path.to_string_lossy();
        let workspace = NSWorkspace::sharedWorkspace();
        if metadata.is_dir() {
            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe {
                let _: () = msg_send![&*workspace, selectFile: null::<NSString>(), inFileViewerRootedAtPath: &*NSString::from_str(&path)];
            }
        } else if let Some(editor) = settings::terminal_editor() {
            let urls = objc2_foundation::NSArray::from_slice(&[&*file_url(&path)]);

            // SAFETY: The receiver is live and the selector arguments match the AppKit API.
            unsafe {
                let _: () = msg_send![&*workspace, openURLs: &*urls, withApplicationAtURL: &*file_url(&editor),
                    configuration: &*objc2_app_kit::NSWorkspaceOpenConfiguration::configuration(),
                    completionHandler: null::<AnyObject>()];
            }
        } else {
            let url = file_url(&path);
            let urls = objc2_foundation::NSArray::from_slice(&[&*url]);
            workspace.activateFileViewerSelectingURLs(&urls);
        }
    }
}

fn separator() -> Retained<NSMenuItem> {
    // SAFETY: The receiver is live and the selector arguments match the AppKit API.
    unsafe { msg_send![NSMenuItem::class(), separatorItem] }
}
fn add_label(menu: &NSMenu, label: &str) -> Retained<NSMenuItem> {
    // SAFETY: The receiver is live and the selector arguments match the AppKit API.
    unsafe {
        msg_send![menu, addItemWithTitle: &*NSString::from_str(label),
        action: None::<Sel>, keyEquivalent: &*NSString::from_str("")]
    }
}
unsafe extern "C" {
    fn proc_name(pid: i32, buffer: *mut c_void, size: u32) -> i32;
}
fn process_name(pid: i32) -> Option<String> {
    let mut name = [0u8; 256];
    if
    // SAFETY: The pointer is valid under the AppKit or Ghostty callback lifetime.
    unsafe { proc_name(pid, name.as_mut_ptr().cast(), name.len() as u32) } <= 0 {
        return None;
    }
    Some(
        String::from_utf8_lossy(&name[..name.iter().position(|b| *b == 0).unwrap_or(name.len())])
            .into_owned(),
    )
}

fn with_view<T>(pane: i32, f: impl FnOnce(&RoamTerminal) -> T) -> Option<T> {
    let ptr = VIEWS.with_borrow(|views| views.get(&pane).copied())?;
    if ptr.is_null() {
        return None;
    }
    // Views are registered only while retained by their tile, and removed before disposal.
    Some(f(
        // SAFETY: The receiver is live and the selector arguments match the AppKit API.
        unsafe { &*ptr },
    ))
}
fn terminal_view(view: &NSView) -> Option<&RoamTerminal> {
    let matches: bool =
    // SAFETY: The receiver is live and the selector arguments match the AppKit API.
    unsafe { msg_send![view, isKindOfClass: RoamTerminal::class()] };
    if matches {
        Some(
            // SAFETY: The preceding Objective-C class check establishes the object type.
            unsafe { &*(view as *const NSView as *const RoamTerminal) },
        )
    } else {
        None
    }
}
pub(super) fn is_view(view: &NSView) -> bool {
    terminal_view(view).is_some()
}
pub(super) fn is_terminal(view: &NSView) -> bool {
    is_view(view)
}
pub(super) fn focus(view: &NSView) {
    if let Some(t) = terminal_view(view) {
        t.first_responder();
    }
}
pub(super) fn set_occlusion(view: &NSView, visible: bool) {
    if let Some(t) = terminal_view(view) {
        let surface = t.ivars().surface.get();
        if !surface.is_null() {
            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe {
                ffi::ghostty_surface_set_occlusion(surface, visible);
            }
        }
    }
}
pub(super) fn dispose(view: &NSView) {
    if let Some(t) = terminal_view(view) {
        let pane = t.ivars().pane.get();
        t.hide_search();

        // SAFETY: The receiver is live and the selector arguments match the AppKit API.
        unsafe {
            let center: Retained<AnyObject> = msg_send![
                AnyClass::get(c"NSNotificationCenter").unwrap(),
                defaultCenter
            ];
            let _: () = msg_send![&*center, removeObserver: t];
        }
        VIEWS.with_borrow_mut(|views| {
            views.remove(&pane);
        });
        LINKS.with_borrow_mut(|links| {
            links.remove(&pane);
        });
        let surface = t.ivars().surface.replace(null_mut());
        if !surface.is_null() {
            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe {
                ffi::ghostty_surface_free(surface);
            }
        }
    }
}
pub(super) fn busy(view: &NSView) -> bool {
    let Some(t) = terminal_view(view) else {
        return false;
    };
    let surface = t.ivars().surface.get();
    if surface.is_null()
        || t.ivars().exited.get()
        || !
        // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
        unsafe { ffi::ghostty_surface_needs_confirm_quit(surface) }
    {
        return false;
    }
    !t.pid()
        .and_then(process_name)
        .is_some_and(|name| matches!(name.as_str(), "sh" | "bash" | "zsh" | "fish"))
}
pub(in crate::native) fn foreground_pid(pane: i64) -> Option<i32> {
    let pane = i32::try_from(pane).ok()?;
    with_view(pane, |t| t.pid()).flatten()
}
fn event_terminal(event: &NSEvent) -> Option<&RoamTerminal> {
    // The returned reference is used only while the event's window retains its first responder.
    let window = event.window(mtm())?;
    let responder = window.firstResponder()?;
    let matches: bool =
    // SAFETY: The receiver is live and the selector arguments match the AppKit API.
    unsafe { msg_send![&*responder, isKindOfClass: RoamTerminal::class()] };
    if !matches {
        return None;
    }
    let ptr = &*responder as *const _ as *const RoamTerminal;
    Some(
        // SAFETY: The registered AppKit view remains retained by its tile.
        unsafe { &*ptr },
    )
}
pub(super) fn has_marked_text(event: &NSEvent) -> bool {
    event_terminal(event).is_some_and(|t| !t.ivars().marked.borrow().is_empty())
}
pub(super) fn handle_key(event: &NSEvent) -> bool {
    let Some(t) = event_terminal(event) else {
        return false;
    };
    if !t.ivars().marked.borrow().is_empty() {
        return false;
    }
    let keycode: u16 =
    // SAFETY: The receiver is live and the selector arguments match the AppKit API.
    unsafe { msg_send![event, keyCode] };
    let modifiers = mods(event);
    if t.ivars().passthrough.get() {
        if keycode == 53 && modifiers & 3 == 3 {
            t.toggle_pass();
        } else {
            t.send_key_down(event);
        }
        return true;
    }
    if modifiers == 8 && matches!(keycode, 8 | 9 | 0 | 3) {
        t.send_key_down(event);
        return true;
    }
    false
}

unsafe extern "C" fn wake(_: *mut c_void) {
    // Ghostty may wake us from its IO thread. App ticks run on the main queue.
    unsafe extern "C" {
        static _dispatch_main_q: c_void;
        fn dispatch_async_f(
            queue: *const c_void,
            context: *mut c_void,
            work: unsafe extern "C" fn(*mut c_void),
        );
    }

    // SAFETY: The system main queue and C callback have process lifetime.
    unsafe {
        dispatch_async_f(&raw const _dispatch_main_q, null_mut(), tick);
    }
}
unsafe extern "C" fn tick(_: *mut c_void) {
    APP.with(|app| {
        if !app.get().is_null() {
            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe {
                ffi::ghostty_app_tick(app.get());
            }
        }
    });
}
unsafe extern "C" fn presented(data: *mut c_void, token: u64) {
    if !data.is_null() {
        // The atomic is alive through surface_free, which synchronizes the callback.
        let presented =
        // SAFETY: The callback userdata remains valid until the surface is freed.
        unsafe { &*data.cast::<AtomicU64>() };
        presented.store(token, Ordering::Release);
    }
}
unsafe extern "C" fn closed(data: *mut c_void, alive: bool) {
    if data.is_null() {
        return;
    }
    let t =
    // SAFETY: The callback userdata remains valid until the surface is freed.
    unsafe { &*data.cast::<RoamTerminal>() };
    if !alive && !t.ivars().exited.replace(true) {
        emit(128, t.ivars().pane.get() as f32, 0.0);
    }
}
unsafe extern "C" fn read_clipboard(data: *mut c_void, _: u32, state: *mut c_void) -> bool {
    if data.is_null() {
        return false;
    }
    let t =
    // SAFETY: The callback userdata remains valid until the surface is freed.
    unsafe { &*data.cast::<RoamTerminal>() };
    let Some(text) = board_string() else {
        return false;
    };
    let text = cstring(&text);

    // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
    unsafe {
        ffi::ghostty_surface_complete_clipboard_request(
            t.ivars().surface.get(),
            text.as_ptr(),
            state,
            false,
        );
    }
    true
}
unsafe extern "C" fn confirm_clipboard(
    data: *mut c_void,
    text: *const c_char,
    state: *mut c_void,
    _: u32,
) {
    if data.is_null() {
        return;
    }
    let t =
    // SAFETY: The callback userdata remains valid until the surface is freed.
    unsafe { &*data.cast::<RoamTerminal>() };
    // The sheet retains the original view, so a reused pane ID cannot receive
    // this request after its surface has been disposed.
    let Some(terminal) = (
        // SAFETY: Ghostty retains the userdata until surface_free returns.
        unsafe { Retained::retain(data.cast::<RoamTerminal>()) }
    ) else {
        return;
    };
    let value = if text.is_null() {
        String::new()
    } else {
        // SAFETY: The C API supplies a NUL-terminated string valid for this call.
        unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned()
    };
    let alert = NSAlert::new(mtm());
    alert.setMessageText(&NSString::from_str(
        "Allow this terminal to read your clipboard?",
    ));
    alert.setInformativeText(&NSString::from_str(
        "Pasted text may run commands in the shell.",
    ));
    alert.addButtonWithTitle(&NSString::from_str("Cancel"));
    alert.addButtonWithTitle(&NSString::from_str("Allow"));
    let Some(window) = t.window() else {
        return;
    };
    let state = state as usize;
    let block = RcBlock::new(move |result: isize| {
        {
            let surface = terminal.ivars().surface.get();
            if !surface.is_null() {
                let text = cstring(if result == 1001 { &value } else { "" });

                // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
                unsafe {
                    ffi::ghostty_surface_complete_clipboard_request(
                        surface,
                        text.as_ptr(),
                        state as *mut c_void,
                        true,
                    );
                }
            }
        }
    });
    alert.beginSheetModalForWindow_completionHandler(&window, Some(&block));
}
unsafe extern "C" fn write_clipboard(
    _: *mut c_void,
    _: u32,
    data: *const ffi::ClipboardContent,
    count: usize,
    confirm: bool,
) {
    if confirm || data.is_null() {
        return;
    }
    for entry in
        // SAFETY: Ghostty supplies this buffer and length until it is released.
        unsafe { std::slice::from_raw_parts(data, count) }
    {
        if entry.mime.is_null() || entry.data.is_null() {
            continue;
        }
        if
        // SAFETY: The C API supplies a NUL-terminated string valid for this call.
        unsafe { CStr::from_ptr(entry.mime) }.to_bytes() == b"text/plain" {
            write_board(&
                // SAFETY: The C API supplies a NUL-terminated string valid for this call.
                unsafe { CStr::from_ptr(entry.data) }.to_string_lossy());
            break;
        }
    }
}
fn notify(status: i16) {
    if !settings::terminal_notify() {
        return;
    }
    // UserNotifications is optional for unbundled launches.

    // SAFETY: The receiver is live and the selector arguments match the AppKit API.
    unsafe {
        let bundle: Retained<AnyObject> =
            msg_send![AnyClass::get(c"NSBundle").unwrap(), mainBundle];
        let identifier: Option<Retained<NSString>> = msg_send![&*bundle, bundleIdentifier];
        if identifier.is_none() {
            return;
        }
        let Some(center_class) = AnyClass::get(c"UNUserNotificationCenter") else {
            return;
        };
        let center: Retained<AnyObject> = msg_send![center_class, currentNotificationCenter];
        let block = RcBlock::new(move |ok: objc2::runtime::Bool, _: *mut AnyObject| {
            if !ok.as_bool() {
                return;
            }
            let content: Retained<AnyObject> =
                msg_send![AnyClass::get(c"UNMutableNotificationContent").unwrap(), new];
            let _: () =
                msg_send![&*content, setTitle: &*NSString::from_str("Terminal command finished")];
            let _: () = msg_send![&*content, setBody: &*NSString::from_str(&format!("Exit status {status}"))];
            let uuid: Retained<AnyObject> = msg_send![AnyClass::get(c"NSUUID").unwrap(), UUID];
            let id: Retained<NSString> = msg_send![&*uuid, UUIDString];
            let request: Retained<AnyObject> = msg_send![AnyClass::get(c"UNNotificationRequest").unwrap(),
                requestWithIdentifier: &*id, content: &*content, trigger: null::<AnyObject>()];
            let center: Retained<AnyObject> = msg_send![
                AnyClass::get(c"UNUserNotificationCenter").unwrap(),
                currentNotificationCenter
            ];
            let _: () = msg_send![&*center, addNotificationRequest: &*request, withCompletionHandler: null::<AnyObject>()];
        });
        let _: () = msg_send![&*center, requestAuthorizationWithOptions: 4usize, completionHandler: &*block];
    }
}
unsafe extern "C" fn action(_: ffi::App, target: ffi::Target, event: ffi::Action) -> bool {
    if target.tag != 1 || target.surface.is_null() {
        return false;
    }
    let data =
    // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
    unsafe { ffi::ghostty_surface_userdata(target.surface) };
    if data.is_null() {
        return false;
    }
    let t =
    // SAFETY: The callback userdata remains valid until the surface is freed.
    unsafe { &*data.cast::<RoamTerminal>() };
    match event.tag {
        59 => {
            // SAFETY: Ghostty supplies a NUL-terminated search selection for this callback.
            let needle = unsafe { event.data.title };
            let text = if needle.is_null() {
                String::new()
            } else {
                // SAFETY: The search selection remains valid during the callback.
                unsafe { CStr::from_ptr(needle) }
                    .to_string_lossy()
                    .into_owned()
            };
            t.find(&text);
            true
        }
        60 => {
            t.hide_search();
            true
        }
        61 => {
            let count =
            // SAFETY: The pointer is valid under the AppKit or Ghostty callback lifetime.
            unsafe { event.data.total };
            t.ivars().matches.set(count.max(0));
            t.update_search_results();
            true
        }
        62 => {
            // SAFETY: Search selection and total use the same ssize_t union representation.
            let selected = unsafe { event.data.total };
            t.ivars().selected_match.set(selected);
            t.update_search_results();
            true
        }
        27 => {
            t.setNeedsDisplay(true);
            true
        }
        32 => {
            let title =
            // SAFETY: The C API supplies a NUL-terminated string valid for this call.
            unsafe { event.data.title };
            if !title.is_null() {
                *t.ivars().title.borrow_mut() =
                // SAFETY: The C API supplies a NUL-terminated string valid for this call.
                unsafe { CStr::from_ptr(title) }
                    .to_string_lossy()
                    .into_owned();
            }
            emit(127, t.ivars().pane.get() as f32, 0.0);
            true
        }
        35 => {
            let path =
            // SAFETY: The C API supplies a NUL-terminated string valid for this call.
            unsafe { event.data.pwd };
            if !path.is_null() {
                let path =
                // SAFETY: The C API supplies a NUL-terminated string valid for this call.
                unsafe { CStr::from_ptr(path) }.to_string_lossy();
                if std::path::Path::new(path.as_ref()).is_absolute()
                    && std::path::Path::new(path.as_ref()).is_dir()
                {
                    *t.ivars().directory.borrow_mut() = path.into_owned();
                }
            }
            emit(127, t.ivars().pane.get() as f32, 0.0);
            true
        }
        58 => {
            let finished =
            // SAFETY: The pointer is valid under the AppKit or Ghostty callback lifetime.
            unsafe { event.data.finished };
            *t.ivars().last_status.borrow_mut() = format!("Exit {}", finished.exit_code);
            if finished.duration >= 10_000_000_000 {
                notify(finished.exit_code);
            }
            true
        }
        54 => {
            let url =
            // SAFETY: Ghostty supplies this buffer and length until it is released.
            unsafe { event.data.open_url };
            t.open_link(&
            // SAFETY: Ghostty supplies this buffer and length until it is released.
            unsafe { bytes_string(url.url, url.len) });
            true
        }
        50 => {
            objc2_app_kit::NSBeep();
            true
        }
        55 => {
            // SAFETY: The pointer is valid under the AppKit or Ghostty callback lifetime.
            unsafe {
                closed(data, false);
            }
            true
        }
        _ => false,
    }
}

fn prepare() -> bool {
    if !INITIALIZED.get() {
        // SAFETY: The receiver is live and the selector arguments match the AppKit API.
        unsafe {
            let bundle: Retained<AnyObject> =
                msg_send![AnyClass::get(c"NSBundle").unwrap(), mainBundle];
            let path: Option<Retained<NSString>> = msg_send![&*bundle, resourcePath];
            let resources = path.map_or_else(String::new, |p| p.to_string()) + "/ghostty";
            // Ghostty reads this environment variable during initialization.
            std::env::set_var("GHOSTTY_RESOURCES_DIR", resources);
            let mut executable = cstring("roam").into_bytes_with_nul();
            let mut argv = [executable.as_mut_ptr().cast::<c_char>(), null_mut()];
            if ffi::ghostty_init(1, argv.as_mut_ptr()) != 0 {
                return false;
            }
        }
        INITIALIZED.set(true);
    }
    let config =
    // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
    unsafe { ffi::ghostty_config_new() };
    if config.is_null() {
        return false;
    }
    let options = cstring(&format!(
        "keybind = clear\nshell-integration = detect\nterm = xterm-256color\nclipboard-read = ask\nclipboard-write = deny\n{}",
        settings::terminal_config()
    ));

    // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
    unsafe {
        ffi::ghostty_config_load_string(
            config,
            options.as_ptr(),
            options.as_bytes().len(),
            c"/Roam/terminal".as_ptr(),
        );
        ffi::ghostty_config_finalize(config);
        if checking() {
            for i in 0..ffi::ghostty_config_diagnostics_count(config) {
                let message = ffi::ghostty_config_get_diagnostic(config, i).message;
                if !message.is_null() {
                    eprintln!(
                        "Terminal configuration: {}",
                        CStr::from_ptr(message).to_string_lossy()
                    );
                }
            }
        }
        APP.with(|app| {
            if app.get().is_null() {
                CALLBACKS.with(|callbacks| app.set(ffi::ghostty_app_new(callbacks, config)));
            } else {
                ffi::ghostty_app_update_config_without_surface_propagation(app.get(), config);
            }
            ffi::ghostty_config_free(config);
            !app.get().is_null()
        })
    }
}

pub(super) fn layout_all_finds() {
    let views = VIEWS.with_borrow(|views| views.values().copied().collect::<Vec<_>>());
    for view in views {
        if !view.is_null() {
            // SAFETY: The registered AppKit view remains retained by its tile.
            unsafe { &*view }.layout_find();
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn roam_new_terminal(pane: i32, parent: *mut c_void) -> *mut c_void {
    if !prepare() {
        return null_mut();
    }
    let home = objc2_foundation::NSHomeDirectory().to_string();
    let directory = if parent.is_null() {
        home.clone()
    } else {
        // The parent is an AppKit view owned by its tile for this call.
        let view =
        // SAFETY: The registered AppKit view remains retained by its tile.
        unsafe { &*parent.cast::<NSView>() };
        terminal_view(view).map_or_else(|| home.clone(), |t| t.ivars().directory.borrow().clone())
    };
    let directory = if std::path::Path::new(&directory).is_dir() {
        directory
    } else {
        home
    };
    let terminal = RoamTerminal::new_view(pane, directory.clone());
    let tile = super::tiles::roam_tile(pane).cast::<NSView>();
    if tile.is_null() {
        return null_mut();
    }

    // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
    unsafe { &*tile }.addSubview(&terminal);
    let mut config =
    // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
    unsafe { ffi::ghostty_surface_config_new() };
    config.platform_tag = 1;
    config.platform[0] = Retained::as_ptr(&terminal) as usize;
    config.userdata = Retained::as_ptr(&terminal) as *mut c_void;
    config.scale_factor = terminal.window().map_or(1.0, |w| w.backingScaleFactor());
    let directory = cstring(&directory);
    config.working_directory = directory.as_ptr();
    let env = settings::terminal_environment();
    let strings: Vec<_> = env
        .iter()
        .map(|(key, value)| (cstring(key), cstring(value)))
        .collect();
    let mut variables: Vec<_> = strings
        .iter()
        .map(|(key, value)| ffi::EnvVar {
            key: key.as_ptr(),
            value: value.as_ptr(),
        })
        .collect();
    config.env_vars = variables.as_mut_ptr();
    config.env_var_count = variables.len();
    let app = APP.get();
    let surface =
    // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
    unsafe { ffi::ghostty_surface_new(app, &config) };
    if surface.is_null() {
        terminal.removeFromSuperview();

        // SAFETY: The tile is retained by the native canvas.
        unsafe { &*tile }.removeFromSuperview();
        return null_mut();
    }
    terminal.ivars().surface.set(surface);
    VIEWS.with_borrow_mut(|views| {
        views.insert(pane, Retained::as_ptr(&terminal));
    });
    if checking() {
        // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
        unsafe {
            ffi::ghostty_surface_set_render_presented_callback(
                surface,
                presented,
                &terminal.ivars().presented as *const AtomicU64 as *mut c_void,
            );
            let _: () = msg_send![&*terminal, performSelector: objc2::sel!(requestTestRender:),
                withObject: null::<AnyObject>(), afterDelay: 0.3f64];
        }
    }

    // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
    unsafe {
        ffi::ghostty_app_set_focus(app, true);
    }
    terminal.resize();
    Retained::as_ptr(&terminal) as *mut c_void
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_terminal_shutdown() {
    let app = APP.replace(null_mut());
    if !app.is_null() {
        if checking() {
            TEST_BOARD.with_borrow_mut(|board| {
                if let Some(board) = board.take() {
                    // SAFETY: The receiver is live and the selector arguments match the AppKit API.
                    unsafe {
                        let _: () = msg_send![&*board, releaseGlobally];
                    }
                }
            });
        }

        // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
        unsafe {
            ffi::ghostty_app_free(app);
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn roam_terminal_busy(view: *mut c_void) -> bool {
    !view.is_null()
        && busy(
            // SAFETY: The registered AppKit view remains retained by its tile.
            unsafe { &*view.cast::<NSView>() },
        )
}

fn check_scroll(t: &RoamTerminal) -> bool {
    let surface = t.ivars().surface.get();
    if surface.is_null() {
        return false;
    }
    let mut bar = ffi::Scrollbar::default();
    if !
    // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
    unsafe { ffi::ghostty_surface_scrollbar(surface, &mut bar) }
        || bar.offset == 0
    {
        return false;
    }
    let bottom = bar.offset;
    let height = f64::from(
        // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
        unsafe { ffi::ghostty_surface_size(surface) }.cell_height_px,
    );
    let delta = t.ivars().scale.get() * t.ivars().speed.get();
    t.scroll_history(1.0)
        && t.ivars().row.get() == bottom - 1
        && (t.ivars().pixels.get() - (height - delta)).abs() < 0.01
        && t.scroll_history(-1.0)
        && t.ivars().row.get() == bottom
        && t.ivars().pixels.get() == 0.0
        && t.scroll_history(1e6)
        && t.ivars().row.get() == 0
        && t.ivars().pixels.get() == 0.0
        && t.scroll_history(-1e6)
        && t.ivars().row.get() == bottom
        && t.ivars().pixels.get() == 0.0
}

fn result_text(text: &str) -> *const c_char {
    RETURN_TEXT.with_borrow_mut(|value| {
        *value = cstring(text);
        value.as_ptr()
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn roam_terminal_value(view: *mut c_void, code: i32) -> *const c_char {
    if view.is_null() {
        return null();
    }
    let Some(t) = terminal_view(
        // SAFETY: The registered AppKit view remains retained by its tile.
        unsafe { &*view.cast::<NSView>() },
    ) else {
        return null();
    };
    let surface = t.ivars().surface.get();
    let value = match code {
        4 if checking() && !surface.is_null() => {
            let size =
            // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
            unsafe { ffi::ghostty_surface_size(surface) };
            let window = t.window();
            let scale = window.as_ref().map_or(1.0, |w| w.backingScaleFactor());
            let frame = t.frame();
            let fits = size.width_px == (frame.size.width * scale).round() as u32
                && size.height_px == (frame.size.height * scale).round() as u32;
            let focused = window.and_then(|w| w.firstResponder()).is_some_and(|r| {
                std::ptr::eq(&*r as *const _ as *const (), t as *const _ as *const ())
            });
            if t.ivars().presented.load(Ordering::Acquire) != 0
                && fits
                && focused
                && check_scroll(t)
            {
                "ready".into()
            } else {
                "pending".into()
            }
        }
        9 if checking() && !surface.is_null() => {
            // SAFETY: The surface is live and returns its current dimensions.
            unsafe { ffi::ghostty_surface_size(surface) }
                .cell_height_px
                .to_string()
        }
        5 if checking() => board_string().unwrap_or_default(),
        6 if checking() => {
            if t.ivars().matches.get() > 0 {
                "found".into()
            } else {
                "missing".into()
            }
        }
        7 if checking() => t.ivars().last_command.borrow().clone(),
        1 => LINKS.with_borrow(|links| {
            links
                .get(&t.ivars().pane.get())
                .cloned()
                .unwrap_or_default()
        }),
        2 => t.contents(),
        3 => t.ivars().directory.borrow().clone(),
        8 => t
            .pid()
            .and_then(process_name)
            .unwrap_or_else(|| "Terminal".into()),
        _ => {
            let title = t.ivars().title.borrow();
            if title.is_empty() {
                let directory = t.ivars().directory.borrow();
                std::path::Path::new(&*directory)
                    .file_name()
                    .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
            } else {
                title.clone()
            }
        }
    };
    result_text(&value)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn roam_terminal_action(view: *mut c_void, code: i32, query: *const c_char) {
    if view.is_null() {
        return;
    }
    let Some(t) = terminal_view(
        // SAFETY: The registered AppKit view remains retained by its tile.
        unsafe { &*view.cast::<NSView>() },
    ) else {
        return;
    };
    let surface = t.ivars().surface.get();
    if surface.is_null() {
        return;
    }
    let query = if query.is_null() {
        String::new()
    } else {
        // SAFETY: The C API supplies a NUL-terminated string valid for this call.
        unsafe { CStr::from_ptr(query) }
            .to_string_lossy()
            .into_owned()
    };
    if checking() {
        match code {
            202 => {
                *t.ivars().marked.borrow_mut() = "に".into();
                let marked = cstring("に");

                // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
                unsafe {
                    ffi::ghostty_surface_preedit(surface, marked.as_ptr(), marked.as_bytes().len());
                }
                t.unmark_text();
                t.input("echo 日本");
            }
            203 => {
                if let Some(window) = t.window() {
                    let window_number: isize =
                    // SAFETY: The receiver is live and the selector arguments match the AppKit API.
                    unsafe { msg_send![&*window, windowNumber] };
                    let event: Option<Retained<NSEvent>> =
                    // SAFETY: The receiver is live and the selector arguments match the AppKit API.
                    unsafe {
                        msg_send![NSEvent::class(),
                        keyEventWithType: 10usize, location: NSPoint::new(0.0, 0.0), modifierFlags: 0usize,
                        timestamp: 0.0f64, windowNumber: window_number,
                        context: null::<AnyObject>(), characters: &*NSString::from_str("\r"),
                        charactersIgnoringModifiers: &*NSString::from_str("\r"), isARepeat: objc2::runtime::Bool::new(false), keyCode: 36u16]
                    };
                    if let Some(event) = event {
                        t.send_key_down(&event);
                    }
                }
            }
            204 => {
                t.run("select_all");
                t.run("copy_to_clipboard");

                // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
                unsafe {
                    ffi::ghostty_surface_clear_selection(surface);
                }
            }
            205 => t.open_link(&query),
            200 => {
                t.input(&query);

                // SAFETY: The Ghostty handle is live and any buffers remain valid for this call.
                unsafe {
                    ffi::ghostty_surface_key(
                        surface,
                        ffi::Key {
                            action: 1,
                            mods: 0,
                            consumed_mods: 0,
                            keycode: 36,
                            text: null(),
                            unshifted_codepoint: 0,
                            composing: false,
                        },
                    );
                }
            }
            201 => {
                if let Some(window) = root().window() {
                    // SAFETY: The receiver is live and the selector arguments match the AppKit API.
                    unsafe {
                        let sheet: Option<Retained<NSView>> = msg_send![&*window, attachedSheet];
                        if let Some(sheet) = sheet {
                            let _: () =
                                msg_send![&*window, endSheet: &*sheet, returnCode: 1000isize];
                        }
                    }
                }
            }
            _ => {}
        }
    }
    match code {
        77 => t.run("increase_font_size:1"),
        78 => t.run("decrease_font_size:1"),
        79 => t.run("reset_font_size"),
        111 => t.find(&query),
        112 => t.run("clear_screen"),
        113 =>
        // SAFETY: The receiver is live and the selector arguments match the AppKit API.
        unsafe {
            let _: () = msg_send![t, performSelector: objc2::sel!(showDirectory:),
            withObject: null::<AnyObject>(), afterDelay: 0.0f64];
        },
        114 => t.toggle_pass(),
        115 => t.run("jump_to_prompt:-1"),
        116 => t.select_output(),
        117 => t.copy_last(),
        _ => {}
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_confirm_job(pane: i32, tab: bool) {
    let alert = NSAlert::new(mtm());
    alert.setMessageText(&NSString::from_str(if tab {
        "Close this tab and stop its jobs?"
    } else {
        "Stop the running task?"
    }));
    alert.setInformativeText(&NSString::from_str(
        "Closing stops active agent turns and foreground jobs.",
    ));
    alert.addButtonWithTitle(&NSString::from_str("Cancel"));
    alert.addButtonWithTitle(&NSString::from_str("Stop and Close"));
    if let Some(window) = root().window() {
        let block = RcBlock::new(move |result: isize| {
            if result == 1001 {
                emit(if tab { 131 } else { 130 }, pane as f32, 0.0);
            }
        });
        alert.beginSheetModalForWindow_completionHandler(&window, Some(&block));
    }
}
