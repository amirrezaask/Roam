//! Native attachment cards and bounded image/audio previews.
use objc2::{
    AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send,
    rc::Allocated,
    rc::Retained,
    runtime::{AnyClass, AnyObject, ProtocolObject},
    sel,
};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSBackingStoreType, NSBezierPath, NSButton, NSColor,
    NSCompositingOperation, NSImage, NSImageScaling, NSImageView, NSPanel, NSSound,
    NSSoundDelegate, NSView, NSWindow, NSWindowDelegate, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{
    MainThreadMarker, NSData, NSDataBase64DecodingOptions, NSNotification, NSObjectProtocol,
    NSPoint, NSRect, NSSize, NSString, NSURL,
};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    path::{Path, PathBuf},
    ptr,
};

const INLINE_LIMIT: usize = 16 * 1024 * 1024;
const FILE_LIMIT: u64 = 32 * 1024 * 1024;

// Referencing the class symbol keeps QuickLookUI linked when dead stripping is enabled.
#[link(name = "QuickLookUI", kind = "framework")]
unsafe extern "C" {
    #[link_name = "OBJC_CLASS_$_QLPreviewView"]
    static QL_PREVIEW_VIEW_CLASS: AnyClass;
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn absolute_path(value: &Value) -> PathBuf {
    let path = string(value);
    let path = if let Some(rest) = path.strip_prefix("~/") {
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join(rest))
            .unwrap_or_default()
    } else {
        PathBuf::from(path)
    };
    if path.is_absolute() {
        path
    } else {
        PathBuf::new()
    }
}

fn readable_file(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && std::fs::symlink_metadata(path)
            .is_ok_and(|m| m.file_type().is_file() && m.len() <= FILE_LIMIT)
}

fn quick_look_extension(path: &Path) -> bool {
    // QLPreviewView has no synchronous capability query. Limit its use to common
    // formats and retain Finder's reveal action for other files.
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "pdf"
                    | "txt"
                    | "md"
                    | "rtf"
                    | "csv"
                    | "json"
                    | "xml"
                    | "html"
                    | "htm"
                    | "doc"
                    | "docx"
                    | "xls"
                    | "xlsx"
                    | "ppt"
                    | "pptx"
                    | "pages"
                    | "numbers"
                    | "key"
                    | "png"
                    | "jpg"
                    | "jpeg"
                    | "gif"
                    | "tif"
                    | "tiff"
                    | "heic"
                    | "heif"
                    | "webp"
                    | "bmp"
                    | "svg"
                    | "mov"
                    | "mp4"
                    | "m4v"
            )
        })
}

fn quick_look_file(path: &Path) -> bool {
    quick_look_extension(path)
        && std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_file())
}

fn quick_look_view(path: &Path, frame: NSRect) -> Option<Retained<NSView>> {
    if !quick_look_file(path) {
        return None;
    }
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    // SAFETY: QLPreviewView subclasses NSView. Its designated initializer accepts
    // a frame and QLPreviewViewStyleNormal (0). NSURL conforms to QLPreviewItem.
    unsafe {
        let allocated: Allocated<NSView> = msg_send![&QL_PREVIEW_VIEW_CLASS, alloc];
        let view: Option<Retained<NSView>> =
            msg_send![allocated, initWithFrame: frame, style: 0usize];
        if let Some(view) = &view {
            let _: () = msg_send![&**view, setShouldCloseWithWindow: false];
            let _: () = msg_send![&**view, setAutostarts: false];
            let _: () = msg_send![&**view, setPreviewItem: &*url];
        }
        view
    }
}

fn inline_data(uri: &str, kind: &str) -> Option<Retained<NSData>> {
    if uri.len() > INLINE_LIMIT || !uri.starts_with("data:") {
        return None;
    }
    let (header, encoded) = uri.split_once(',')?;
    if header.len() > 128 {
        return None;
    }
    let header = header.to_ascii_lowercase();
    if !header.starts_with(&format!("data:{kind}/")) || !header.ends_with(";base64") {
        return None;
    }
    // NSData validates the base64 input and returns nil for invalid data.
    NSData::initWithBase64EncodedString_options(
        NSData::alloc(),
        &NSString::from_str(encoded),
        NSDataBase64DecodingOptions::empty(),
    )
}

