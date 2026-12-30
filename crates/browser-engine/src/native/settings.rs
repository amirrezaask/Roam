mod terminal;
mod ui;
pub(in crate::native) use ui::check_controls;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::{CString, c_char};

use objc2::rc::Retained;
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSWindow};
use serde_json::{Value, json};

pub(in crate::native) use terminal::{
    config as terminal_config, editor as terminal_editor, environment as terminal_environment,
    notify as terminal_notify, scroll_speed as terminal_scroll_speed,
    web_external as terminal_web_external,
};

thread_local! {
    static SNAPSHOT: RefCell<Value> = const { RefCell::new(Value::Null) };
    static REQUESTS: RefCell<VecDeque<CString>> = RefCell::default();
    static LAST_REQUEST: RefCell<Option<CString>> = RefCell::default();
}

pub(in crate::native) fn snapshot() -> Value {
    SNAPSHOT.with_borrow(Clone::clone)
}

pub(in crate::native) fn browser_shortcut(code: i32) -> Option<String> {
    let model = snapshot();
    let name = model["commands"]
        .as_array()?
        .iter()
        .find(|c| c["code"].as_i64() == Some(i64::from(code)))?["name"]
        .as_str()?;
    model["keys"]["browser"][name]
        .as_array()?
        .first()?
        .as_str()
        .map(str::to_owned)
}

pub(in crate::native) fn shortcut(context: &str, chord: &str) -> i32 {
    let model = snapshot();
    let Some(commands) = model["commands"].as_array() else {
        return 0;
    };
    commands
        .iter()
        .find_map(|command| {
            let name = command["name"].as_str()?;
            let keys = model["keys"][context][name].as_array()?;
            keys.iter()
                .any(|key| key.as_str() == Some(chord))
                .then(|| command["code"].as_i64().unwrap_or(0) as i32)
        })
        .unwrap_or(0)
}

pub(in crate::native) fn chord(event: &NSEvent) -> String {
    let base = match event.keyCode() {
        36 => "Return".into(),
        48 => "Tab".into(),
        49 => "Space".into(),
        123 => "←".into(),
        124 => "→".into(),
        125 => "↓".into(),
        126 => "↑".into(),
        _ => event
            .charactersByApplyingModifiers(NSEventModifierFlags::empty())
            .map(|s| s.to_string().to_uppercase())
            .unwrap_or_default(),
    };
    let flags = event.modifierFlags();
    let mut result = String::new();
    for (flag, symbol) in [
        (NSEventModifierFlags::Control, "⌃"),
        (NSEventModifierFlags::Option, "⌥"),
        (NSEventModifierFlags::Shift, "⇧"),
        (NSEventModifierFlags::Command, "⌘"),
    ] {
        if flags.contains(flag) {
            result.push_str(symbol);
        }
    }
    result.push_str(&base);
    result
}

pub(in crate::native) fn chrome_selection(history: bool, bookmarks: bool) -> Value {
    json!({ "history": history, "bookmarks": bookmarks })
}
pub(in crate::native) fn window() -> Option<Retained<NSWindow>> {
    ui::window()
}
pub(in crate::native) fn is_key_window() -> bool {
    window().is_some_and(|w| w.isKeyWindow())
}
pub(in crate::native) fn is_recording() -> bool {
    ui::is_recording()
}
pub(in crate::native) fn record(event: &NSEvent) {
    ui::record(event);
}

fn send(action: &str, section: &str, value: Value, path: Option<&str>) {
    let mut request = json!({ "action": action, "section": section, "path": path });
    request["value"] = value;
    if let Ok(request) = CString::new(request.to_string()) {
        REQUESTS.with_borrow_mut(|queue| queue.push_back(request));
    }
}

#[unsafe(no_mangle)]
pub(in crate::native) extern "C" fn roam_settings_request() -> *const c_char {
    let Some(request) = REQUESTS.with_borrow_mut(VecDeque::pop_front) else {
        return std::ptr::null();
    };
    LAST_REQUEST.with_borrow_mut(|last| {
        *last = Some(request);
        last.as_ref().map_or(std::ptr::null(), |s| s.as_ptr())
    })
}

#[unsafe(no_mangle)]
pub(in crate::native) extern "C" fn roam_dark_mode() -> bool {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;
    let app = NSApplication::sharedApplication(super::mtm());
    // SAFETY: NSApplication and NSAppearance expose these getters on the main thread.
    let appearance: Retained<AnyObject> = unsafe { msg_send![&*app, effectiveAppearance] };
    // SAFETY: NSAppearance's name is an NSString.
    let name: Retained<NSString> = unsafe { msg_send![&*appearance, name] };
    name.to_string().contains("Dark")
}

#[unsafe(no_mangle)]
pub(in crate::native) extern "C" fn roam_open_settings() {
    ui::open();
}

/// Publish an authoritative settings snapshot from the Rust settings store.
///
/// # Safety
/// `bytes` must point to `len` readable bytes for the duration of this call.
#[unsafe(no_mangle)]
pub(in crate::native) unsafe extern "C" fn roam_settings_sync(bytes: *const u8, len: usize) {
    if bytes.is_null() {
        return;
    }
    // SAFETY: The caller supplies a readable buffer of length len.
    let bytes = unsafe { std::slice::from_raw_parts(bytes, len) };
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return;
    };
    SNAPSHOT.with_borrow_mut(|snapshot| *snapshot = value);
    super::settings_changed();
    ui::sync();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_chrome_selection_uses_booleans() {
        assert_eq!(
            chrome_selection(true, false),
            json!({"history":true,"bookmarks":false})
        );
    }
    #[test]
    fn settings_requests_preserve_values_and_order() {
        send("edit", "look", json!({"size": 14}), None);
        send("export", "keys", Value::Null, Some("/tmp/keys.toml"));
        let first = roam_settings_request();
        // SAFETY: The returned pointer is valid until the next request.
        let first = unsafe { std::ffi::CStr::from_ptr(first) }.to_str().unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(first).unwrap()["value"]["size"],
            14
        );
        assert!(!roam_settings_request().is_null());
        assert!(roam_settings_request().is_null());
    }
}
