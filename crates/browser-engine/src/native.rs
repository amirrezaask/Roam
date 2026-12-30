//! AppKit integration. AppKit objects stay on the main thread. During event
//! delivery controls enqueue commands for the Rust workspace's next turn.
use objc2::{
    ClassType, MainThreadOnly, define_class, msg_send, rc::Retained, runtime::AnyObject, sel,
};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSApplication, NSColor, NSEvent, NSMenu, NSMenuItem, NSView, NSWorkspace,
};
use objc2_foundation::{
    MainThreadMarker, NSAppleEventDescriptor, NSAppleEventManager, NSBundle, NSString, NSURL,
    NSUserDefaults, ns_string,
};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    ffi::c_void,
};
mod address;
pub use address::Library;
mod agent;
mod approval;
mod composer;
mod downloads;
mod events;
mod find;
mod git;
mod history;
mod landscape;
mod media;
mod menus;
mod notifications;
mod overview;
mod page_actions;
mod privacy;
mod probes;
mod profile_picker;
mod profiles;
mod rich;
mod settings;
mod surfaces;
mod terminal;
mod tiles;
mod timeline;
mod toolbar;
pub(crate) mod websites;
mod widgets;
use events::emit;
use profiles::font;
use surfaces::surface_focus;

thread_local! {
    static ROOT: RefCell<Option<Retained<NSView>>> = const { RefCell::new(None) };
    static REGULAR: Cell<bool> = const { Cell::new(false) };
    static LINKS: RefCell<VecDeque<String>> = const { RefCell::new(VecDeque::new()) };
    static HANDLING: Cell<bool> = const { Cell::new(false) };
    static DURATION: Cell<f64> = const { Cell::new(0.) };
    static DARK: Cell<bool> = const { Cell::new(true) };
    static SIZE: Cell<f64> = const { Cell::new(13.) };
    static ACCENT: RefCell<Option<Retained<NSColor>>> = const { RefCell::new(None) };
    static HINT: RefCell<String> = const { RefCell::new(String::new()) };
}

fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("AppKit requires the main thread")
}
pub(super) fn root() -> Retained<NSView> {
    ROOT.with_borrow(|r| r.clone().expect("workspace root is installed"))
}
fn external_links_enabled() -> bool {
    REGULAR.get()
}
fn duration() -> f64 {
    DURATION.get()
}
fn set_duration(seconds: f64) {
    DURATION.set(seconds);
}
fn dark_ui() -> bool {
    DARK.get()
}
fn text_size() -> f64 {
    SIZE.get()
}
fn accent() -> Retained<NSColor> {
    ACCENT.with_borrow(|a| a.clone().unwrap_or_else(NSColor::controlAccentColor))
}
fn address_hint() -> String {
    HINT.with_borrow(Clone::clone)
}

fn settings_changed() {
    let model = settings::snapshot();
    let look = &model["look"];
    DARK.set(model["dark"].as_bool().unwrap_or(true));
    SIZE.set(look["size"].as_f64().unwrap_or(13.));
    let color = look["accent"]
        .as_str()
        .and_then(|s| u32::from_str_radix(s.trim_start_matches('#'), 16).ok())
        .map(|rgb| {
            let c = |shift: u32| f64::from((rgb >> shift) & 255) / 255.;
            NSColor::colorWithSRGBRed_green_blue_alpha(c(16), c(8), c(0), 1.)
        });
    ACCENT.set(color);
    HINT.set(
        settings::browser_shortcut(1)
            .map(|key| format!("{key}   Search or enter an address"))
            .unwrap_or_default(),
    );
    // SAFETY: AppKit provides these appearance names for the life of the process.
    let name = unsafe {
        if dark_ui() {
            NSAppearanceNameDarkAqua
        } else {
            NSAppearanceNameAqua
        }
    };
    let style = NSAppearance::appearanceNamed(name);
    if let Some(window) = root().window() {
        window.setAppearance(style.as_deref());
    }
    tiles::settings_changed();
    toolbar::invalidate();
}

