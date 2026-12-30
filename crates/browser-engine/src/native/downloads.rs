use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::ffi::{CString, c_char};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSBackingStoreType, NSBezelStyle, NSBox, NSBoxType, NSButton, NSCellImagePosition, NSColor,
    NSControlSize, NSImage, NSImageScaling, NSImageView, NSModalResponse, NSPopover,
    NSPopoverBehavior, NSProgressIndicator, NSProgressIndicatorStyle, NSSavePanel, NSScrollView,
    NSTextAlignment, NSTextField, NSView, NSViewController, NSWindow, NSWindowStyleMask,
    NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSByteCountFormatter, NSByteCountFormatterCountStyle, NSFileManager, NSNotification,
    NSObject, NSObjectProtocol, NSPoint, NSRect, NSRectEdge, NSSize, NSString, NSURL,
};
use serde_json::Value;

use super::{font, mtm, root};

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(
        NSPoint::new(x, y),
        NSSize::new(width.max(0.0), height.max(0.0)),
    )
}

fn string(value: &str) -> Retained<NSString> {
    NSString::from_str(value)
}

define_class!(
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    struct DownloadFlippedView;
    unsafe impl NSObjectProtocol for DownloadFlippedView {}
    impl DownloadFlippedView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool { true }
    }
);

impl DownloadFlippedView {
    fn new(frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm());
        // SAFETY: NSView's initializer initializes the allocated subclass.
        unsafe { msg_send![this, initWithFrame: frame] }
    }
}

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct DownloadTarget;
    unsafe impl NSObjectProtocol for DownloadTarget {}
    impl DownloadTarget {
        #[unsafe(method(showDownloadManager:))]
        fn show_manager(&self, _sender: &AnyObject) { roam_download_show(true); }

        #[unsafe(method(cancelDownload:))]
        fn cancel(&self, sender: &NSButton) { enqueue(sender.tag() as u64, 1); }

        #[unsafe(method(revealDownload:))]
        fn reveal(&self, sender: &NSButton) { enqueue(sender.tag() as u64, 2); }

        #[unsafe(method(windowDidResize:))]
        fn resized(&self, _notification: &NSNotification) { render_manager(); }

        #[unsafe(method(nextDownloadPrompt))]
        fn next_prompt(&self) { next_prompt(); }
    }
);

impl DownloadTarget {
    fn new() -> Retained<Self> {
        let this = Self::alloc(mtm());
        // SAFETY: NSObject's init initializes the allocated subclass.
        unsafe { msg_send![this, init] }
    }
}

#[repr(C)]
pub struct DownloadResult {
    id: u64,
    path: *const c_char,
}

#[repr(C)]
pub struct DownloadCommand {
    id: u64,
    action: i32,
}

struct View {
    container: Retained<DownloadFlippedView>,
    scroll: Retained<NSScrollView>,
    labels: BTreeMap<u64, Retained<NSTextField>>,
    bars: BTreeMap<u64, Retained<NSProgressIndicator>>,
}

