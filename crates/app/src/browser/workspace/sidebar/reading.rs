//! The Reading List lives in the active profile. Private processes use an
//! in-memory database and never open the profile's list.

use super::*;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, sel};
use objc2_app_kit::{
    NSBackingStoreType, NSButton, NSButtonType, NSColor, NSFont, NSLineBreakMode, NSScrollView,
    NSTextAlignment, NSTextField, NSView, NSWindow, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::cell::{Cell, RefCell};

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS reading_list (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        url TEXT NOT NULL UNIQUE,
        title TEXT NOT NULL,
        is_read INTEGER NOT NULL DEFAULT 0 CHECK(is_read IN (0, 1))
    );";

struct List {
    db: Option<Connection>,
    cache: RefCell<Cache>,
}

#[derive(Default)]
struct Cache {
    version: Option<i64>,
    items: Option<Vec<Item>>,
    unread: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
struct Item {
    id: i64,
    url: String,
    title: String,
    read: bool,
}

impl List {
    fn open() -> Self {
        let db = if browser_engine::private_window() || cfg!(test) {
            Connection::open_in_memory().ok()
        } else {
            browser_engine::data_dir().and_then(|dir| {
                std::fs::create_dir_all(&dir).ok()?;
                Connection::open(dir.join("reading-list.sqlite3")).ok()
            })
        };
        Self::from_db(db)
    }

    fn from_db(db: Option<Connection>) -> Self {
        let db = db.filter(|db| {
            let _ = db.busy_timeout(std::time::Duration::from_millis(250));
            db.execute_batch(SCHEMA).is_ok()
        });
        Self {
            db,
            cache: RefCell::default(),
        }
    }

    fn db(&self) -> rusqlite::Result<&Connection> {
        self.db.as_ref().ok_or(rusqlite::Error::InvalidQuery)
    }

    fn refresh_cache(&self) -> rusqlite::Result<()> {
        let version = self
            .db()?
            .query_row("PRAGMA data_version", [], |row| row.get(0))?;
        let mut cache = self.cache.borrow_mut();
        if cache.version != Some(version) {
            *cache = Cache {
                version: Some(version),
                ..Cache::default()
            };
        }
        Ok(())
    }

    fn invalidate(&self) {
        *self.cache.borrow_mut() = Cache::default();
    }

    fn add(&self, url: &str, title: &str) -> rusqlite::Result<()> {
        // Adding an existing page refreshes its title and preserves its read state.
        self.db()?.execute(
            "INSERT INTO reading_list(url,title) VALUES (?1,?2)
             ON CONFLICT(url) DO UPDATE SET title=excluded.title",
            params![url, title],
        )?;
        self.invalidate();
        Ok(())
    }

    fn items(&self, unread: bool) -> rusqlite::Result<Vec<Item>> {
        self.refresh_cache()?;
        if self.cache.borrow().items.is_none() {
            let mut query = self
                .db()?
                .prepare("SELECT id,url,title,is_read FROM reading_list ORDER BY id DESC")?;
            let rows = query.query_map([], |row| {
                Ok(Item {
                    id: row.get(0)?,
                    url: row.get(1)?,
                    title: row.get(2)?,
                    read: row.get(3)?,
                })
            })?;
            let items = rows.collect::<rusqlite::Result<Vec<_>>>()?;
            self.cache.borrow_mut().items = Some(items);
        }
        Ok(self
            .cache
            .borrow()
            .items
            .as_ref()
            .unwrap()
            .iter()
            .filter(|item| !unread || !item.read)
            .cloned()
            .collect())
    }

    fn item(&self, id: i64) -> rusqlite::Result<Option<Item>> {
        self.db()?
            .query_row(
                "SELECT id,url,title,is_read FROM reading_list WHERE id=?",
                [id],
                |row| {
                    Ok(Item {
                        id: row.get(0)?,
                        url: row.get(1)?,
                        title: row.get(2)?,
                        read: row.get(3)?,
                    })
                },
            )
            .optional()
    }

    fn set_read(&self, id: i64, read: bool) -> rusqlite::Result<()> {
        self.db()?.execute(
            "UPDATE reading_list SET is_read=? WHERE id=?",
            params![read, id],
        )?;
        self.invalidate();
        Ok(())
    }

    fn remove(&self, id: i64) -> rusqlite::Result<()> {
        self.db()?
            .execute("DELETE FROM reading_list WHERE id=?", [id])?;
        self.invalidate();
        Ok(())
    }

    fn unread_count(&self) -> rusqlite::Result<usize> {
        self.refresh_cache()?;
        if let Some(count) = self.cache.borrow().unread {
            return Ok(count);
        }
        let count: i64 = self.db()?.query_row(
            "SELECT count(*) FROM reading_list WHERE is_read=0",
            [],
            |row| row.get(0),
        )?;
        let count = usize::try_from(count).unwrap_or_default();
        self.cache.borrow_mut().unread = Some(count);
        Ok(count)
    }
}

// Limit saved pages to ordinary web URLs without embedded credentials.
fn web_url(raw: &str) -> Option<String> {
    if raw.len() > 8192 || raw.chars().any(char::is_control) {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.into())
}

#[derive(Clone, Copy)]
enum Event {
    Open(i64),
    Toggle(i64),
    Remove(i64),
    Filter(bool),
    Resize,
}

thread_local! {
    static LIST: RefCell<List> = RefCell::new(List::open());
    static EXPANDED: Cell<bool> = const { Cell::new(false) };
    static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
    static TARGET: Retained<Target> = Target::new();
}

pub(super) fn unread_count() -> usize {
    LIST.with(|list| list.borrow().unread_count().unwrap_or(0))
}

/// A snapshot for the native sidebar. The list window uses the same records.
pub(super) fn items() -> Vec<(i64, String, bool)> {
    LIST.with(|list| {
        list.borrow()
            .items(false)
            .unwrap_or_default()
            .into_iter()
            .map(|item| {
                let title = if item.title.is_empty() {
                    item.url
                } else {
                    item.title
                };
                (item.id, title, item.read)
            })
            .collect()
    })
}

pub(super) fn is_read(id: i64) -> Option<bool> {
    LIST.with(|list| list.borrow().item(id).ok().flatten().map(|item| item.read))
}

pub(super) fn expanded() -> bool {
    EXPANDED.with(Cell::get)
}

pub(super) fn toggle_expanded() {
    EXPANDED.with(|expanded| expanded.set(!expanded.get()));
}

fn enqueue(event: Event) {
    EVENTS.with(|events| events.borrow_mut().push(event));
}

define_class!(
    // SAFETY: NSObject has no additional subclassing requirements. This target
    // and all its controls are owned and used on the AppKit main thread.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct Target;

    unsafe impl NSObjectProtocol for Target {}

    impl Target {
        #[unsafe(method(openReading:))]
        fn open(&self, sender: &NSButton) { enqueue(Event::Open(sender.tag() as i64)); }

        #[unsafe(method(toggleReading:))]
        fn toggle(&self, sender: &NSButton) { enqueue(Event::Toggle(sender.tag() as i64)); }

        #[unsafe(method(removeReading:))]
        fn remove(&self, sender: &NSButton) { enqueue(Event::Remove(sender.tag() as i64)); }

        #[unsafe(method(filterReading:))]
        fn filter(&self, sender: &NSButton) { enqueue(Event::Filter(sender.tag() != 0)); }
    }

    // SAFETY: The optional delegate callback uses AppKit's notification signature.
    unsafe impl NSWindowDelegate for Target {
        #[unsafe(method(windowDidResize:))]
        fn resized(&self, _: &NSNotification) { enqueue(Event::Resize); }
    }
);

impl Target {
    fn new() -> Retained<Self> {
        let mtm = MainThreadMarker::new().expect("Reading List UI requires the main thread");
        let alloc = Self::alloc(mtm);
        // SAFETY: NSObject initializes the allocated subclass.
        unsafe { msg_send![alloc, init] }
    }
}

define_class!(
    // SAFETY: NSView supports subclassing and the view is used on the main thread.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    struct FlippedView;
    unsafe impl NSObjectProtocol for FlippedView {}
    impl FlippedView {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool { true }
    }
);

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w.max(0.), h.max(0.)))
}

