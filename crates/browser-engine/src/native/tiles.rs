use std::cell::{Cell, RefCell};
use std::ffi::c_void;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread, ClassType, DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAutoresizingMaskOptions, NSBackingStoreType,
    NSBezierPath, NSButton, NSCellImagePosition, NSColor, NSCursor, NSFont, NSImage,
    NSImageSymbolConfiguration, NSStackView, NSStackViewDistribution, NSToolbar, NSToolbarDelegate,
    NSToolbarItem, NSTrackingArea, NSTrackingAreaOptions, NSView, NSWindow, NSWindowController,
    NSWindowDelegate, NSWindowStyleMask, NSWindowToolbarStyle,
};
use objc2_foundation::{
    NSArray, NSNotification, NSNumber, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};
use objc2_quartz_core::{
    CABasicAnimation, CALayer, CAMediaTiming, CAMediaTimingFunction, CATransform3D,
    NSValueCATransform3DAdditions, kCAFillModeForwards, kCAMediaTimingFunctionEaseOut,
};

use super::{
    accent, address, address_hint, dark_ui, duration, emit, font, mtm, root, set_duration,
    surface_focus, surfaces, terminal, text_size, toolbar,
};

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

#[derive(Default)]
struct TileState {
    pane: Cell<i32>,
    selected: Cell<bool>,
    blank: Cell<bool>,
    grid: Cell<bool>,
    header: Cell<bool>,
    dragging: Cell<bool>,
    leaving: Cell<bool>,
    placed: Cell<bool>,
    concealed: Cell<bool>,
    web: Cell<bool>,
    hint: Cell<i32>,
    hide_epoch: Cell<usize>,
    title: RefCell<Option<Retained<NSString>>>,
    icon: RefCell<Option<Retained<NSImage>>>,
    floating: RefCell<Option<Retained<NSWindow>>>,
    controller: RefCell<Option<Retained<NSWindowController>>>,
    floating_frame: Cell<Option<NSRect>>,
    docked: RefCell<Option<Retained<NSWindow>>>,
    target: RefCell<Option<Retained<CALayer>>>,
    buttons: RefCell<Vec<Retained<RoamPaneButton>>>,
    header_controls: RefCell<Option<HeaderControls>>,
    hover: Cell<i32>,
    tracking: RefCell<Option<Retained<NSTrackingArea>>>,
}

struct HeaderControls {
    stack: Retained<NSStackView>,
    buttons: Vec<Retained<NSButton>>,
}

define_class!(
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = TileState]
    struct RoamTile;

    // SAFETY: NSObjectProtocol has no additional requirements for an NSView subclass.
    unsafe impl NSObjectProtocol for RoamTile {}

    impl RoamTile {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool { true }

        #[unsafe(method(mouseDownCanMoveWindow))]
        fn movable(&self) -> bool { false }

        #[unsafe(method(resetCursorRects))]
        fn reset_cursors(&self) {
            let b = self.bounds();
            if self.ivars().grid.get() {
                self.addCursorRect_cursor(b, &NSCursor::pointingHandCursor());
            } else if self.ivars().header.get() {
                let split = (b.size.width - 86.0).max(0.0);
                self.addCursorRect_cursor(rect(0.0, 0.0, split, 31.0), &NSCursor::openHandCursor());
                self.addCursorRect_cursor(rect(split, 0.0, 86.0, 31.0), &NSCursor::pointingHandCursor());
            }
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_responder(&self) -> bool { self.ivars().floating.borrow().is_some() }

        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            let state = self.ivars();
            if state.leaving.get() || state.concealed.get() { None } else {
                // SAFETY: NSView's hitTest: returns a view in its own hierarchy.
                let hit: Option<Retained<NSView>> = unsafe { msg_send![super(self), hitTest: point] };
                if state.grid.get() && hit.is_some() {
                    // SAFETY: the Objective-C object is also an NSView.
                    Some(unsafe { Retained::retain(self as *const Self as *mut NSView).unwrap() })
                } else { hit }
            }
        }

        #[unsafe(method(openBlankPane:))]
        fn open_blank(&self, sender: &NSButton) {
            let state = self.ivars();
            emit(132, state.pane.get() as f32, if state.floating.borrow().is_some() { 90.0 } else { sender.tag() as f32 });
        }

        #[unsafe(method(paneHeaderAction:))]
        fn header_action(&self, sender: &NSButton) {
            let pane = self.ivars().pane.get();
            let code = sender.tag() as i32;
            if code == -1 {
                let body = self.subviews().firstObject();
                let agent = body.as_deref().is_some_and(|v| is_named(v, "RoamAgent"));
                let terminal = body.as_deref().is_some_and(terminal::is_terminal);
                let web = self.ivars().web.get();
                let menu = surfaces::header_menu(pane, web, terminal, agent);
                menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(0.0, 0.0), Some(sender));
            } else {
                emit(132, pane as f32, code as f32);
            }
        }

        #[unsafe(method(returnToWorkspace:))]
        fn return_to_workspace(&self, _sender: &NSToolbarItem) {
            emit(132, self.ivars().pane.get() as f32, 90.0);
        }

        #[unsafe(method(drawRect:))]
        fn draw_tile(&self, _dirty: NSRect) {
            let state = self.ivars();
            let bounds = self.bounds();
            let w = bounds.size.width;
            if !state.header.get() || bounds.size.height <= 28.0 { return; }
            let agent = self.subviews().firstObject().is_some_and(|v| is_named(&v, "RoamAgent"));
            let icon = state.icon.borrow().clone().or_else(|| header_symbol(if agent { "sparkles" } else { "globe" }));
            if let Some(icon) = icon { draw_image(&icon, rect(11.0, 8.0, 15.0, 15.0), 1.0); }
            if let Some(title) = state.title.borrow().as_ref() {
                let reserved = if w < 250.0 { 65.0 } else { 119.0 };
                draw_text(title, rect(34.0, 8.0, (w - 34.0 - reserved).max(1.0), 17.0));
            }
            for i in 0..4 {
                let hover = state.hover.get() == i && !state.dragging.get();
                if hover {
                    let offset = if w < 250.0 && i == 3 { 1.0 } else { i as f64 };
                    NSColor::colorWithWhite_alpha(if dark_ui() { 1.0 } else { 0.0 }, if dark_ui() { 0.11 } else { 0.055 }).setFill();
                    NSBezierPath::bezierPathWithOvalInRect(rect(w - 28.0 - offset * 28.0, 4.0, 23.0, 23.0)).fill();
                }
            }
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking(&self) {
            // SAFETY: forward the AppKit tracking-area update to NSView.
            let _: () = unsafe { msg_send![super(self), updateTrackingAreas] };
            let state = self.ivars();
            if let Some(old) = state.tracking.borrow_mut().take() { self.removeTrackingArea(&old); }
            if state.header.get() && !state.grid.get() && state.floating.borrow().is_none() {
                let b = self.bounds();
                let width = if b.size.width < 250.0 { 56.0 } else { 112.0 };
                // SAFETY: This tile owns the tracking area and implements the callbacks.
                let area = unsafe {
                    NSTrackingArea::initWithRect_options_owner_userInfo(
                        NSTrackingArea::alloc(), rect(b.size.width - width, 0.0, width, 31.0),
                        NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::MouseMoved |
                        NSTrackingAreaOptions::ActiveInKeyWindow, Some(self), None)
                };
                self.addTrackingArea(&area);
                *state.tracking.borrow_mut() = Some(area);
            }
        }

        #[unsafe(method(mouseMoved:))]
        fn moved(&self, event: &objc2_app_kit::NSEvent) { update_hover(self, event); }

        #[unsafe(method(mouseEntered:))]
        fn entered(&self, event: &objc2_app_kit::NSEvent) { update_hover(self, event); }

        #[unsafe(method(mouseExited:))]
        fn exited(&self, _event: &objc2_app_kit::NSEvent) {
            self.ivars().hover.set(-1);
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(layout))]
        fn layout_tile(&self) {
            // SAFETY: NSView implements layout.
            let _: () = unsafe { msg_send![super(self), layout] };
            layout_header(self);
            layout_buttons(self);
        }

        #[unsafe(method(hideIfConcealed:))]
        fn hide_if_concealed(&self, epoch: &NSNumber) {
            let s = self.ivars();
            // SAFETY: the scheduled callback receives an NSNumber.
            let n: usize = unsafe { msg_send![epoch, unsignedIntegerValue] };
            if s.concealed.get() && s.hide_epoch.get() == n { self.setHidden(true); }
        }
    }

    // SAFETY: The optional delegate methods have the AppKit signatures.
    unsafe impl NSWindowDelegate for RoamTile {
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, _window: &NSWindow) -> bool {
            emit(90, self.ivars().pane.get() as f32, 0.0);
            false
        }

        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, _notification: &NSNotification) { sync_dock(self); }
    }

    // SAFETY: The tile owns the detached window controller and supplies its toolbar items.
    unsafe impl NSToolbarDelegate for RoamTile {
        #[unsafe(method_id(toolbarDefaultItemIdentifiers:))]
        fn toolbar_defaults(&self, _: &NSToolbar) -> Retained<NSArray<NSString>> {
            detached_toolbar_ids()
        }

        #[unsafe(method_id(toolbarAllowedItemIdentifiers:))]
        fn toolbar_allowed(&self, _: &NSToolbar) -> Retained<NSArray<NSString>> {
            detached_toolbar_ids()
        }

        #[unsafe(method_id(toolbar:itemForItemIdentifier:willBeInsertedIntoToolbar:))]
        fn toolbar_item(&self, _: &NSToolbar, id: &NSString, _: bool) -> Option<Retained<NSToolbarItem>> {
            self.make_toolbar_item(id)
        }
    }
);

