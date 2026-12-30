//! Native browsing history. Reads are cancellable and use a stable time/id cursor.
use super::*;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
    runtime::ProtocolObject, sel,
};
use objc2_app_kit::{
    NSAutoresizingMaskOptions as Resize, NSButton, NSColor, NSControlTextEditingDelegate, NSEvent,
    NSFont, NSLineBreakMode, NSScrollView, NSSearchField, NSSearchFieldDelegate, NSTableColumn,
    NSTableView, NSTableViewDataSource, NSTableViewDelegate, NSTextField, NSTextFieldDelegate,
    NSView, NSWindow, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    NSDate, NSDateFormatter, NSDateFormatterStyle, NSNotification, NSObject, NSObjectProtocol,
    NSPoint, NSRect, NSSize, NSString, ns_string,
};
use rusqlite::{Connection, OpenFlags};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
    mpsc::{self, Receiver, Sender},
};

const PAGE_SIZE: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cursor {
    time: i64,
    id: i64,
}

#[derive(Clone, Debug)]
struct Visit {
    cursor: Cursor,
    url: String,
    title: String,
}

struct Request {
    generation: u64,
    query: String,
    after: Option<Cursor>,
}

struct Page {
    generation: u64,
    result: Result<Vec<Visit>, String>,
}

struct Reader {
    generation: Arc<AtomicU64>,
    requests: Sender<Request>,
    pages: Receiver<Page>,
}