// ImageIO is used directly to inspect dimensions before allocating a thumbnail.
// All Create/Copy results below are balanced with CFRelease.
type CF = *const c_void;
#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    static kCGImageSourceShouldCache: CF;
    static kCGImagePropertyPixelWidth: CF;
    static kCGImagePropertyPixelHeight: CF;
    static kCGImageSourceCreateThumbnailFromImageAlways: CF;
    static kCGImageSourceCreateThumbnailWithTransform: CF;
    static kCGImageSourceThumbnailMaxPixelSize: CF;
    static kCGImageSourceShouldCacheImmediately: CF;
    fn CGImageSourceCreateWithURL(url: CF, options: CF) -> CF;
    fn CGImageSourceCreateWithData(data: CF, options: CF) -> CF;
    fn CGImageSourceCopyPropertiesAtIndex(source: CF, index: usize, options: CF) -> CF;
    fn CGImageSourceCreateThumbnailAtIndex(source: CF, index: usize, options: CF) -> CF;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFBooleanTrue: CF;
    static kCFBooleanFalse: CF;
    fn CFDictionaryCreate(
        allocator: CF,
        keys: *const CF,
        values: *const CF,
        count: isize,
        key_callbacks: CF,
        value_callbacks: CF,
    ) -> CF;
    fn CFDictionaryGetValue(dictionary: CF, key: CF) -> CF;
    fn CFNumberCreate(allocator: CF, number_type: isize, value: CF) -> CF;
    fn CFNumberGetValue(number: CF, number_type: isize, value: *mut c_void) -> u8;
    fn CFRelease(value: CF);
}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGImageGetWidth(image: CF) -> usize;
    fn CGImageGetHeight(image: CF) -> usize;
    fn CGImageRelease(image: CF);
}