fn string(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

fn flipped(frame: NSRect) -> Retained<FlippedView> {
    let mtm = MainThreadMarker::new().expect("Reading List UI requires the main thread");
    let alloc = FlippedView::alloc(mtm);
    // SAFETY: NSView initializes the allocated subclass with the given frame.
    unsafe { msg_send![alloc, initWithFrame: frame] }
}

fn label(parent: &NSView, frame: NSRect, title: &str, size: f64, secondary: bool) {
    let mtm = MainThreadMarker::new().expect("Reading List UI requires the main thread");
    let field = NSTextField::labelWithString(&string(title), mtm);
    field.setFrame(frame);
    field.setFont(Some(&NSFont::systemFontOfSize(size)));
    field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    if secondary {
        field.setTextColor(Some(&NSColor::secondaryLabelColor()));
    }
    field.setToolTip(Some(&string(title)));
    parent.addSubview(&field);
}

fn button(
    parent: &NSView,
    frame: NSRect,
    title: &str,
    tag: i64,
    action: objc2::runtime::Sel,
    plain: bool,
) -> Retained<NSButton> {
    let mtm = MainThreadMarker::new().expect("Reading List UI requires the main thread");
    let button = NSButton::initWithFrame(NSButton::alloc(mtm), frame);
    button.setTitle(&string(title));
    button.setTag(tag as isize);
    if plain {
        button.setBordered(false);
        button.setAlignment(NSTextAlignment::Left);
        button.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    }
    TARGET.with(|target| {
        // SAFETY: The retained target outlives the controls and implements each selector.
        unsafe {
            button.setTarget(Some(&**target));
            button.setAction(Some(action));
        }
    });
    parent.addSubview(&button);
    button
}

struct Panel {
    window: Retained<NSWindow>,
    root: Retained<FlippedView>,
    unread: bool,
}

impl Panel {
    fn new() -> Self {
        let mtm = MainThreadMarker::new().expect("Reading List UI requires the main thread");
        // SAFETY: The retained window owns its content view and remains alive after closing.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect(0., 0., 600., 480.),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Resizable
                    | NSWindowStyleMask::Miniaturizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setTitle(&string("Reading List"));
        window.setMinSize(NSSize::new(440., 260.));
        // SAFETY: Rust retains the window and the thread-local target owns the delegate.
        unsafe {
            window.setReleasedWhenClosed(false);
        }
        let root = flipped(rect(0., 0., 600., 480.));
        // SAFETY: NSView's width and height autoresizing flags are 2 and 16.
        unsafe {
            let _: () = msg_send![&*root, setAutoresizingMask: 18usize];
            TARGET.with(|target| {
                window.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&**target)))
            });
        }
        window.setContentView(Some(&root));
        window.center();
        Self {
            window,
            root,
            unread: false,
        }
    }

    fn render(&self, items: &[Item], unread_count: usize, available: bool) {
        let size = self.root.bounds().size;
        let width = size.width;
        let height = size.height;
        if width < 1. || height < 1. {
            return;
        }
        let children = self.root.subviews();
        let scroll_origin = children.iter().find_map(|child| {
            child
                .downcast_ref::<NSScrollView>()
                .map(|scroll| scroll.contentView().bounds().origin)
        });
        for child in children.iter() {
            child.removeFromSuperview();
        }
        label(
            &self.root,
            rect(20., 16., width - 190., 26.),
            "Reading List",
            20.,
            false,
        );
        label(
            &self.root,
            rect(20., 44., width - 190., 18.),
            &format!("{unread_count} unread"),
            12.,
            true,
        );
        let all = button(
            &self.root,
            rect(width - 158., 19., 62., 26.),
            "All",
            0,
            sel!(filterReading:),
            false,
        );
        let unread = button(
            &self.root,
            rect(width - 94., 19., 76., 26.),
            "Unread",
            1,
            sel!(filterReading:),
            false,
        );
        for (control, selected) in [(&all, !self.unread), (&unread, self.unread)] {
            control.setButtonType(NSButtonType::PushOnPushOff);
            control.setState(if selected { 1 } else { 0 });
        }
        if !available || items.is_empty() {
            let message = if !available {
                "Reading List is unavailable."
            } else if self.unread {
                "No unread pages."
            } else {
                "Add a web page to keep it here."
            };
            label(
                &self.root,
                rect(20., 86., width - 40., 24.),
                message,
                14.,
                true,
            );
            return;
        }
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(
                MainThreadMarker::new().expect("Reading List UI requires the main thread"),
            ),
            rect(0., 72., width, height - 72.),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setDrawsBackground(false);
        self.root.addSubview(&scroll);
        let content_width = scroll.contentSize().width;
        let doc = flipped(rect(0., 0., content_width, items.len() as f64 * 70. + 8.));
        for (index, item) in items.iter().enumerate() {
            let y = index as f64 * 70. + 4.;
            let text_width = (content_width - 174.).max(60.);
            let title = if item.title.is_empty() {
                &item.url
            } else {
                &item.title
            };
            let open = button(
                &doc,
                rect(16., y + 6., text_width, 24.),
                title,
                item.id,
                sel!(openReading:),
                true,
            );
            let font = if item.read {
                NSFont::systemFontOfSize(14.)
            } else {
                NSFont::boldSystemFontOfSize(14.)
            };
            open.setFont(Some(&font));
            open.setToolTip(Some(&string(&item.url)));
            label(
                &doc,
                rect(20., y + 31., text_width - 4., 19.),
                &item.url,
                12.,
                true,
            );
            button(
                &doc,
                rect(content_width - 144., y + 12., 96., 27.),
                if item.read {
                    "Mark Unread"
                } else {
                    "Mark Read"
                },
                item.id,
                sel!(toggleReading:),
                false,
            );
            let remove = button(
                &doc,
                rect(content_width - 42., y + 12., 28., 27.),
                "×",
                item.id,
                sel!(removeReading:),
                false,
            );
            remove.setToolTip(Some(&string("Remove from Reading List")));
        }
        scroll.setDocumentView(Some(&doc));
        if let Some(origin) = scroll_origin {
            let clip = scroll.contentView();
            clip.scrollToPoint(origin);
            scroll.reflectScrolledClipView(&clip);
        }
    }
}