impl View {
    fn new(frame: NSRect) -> Self {
        let container = DownloadFlippedView::new(frame);
        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm()), NSRect::ZERO);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setDrawsBackground(false);
        container.addSubview(&scroll);
        Self {
            container,
            scroll,
            labels: BTreeMap::new(),
            bars: BTreeMap::new(),
        }
    }

    fn render(&mut self, records: &[Value], manager: bool, target: &DownloadTarget) {
        let bounds = self.container.bounds();
        let width = bounds.size.width;
        let height = bounds.size.height;
        if width < 200.0 || height < 100.0 {
            return;
        }
        let origin = self.scroll.contentView().bounds().origin;
        self.labels.clear();
        self.bars.clear();
        // Keep the scroll view while removing the previous heading and footer.
        let children = self.container.subviews();
        for child in children.iter() {
            if !std::ptr::eq(&*child, &*self.scroll as &NSView) {
                child.removeFromSuperview();
            }
        }
        let top = if manager { 8. } else { 50. };
        self.scroll
            .setFrame(rect(0., top, width, height - top - 6.));
        if !manager {
            let title = label(
                &self.container,
                rect(16., 13., width - 132., 24.),
                "Downloads",
                false,
            );
            title.setFont(Some(&font(16., 0.35)));
            let all = button(
                &self.container,
                rect(width - 96., 10., 82., 28.),
                "Show All",
                target,
                sel!(showDownloadManager:),
            );
            all.setBezelStyle(NSBezelStyle::Glass);
            all.setToolTip(Some(&string("Show All Downloads")));
        }
        let width = self.scroll.contentSize().width;
        let doc = DownloadFlippedView::new(NSRect::ZERO);
        let mut y = 0.0;
        for record in records {
            let status = record["status"].as_str().unwrap_or_default();
            if status == "choosing" {
                continue;
            }
            let active = status == "active";
            let complete = status == "complete";
            let id = record["id"].as_u64().unwrap_or_default();
            let name = record["name"].as_str().unwrap_or_default();
            let path = record["path"].as_str().unwrap_or_default();
            let name = if complete && !path.is_empty() {
                path.rsplit('/').next().unwrap_or(name)
            } else {
                name
            };
            let icon = if complete && !path.is_empty() {
                Some(NSWorkspace::sharedWorkspace().iconForFile(&string(path)))
            } else {
                NSImage::imageWithSystemSymbolName_accessibilityDescription(
                    &string(match status {
                        "failed" => "exclamationmark.triangle",
                        "canceled" => "xmark.circle",
                        _ => "doc.badge.arrow.down",
                    }),
                    None,
                )
            };
            if let Some(icon) = icon {
                let view = NSImageView::imageViewWithImage(&icon, mtm());
                view.setFrame(rect(16., y + 13., 34., 34.));
                view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
                if icon.isTemplate() {
                    view.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
                }
                doc.addSubview(&view);
            }
            let right = if active || complete { 52. } else { 16. };
            let text_width = (width - right - 62.).max(0.);
            let name_label = label(
                &doc,
                rect(62., y + 10., text_width, 19.),
                if name.is_empty() { "Download" } else { name },
                false,
            );
            name_label.setFont(Some(&font(13., 0.23)));
            name_label.setToolTip(Some(&string(name)));
            let received = record["received"].as_i64().unwrap_or_default();
            let total = record["total"].as_i64().unwrap_or_default();
            let detail = match status {
                "complete" if received > 0 => file_size(received),
                "complete" => "Completed".to_owned(),
                "failed" => "Failed".to_owned(),
                "canceled" => "Canceled".to_owned(),
                _ => String::new(),
            };
            let detail_label = label(&doc, rect(62., y + 30., text_width, 18.), &detail, true);
            if active {
                let bar = NSProgressIndicator::initWithFrame(
                    NSProgressIndicator::alloc(mtm()),
                    rect(62., y + 50., text_width, 5.),
                );
                bar.setStyle(NSProgressIndicatorStyle::Bar);
                bar.setControlSize(NSControlSize::Small);
                bar.setMinValue(0.);
                bar.setMaxValue(1.);
                doc.addSubview(&bar);
                self.bars.insert(id, bar);
                self.labels.insert(id, detail_label);
                self.progress(id, received, total);
            }
            if active || complete {
                let b = button(
                    &doc,
                    rect(width - 44., y + 15., 30., 30.),
                    if active { "Cancel" } else { "Show" },
                    target,
                    if active {
                        sel!(cancelDownload:)
                    } else {
                        sel!(revealDownload:)
                    },
                );
                b.setTag(id as isize);
                let action = if active {
                    "Cancel download"
                } else {
                    "Show in Finder"
                };
                let symbol = if active {
                    "xmark.circle.fill"
                } else {
                    "magnifyingglass"
                };
                if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                    &string(symbol),
                    Some(&string(action)),
                ) {
                    b.setBordered(false);
                    b.setImage(Some(&image));
                    b.setImagePosition(NSCellImagePosition::ImageOnly);
                    b.setControlSize(NSControlSize::Regular);
                    b.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
                }
                b.setToolTip(Some(&string(action)));
            }
            y += if active { 68. } else { 60. };
            let line =
                NSBox::initWithFrame(NSBox::alloc(mtm()), rect(62., y - 1., width - 78., 1.));
            line.setBoxType(NSBoxType::Separator);
            doc.addSubview(&line);
        }
        if y == 0. {
            let mid = self.scroll.contentSize().height / 2.;
            if let Some(icon) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &string("arrow.down.circle"),
                None,
            ) {
                let view = NSImageView::imageViewWithImage(&icon, mtm());
                view.setFrame(rect(width / 2. - 19., mid - 38., 38., 38.));
                view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
                view.setContentTintColor(Some(&NSColor::tertiaryLabelColor()));
                doc.addSubview(&view);
            }
            let empty = label(
                &doc,
                rect(12., mid + 9., width - 24., 22.),
                "No Downloads",
                true,
            );
            empty.setFont(Some(&font(14., 0.23)));
            empty.setAlignment(NSTextAlignment::Center);
        }
        doc.setFrame(rect(
            0.0,
            0.0,
            width,
            y.max(self.scroll.contentSize().height),
        ));
        self.scroll.setDocumentView(Some(&doc));
        self.scroll.contentView().scrollToPoint(origin);
        self.scroll
            .reflectScrolledClipView(&self.scroll.contentView());
    }

    fn progress(&self, id: u64, received: i64, total: i64) {
        let (Some(label), Some(bar)) = (self.labels.get(&id), self.bars.get(&id)) else {
            return;
        };
        if total > 0 {
            if bar.isIndeterminate() {
                // SAFETY: AppKit allows a nil sender on the main thread.
                unsafe { bar.stopAnimation(None) };
                bar.setIndeterminate(false);
            }
            let fraction = (received as f64 / total as f64).clamp(0., 1.);
            bar.setDoubleValue(fraction);
            label.setStringValue(&string(&format!(
                "{} of {} · {:.0}%",
                file_size(received),
                file_size(total),
                fraction * 100.
            )));
        } else {
            bar.setIndeterminate(true);
            // SAFETY: AppKit allows a nil sender on the main thread.
            unsafe { bar.startAnimation(None) };
            label.setStringValue(&string(&format!("{} received", file_size(received))));
        }
    }
}

