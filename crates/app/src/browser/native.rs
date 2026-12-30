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
    retry: Cell<bool>,
    documents: RefCell<std::collections::VecDeque<String>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing restrictions. The delegate only runs on the main thread.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Pending]
    struct Delegate;
    impl Delegate {
        #[unsafe(method(retryNavigation:))]
        fn retry_navigation(&self, _: &NSButton) {
            self.ivars().retry.set(true);
        }
    }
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
    let view = canvas_view(root.mtm());
    view.setFrame(root.bounds());
    view.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    root.addSubview(&view);
    view
}

fn canvas_view(mtm: MainThreadMarker) -> Retained<Canvas> {
    // SAFETY: NSView's designated initializer, no extra ivars.
    unsafe { msg_send![Canvas::alloc(mtm), initWithFrame:NSRect::default()] }
}

// The engine keeps window coordinates for its pane hosts. The split's content
// area passes input through to those hosts, while the sidebar and divider are
// handled by AppKit.
#[derive(Default)]
struct SplitState {
    right: Cell<bool>,
    reset: Cell<bool>,
}

define_class!(
    // SAFETY: NSSplitView supports subclassing. The only override filters hits
    // in the transparent content region and leaves divider handling to AppKit.
    #[unsafe(super(NSSplitView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = SplitState]
    struct SidebarSplit;

    impl SidebarSplit {
        #[unsafe(method(isOpaque))]
        fn opaque(&self) -> bool { false }

        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            // Draw only the divider. The content below the split belongs to CEF.
            if let Some(first) = self.first_pane_frame() {
                let bounds = self.bounds();
                let divider = NSRect::new(
                    NSPoint::new(first.origin.x + first.size.width, bounds.origin.y),
                    NSSize::new(self.dividerThickness(), bounds.size.height),
                );
                self.drawDividerInRect(divider);
            }
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> *mut NSView {
            // SAFETY: The parent is retained for the coordinate conversion.
            let parent = unsafe { self.superview() };
            let local = self.convertPoint_fromView(point, parent.as_deref());
            if let Some(first) = self.first_pane_frame() {
                let divider = first.origin.x + first.size.width;
                let content = if self.ivars().right.get() {
                    local.x < divider - 6.
                } else {
                    local.x > divider + self.dividerThickness() + 6.
                };
                if content {
                    return std::ptr::null_mut();
                }
            }
            // SAFETY: Forward the original superview coordinates to NSSplitView.
            unsafe { msg_send![super(self), hitTest: point] }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            if event.clickCount() == 2
                && self.first_pane_frame().is_some_and(|first| {
                    (point.x - first.origin.x - first.size.width).abs() <= 6.
                })
            {
                self.ivars().reset.set(true);
                return;
            }
            // SAFETY: AppKit handles tracking and divider movement.
            unsafe { msg_send![super(self), mouseDown: event] }
        }
    }
);

impl SidebarSplit {
    fn first_pane_frame(&self) -> Option<NSRect> {
        self.subviews()
            .iter()
            .map(|view| view.frame())
            .min_by(|a, b| a.origin.x.total_cmp(&b.origin.x))
    }
}

struct SidebarHost {
    controller: Retained<NSSplitViewController>,
    split: Retained<SidebarSplit>,
    rail: Retained<Canvas>,
    item: Retained<NSSplitViewItem>,
    right: bool,
    applied_width: f64,
}

#[derive(Clone, Copy)]
enum SidebarResize {
    Width(f32),
    Reset,
}

fn divider_position(window_width: f64, rail_width: f64, thickness: f64, right: bool) -> f64 {
    if right {
        window_width - rail_width - thickness
    } else {
        rail_width
    }
}

