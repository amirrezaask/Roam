use super::*;
use objc2::{ClassType, DefinedClass};
use objc2_app_kit::{
    NSBezelStyle, NSBezierPath, NSButtonType, NSCollectionView, NSCollectionViewDataSource,
    NSCollectionViewDelegate, NSCollectionViewDropOperation, NSCollectionViewFlowLayout,
    NSCollectionViewItem, NSControlBorderShape, NSDragOperation, NSDraggingInfo, NSEvent,
    NSImageScaling, NSIndexPathNSCollectionViewAdditions, NSMenu, NSMenuItem, NSPasteboardItem,
    NSPasteboardWriting, NSPopUpButton, NSPopover, NSPopoverBehavior, NSPopoverDelegate,
    NSScrollView, NSViewController,
};
use objc2_foundation::{NSEdgeInsets, NSIndexPath, NSNotification};
use std::cell::Cell;
use std::ptr::NonNull;

const PITCH: f32 = 106.;
const ROW: f32 = 118.;
const HEADER: f32 = 44.;
const ITEM: &str = "RoamStartItem";
const HEADER_VIEW: &str = "RoamStartHeader";
const DRAG_TYPE: &str = "org.roam.start-favorite";

#[derive(Clone)]
struct Tile {
    name: String,
    image: Option<Retained<NSImage>>,
    url: String,
    favorite: Option<Id>,
}

struct Section {
    title: &'static str,
    tiles: Vec<Tile>,
}

#[derive(Clone)]
enum Event {
    Open(String),
    Rename(Id),
    Remove(Id),
    Move(Id, Id),
    Section(isize, bool),
    Background(isize),
    Refresh,
}

thread_local! {
    static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
    static OPTIONS_TARGET: Retained<StartTarget> = StartTarget::new();
    static POPOVER: RefCell<Option<Retained<NSPopover>>> = const { RefCell::new(None) };
}

fn event(event: Event) {
    EVENTS.with(|q| q.borrow_mut().push(event));
}

fn columns(width: f32) -> usize {
    ((width - 32.) / PITCH).floor().clamp(1., 8.) as usize
}

fn recent_tiles(path: &std::path::Path) -> Vec<Tile> {
    let Ok(db) = rusqlite::Connection::open_with_flags(
        path.with_file_name("history.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) else {
        return Vec::new();
    };
    let _ = db.busy_timeout(std::time::Duration::from_millis(10));
    // The time index bounds the work even when the same URL was visited repeatedly.
    let Ok(mut statement) =
        db.prepare("SELECT title,url FROM visits ORDER BY visited_at DESC,id DESC LIMIT 100")
    else {
        return Vec::new();
    };
    let Ok(rows) = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    }) else {
        return Vec::new();
    };
    let mut tiles: Vec<Tile> = Vec::new();
    for (name, url) in rows.flatten() {
        if super::super::session::web_url(&url).is_none()
            || tiles.iter().any(|tile| tile.url == url)
        {
            continue;
        }
        tiles.push(Tile {
            name: if name.is_empty() { url.clone() } else { name },
            image: symbol("globe"),
            url,
            favorite: None,
        });
        if tiles.len() == 7 {
            break;
        }
    }
    tiles
}

fn label(
    mtm: MainThreadMarker,
    text: &str,
    frame: NSRect,
    size: f64,
    weight: f64,
) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    field.setFrame(frame);
    field.setFont(Some(&NSFont::systemFontOfSize_weight(size, weight)));
    field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    field
}

struct SourceData {
    sections: Vec<Section>,
    dragging: Cell<Option<Id>>,
    width: f32,
    header_inset: f32,
    header_width: f32,
}

impl SourceData {
    fn tile(&self, path: &NSIndexPath) -> Option<&Tile> {
        self.sections
            .get(path.section() as usize)?
            .tiles
            .get(path.item() as usize)
    }
}

