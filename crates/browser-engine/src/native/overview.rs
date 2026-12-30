//! Searchable native tab overview and bounded, in-memory page previews.
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use cef::*;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{AnyThread, DefinedClass, MainThreadOnly, class, define_class, msg_send, sel};
use objc2_app_kit::{
    NSCollectionView, NSCollectionViewDataSource, NSCollectionViewDelegate, NSCollectionViewItem,
    NSColor, NSControl, NSControlTextEditingDelegate, NSImage, NSImageScaling, NSImageView,
    NSScrollView, NSSearchField, NSSearchFieldDelegate, NSTextField, NSTextFieldDelegate,
    NSTextView, NSView, NSWindow,
};
use objc2_foundation::{
    NSData, NSIndexPath, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSet,
    NSSize, NSString,
};
use serde_json::Value;

use super::{emit, font, mtm, root};

const MAX_PREVIEWS: usize = 16;
const MAX_IMAGE: usize = 400_000;
const MAX_PENDING: usize = 2;
const TIMEOUT: Duration = Duration::from_secs(10);

struct Preview {
    browser: i32,
    url: String,
    image: String,
    captured: Instant,
}

struct Pending {
    id: i32,
    browser: i32,
    started: Instant,
    _registration: Registration,
}

#[derive(Default)]
struct Cache {
    private: Option<bool>,
    previews: VecDeque<Preview>,
    pending: Vec<Pending>,
    next_id: i32,
    revision: usize,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

fn scope(private: bool) {
    CACHE.with_borrow_mut(|cache| {
        if cache.private != Some(private) {
            cache.previews.clear();
            cache.pending.clear();
            cache.private = Some(private);
            cache.revision = cache.revision.wrapping_add(1);
        }
    });
}

fn current_url(browser: &Browser) -> Option<String> {
    Some(CefString::from(&browser.main_frame()?.url()).to_string())
}

fn viewport_clip(metrics: &Value) -> Option<Value> {
    let viewport = &metrics["cssVisualViewport"];
    let (x, y, w, h) = (
        viewport["pageX"].as_f64()?,
        viewport["pageY"].as_f64()?,
        viewport["clientWidth"].as_f64()?,
        viewport["clientHeight"].as_f64()?,
    );
    if ![x, y, w, h].iter().all(|n| n.is_finite())
        || !(1.0..=16384.0).contains(&w)
        || !(1.0..=16384.0).contains(&h)
    {
        return None;
    }
    let scale = 0.35_f64.min(480.0 / w).min(270.0 / h);
    Some(serde_json::json!({"x":x,"y":y,"width":w,"height":h,"scale":scale}))
}

wrap_dev_tools_message_observer! {
    struct CaptureObserver {
        id: i32,
        browser: i32,
        url: String,
        private: bool,
    }
    impl DevToolsMessageObserver {
        fn on_dev_tools_method_result(&self, browser: Option<&mut Browser>, id: i32, success: i32, result: Option<&[u8]>) {
            if id == self.id {
                if !CACHE.with_borrow(|cache| cache.private == Some(self.private)
                    && cache.pending.iter().any(|p| p.id == self.id)) {
                    return;
                }
                let metrics = result.filter(|r| success != 0 && r.len() < 32_768)
                    .and_then(|r| serde_json::from_slice::<Value>(r).ok());
                if let (Some(browser), Some(metrics)) = (browser, metrics) {
                    if current_url(browser).as_deref() != Some(&self.url) { return }
                    let Some(clip) = viewport_clip(&metrics) else { return };
                    let message = serde_json::json!({"id":self.id + 1,"method":"Page.captureScreenshot","params":{
                        "format":"jpeg","quality":55,"fromSurface":true,"captureBeyondViewport":false,
                        "clip":clip
                    }}).to_string();
                    if let Some(host) = browser.host() {
                        host.send_dev_tools_message(Some(message.as_bytes()));
                    }
                }
                return;
            }
            if id != self.id + 1 {
                return;
            }
            let valid = success != 0 && browser.and_then(|b| current_url(b)).as_deref() == Some(&self.url);
            let image = result.filter(|r| valid && r.len() <= MAX_IMAGE)
                .and_then(|r| serde_json::from_slice::<Value>(r).ok())
                .and_then(|v| v["data"].as_str().map(str::to_owned))
                .filter(|s| !s.is_empty() && s.len() <= MAX_IMAGE);
            CACHE.with_borrow_mut(|cache| {
                // A late response from a previous scope must never populate this cache.
                if cache.private != Some(self.private) || !cache.pending.iter().any(|p| p.id == self.id) {
                    return;
                }
                if let Some(image) = image {
                    cache.previews.retain(|p| p.browser != self.browser);
                    cache.previews.push_back(Preview {
                        browser: self.browser, url: self.url.clone(), image, captured: Instant::now(),
                    });
                    while cache.previews.len() > MAX_PREVIEWS {
                        cache.previews.pop_front();
                    }
                    cache.revision = cache.revision.wrapping_add(1);
                }
                // Keep the registration alive until a later UI turn.
                if let Some(p) = cache.pending.iter_mut().find(|p| p.id == self.id) {
                    p.started = Instant::now().checked_sub(TIMEOUT).unwrap_or_else(Instant::now);
                }
            });
        }
    }
}

pub(super) fn capture(browser_id: i32, private: bool) {
    scope(private);
    let Some(browser) = browser_host_get_browser_by_identifier(browser_id) else {
        return;
    };
    let Some(url) = current_url(&browser).filter(|url| !url.is_empty() && url != "about:blank")
    else {
        return;
    };
    let Some(host) = browser.host() else { return };
    let id = CACHE.with_borrow_mut(|cache| {
        cache.pending.retain(|p| p.started.elapsed() < TIMEOUT);
        if cache.previews.iter().any(|p| {
            p.browser == browser_id && p.url == url && p.captured.elapsed() < Duration::from_secs(5)
        }) {
            return None;
        }
        if cache.pending.len() >= MAX_PENDING
            || cache.pending.iter().any(|p| p.browser == browser_id)
        {
            return None;
        }
        // IDs remain monotonic across scopes to reject late responses.
        cache.next_id = if cache.next_id >= 1_000_000_000 {
            1_000_000
        } else {
            cache.next_id.max(1_000_000) + 2
        };
        Some(cache.next_id)
    });
    let Some(id) = id else { return };
    let mut observer = CaptureObserver::new(id, browser_id, url, private);
    let Some(registration) = host.add_dev_tools_message_observer(Some(&mut observer)) else {
        return;
    };
    CACHE.with_borrow_mut(|cache| {
        cache.pending.push(Pending {
            id,
            browser: browser_id,
            started: Instant::now(),
            _registration: registration,
        })
    });
    // Capture only the viewport at reduced scale. This never writes a file or loads a URL.
    let message = serde_json::json!({"id":id,"method":"Page.getLayoutMetrics"}).to_string();
    if host.send_dev_tools_message(Some(message.as_bytes())) == 0 {
        CACHE.with_borrow_mut(|cache| cache.pending.retain(|p| p.id != id));
    }
}

pub(super) fn image(browser_id: i32, private: bool) -> Option<Retained<NSImage>> {
    scope(private);
    let browser = browser_host_get_browser_by_identifier(browser_id)?;
    let url = current_url(&browser)?;
    let encoded = CACHE.with_borrow(|cache| {
        cache
            .previews
            .iter()
            .rev()
            .find(|p| p.browser == browser_id && p.url == url)
            .map(|p| p.image.clone())
    })?;
    // SAFETY: NSData validates the base64 and NSImage decodes the captured JPEG.
    unsafe {
        let data: Allocated<NSData> = msg_send![class!(NSData), alloc];
        let data: Option<Retained<NSData>> = msg_send![data,
            initWithBase64EncodedString: &*NSString::from_str(&encoded), options: 0_usize];
        let data = data?;
        NSImage::initWithData(NSImage::alloc(), &data)
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

pub(super) fn preview_view(image: &NSImage, frame: NSRect) -> Retained<NSImageView> {
    let view = NSImageView::initWithFrame(NSImageView::alloc(mtm()), frame);
    view.setImageScaling(NSImageScaling::ScaleProportionallyDown);
    view.setImage(Some(image));
    view.setWantsLayer(true);
    if let Some(layer) = view.layer() {
        layer.setCornerRadius(8.0);
        layer.setMasksToBounds(true);
    }
    view
}

#[derive(Clone)]
struct Tab {
    key: i64,
    title: String,
    url: String,
    active: bool,
    browser: Option<i32>,
}

struct ControllerState {
    tabs: Vec<Tab>,
    visible: Vec<usize>,
    collection: Retained<NSCollectionView>,
    window: Retained<NSWindow>,
    private: bool,
    revision: Cell<usize>,
}

define_class!(
    // SAFETY: AppKit retains the controller through the overview's thread-local owner.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = RefCell<Option<ControllerState>>]
    struct OverviewController;

    unsafe impl NSObjectProtocol for OverviewController {}

    unsafe impl NSControlTextEditingDelegate for OverviewController {
        #[unsafe(method(controlTextDidChange:))]
        fn changed(&self, notification: &NSNotification) {
            // SAFETY: The notification object is the search field whose delegate is this controller.
            let field: Option<Retained<NSSearchField>> = unsafe { msg_send![notification, object] };
            let query = field.map_or_else(String::new, |f| f.stringValue().to_string().to_lowercase());
            let collection = {
                let mut state = self.ivars().borrow_mut();
                let Some(state) = state.as_mut() else { return };
                state.visible = state.tabs.iter().enumerate().filter(|(_, t)|
                    t.title.to_lowercase().contains(query.trim())
                        || t.url.to_lowercase().contains(query.trim())).map(|(i, _)| i).collect();
                state.collection.clone()
            };
            collection.reloadData();
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        unsafe fn command(&self, _: &NSControl, _: &NSTextView, command: Sel) -> bool {
            if command == sel!(cancelOperation:) {
                self.close();
                true
            } else if command == sel!(insertNewline:) {
                self.select_first();
                true
            } else {
                false
            }
        }
    }
    unsafe impl NSTextFieldDelegate for OverviewController {}
    unsafe impl NSSearchFieldDelegate for OverviewController {}

    unsafe impl NSCollectionViewDataSource for OverviewController {
        #[unsafe(method(collectionView:numberOfItemsInSection:))]
        fn count(&self, _: &NSCollectionView, _: isize) -> isize {
            self.ivars().borrow().as_ref().map_or(0, |s| s.visible.len() as isize)
        }

        #[unsafe(method_id(collectionView:itemForRepresentedObjectAtIndexPath:))]
        fn item(&self, _: &NSCollectionView, path: &NSIndexPath) -> Retained<NSCollectionViewItem> {
            let index = path.indexAtPosition(path.length().saturating_sub(1));
            let (tab, private) = {
                let state = self.ivars().borrow();
                let s = state.as_ref().expect("overview is live");
                (s.visible.get(index).and_then(|i| s.tabs.get(*i)).cloned(), s.private)
            };
            let item = NSCollectionViewItem::new(mtm());
            let card = NSView::initWithFrame(NSView::alloc(mtm()), rect(0.0, 0.0, 220.0, 155.0));
            card.setWantsLayer(true);
            if let Some(layer) = card.layer() {
                layer.setBackgroundColor(Some(&NSColor::controlBackgroundColor().CGColor()));
                layer.setCornerRadius(10.0);
                layer.setMasksToBounds(true);
            }
            if let Some(tab) = tab {
                let picture = tab.browser.and_then(|b| image(b, private));
                if let Some(picture) = picture {
                    card.addSubview(&preview_view(&picture, rect(7.0, 38.0, 206.0, 110.0)));
                } else {
                    let name = NSString::from_str(if tab.browser.is_some() { "globe" } else { "square.grid.2x2" });
                    let symbol = NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, None);
                    if let Some(symbol) = symbol {
                        card.addSubview(&preview_view(&symbol, rect(92.0, 79.0, 36.0, 36.0)));
                    }
                }
                let title = if tab.active { format!("●  {}", tab.title) } else { tab.title };
                let label = NSTextField::labelWithString(&NSString::from_str(&title), mtm());
                label.setFont(Some(&font(13.0, if tab.active { 0.3 } else { 0.0 })));
                label.setFrame(rect(10.0, 9.0, 200.0, 20.0));
                // SAFETY: NSTextField supports tail truncation.
                unsafe { let _: () = msg_send![&*label, setLineBreakMode: 4_isize]; }
                card.addSubview(&label);
            }
            item.setView(&card);
            item
        }

    }
    unsafe impl NSCollectionViewDelegate for OverviewController {
        #[unsafe(method(collectionView:didSelectItemsAtIndexPaths:))]
        fn selected(&self, _: &NSCollectionView, paths: &NSSet<NSIndexPath>) {
            let Some(path) = paths.anyObject() else { return };
            let index = path.indexAtPosition(path.length().saturating_sub(1));
            let key = self.ivars().borrow().as_ref()
                .and_then(|s| s.visible.get(index).and_then(|i| s.tabs.get(*i))).map(|t| t.key);
            if let Some(key) = key {
                self.close();
                emit(96, key as f32, 0.0);
            }
        }
    }

    impl OverviewController {
        #[unsafe(method(overviewTick:))]
        fn tick(&self, _: &NSObject) {
            let revision = CACHE.with_borrow(|c| c.revision);
            let collection = {
                let state = self.ivars().borrow();
                let Some(s) = state.as_ref() else { return };
                if s.revision.replace(revision) == revision { return }
                s.collection.clone()
            };
            collection.reloadData();
        }

        #[unsafe(method(windowWillClose:))]
        fn window_closed(&self, _: &NSNotification) {
            close_state();
        }
    }
);

impl OverviewController {
    fn close(&self) {
        let window = self.ivars().borrow().as_ref().map(|s| s.window.clone());
        if let Some(window) = window {
            window.close();
        }
    }

    fn select_first(&self) {
        let key = self
            .ivars()
            .borrow()
            .as_ref()
            .and_then(|s| s.visible.first().and_then(|i| s.tabs.get(*i)))
            .map(|t| t.key);
        if let Some(key) = key {
            self.close();
            emit(96, key as f32, 0.0);
        }
    }
}

struct Panel {
    controller: Retained<OverviewController>,
    timer: Retained<NSObject>,
}

thread_local! {
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
}

fn close_state() {
    let panel = PANEL.with_borrow_mut(Option::take);
    if let Some(panel) = panel {
        // SAFETY: The timer runs on the main run loop and the window delegate is retained here.
        unsafe {
            let _: () = msg_send![&*panel.timer, invalidate];
            let window = panel
                .controller
                .ivars()
                .borrow()
                .as_ref()
                .map(|s| s.window.clone());
            if let Some(window) = window {
                let _: () = msg_send![&*window, setDelegate: std::ptr::null::<NSObject>()];
            }
        }
        panel.controller.ivars().borrow_mut().take();
    }
}

pub(super) fn show(tabs: &Value, private: bool) {
    scope(private);
    let existing = PANEL.with_borrow(|p| p.as_ref().map(|p| p.controller.clone()));
    if let Some(controller) = existing {
        controller.close();
        return;
    }
    let tabs: Vec<Tab> = tabs
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let browser = t[3].as_i64().and_then(|id| i32::try_from(id).ok());
            let url = browser
                .and_then(browser_host_get_browser_by_identifier)
                .and_then(|b| current_url(&b))
                .unwrap_or_default();
            Some(Tab {
                key: t[0].as_i64()?,
                title: t[1].as_str().unwrap_or("Untitled").to_owned(),
                url,
                active: t[2].as_bool().unwrap_or(false),
                browser,
            })
        })
        .collect();
    if tabs.is_empty() {
        return;
    }
    if let Some(browser) = tabs.iter().find(|t| t.active).and_then(|t| t.browser) {
        capture(browser, private);
    }
    // SAFETY: All controls and the window are created on the AppKit main thread.
    unsafe {
        let window: Allocated<NSWindow> = msg_send![class!(NSWindow), alloc];
        let window: Retained<NSWindow> = msg_send![window, initWithContentRect: rect(0.0, 0.0, 744.0, 510.0),
            styleMask: 1_usize | 2_usize | 8_usize, backing: 2_usize, defer: false];
        let _: () = msg_send![&*window, setReleasedWhenClosed: false];
        let _: () = msg_send![&*window, setContentMinSize: NSSize::new(500.0, 340.0)];
        let _: () = msg_send![&*window, setTitle: &*NSString::from_str("Tab Overview")];
        if let Some(parent) = root().window() {
            let frame = parent.frame();
            window.setFrameOrigin(NSPoint::new(
                frame.origin.x + (frame.size.width - 744.0) / 2.0,
                frame.origin.y + (frame.size.height - 510.0) / 2.0,
            ));
        } else {
            let _: () = msg_send![&*window, center];
        }
        let content = NSView::initWithFrame(NSView::alloc(mtm()), rect(0.0, 0.0, 744.0, 510.0));
        let search = NSSearchField::initWithFrame(
            NSSearchField::alloc(mtm()),
            rect(18.0, 466.0, 708.0, 28.0),
        );
        let _: () = msg_send![&*search, setAutoresizingMask: (1_usize << 1) | (1_usize << 3)];
        let _: () = msg_send![&*search, setPlaceholderString: &*NSString::from_str("Search tabs")];
        let collection = NSCollectionView::initWithFrame(
            NSCollectionView::alloc(mtm()),
            rect(0.0, 0.0, 720.0, 430.0),
        );
        let _: () = msg_send![&*collection, setAutoresizingMask: (1_usize << 1)];
        let layout: Retained<NSObject> = msg_send![class!(NSCollectionViewFlowLayout), new];
        let _: () = msg_send![&*layout, setItemSize: NSSize::new(220.0, 155.0)];
        let _: () = msg_send![&*layout, setMinimumInteritemSpacing: 12.0_f64];
        let _: () = msg_send![&*layout, setMinimumLineSpacing: 12.0_f64];
        let _: () = msg_send![&*collection, setCollectionViewLayout: &*layout];
        collection.setSelectable(true);
        let scroll =
            NSScrollView::initWithFrame(NSScrollView::alloc(mtm()), rect(12.0, 10.0, 720.0, 444.0));
        let _: () = msg_send![&*scroll, setAutoresizingMask: (1_usize << 1) | (1_usize << 4)];
        scroll.setHasVerticalScroller(true);
        scroll.setDocumentView(Some(&collection));
        content.addSubview(&search);
        content.addSubview(&scroll);
        window.setContentView(Some(&content));
        let controller =
            OverviewController::alloc(mtm()).set_ivars(RefCell::new(Some(ControllerState {
                visible: (0..tabs.len()).collect(),
                tabs,
                collection: collection.clone(),
                window: window.clone(),
                private,
                revision: Cell::new(CACHE.with_borrow(|c| c.revision)),
            })));
        let controller: Retained<OverviewController> = msg_send![super(controller), init];
        search.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
        collection.setDataSource(Some(ProtocolObject::from_ref(&*controller)));
        collection.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
        let _: () = msg_send![&*window, setDelegate: &*controller];
        let timer: Retained<NSObject> = msg_send![class!(NSTimer), scheduledTimerWithTimeInterval: 0.5_f64,
            target: &*controller, selector: sel!(overviewTick:), userInfo: std::ptr::null::<NSObject>(), repeats: true];
        PANEL.with_borrow_mut(|p| *p = Some(Panel { controller, timer }));
        collection.reloadData();
        window.makeKeyAndOrderFront(None);
        let _: bool = msg_send![&*window, makeFirstResponder: &*search];
    }
}

impl crate::Engine {
    /// Toggle the native overview for the supplied workspace tabs.
    pub fn tab_overview(&self, tabs: &Value, private: bool) {
        show(tabs, private || crate::private_window());
    }