impl SidebarHost {
    fn new(root: &NSView) -> Self {
        let mtm = root.mtm();
        let alloc = SidebarSplit::alloc(mtm).set_ivars(SplitState::default());
        // SAFETY: Initialize the split view with its routing state installed.
        let split: Retained<SidebarSplit> =
            unsafe { msg_send![super(alloc), initWithFrame:NSRect::default()] };
        split.setVertical(true);
        split.setDividerStyle(NSSplitViewDividerStyle::Thin);
        let controller = NSSplitViewController::new(mtm);
        controller.setSplitView(&split);
        let rail = canvas_view(mtm);
        let rail_controller = NSViewController::new(mtm);
        rail_controller.setView(&rail);
        let item = NSSplitViewItem::splitViewItemWithViewController(&rail_controller);
        item.setCanCollapse(false);
        item.setCanCollapseFromWindowResize(false);
        let content_controller = NSViewController::new(mtm);
        content_controller.setView(&canvas_view(mtm));
        let content = NSSplitViewItem::splitViewItemWithViewController(&content_controller);
        content.setCanCollapse(false);
        controller.addSplitViewItem(&item);
        controller.addSplitViewItem(&content);
        let view = controller.view();
        view.setHidden(true);
        root.addSubview(&view);
        Self {
            controller,
            split,
            rail,
            item,
            right: false,
            applied_width: 0.,
        }
    }

    fn resized(&self) -> Option<SidebarResize> {
        if self.controller.view().isHidden() {
            return None;
        }
        if self.split.ivars().reset.replace(false) {
            return Some(SidebarResize::Reset);
        }
        let width = self.rail.frame().size.width;
        ((width - self.applied_width).abs() >= 0.5).then_some(SidebarResize::Width(width as f32))
    }

    fn layout(&mut self, root: &NSView, width: f32, right: bool, top: f32) {
        let view = self.controller.view();
        if width <= 0. {
            view.setHidden(true);
            self.applied_width = 0.;
            return;
        }
        let bounds = root.bounds();
        let height = (bounds.size.height - f64::from(top)).max(0.);
        let frame = NSRect::new(
            NSPoint::new(0., if root.isFlipped() { f64::from(top) } else { 0. }),
            NSSize::new(bounds.size.width, height),
        );
        if self.right != right {
            self.controller.removeSplitViewItem(&self.item);
            self.split.ivars().right.set(right);
            self.controller
                .insertSplitViewItem_atIndex(&self.item, if right { 1 } else { 0 });
            self.right = right;
        }
        if view.frame() != frame {
            view.setFrame(frame);
        }
        let max = (bounds.size.width * 0.45).floor().min(400.);
        self.item.setMinimumThickness(180_f64.min(max));
        self.item.setMaximumThickness(max);
        view.setHidden(false);
        let wanted = f64::from(width);
        if (self.rail.frame().size.width - wanted).abs() >= 0.5 {
            let position = divider_position(
                bounds.size.width,
                wanted,
                self.split.dividerThickness(),
                right,
            );
            self.split.setPosition_ofDividerAtIndex(position, 0);
        }
        self.applied_width = self.rail.frame().size.width;
    }
}

#[cfg(test)]
mod sidebar_host_tests {
    use super::divider_position;

    #[test]
    fn divider_keeps_requested_rail_width_on_either_side() {
        assert_eq!(divider_position(1180., 246., 1., false), 246.);
        assert_eq!(divider_position(1180., 246., 1., true), 933.);
        assert_eq!(divider_position(540., 180., 1., true), 359.);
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
                ("Hide Others", sel!(hideOtherApplications:), ""),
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
                ("Bring All to Front", sel!(arrangeInFront:), ""),
            ][..],
        ),
        ("Help", &[("Roam Help", sel!(showHelp:), "?")][..]),
    ] {
        let title = NSString::from_str(name);
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &title);
        // SAFETY: The parent has no action. Child selectors are standard single-sender AppKit actions.
        unsafe {
            bar.addItemWithTitle_action_keyEquivalent(&title, None, ns_string!(""))
                .setSubmenu(Some(&menu));
            for &(label, action, key) in commands {
                menu.addItemWithTitle_action_keyEquivalent(
                    &NSString::from_str(label),
                    Some(action),
                    &NSString::from_str(key),
                );
            }
        }
        if name == "Window" {
            app.setWindowsMenu(Some(&menu));
        }
        if name == "Help" {
            app.setHelpMenu(Some(&menu));
        }
        if name == "Roam" {
            let services = NSMenu::initWithTitle(NSMenu::alloc(mtm), ns_string!("Services"));
            // SAFETY: Services is a submenu holder with no action.
            unsafe {
                menu.insertItemWithTitle_action_keyEquivalent_atIndex(
                    ns_string!("Services"),
                    None,
                    ns_string!(""),
                    1,
                )
                .setSubmenu(Some(&services));
            }
            app.setServicesMenu(Some(&services));
        }
    }
    app.setMainMenu(Some(&bar));
}