fn image(
    path: &Path,
    uri: &str,
    max_pixel: i32,
    mtm: MainThreadMarker,
) -> Option<Retained<NSImage>> {
    // SAFETY: ImageIO and CoreFoundation use toll-free bridging for NSURL/NSData.
    // The dictionaries borrow live constants and values until their consumers return.
    unsafe {
        let keys = [kCGImageSourceShouldCache];
        let values = [kCFBooleanFalse];
        let options = CFDictionaryCreate(
            ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            ptr::null(),
            ptr::null(),
        );
        if options.is_null() {
            return None;
        }
        let source = if readable_file(path) {
            let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
            CGImageSourceCreateWithURL(Retained::as_ptr(&url).cast(), options)
        } else if let Some(data) = inline_data(uri, "image") {
            CGImageSourceCreateWithData(Retained::as_ptr(&data).cast(), options)
        } else {
            ptr::null()
        };
        CFRelease(options);
        if source.is_null() {
            return None;
        }
        let props = CGImageSourceCopyPropertiesAtIndex(source, 0, ptr::null());
        let mut width: i64 = 0;
        let mut height: i64 = 0;
        if !props.is_null() {
            let w = CFDictionaryGetValue(props, kCGImagePropertyPixelWidth);
            let h = CFDictionaryGetValue(props, kCGImagePropertyPixelHeight);
            if !w.is_null() {
                CFNumberGetValue(w, 4, (&mut width as *mut i64).cast());
            }
            if !h.is_null() {
                CFNumberGetValue(h, 4, (&mut height as *mut i64).cast());
            }
            CFRelease(props);
        }
        let mut thumbnail = ptr::null();
        if width > 0
            && height > 0
            && width <= 32768
            && height <= 32768
            && width * height <= 64 * 1024 * 1024
        {
            // kCFNumberSInt32Type is 3.
            let number = CFNumberCreate(ptr::null(), 3, (&max_pixel as *const i32).cast());
            if !number.is_null() {
                let keys = [
                    kCGImageSourceCreateThumbnailFromImageAlways,
                    kCGImageSourceCreateThumbnailWithTransform,
                    kCGImageSourceThumbnailMaxPixelSize,
                    kCGImageSourceShouldCacheImmediately,
                ];
                let values = [kCFBooleanTrue, kCFBooleanTrue, number, kCFBooleanTrue];
                let options = CFDictionaryCreate(
                    ptr::null(),
                    keys.as_ptr(),
                    values.as_ptr(),
                    4,
                    ptr::null(),
                    ptr::null(),
                );
                if !options.is_null() {
                    thumbnail = CGImageSourceCreateThumbnailAtIndex(source, 0, options);
                    CFRelease(options);
                }
                CFRelease(number);
            }
        }
        CFRelease(source);
        if thumbnail.is_null() {
            return None;
        }
        let size = NSSize::new(
            CGImageGetWidth(thumbnail) as f64,
            CGImageGetHeight(thumbnail) as f64,
        );
        // SAFETY: The CGImage remains live through initialization; NSImage retains it.
        let result: Retained<NSImage> =
            msg_send![NSImage::alloc(), initWithCGImage: thumbnail, size: size];
        CGImageRelease(thumbnail);
        let _ = mtm;
        Some(result)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Image,
    Audio,
    File,
}

#[derive(Default)]
struct CardState {
    kind: Option<Kind>,
    path: PathBuf,
    uri: String,
    thumbnail: Option<Retained<NSImage>>,
    hovered: Cell<bool>,
    tracking: RefCell<Option<Retained<AnyObject>>>,
}

define_class!(
    // SAFETY: NSButton supports subclassing and the ivars stay on the main thread.
    #[unsafe(super = NSButton)]
    #[thread_kind = MainThreadOnly]
    #[ivars = CardState]
    struct RoamMediaCard;

    impl RoamMediaCard {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool { true }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking(&self) {
            // SAFETY: This forwards AppKit's tracking update to the superclass.
            unsafe { let _: () = msg_send![super(self), updateTrackingAreas]; }
            let state = self.ivars();
            if state.tracking.borrow().is_none() {
                // SAFETY: NSTrackingArea accepts a view owner and a zero rect with
                // NSTrackingInVisibleRect. The area is retained by the view.
                unsafe {
                    let cls = objc2::class!(NSTrackingArea);
                    let area: Option<Retained<AnyObject>> = msg_send![
                        msg_send![cls, alloc],
                        initWithRect: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0)),
                        options: (1usize | 0x20 | 0x200),
                        owner: self,
                        userInfo: ptr::null::<AnyObject>()
                    ];
                    if let Some(area) = area {
                        let _: () = msg_send![self, addTrackingArea: &*area];
                        *state.tracking.borrow_mut() = Some(area);
                    }
                }
            }
            let hovered = self.window().is_some_and(|window| {
                window.isKeyWindow() && !self.isHiddenOrHasHiddenAncestor()
                    && self.mouse_inRect(
                        self.convertPoint_fromView(window.mouseLocationOutsideOfEventStream(), None),
                        self.visibleRect(),
                    )
            });
            if state.hovered.replace(hovered) != hovered {
                NSView::setNeedsDisplay(self, true);
            }
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, event: &AnyObject) {
            if self.is_tracking_event(event) {
                self.ivars().hovered.set(true);
                NSView::setNeedsDisplay(self, true);
            } else {
                // SAFETY: Forward unrelated AppKit tracking events to NSButton.
                unsafe { let _: () = msg_send![super(self), mouseEntered: event]; }
            }
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, event: &AnyObject) {
            if self.is_tracking_event(event) {
                self.ivars().hovered.set(false);
                NSView::setNeedsDisplay(self, true);
            } else {
                // SAFETY: Forward unrelated AppKit tracking events to NSButton.
                unsafe { let _: () = msg_send![super(self), mouseExited: event]; }
            }
        }

        #[unsafe(method(viewDidHide))]
        fn view_did_hide(&self) {
            self.ivars().hovered.set(false);
            // SAFETY: Forward the view lifecycle event to NSButton.
            unsafe { let _: () = msg_send![super(self), viewDidHide]; }
        }

        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            // SAFETY: Forward AppKit's cursor update before registering the card cursor.
            unsafe {
                let _: () = msg_send![super(self), resetCursorRects];
                if self.isEnabled() && self.action().is_some() {
                    let cursor: Retained<AnyObject> = msg_send![objc2::class!(NSCursor), pointingHandCursor];
                    let visible: NSRect = msg_send![self, visibleRect];
                    let _: () = msg_send![self, addCursorRect: visible, cursor: &*cursor];
                }
            }
        }

        #[unsafe(method(drawRect:))]
        fn draw(&self, _dirty: NSRect) {
            self.draw_card();
        }
    }
);