define_class!(
    // SAFETY: The source is owned by its collection view and used on the main thread.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = SourceData]
    struct StartSource;

    unsafe impl NSObjectProtocol for StartSource {}

    unsafe impl NSCollectionViewDataSource for StartSource {
        #[unsafe(method(numberOfSectionsInCollectionView:))]
        unsafe fn section_count(&self, _: &NSCollectionView) -> isize {
            self.ivars().sections.len() as isize
        }

        #[unsafe(method(collectionView:numberOfItemsInSection:))]
        unsafe fn item_count(&self, _: &NSCollectionView, section: isize) -> isize {
            self.ivars()
                .sections
                .get(section as usize)
                .map_or(0, |s| s.tiles.len()) as isize
        }

        #[unsafe(method_id(collectionView:itemForRepresentedObjectAtIndexPath:))]
        unsafe fn make_item(
            &self,
            collection: &NSCollectionView,
            path: &NSIndexPath,
        ) -> Retained<NSCollectionViewItem> {
            let item =
                collection.makeItemWithIdentifier_forIndexPath(&NSString::from_str(ITEM), path);
            let mtm = MainThreadMarker::new().expect("start page is on the main thread");
            let width = f64::from(self.ivars().width);
            let face = {
                let this = StartFace::alloc(mtm).set_ivars(Cell::new(item.isSelected()));
                // SAFETY: NSView initializes the allocated subclass.
                let view: Retained<StartFace> = unsafe {
                    msg_send![super(this), initWithFrame: rect(0., 0., self.ivars().width, ROW - 8.)]
                };
                view
            };
            if let Some(tile) = self.ivars().tile(path) {
                let side = 76_f64.min(width);
                let initial = tile
                    .name
                    .chars()
                    .find(|c| c.is_alphanumeric())
                    .unwrap_or('★')
                    .to_uppercase()
                    .collect::<String>();
                let control = NSButton::new(mtm);
                control.setFrame(rect(
                    ((width - side) / 2.) as f32,
                    24.,
                    side as f32,
                    side as f32,
                ));
                control.setTitle(&NSString::from_str(&initial));
                control.setFont(Some(&NSFont::systemFontOfSize_weight(28., 0.3)));
                control.setBordered(true);
                control.setBezelStyle(NSBezelStyle::Glass);
                control.setBorderShape(NSControlBorderShape::RoundedRectangle);
                control.setAlignment(NSTextAlignment::Center);
                if let Some(image) = &tile.image {
                    control.setImage(Some(image));
                    image.setSize(NSSize::new(32., 32.));
                    control.setImagePosition(NSCellImagePosition::ImageOnly);
                    control.setImageScaling(NSImageScaling::ScaleProportionallyDown);
                }
                // SAFETY: AppKit controls implement the accessibility setter.
                unsafe {
                    let _: () = msg_send![&*control, setAccessibilityElement: false];
                }
                face.addSubview(&control);
                let caption = label(
                    mtm,
                    &tile.name,
                    rect(2., 2., self.ivars().width - 4., 19.),
                    13.,
                    0.,
                );
                caption.setAlignment(NSTextAlignment::Center);
                // SAFETY: AppKit views implement the accessibility setter.
                unsafe {
                    let _: () = msg_send![&*caption, setAccessibilityElement: false];
                }
                face.addSubview(&caption);
                // SAFETY: NSView implements the accessibility label setter.
                unsafe {
                    let _: () =
                        msg_send![&*face, setAccessibilityLabel: &*NSString::from_str(&tile.name)];
                }
            }
            item.setView(&face);
            item
        }

        #[unsafe(method_id(collectionView:viewForSupplementaryElementOfKind:atIndexPath:))]
        unsafe fn make_header(
            &self,
            collection: &NSCollectionView,
            kind: &NSString,
            path: &NSIndexPath,
        ) -> Retained<NSView> {
            let view = collection.makeSupplementaryViewOfKind_withIdentifier_forIndexPath(
                kind,
                &NSString::from_str(HEADER_VIEW),
                path,
            );
            for child in view.subviews().iter() {
                child.removeFromSuperview();
            }
            if let Some(section) = self.ivars().sections.get(path.section() as usize) {
                let mtm = MainThreadMarker::new().expect("start page is on the main thread");
                let title = label(
                    mtm,
                    section.title,
                    rect(
                        self.ivars().header_inset,
                        4.,
                        self.ivars().header_width,
                        30.,
                    ),
                    22.,
                    0.4,
                );
                view.addSubview(&title);
            }
            view
        }
    }

    unsafe impl NSCollectionViewDelegate for StartSource {
        #[unsafe(method_id(collectionView:pasteboardWriterForItemAtIndexPath:))]
        unsafe fn write_item(
            &self,
            _: &NSCollectionView,
            path: &NSIndexPath,
        ) -> Option<Retained<objc2::runtime::ProtocolObject<dyn NSPasteboardWriting>>> {
            self.make_writer(path)
        }

        #[unsafe(method(collectionView:validateDrop:proposedIndexPath:dropOperation:))]
        unsafe fn validate_drop(
            &self,
            _: &NSCollectionView,
            _: &objc2::runtime::ProtocolObject<dyn NSDraggingInfo>,
            path: &mut Retained<NSIndexPath>,
            operation: NonNull<NSCollectionViewDropOperation>,
        ) -> NSDragOperation {
            if self.ivars().dragging.get().is_none()
                || path.section() != 0
                || self
                    .ivars()
                    .sections
                    .first()
                    .is_none_or(|s| s.title != "Favorites" || path.item() as usize > s.tiles.len())
            {
                return NSDragOperation::None;
            }
            // SAFETY: AppKit supplies a valid drop-operation pointer for this callback.
            unsafe {
                *operation.as_ptr() = NSCollectionViewDropOperation::Before;
            }
            NSDragOperation::Move
        }

        #[unsafe(method(collectionView:acceptDrop:indexPath:dropOperation:))]
        unsafe fn accept_item(
            &self,
            _: &NSCollectionView,
            _: &objc2::runtime::ProtocolObject<dyn NSDraggingInfo>,
            path: &NSIndexPath,
            _: NSCollectionViewDropOperation,
        ) -> bool {
            self.accept_drop(path)
        }
    }
);