fn file_size(bytes: i64) -> String {
    NSByteCountFormatter::stringFromByteCount_countStyle(
        bytes.max(0),
        NSByteCountFormatterCountStyle::File,
    )
    .to_string()
}

fn label(parent: &NSView, frame: NSRect, text: &str, secondary: bool) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&string(text), mtm());
    label.setFrame(frame);
    // SAFETY: NSLineBreakByTruncatingMiddle has the NSInteger value 5.
    unsafe {
        let _: () = msg_send![&*label, setLineBreakMode: 5isize];
    }
    if secondary {
        label.setFont(Some(&font(11.0, 0.0)));
        label.setTextColor(Some(&NSColor::secondaryLabelColor()));
    }
    parent.addSubview(&label);
    label
}

fn button(
    parent: &NSView,
    frame: NSRect,
    title: &str,
    target: &DownloadTarget,
    action: objc2::runtime::Sel,
) -> Retained<NSButton> {
    let button = NSButton::initWithFrame(NSButton::alloc(mtm()), frame);
    button.setTitle(&string(title));
    button.setBezelStyle(NSBezelStyle::Push);
    button.setControlSize(NSControlSize::Small);
    // SAFETY: target is retained by UI for the lifetime of the button and implements action.
    unsafe {
        let _: () = msg_send![&*button, setTarget: target];
        let _: () = msg_send![&*button, setAction: action];
    }
    parent.addSubview(&button);
    button
}

#[derive(Default)]
struct Ui {
    target: Option<Retained<DownloadTarget>>,
    popover: Option<Retained<NSPopover>>,
    window: Option<Retained<NSWindow>>,
    popover_view: Option<View>,
    manager_view: Option<View>,
    records: Vec<Value>,
    needs_snapshot: bool,
    prompts: VecDeque<(u64, String)>,
    results: VecDeque<(u64, String)>,
    commands: VecDeque<DownloadCommand>,
    result_path: Option<CString>,
    prompt_open: bool,
}