impl RoamMediaCard {
    fn new(mtm: MainThreadMarker, state: CardState) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(state);
        // SAFETY: NSButton's initializer accepts a frame and initializes its superclass.
        unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 0.0, 0.0)] }
    }

    fn is_tracking_event(&self, event: &AnyObject) -> bool {
        // SAFETY: Mouse enter/exit events provide an optional tracking area.
        let area: Option<Retained<AnyObject>> = unsafe { msg_send![event, trackingArea] };
        let tracking = self.ivars().tracking.borrow();
        match (area.as_ref(), tracking.as_ref()) {
            (Some(area), Some(tracking)) => ptr::eq(&**area, &**tracking),
            _ => false,
        }
    }

    fn draw_card(&self) {
        let b = self.bounds();
        let bounds = rect(
            0.5,
            0.5,
            (b.size.width - 1.0).max(0.0),
            (b.size.height - 1.0).max(0.0),
        );
        let outline = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(bounds, 12.0, 12.0);
        NSColor::controlBackgroundColor().setFill();
        outline.fill();
        let focused = self
            .window()
            .and_then(|w| w.firstResponder())
            .is_some_and(|r| {
                Retained::as_ptr(&r).cast::<()>() == (self as *const Self).cast::<()>()
            });
        let interact = if self.isHighlighted() {
            0.16
        } else if self.ivars().hovered.get() {
            0.085
        } else {
            0.0
        };
        if interact > 0.0 && self.isEnabled() {
            NSColor::labelColor()
                .colorWithAlphaComponent(interact)
                .setFill();
            outline.fill();
        }
        if focused {
            NSColor::keyboardFocusIndicatorColor().setStroke();
        } else {
            NSColor::separatorColor()
                .colorWithAlphaComponent(0.65)
                .setStroke();
        }
        outline.setLineWidth(if focused { 2.0 } else { 1.0 });
        outline.stroke();
        let state = self.ivars();
        let is_image = state.kind == Some(Kind::Image);
        if let Some(thumbnail) = state.thumbnail.as_ref().filter(|_| is_image) {
            // SAFETY: Graphics state is restored after clipping and drawing.
            unsafe {
                let _: () = msg_send![objc2::class!(NSGraphicsContext), saveGraphicsState];
            }
            outline.addClip();
            // SAFETY: Thumbnail is a retained NSImage on the AppKit thread.
            let size: NSSize = unsafe { msg_send![thumbnail, size] };
            let scale = (bounds.size.width / size.width.max(1.0))
                .max(bounds.size.height / size.height.max(1.0));
            let w = size.width * scale;
            let h = size.height * scale;
            let dest = rect(
                bounds.origin.x + (bounds.size.width - w) / 2.0,
                bounds.origin.y + (bounds.size.height - h) / 2.0,
                w,
                h,
            );
            // SAFETY: The image is drawn in the current flipped graphics context.
            unsafe {
                let _: () = msg_send![thumbnail,
                    drawInRect: dest, fromRect: rect(0.0, 0.0, 0.0, 0.0),
                    operation: NSCompositingOperation::SourceOver, fraction: 1.0f64,
                    respectFlipped: true, hints: ptr::null::<AnyObject>()];
                let _: () = msg_send![objc2::class!(NSGraphicsContext), restoreGraphicsState];
            }
            if interact > 0.0 && self.isEnabled() {
                NSColor::labelColor()
                    .colorWithAlphaComponent(interact)
                    .setFill();
                outline.fill();
            }
            if focused {
                NSColor::keyboardFocusIndicatorColor().setStroke();
            } else {
                NSColor::separatorColor()
                    .colorWithAlphaComponent(0.65)
                    .setStroke();
            }
            outline.stroke();
            return;
        }
        let symbol = if is_image {
            "photo"
        } else if state.kind == Some(Kind::Audio) {
            "waveform"
        } else {
            "doc"
        };
        if let Some(icon) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(symbol),
            None,
        ) {
            let side = if is_image { 28.0 } else { 23.0 };
            let icon_rect = if is_image {
                rect(
                    (bounds.size.width - side) / 2.0,
                    (bounds.size.height - 20.0 - side) / 2.0,
                    side,
                    side,
                )
            } else {
                rect(10.0, (bounds.size.height - side) / 2.0, side, side)
            };
            // SAFETY: Preserve the drawing state around the symbol's color and drawing.
            unsafe {
                let _: () = msg_send![objc2::class!(NSGraphicsContext), saveGraphicsState];
                NSColor::secondaryLabelColor().set();
                let _: () = msg_send![&*icon, drawInRect: icon_rect, fromRect: rect(0.0,0.0,0.0,0.0),
                    operation: NSCompositingOperation::SourceOver, fraction: 0.8f64,
                    respectFlipped: true, hints: ptr::null::<AnyObject>()];
                let _: () = msg_send![objc2::class!(NSGraphicsContext), restoreGraphicsState];
            }
        }
        let label_rect = if is_image {
            rect(
                7.0,
                bounds.size.height - 21.0,
                (bounds.size.width - 14.0).max(1.0),
                15.0,
            )
        } else {
            rect(
                40.0,
                (bounds.size.height - 15.0) / 2.0,
                (bounds.size.width - 48.0).max(1.0),
                15.0,
            )
        };
        // SAFETY: AppKit's standard text attributes use these documented keys and values.
        unsafe {
            let paragraph: Retained<AnyObject> =
                msg_send![objc2::class!(NSMutableParagraphStyle), new];
            let _: () = msg_send![&*paragraph, setLineBreakMode: 5isize];
            let _: () =
                msg_send![&*paragraph, setAlignment: if is_image { 1isize } else { 0isize }];
            let font = super::font(11.0, 0.23);
            let color = NSColor::secondaryLabelColor();
            let keys = [
                objc2_app_kit::NSFontAttributeName,
                objc2_app_kit::NSForegroundColorAttributeName,
                objc2_app_kit::NSParagraphStyleAttributeName,
            ];
            let values: [&AnyObject; 3] = [&font, &color, &paragraph];
            let attrs =
                objc2_foundation::NSDictionary::<NSString, AnyObject>::from_slices(&keys, &values);
            let _: () = msg_send![&*self.title(), drawInRect: label_rect, withAttributes: &*attrs];
        }
    }
}