impl StartSource {
    fn make_writer(
        &self,
        path: &NSIndexPath,
    ) -> Option<Retained<objc2::runtime::ProtocolObject<dyn NSPasteboardWriting>>> {
        let key = self.ivars().tile(path)?.favorite?;
        let item = NSPasteboardItem::new();
        if !item.setString_forType(
            &NSString::from_str(&key.to_string()),
            &NSString::from_str(DRAG_TYPE),
        ) {
            return None;
        }
        self.ivars().dragging.set(Some(key));
        Some(objc2::runtime::ProtocolObject::from_retained(item))
    }

    fn accept_drop(&self, path: &NSIndexPath) -> bool {
        let Some(from) = self.ivars().dragging.get() else {
            return false;
        };
        let Some(section) = self.ivars().sections.first() else {
            return false;
        };
        let keys: Vec<_> = section.tiles.iter().filter_map(|t| t.favorite).collect();
        let Some(src) = keys.iter().position(|k| *k == from) else {
            return false;
        };
        let mut dest = (path.item() as usize).min(keys.len());
        if src < dest {
            dest -= 1;
        }
        if let Some(&to) = keys.get(dest)
            && from != to
        {
            event(Event::Move(from, to));
        }
        true
    }
}

define_class!(
    // SAFETY: The face is decorative. The collection handles selection and dragging.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<bool>]
    struct StartFace;

    impl StartFace {
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, _: NSPoint) -> Option<Retained<NSView>> { None }

        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            if self.ivars().get() {
                NSColor::selectedContentBackgroundColor().colorWithAlphaComponent(0.25).setFill();
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(self.bounds(), 10., 10.).fill();
            }
        }
    }
);

define_class!(
    // SAFETY: AppKit owns the item and updates its face on the main thread.
    #[unsafe(super(NSCollectionViewItem))]
    #[thread_kind = MainThreadOnly]
    struct StartItem;

    impl StartItem {
        #[unsafe(method(setSelected:))]
        fn set_selected(&self, selected: bool) {
            // SAFETY: Forward the selection state to NSCollectionViewItem.
            unsafe { let _: () = msg_send![super(self), setSelected: selected]; }
            if let Some(view) = self.viewIfLoaded()
                && let Some(face) = view.downcast_ref::<StartFace>() {
                face.ivars().set(selected);
                face.setNeedsDisplay(true);
            }
        }
    }
);

