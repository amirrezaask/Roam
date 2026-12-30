use super::*;
use objc2::{
    DefinedClass, MainThreadOnly, define_class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
    sel,
};
use objc2_app_kit::*;
use objc2_foundation::{
    MainThreadMarker, NSArray, NSDate, NSDefaultRunLoopMode, NSObject, NSObjectProtocol, NSPoint,
    NSRect, NSRunLoop, NSSize, NSString, ns_string,
};
use std::cell::{Cell, RefCell};

#[derive(Default)]
struct Pending {
    quit: Cell<bool>,
    documents: RefCell<std::collections::VecDeque<String>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing restrictions. The delegate only runs on the main thread.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Pending]
    struct Delegate;
    // SAFETY: The superclass implements the NSObject protocol.
    unsafe impl NSObjectProtocol for Delegate {}
    // SAFETY: Only a flag is set during AppKit close tracking.
    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowShouldClose:))]
        fn should_close(&self, _: &NSWindow) -> bool {
            self.ivars().quit.set(true);
            false
        }
    }
    // SAFETY: Signatures match the AppKit delegate protocol. Only queue events during callbacks.
    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _: &NSApplication) -> NSApplicationTerminateReply {
            self.ivars().quit.set(true);
            NSApplicationTerminateReply::TerminateCancel
        }

        #[unsafe(method(application:openFiles:))]
        fn open_files(&self, app: &NSApplication, paths: &NSArray<NSString>) {
            if !browser_engine::private_window()
                && !std::env::args_os()
                    .nth(1)
                    .is_some_and(|a| a == "--open-group")
            {
                let mut queue = self.ivars().documents.borrow_mut();
                for path in paths {
                    if queue.len() == 64 {
                        break;
                    }
                    if let Ok(url) = Url::from_file_path(path.to_string())
                        && let Some(local) = browser_engine::local_file_url(url.as_str())
                    {
                        queue.push_back(local);
                    }
                }
            }
            app.replyToOpenOrPrint(NSApplicationDelegateReply::Success);
        }
    }
);

define_class!(
    // SAFETY: NSView supports main-thread subclasses and isFlipped returns BOOL.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    struct Canvas;
    impl Canvas {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool { true }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> *mut NSView {
            // SAFETY: Forward NSView's borrowed hit result unchanged for child controls.
            let hit: *mut NSView = unsafe { msg_send![super(self), hitTest: point] };
            if std::ptr::eq(hit, &**self) { std::ptr::null_mut() } else { hit }
        }
    }
);

fn canvas(root: &NSView) -> Retained<Canvas> {
    // SAFETY: NSView's designated initializer, no extra ivars.
    let view: Retained<Canvas> =
        unsafe { msg_send![Canvas::alloc(root.mtm()), initWithFrame:root.bounds()] };
    view.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    root.addSubview(&view);
    view
}

// Keep the window controls centered on the same row as the address field.
// AppKit resets button positions when a window changes style or size.
fn align_controls(window: &NSWindow, root: &NSView) {
    if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
        return;
    }
    let y = root.bounds().size.height - f64::from(BAR) * 0.5;
    for (kind, x) in [
        (NSWindowButton::CloseButton, 26.),
        (NSWindowButton::MiniaturizeButton, 49.),
        (NSWindowButton::ZoomButton, 72.),
    ] {
        let Some(button) = window.standardWindowButton(kind) else {
            continue;
        };
        // SAFETY: The live window owns the title bar throughout this main-thread layout.
        let Some(parent) = (unsafe { button.superview() }) else {
            continue;
        };
        let center = parent.convertPoint_fromView(NSPoint::new(x, y), Some(root));
        let frame = button.frame();
        let origin = NSPoint::new(
            center.x - frame.size.width * 0.5,
            center.y - frame.size.height * 0.5,
        );
        if frame.origin != origin {
            button.setFrameOrigin(origin);
        }
    }
}

