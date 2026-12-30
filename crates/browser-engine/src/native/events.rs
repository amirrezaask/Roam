use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ptr::{self, NonNull};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{Message, sel};
use objc2_app_kit::{
    NSApplication, NSButton, NSEvent, NSEventMask, NSEventModifierFlags, NSEventType, NSMenuItem,
    NSTextView, NSView, NSWindow, NSWindowButton,
};
use objc2_foundation::{NSProcessInfo, NSString};

use super::{
    address, agent, find, mtm, root, settings, surfaces, terminal, tiles, toolbar, widgets,
};
use crate::Input;

thread_local! {
    static COMMANDS: RefCell<VecDeque<Input>> = const { RefCell::new(VecDeque::new()) };
    static MONITOR: RefCell<Option<Retained<objc2::runtime::AnyObject>>> = const { RefCell::new(None) };
    static PRESSED_CLOSE: RefCell<Option<Retained<NSButton>>> = const { RefCell::new(None) };
    static HEADER_PRESS: Cell<bool> = const { Cell::new(false) };
    static NEAR_EDGE: Cell<bool> = const { Cell::new(false) };
    static RAIL_PRESS: Cell<bool> = const { Cell::new(false) };
    static LINK: Cell<(i32, f64)> = const { Cell::new((0, 0.0)) };
}

pub(super) fn emit(code: i32, x: f32, y: f32) {
    COMMANDS.with(|commands| commands.borrow_mut().push_back(Input { code, x, y }));
}

pub(super) fn count() -> usize {
    COMMANDS.with(|commands| commands.borrow().len())
}