#[derive(Default)]
struct CollectionData {
    source: Option<Retained<StartSource>>,
}

define_class!(
    // SAFETY: AppKit owns the collection and its source is retained in the view's ivars.
    #[unsafe(super(NSCollectionView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = CollectionData]
    struct StartCollection;

    impl StartCollection {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            let source = self.ivars().source.as_ref().expect("source installed");
            source.ivars().dragging.set(None);
            let point = self.convertPoint_fromView(e.locationInWindow(), None);
            let path = self.indexPathForItemAtPoint(point);
            // SAFETY: forward the event to NSCollectionView for selection and dragging.
            unsafe { let _: () = msg_send![super(self), mouseDown: e]; }
            if source.ivars().dragging.take().is_none()
                && let Some(tile) = path.as_deref().and_then(|p| source.ivars().tile(p)) {
                event(Event::Open(tile.url.clone()));
            }
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            if matches!(e.keyCode(), 36 | 49 | 76)
                && let Some(source) = self.ivars().source.as_ref()
                && let Some(path) = self.selectionIndexPaths().anyObject()
                && let Some(tile) = source.ivars().tile(&path) {
                event(Event::Open(tile.url.clone()));
                return;
            }
            // SAFETY: forward navigation keys to NSCollectionView.
            unsafe { let _: () = msg_send![super(self), keyDown: e]; }
        }

        #[unsafe(method_id(menuForEvent:))]
        fn menu_for_event(&self, e: &NSEvent) -> Option<Retained<NSMenu>> {
            self.make_menu(e)
        }
    }
);

impl StartCollection {
    fn make_menu(&self, e: &NSEvent) -> Option<Retained<NSMenu>> {
        let point = self.convertPoint_fromView(e.locationInWindow(), None);
        let path = self.indexPathForItemAtPoint(point)?;
        let tile = self.ivars().source.as_ref()?.ivars().tile(&path)?;
        let key = tile.favorite?;
        let mtm = MainThreadMarker::new().expect("start page is on the main thread");
        let menu = NSMenu::new(mtm);
        for (title, action) in [
            ("Rename Favorite…", sel!(renameStart:)),
            ("Remove from Favorites", sel!(removeStart:)),
        ] {
            // SAFETY: the target implements both actions with an NSMenuItem sender.
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),
                    &NSString::from_str(title),
                    Some(action),
                    &NSString::from_str(""),
                )
            };
            item.setTag(key as isize);
            // SAFETY: The menu target implements both item selectors and outlives the menu.
            OPTIONS_TARGET.with(|target| unsafe {
                item.setTarget(Some(target));
            });
            menu.addItem(&item);
        }
        Some(menu)
    }
}

define_class!(
    // SAFETY: The singleton target receives only main-thread AppKit control callbacks.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct StartTarget;

    impl StartTarget {
        #[unsafe(method(showStartOptions:))]
        fn show(&self, sender: &NSButton) {
            let flags = sender.tag() as u8;
            let options = StartOptions {
                favorites: flags & 1 != 0,
                recent: flags & 2 != 0,
                background: match flags >> 2 {
                    1 => StartBackground::Daylight,
                    2 => StartBackground::Dusk,
                    3 => StartBackground::Plain,
                    _ => StartBackground::Automatic,
                },
            };
            show_options(sender, &options);
        }

        #[unsafe(method(changeStartSection:))]
        fn section(&self, sender: &NSButton) {
            event(Event::Section(sender.tag(), sender.state() == 1));
        }

        #[unsafe(method(changeStartBackground:))]
        fn background(&self, sender: &NSPopUpButton) {
            event(Event::Background(sender.indexOfSelectedItem()));
        }

        #[unsafe(method(renameStart:))]
        fn rename(&self, sender: &NSMenuItem) {
            event(Event::Rename(sender.tag() as Id));
        }

        #[unsafe(method(removeStart:))]
        fn remove(&self, sender: &NSMenuItem) {
            event(Event::Remove(sender.tag() as Id));
        }
    }

    unsafe impl NSObjectProtocol for StartTarget {}
    unsafe impl NSPopoverDelegate for StartTarget {
        #[unsafe(method(popoverDidClose:))]
        unsafe fn popover_closed(&self, _: &NSNotification) { event(Event::Refresh); }
    }
);