define_class!(
    // SAFETY: This subclass is instantiated by sharedApplication on the main thread,
    // before CEF starts. It has no additional instance variables.
    #[unsafe(super(NSApplication))]
    #[thread_kind = MainThreadOnly]
    #[name = "RoamApplication"]
    struct Application;
    impl Application {
        #[unsafe(method(isHandlingSendEvent))]
        fn handling(&self) -> bool { HANDLING.get() }

        #[unsafe(method(setHandlingSendEvent:))]
        fn set_handling(&self, value:bool) { HANDLING.set(value); }

        #[unsafe(method(sendEvent:))]
        fn send(&self, event:&NSEvent) {
            let previous = HANDLING.replace(true);
            // SAFETY: Forward the original AppKit event once to NSApplication.
            unsafe { let _: () = msg_send![super(self), sendEvent:event]; }
            HANDLING.set(previous);
        }
        #[unsafe(method(openWebLink:reply:))]
        fn open_link(&self, event:&NSAppleEventDescriptor, _reply:*mut AnyObject) {
            // SAFETY: keyDirectObject is the four-byte Apple Event keyword '----'.
            let value:Option<Retained<NSAppleEventDescriptor>> = unsafe { msg_send![event, paramDescriptorForKeyword:u32::from_be_bytes(*b"----")] };
            let Some(url) = value.and_then(|v| v.stringValue()) else { return };
            if url.length() > 8192 { return; }
            let url = url.to_string();
            if !LINKS.with_borrow_mut(|q| enqueue(q,url)) { return; }
            if let Some(window) = ROOT.with_borrow(|r| r.as_ref().and_then(|v|v.window())) {
                if window.isMiniaturized() { window.deminiaturize(None); }
                window.makeKeyAndOrderFront(None);
            }
        }
        #[unsafe(method(browserDefaults:))]
        fn defaults(&self, _sender:*mut AnyObject) {
            if let Some(url) = NSURL::URLWithString(ns_string!("x-apple.systempreferences:com.apple.Desktop-Settings.extension")) {
                NSWorkspace::sharedWorkspace().openURL(&url);
            }
        }
        #[unsafe(method(showSidebarMenu:))]
        fn show_menu(&self, menu:&NSMenu) {
            menu.popUpMenuPositioningItem_atLocation_inView(None,NSEvent::mouseLocation(),None);
        }
        #[unsafe(method(paneAction:))]
        fn pane(&self, item:&NSMenuItem) {
            if let Some(n) = item.representedObject().and_then(|o|o.downcast::<objc2_foundation::NSNumber>().ok()) {
                emit(132,n.intValue() as f32,item.tag() as f32);
            }
        }
        #[unsafe(method(sidebarAction:))]
        fn sidebar(&self,item:&NSMenuItem) { emit(item.tag() as i32,0.,0.); }
        #[unsafe(method(closeWorkspace:))]
        fn close(&self,_sender:*mut AnyObject) { emit(30,0.,0.); }
    }
);

fn enqueue(links: &mut VecDeque<String>, url: String) -> bool {
    if url.is_empty() || url.len() > 8192 || links.len() >= 64 {
        return false;
    }
    links.push_back(url);
    true
}

fn migrate_preferences() {
    let defaults = NSUserDefaults::standardUserDefaults();
    let flag = ns_string!("RoamPreferencesImported");
    if defaults.boolForKey(flag) {
        return;
    }
    let release = NSBundle::mainBundle().bundleIdentifier().as_deref()
        == Some(ns_string!("org.roam.browser"));
    let old = if release {
        ns_string!("org.ply.browser")
    } else {
        ns_string!("local.ply.probe")
    };
    if let Some(agent) = defaults.persistentDomainForName(old) {
        for suffix in ["AgentExecutable", "AgentNotifications", "SteerOnReturn"] {
            let name = NSString::from_str(&format!("Roam{suffix}"));
            if defaults.objectForKey(&name).is_none()
                && let Some(value) =
                    agent.objectForKey(&NSString::from_str(&format!("Ply{suffix}")))
            {
                // SAFETY: The object was read directly from a persistent defaults domain.
                unsafe {
                    defaults.setObject_forKey(Some(&value), &name);
                }
            }
        }
    }
    let terminal = ns_string!("io.roam.terminal.preferences");
    if defaults
        .persistentDomainForName(terminal)
        .is_none_or(|v| v.is_empty())
        && let Some(previous) =
            defaults.persistentDomainForName(ns_string!("io.ply.terminal.preferences"))
        && !previous.is_empty()
    {
        // SAFETY: The source dictionary comes from the same NSUserDefaults API.
        unsafe {
            defaults.setPersistentDomain_forName(&previous, terminal);
        }
    }
    defaults.setBool_forKey(true, flag);
}