pub(super) fn pop_last() -> Option<Input> {
    COMMANDS.with(|commands| commands.borrow_mut().pop_back())
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn roam_command(output: *mut Input) -> i32 {
    if output.is_null() {
        return 0;
    }
    let Some(event) = COMMANDS.with(|commands| commands.borrow_mut().pop_front()) else {
        return 0;
    };
    // SAFETY: the caller supplies space for a single C-compatible Input.
    unsafe { output.write(event) };
    1
}

#[unsafe(no_mangle)]
pub(super) extern "C" fn roam_primary_button_down() -> bool {
    NSEvent::pressedMouseButtons() & 1 != 0
}

#[unsafe(no_mangle)]
pub(super) extern "C" fn roam_link_modifier() -> i32 {
    let now = NSProcessInfo::processInfo().systemUptime();
    LINK.with(|link| {
        let (modifier, time) = link.get();
        if now - time < 0.6 { modifier } else { 0 }
    })
}

pub(super) fn browser_shortcut(event: &NSEvent) -> Option<i32> {
    let code = settings::shortcut("browser", &settings::chord(event));
    (code != 0).then_some(code)
}

pub(super) fn dispatch_browser_command(code: i32) {
    if address::anchored() {
        if code == 1 {
            address::select_all();
            return;
        }
        if code != 28
            || toolbar::model().is_some_and(|model| {
                model["tabs"]
                    .as_array()
                    .is_some_and(|tabs| !tabs.is_empty())
            })
        {
            emit(6, 0.0, 0.0);
        }
    }
    emit(code, 0.0, 0.0);
}

#[unsafe(no_mangle)]
pub(super) extern "C" fn roam_focus_shell() {
    let shell = root();
    if let Some(window) = shell.window() {
        window.makeFirstResponder(Some(&shell));
    }
}

fn same_window(a: Option<&NSWindow>, b: Option<&NSWindow>) -> bool {
    matches!((a, b), (Some(a), Some(b)) if ptr::eq(a, b))
}

fn same_view(a: &NSView, b: &NSView) -> bool {
    ptr::eq(a, b)
}

fn install_application_items(persistent: bool) {
    let app = NSApplication::sharedApplication(mtm());
    let Some(menu) = app
        .mainMenu()
        .and_then(|bar| bar.itemAtIndex(0))
        .and_then(|item| item.submenu())
    else {
        return;
    };
    let insert = |title: &str, action, equivalent: &str, index, tag| -> Retained<NSMenuItem> {
        // SAFETY: these selectors are implemented by RoamApplication.
        let item = unsafe {
            menu.insertItemWithTitle_action_keyEquivalent_atIndex(
                &NSString::from_str(title),
                Some(action),
                &NSString::from_str(equivalent),
                index,
            )
        };
        item.setTag(tag);
        // SAFETY: the application's action methods handle these menu items.
        unsafe { item.setTarget(Some(&app)) };
        item
    };
    let index = 2.min(menu.numberOfItems());
    insert("Settings…", sel!(sidebarAction:), ",", index, 56);
    if persistent {
        insert(
            "Website Permissions…",
            sel!(sidebarAction:),
            "",
            index + 1,
            148,
        );
    }
    if super::external_links_enabled() {
        insert(
            "Default Browser Settings…",
            sel!(browserDefaults:),
            "",
            index + 1,
            0,
        );
    }
}

fn mods(event: &NSEvent) -> NSEventModifierFlags {
    event.modifierFlags()
        & (NSEventModifierFlags::Command
            | NSEventModifierFlags::Shift
            | NSEventModifierFlags::Control
            | NSEventModifierFlags::Option)
}

fn marked_text(window: &NSWindow) -> bool {
    let Some(responder) = window.firstResponder() else {
        return false;
    };
    let Ok(text) = responder.downcast::<NSTextView>() else {
        return false;
    };
    // SAFETY: NSTextView implements NSTextInputClient's hasMarkedText.
    unsafe { objc2::msg_send![&*text, hasMarkedText] }
}

fn in_rect(point: objc2_foundation::NSPoint, rect: objc2_foundation::NSRect) -> bool {
    point.x >= rect.origin.x
        && point.x < rect.origin.x + rect.size.width
        && point.y >= rect.origin.y
        && point.y < rect.origin.y + rect.size.height
}

fn hit(shell: &NSView, event: &NSEvent) -> Option<Retained<NSView>> {
    // hitTest expects coordinates in the receiver's superview.
    // SAFETY: The shell is installed in its live main-thread window.
    let parent = unsafe { shell.superview() };
    let point = parent.as_ref().map_or(event.locationInWindow(), |p| {
        p.convertPoint_fromView(event.locationInWindow(), None)
    });
    shell.hitTest(point)
}

fn handle(event: &NSEvent) -> bool {
    let kind = event.r#type();
    let key = kind == NSEventType::KeyDown;
    let shell = root();
    let shell_window = shell.window();
    let event_window = event.window(mtm());
    let window = event_window.as_deref();
    if key && terminal::has_marked_text(event) {
        return false;
    }
    if key && terminal::handle_key(event) {
        return true;
    }
    if key && settings::is_key_window() {
        if settings::is_recording() {
            settings::record(event);
            return true;
        }
        match settings::chord(event).as_str() {
            "⌘Q" => {
                emit(30, 0.0, 0.0);
                return true;
            }
            "⌘W" => {
                if let Some(window) = window {
                    window.close();
                }
                return true;
            }
            _ if event.keyCode() == 53 => {
                if let Some(window) = window {
                    window.close();
                }
                return true;
            }
            _ => return false,
        }
    }
    if kind == NSEventType::FlagsChanged {
        if !event
            .modifierFlags()
            .contains(NSEventModifierFlags::Control)
        {
            emit(95, 0.0, 0.0);
        }
        return false;
    }
    if key
        && let Some(window) = window
        && let Some(tile) = tiles::floating_window_info(window)
        && let Some(code @ 77..=79) = browser_shortcut(event)
    {
        emit(132, tile.pane as f32, code as f32);
        return true;
    }
    let mut inspector = window.is_some_and(|w| w.parentWindow().is_some());
    if let Some(window) = window
        && same_window(window.parentWindow().as_deref(), shell_window.as_deref())
        && window.parentWindow().is_some()
    {
        if let Some(tile) = tiles::docked_window_info(window) {
            inspector = !tile.web_window;
            if kind == NSEventType::LeftMouseDown {
                emit(91, tile.pane as f32, 0.0);
            }
        }
        if !key {
            return false;
        }
    } else if !same_window(window, shell_window.as_deref()) {
        return false;
    }
    let modifiers = mods(event);
    if key && settings::chord(event) == "⌘," {
        settings::roam_open_settings();
        return true;
    }
    if find::contains_event(event) {
        return false;
    }
    if find::handle_event(event) {
        return true;
    }

    if matches!(
        kind,
        NSEventType::LeftMouseDragged | NSEventType::LeftMouseUp
    ) {
        let pressed = PRESSED_CLOSE.with(|slot| {
            if kind == NSEventType::LeftMouseUp {
                slot.take()
            } else {
                slot.borrow().clone()
            }
        });
        if let Some(button) = pressed {
            let inside = same_window(button.window().as_deref(), window)
                && in_rect(
                    button.convertPoint_fromView(event.locationInWindow(), None),
                    button.bounds(),
                );
            button.highlight(inside && kind == NSEventType::LeftMouseDragged);
            if kind == NSEventType::LeftMouseUp
                && inside
                && widgets::capture_close_at_point(event.locationInWindow())
                    .is_some_and(|b| ptr::eq(&*b, &*button))
            {
                let app = NSApplication::sharedApplication(mtm());
                // SAFETY: the button owns its configured action and target.
                if let Some(action) = button.action() {
                    // SAFETY: This action and target belong to the same live button.
                    unsafe {
                        app.sendAction_to_from(action, button.target().as_deref(), Some(&button));
                    }
                }
            }
            return true;
        }
    }
    if (kind == NSEventType::LeftMouseDown || (key && event.keyCode() == 53))
        && let Some(button) = PRESSED_CLOSE.with(|slot| slot.take())
    {
        button.highlight(false);
    }
    if kind == NSEventType::LeftMouseDown
        && !modifiers.contains(NSEventModifierFlags::Control)
        && (!address::is_editing() || address::anchored())
        && same_window(window, shell_window.as_deref())
        && let Some(button) = widgets::capture_close_at_point(event.locationInWindow())
    {
        button.highlight(true);
        PRESSED_CLOSE.with(|slot| *slot.borrow_mut() = Some(button));
        return true;
    }
    if address::is_editing() {
        if address::handle_event(event) {
            return true;
        }
        // A click may have dismissed the editor while still needing normal routing.
        if address::is_editing() {
            return false;
        }
    }

    if kind == NSEventType::LeftMouseDown {
        let native_header = same_window(window, shell_window.as_deref())
            && !modifiers.contains(NSEventModifierFlags::Control)
            && tiles::header_control_at(event.locationInWindow());
        HEADER_PRESS.with(|pressed| pressed.set(native_header));
        if native_header {
            return false;
        }
    } else if matches!(
        kind,
        NSEventType::LeftMouseDragged | NSEventType::LeftMouseUp
    ) && HEADER_PRESS.with(|pressed| {
        if kind == NSEventType::LeftMouseUp {
            pressed.replace(false)
        } else {
            pressed.get()
        }
    }) {
        return false;
    }

    if !key {
        let p = shell.convertPoint_fromView(event.locationInWindow(), None);
        let y = if shell.isFlipped() {
            p.y
        } else {
            shell.bounds().size.height - p.y
        };
        let (rail_width, chrome_height, right, hover) = tiles::rail_geometry();
        let edge = if right {
            shell.bounds().size.width - p.x
        } else {
            p.x
        };
        let in_rail = edge < rail_width && y >= chrome_height;
        if kind == NSEventType::MouseMoved {
            if hover {
                let near = y >= chrome_height && edge < (rail_width + 6.0).max(7.0);
                NEAR_EDGE.with(|old| {
                    if old.replace(near) != near {
                        emit(if near { 85 } else { 86 }, 0.0, 0.0);
                    }
                });
            }
            return false;
        }
        // The sidebar outline and its scroll view own their native gestures.
        // Keep forwarding a drag that began there even after leaving the rail.
        if kind == NSEventType::LeftMouseDown {
            RAIL_PRESS.with(|pressed| pressed.set(in_rail));
            if in_rail {
                return false;
            }
        }
        if matches!(
            kind,
            NSEventType::LeftMouseDragged | NSEventType::LeftMouseUp
        ) && RAIL_PRESS.with(|pressed| {
            if kind == NSEventType::LeftMouseUp {
                pressed.replace(false)
            } else {
                pressed.get()
            }
        }) {
            return false;
        }
        if in_rail && matches!(kind, NSEventType::ScrollWheel | NSEventType::RightMouseDown) {
            return false;
        }
        if kind == NSEventType::ScrollWheel {
            return false;
        }
        if kind == NSEventType::RightMouseDown
            || (kind == NSEventType::LeftMouseDown && modifiers == NSEventModifierFlags::Control)
        {
            if y < chrome_height {
                return false;
            }
            if let Some(hit) = hit(&shell, event) {
                let tile = tiles::tile_info(&hit);
                let is_canvas = tiles::canvas().is_some_and(|canvas| same_view(&canvas, &hit));
                if tile.is_some() || is_canvas || same_view(&shell, &hit) {
                    let pane = tile
                        .as_ref()
                        .map_or_else(toolbar::active_pane, |tile| tile.pane);
                    let body = if tile.is_some() {
                        hit.subviews().firstObject()
                    } else {
                        None
                    };
                    let is_terminal = body.as_deref().is_some_and(terminal::is_view);
                    let is_agent = body.as_deref().is_some_and(agent::is_view);
                    let is_metal = body.as_deref().is_some_and(surfaces::is_metal_view);
                    let web = !is_agent
                        && !is_terminal
                        && !is_metal
                        && tile.as_ref().is_none_or(|t| !t.docked || t.web_window);
                    surfaces::show_header_menu(pane, web, is_terminal, is_agent, event, &shell);
                    return true;
                }
                if kind == NSEventType::LeftMouseDown && terminal::is_view(&hit) {
                    // Terminal handles its native context menu.
                    return false;
                }
            }
            return false;
        }
        if kind == NSEventType::LeftMouseDown {
            // AppKit tracks these buttons itself. Starting a workspace drag here
            // would consume the press before the selected tab can close.
            if hit(&shell, event).is_some_and(|view| widgets::is_close(&view))
                || toolbar::restore_button().is_some_and(|button| {
                    !button.isHiddenOrHasHiddenAncestor()
                        && in_rect(
                            button.convertPoint_fromView(event.locationInWindow(), None),
                            button.bounds(),
                        )
                })
            {
                return false;
            }
            LINK.with(|link| {
                link.set((
                    if modifiers.contains(NSEventModifierFlags::Option) {
                        2
                    } else if modifiers.contains(NSEventModifierFlags::Command) {
                        1
                    } else {
                        0
                    },
                    event.timestamp(),
                ))
            });
            if y < 52.0 && p.x < 80.0 {
                return false;
            }
            if y < chrome_height {
                if let Some(window) = shell_window {
                    window.makeFirstResponder(Some(&shell));
                }
            } else {
                emit(
                    if event.clickCount() == 2 { 82 } else { 81 },
                    p.x as f32,
                    y as f32,
                );
            }
        } else {
            emit(
                if kind == NSEventType::LeftMouseDragged {
                    83
                } else {
                    84
                },
                p.x as f32,
                y as f32,
            );
        }
        return false;
    }
    if agent::handle_key(event) {
        return true;
    }
    if window.is_some_and(marked_text) {
        return false;
    }
    if event.keyCode() == 53 {
        emit(31, 0.0, 0.0);
        if tiles::canvas().is_some_and(|canvas| {
            canvas
                .subviews()
                .iter()
                .any(|v| tiles::tile_info(&v).is_some_and(|tile| tile.dragging))
        }) {
            return true;
        }
    }
    // Let the composer handle ordinary text, Return and Tab after its own
    // shortcut routing, including Shift-Return and input-method navigation.
    if agent::is_editor(event)
        && (matches!(event.keyCode(), 36 | 76 | 48)
            || !modifiers.intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Control))
    {
        return false;
    }
    let key_string = event
        .charactersIgnoringModifiers()
        .map(|s| s.to_string().to_lowercase())
        .unwrap_or_default();
    let command = NSEventModifierFlags::Command;
    let shift = NSEventModifierFlags::Shift;
    let control = NSEventModifierFlags::Control;
    let code = settings::shortcut(
        if inspector { "inspector" } else { "browser" },
        &settings::chord(event),
    );
    let mut code = (code != 0).then_some(code);
    let first = window.and_then(NSWindow::firstResponder);
    let text = first
        .as_deref()
        .and_then(|r| r.retain().downcast::<NSTextView>().ok());
    let shell_focused = first
        .as_deref()
        .is_some_and(|r| ptr::eq(r as *const _ as *const (), &*shell as *const _ as *const ()));
    if text.as_ref().is_some_and(|text| text.isFieldEditor())
        && !address::is_editing()
        && code.is_none()
    {
        return false;
    }
    if modifiers == command {
        if key_string == "q" {
            code = Some(30);
        }
        if code.is_none() && !shell_focused {
            code = match key_string.as_str() {
                "c" => Some(7),
                "v" => Some(8),
                "x" => Some(9),
                "a" => Some(10),
                "z" => Some(11),
                _ => None,
            };
        }
    }
    if modifiers == command | shift && key_string == "z" && !shell_focused {
        code = Some(12);
    }
    if event.keyCode() == 48 && (modifiers == control || modifiers == control | shift) {
        code = Some(if modifiers == control { 93 } else { 94 });
    }
    let Some(code) = code else { return false };
    if (139..=143).contains(&code)
        && address::location_hidden()
        && !(code == 139
            && first
                .as_deref()
                .and_then(|r| r.retain().downcast::<NSView>().ok())
                .is_some_and(|v| terminal::is_view(&v)))
    {
        return false;
    }
    emit(code, 0.0, 0.0);
    true
}