impl StartTarget {
    fn new() -> Retained<Self> {
        let mtm = MainThreadMarker::new().expect("start page is on the main thread");
        let this = mtm.alloc::<Self>().set_ivars(());
        // SAFETY: the allocated object is initialized exactly once.
        unsafe { msg_send![super(this), init] }
    }
}

fn show_options(anchor: &NSButton, options: &StartOptions) {
    let mtm = MainThreadMarker::new().expect("start page is on the main thread");
    let view = NSView::initWithFrame(NSView::alloc(mtm), rect(0., 0., 246., 155.));
    let title = label(mtm, "Start Page", rect(18., 119., 210., 24.), 17., 0.4);
    view.addSubview(&title);
    for (i, title, enabled) in [
        (0, "Favorites", options.favorites),
        (1, "Recently Visited", options.recent),
    ] {
        let button = NSButton::new(mtm);
        button.setFrame(rect(18., 91. - i as f32 * 25., 210., 22.));
        button.setButtonType(NSButtonType::Switch);
        button.setTitle(&NSString::from_str(title));
        button.setState(if enabled { 1 } else { 0 });
        button.setTag(i);
        // SAFETY: the singleton handles this selector with an NSButton sender.
        OPTIONS_TARGET.with(|target| unsafe {
            button.setTarget(Some(target));
            button.setAction(Some(sel!(changeStartSection:)));
        });
        view.addSubview(&button);
    }
    let background = label(mtm, "Background", rect(18., 12., 90., 22.), 13., 0.);
    view.addSubview(&background);
    let picker = NSPopUpButton::new(mtm);
    picker.setFrame(rect(105., 10., 125., 25.));
    for name in ["Automatic", "Daylight", "Dusk", "Plain"] {
        picker.addItemWithTitle(&NSString::from_str(name));
    }
    picker.selectItemAtIndex(match options.background {
        StartBackground::Automatic => 0,
        StartBackground::Daylight => 1,
        StartBackground::Dusk => 2,
        StartBackground::Plain => 3,
    });
    // SAFETY: the singleton handles this selector with an NSPopUpButton sender.
    OPTIONS_TARGET.with(|target| unsafe {
        picker.setTarget(Some(target));
        picker.setAction(Some(sel!(changeStartBackground:)));
    });
    view.addSubview(&picker);
    let controller = NSViewController::new(mtm);
    controller.setView(&view);
    let popover = NSPopover::new(mtm);
    popover.setBehavior(NSPopoverBehavior::Transient);
    popover.setContentViewController(Some(&controller));
    OPTIONS_TARGET.with(|target| {
        popover.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&**target)))
    });
    POPOVER.with(|slot| {
        if let Some(old) = slot.replace(Some(popover.clone())) {
            old.close();
        }
    });
    popover.showRelativeToRect_ofView_preferredEdge(
        anchor.bounds(),
        anchor,
        objc2_foundation::NSRectEdge::MinY,
    );
}

impl Workspace {
    pub(in crate::browser) fn start_landscape(&self) -> Option<bool> {
        match self.side.library.start.background {
            StartBackground::Automatic => Some(self.prefs.dark),
            StartBackground::Daylight => Some(false),
            StartBackground::Dusk => Some(true),
            StartBackground::Plain => None,
        }
    }
}