impl RoamTile {
    fn make_toolbar_item(&self, id: &NSString) -> Option<Retained<NSToolbarItem>> {
        if id.to_string() != "RoamReturnToWorkspace" {
            return None;
        }
        let item = NSToolbarItem::initWithItemIdentifier(NSToolbarItem::alloc(mtm()), id);
        item.setLabel(&NSString::from_str("Workspace"));
        item.setToolTip(Some(&NSString::from_str("Return to Workspace")));
        item.setImage(symbol("rectangle.inset.filled").as_deref());
        // SAFETY: The tile owns the controller and implements returnToWorkspace:.
        unsafe {
            item.setTarget(Some(self));
            item.setAction(Some(sel!(returnToWorkspace:)));
        }
        Some(item)
    }
}

define_class!(
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    struct RoamCanvas;

    // SAFETY: NSView already implements NSObjectProtocol.
    unsafe impl NSObjectProtocol for RoamCanvas {}

    impl RoamCanvas {
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            // SAFETY: NSView's hitTest: returns a view in this hierarchy.
            let hit: Option<Retained<NSView>> = unsafe { msg_send![super(self), hitTest: point] };
            hit.filter(|v| !std::ptr::eq(&**v, self as *const Self as *const NSView))
        }

        #[unsafe(method(mouseDownCanMoveWindow))]
        fn movable(&self) -> bool { false }
    }
);

impl RoamTile {
    fn new(pane: i32) -> Retained<Self> {
        let state = TileState::default();
        state.pane.set(pane);
        state.hover.set(-1);
        let this = Self::alloc(mtm()).set_ivars(state);
        // SAFETY: NSView initializes the subclass with its frame.
        unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 1.0, 1.0)] }
    }
}

impl RoamCanvas {
    fn new(frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(());
        // SAFETY: NSView initializes the subclass with its frame.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

thread_local! {
    static CANVAS: RefCell<Option<Retained<RoamCanvas>>> = const { RefCell::new(None) };
    static TILES: RefCell<Vec<Retained<RoamTile>>> = const { RefCell::new(Vec::new()) };
    static RAIL: Cell<(f64, f64, bool, bool)> = const { Cell::new((0.0, 52.0, false, false)) };
    static SHIFT: Cell<f64> = const { Cell::new(0.0) };
    static FIND_PANE: Cell<i32> = const { Cell::new(-1) };
    static HEADER_FONT: RefCell<Option<Retained<NSFont>>> = const { RefCell::new(None) };
}

fn is_named(view: &NSView, name: &str) -> bool {
    let name = std::ffi::CString::new(name).unwrap();
    // SAFETY: class lookup accepts a NUL-terminated name and may return nil.
    let Some(class) = objc2::runtime::AnyClass::get(&name) else {
        return false;
    };
    // SAFETY: isKindOfClass: accepts a runtime class.
    unsafe { msg_send![view, isKindOfClass: class] }
}

fn symbol(name: &str) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)
}

fn header_symbol(name: &str) -> Option<Retained<NSImage>> {
    let image = symbol(name)?;
    let color = NSColor::colorWithWhite_alpha(if dark_ui() { 0.87 } else { 0.22 }, 1.0);
    let colors = NSArray::from_slice(&[&*color]);
    let config = NSImageSymbolConfiguration::configurationWithPaletteColors(&colors);
    image.imageWithSymbolConfiguration(&config).or(Some(image))
}

fn draw_image(image: &NSImage, frame: NSRect, alpha: f64) {
    // SAFETY: AppKit's image drawing method accepts a zero source rect and nil hints.
    let _: () = unsafe {
        msg_send![image, drawInRect: frame, fromRect: NSRect::default(),
        operation: 2usize, fraction: alpha, respectFlipped: true, hints: std::ptr::null::<AnyObject>()]
    };
}

fn draw_text(text: &NSString, frame: NSRect) {
    draw_text_aligned(text, frame, false);
}

fn draw_text_aligned(text: &NSString, frame: NSRect, centered: bool) {
    let font = HEADER_FONT.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(|| font((text_size() - 1.0).max(1.0), 0.23))
            .clone()
    });
    let color = NSColor::colorWithWhite_alpha(if dark_ui() { 0.94 } else { 0.1 }, 1.0);
    // SAFETY: AppKit's attribute keys and values are Objective-C objects.
    let attrs: Retained<AnyObject> = unsafe {
        let paragraph: Retained<AnyObject> = msg_send![objc2::class!(NSMutableParagraphStyle), new];
        let _: () = msg_send![&*paragraph, setLineBreakMode: 4usize];
        if centered {
            let _: () = msg_send![&*paragraph, setAlignment: 1isize];
        }
        let keys = [
            NSString::from_str("NSFont"),
            NSString::from_str("NSColor"),
            NSString::from_str("NSParagraphStyle"),
        ];
        let key_ptrs = keys
            .each_ref()
            .map(|k| Retained::as_ptr(k).cast::<AnyObject>());
        let values = [
            Retained::as_ptr(&font).cast::<AnyObject>(),
            Retained::as_ptr(&color).cast::<AnyObject>(),
            Retained::as_ptr(&paragraph),
        ];
        msg_send![objc2::class!(NSDictionary), dictionaryWithObjects: values.as_ptr(), forKeys: key_ptrs.as_ptr(), count: 3usize]
    };
    // SAFETY: NSString's AppKit drawing category accepts a rect and attribute dictionary.
    let _: () = unsafe { msg_send![text, drawInRect: frame, withAttributes: &*attrs] };
}

fn tile_from_view(view: &NSView) -> Option<&RoamTile> {
    // SAFETY: the class test ensures the object has the RoamTile layout.
    let yes: bool = unsafe { msg_send![view, isKindOfClass: RoamTile::class()] };
    if yes {
        // SAFETY: the checked object is a RoamTile, and the reference follows the view's lifetime.
        Some(unsafe { &*(view as *const NSView).cast::<RoamTile>() })
    } else {
        None
    }
}

fn parent_tile(view: &NSView) -> Retained<RoamTile> {
    // SAFETY: pane bodies are always installed as direct children of a RoamTile.
    let parent = unsafe { view.superview() }.expect("pane body has no tile");
    let tile = tile_from_view(&parent).expect("pane body has no RoamTile parent");
    // SAFETY: tile is retained while its parent is alive.
    unsafe { Retained::retain(tile as *const RoamTile as *mut RoamTile) }.unwrap()
}

fn layer(view: &NSView) -> Retained<CALayer> {
    view.layer().expect("tile must be layer-backed")
}

fn shown(layer: &CALayer) -> Retained<CALayer> {
    // SAFETY: the presentation layer is read only.
    unsafe { layer.presentationLayer() }.unwrap_or_else(|| {
        // SAFETY: the model layer is retained for the caller.
        unsafe { Retained::retain(layer as *const CALayer as *mut CALayer) }.unwrap()
    })
}

fn animate(layer: &CALayer, key: &str, from: &AnyObject, to: &AnyObject, seconds: f64) {
    let name = NSString::from_str(&format!("roam.{key}"));
    // SAFETY: equality is supported by all animation values.
    let equal: bool = unsafe { msg_send![from, isEqual: to] };
    if seconds <= 0.0 || equal {
        layer.removeAnimationForKey(&name);
        return;
    }
    let animation = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str(key)));
    animation.setDuration(seconds);
    animation.setTimingFunction(Some(&CAMediaTimingFunction::functionWithControlPoints(
        0.19, 0.84, 0.26, 1.0,
    )));
    // SAFETY: values are valid Core Animation property values for this key path.
    unsafe {
        animation.setFromValue(Some(from));
        animation.setToValue(Some(to));
    }
    layer.addAnimation_forKey(&animation, Some(&name));
}

fn transform_value(t: CATransform3D) -> Retained<objc2_foundation::NSValue> {
    // SAFETY: CATransform3D is boxed using its QuartzCore category.
    unsafe { objc2_foundation::NSValue::valueWithCATransform3D(t) }
}