impl Reader {
    fn new(path: PathBuf) -> Option<Self> {
        let generation = Arc::new(AtomicU64::new(0));
        let current = Arc::clone(&generation);
        let (requests, receive) = mpsc::channel::<Request>();
        let (send, pages) = mpsc::channel();
        std::thread::Builder::new()
            .name("history-browser".into())
            .spawn(move || {
                let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .map_err(|error| error.to_string());
                while let Ok(mut request) = receive.recv() {
                    for newer in receive.try_iter() {
                        request = newer;
                    }
                    let cancelled = || current.load(Ordering::Relaxed) != request.generation;
                    if cancelled() {
                        continue;
                    }
                    let result = match &db {
                        Ok(db) => page(db, &request.query, request.after, cancelled)
                            .map_err(|error| error.to_string()),
                        Err(error) => Err(error.clone()),
                    };
                    if !cancelled()
                        && send
                            .send(Page {
                                generation: request.generation,
                                result,
                            })
                            .is_err()
                    {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            generation,
            requests,
            pages,
        })
    }

    fn request(&self, query: &str, after: Option<Cursor>) {
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self.requests.send(Request {
            generation,
            query: query.into(),
            after,
        });
    }

    fn ready(&self) -> Option<Result<Vec<Visit>, String>> {
        let generation = self.generation.load(Ordering::Relaxed);
        self.pages
            .try_iter()
            .filter(|page| page.generation == generation)
            .last()
            .map(|p| p.result)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
    }
}

// Read one extra matching visit to determine whether another page exists. Walking
// the time index keeps even an unsuccessful search cancellable.
fn page(
    db: &Connection,
    query: &str,
    after: Option<Cursor>,
    cancelled: impl Fn() -> bool,
) -> rusqlite::Result<Vec<Visit>> {
    let mut statement = db.prepare(if after.is_some() {
        "SELECT id,visited_at,url,title FROM visits
         WHERE (visited_at,id) < (?1,?2) ORDER BY visited_at DESC,id DESC"
    } else {
        "SELECT id,visited_at,url,title FROM visits ORDER BY visited_at DESC,id DESC"
    })?;
    let mut rows = match after {
        Some(cursor) => statement.query(rusqlite::params![cursor.time, cursor.id])?,
        None => statement.query([])?,
    };
    let query = query.trim().to_lowercase();
    let mut visits = Vec::new();
    while let Some(row) = rows.next()? {
        if cancelled() {
            break;
        }
        let url: String = row.get(2)?;
        let title: String = row.get(3)?;
        if session::web_url(&url).is_none()
            || (!query.is_empty()
                && !url.to_lowercase().contains(&query)
                && !title.to_lowercase().contains(&query))
        {
            continue;
        }
        visits.push(Visit {
            cursor: Cursor {
                time: row.get(1)?,
                id: row.get(0)?,
            },
            url,
            title,
        });
        if visits.len() > PAGE_SIZE {
            break;
        }
    }
    Ok(visits)
}

#[derive(Clone)]
enum RowView {
    Day(String),
    Visit(Visit),
}

enum Event {
    Open(String),
    Close,
}

thread_local! {
    static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
    static BROWSER: RefCell<Option<Retained<HistoryBrowser>>> = const { RefCell::new(None) };
}

struct BrowserState {
    reader: Option<Reader>,
    window: Retained<NSWindow>,
    search: Retained<NSSearchField>,
    table: Retained<NSTableView>,
    more: Retained<NSButton>,
    status: Retained<NSTextField>,
    rows: Vec<RowView>,
    cursor: Option<Cursor>,
    last_day: String,
    pending: bool,
    has_more: bool,
    day_format: Retained<NSDateFormatter>,
    time_format: Retained<NSDateFormatter>,
    key_format: Retained<NSDateFormatter>,
}

define_class!(
    // SAFETY: NSObject is subclassed on the main thread. The window retains its
    // controls and BROWSER retains this delegate while the window is open.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = RefCell<Option<BrowserState>>]
    struct HistoryBrowser;

    // SAFETY: NSObject provides the protocol implementation.
    unsafe impl NSObjectProtocol for HistoryBrowser {}
    // SAFETY: AppKit calls these methods on the main thread.
    unsafe impl NSWindowDelegate for HistoryBrowser {
        #[unsafe(method(windowShouldClose:))]
        fn should_close(&self, _: &NSWindow) -> bool {
            EVENTS.with(|events| events.borrow_mut().push(Event::Close));
            true
        }
    }
    // SAFETY: Search field delegate callbacks have the AppKit signatures.
    unsafe impl NSControlTextEditingDelegate for HistoryBrowser {
        #[unsafe(method(controlTextDidChange:))]
        fn text_changed(&self, _: &NSNotification) {
            self.search_changed();
        }
    }
    // SAFETY: The marker protocols inherit the control delegate above.
    unsafe impl NSTextFieldDelegate for HistoryBrowser {}
    unsafe impl NSSearchFieldDelegate for HistoryBrowser {}
    // SAFETY: The table's rows are read from the same main-thread state.
    unsafe impl NSTableViewDataSource for HistoryBrowser {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn row_count(&self, _: &NSTableView) -> isize {
            self.ivars().borrow().as_ref().map_or(0, |state| state.rows.len() as isize)
        }
    }
    // SAFETY: Each callback returns a retained view for a valid row.
    unsafe impl NSTableViewDelegate for HistoryBrowser {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view_for_row(
            &self, table: &NSTableView, _: Option<&NSTableColumn>, row: isize,
        ) -> Option<Retained<NSView>> {
            let state = self.ivars().borrow();
            state.as_ref().and_then(|state| {
            let row = state.rows.get(row as usize)?;
            let width = table.bounds().size.width;
            Some(match row {
                RowView::Day(day) => day_view(day, width, self.mtm()),
                RowView::Visit(visit) => visit_view(visit, &state.time_format, width, self.mtm()),
            })})
        }

        #[unsafe(method(tableView:heightOfRow:))]
        fn row_height(&self, _: &NSTableView, row: isize) -> f64 {
            let state = self.ivars().borrow();
            match state.as_ref().and_then(|state| usize::try_from(row).ok().and_then(|i| state.rows.get(i))) {
                Some(RowView::Day(_)) => 34.,
                _ => 46.,
            }
        }

        #[unsafe(method(tableView:shouldSelectRow:))]
        fn selectable(&self, _: &NSTableView, row: isize) -> bool {
            self.ivars().borrow().as_ref().is_some_and(|state| {
                usize::try_from(row).ok().and_then(|i| state.rows.get(i))
                    .is_some_and(|row| matches!(row, RowView::Visit(_)))
            })
        }
    }

    impl HistoryBrowser {
        #[unsafe(method(historyOpen:))]
        fn open_action(&self, _: Option<&NSObject>) {
            self.open_selected();
        }

        #[unsafe(method(historyMore:))]
        fn more_action(&self, _: Option<&NSObject>) {
            let mut state = self.ivars().borrow_mut();
            if let Some(state) = state.as_mut()
                && !state.pending && state.has_more
                && let Some(reader) = &state.reader
            {
                state.pending = true;
                state.more.setEnabled(false);
                reader.request(&state.search.stringValue().to_string(), state.cursor);
            }
        }
    }
);

define_class!(
    // SAFETY: NSTableView supports subclassing. Unhandled keys are forwarded.
    #[unsafe(super(NSTableView))]
    #[thread_kind = MainThreadOnly]
    struct VisitsTable;
    impl VisitsTable {
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            match event.keyCode() {
                36 | 76 => {
                    // SAFETY: The table's target implements historyOpen:.
                    unsafe { self.sendAction_to(Some(sel!(historyOpen:)), self.target().as_deref()) };
                }
                _ => {
                    // SAFETY: NSTableView inherits keyDown: from NSResponder.
                    let _: () = unsafe { msg_send![super(self), keyDown: event] };
                }
            }
        }
    }
);

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn label(
    value: &str,
    size: f64,
    bold: bool,
    secondary: bool,
    mtm: MainThreadMarker,
) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&NSString::from_str(value), mtm);
    field.setFont(Some(&*if bold {
        NSFont::boldSystemFontOfSize(size)
    } else {
        NSFont::systemFontOfSize(size)
    }));
    field.setTextColor(Some(&*if secondary {
        NSColor::secondaryLabelColor()
    } else {
        NSColor::labelColor()
    }));
    field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    field.setMaximumNumberOfLines(1);
    field
}