impl Window {
    pub(super) fn drain_start(&mut self, tx: &mut Tx) -> bool {
        let events = EVENTS.with(|q| std::mem::take(&mut *q.borrow_mut()));
        let mut redraw = false;
        for action in events {
            match action {
                Event::Open(url) => {
                    self.submit(&url, tx);
                    redraw = true;
                }
                Event::Rename(key) => {
                    if let Some(i) = self.ws.index(key) {
                        let name = self.ws.label(&self.ws.tabs[i]);
                        self.prompt(Editor::Name(key), &name);
                        redraw = true;
                    }
                }
                Event::Remove(key) => {
                    if let Some(i) = self.ws.index(key) {
                        self.ws.tabs[i].favorite = false;
                        self.ws.persist();
                        redraw = true;
                    }
                }
                Event::Move(from, to) => {
                    self.ws.reorder(Row::Tab(from), Row::Tab(to));
                    self.ws.persist();
                    redraw = true;
                }
                Event::Section(index, enabled) => {
                    match index {
                        0 => self.ws.side.library.start.favorites = enabled,
                        1 => self.ws.side.library.start.recent = enabled,
                        _ => continue,
                    }
                    self.ws.persist();
                }
                Event::Background(index) => {
                    self.ws.side.library.start.background = match index {
                        0 => StartBackground::Automatic,
                        1 => StartBackground::Daylight,
                        2 => StartBackground::Dusk,
                        3 => StartBackground::Plain,
                        _ => continue,
                    };
                    self.ws.persist();
                }
                Event::Refresh => redraw = true,
            }
        }
        redraw
    }