struct Preview {
    panel: Retained<NSPanel>,
    quick_look: Option<Retained<NSView>>,
    sound: Option<Retained<NSSound>>,
    play: Option<Retained<NSButton>>,
}

impl Preview {
    fn close_resources(&self) {
        if let Some(view) = &self.quick_look {
            // SAFETY: This view is a QLPreviewView configured for explicit closure.
            unsafe {
                let _: () = msg_send![&**view, close];
            }
        }
        if let Some(sound) = &self.sound {
            sound.setDelegate(None);
            sound.stop();
        }
    }

    fn close(self) {
        self.panel.setDelegate(None);
        self.close_resources();
        self.panel.close();
    }
}

#[derive(Default)]
struct HostState {
    cards: RefCell<Vec<Retained<RoamMediaCard>>>,
    preview: RefCell<Option<Preview>>,
}

impl HostState {
    fn close_preview(&self) {
        let preview = self.preview.borrow_mut().take();
        if let Some(preview) = preview {
            preview.close();
        }
    }
}

impl Drop for HostState {
    fn drop(&mut self) {
        self.close_preview();
    }
}

define_class!(
    // SAFETY: NSView supports subclassing and the view and delegates are main-thread only.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = HostState]
    struct RoamMediaHost;

    // SAFETY: NSObjectProtocol has no additional requirements.
    unsafe impl NSObjectProtocol for RoamMediaHost {}

    // SAFETY: The callbacks follow the NSSoundDelegate signatures.
    unsafe impl NSSoundDelegate for RoamMediaHost {
        #[unsafe(method(sound:didFinishPlaying:))]
        fn sound_did_finish(&self, sound: &NSSound, _finished: bool) {
            let state = self.ivars().preview.borrow();
            if let Some(preview) = state.as_ref()
                && preview.sound.as_deref().is_some_and(|s| ptr::eq(s, sound))
                && let Some(button) = &preview.play
            {
                button.setTitle(&NSString::from_str("Play"));
            }
        }
    }

    // SAFETY: The callback follows the NSWindowDelegate signature.
    unsafe impl NSWindowDelegate for RoamMediaHost {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, notification: &NSNotification) {
            let object = notification.object();
            let matches = self.ivars().preview.borrow().as_ref().is_some_and(|p| {
                object.as_ref().is_some_and(|o| Retained::as_ptr(o).cast::<()>() == Retained::as_ptr(&p.panel).cast::<()>() )
            });
            if matches {
                let preview = self.ivars().preview.borrow_mut().take();
                if let Some(preview) = preview {
                    preview.panel.setDelegate(None);
                    preview.close_resources();
                }
            }
        }
    }

    impl RoamMediaHost {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool { true }

        #[unsafe(method(viewWillMoveToWindow:))]
        fn view_will_move(&self, window: Option<&NSWindow>) {
            if window.is_none() {
                self.ivars().close_preview();
            }
            // SAFETY: Forward the AppKit lifecycle callback to NSView.
            unsafe { let _: () = msg_send![super(self), viewWillMoveToWindow: window]; }
        }

        #[unsafe(method(openMediaCard:))]
        fn open_card(&self, card: &RoamMediaCard) {
            let state = card.ivars();
            let path = &state.path;
            let mtm = self.mtm();
            let quick_look = if matches!(state.kind, Some(Kind::Image | Kind::File)) {
                quick_look_view(path, rect(0.0, 0.0, 640.0, 480.0))
            } else {
                None
            };
            if state.kind == Some(Kind::File) && quick_look.is_none() {
                if !path.as_os_str().is_empty() && path.exists() {
                    NSWorkspace::sharedWorkspace().selectFile_inFileViewerRootedAtPath(
                        Some(&NSString::from_str(&path.to_string_lossy())),
                        &NSString::from_str(""),
                    );
                } else {
                    beep();
                }
                return;
            }
            let is_image = state.kind == Some(Kind::Image);
            let image = if is_image && quick_look.is_none() { image(path, &state.uri, 2048, mtm) } else { None };
            let sound = if is_image || quick_look.is_some() {
                None
            } else if readable_file(path) {
                NSSound::initWithContentsOfFile_byReference(
                    NSSound::alloc(), &NSString::from_str(&path.to_string_lossy()), true,
                )
            } else {
                inline_data(&state.uri, "audio")
                    .and_then(|data| NSSound::initWithData(NSSound::alloc(), &data))
            };
            if image.is_none() && sound.is_none() && quick_look.is_none() {
                beep();
                return;
            }
            self.ivars().close_preview();
            let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
                NSPanel::alloc(mtm),
                rect(0.0, 0.0, if is_image || quick_look.is_some() { 640.0 } else { 340.0 }, if is_image || quick_look.is_some() { 480.0 } else { 110.0 }),
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            );
            // SAFETY: This panel is retained by Preview until it closes.
            unsafe { panel.setReleasedWhenClosed(false); }
            panel.setTitle(&card.title());
            panel.setDelegate(Some(ProtocolObject::from_ref(self)));
            if let Some(sound) = &sound {
                sound.setDelegate(Some(ProtocolObject::from_ref(self)));
            }
            let mut play = None;
            if let Some(view) = &quick_look {
                view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
                panel.setContentView(Some(view));
            } else if let Some(image) = &image {
                let content = panel.contentView().expect("panel content view");
                let view = NSImageView::initWithFrame(NSImageView::alloc(mtm), content.bounds());
                view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
                view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
                view.setImage(Some(image));
                panel.setContentView(Some(&view));
            } else if let Some(content) = panel.contentView() {
                // SAFETY: The target implements toggleMediaSound: and outlives the panel.
                let button = unsafe {
                    NSButton::buttonWithTitle_target_action(
                        &NSString::from_str("Pause"), Some(self), Some(sel!(toggleMediaSound:)), mtm,
                    )
                };
                button.setFrame(rect(120.0, 35.0, 100.0, 32.0));
                button.setAutoresizingMask(
                    NSAutoresizingMaskOptions::ViewMinXMargin | NSAutoresizingMaskOptions::ViewMaxXMargin
                        | NSAutoresizingMaskOptions::ViewMinYMargin | NSAutoresizingMaskOptions::ViewMaxYMargin,
                );
                content.addSubview(&button);
                play = Some(button);
            }
            *self.ivars().preview.borrow_mut() = Some(Preview {
                panel: panel.clone(), quick_look, sound: sound.clone(), play,
            });
            panel.center();
            panel.makeKeyAndOrderFront(None);
            if let Some(sound) = sound {
                sound.play();
            }
        }

        #[unsafe(method(toggleMediaSound:))]
        fn toggle_sound(&self, sender: &NSButton) {
            let state = self.ivars().preview.borrow();
            if let Some(sound) = state.as_ref().and_then(|p| p.sound.as_ref()) {
                if sound.isPlaying() {
                    sound.pause();
                    sender.setTitle(&NSString::from_str("Play"));
                } else {
                    if !sound.resume() { sound.play(); }
                    sender.setTitle(&NSString::from_str("Pause"));
                }
            }
        }
    }
);