fn render() {
    PANEL.with(|panel| {
        let panel = panel.borrow();
        let Some(panel) = panel.as_ref() else { return };
        LIST.with(|list| {
            let list = list.borrow();
            let items = list.items(panel.unread);
            panel.render(
                items.as_deref().unwrap_or_default(),
                list.unread_count().unwrap_or(0),
                items.is_ok(),
            );
        });
    });
}

impl Window {
    pub(in crate::browser) fn show_reading_list(&mut self, _: &mut Tx) {
        let window = PANEL.with(|panel| {
            let mut panel = panel.borrow_mut();
            panel.get_or_insert_with(Panel::new).window.clone()
        });
        render();
        window.makeKeyAndOrderFront(None);
    }

    pub(in crate::browser) fn add_reading_list(&mut self, tx: &mut Tx) {
        if self.focused_kind() != PaneKind::Browser {
            return;
        }
        let Some(url) = web_url(&self.nav.url) else {
            self.engine.address_error("Open a web page first");
            return;
        };
        let title: String = self
            .nav
            .title
            .chars()
            .filter(|c| !c.is_control())
            .take(1024)
            .collect();
        if LIST.with(|list| list.borrow().add(&url, &title)).is_err() {
            self.engine.address_error("Could not save to Reading List");
            return;
        }
        PANEL.with(|panel| {
            if let Some(panel) = panel.borrow_mut().as_mut() {
                panel.unread = false;
            }
        });
        self.show_reading_list(tx);
    }