    pub(super) fn render_start(
        &self,
        root: &NSView,
        w: f32,
        h: f32,
        offset: f64,
        mtm: MainThreadMarker,
    ) {
        let ws = &self.ws;
        let (left, width) = ws.home_rect(w);
        let top = ws.chrome_height();
        let height = h - top;
        if width <= 0. || height <= 0. {
            return;
        }
        let options = &ws.side.library.start;
        let private = browser_engine::private_window();
        let mut sections = Vec::new();
        if options.favorites {
            let tiles = ws
                .tabs
                .iter()
                .filter(|t| t.favorite)
                .filter_map(|t| {
                    let link = ws.link(t)?;
                    if link.url == HOME {
                        return None;
                    }
                    Some(Tile {
                        name: ws.tab_title(t),
                        image: ws
                            .tab_icon(t)
                            .favicon
                            .and_then(|id| ws.side.icons.get(&id))
                            .and_then(Favicon::image),
                        url: link.url,
                        favorite: Some(t.key),
                    })
                })
                .collect::<Vec<_>>();
            if !tiles.is_empty() {
                sections.push(Section {
                    title: "Favorites",
                    tiles,
                });
            }
        }
        if options.recent
            && !private
            && let Some(path) = ws.side.path.as_ref()
        {
            let tiles = recent_tiles(path);
            if !tiles.is_empty() {
                sections.push(Section {
                    title: "Recently Visited",
                    tiles,
                });
            }
        }
        let scroll =
            NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(left, top, width, height));
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        let content_width = scroll.contentSize().width as f32;
        let count = columns(content_width);
        let pitch = PITCH.min(content_width);
        let margin = ((content_width - count as f32 * pitch) / 2.).max(0.);
        let content: f32 = sections
            .iter()
            .map(|s| HEADER + s.tiles.len().div_ceil(count) as f32 * ROW)
            .sum();
        let page = height.max(content + 48.);
        if !sections.is_empty() {
            let source: Retained<StartSource> = {
                let this = mtm.alloc::<StartSource>().set_ivars(SourceData {
                    sections,
                    dragging: Cell::new(None),
                    width: pitch,
                    header_inset: margin,
                    header_width: content_width - 2. * margin,
                });
                // SAFETY: the allocated source is initialized exactly once.
                unsafe { msg_send![super(this), init] }
            };
            let collection = {
                let this = StartCollection::alloc(mtm).set_ivars(CollectionData {
                    source: Some(source.clone()),
                });
                // SAFETY: NSCollectionView initializes the allocated subclass.
                let view: Retained<StartCollection> = unsafe {
                    msg_send![super(this), initWithFrame: rect(0., 0., content_width, page)]
                };
                view
            };
            let layout = NSCollectionViewFlowLayout::new(mtm);
            layout.setItemSize(NSSize::new(pitch.into(), (ROW - 8.).into()));
            layout.setMinimumInteritemSpacing(0.);
            layout.setMinimumLineSpacing(8.);
            layout.setHeaderReferenceSize(NSSize::new(1., HEADER.into()));
            layout.setSectionInset(NSEdgeInsets {
                top: 0.,
                left: margin.into(),
                bottom: 8.,
                right: margin.into(),
            });
            collection.setCollectionViewLayout(Some(&layout));
            let clear = objc2_foundation::NSArray::from_slice(&[&*NSColor::clearColor()]);
            collection.setBackgroundColors(Some(&clear));
            collection.setSelectable(true);
            // SAFETY: these classes are valid collection item and supplementary view classes.
            unsafe {
                collection.registerClass_forItemWithIdentifier(
                    Some(StartItem::class()),
                    &NSString::from_str(ITEM),
                );
                collection.registerClass_forSupplementaryViewOfKind_withIdentifier(
                    Some(NSView::class()),
                    objc2_app_kit::NSCollectionElementKindSectionHeader,
                    &NSString::from_str(HEADER_VIEW),
                );
            }
            collection.setDataSource(Some(objc2::runtime::ProtocolObject::from_ref(&*source)));
            collection.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&*source)));
            collection.setDraggingSourceOperationMask_forLocal(NSDragOperation::Move, true);
            scroll.setDocumentView(Some(&collection));
            collection.scrollPoint(NSPoint::new(
                0.,
                offset.max(0.).min(f64::from(page - height)),
            ));
        } else {
            let empty = NSView::initWithFrame(NSView::alloc(mtm), rect(0., 0., width, height));
            let message = label(
                mtm,
                if private {
                    "Private Browsing"
                } else {
                    "Your Start Page"
                },
                rect(16., height * 0.5, width - 32., 28.),
                20.,
                0.4,
            );
            message.setAlignment(NSTextAlignment::Center);
            empty.addSubview(&message);
            scroll.setDocumentView(Some(&empty));
        }
        root.addSubview(&scroll);
        let button = NSButton::new(mtm);
        button.setFrame(rect(left + width - 39., top + 8., 30., 28.));
        button.setBordered(false);
        button.setImage(symbol("slider.horizontal.3").as_deref());
        button.setImagePosition(NSCellImagePosition::ImageOnly);
        button.setToolTip(Some(&NSString::from_str("Start Page Options")));
        button.setTag(
            (i32::from(options.favorites)
                | (i32::from(options.recent) << 1)
                | (match options.background {
                    StartBackground::Automatic => 0,
                    StartBackground::Daylight => 1,
                    StartBackground::Dusk => 2,
                    StartBackground::Plain => 3,
                } << 2)) as isize,
        );
        // SAFETY: the singleton handles this selector with an NSButton sender.
        OPTIONS_TARGET.with(|target| unsafe {
            button.setTarget(Some(target));
            button.setAction(Some(sel!(showStartOptions:)));
        });
        root.addSubview(&button);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_options_default_and_round_trip() {
        let legacy: StartOptions = serde_json::from_str("{}").unwrap();
        assert!(legacy.favorites);
        assert!(!legacy.recent);
        assert!(legacy.background == StartBackground::Automatic);
        let options: StartOptions =
            serde_json::from_str(r#"{"favorites":false,"recent":true,"background":"Dusk"}"#)
                .unwrap();
        let saved = serde_json::to_string(&options).unwrap();
        let loaded: StartOptions = serde_json::from_str(&saved).unwrap();
        assert!(!loaded.favorites && loaded.recent);
        assert!(loaded.background == StartBackground::Dusk);
    }

    #[test]
    fn start_grid_fits_narrow_panes_and_wraps_after_eight_tiles() {
        for width in 1..2000 {
            let w = width as f32;
            assert!(columns(w) as f32 * PITCH.min(w) <= w);
        }
        assert_eq!(columns(240.), 1);
        assert_eq!(columns(244.), 2);
        assert_eq!(columns(1800.), 8);
    }
}