#[unsafe(no_mangle)]
extern "C" fn roam_bootstrap(regular: bool) {
    let _ = mtm();
    // SAFETY: Use our subclass for the singleton before any other AppKit startup.
    let app: Retained<Application> = unsafe { msg_send![Application::class(), sharedApplication] };
    REGULAR.set(regular);
    if !regular {
        return;
    }
    if std::env::var_os("ROAM_DATA_DIR").is_none() && std::env::var_os("ROAM_CHECK_URL").is_none() {
        migrate_preferences();
    }
    notifications::install_web_banners();
    let manager = NSAppleEventManager::sharedAppleEventManager();
    let gurl = u32::from_be_bytes(*b"GURL");
    // SAFETY: The application singleton implements the registered two-descriptor selector.
    unsafe {
        let _: () = msg_send![&*manager,setEventHandler:&*app, andSelector:sel!(openWebLink:reply:), forEventClass:gurl, andEventID:gurl];
    }
}

#[unsafe(no_mangle)]
extern "C" fn roam_next_url(bytes: *mut u8, capacity: usize) -> usize {
    let Some(url) = LINKS.with_borrow_mut(VecDeque::pop_front) else {
        return 0;
    };
    if url.len() > capacity || bytes.is_null() {
        return 0;
    }
    // SAFETY: Caller provides capacity writable bytes independent of our owned String.
    unsafe {
        std::ptr::copy_nonoverlapping(url.as_ptr(), bytes, url.len());
    }
    url.len()
}

#[unsafe(no_mangle)]
extern "C" fn roam_set_root(view: *mut NSView) {
    // Chromium can pump more AppKit events as it exits.
    if view.is_null() {
        events::remove_monitor();
    }
    // SAFETY: The window holds the live view during registration. Null unregisters it.
    ROOT.set(unsafe { Retained::retain(view) });
}
#[unsafe(no_mangle)]
extern "C" fn roam_parent() -> *mut c_void {
    ROOT.with_borrow(|r| {
        r.as_ref().map_or(std::ptr::null_mut(), |view| {
            Retained::as_ptr(view).cast_mut().cast()
        })
    })
}
#[unsafe(no_mangle)]
extern "C" fn roam_detach(handle: *mut NSView) {
    // SAFETY: Extension popup hosts provide their live NSView on the main thread.
    if let Some(view) = unsafe { handle.as_ref() } {
        objc2::rc::autoreleasepool(|_| view.removeFromSuperview());
    }
}
#[cfg(debug_assertions)]
#[unsafe(no_mangle)]
extern "C" fn roam_insert(bytes: *const u8, len: usize) {
    use objc2_foundation::{NSNotFound, NSObjectProtocol, NSRange};
    // SAFETY: Fixture passes a UTF-8 slice for this synchronous call.
    let bytes = unsafe { std::slice::from_raw_parts(bytes, len) };
    if let Ok(text) = std::str::from_utf8(bytes)
        && let Some(target) = root().window().and_then(|w| w.firstResponder())
        && target.respondsToSelector(sel!(insertText:replacementRange:))
    {
        let text = NSString::from_str(text);
        // SAFETY: The first responder supports NSTextInputClient's public insertion method.
        unsafe {
            let _: () = msg_send![&*target,insertText:&*text, replacementRange:NSRange::new(NSNotFound as usize,0)];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn external_links_are_bounded_by_bytes_and_queue_length() {
        let mut links = VecDeque::new();
        assert!(!enqueue(&mut links, String::new()));
        assert!(!enqueue(&mut links, "水".repeat(2731)));
        for i in 0..64 {
            assert!(enqueue(&mut links, format!("https://example.test/{i}")));
        }
        assert!(!enqueue(&mut links, "overflow".into()));
        assert_eq!(links.pop_front().unwrap(), "https://example.test/0");
        assert!(enqueue(&mut links, "a".repeat(8192)));
    }
}