// The outer loop is the only caller of Engine::pump. No timer or delegate
// can reenter it from inside sendEvent: or a nested CEF callback. Leave
// pending input for AppKit before allowing CEF to dispatch its own events.
fn can_pump(app: &NSApplication) -> bool {
    // SAFETY: Both run-loop modes are process-lifetime framework constants.
    let (tracking, normal) = unsafe { (NSEventTrackingRunLoopMode, NSDefaultRunLoopMode) };
    if NSRunLoop::currentRunLoop().currentMode().as_deref() == Some(tracking) {
        return false;
    }
    let input = NSEventMask::LeftMouseDown
        | NSEventMask::LeftMouseUp
        | NSEventMask::RightMouseDown
        | NSEventMask::RightMouseUp
        | NSEventMask::KeyDown;
    app.nextEventMatchingMask_untilDate_inMode_dequeue(
        input,
        Some(&NSDate::distantPast()),
        normal,
        false,
    )
    .is_none()
}

fn menus(app: &NSApplication) {
    let mtm = app.mtm();
    let bar = NSMenu::new(mtm);
    for (name, commands) in [
        (
            "Roam",
            &[
                ("About Roam", sel!(orderFrontStandardAboutPanel:), ""),
                ("Hide Roam", sel!(hide:), "h"),
                ("Hide Others", sel!(hideOtherApplications:), "h"),
                ("Show All", sel!(unhideAllApplications:), ""),
                ("Quit Roam", sel!(terminate:), "q"),
            ][..],
        ),
        (
            "Edit",
            &[
                ("Undo", sel!(undo:), "z"),
                ("Redo", sel!(redo:), "Z"),
                ("Cut", sel!(cut:), "x"),
                ("Copy", sel!(copy:), "c"),
                ("Paste", sel!(paste:), "v"),
                ("Select All", sel!(selectAll:), "a"),
            ][..],
        ),
        (
            "Window",
            &[
                ("Minimize", sel!(performMiniaturize:), "m"),
                ("Zoom", sel!(performZoom:), ""),
            ][..],
        ),
    ] {
        let title = NSString::from_str(name);
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &title);
        // SAFETY: The parent has no action. Child selectors are standard single-sender AppKit actions.
        unsafe {
            bar.addItemWithTitle_action_keyEquivalent(&title, None, ns_string!(""))
                .setSubmenu(Some(&menu));
            for &(label, action, key) in commands {
                if label == "Hide Roam" {
                    menu.addItem(&NSMenuItem::separatorItem(mtm));
                    let services =
                        NSMenu::initWithTitle(NSMenu::alloc(mtm), ns_string!("Services"));
                    menu.addItemWithTitle_action_keyEquivalent(
                        ns_string!("Services"),
                        None,
                        ns_string!(""),
                    )
                    .setSubmenu(Some(&services));
                    app.setServicesMenu(Some(&services));
                }
                if matches!(label, "Hide Roam" | "Quit Roam" | "Cut" | "Select All") {
                    menu.addItem(&NSMenuItem::separatorItem(mtm));
                }
                let item = menu.addItemWithTitle_action_keyEquivalent(
                    &NSString::from_str(label),
                    Some(action),
                    &NSString::from_str(key),
                );
                if label == "Hide Others" {
                    item.setKeyEquivalentModifierMask(
                        NSEventModifierFlags::Command | NSEventModifierFlags::Option,
                    );
                }
            }
        }
        if name == "Window" {
            app.setWindowsMenu(Some(&menu));
        }
    }
    app.setMainMenu(Some(&bar));
}

unsafe extern "C" {
    fn roam_chrome_layers(rail: &NSView, home: &NSView);
    fn roam_set_root(view: *const NSView);
}