fn day_view(day: &str, width: f64, mtm: MainThreadMarker) -> Retained<NSView> {
    let view = NSView::initWithFrame(NSView::alloc(mtm), rect(0., 0., width, 34.));
    let title = label(day, 13., true, true, mtm);
    title.setFrame(rect(12., 6., (width - 24.).max(0.), 20.));
    title.setAutoresizingMask(Resize::ViewWidthSizable);
    view.addSubview(&title);
    view
}

fn visit_view(
    visit: &Visit,
    time: &NSDateFormatter,
    width: f64,
    mtm: MainThreadMarker,
) -> Retained<NSView> {
    let view = NSView::initWithFrame(NSView::alloc(mtm), rect(0., 0., width, 46.));
    let title = if visit.title.trim().is_empty() {
        &visit.url
    } else {
        &visit.title
    };
    let site = Url::parse(&visit.url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| visit.url.clone());
    let time = time
        .stringFromDate(&NSDate::dateWithTimeIntervalSince1970(
            visit.cursor.time as f64,
        ))
        .to_string();
    let title_field = label(title, 13., false, false, mtm);
    title_field.setFrame(rect(12., 23., (width - 100.).max(0.), 18.));
    title_field.setAutoresizingMask(Resize::ViewWidthSizable);
    let site_field = label(&site, 11., false, true, mtm);
    site_field.setFrame(rect(12., 5., (width - 100.).max(0.), 16.));
    site_field.setAutoresizingMask(Resize::ViewWidthSizable);
    let time_field = label(&time, 11., false, true, mtm);
    time_field.setFrame(rect((width - 82.).max(0.), 22., 76., 17.));
    time_field.setAutoresizingMask(Resize::ViewMinXMargin);
    view.addSubview(&title_field);
    view.addSubview(&site_field);
    view.addSubview(&time_field);
    view.setToolTip(Some(&NSString::from_str(&visit.url)));
    view
}

fn formatter(style: NSDateFormatterStyle) -> Retained<NSDateFormatter> {
    let formatter = NSDateFormatter::new();
    formatter.setDateStyle(style);
    formatter
}

impl HistoryBrowser {
    fn search_changed(&self) {
        let table = {
            let mut state = self.ivars().borrow_mut();
            let Some(state) = state.as_mut() else { return };
            let Some(reader) = &state.reader else { return };
            state.rows.clear();
            state.cursor = None;
            state.last_day.clear();
            state.has_more = false;
            state.pending = true;
            reader.request(&state.search.stringValue().to_string(), None);
            state.more.setEnabled(false);
            state.status.setStringValue(ns_string!("Searching…"));
            state.table.clone()
        };
        table.reloadData();
    }

