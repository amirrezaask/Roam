use std::cell::{Cell, RefCell};
use std::rc::Weak;

use objc2::rc::{Allocated, Retained};
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSButton, NSColor, NSEvent, NSResponder, NSTextView, NSView};
use objc2_foundation::{MainThreadMarker, NSNotification, NSObjectProtocol, NSRect, NSSize};

use super::Core;

// AppKit's target/action and delegate references are weak. The Rust Composer owns Core.
#[derive(Default)]
pub(super) struct ViewIvars {
    pub core: RefCell<Weak<Core>>,
}

define_class!(
    // SAFETY: NSView supports subclassing and the overrides use AppKit's signatures.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ViewIvars]
    pub(super) struct ComposerView;

    // SAFETY: NSObjectProtocol has no additional requirements.
    unsafe impl NSObjectProtocol for ComposerView {}

    impl ComposerView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool { true }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            // SAFETY: Forward the NSView override to its superclass.
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            let core = self.ivars().core.borrow().upgrade();
            if let Some(core) = core { core.resized(size.width); }
        }

        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &AnyObject) {
            if let Some(core) = self.ivars().core.borrow().upgrade() {
                core.update_button_menu(menu);
            }
        }

        #[unsafe(method(composerAction:))]
        fn action(&self, sender: &AnyObject) {
            let core = self.ivars().core.borrow().upgrade();
            if let Some(core) = core {
                // SAFETY: All our action senders are NSControls or NSMenuItems.
                let tag: isize = unsafe { msg_send![sender, tag] };
                core.action(tag, sender);
            }
        }

        #[unsafe(method(textDidChange:))]
        fn text_did_change(&self, _notification: &NSNotification) {
            let core = self.ivars().core.borrow().upgrade();
            if let Some(core) = core { core.changed(); }
        }

        #[unsafe(method(textViewDidChangeSelection:))]
        fn selection_did_change(&self, _notification: &NSNotification) {
            let core = self.ivars().core.borrow().upgrade();
            if let Some(core) = core { core.update_suggestions(); }
        }

        #[unsafe(method(captureFinished:))]
        fn capture_finished(&self, timer: &AnyObject) {
            if let Some(core) = self.ivars().core.borrow().upgrade() { core.capture_finished(timer); }
        }

        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, sender: &AnyObject) -> usize {
            let core = self.ivars().core.borrow().upgrade();
            if core.is_some_and(|core| core.accepts_drag(sender)) { 1 } else { 0 }
        }

        #[unsafe(method(draggingExited:))]
        fn dragging_exited(&self, _sender: &AnyObject) {
            if let Some(core) = self.ivars().core.borrow().upgrade() { core.dragging(false); }
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self, sender: &AnyObject) -> bool {
            self.ivars().core.borrow().upgrade().is_some_and(|core| core.perform_drag(sender))
        }
    }
);

impl ComposerView {
    pub(super) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ViewIvars::default());
        // SAFETY: The NSView initializer initializes the allocated subclass.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }
}