fn move_from(layer: &CALayer, old: NSRect, seconds: f64) {
    let end = layer.frame();
    if old.size.width <= 0.0
        || old.size.height <= 0.0
        || end.size.width <= 0.0
        || end.size.height <= 0.0
        || seconds <= 0.0
    {
        layer.removeAnimationForKey(&NSString::from_str("roam.transform"));
        return;
    }
    let anchor = layer.anchorPoint();
    let mut t = CATransform3D::new_scale(
        old.size.width / end.size.width,
        old.size.height / end.size.height,
        1.0,
    );
    t.m41 = old.origin.x - end.origin.x + anchor.x * (old.size.width - end.size.width);
    t.m42 = old.origin.y - end.origin.y + anchor.y * (old.size.height - end.size.height);
    // SAFETY: QuartzCore's identity transform is a constant.
    let identity = unsafe { objc2_quartz_core::CATransform3DIdentity };
    animate(
        layer,
        "transform",
        &transform_value(t),
        &transform_value(identity),
        seconds,
    );
}

fn lift(layer: &CALayer, x: f64, y: f64) {
    let b = layer.bounds();
    let anchor = layer.anchorPoint();
    let scale = (440.0 / b.size.width.max(1.0)).clamp(0.42, 0.88);
    let mut t = CATransform3D::new_scale(scale, scale, 1.0);
    t.m41 = (x - anchor.x * b.size.width) * (1.0 - scale);
    t.m42 = (y - anchor.y * b.size.height) * (1.0 - scale);
    let animation = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("transform")));
    // SAFETY: QuartzCore's identity transform is a constant.
    let identity = unsafe { objc2_quartz_core::CATransform3DIdentity };
    // SAFETY: transform values match the animation key path.
    unsafe {
        animation.setFromValue(Some(&transform_value(identity)));
        animation.setToValue(Some(&transform_value(t)));
        animation.setFillMode(kCAFillModeForwards);
    }
    animation.setDuration(duration() * 0.68);
    // SAFETY: this is a QuartzCore timing-function constant.
    animation.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(unsafe {
        kCAMediaTimingFunctionEaseOut
    })));
    animation.setRemovedOnCompletion(false);
    layer.addAnimation_forKey(&animation, Some(&NSString::from_str("roam.lift")));
}

fn fade(tile: &RoamTile, alpha: f64, seconds: f64) {
    let l = layer(tile);
    let old = shown(&l).opacity();
    tile.setAlphaValue(alpha);
    animate(
        &l,
        "opacity",
        &NSNumber::numberWithFloat(old),
        &NSNumber::numberWithFloat(alpha as f32),
        seconds,
    );
}

fn tile_appearance(tile: &RoamTile) {
    // SAFETY: AppKit provides these appearance names for the life of the process.
    let name = unsafe {
        if dark_ui() {
            objc2_app_kit::NSAppearanceNameDarkAqua
        } else {
            objc2_app_kit::NSAppearanceNameAqua
        }
    };
    let appearance = NSAppearance::appearanceNamed(name);
    tile.setAppearance(appearance.as_deref());
}

fn tile_color() -> Retained<NSColor> {
    NSColor::colorWithWhite_alpha(if dark_ui() { 0.145 } else { 0.95 }, 1.0)
}

fn border_color(state: &TileState) -> Retained<NSColor> {
    if state.hint.get() != 0 {
        // SAFETY: NSColor's system orange is always available on AppKit.
        return unsafe { msg_send![objc2::class!(NSColor), systemOrangeColor] };
    }
    if state.selected.get() {
        return accent();
    }
    NSColor::colorWithWhite_alpha(
        if dark_ui() { 1.0 } else { 0.0 },
        if dark_ui() { 0.17 } else { 0.14 },
    )
}

pub(super) fn canvas() -> Option<Retained<NSView>> {
    CANVAS.with(|c| {
        c.borrow().as_ref().map(|v| {
            // SAFETY: RoamCanvas is an NSView subclass.
            unsafe { Retained::retain((&**v as *const RoamCanvas).cast_mut().cast::<NSView>()) }
                .unwrap()
        })
    })
}

pub(super) fn rail_geometry() -> (f64, f64, bool, bool) {
    RAIL.with(Cell::get)
}

pub(super) fn sync_all_docks() {
    let tiles = TILES.with(|t| t.borrow().clone());
    for tile in tiles {
        sync_dock(&tile);
    }
}

// The page area includes the Find header and matches the body geometry in
// roam_layout. Native Chromium views occupy only the remaining area.
fn page_frame(tile: &RoamTile) -> NSRect {
    let bounds = tile.bounds();
    let header = tile.ivars().header.get();
    let inset = if header { 2.0 } else { 0.0 };
    rect(
        inset,
        if header { 31.0 } else { 0.0 },
        (bounds.size.width - inset * 2.0).max(1.0),
        (bounds.size.height - if header { 33.0 } else { 0.0 }).max(1.0),
    )
}

fn fit_find_body(tile: &RoamTile, active: bool) {
    // Docked Chromium uses a separate window and its placeholder stays full size.
    if tile.ivars().docked.borrow().is_some() {
        return;
    }
    let Some(body) = tile.subviews().firstObject() else {
        return;
    };
    let mut frame = page_frame(tile);
    if active {
        let height = super::find::header_height(frame.size.width, toolbar::pane_zoom())
            .min((frame.size.height - 1.0).max(0.0));
        frame.origin.y += height;
        frame.size.height -= height;
    }
    if body.frame() != frame {
        body.setFrame(frame);
    }
}

// Attach the Find header to the tile so floating panes work as well.
pub(super) fn find_host(pane: i32) -> Option<(Retained<NSView>, NSRect, bool)> {
    let tile = TILES.with(|tiles| {
        tiles
            .borrow()
            .iter()
            .find(|tile| tile.ivars().pane.get() == pane)
            .cloned()
    })?;
    tile.subviews().firstObject()?;
    let concealed = tile.ivars().concealed.get() || tile.ivars().grid.get();
    let page = page_frame(&tile);
    // SAFETY: RoamTile is an NSView subclass.
    let host =
        unsafe { Retained::retain((&*tile as *const RoamTile).cast_mut().cast::<NSView>()) }?;
    Some((host, page, concealed))
}

pub(super) fn set_find_pane(pane: i32) {
    let previous = FIND_PANE.with(|p| p.replace(pane));
    if previous != pane {
        let tile = TILES.with(|tiles| {
            tiles
                .borrow()
                .iter()
                .find(|tile| tile.ivars().pane.get() == previous)
                .cloned()
        });
        if let Some(tile) = tile {
            fit_find_body(&tile, false);
        }
    }
    sync_all_docks();
}

pub(super) fn is_detached(pane: i32) -> bool {
    TILES.with(|t| {
        t.borrow()
            .iter()
            .any(|v| v.ivars().pane.get() == pane && v.ivars().floating.borrow().is_some())
    })
}

pub(super) fn tile_icon(pane: i32) -> Option<Retained<NSImage>> {
    TILES.with(|t| {
        t.borrow()
            .iter()
            .find(|v| v.ivars().pane.get() == pane)
            .and_then(|v| v.ivars().icon.borrow().clone())
    })
}

#[derive(Clone, Copy, Debug)]
pub(super) struct TileInfo {
    pub pane: i32,
    pub floating: bool,
    pub dragging: bool,
    pub web_window: bool,
    pub docked: bool,
    pub header: bool,
    pub concealed: bool,
}

fn info(tile: &RoamTile) -> TileInfo {
    let s = tile.ivars();
    TileInfo {
        pane: s.pane.get(),
        floating: s.floating.borrow().is_some(),
        dragging: s.dragging.get(),
        web_window: s.web.get(),
        docked: s.docked.borrow().is_some(),
        header: s.header.get(),
        concealed: s.concealed.get(),
    }
}

pub(super) fn tile_info(view: &NSView) -> Option<TileInfo> {
    tile_from_view(view).map(info)
}

pub(super) fn docked_window(view: &NSView) -> Option<Retained<NSWindow>> {
    tile_from_view(view)?.ivars().docked.borrow().clone()
}

pub(super) fn docked_window_info(window: &NSWindow) -> Option<TileInfo> {
    TILES.with(|t| {
        t.borrow()
            .iter()
            .find(|v| {
                v.ivars()
                    .docked
                    .borrow()
                    .as_ref()
                    .is_some_and(|w| std::ptr::eq(&**w, window))
            })
            .map(|v| info(v))
    })
}

pub(super) fn floating_window_info(window: &NSWindow) -> Option<TileInfo> {
    TILES.with(|t| {
        t.borrow()
            .iter()
            .find(|v| {
                v.ivars()
                    .floating
                    .borrow()
                    .as_ref()
                    .is_some_and(|w| std::ptr::eq(&**w, window))
            })
            .map(|v| info(v))
    })
}

pub(super) fn settings_changed() {
    HEADER_FONT.with(|slot| {
        slot.borrow_mut().take();
    });
    let tiles = TILES.with(|t| t.borrow().clone());
    for tile in tiles {
        tile_appearance(&tile);
        let l = layer(&tile);
        l.setBackgroundColor(Some(&tile_color().CGColor()));
        l.setBorderColor(Some(&border_color(tile.ivars()).CGColor()));
        if let Some(target) = tile.ivars().target.borrow().as_ref() {
            target.setBackgroundColor(Some(&accent().colorWithAlphaComponent(0.32).CGColor()));
        }
        tile.setNeedsDisplay(true);
    }
}