thread_local! {
    static UI: RefCell<Ui> = RefCell::new(Ui::default());
}

fn target() -> Retained<DownloadTarget> {
    UI.with(|ui| {
        ui.borrow_mut()
            .target
            .get_or_insert_with(DownloadTarget::new)
            .clone()
    })
}

fn enqueue(id: u64, action: i32) {
    UI.with(|ui| {
        ui.borrow_mut()
            .commands
            .push_back(DownloadCommand { id, action })
    });
}

fn bytes<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if ptr.is_null() || len == 0 {
        return &[];
    }
    // SAFETY: FFI callers provide a readable buffer for the duration of the call.
    unsafe { std::slice::from_raw_parts(ptr, len) }
}

fn next_prompt() {
    let request = UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        if ui.prompt_open {
            return None;
        }
        ui.prompts.pop_front()
    });
    let Some((id, name)) = request else { return };
    let Some(window) = root().window() else {
        UI.with(|ui| ui.borrow_mut().results.push_back((id, String::new())));
        next_prompt();
        return;
    };
    let panel = NSSavePanel::savePanel(mtm());
    panel.setTitle(Some(&string("Save Download")));
    let name = name.rsplit('/').next().unwrap_or_default();
    panel.setNameFieldStringValue(&string(if name.is_empty() || name == "." || name == ".." {
        "Download"
    } else {
        name
    }));
    // NSDownloadsDirectory and NSUserDomainMask.
    let dirs = NSFileManager::defaultManager().URLsForDirectory_inDomains(
        objc2_foundation::NSSearchPathDirectory(15),
        objc2_foundation::NSSearchPathDomainMask(1),
    );
    panel.setDirectoryURL(dirs.firstObject().as_deref());
    UI.with(|ui| ui.borrow_mut().prompt_open = true);
    let callback_panel = panel.clone();
    let completion = RcBlock::new(move |response: NSModalResponse| {
        let path = if response == 1 {
            callback_panel
                .URL()
                .and_then(|url| url.path())
                .map(|p| p.to_string())
                .unwrap_or_default()
        } else {
            String::new()
        };
        UI.with(|ui| {
            let mut ui = ui.borrow_mut();
            ui.results.push_back((id, path));
            ui.prompt_open = false;
        });
        let target = target();
        // SAFETY: target implements nextDownloadPrompt and the run loop retains it.
        unsafe {
            let _: () = msg_send![&*target, performSelector: sel!(nextDownloadPrompt),
                withObject: Option::<&AnyObject>::None, afterDelay: 0.0f64];
        }
    });
    panel.beginSheetModalForWindow_completionHandler(&window, &completion);
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_download_prompt(id: u64, ptr: *const u8, len: usize) {
    let name = String::from_utf8_lossy(bytes(ptr, len)).into_owned();
    UI.with(|ui| ui.borrow_mut().prompts.push_back((id, name)));
    next_prompt();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_download_result(result: *mut DownloadResult) -> bool {
    if result.is_null() {
        return false;
    }
    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        let Some((id, path)) = ui.results.pop_front() else {
            return false;
        };
        ui.result_path = CString::new(path.replace('\0', "")).ok();
        // SAFETY: caller provides a writable result; the CString lives until the next result.
        unsafe {
            *result = DownloadResult {
                id,
                path: ui.result_path.as_ref().map_or(c"".as_ptr(), |p| p.as_ptr()),
            };
        }
        true
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_download_command(command: *mut DownloadCommand) -> bool {
    if command.is_null() {
        return false;
    }
    UI.with(|ui| {
        let Some(entry) = ui.borrow_mut().commands.pop_front() else {
            return false;
        };
        // SAFETY: caller provides a writable command.
        unsafe {
            *command = entry;
        }
        true
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_download_reveal(ptr: *const u8, len: usize) {
    let path = String::from_utf8_lossy(bytes(ptr, len));
    if path.is_empty() {
        return;
    }
    let url = NSURL::fileURLWithPath(&string(&path));
    let urls = NSArray::arrayWithObject(&*url);
    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&urls);
}

fn render_visible() {
    let target = target();
    // AppKit may synchronously notify the window delegate during layout.
    UI.with(|ui| {
        let Ok(mut ui) = ui.try_borrow_mut() else {
            return;
        };
        let records = ui.records.clone();
        let popover_visible = ui.popover.as_ref().is_some_and(|p| p.isShown());
        let manager_visible = ui.window.as_ref().is_some_and(|w| w.isVisible());
        if popover_visible && let Some(view) = &mut ui.popover_view {
            view.render(&records, false, &target);
        }
        if manager_visible && let Some(view) = &mut ui.manager_view {
            view.render(&records, true, &target);
        }
    });
}

fn render_manager() {
    let target = target();
    UI.with(|ui| {
        let Ok(mut ui) = ui.try_borrow_mut() else {
            return;
        };
        let records = ui.records.clone();
        if let Some(view) = &mut ui.manager_view {
            view.render(&records, true, &target);
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_download_sync(ptr: *const u8, len: usize) {
    let Ok(records) = serde_json::from_slice::<Vec<Value>>(bytes(ptr, len)) else {
        return;
    };
    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        ui.records = records;
        ui.needs_snapshot = false;
    });
    render_visible();
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_download_progress(ptr: *const u8, len: usize) {
    let Ok(progress) = serde_json::from_slice::<Vec<Value>>(bytes(ptr, len)) else {
        return;
    };
    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        for p in progress {
            let id = p["id"].as_u64().unwrap_or_default();
            let received = p["received"].as_i64().unwrap_or_default();
            let total = p["total"].as_i64().unwrap_or_default();
            if let Some(record) = ui
                .records
                .iter_mut()
                .find(|r| r["id"].as_u64() == Some(id) && r["status"] == "active")
            {
                record["received"] = received.into();
                record["total"] = total.into();
            }
            if let Some(view) = &ui.popover_view {
                view.progress(id, received, total);
            }
            if let Some(view) = &ui.manager_view {
                view.progress(id, received, total);
            }
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_download_view_state() -> i32 {
    UI.with(|ui| {
        let ui = ui.borrow();
        let visible = ui.popover.as_ref().is_some_and(|p| p.isShown())
            || ui.window.as_ref().is_some_and(|w| w.isVisible());
        i32::from(visible) | if ui.needs_snapshot { 2 } else { 0 }
    })
}

pub(super) fn window() -> Option<Retained<NSWindow>> {
    UI.with(|ui| ui.borrow().window.clone())
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_download_show(manager: bool) {
    let target = target();
    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        ui.needs_snapshot = true;
        if !ui.popover.as_ref().is_some_and(|p| p.isShown())
            && !ui.window.as_ref().is_some_and(|w| w.isVisible())
        {
            ui.records.clear();
        }
    });
    if manager {
        let popover = UI.with(|ui| ui.borrow().popover.clone());
        if let Some(popover) = popover {
            popover.close();
        }
        let existing = UI.with(|ui| ui.borrow().window.clone());
        let window = existing.unwrap_or_else(|| {
            // SAFETY: AppKit is initialized on the main thread and the window owns its content view.
            let window = unsafe {
                NSWindow::initWithContentRect_styleMask_backing_defer(
                    NSWindow::alloc(mtm()),
                    rect(0.0, 0.0, 620.0, 480.0),
                    NSWindowStyleMask::Titled
                        | NSWindowStyleMask::Closable
                        | NSWindowStyleMask::Resizable
                        | NSWindowStyleMask::Miniaturizable,
                    NSBackingStoreType::Buffered,
                    false,
                )
            };
            window.setTitle(&string("Downloads"));
            // SAFETY: The retained Rust window must not release itself on close.
            unsafe {
                window.setReleasedWhenClosed(false);
            }
            window.setMinSize(NSSize::new(360.0, 240.0));
            let view = View::new(rect(0.0, 0.0, 620.0, 480.0));
            // SAFETY: NSView autoresizing uses the standard width and height flags.
            unsafe {
                let _: () = msg_send![&*view.container, setAutoresizingMask: 18usize];
            }
            window.setContentView(Some(&view.container));
            // SAFETY: The target implements windowDidResize: and is retained in UI.
            unsafe {
                let _: () = msg_send![&*window, setDelegate: &*target];
            }
            window.center();
            UI.with(|ui| {
                let mut ui = ui.borrow_mut();
                ui.manager_view = Some(view);
                ui.window = Some(window.clone());
            });
            window
        });
        render_manager();
        // SAFETY: NSWindow implements NSAppearanceCustomization.
        unsafe {
            if let Some(root_window) = root().window() {
                let appearance: Option<Retained<AnyObject>> = msg_send![&*root_window, appearance];
                let _: () = msg_send![&*window, setAppearance: appearance.as_deref()];
            }
        }
        window.makeKeyAndOrderFront(None);
        return;
    }
    let anchor = root();
    let Some(window) = anchor.window() else {
        return;
    };
    let existing = UI.with(|ui| ui.borrow().popover.clone());
    if existing.as_ref().is_some_and(|p| p.isShown()) {
        render_visible();
        return;
    }
    let popover = existing.unwrap_or_else(|| {
        let popover = NSPopover::new(mtm());
        popover.setBehavior(NSPopoverBehavior::Transient);
        let controller = NSViewController::new(mtm());
        let view = View::new(rect(0.0, 0.0, 370.0, 340.0));
        controller.setView(&view.container);
        popover.setContentViewController(Some(&controller));
        popover.setContentSize(NSSize::new(370.0, 340.0));
        UI.with(|ui| {
            let mut ui = ui.borrow_mut();
            ui.popover_view = Some(view);
            ui.popover = Some(popover.clone());
        });
        popover
    });
    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        let records = ui.records.clone();
        if let Some(view) = &mut ui.popover_view {
            view.render(&records, false, &target);
        }
    });
    // SAFETY: NSWindow implements NSAppearanceCustomization.
    unsafe {
        let appearance: Option<Retained<AnyObject>> = msg_send![&*window, appearance];
        let _: () = msg_send![&*popover, setAppearance: appearance.as_deref()];
    }
    if let Some(button) = super::toolbar::tool_button(61)
        .filter(|b| !b.isHiddenOrHasHiddenAncestor() && b.window().is_some())
    {
        popover.showRelativeToRect_ofView_preferredEdge(
            button.bounds(),
            &button,
            if button.isFlipped() {
                NSRectEdge::MaxY
            } else {
                NSRectEdge::MinY
            },
        );
        return;
    }
    let bounds = anchor.bounds();
    let position = rect(
        bounds.origin.x + bounds.size.width - 184.0,
        if anchor.isFlipped() {
            bounds.origin.y
        } else {
            bounds.origin.y + bounds.size.height - 24.0
        },
        24.0,
        24.0,
    );
    popover.showRelativeToRect_ofView_preferredEdge(
        position,
        &anchor,
        if anchor.isFlipped() {
            NSRectEdge::MaxY
        } else {
            NSRectEdge::MinY
        },
    );
}

impl crate::Engine {
    /// Check both download surfaces without starting a transfer or touching user files.
    pub fn check_download_views(&self) {
        let records = [
            serde_json::json!({"status":"active","id":1,"name":"example.zip","received":50,"total":0}),
            serde_json::json!({"status":"complete","id":2,"name":"example.pdf","received":100}),
            serde_json::json!({"status":"failed","id":3,"name":"example.txt"}),
        ];
        let target = target();
        for manager in [false, true] {
            let mut view = View::new(rect(0., 0., 360., 240.));
            view.render(&records, manager, &target);
            assert!(view.bars[&1].isIndeterminate());
            view.progress(1, 50, 100);
            assert!(!view.bars[&1].isIndeterminate());
            assert!((view.bars[&1].doubleValue() - 0.5).abs() < f64::EPSILON);
            assert!(view.labels[&1].stringValue().to_string().contains("50%"));
            view.render(&[], manager, &target);
            assert!(view.bars.is_empty() && view.labels.is_empty());
        }
    }
}