    /// Request a bounded local thumbnail of a live web pane.
    pub fn capture_tab_preview(&self, pane: usize, private: bool) {
        if let Some(page) = self.page(pane) {
            capture(
                page.browser.identifier(),
                private || crate::private_window(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn clips_are_limited_to_thumbnail_size() {
        let metrics = json!({"cssVisualViewport":{
            "pageX": 12, "pageY": 80, "clientWidth": 1920, "clientHeight": 1080
        }});
        let clip = viewport_clip(&metrics).unwrap();
        let scale = clip["scale"].as_f64().unwrap();
        assert!(1920.0 * scale <= 480.0);
        assert!(1080.0 * scale <= 270.0);
        assert!(
            viewport_clip(&json!({"cssVisualViewport":{
                "pageX": 0, "pageY": 0, "clientWidth": 20000, "clientHeight": 1
            }}))
            .is_none()
        );
        assert!(viewport_clip(&Value::Null).is_none());
    }

    #[test]
    fn privacy_scope_discards_cached_thumbnails() {
        scope(false);
        CACHE.with_borrow_mut(|cache| {
            cache.previews.push_back(Preview {
                browser: 1,
                url: "https://example.test/".into(),
                image: "test".into(),
                captured: Instant::now(),
            })
        });
        scope(true);
        CACHE.with_borrow(|cache| assert!(cache.previews.is_empty()));
        scope(false);
    }
}