fn ensure_canvas() -> Retained<NSView> {
    if let Some(c) = canvas() {
        return c;
    }
    let parent = root();
    let c = RoamCanvas::new(parent.bounds());
    c.setWantsLayer(true);
    let l = layer(&c);
    l.setMasksToBounds(true);
    l.setZPosition(10.0);
    parent.addSubview(&c);
    CANVAS.with(|slot| *slot.borrow_mut() = Some(c));
    let (width, top, right, hover) = rail_geometry();
    // SAFETY: this is the same main-thread canvas layout entry point used by the shell.
    unsafe { roam_canvas(width as f32, top as f32, right, hover, duration() as f32) };
    canvas().unwrap()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_canvas(width: f32, top: f32, right: bool, hover: bool, seconds: f32) {
    set_duration(f64::from(seconds));
    RAIL.with(|r| r.set((f64::from(width), f64::from(top), right, hover)));
    let Some(c) = canvas() else {
        return;
    };
    let parent = root();
    let left = if right { 0.0 } else { f64::from(width) };
    SHIFT.with(|s| s.set(c.frame().origin.x - left));
    let b = parent.bounds();
    let frame = rect(
        left,
        if parent.isFlipped() {
            f64::from(top)
        } else {
            0.0
        },
        (b.size.width - f64::from(width)).max(0.0),
        (b.size.height - f64::from(top)).max(0.0),
    );
    if c.frame() != frame {
        c.setFrame(frame);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_tile(pane: i32) -> *mut c_void {
    let c = ensure_canvas();
    let tile = RoamTile::new(pane);
    tile.setAutoresizesSubviews(false);
    tile_appearance(&tile);
    tile.setWantsLayer(true);
    let l = layer(&tile);
    l.setMasksToBounds(true);
    l.setZPosition(10.0);
    l.setBackgroundColor(Some(&tile_color().CGColor()));
    let target = CALayer::layer();
    target.setZPosition(100.0);
    target.setOpacity(0.0);
    target.setCornerRadius(9.0);
    target.setBackgroundColor(Some(&accent().colorWithAlphaComponent(0.32).CGColor()));
    l.addSublayer(&target);
    *tile.ivars().target.borrow_mut() = Some(target);
    c.addSubview(&tile);
    let ptr = Retained::as_ptr(&tile) as *mut c_void;
    TILES.with(|t| t.borrow_mut().push(tile));
    ptr
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_label(
    handle: *mut c_void,
    bytes: *const u8,
    n: usize,
    png: *const u8,
    len: usize,
) {
    // SAFETY: the shell supplies a live pane body and valid byte slices for this call.
    let body = unsafe { &*handle.cast::<NSView>() };
    let tile = parent_tile(body);
    let title = if n == 0 {
        String::new()
    } else {
        // SAFETY: bytes points to n readable bytes.
        String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(bytes, n) }).into_owned()
    };
    *tile.ivars().title.borrow_mut() = Some(NSString::from_str(&title));
    let icon = if len == 0 {
        None
    } else {
        // SAFETY: png points to len readable bytes.
        let data =
            objc2_foundation::NSData::with_bytes(unsafe { std::slice::from_raw_parts(png, len) });
        NSImage::initWithData(NSImage::alloc(), &data)
    };
    if let Some(img) = icon.as_ref() {
        img.setSize(NSSize::new(16.0, 16.0));
    }
    if len != 0 || tile.ivars().icon.borrow().is_some() {
        toolbar::invalidate();
    }
    *tile.ivars().icon.borrow_mut() = icon;
    tile.setNeedsDisplay(true);
}

fn sync_dock(tile: &RoamTile) {
    let s = tile.ivars();
    if s.pane.get() == FIND_PANE.with(Cell::get) {
        fit_find_body(tile, true);
        super::find::position_find();
    }
    let Some(tools) = s.docked.borrow().clone() else {
        return;
    };
    let floating = s.floating.borrow().is_some();
    if s.concealed.get()
        || s.grid.get()
        || s.dragging.get()
        || (address::is_editing() && !floating && (!s.web.get() || address::covers_page()))
    {
        tools.orderOut(None);
        return;
    }
    let Some(body) = tile.subviews().firstObject() else {
        return;
    };
    let Some(window) = tile.window() else {
        return;
    };
    let mut frame = window.convertRectToScreen(body.convertRect_toView(body.bounds(), None));
    if s.web.get() && s.pane.get() == FIND_PANE.with(Cell::get) {
        // Keep the viewport below the header so Chromium can scroll the first
        // match into view. The header uses the same responsive height.
        let height = super::find::header_height(body.bounds().size.width, toolbar::pane_zoom());
        frame.size.height = (frame.size.height - height).max(1.0);
    }
    if frame != tools.frame() {
        tools.setFrame_display(frame, true);
    }
    if s.web.get() && s.blank.get() {
        tools.orderOut(None);
        return;
    }
    if !tools
        .parentWindow()
        .is_some_and(|p| std::ptr::eq(&*p, &*window))
    {
        if let Some(parent) = tools.parentWindow() {
            parent.removeChildWindow(&tools);
        }
        // SAFETY: the dock window is a distinct child of the tile's window.
        let _: () = unsafe { msg_send![&*window, addChildWindow: &*tools, ordered: 1isize] };
    }
    if !tools.isVisible() {
        tools.orderFront(None);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_dock(handle: *mut c_void, pane: i32, web: bool) -> *mut c_void {
    // SAFETY: the supplied handle is a live native view with a window.
    let child = unsafe { &*handle.cast::<NSView>() };
    let window = child.window().expect("docked view must have a window");
    window.orderOut(None);
    window.setStyleMask(NSWindowStyleMask::Borderless);
    window.setHasShadow(false);
    window.setMovable(false);
    window.setMinSize(NSSize::new(1.0, 1.0));
    // SAFETY: roam_tile returns a tile retained by the canvas and registry.
    let tile = unsafe { &*roam_tile(pane).cast::<RoamTile>() };
    *tile.ivars().docked.borrow_mut() = Some(window);
    tile.ivars().web.set(web);
    let body = NSView::initWithFrame(NSView::alloc(mtm()), NSRect::default());
    tile.addSubview(&body);
    Retained::as_ptr(&body) as *mut c_void
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_dock_visible(handle: *mut c_void) -> bool {
    // SAFETY: the supplied body belongs to a live tile.
    let tile = parent_tile(unsafe { &*handle.cast::<NSView>() });
    tile.ivars()
        .docked
        .borrow()
        .as_ref()
        .is_some_and(|w| w.isVisible())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_undock(handle: *mut c_void) {
    // SAFETY: the supplied body belongs to a live tile.
    let tile = parent_tile(unsafe { &*handle.cast::<NSView>() });
    let dock = tile.ivars().docked.borrow_mut().take();
    if let Some(window) = dock {
        if let Some(parent) = window.parentWindow() {
            parent.removeChildWindow(&window);
        }
        window.orderOut(None);
    }
    // SAFETY: the body remains live until roam_remove completes.
    unsafe { roam_remove(handle) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_float(handle: *mut c_void, floating: bool) {
    // SAFETY: the supplied handle is a live pane body.
    let body = unsafe { &*handle.cast::<NSView>() };
    let tile = parent_tile(body);
    let s = tile.ivars();
    let existing = s.floating.borrow().clone();
    if floating && existing.is_none() {
        // SAFETY: the window is retained by the tile and is not released on close.
        let win = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm()),
                rect(0.0, 0.0, 820.0, 620.0),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Resizable
                    | NSWindowStyleMask::Miniaturizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        // SAFETY: the tile owns the window until it is explicitly closed.
        unsafe { win.setReleasedWhenClosed(false) };
        let controller =
            NSWindowController::initWithWindow(NSWindowController::alloc(mtm()), Some(&win));
        controller.setShouldCascadeWindows(false);
        let title = s
            .title
            .borrow()
            .clone()
            .unwrap_or_else(|| NSString::from_str("Roam pane"));
        win.setTitle(&title);
        win.setDelegate(Some(ProtocolObject::from_ref(&*tile)));
        win.setInitialFirstResponder(Some(&tile));
        let toolbar = NSToolbar::initWithIdentifier(
            NSToolbar::alloc(mtm()),
            &NSString::from_str("RoamDetachedPane"),
        );
        toolbar.setAllowsUserCustomization(false);
        toolbar.setAutosavesConfiguration(false);
        toolbar.setDelegate(Some(ProtocolObject::from_ref(&*tile)));
        win.setToolbar(Some(&toolbar));
        win.setToolbarStyle(NSWindowToolbarStyle::Unified);
        *s.controller.borrow_mut() = Some(controller.clone());
        *s.floating.borrow_mut() = Some(win.clone());
        layer(&tile).removeAllAnimations();
        s.dragging.set(false);
        s.placed.set(false);
        layer(&tile).setZPosition(10.0);
        // End any shared field-editor session before moving the pane.
        if let Some(old_window) = tile.window() {
            // SAFETY: firstResponder and the field-editor predicates are standard AppKit selectors.
            let editing: bool = unsafe {
                let responder: Option<Retained<AnyObject>> =
                    msg_send![&*old_window, firstResponder];
                responder.as_ref().is_some_and(|r| {
                    let is_text: bool = msg_send![&**r, isKindOfClass: objc2::class!(NSTextView)];
                    if !is_text {
                        return false;
                    }
                    let is_editor: bool = msg_send![&**r, isFieldEditor];
                    let descendant: bool = msg_send![&**r, isDescendantOf: &*tile];
                    is_editor && descendant
                })
            };
            if editing {
                old_window.makeFirstResponder(None);
            }
        }
        let content = win
            .contentView()
            .expect("floating window has a content view");
        content.addSubview(&tile);
        tile.setFrame(content.bounds());
        tile.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        tile.setHidden(false);
        tile.setAlphaValue(1.0);
        if let Some(target) = s.target.borrow().as_ref() {
            target.setHidden(true);
        }
        s.header.set(false);
        s.grid.set(false);
        layout_header(&tile);
        tile.setNeedsLayout(true);
        tile.updateTrackingAreas();
        layer(&tile).setBorderWidth(0.0);
        layer(&tile).setCornerRadius(0.0);
        body.setFrame(tile.bounds());
        body.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        tile.setAutoresizesSubviews(true);
        win.makeFirstResponder(Some(&tile));
        if let Some(frame) = s.floating_frame.get() {
            win.setFrame_display(frame, false);
        } else {
            win.center();
        }
        // SAFETY: The controller owns this window and its content is installed.
        unsafe { controller.showWindow(None) };
        win.makeKeyAndOrderFront(None);
        sync_dock(&tile);
        let l = layer(&tile);
        animate(
            &l,
            "opacity",
            &NSNumber::numberWithFloat(0.0),
            &NSNumber::numberWithFloat(1.0),
            duration() * 0.65,
        );
        let mut old = l.frame();
        old.origin.x += 12.0;
        old.origin.y += 10.0;
        old.size.width -= 24.0;
        old.size.height -= 20.0;
        move_from(&l, old, duration());
    } else if !floating && let Some(win) = existing {
        s.floating_frame.set(Some(win.frame()));
        if let Some(dock) = s.docked.borrow().as_ref() {
            win.removeChildWindow(dock);
        }
        tile.setAutoresizesSubviews(false);
        tile.setAutoresizingMask(NSAutoresizingMaskOptions::ViewNotSizable);
        body.setAutoresizingMask(NSAutoresizingMaskOptions::ViewNotSizable);
        if let Some(target) = s.target.borrow().as_ref() {
            target.setHidden(false);
        }
        if let Some(c) = canvas() {
            c.addSubview(&tile);
        }
        win.setDelegate(None);
        win.setToolbar(None);
        win.close();
        s.floating.borrow_mut().take();
        s.controller.borrow_mut().take();
        tile.setNeedsLayout(true);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_remove(handle: *mut c_void) {
    objc2::rc::autoreleasepool(|_| {
        // SAFETY: the supplied pane body is live. Retain it until removal finishes,
        // matching the strong local in the original AppKit teardown.
        let body = unsafe { Retained::retain(handle.cast::<NSView>()) }.expect("live pane body");
        terminal::dispose(&body);
        // SAFETY: return a floating tile to the canvas before removing its body.
        unsafe { roam_float(handle, false) };
        let tile = parent_tile(&body);
        body.removeFromSuperview();
        tile.removeFromSuperview();
        TILES.with(|t| t.borrow_mut().retain(|v| !std::ptr::eq(&**v, &*tile)));
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_presentation_width(handle: *mut c_void) -> f32 {
    // SAFETY: the handle points to a live pane body.
    let tile = parent_tile(unsafe { &*handle.cast::<NSView>() });
    shown(&layer(&tile)).frame().size.width as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_reduce_motion() -> bool {
    // SAFETY: NSWorkspace exposes this accessibility preference on the main thread.
    unsafe {
        let workspace: Retained<AnyObject> = msg_send![objc2::class!(NSWorkspace), sharedWorkspace];
        msg_send![&*workspace, accessibilityDisplayShouldReduceMotion]
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_depart(handle: *mut c_void) {
    // SAFETY: the handle points to a live pane body.
    let tile = parent_tile(unsafe { &*handle.cast::<NSView>() });
    tile.ivars().leaving.set(true);
    let l = layer(&tile);
    l.setZPosition(30.0);
    fade(&tile, 0.0, duration() * 0.56);
    animate(
        &l,
        "transform.scale",
        &NSNumber::numberWithFloat(1.0),
        &NSNumber::numberWithFloat(0.93),
        duration() * 0.56,
    );
}

fn inset_rect(mut r: NSRect, dx: f64, dy: f64) -> NSRect {
    r.origin.x += dx;
    r.origin.y += dy;
    r.size.width -= dx * 2.0;
    r.size.height -= dy * 2.0;
    r
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_layout(
    handle: *mut c_void,
    r: *const f32,
    flags: i32,
    radius: i32,
    hint: i32,
) {
    // SAFETY: the shell supplies a live body and six readable geometry values.
    let body = unsafe { &*handle.cast::<NSView>() };
    let tile = parent_tile(body);
    let s = tile.ivars();
    // SAFETY: the caller supplies six geometry values for this layout.
    let r = unsafe { std::slice::from_raw_parts(r, 6) };
    if s.floating.borrow().is_some() {
        sync_dock(&tile);
        return;
    }
    if flags & 1 != 0 {
        if flags & 4 != 0 && r[2] > 0.0 && r[3] > 0.0 {
            let size = NSSize::new(f64::from(r[2]).round(), f64::from(r[3]).round());
            if tile.frame().size != size {
                tile.setFrameSize(size);
            }
            if body.frame() != tile.bounds() {
                body.setFrame(tile.bounds());
            }
            if s.web.get()
                && let Some(dock) = s.docked.borrow().as_ref()
            {
                let mut frame = dock.frame();
                if frame.size != size {
                    frame.size = size;
                    dock.setFrame_display(frame, false);
                }
            }
        }
        if !s.concealed.get() {
            if terminal::is_terminal(body) {
                terminal::set_occlusion(body, false);
            }
            s.concealed.set(true);
            sync_dock(&tile);
            s.dragging.set(false);
            let l = layer(&tile);
            l.removeAnimationForKey(&NSString::from_str("roam.lift"));
            l.setZPosition(1.0);
            fade(&tile, 0.0, duration() * 0.52);
            let epoch = s.hide_epoch.get().wrapping_add(1);
            s.hide_epoch.set(epoch);
            if duration() > 0.0 && s.placed.get() {
                let token = NSNumber::numberWithUnsignedInteger(epoch);
                // SAFETY: the selector is implemented by this tile and receives an NSNumber.
                let _: () = unsafe {
                    msg_send![&*tile, performSelector: sel!(hideIfConcealed:),
                    withObject: &*token, afterDelay: duration() * 0.55]
                };
            } else {
                tile.setHidden(true);
            }
        }
        return;
    }
    let arriving = s.concealed.get() || !s.placed.get();
    if arriving && terminal::is_terminal(body) {
        terminal::set_occlusion(body, true);
    }
    s.placed.set(true);
    s.concealed.set(false);
    let was_hidden = tile.isHidden();
    tile.setHidden(false);
    let selected = flags & 2 != 0;
    let blank = flags & 4 != 0;
    let grid = flags & 8 != 0;
    let header = flags & 16 != 0;
    let x = f64::from(r[0]).round();
    let y = f64::from(r[1]).round();
    let w = (f64::from(r[0]) + f64::from(r[2])).round() - x;
    let h = (f64::from(r[1]) + f64::from(r[3])).round() - y;
    let (_, top, _, _) = rail_geometry();
    let parent = canvas().expect("tile must have a canvas");
    let fy = if parent.isFlipped() {
        y - top
    } else {
        root().bounds().size.height - y - h
    };
    let frame = rect(x - parent.frame().origin.x, fy, w, h);
    let resized = frame.size != tile.frame().size;
    let changed = frame != tile.frame();
    let dragging = flags & 32 != 0;
    let direct = dragging || flags & 64 != 0 || tile.inLiveResize();
    let released = s.dragging.get() && !dragging;
    let l = layer(&tile);
    let shift = SHIFT.with(Cell::get);
    let mut old = NSRect::default();
    if !direct && !arriving && (changed || shift != 0.0 || released) {
        old = shown(&l).frame();
    }
    old.origin.x += shift;
    if duration() <= 0.0 {
        l.removeAllAnimations();
        if let Some(t) = s.target.borrow().as_ref() {
            t.removeAllAnimations();
        }
    }
    if changed {
        tile.setFrame(frame);
    }
    if released {
        l.removeAnimationForKey(&NSString::from_str("roam.lift"));
    }
    if dragging && !s.dragging.get() && duration() > 0.0 {
        let grip_y = if l.isGeometryFlipped() {
            f64::from(r[5])
        } else {
            h - f64::from(r[5])
        };
        lift(&l, f64::from(r[4]), grip_y);
    }
    if direct {
        if changed || !s.dragging.get() {
            l.removeAnimationForKey(&NSString::from_str("roam.transform"));
        }
    } else if arriving {
        if header {
            let dest = l.frame();
            move_from(
                &l,
                inset_rect(dest, dest.size.width * 0.035, dest.size.height * 0.035),
                duration(),
            );
        } else {
            l.removeAnimationForKey(&NSString::from_str("roam.transform"));
        }
    } else if changed || shift != 0.0 || released {
        move_from(&l, old, duration());
    }
    if arriving || dragging != s.dragging.get() || selected != s.selected.get() {
        let alpha = if dragging {
            0.63
        } else if selected {
            1.0
        } else {
            0.90
        };
        if arriving {
            let from = if was_hidden { 0.0 } else { shown(&l).opacity() };
            tile.setAlphaValue(alpha);
            animate(
                &l,
                "opacity",
                &NSNumber::numberWithFloat(from),
                &NSNumber::numberWithFloat(alpha as f32),
                duration() * if header { 0.7 } else { 0.38 },
            );
        } else {
            fade(&tile, alpha, duration() * 0.62);
        }
        l.setZPosition(if dragging {
            25.0
        } else if selected {
            12.0
        } else {
            10.0
        });
    }
    s.dragging.set(dragging);
    if arriving
        || resized
        || s.selected.get() != selected
        || s.header.get() != header
        || s.blank.get() != blank
        || s.hint.get() != hint
        || s.grid.get() != grid
    {
        if (s.header.get() != header || s.grid.get() != grid || resized)
            && let Some(window) = tile.window()
        {
            window.invalidateCursorRectsForView(&tile);
        }
        if s.hint.get() != hint || (hint != 0 && changed) {
            let mut target = tile.bounds();
            if hint == 1 || hint == 2 {
                target.size.width = w / 2.0;
            }
            if hint == 2 {
                target.origin.x = w / 2.0;
            }
            if hint == 3 || hint == 4 {
                target.size.height = h / 2.0;
            }
            if hint == 4 {
                target.origin.y = h / 2.0;
            }
            if hint == 5 {
                target = inset_rect(target, w * 0.22, h * 0.22);
            }
            if let Some(preview) = s.target.borrow().as_ref() {
                // SAFETY: disable implicit actions while updating the preview's model values.
                objc2_quartz_core::CATransaction::begin();
                objc2_quartz_core::CATransaction::setDisableActions(true);
                let current = shown(preview);
                let mut before = current.frame();
                let opacity = current.opacity();
                if hint != 0 {
                    preview.setFrame(target);
                    if s.hint.get() == 0 {
                        before =
                            inset_rect(target, target.size.width * 0.04, target.size.height * 0.04);
                    }
                    move_from(preview, before, duration() * 0.64);
                }
                preview.setOpacity(if hint != 0 { 1.0 } else { 0.0 });
                animate(
                    preview,
                    "opacity",
                    &NSNumber::numberWithFloat(opacity),
                    &NSNumber::numberWithFloat(if hint != 0 { 1.0 } else { 0.0 }),
                    duration() * 0.45,
                );
                objc2_quartz_core::CATransaction::commit();
            }
        }
        let focus_changed = s.selected.get() != selected || s.hint.get() != hint;
        let previous_color = shown(&l).borderColor();
        s.selected.set(selected);
        if s.blank.get() != blank
            || (blank && (resized || s.grid.get() != grid || s.header.get() != header))
        {
            tile.setNeedsLayout(true);
        }
        s.blank.set(blank);
        let tracking_changed =
            s.header.get() != header || s.grid.get() != grid || resized || arriving;
        s.grid.set(grid);
        s.header.set(header);
        if tracking_changed {
            layout_header(&tile);
            tile.updateTrackingAreas();
        }
        s.hint.set(hint);
        l.setCornerRadius(if header { f64::from(radius) } else { 0.0 });
        l.setBorderWidth(if hint != 0 {
            4.0
        } else if header && selected {
            1.5
        } else if header {
            1.0
        } else {
            0.0
        });
        l.setBorderColor(Some(&border_color(s).CGColor()));
        tile.setNeedsDisplay(true);
        if focus_changed && let (Some(before), Some(after)) = (previous_color, l.borderColor()) {
            // SAFETY: CGColor is a toll-free Core Foundation object accepted by Core Animation.
            unsafe {
                animate(
                    &l,
                    "borderColor",
                    &*(&*before as *const _ as *const AnyObject),
                    &*(&*after as *const _ as *const AnyObject),
                    duration() * 0.6,
                );
            }
        }
        if body.isHidden()
            && !blank
            && !arriving
            && let Some(body_layer) = body.layer()
        {
            animate(
                &body_layer,
                "opacity",
                &NSNumber::numberWithFloat(0.0),
                &NSNumber::numberWithFloat(1.0),
                duration() * 0.75,
            );
        }
        body.setHidden(blank);
        if selected
            && arriving
            && (terminal::is_terminal(body)
                || is_named(body, "RoamAgent")
                || is_named(body, "RoamMetalTest"))
        {
            surface_focus(body);
        }
        let inset = if header { 2.0 } else { 0.0 };
        let body_frame = rect(
            inset,
            if header { 31.0 } else { 0.0 },
            (w - inset * 2.0).max(1.0),
            (h - if header { 33.0 } else { 0.0 }).max(1.0),
        );
        if is_named(body, "RoamAgent") && tracking_changed {
            body.setNeedsLayout(true);
        }
        if body.frame() != body_frame {
            body.setFrame(body_frame);
        }
    }
    sync_dock(&tile);
}

fn detached_toolbar_ids() -> Retained<NSArray<NSString>> {
    NSArray::from_retained_slice(&[
        NSString::from_str("RoamReturnToWorkspace"),
        NSString::from_str("NSToolbarFlexibleSpaceItem"),
    ])
}

fn set_zoom_button(button: &NSButton, zoom: bool) {
    let title = NSString::from_str(if zoom { "Unzoom Pane" } else { "Zoom Pane" });
    let icon = if zoom {
        "arrow.down.right.and.arrow.up.left"
    } else {
        "arrow.up.left.and.arrow.down.right"
    };
    button.setImage(symbol(icon).as_deref());
    button.setToolTip(Some(&title));
    // SAFETY: NSButton supports the accessibility label property.
    unsafe {
        let _: () = msg_send![button, setAccessibilityLabel: &*title];
    }
}

pub(super) fn set_header_zoom(zoom: bool) {
    let tiles = TILES.with(|tiles| tiles.borrow().clone());
    for tile in tiles {
        if let Some(header) = tile.ivars().header_controls.borrow().as_ref()
            && let Some(button) = header.buttons.get(2)
        {
            set_zoom_button(button, zoom);
        }
    }
}

fn layout_header(tile: &RoamTile) {
    let s = tile.ivars();
    if !s.header.get() || s.grid.get() || s.floating.borrow().is_some() {
        if let Some(header) = s.header_controls.borrow().as_ref() {
            header.stack.setHidden(true);
        }
        return;
    }
    if s.header_controls.borrow().is_none() {
        let stack = NSStackView::initWithFrame(NSStackView::alloc(mtm()), NSRect::default());
        stack.setSpacing(0.0);
        stack.setDistribution(NSStackViewDistribution::FillEqually);
        stack.setDetachesHiddenViews(true);
        let mut buttons = Vec::new();
        for (code, title, icon) in [
            (-1, "Pane Actions", "ellipsis"),
            (13, "Split Right", "plus"),
            (16, "Zoom Pane", "arrow.up.left.and.arrow.down.right"),
            (15, "Close Pane", "xmark"),
        ] {
            let button =
                NSButton::initWithFrame(NSButton::alloc(mtm()), rect(0.0, 0.0, 28.0, 27.0));
            button.setTitle(&NSString::from_str(""));
            button.setBordered(false);
            button.setImage(symbol(icon).as_deref());
            button.setImagePosition(NSCellImagePosition::ImageOnly);
            button.setTag(code as isize);
            button.setToolTip(Some(&NSString::from_str(title)));
            button.setTranslatesAutoresizingMaskIntoConstraints(false);
            // SAFETY: the tile owns the button and implements its action.
            unsafe {
                button.setTarget(Some(tile));
                button.setAction(Some(sel!(paneHeaderAction:)));
                let _: () = msg_send![&*button, setAccessibilityLabel: &*NSString::from_str(title)];
            }
            stack.addArrangedSubview(&button);
            button
                .heightAnchor()
                .constraintEqualToConstant(27.0)
                .setActive(true);
            buttons.push(button);
        }
        tile.addSubview(&stack);
        set_zoom_button(&buttons[2], toolbar::pane_zoom());
        *s.header_controls.borrow_mut() = Some(HeaderControls { stack, buttons });
    }
    let controls = s.header_controls.borrow();
    let header = controls.as_ref().unwrap();
    let width = tile.bounds().size.width;
    let compact = width < 250.0;
    for (i, button) in header.buttons.iter().enumerate() {
        button.setHidden(compact && matches!(i, 1 | 2));
    }
    let size = if compact { 56.0 } else { 112.0 };
    header
        .stack
        .setFrame(rect((width - size).max(0.0), 2.0, size, 27.0));
    header.stack.setHidden(false);
}

/// Header controls receive their own AppKit mouse tracking. The remaining header
/// area is reserved for the workspace's pane drag gesture.
pub(super) fn header_control_at(point: NSPoint) -> bool {
    TILES.with(|tiles| {
        tiles.borrow().iter().any(|tile| {
            let s = tile.ivars();
            if !s.header.get() || s.concealed.get() || s.floating.borrow().is_some() {
                return false;
            }
            s.header_controls.borrow().as_ref().is_some_and(|header| {
                let p = header.stack.convertPoint_fromView(point, None);
                let b = header.stack.bounds();
                !header.stack.isHidden()
                    && p.x >= b.origin.x
                    && p.x < b.origin.x + b.size.width
                    && p.y >= b.origin.y
                    && p.y < b.origin.y + b.size.height
            })
        })
    })
}

fn update_hover(tile: &RoamTile, event: &objc2_app_kit::NSEvent) {
    // SAFETY: NSEvent locationInWindow is an NSPoint in the window's coordinates.
    let p: NSPoint = unsafe { msg_send![event, locationInWindow] };
    let local = tile.convertPoint_fromView(p, None);
    let d = tile.bounds().size.width - local.x;
    let compact = tile.bounds().size.width < 250.0;
    let width = if compact { 56.0 } else { 112.0 };
    let index = if (0.0..width).contains(&d) && (0.0..31.0).contains(&local.y) {
        if d < 30.0 {
            0
        } else if compact {
            3
        } else if d < 58.0 {
            1
        } else {
            2
        }
    } else {
        -1
    };
    if tile.ivars().hover.replace(index) != index {
        tile.setNeedsDisplay(true);
    }
}

#[derive(Default)]
struct ButtonState {
    sector: RefCell<Option<Retained<NSBezierPath>>>,
    center: Cell<NSPoint>,
    lift: Cell<NSPoint>,
    compact: Cell<bool>,
    hovered: Cell<bool>,
    progress: Cell<f64>,
    animating: Cell<bool>,
    tracking: RefCell<Option<Retained<NSTrackingArea>>>,
}

define_class!(
    #[unsafe(super(NSButton))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ButtonState]
    struct RoamPaneButton;

    // SAFETY: NSButton already implements NSObjectProtocol.
    unsafe impl NSObjectProtocol for RoamPaneButton {}

    impl RoamPaneButton {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool { true }

        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            // SAFETY: the superview owns the button while the hit test is in progress.
            let parent = unsafe { self.superview() };
            let inside = self.ivars().sector.borrow().as_ref().is_none_or(|path| {
                path.containsPoint(self.convertPoint_fromView(point, parent.as_deref()))
            });
            if inside {
                // SAFETY: NSButton's hitTest returns a view in its hierarchy.
                unsafe { msg_send![super(self), hitTest: point] }
            } else { None }
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking(&self) {
            // SAFETY: forward the update to NSButton.
            let _: () = unsafe { msg_send![super(self), updateTrackingAreas] };
            let s = self.ivars();
            if let Some(old) = s.tracking.borrow_mut().take() { self.removeTrackingArea(&old); }
            if s.sector.borrow().is_none() { return; }
            // SAFETY: this button owns the tracking area and implements its mouse callbacks.
            let area = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(), NSRect::default(),
                    NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::MouseMoved |
                    NSTrackingAreaOptions::ActiveInKeyWindow | NSTrackingAreaOptions::InVisibleRect,
                    Some(self), None)
            };
            self.addTrackingArea(&area);
            *s.tracking.borrow_mut() = Some(area);
        }

        #[unsafe(method(mouseMoved:))]
        fn moved(&self, event: &objc2_app_kit::NSEvent) {
            // SAFETY: the event carries its location in window coordinates.
            let p: NSPoint = unsafe { msg_send![event, locationInWindow] };
            let local = self.convertPoint_fromView(p, None);
            let inside = self.ivars().sector.borrow().as_ref().is_some_and(|p| p.containsPoint(local));
            set_button_hover(self, inside);
        }

        #[unsafe(method(mouseEntered:))]
        fn entered(&self, event: &objc2_app_kit::NSEvent) {
            // SAFETY: the event carries its location in window coordinates.
            let p: NSPoint = unsafe { msg_send![event, locationInWindow] };
            let local = self.convertPoint_fromView(p, None);
            let inside = self.ivars().sector.borrow().as_ref().is_some_and(|p| p.containsPoint(local));
            set_button_hover(self, inside);
        }

        #[unsafe(method(mouseExited:))]
        fn exited(&self, _event: &objc2_app_kit::NSEvent) { set_button_hover(self, false); }

        #[unsafe(method(advanceHover:))]
        fn advance_hover(&self, _sender: *mut AnyObject) { advance_hover(self); }

        #[unsafe(method(drawFocusRingMask))]
        fn focus_ring(&self) {
            if let Some(path) = self.ivars().sector.borrow().as_ref() { path.fill(); }
            else {
                // SAFETY: forward ordinary buttons to AppKit's focus ring.
                let _: () = unsafe { msg_send![super(self), drawFocusRingMask] };
            }
        }

        #[unsafe(method(drawRect:))]
        fn draw_button(&self, dirty: NSRect) {
            let s = self.ivars();
            let Some(path) = s.sector.borrow().clone() else {
                // SAFETY: non-wheel buttons use the standard NSButton drawing.
                let _: () = unsafe { msg_send![super(self), drawRect: dirty] };
                return;
            };
            // SAFETY: NSButton implements isHighlighted.
            let highlighted: bool = unsafe { msg_send![self, isHighlighted] };
            let progress = if highlighted { 1.0 } else { s.progress.get() };
            let lift = if highlighted { 0.0 } else { progress };
            // SAFETY: AppKit graphics state is balanced around the drawing operation.
            unsafe { let _: () = msg_send![objc2::class!(NSGraphicsContext), saveGraphicsState]; }
            if lift > 0.0 {
                // SAFETY: NSAffineTransform translates the artwork without changing the hit path.
                unsafe {
                    let transform: Retained<AnyObject> = msg_send![objc2::class!(NSAffineTransform), transform];
                    let delta = s.lift.get();
                    let _: () = msg_send![&*transform, translateXBy: delta.x * lift, yBy: delta.y * lift];
                    let _: () = msg_send![&*transform, concat];
                }
            }
            // SAFETY: AppKit's standard colors provide the wheel's fill and outline.
            unsafe {
                let accent: Retained<NSColor> = msg_send![objc2::class!(NSColor), controlAccentColor];
                let base: Retained<NSColor> = msg_send![objc2::class!(NSColor), controlBackgroundColor];
                let label: Retained<NSColor> = msg_send![objc2::class!(NSColor), labelColor];
                let separator: Retained<NSColor> = msg_send![objc2::class!(NSColor), separatorColor];
                let base: Option<Retained<NSColor>> = msg_send![&*base, blendedColorWithFraction: 0.06f64, ofColor: &*label];
                let fill: Option<Retained<NSColor>> = msg_send![&**base.as_ref().unwrap(),
                    blendedColorWithFraction: if highlighted { 0.26f64 } else { 0.12 * progress }, ofColor: &*accent];
                if let Some(fill) = fill {
                    let fill: Retained<NSColor> = msg_send![&*fill, colorWithAlphaComponent: 0.96f64];
                    fill.setFill();
                    path.fill();
                }
                let line: Option<Retained<NSColor>> = msg_send![&*separator, blendedColorWithFraction: progress, ofColor: &*accent];
                if let Some(line) = line { line.setStroke(); path.setLineWidth(0.5 + 0.5 * progress); path.stroke(); }
            }
            let p = s.center.get();
            let size = (if s.compact.get() { 17.0 } else { 23.0 }) * (1.0 + 0.12 * lift);
            if let Some(image) = self.image() {
                draw_image(&image, rect(p.x - size / 2.0, p.y - size / 2.0 - if s.compact.get() { 0.0 } else { 10.0 }, size, size), 1.0);
            }
            if !s.compact.get() {
                let title = self.title();
                draw_text_aligned(&title, rect(p.x - 55.0, p.y + 5.0, 110.0, 18.0), true);
            }
            // SAFETY: balances saveGraphicsState above.
            unsafe { let _: () = msg_send![objc2::class!(NSGraphicsContext), restoreGraphicsState]; }
        }
    }
);

impl RoamPaneButton {
    fn new(tile: &RoamTile, tag: i32) -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(ButtonState::default());
        // SAFETY: initialize the NSButton superclass with a valid frame.
        let button: Retained<Self> =
            unsafe { msg_send![super(this), initWithFrame: NSRect::default()] };
        button.setTag(isize::try_from(tag).unwrap());
        // SAFETY: the tile implements openBlankPane: and owns the button.
        unsafe {
            button.setTarget(Some(tile));
            button.setAction(Some(sel!(openBlankPane:)));
        }
        // SAFETY: NSBezelStylePush is the rounded standard button style.
        button.setBezelStyle(objc2_app_kit::NSBezelStyle::Push);
        button
    }

    fn place_at(&self, center: NSPoint, radius: f64) {
        let angle: f64 = match self.tag() {
            1 => -90.0,
            138 => 150.0,
            _ => 30.0,
        };
        let (dy, dx) = angle.to_radians().sin_cos();
        let tip = NSPoint::new(center.x + 3.0 * dx, center.y + 3.0 * dy);
        let path = NSBezierPath::bezierPath();
        path.moveToPoint(tip);
        path.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle(
            tip,
            radius,
            angle - 60.0,
            angle + 60.0,
        );
        path.closePath();
        let bounds = path.bounds();
        let left = (bounds.origin.x - 10.0).floor();
        let top = (bounds.origin.y - 10.0).floor();
        let right = (bounds.origin.x + bounds.size.width + 10.0).ceil();
        let bottom = (bounds.origin.y + bounds.size.height + 10.0).ceil();
        let local_tip = NSPoint::new(tip.x - left, tip.y - top);
        let local = NSBezierPath::bezierPath();
        local.moveToPoint(local_tip);
        local.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle(
            local_tip,
            radius,
            angle - 60.0,
            angle + 60.0,
        );
        local.closePath();
        let s = self.ivars();
        *s.sector.borrow_mut() = Some(local);
        s.center.set(NSPoint::new(
            local_tip.x + radius * 0.58 * dx,
            local_tip.y + radius * 0.58 * dy,
        ));
        s.lift.set(NSPoint::new(4.0 * dx, 4.0 * dy));
        s.compact.set(radius < 101.0);
        self.setFrame(rect(left, top, right - left, bottom - top));
        self.setHidden(false);
        self.updateTrackingAreas();
        let view: &NSView = self;
        view.setNeedsDisplay(true);
    }
}

fn set_button_hover(button: &RoamPaneButton, hovered: bool) {
    let s = button.ivars();
    if s.hovered.replace(hovered) == hovered || s.animating.get() {
        return;
    }
    advance_hover(button);
}

fn advance_hover(button: &RoamPaneButton) {
    let s = button.ivars();
    let target: f64 = if s.hovered.get() { 1.0 } else { 0.0 };
    let step = if duration() <= 0.0 || roam_reduce_motion() {
        1.0
    } else {
        (1.0 / (duration() * 0.75 * 60.0)).min(1.0)
    };
    let old = s.progress.get();
    let next = if target > old {
        (old + step).min(target)
    } else {
        (old - step).max(target)
    };
    s.progress.set(next);
    let view: &NSView = button;
    view.setNeedsDisplay(true);
    s.animating.set(next != target);
    if next != target {
        // SAFETY: the button implements advanceHover: and the run loop retains the target.
        let _: () = unsafe {
            msg_send![button, performSelector: sel!(advanceHover:),
            withObject: std::ptr::null::<AnyObject>(), afterDelay: 1.0f64 / 60.0]
        };
    }
}

fn layout_buttons(tile: &RoamTile) {
    let s = tile.ivars();
    let bounds = tile.bounds();
    let width = bounds.size.width;
    let top = if s.header.get() { 31.0 } else { 0.0 };
    let height = bounds.size.height - top;
    if !s.blank.get() || s.grid.get() || height < 38.0 || width < 50.0 {
        for button in s.buttons.borrow().iter() {
            button.setHidden(true);
        }
        return;
    }
    if s.buttons.borrow().is_empty() {
        let mut tags = vec![1, 138, 72];
        if std::env::var("ROAM_TEST_PANES").as_deref() == Ok("1") {
            tags.push(71);
        }
        let buttons: Vec<_> = tags
            .into_iter()
            .map(|tag| {
                let button = RoamPaneButton::new(tile, tag);
                tile.addSubview(&button);
                button
            })
            .collect();
        *s.buttons.borrow_mut() = buttons;
    }
    let buttons = s.buttons.borrow();
    let floating = s.floating.borrow().is_some();
    let count = if floating { 1 } else { buttons.len() };
    let available = height - if count == 4 { 38.0 } else { 0.0 };
    let radius = ((width.min(available) / 2.0).floor() - 7.0).min(125.0);
    let wheel = !floating && radius >= 44.0;
    for button in buttons.iter().skip(count) {
        button.setHidden(true);
    }
    let vertical = wheel || height >= count as f64 * 38.0;
    let slot = if vertical {
        width
    } else {
        width / count as f64
    };
    let titles = ["Browser", "Agent", "Terminal", "Metal Test"];
    let icons = ["globe", "sparkles", "terminal", "cube"];
    for (i, button) in buttons.iter().take(count).enumerate() {
        button.setHidden(false);
        let title = if floating {
            "Return to Workspace"
        } else {
            titles[i]
        };
        button.setTitle(&NSString::from_str(title));
        // SAFETY: accessibility labels are standard AppKit properties.
        unsafe {
            let _: () = msg_send![&**button, setAccessibilityLabel: &*NSString::from_str(title)];
        }
        let hint = if i == 0 && !floating {
            let hint = address_hint();
            if hint.is_empty() {
                title.to_owned()
            } else {
                hint
            }
        } else {
            title.to_owned()
        };
        button.setToolTip(Some(&NSString::from_str(&hint)));
        let image = symbol(if floating {
            "rectangle.inset.filled"
        } else {
            icons[i]
        });
        button.setImage(image.as_deref());
        if wheel && i < 3 {
            button.place_at(NSPoint::new(width / 2.0, top + available / 2.0), radius);
            continue;
        }
        *button.ivars().sector.borrow_mut() = None;
        button.setImagePosition(NSCellImagePosition::ImageLeft);
        button.sizeToFit();
        if button.frame().size.width > slot - 10.0 {
            button.setImagePosition(NSCellImagePosition::ImageOnly);
            button.sizeToFit();
        }
        let x = if vertical {
            width / 2.0
        } else {
            slot * (i as f64 + 0.5)
        };
        let mut y = top
            + height / 2.0
            + if vertical {
                (i as f64 - (count as f64 - 1.0) / 2.0) * 38.0
            } else {
                0.0
            };
        if wheel {
            y = top + available / 2.0 + radius + 24.0;
        }
        let frame = button.frame();
        let w = slot.min(frame.size.width);
        button.setFrame(rect(
            (x - w / 2.0).round(),
            (y - frame.size.height / 2.0).round(),
            w,
            frame.size.height,
        ));
    }
}

pub(super) fn blank_buttons(pane: i32) -> Vec<(i32, Retained<NSButton>, NSPoint)> {
    let tile = TILES.with(|t| {
        t.borrow()
            .iter()
            .find(|t| t.ivars().pane.get() == pane)
            .cloned()
    });
    let Some(tile) = tile else {
        return Vec::new();
    };
    tile.layoutSubtreeIfNeeded();
    tile.ivars()
        .buttons
        .borrow()
        .iter()
        .map(|b| {
            let center = if b.ivars().sector.borrow().is_some() {
                b.ivars().center.get()
            } else {
                let r = b.bounds();
                NSPoint::new(
                    r.origin.x + r.size.width / 2.0,
                    r.origin.y + r.size.height / 2.0,
                )
            };
            // SAFETY: RoamPaneButton is an NSButton subclass.
            let button = unsafe {
                Retained::retain(
                    (&**b as *const RoamPaneButton)
                        .cast_mut()
                        .cast::<NSButton>(),
                )
            }
            .unwrap();
            (b.tag() as i32, button, center)
        })
        .collect()
}

pub(super) fn check_hover() -> bool {
    let tiles = TILES.with(|t| t.borrow().clone());
    let Some(tile) = tiles.into_iter().find(|t| {
        t.ivars().header.get()
            && !t.ivars().concealed.get()
            && !t.ivars().grid.get()
            && t.ivars().floating.borrow().is_none()
            && t.ivars().tracking.borrow().is_some()
    }) else {
        return false;
    };
    let b = tile.bounds();
    let area = rect(b.size.width - 30.0, 0.0, 30.0, 31.0);
    let Some(idle) = tile.bitmapImageRepForCachingDisplayInRect(area) else {
        return false;
    };
    let Some(over) = tile.bitmapImageRepForCachingDisplayInRect(area) else {
        return false;
    };
    let saved = tile.ivars().hover.replace(-1);
    tile.setNeedsDisplay(true);
    tile.cacheDisplayInRect_toBitmapImageRep(area, &idle);
    tile.ivars().hover.set(0);
    tile.setNeedsDisplay(true);
    tile.cacheDisplayInRect_toBitmapImageRep(area, &over);
    tile.ivars().hover.set(saved);
    tile.setNeedsDisplay(true);
    let (w, h) = (over.pixelsWide(), over.pixelsHigh());

    match (idle.colorAtX_y(w / 2, h / 6), over.colorAtX_y(w / 2, h / 6)) {
        (Some(a), Some(b)) => {
            // SAFETY: NSColor implements isEqual:.
            let equal: bool = unsafe { msg_send![&*a, isEqual: &*b] };
            !equal
        }
        _ => false,
    }
}