    pub(in crate::browser) fn open_reading_item(&mut self, id: i64, tx: &mut Tx) {
        let item = LIST.with(|list| {
            let list = list.borrow();
            let item = list.item(id)?;
            if let Some(item) = &item
                && web_url(&item.url).is_some()
            {
                list.set_read(id, true)?;
            }
            Ok::<_, rusqlite::Error>(item)
        });
        match item {
            Ok(Some(item)) => {
                if let Some(url) = web_url(&item.url) {
                    PANEL.with(|panel| {
                        if let Some(panel) = panel.borrow().as_ref() {
                            panel.window.orderOut(None);
                        }
                    });
                    self.create_tab(&url, None, String::new(), tx);
                }
            }
            Err(_) => self.engine.address_error("Could not update Reading List"),
            Ok(None) => {}
        }
    }

    pub(super) fn toggle_reading_item(&mut self, id: i64) {
        let result = LIST.with(|list| {
            let list = list.borrow();
            if let Some(item) = list.item(id)? {
                list.set_read(id, !item.read)?;
            }
            Ok::<_, rusqlite::Error>(())
        });
        if result.is_err() {
            self.engine.address_error("Could not update Reading List");
        }
        render();
    }

    pub(super) fn remove_reading_item(&mut self, id: i64) {
        if LIST.with(|list| list.borrow().remove(id)).is_err() {
            self.engine
                .address_error("Could not remove from Reading List");
        }
        render();
    }

