//! Live AppKit checks used by the isolated integration fixture.

use objc2::msg_send;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSButton, NSControl, NSEvent, NSEventMask, NSEventModifierFlags, NSEventType,
    NSView, NSWindow, NSWindowButton,
};
use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPoint, NSProcessInfo, NSString};

use super::{downloads, events, mtm, root, settings, tiles, toolbar};

fn same_view(a: &NSView, b: &NSView) -> bool {
    std::ptr::eq(a, b)
}

fn hit_control_at(button: &NSControl, point: NSPoint) -> bool {
    let Some(window) = button.window() else {
        return false;
    };
    let Some(content) = window.contentView() else {
        return false;
    };
    let point = button.convertPoint_toView(point, None);
    // SAFETY: The live test window owns the content view and its parent.
    let point = match unsafe { content.superview() } {
        Some(parent) => parent.convertPoint_fromView(point, None),
        None => point,
    };
    content
        .hitTest(point)
        .is_some_and(|hit| same_view(&hit, button))
}

fn click_control_at(button: &NSControl, local: NSPoint) -> bool {
    if !button.isEnabled() || button.isHiddenOrHasHiddenAncestor() || !hit_control_at(button, local)
    {
        return false;
    }
    let Some(window) = button.window() else {
        return false;
    };
    let location = button.convertPoint_toView(local, None);
    let app = NSApplication::sharedApplication(mtm());
    let event = |kind, pressure| {
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            location,
            NSEventModifierFlags(0),
            NSProcessInfo::processInfo().systemUptime(),
            window.windowNumber(),
            None,
            0,
            1,
            pressure,
        )
    };
    let Some(down) = event(NSEventType::LeftMouseDown, 1.0) else {
        return false;
    };
    let Some(up) = event(NSEventType::LeftMouseUp, 0.0) else {
        return false;
    };
    app.postEvent_atStart(&up, true);
    app.sendEvent(&down);
    // AppKit may have consumed the up in a nested tracking loop. If it did
    // not, dispatch only the matching event, leaving other input untouched.
    let past = NSDate::distantPast();
    // SAFETY: this is an AppKit-exported constant, initialized before use.
    let mode = unsafe { NSDefaultRunLoopMode };
    if let Some(pending) = app.nextEventMatchingMask_untilDate_inMode_dequeue(
        NSEventMask::LeftMouseUp,
        Some(&past),
        mode,
        false,
    ) && pending.windowNumber() == window.windowNumber()
        && pending.locationInWindow() == location
        && let Some(pending) = app.nextEventMatchingMask_untilDate_inMode_dequeue(
            NSEventMask::LeftMouseUp,
            Some(&past),
            mode,
            true,
        )
    {
        app.sendEvent(&pending);
    }
    !button.isHighlighted()
}

pub(super) fn check_action(button: &NSButton, code: i32, key: i32) -> bool {
    check_action_at(button, 0.5, code, key)
}

pub(super) fn check_action_at(control: &NSControl, fraction: f64, code: i32, key: i32) -> bool {
    let bounds = control.bounds();
    let point = NSPoint::new(
        bounds.origin.x + fraction * bounds.size.width,
        bounds.origin.y + bounds.size.height / 2.,
    );
    let count = events::count();
    if !click_control_at(control, point) {
        eprintln!("Click could not reach {code} {key}");
        return false;
    }
    let mut actions = 0;
    while events::count() > count {
        let Some(event) = events::pop_last() else {
            return false;
        };
        if event.code == 84 {
            continue;
        }
        if event.code != code || event.x != key as f32 {
            eprintln!(
                "Click expected {code} {key}, emitted {} {}",
                event.code, event.x
            );
            return false;
        }
        actions += 1;
    }
    if actions != 1 {
        eprintln!("Click {code} {key} produced {actions} actions");
    }
    actions == 1
}

fn check_close(window: &NSWindow) -> bool {
    let Some(button) = window.standardWindowButton(NSWindowButton::CloseButton) else {
        return false;
    };
    if !window.isVisible() || !button.isEnabled() {
        return false;
    }
    // SAFETY: AppKit's standard close button accepts a nil sender.
    unsafe { button.performClick(None) };
    !window.isVisible()
}

#[unsafe(no_mangle)]
pub(super) extern "C" fn roam_check_close() {
    if let Some(window) = root().window()
        && let Some(button) = window.standardWindowButton(NSWindowButton::CloseButton)
    {
        // SAFETY: AppKit's standard close button accepts a nil sender.
        unsafe { button.performClick(None) };
    }
}

#[unsafe(no_mangle)]
pub(super) extern "C" fn roam_click_blank(pane: i32, action: i32) -> bool {
    root().layoutSubtreeIfNeeded();
    let buttons = tiles::blank_buttons(pane);
    for (_, button, center) in &buttons {
        if !button.isHidden() && !hit_control_at(button, *center) {
            return false;
        }
    }
    buttons
        .iter()
        .find(|(code, button, _)| *code == action && !button.isHidden())
        .is_some_and(|(_, button, center)| click_control_at(button, *center))
}

#[unsafe(no_mangle)]
pub(super) extern "C" fn roam_check_restore() -> bool {
    let shell = root();
    shell.layoutSubtreeIfNeeded();
    let Some(button) = toolbar::restore_button() else {
        return false;
    };
    let Some(tool) = toolbar::tool_button(16) else {
        return false;
    };
    if button.tag() != 16 || button.isHiddenOrHasHiddenAncestor() || tool.isHidden() {
        return false;
    }
    let bounds = button.bounds();
    let center = NSPoint::new(
        bounds.origin.x + bounds.size.width / 2.0,
        bounds.origin.y + bounds.size.height / 2.0,
    );
    // SAFETY: NSView implements the accessibilityLabel getter.
    let label: Option<Retained<NSString>> = unsafe { msg_send![&*button, accessibilityLabel] };
    hit_control_at(&button, center)
        && label.is_some_and(|label| label.to_string() == "Unzoom Pane (floating control)")
}

#[unsafe(no_mangle)]
pub(super) extern "C" fn roam_check_hover() -> bool {
    toolbar::check_hover() && tiles::check_hover()
}

#[unsafe(no_mangle)]
pub(super) extern "C" fn roam_check_aux_close() -> bool {
    let flags = settings::chrome_selection(true, false);
    if flags["history"].as_bool() != Some(true) || flags["bookmarks"].as_bool() != Some(false) {
        return false;
    }
    settings::roam_open_settings();
    if let Some(path) = std::env::var_os("ROAM_CHECK_CHROME") {
        if !settings::check_controls(std::path::Path::new(&path)) {
            return false;
        }
        println!("Verified native terminal preferences and Chrome import controls");
    }
    if !settings::window().is_some_and(|window| check_close(&window)) {
        return false;
    }
    downloads::roam_download_show(true);
    if !downloads::window().is_some_and(|window| check_close(&window)) {
        return false;
    }
    let app = NSApplication::sharedApplication(mtm());
    let windows = app.windows();
    for window in windows.iter() {
        if tiles::floating_window_info(&window).is_some() {
            let Some(button) = window.standardWindowButton(NSWindowButton::CloseButton) else {
                return false;
            };
            if !button.isEnabled() {
                return false;
            }
            // SAFETY: the standard close button accepts a nil sender. The
            // fixture verifies the resulting redock command in the queue.
            unsafe { button.performClick(None) };
            return true;
        }
    }
    false
}