    fn open_selected(&self) {
        let state = self.ivars().borrow();
        let Some(state) = state.as_ref() else { return };
        let row = usize::try_from(state.table.selectedRow())
            .ok()
            .and_then(|i| state.rows.get(i));
        if let Some(RowView::Visit(visit)) = row {
            EVENTS.with(|events| events.borrow_mut().push(Event::Open(visit.url.clone())));
        }
    }

    fn poll(&self) -> bool {
        let table = {
            let mut state = self.ivars().borrow_mut();
            let Some(state) = state.as_mut() else {
                return false;
            };
            let Some(result) = state.reader.as_ref().and_then(Reader::ready) else {
                return false;
            };
            state.pending = false;
            match result {
                Err(error) => {
                    eprintln!("Roam history browser: {error}");
                    state.has_more = false;
                    state
                        .status
                        .setStringValue(ns_string!("Could not read browsing history"));
                }
                Ok(mut visits) => {
                    state.has_more = visits.len() > PAGE_SIZE;
                    visits.truncate(PAGE_SIZE);
                    for visit in visits {
                        let date = NSDate::dateWithTimeIntervalSince1970(visit.cursor.time as f64);
                        let day = state.key_format.stringFromDate(&date).to_string();
                        if state.last_day != day {
                            state.rows.push(RowView::Day(
                                state.day_format.stringFromDate(&date).to_string(),
                            ));
                            state.last_day = day;
                        }
                        state.cursor = Some(visit.cursor);
                        state.rows.push(RowView::Visit(visit));
                    }
                    let count = state
                        .rows
                        .iter()
                        .filter(|row| matches!(row, RowView::Visit(_)))
                        .count();
                    let status = if count == 0 {
                        "No visits found".into()
                    } else {
                        format!("{count} visits")
                    };
                    state.status.setStringValue(&NSString::from_str(&status));
                }
            }
            state.more.setEnabled(state.has_more);
            state.table.clone()
        };
        table.reloadData();
        true
    }

    fn new(path: Option<PathBuf>, unavailable: Option<&'static str>) -> Retained<Self> {
        let mtm = MainThreadMarker::new().expect("history browser runs on the main thread");
        let alloc = Self::alloc(mtm).set_ivars(RefCell::new(None));
        // SAFETY: NSObject is initialized once after its ivars have been set.
        let controller: Retained<Self> = unsafe { msg_send![super(alloc), init] };
        let mask = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable;
        // SAFETY: The window is retained by the controller and closed on the main thread.
        let window = unsafe {
            let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect(0., 0., 760., 560.),
                mask,
                objc2_app_kit::NSBackingStoreType::Buffered,
                false,
            );
            window.setReleasedWhenClosed(false);
            window
        };
        window.setTitle(ns_string!("Browsing History"));
        window.setContentMinSize(NSSize::new(480., 300.));
        window.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
        window.center();

        let body = NSView::initWithFrame(NSView::alloc(mtm), rect(0., 0., 760., 560.));
        let search = NSSearchField::new(mtm);
        search.setFrame(rect(16., 518., 728., 26.));
        search.setAutoresizingMask(Resize::ViewWidthSizable | Resize::ViewMinYMargin);
        search.setPlaceholderString(Some(ns_string!("Search history by title or site")));
        search.setEnabled(unavailable.is_none());
        // SAFETY: The controller implements NSSearchFieldDelegate and owns the field.
        unsafe { search.setDelegate(Some(ProtocolObject::from_ref(&*controller))) };
        body.addSubview(&search);