    pub(in crate::browser) fn poll_reading_list(&mut self, tx: &mut Tx) -> bool {
        let events = EVENTS.with(|events| std::mem::take(&mut *events.borrow_mut()));
        if events.is_empty() {
            return false;
        }
        for event in events {
            match event {
                Event::Open(id) => self.open_reading_item(id, tx),
                Event::Toggle(id) => self.toggle_reading_item(id),
                Event::Remove(id) => self.remove_reading_item(id),
                Event::Filter(unread) => PANEL.with(|panel| {
                    if let Some(panel) = panel.borrow_mut().as_mut() {
                        panel.unread = unread;
                        // Switching filters starts at the beginning of the new list.
                        for child in panel.root.subviews().iter() {
                            if let Some(scroll) = child.downcast_ref::<NSScrollView>() {
                                scroll.contentView().scrollToPoint(NSPoint::new(0., 0.));
                            }
                        }
                    }
                }),
                Event::Resize => {}
            }
        }
        render();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_preserves_read_state_on_duplicate_and_removal() {
        let list = List::from_db(Some(Connection::open_in_memory().unwrap()));
        list.add("https://example.test/", "First").unwrap();
        let id = list.items(false).unwrap()[0].id;
        assert_eq!(list.unread_count().unwrap(), 1);
        list.set_read(id, true).unwrap();
        list.add("https://example.test/", "Updated").unwrap();
        assert_eq!(list.unread_count().unwrap(), 0);
        assert!(list.items(true).unwrap().is_empty());
        assert_eq!(list.item(id).unwrap().unwrap().title, "Updated");
        list.set_read(id, false).unwrap();
        assert_eq!(list.items(true).unwrap().len(), 1);
        list.remove(id).unwrap();
        assert!(list.item(id).unwrap().is_none());
    }

    #[test]
    fn profile_storage_persists_and_private_storage_is_separate() {
        let path = std::env::temp_dir().join(format!(
            "roam-reading-list-{}-{:?}.sqlite3",
            std::process::id(),
            std::thread::current().id()
        ));
        // Reserve the path so this test never opens an existing database.
        std::fs::File::create_new(&path).unwrap();
        {
            let profile = List::from_db(Some(Connection::open(&path).unwrap()));
            let private = List::from_db(Some(Connection::open_in_memory().unwrap()));
            profile.add("https://profile.test/", "Profile").unwrap();
            private.add("https://private.test/", "Private").unwrap();
            let id = profile.items(false).unwrap()[0].id;
            profile.set_read(id, true).unwrap();
            assert_eq!(
                private.items(false).unwrap()[0].url,
                "https://private.test/"
            );
        }
        {
            let restored = List::from_db(Some(Connection::open(&path).unwrap()));
            let items = restored.items(false).unwrap();
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].url, "https://profile.test/");
            assert!(items[0].read);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn only_ordinary_web_pages_can_be_saved() {
        assert_eq!(
            web_url("https://example.test"),
            Some("https://example.test/".into())
        );
        for url in [
            "about:blank",
            "file:///tmp/a",
            "javascript:alert(1)",
            "https://a:b@example.test/",
        ] {
            assert!(web_url(url).is_none());
        }
    }
}