#[unsafe(no_mangle)]
pub(super) extern "C" fn roam_monitor(persistent: bool) {
    if MONITOR.with(|monitor| monitor.borrow().is_some()) {
        return;
    }
    install_application_items(persistent);
    let shell = root();
    if let Some(window) = shell.window() {
        if let Some(close) = window.standardWindowButton(NSWindowButton::CloseButton) {
            let app = NSApplication::sharedApplication(mtm());
            // SAFETY: RoamApplication implements closeWorkspace:.
            unsafe {
                close.setTarget(Some(&app));
                close.setAction(Some(sel!(closeWorkspace:)));
            }
        }
        window.setAcceptsMouseMovedEvents(true);
    }
    let mask = NSEventMask::FlagsChanged
        | NSEventMask::MouseMoved
        | NSEventMask::ScrollWheel
        | NSEventMask::RightMouseDown
        | NSEventMask::KeyDown
        | NSEventMask::LeftMouseDown
        | NSEventMask::LeftMouseDragged
        | NSEventMask::LeftMouseUp;
    let handler = RcBlock::new(|event: NonNull<NSEvent>| {
        // SAFETY: AppKit keeps the event alive throughout the monitor callback.
        let consumed = handle(unsafe { event.as_ref() });
        if consumed {
            ptr::null_mut()
        } else {
            event.as_ptr()
        }
    });
    // SAFETY: the block returns either the borrowed input event or null.
    let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &handler) };
    MONITOR.with(|slot| *slot.borrow_mut() = monitor);
}

pub(super) fn remove_monitor() {
    if let Some(token) = MONITOR.with(RefCell::take) {
        // SAFETY: Take the exact token installed by roam_monitor once, on the main thread.
        unsafe { NSEvent::removeMonitor(&token) };
    }
}