fn beep() {
    // SAFETY: NSBeep has no arguments or ownership effects.
    unsafe extern "C" {
        fn NSBeep();
    }
    // SAFETY: NSBeep takes no arguments and is called on the AppKit thread.
    unsafe {
        NSBeep();
    }
}

impl RoamMediaHost {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(HostState::default());
        // SAFETY: NSView's initializer accepts a frame and initializes the superclass.
        unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 0.0, 0.0)] }
    }
}

/// A flipped AppKit view containing attachment cards. All methods run on the main thread.
pub(crate) struct MediaView {
    host: Retained<RoamMediaHost>,
    content: RefCell<Value>,
}

impl MediaView {
    pub(crate) fn new() -> Self {
        let mtm = MainThreadMarker::new().expect("media views require the main thread");
        Self {
            host: RoamMediaHost::new(mtm),
            content: RefCell::new(Value::Null),
        }
    }

    pub(crate) fn view(&self) -> Retained<NSView> {
        self.host.clone().into_super()
    }

    pub(crate) fn configure(&self, content: &Value) {
        if *self.content.borrow() == *content {
            return;
        }
        *self.content.borrow_mut() = content.clone();
        let host = &*self.host;
        // Cards are owned by the view, and their target is a weak AppKit reference.
        // The vector is kept in an interior-mutable slot to allow reconfiguration.
        let old = std::mem::take(&mut *host.ivars().cards.borrow_mut());
        for card in old {
            card.removeFromSuperview();
        }
        // The host's ivars are immutable after initialization, so install cards
        // through a separate mutable collection maintained by the wrapper.
        let mtm = host.mtm();
        let mut cards = Vec::new();
        let mut thumbnails = 0;
        for entry in content.as_array().into_iter().flatten() {
            if !entry.is_object() {
                continue;
            }
            let kind = match string(&entry["type"]) {
                "localImage" | "image" => Kind::Image,
                "localAudio" | "audio" => Kind::Audio,
                "file" => Kind::File,
                _ => continue,
            };
            let key = match kind {
                Kind::Image => "image",
                Kind::Audio => "audio",
                Kind::File => "file",
            };
            let path = absolute_path(&entry["path"]);
            let nested = &entry[key];
            let uri = [
                string(&entry["url"]),
                string(&nested["url"]),
                string(&entry["data"]),
                string(&nested["data"]),
                string(nested),
            ]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or_default();
            let mut uri = uri.to_owned();
            if !uri.starts_with("data:") && kind == Kind::Audio && uri.len() <= INLINE_LIMIT {
                let format = [string(&entry["format"]), string(&nested["format"])]
                    .into_iter()
                    .find(|s| !s.is_empty())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if ["wav", "mp3", "m4a", "aac", "aiff", "aif", "ogg", "flac"]
                    .contains(&format.as_str())
                    && !uri.is_empty()
                {
                    uri = format!("data:audio/{format};base64,{uri}");
                }
            }
            if !uri.starts_with("data:") || uri.len() > INLINE_LIMIT {
                uri.clear();
            }
            let thumbnail = if kind == Kind::Image && thumbnails < 24 {
                thumbnails += 1;
                image(&path, &uri, 480, mtm)
            } else {
                None
            };
            let title = path
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    match kind {
                        Kind::Image => "Image",
                        Kind::Audio => "Audio",
                        Kind::File => "File",
                    }
                    .to_owned()
                });
            let tip = if path.as_os_str().is_empty() {
                title.clone()
            } else {
                path.to_string_lossy().into_owned()
            };
            let card = RoamMediaCard::new(
                mtm,
                CardState {
                    kind: Some(kind),
                    path,
                    uri,
                    thumbnail,
                    ..CardState::default()
                },
            );
            card.setTitle(&NSString::from_str(&title));
            card.setBordered(false);
            card.setToolTip(Some(&NSString::from_str(&tip)));
            // SAFETY: The target implements the selector and outlives its cards.
            unsafe {
                card.setTarget(Some(host));
                card.setAction(Some(sel!(openMediaCard:)));
                let _: () = msg_send![&*card, setAccessibilityLabel: &*NSString::from_str(&title)];
                let _: () = msg_send![&*card, setAccessibilityHelp: &*NSString::from_str(
                    if kind == Kind::File && !quick_look_file(&card.ivars().path) { "Reveal in Finder" } else { "Open preview" }
                )];
            }
            host.addSubview(&card);
            cards.push(card);
        }
        *host.ivars().cards.borrow_mut() = cards;
        host.setNeedsDisplay(true);
    }

    pub(crate) fn height_for_width(&self, width: f64) -> f64 {
        let cards = self.host.ivars().cards.borrow();
        if cards.is_empty() || width <= 0.0 {
            return 0.0;
        }
        let images_only = cards.iter().all(|c| c.ivars().kind == Some(Kind::Image));
        let gap = 8.0;
        let card_width = (if images_only { 100.0_f64 } else { 164.0_f64 }).min(width);
        let columns = (((width + gap) / (card_width + gap)).floor() as usize).clamp(1, 4);
        let mut y = 0.0;
        for (index, row) in cards.chunks(columns).enumerate() {
            if index > 0 {
                y += gap;
            }
            let row_height = if row.iter().any(|c| c.ivars().kind == Some(Kind::Image)) {
                100.0
            } else {
                52.0
            };
            let mut x = width - row.len() as f64 * card_width - (row.len() - 1) as f64 * gap;
            for card in row {
                let height = if card.ivars().kind == Some(Kind::Image) {
                    100.0
                } else {
                    52.0
                };
                card.setFrame(rect(x, y + row_height - height, card_width, height));
                x += card_width + gap;
            }
            y += row_height;
        }
        y
    }
}

#[cfg(test)]
mod tests {
    use super::{Path, quick_look_extension};

    #[test]
    fn quick_look_uses_common_document_and_image_formats() {
        assert!(quick_look_extension(Path::new("/tmp/report.PDF")));
        assert!(quick_look_extension(Path::new("/tmp/photo.heic")));
        assert!(!quick_look_extension(Path::new("/tmp/archive.zip")));
        assert!(!quick_look_extension(Path::new("/tmp/no-extension")));
    }
}