pub(super) fn run(s: &mut Window) {
    let mtm = MainThreadMarker::new().unwrap();
    let app = NSApplication::sharedApplication(mtm);
    let delegate = Delegate::alloc(mtm).set_ivars(Pending::default());
    // SAFETY: NSObject initialization after setting all delegate state.
    let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    menus(&app);
    let mask = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Resizable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::FullSizeContentView;
    // SAFETY: AppKit is initialized on the main thread. Rust owns the window until shutdown.
    let window = unsafe {
        let window = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::default(), NSSize::new(1180., 780.)),
            mask,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        window
    };
    window.setTitle(ns_string!("Roam"));
    window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    window.setTitlebarAppearsTransparent(true);
    window.setContentMinSize(NSSize::new(
        if browser_engine::private_window() {
            610.
        } else {
            540.
        },
        320.,
    ));
    window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    window.center();
    let root = window.contentView().unwrap();
    // SAFETY: The window holds the root until after all engine views are detached.
    unsafe {
        roam_set_root(Retained::as_ptr(&root));
    }
    let tiles = canvas(&root);
    let home = canvas(&root);
    let sidebar = canvas(&root);
    home.setWantsLayer(true);
    sidebar.setWantsLayer(true);
    let alert = NSTextField::labelWithString(ns_string!(""), mtm);
    root.addSubview(&alert);
    app.finishLaunching();
    window.makeKeyAndOrderFront(None);
    app.activate();
    let mut previous = NSSize::default();
    loop {
        let done = autoreleasepool(|_| {
            let mut tx = Tx::default();
            let pending = delegate.ivars();
            if pending.quit.replace(false) {
                s.command(30, &mut tx);
            }
            let available = 64 - s.documents.len();
            s.documents
                .extend(pending.documents.borrow_mut().drain(..).take(available));
            if can_pump(&app) {
                s.engine.pump();
            }
            let dirty = poll(s, &mut tx) | s.drain_sidebar(&mut tx);
            if tx.done {
                return true;
            }
            let size = root.bounds().size;
            if dirty || size != previous {
                previous = size;
                let (w, h) = (size.width as f32, size.height as f32);
                let error = s.nav.error.as_deref();
                let top = s.ws.chrome_height() + if error.is_some() { 34. } else { 0. };
                alert.setHidden(error.is_none());
                if let Some(reason) = error {
                    alert.setStringValue(&NSString::from_str(reason));
                    alert.setTextColor(Some(&preferences::Color::srgb(0xf48d2f).ns()));
                    alert.setToolTip(Some(&NSString::from_str(reason)));
                    alert.setFrame(NSRect::new(
                        NSPoint::new(20., size.height - f64::from(top)),
                        NSSize::new(size.width - 40., 28.),
                    ));
                }
                let start = s.focused_kind() == PaneKind::Browser
                    && (s.nav.url == HOME || s.nav.url.is_empty())
                    && error.is_none()
                    && s.uses_start_page()
                    && !s
                        .initial
                        .as_ref()
                        .is_some_and(|first| !first.is_empty() || s.ws.restoring_web_page());
                window.setBackgroundColor(Some(&s.ws.prefs.theme().bg.ns()));
                s.tiles(&tiles, w, h, top);
                s.render_sidebar(&sidebar, &home, w, h, start);
                // SAFETY: Both canvases live on the main thread for the window lifetime.
                unsafe { roam_chrome_layers(&sidebar, &home) };
                s.engine.landscape(
                    start && s.ws.prefs.look.start_page == "Mountains",
                    s.ws.prefs.dark,
                    s.duration() > 0.,
                );
                s.toolbar(w);
                align_controls(&window, &root);
            }
            s.update_hover(&sidebar);
            app.updateWindows();
            let until = NSDate::dateWithTimeIntervalSinceNow(tx.delay.as_secs_f64().max(0.008));
            // SAFETY: AppKit's default mode is a process-lifetime constant.
            let mode = unsafe { NSDefaultRunLoopMode };
            if let Some(event) = app.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::Any,
                Some(&until),
                mode,
                true,
            ) {
                app.sendEvent(&event);
            }
            false
        });
        if done {
            break;
        }
    }
    s.stop();
    app.setDelegate(None);
    window.setDelegate(None);
    window.orderOut(None);
    // SAFETY: No more engine calls can acquire this root.
    unsafe {
        roam_set_root(std::ptr::null());
    }
}
