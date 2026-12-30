use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_char, c_void};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadOnly, define_class, extern_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSApplication, NSEvent, NSImage, NSMenu, NSMenuItem,
    NSResponder, NSTextField, NSView,
};
use objc2_foundation::{NSNumber, NSObject, NSPoint, NSRange, NSRect, NSSize, NSString};
use objc2_metal::{MTLClearColor, MTLCreateSystemDefaultDevice};

use super::{agent, emit, mtm, root, terminal, tiles};

#[link(name = "MetalKit", kind = "framework")]
unsafe extern "C" {}

extern_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    struct MTKView;
);

struct MetalState {
    queue: Retained<AnyObject>,
    field: RefCell<Option<Retained<NSTextField>>>,
    command: RefCell<Option<Retained<AnyObject>>>,
}

define_class!(
    // SAFETY: MTKView supports AppKit view subclassing on the main thread.
    #[unsafe(super = MTKView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = MetalState]
    struct RoamMetalTest;

    impl RoamMetalTest {
        #[unsafe(method(layout))]
        fn layout(&self) {
            // SAFETY: Forward the NSView layout method to the superclass.
            unsafe { let _: () = msg_send![super(self), layout]; }
            if let Some(field) = self.ivars().field.borrow().as_ref() {
                let bounds = self.bounds();
                let width = (bounds.size.width - 24.0).clamp(1.0, 270.0);
                field.setFrame(NSRect::new(
                    NSPoint::new((bounds.size.width - width) / 2.0, bounds.size.height / 2.0 - 12.0),
                    NSSize::new(width, 24.0),
                ));
            }
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            // SAFETY: These selectors and argument types are defined by MTKView and Metal.
            unsafe {
                let _: () = msg_send![self, setClearColor: MTLClearColor {
                    red: 0.033, green: 0.083, blue: 0.15, alpha: 1.0
                }];
                let pass: Option<Retained<AnyObject>> = msg_send![self, currentRenderPassDescriptor];
                let Some(pass) = pass else { return };
                let drawable: Option<Retained<AnyObject>> = msg_send![self, currentDrawable];
                let Some(drawable) = drawable else { return };
                let command: Option<Retained<AnyObject>> = msg_send![&*self.ivars().queue, commandBuffer];
                let Some(command) = command else { return };
                let encoder: Option<Retained<AnyObject>> =
                    msg_send![&*command, renderCommandEncoderWithDescriptor: &*pass];
                let Some(encoder) = encoder else { return };
                let _: () = msg_send![&*encoder, endEncoding];
                let _: () = msg_send![&*command, presentDrawable: &*drawable];
                let _: () = msg_send![&*command, commit];
                *self.ivars().command.borrow_mut() = Some(command);
            }
        }
    }
);

fn string(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

fn metal(view: &NSView) -> Option<&RoamMetalTest> {
    view.downcast_ref::<RoamMetalTest>()
}

pub(super) fn is_metal_view(view: &NSView) -> bool {
    metal(view).is_some()
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_test_surface(pane: i32) -> *mut c_void {
    let Some(device) = MTLCreateSystemDefaultDevice() else {
        return std::ptr::null_mut();
    };
    // SAFETY: The device implements MTLDevice and creates a retained command queue.
    let queue: Option<Retained<AnyObject>> = unsafe { msg_send![&*device, newCommandQueue] };
    let Some(queue) = queue else {
        return std::ptr::null_mut();
    };
    let tile = tiles::roam_tile(pane).cast::<NSView>();
    if tile.is_null() {
        return std::ptr::null_mut();
    }
    let this = RoamMetalTest::alloc(mtm()).set_ivars(MetalState {
        queue,
        field: RefCell::new(None),
        command: RefCell::new(None),
    });
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 200.0));
    // SAFETY: MTKView's initializer accepts a frame and an MTLDevice.
    let surface: Option<Retained<RoamMetalTest>> =
        unsafe { msg_send![super(this), initWithFrame: frame, device: &*device] };
    let Some(surface) = surface else {
        return std::ptr::null_mut();
    };
    // SAFETY: MTKView exposes these Boolean setters.
    unsafe {
        let _: () = msg_send![&*surface, setPaused: true];
        let _: () = msg_send![&*surface, setEnableSetNeedsDisplay: true];
    }
    let field = NSTextField::textFieldWithString(&string(""), mtm());
    field.setPlaceholderString(Some(&string("Metal test · Type to check focus")));
    surface.addSubview(&field);
    *surface.ivars().field.borrow_mut() = Some(field);
    // SAFETY: roam_tile returns the live NSView for this pane. The tile retains its child.
    unsafe { &*tile }.addSubview(&surface);
    (&*surface as *const RoamMetalTest).cast_mut().cast()
}