define_class!(
    // SAFETY: NSTextView supports subclassing. Overrides forward unhandled events.
    #[unsafe(super = NSTextView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ViewIvars]
    pub(super) struct ComposerEditor;

    // SAFETY: NSObjectProtocol has no additional requirements.
    unsafe impl NSObjectProtocol for ComposerEditor {}

    impl ComposerEditor {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, dirty: NSRect) {
            // SAFETY: NSTextView draws its text and selection before the placeholder.
            let _: () = unsafe { msg_send![super(self), drawRect: dirty] };
            if !super::text(self).is_empty() { return; }
            let name = self.ivars().core.borrow().upgrade()
                .map(|core| super::value_string(&core.state.borrow().model, "harnessName"))
                .filter(|name| !name.is_empty()).unwrap_or_else(|| "agent".into());
            let hint = super::ns(&format!("Work with {name}"));
            let attributes = super::object(c"NSMutableDictionary");
            // SAFETY: AppKit defines these immutable attribute keys.
            let (font_key, color_key) = unsafe {
                (objc2_app_kit::NSFontAttributeName, objc2_app_kit::NSForegroundColorAttributeName)
            };
            // SAFETY: NSTextView exposes its current font.
            let font: Option<Retained<AnyObject>> = unsafe { msg_send![self, font] };
            if let Some(font) = font {
                // SAFETY: The dictionary retains the font under the AppKit font key.
                let _: () = unsafe { msg_send![&*attributes, setObject: &*font, forKey: font_key] };
            }
            // SAFETY: NSColor supplies a color for the foreground attribute.
            let ink: Retained<NSColor> = unsafe { msg_send![&*NSColor::labelColor(), colorWithAlphaComponent: 0.48_f64] };
            // SAFETY: Draw the placeholder with the matching AppKit attributes.
            unsafe {
                let _: () = msg_send![&*attributes, setObject: &*ink, forKey: color_key];
                let _: () = msg_send![&*hint, drawAtPoint: objc2_foundation::NSPoint::new(0.0, 3.0), withAttributes: &*attributes];
            }
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            // SAFETY: NSTextView implements hasMarkedText.
            let marked: bool = unsafe { msg_send![self, hasMarkedText] };
            let core = self.ivars().core.borrow().upgrade();
            if !marked && core.is_some_and(|core| core.handle_key(event)) { return; }
            // SAFETY: Forward the event to NSTextView.
            let _: () = unsafe { msg_send![super(self), keyDown: event] };
        }

        #[unsafe(method(paste:))]
        fn paste(&self, sender: Option<&AnyObject>) {
            if let Some(core) = self.ivars().core.borrow().upgrade() && core.paste_general() {
                return;
            }
            // SAFETY: Forward ordinary text pastes to NSTextView.
            let _: () = unsafe { msg_send![super(self), paste: sender] };
        }

        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            // SAFETY: Forward to NSTextView's responder implementation.
            let result: bool = unsafe { msg_send![super(self), becomeFirstResponder] };
            if result && let Some(core) = self.ivars().core.borrow().upgrade() {
                core.focus_changed(true);
            }
            result
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> bool {
            // SAFETY: Forward to NSTextView's responder implementation.
            let result: bool = unsafe { msg_send![super(self), resignFirstResponder] };
            if result && let Some(core) = self.ivars().core.borrow().upgrade() {
                core.focus_changed(false);
            }
            result
        }

        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, sender: &AnyObject) -> usize {
            if self.ivars().core.borrow().upgrade().is_some_and(|core| core.accepts_drag(sender)) {
                return 1;
            }
            // SAFETY: NSTextView handles other drag types.
            unsafe { msg_send![super(self), draggingEntered: sender] }
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self, sender: &AnyObject) -> bool {
            if self.ivars().core.borrow().upgrade().is_some_and(|core| core.perform_drag(sender)) {
                return true.into();
            }
            // SAFETY: NSTextView handles other drag types.
            let result: objc2::runtime::Bool = unsafe { msg_send![super(self), performDragOperation: sender] };
            result.as_bool()
        }
    }
);

impl ComposerEditor {
    pub(super) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ViewIvars::default());
        // SAFETY: NSTextView initializes the allocated subclass.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }
}

#[derive(Default)]
pub(super) struct SurfaceIvars {
    pub core: RefCell<Weak<Core>>,
    pub radius: Cell<f64>,
}

define_class!(
    // SAFETY: NSView supports subclassing and drawRect has AppKit's signature.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = SurfaceIvars]
    pub(super) struct ComposerSurface;

    // SAFETY: NSObjectProtocol has no additional requirements.
    unsafe impl NSObjectProtocol for ComposerSurface {}

    impl ComposerSurface {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool { true }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let radius = self.ivars().radius.get();
            if radius == 0.0 { return; }
            let focused = self.ivars().core.borrow().upgrade().is_some_and(|core| core.is_focused() || core.state.borrow().dragging);
            // SAFETY: These are AppKit drawing methods, called within drawRect on the main thread.
            unsafe {
                let bounds: NSRect = msg_send![self, bounds];
                let dark = super::super::dark_ui();
                let color = super::color(if dark { 0.16 } else { 0.995 }, 1.0);
                let path_class = objc2::class!(NSBezierPath);
                let rect = NSRect::new(
                    objc2_foundation::NSPoint::new(bounds.origin.x + 0.5, bounds.origin.y + 0.5),
                    NSSize::new((bounds.size.width - 1.0).max(0.0), (bounds.size.height - 1.0).max(0.0)),
                );
                let path: Retained<AnyObject> = msg_send![path_class, bezierPathWithRoundedRect: rect, xRadius: radius, yRadius: radius];
                let _: () = msg_send![&*color, setFill];
                let _: () = msg_send![&*path, fill];
                let border = if focused { super::super::accent() } else { super::color(if dark { 0.28 } else { 0.86 }, 1.0) };
                let _: () = msg_send![&*border, setStroke];
                let _: () = msg_send![&*path, setLineWidth: 1.0_f64];
                let _: () = msg_send![&*path, stroke];
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            if let Some(core) = self.ivars().core.borrow().upgrade() { core.focus_editor(); }
        }
    }
);