        let scroll =
            NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(8., 48., 744., 460.));
        scroll.setAutoresizingMask(Resize::ViewWidthSizable | Resize::ViewHeightSizable);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        let alloc = VisitsTable::alloc(mtm);
        // SAFETY: Initialize the table subclass with its document frame.
        let table: Retained<VisitsTable> =
            unsafe { msg_send![alloc, initWithFrame: rect(0., 0., 728., 460.)] };
        table.setAutoresizingMask(Resize::ViewWidthSizable);
        table.setUsesAutomaticRowHeights(false);
        table.setIntercellSpacing(NSSize::new(0., 0.));
        table.setAllowsEmptySelection(true);
        table.setAllowsMultipleSelection(false);
        let column =
            NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), ns_string!("Visit"));
        column.setWidth(728.);
        column.setResizingMask(objc2_app_kit::NSTableColumnResizingOptions::AutoresizingMask);
        table.addTableColumn(&column);
        // SAFETY: The delegate and data source remain alive while the window is open.
        unsafe {
            let _: () = msg_send![&*table, setHeaderView: None::<&NSObject>];
            table.setDataSource(Some(ProtocolObject::from_ref(&*controller)));
            table.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
            table.setTarget(Some(&controller));
            table.setDoubleAction(Some(sel!(historyOpen:)));
        }
        scroll.setDocumentView(Some(&table));
        body.addSubview(&scroll);

        let status = label("", 12., false, true, mtm);
        status.setFrame(rect(16., 12., 500., 22.));
        status.setAutoresizingMask(Resize::ViewWidthSizable);
        body.addSubview(&status);
        let more = NSButton::new(mtm);
        more.setTitle(ns_string!("Load More"));
        more.setFrame(rect(642., 10., 102., 28.));
        more.setAutoresizingMask(Resize::ViewMinXMargin);
        more.setEnabled(false);
        // SAFETY: The controller implements historyMore:.
        unsafe {
            more.setTarget(Some(&controller));
            more.setAction(Some(sel!(historyMore:)));
        }
        body.addSubview(&more);
        window.setContentView(Some(&body));

        let reader = path.and_then(Reader::new);
        let pending = reader.is_some();
        if let Some(reader) = &reader {
            reader.request("", None);
            status.setStringValue(ns_string!("Loading history…"));
        } else {
            status.setStringValue(&NSString::from_str(
                unavailable.unwrap_or("Browsing history unavailable"),
            ));
            search.setEnabled(false);
        }
        let day_format = formatter(NSDateFormatterStyle::FullStyle);
        let time_format = NSDateFormatter::new();
        time_format.setTimeStyle(NSDateFormatterStyle::ShortStyle);
        let key_format = NSDateFormatter::new();
        key_format.setDateFormat(Some(ns_string!("yyyy-MM-dd")));
        *controller.ivars().borrow_mut() = Some(BrowserState {
            reader,
            window,
            search,
            table: table.into_super(),
            more,
            status,
            rows: Vec::new(),
            cursor: None,
            last_day: String::new(),
            pending,
            has_more: false,
            day_format,
            time_format,
            key_format,
        });
        controller
    }

    fn show(&self) {
        let state = self.ivars().borrow();
        let Some(state) = state.as_ref() else { return };
        state.window.makeKeyAndOrderFront(None);
        state.window.makeFirstResponder(Some(&state.search));
    }
}

impl Window {
    /// Open the native history browser. Private windows never open the profile database.
    pub(in crate::browser) fn show_history(&mut self, _: &mut Tx) {
        let existing = BROWSER.with(|browser| browser.borrow().clone());
        if let Some(browser) = existing {
            browser.show();
            return;
        }
        let private = browser_engine::private_window();
        let path = if !private && self.ws.side.history.is_some() {
            browser_engine::data_dir().map(|dir| dir.join("history.sqlite3"))
        } else {
            None
        };
        let unavailable = private.then_some("Browsing history is unavailable in private windows");
        let browser = HistoryBrowser::new(path, unavailable);
        BROWSER.with(|slot| *slot.borrow_mut() = Some(browser.clone()));
        browser.show();
    }

    /// Apply native callbacks and completed reads from the main application loop.
    pub(in crate::browser) fn poll_history(&mut self, tx: &mut Tx) -> bool {
        let events = EVENTS.with(|events| std::mem::take(&mut *events.borrow_mut()));
        let mut changed = !events.is_empty();
        for event in events {
            match event {
                Event::Close => BROWSER.with(|browser| {
                    browser.borrow_mut().take();
                }),
                Event::Open(url) if !browser_engine::private_window() => {
                    if session::web_url(&url).is_some() {
                        self.create_tab(&url, None, String::new(), tx);
                    }
                }
                Event::Open(_) => {}
            }
        }
        let browser = BROWSER.with(|browser| browser.borrow().clone());
        if let Some(browser) = browser {
            changed |= browser.poll();
        }
        changed
    }
}