pub(super) fn surface_focus(child: &NSView) {
    if agent::is_agent(child) {
        agent::focus(child);
    } else if terminal::is_terminal(child) {
        terminal::focus(child);
    } else if let Some(surface) = metal(child)
        && let Some(field) = surface.ivars().field.borrow().as_ref()
        && field.currentEditor().is_none()
        && let Some(window) = surface.window()
    {
        window.makeFirstResponder(Some(field));
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_surface_focus(handle: *mut c_void) {
    // SAFETY: The caller supplies a live AppKit view or a null handle.
    if let Some(view) = unsafe { handle.cast::<NSView>().as_ref() } {
        surface_focus(view);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_surface_dirty(handle: *mut c_void) -> bool {
    // SAFETY: The caller supplies a live AppKit view or a null handle.
    let Some(view) = (unsafe { handle.cast::<NSView>().as_ref() }) else {
        return false;
    };
    if agent::is_agent(view) {
        return agent::busy(view);
    }
    if terminal::is_terminal(view) {
        return terminal::busy(view);
    }
    let Some(surface) = metal(view) else {
        return false;
    };
    let field = surface.ivars().field.borrow();
    let Some(field) = field.as_ref() else {
        return false;
    };
    let value = field
        .currentEditor()
        .map_or_else(|| field.stringValue(), |editor| editor.string());
    value.length() > 0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_surface_clear(handle: *mut c_void) {
    // SAFETY: The caller supplies a live AppKit view or a null handle.
    let Some(view) = (unsafe { handle.cast::<NSView>().as_ref() }) else {
        return;
    };
    let Some(surface) = metal(view) else { return };
    if let Some(field) = surface.ivars().field.borrow().as_ref() {
        let empty = string("");
        if let Some(editor) = field.currentEditor() {
            editor.setString(&empty);
        }
        field.setStringValue(&empty);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_surface_probe(handle: *mut c_void, compose: bool) -> bool {
    // SAFETY: The caller supplies a live AppKit view or a null handle.
    let Some(view) = (unsafe { handle.cast::<NSView>().as_ref() }) else {
        return false;
    };
    let Some(surface) = metal(view) else {
        return false;
    };
    let field = surface.ivars().field.borrow();
    let Some(editor) = field.as_ref().and_then(|field| field.currentEditor()) else {
        return false;
    };
    let Some(window) = surface.window() else {
        return false;
    };
    let Some(responder) = window.firstResponder() else {
        return false;
    };
    if std::ptr::from_ref(&*editor).cast::<()>() != std::ptr::from_ref(&*responder).cast::<()>() {
        return false;
    }
    // SAFETY: The field editor implements NSTextInputClient.
    unsafe {
        if compose {
            let replacement = NSRange::new(usize::MAX, 0);
            let _: () = msg_send![&*editor, setMarkedText: &*string("に"),
                selectedRange: NSRange::new(1, 0), replacementRange: replacement];
            let marked: bool = msg_send![&*editor, hasMarkedText];
            if !marked {
                return false;
            }
            let _: () =
                msg_send![&*editor, insertText: &*string("日本"), replacementRange: replacement];
        }
        let marked: bool = msg_send![&*editor, hasMarkedText];
        let status: usize = surface
            .ivars()
            .command
            .borrow()
            .as_ref()
            .map_or(0, |command| msg_send![&**command, status]);
        editor.string().isEqualToString(&string("日本")) && !marked && status == 4
    }
}

#[derive(Clone, Copy, Default)]
struct PaneState {
    zoom: bool,
    multiple: bool,
    can_detach: bool,
}

thread_local! {
    static PANE_STATE: Cell<PaneState> = Cell::new(PaneState::default());
    static QUIT_ALERT: RefCell<Option<Retained<NSAlert>>> = const { RefCell::new(None) };
}

pub(super) fn set_state(zoom: bool, multiple: bool, can_detach: bool) {
    let zoom_changed = PANE_STATE.get().zoom != zoom;
    PANE_STATE.set(PaneState {
        zoom,
        multiple,
        can_detach,
    });
    if zoom_changed {
        tiles::set_header_zoom(zoom);
    }
}

struct PaneAction {
    code: i32,
    title: &'static CStr,
    icon: &'static str,
}

const ACTIONS: &[PaneAction] = &[
    PaneAction {
        code: 13,
        title: c"Split Right",
        icon: "rectangle.split.2x1",
    },
    PaneAction {
        code: 14,
        title: c"Split Down",
        icon: "rectangle.split.1x2",
    },
    PaneAction {
        code: 16,
        title: c"Zoom Pane",
        icon: "arrow.up.left.and.arrow.down.right",
    },
    PaneAction {
        code: 22,
        title: c"Move Pane to New Tab",
        icon: "macwindow.badge.plus",
    },
    PaneAction {
        code: 24,
        title: c"Detach Pane",
        icon: "macwindow.on.rectangle",
    },
    PaneAction {
        code: 15,
        title: c"Close Pane",
        icon: "xmark",
    },
];

fn action_at(index: usize) -> Option<&'static PaneAction> {
    let state = PANE_STATE.get();
    ACTIONS
        .iter()
        .filter(|a| (a.code != 22 || state.multiple) && (a.code != 24 || state.can_detach))
        .nth(index)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_pane_action(index: usize, code: *mut i32) -> *const c_char {
    let Some(action) = action_at(index) else {
        return std::ptr::null();
    };
    // SAFETY: The caller supplies a writable code pointer or a null pointer.
    let Some(code) = (unsafe { code.as_mut() }) else {
        return std::ptr::null();
    };
    *code = action.code;
    if PANE_STATE.get().zoom && *code == 16 {
        c"Unzoom Pane".as_ptr()
    } else {
        action.title.as_ptr()
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_detached(pane: i32) -> bool {
    tiles::is_detached(pane)
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_dispatch_pane(pane: i32, code: i32) {
    emit(132, pane as f32, code as f32);
}

pub(super) fn pane_item(menu: &NSMenu, pane: i32, code: i32, title: &str, icon: &str) {
    let app = NSApplication::sharedApplication(mtm());
    // SAFETY: NSApplication implements paneAction: and is retained for the app lifetime.
    let item = unsafe {
        menu.addItemWithTitle_action_keyEquivalent(
            &string(title),
            Some(sel!(paneAction:)),
            &string(""),
        )
    };
    item.setTag(code as isize);
    let represented = NSNumber::numberWithInt(pane);
    // SAFETY: The application is the permanent target and the item retains its represented object.
    unsafe {
        item.setTarget(Some(&app));
        item.setRepresentedObject(Some(&represented));
    }
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&string(icon), None);
    item.setImage(image.as_deref());
}

pub(super) fn append_pane_actions(menu: &NSMenu, pane: i32) {
    if menu.numberOfItems() != 0 {
        menu.addItem(&NSMenuItem::separatorItem(mtm()));
    }
    if tiles::is_detached(pane) {
        pane_item(
            menu,
            pane,
            90,
            "Return to Workspace",
            "rectangle.inset.filled",
        );
        return;
    }
    for action in (0..).map_while(action_at) {
        let unzoom = PANE_STATE.get().zoom && action.code == 16;
        let title = if unzoom {
            "Unzoom Pane"
        } else {
            action.title.to_str().unwrap_or_default()
        };
        let icon = if unzoom {
            "arrow.down.right.and.arrow.up.left"
        } else {
            action.icon
        };
        pane_item(menu, pane, action.code, title, icon);
    }
}

pub(super) fn header_menu(pane: i32, web: bool, terminal: bool, agent: bool) -> Retained<NSMenu> {
    let menu = NSMenu::new(mtm());
    if agent {
        pane_item(&menu, pane, 134, "New Conversation", "square.and.pencil");
        pane_item(&menu, pane, 135, "Conversation History", "clock");
    } else if web {
        pane_item(&menu, pane, 1, "Open Location…", "magnifyingglass");
        pane_item(&menu, pane, 21, "Duplicate Pane", "plus.square.on.square");
        pane_item(
            &menu,
            pane,
            5,
            "Developer Tools",
            "chevron.left.forwardslash.chevron.right",
        );
    } else if terminal {
        pane_item(&menu, pane, 111, "Find in Terminal…", "magnifyingglass");
        pane_item(&menu, pane, 112, "Clear Terminal", "eraser");
    }
    append_pane_actions(&menu, pane);
    menu
}

pub(super) fn show_header_menu(
    pane: i32,
    web: bool,
    terminal: bool,
    agent: bool,
    event: &NSEvent,
    view: &NSView,
) {
    NSMenu::popUpContextMenu_withEvent_forView(
        &header_menu(pane, web, terminal, agent),
        event,
        view,
    );
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_confirm_quit() {
    let alert = NSAlert::new(mtm());
    alert.setMessageText(&string("Quit Roam?"));
    alert.setInformativeText(&string(
        "Active agent turns and terminal jobs will stop. Codex conversations can be reopened.",
    ));
    alert.addButtonWithTitle(&string("Quit"));
    alert
        .addButtonWithTitle(&string("Cancel"))
        .setKeyEquivalent(&string("\u{1b}"));
    let Some(window) = root().window() else {
        return;
    };
    let completion = RcBlock::new(|result: isize| {
        QUIT_ALERT.with(|slot| {
            slot.borrow_mut().take();
        });
        emit(
            if result == NSAlertFirstButtonReturn {
                75
            } else {
                76
            },
            0.0,
            0.0,
        );
    });
    QUIT_ALERT.with(|slot| *slot.borrow_mut() = Some(alert.clone()));
    alert.beginSheetModalForWindow_completionHandler(&window, Some(&completion));
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_cancel_test_quit() {
    let alert = QUIT_ALERT.with(|slot| slot.borrow().clone());
    if let Some(alert) = alert {
        let buttons = alert.buttons();
        if buttons.count() > 1 {
            // SAFETY: The second button is the Cancel button of this alert.
            unsafe { buttons.objectAtIndex(1).performClick(None) };
        }
    }
}