impl ComposerSurface {
    pub(super) fn new(mtm: MainThreadMarker, radius: f64) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(SurfaceIvars::default());
        // SAFETY: NSView initializes the allocated subclass.
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        this.ivars().radius.set(radius);
        this
    }
}

pub(super) fn is_editor(editor: &ComposerEditor, responder: &NSResponder) -> bool {
    std::ptr::eq(
        editor as *const ComposerEditor as *const (),
        responder as *const NSResponder as *const (),
    )
}

#[derive(Default)]
pub(super) struct PrimaryIvars {
    blue: Cell<bool>,
    hovered: Cell<bool>,
    pressed: Cell<bool>,
}

define_class!(
    // SAFETY: NSButton supports subclassing and the overrides match AppKit selectors.
    #[unsafe(super = NSButton)]
    #[thread_kind = MainThreadOnly]
    #[ivars = PrimaryIvars]
    pub(super) struct ComposerPrimary;

    // SAFETY: NSObjectProtocol has no additional requirements.
    unsafe impl NSObjectProtocol for ComposerPrimary {}

    impl ComposerPrimary {
        #[unsafe(method(setComposerPrimaryBlue:))]
        fn set_blue(&self, blue: bool) {
            self.ivars().blue.set(blue);
            let tint = if blue { NSColor::whiteColor() } else { NSColor::windowBackgroundColor() };
            // SAFETY: NSButton accepts a content tint color.
            let _: () = unsafe { msg_send![self, setContentTintColor: &*tint] };
            // SAFETY: Invalidate the live NSButton after its tint changes.
            let _: () = unsafe { msg_send![self, setNeedsDisplay: true] };
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.ivars().hovered.set(true);
            // SAFETY: Request a redraw of the button's hover state.
            let _: () = unsafe { msg_send![self, setNeedsDisplay: true] };
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.ivars().hovered.set(false);
            // SAFETY: Request a redraw of the button's hover state.
            let _: () = unsafe { msg_send![self, setNeedsDisplay: true] };
        }

        #[unsafe(method(highlight:))]
        fn highlight(&self, pressed: bool) {
            self.ivars().pressed.set(pressed);
            // SAFETY: Preserve NSButton's native tracking and highlighting.
            let _: () = unsafe { msg_send![super(self), highlight: pressed] };
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, dirty: NSRect) {
            // SAFETY: These AppKit drawing calls execute inside drawRect.
            unsafe {
                let bounds: NSRect = msg_send![self, bounds];
                let inset = if self.ivars().pressed.get() { 6.0 } else { 5.0 };
                let circle = NSRect::new(
                    objc2_foundation::NSPoint::new(bounds.origin.x + inset, bounds.origin.y + inset),
                    NSSize::new((bounds.size.width - 2.0 * inset).max(0.0), (bounds.size.height - 2.0 * inset).max(0.0)),
                );
                let enabled: bool = msg_send![self, isEnabled];
                let fill = if !enabled {
                    super::color(if super::super::dark_ui() { 0.34 } else { 0.78 }, 1.0)
                } else if self.ivars().blue.get() {
                    let brightness = if self.ivars().pressed.get() { 0.76 } else if self.ivars().hovered.get() { 0.88 } else { 1.0 };
                    NSColor::colorWithSRGBRed_green_blue_alpha(58.0 / 255.0 * brightness, 131.0 / 255.0 * brightness, 247.0 / 255.0 * brightness, 1.0)
                } else {
                    msg_send![&*NSColor::labelColor(), colorWithAlphaComponent: if self.ivars().pressed.get() { 0.65_f64 } else if self.ivars().hovered.get() { 0.82_f64 } else { 1.0_f64 }]
                };
                let path: Retained<AnyObject> = msg_send![objc2::class!(NSBezierPath), bezierPathWithOvalInRect: circle];
                let _: () = msg_send![&*fill, setFill];
                let _: () = msg_send![&*path, fill];
                let _: () = msg_send![super(self), drawRect: dirty];
            }
        }
    }
);

impl ComposerPrimary {
    pub(super) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(PrimaryIvars::default());
        // SAFETY: NSButton initializes the allocated subclass.
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        // SAFETY: NSTrackingArea retains the owner weakly and follows the visible rect.
        unsafe {
            let allocated: Allocated<AnyObject> = msg_send![objc2::class!(NSTrackingArea), alloc];
            let area: Retained<AnyObject> = msg_send![allocated, initWithRect: NSRect::ZERO, options: 0x221_usize, owner: &*this, userInfo: None::<&AnyObject>];
            let _: () = msg_send![&*this, addTrackingArea: &*area];
        }
        this
    }
}