unsafe extern "C" {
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
    window.setToolbarStyle(NSWindowToolbarStyle::Unified);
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
    let start_page = canvas(&root);
    let mut sidebar = SidebarHost::new(&root);
    let alert = NSTextField::labelWithString(ns_string!(""), mtm);
    alert.setSelectable(true);
    alert.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    let retry = NSButton::new(mtm);
    retry.setTitle(ns_string!("Retry"));
    retry.setBezelStyle(NSBezelStyle::Glass);
    // SAFETY: The window delegate implements retryNavigation: and outlives the button.
    unsafe {
        retry.setTarget(Some(&delegate));
        retry.setAction(Some(sel!(retryNavigation:)));
    }
    root.addSubview(&alert);
    root.addSubview(&retry);
    app.finishLaunching();
    window.makeKeyAndOrderFront(None);
    app.activate();
    let mut previous = NSSize::default();
    loop {
        let done = autoreleasepool(|_| {
            let mut tx = Tx::default();
            let pending = delegate.ivars();
            if pending.retry.replace(false) && s.nav.error.is_some() {
                s.perform(Action::Reload, &mut tx);
            }
            if pending.quit.replace(false) {
                s.command(30, &mut tx);
            }
            let available = 64 - s.documents.len();
            s.documents
                .extend(pending.documents.borrow_mut().drain(..).take(available));
            if can_pump(&app) {
                s.engine.pump();
            }
            let size = root.bounds().size;
            // A native divider may track in a nested AppKit run loop. Read its
            // final width before the next layout can restore the old position.
            let resized = if size == previous {
                sidebar.resized()
            } else {
                None
            };
            match resized {
                Some(SidebarResize::Width(width)) => s.sidebar_resized(width, size.width as f32),
                Some(SidebarResize::Reset) => s.sidebar_reset_width(),
                None => {}
            }
            let dirty = poll(s, &mut tx) | s.drain_sidebar(&mut tx) | resized.is_some();
            if tx.done {
                return true;
            }
            if dirty || size != previous {
                previous = size;
                let (w, h) = (size.width as f32, size.height as f32);
                let error = s.nav.error.as_deref();
                let top = s.ws.chrome_height() + if error.is_some() { 34. } else { 0. };
                alert.setHidden(error.is_none());
                retry.setHidden(error.is_none());
                if let Some(reason) = error {
                    let details = NSString::from_str(reason);
                    alert.setStringValue(&details);
                    alert.setToolTip(Some(&details));
                    retry.setFrame(NSRect::new(
                        NSPoint::new(size.width - 84., size.height - f64::from(top) + 3.),
                        NSSize::new(72., 28.),
                    ));
                    alert.setFrame(NSRect::new(
                        NSPoint::new(20., size.height - f64::from(top)),
                        NSSize::new((size.width - 110.).max(0.), 25.),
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
                let (rail_width, right) = s.sidebar_geometry(w);
                sidebar.layout(&root, rail_width, right, top);
                if rail_width > 0. {
                    s.render_rail(&sidebar.rail, rail_width, (h - top).max(0.));
                }
                s.render_sidebar(&start_page, w, h, start);
                let landscape = s.ws.start_landscape();
                s.engine.landscape(
                    start && landscape.is_some(),
                    landscape.unwrap_or(s.ws.prefs.dark),
                    s.duration() > 0.,
                );
                s.toolbar(w);
            }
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
