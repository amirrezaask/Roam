mod outline;
mod start;
use super::*;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained, runtime::ProtocolObject, sel,
};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSBitmapFormat, NSBitmapImageRep, NSButton, NSCellImagePosition,
    NSColor, NSControlTextEditingDelegate, NSDeviceRGBColorSpace, NSFont, NSImage, NSLineBreakMode,
    NSTableCellView, NSTableColumn, NSTableViewStyle, NSTextAlignment, NSTextField, NSView,
};
use objc2_foundation::{NSIndexSet, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use std::cell::RefCell;

pub(super) fn hit_rail(y: f32) -> Option<Option<Row>> {
    outline::hit(y)
}

pub(super) const ICONS: [&str; 4] = [
    "folder",
    "star",
    "heart",
    "chevron.left.forwardslash.chevron.right",
];

pub(super) struct TabIcon {
    pub(super) favicon: Option<Id>,
    pub(super) symbol: &'static str,
}

impl Workspace {
    pub(super) fn tab_icon(&self, tab: &Tab) -> TabIcon {
        let id = self.tab_label_pane(tab);
        let kind = self.panes[&id].kind();
        let symbol = match kind {
            PaneKind::Terminal => "terminal",
            PaneKind::Agent => "sparkles",
            PaneKind::Inspector => "chevron.left.forwardslash.chevron.right",
            _ if tab.favorite => "star",
            _ if tab.pinned => "pin.fill",
            _ => "globe",
        };
        let favicon =
            (kind == PaneKind::Browser && self.side.icons.contains_key(&id)).then_some(id);
        TabIcon { favicon, symbol }
    }
}

#[derive(Clone, Copy)]
enum SidebarAction {
    Tab(Id),
    Topic(Id),
    Favorite(Id),
    Group(Id),
    Menu(Row),
    Rename(Id),
    RenameGroup(Id),
    Drop(Row, Row),
    Reading,
    ReadingItem(i64),
    Shortcut(i32),
}

thread_local! {
    static ACTIONS: RefCell<Vec<SidebarAction>> = const { RefCell::new(Vec::new()) };
    static TARGET: Retained<SidebarTarget> = SidebarTarget::new();
}

define_class!(
    // SAFETY: NSObject has no additional subclassing requirements. This target
    // and its controls are created and used exclusively on the main thread.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct SidebarTarget;

    impl SidebarTarget {
        #[unsafe(method(roamTab:))]
        fn tab(&self, sender: &NSButton) {
            ACTIONS.with(|q| q.borrow_mut().push(SidebarAction::Tab(sender.tag() as Id)));
        }

        #[unsafe(method(roamTopic:))]
        fn topic(&self, sender: &NSButton) {
            ACTIONS.with(|q| q.borrow_mut().push(SidebarAction::Topic(sender.tag() as Id)));
        }

        #[unsafe(method(roamShortcut:))]
        fn shortcut(&self, sender: &NSButton) {
            ACTIONS.with(|q| q.borrow_mut().push(SidebarAction::Shortcut(sender.tag() as i32)));
        }

        #[unsafe(method(roamFavorite:))]
        fn favorite(&self, sender: &NSButton) {
            ACTIONS.with(|q| q.borrow_mut().push(SidebarAction::Favorite(sender.tag() as Id)));
        }
    }

    unsafe impl NSObjectProtocol for SidebarTarget {}
);

impl SidebarTarget {
    fn new() -> Retained<Self> {
        let mtm = MainThreadMarker::new().expect("sidebar is on the main thread");
        let this = mtm.alloc::<Self>().set_ivars(());
        // SAFETY: The allocated object is initialized exactly once.
        unsafe { msg_send![super(this), init] }
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> NSRect {
    NSRect::new(
        NSPoint::new(x.into(), y.into()),
        NSSize::new(w.max(0.).into(), h.max(0.).into()),
    )
}

fn symbol(name: &str) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)
}

impl Favicon {
    pub(super) fn image(&self) -> Option<Retained<NSImage>> {
        let size = usize::try_from(self.width)
            .ok()?
            .checked_mul(usize::try_from(self.height).ok()?)?
            .checked_mul(4)?;
        if size == 0 || self.bytes.len() != size {
            return None;
        }
        // SAFETY: A null planes pointer requests storage owned by AppKit.
        // Dimensions and row size match the validated RGBA input.
        let bitmap = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(), std::ptr::null_mut(),
                self.width as isize, self.height as isize, 8, 4, true, false,
                NSDeviceRGBColorSpace, NSBitmapFormat::AlphaNonpremultiplied,
                (self.width * 4) as isize, 32,
            )
        }?;
        let data = bitmap.bitmapData();
        if data.is_null() || bitmap.bytesPerRow() != (self.width * 4) as isize {
            return None;
        }
        // SAFETY: AppKit allocated at least one full, validated bitmap.
        unsafe { std::ptr::copy_nonoverlapping(self.bytes.as_ptr(), data, size) };
        let image = NSImage::initWithSize(
            NSImage::alloc(),
            NSSize::new(self.width.into(), self.height.into()),
        );
        image.addRepresentation(&bitmap);
        image.setSize(NSSize::new(18., 18.));
        Some(image)
    }
}

fn button(
    mtm: MainThreadMarker,
    frame: NSRect,
    title: &str,
    font: &NSFont,
    icon: Option<&NSImage>,
    action: SidebarAction,
) -> Retained<NSButton> {
    let view = NSButton::new(mtm);
    view.setFrame(frame);
    view.setBordered(false);
    view.setTitle(&NSString::from_str(title));
    view.setFont(Some(font));
    view.setAlignment(NSTextAlignment::Left);
    view.setToolTip(Some(&NSString::from_str(title)));
    view.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    if let Some(icon) = icon {
        view.setImage(Some(icon));
        view.setImagePosition(NSCellImagePosition::ImageLeading);
    }
    let (key, selector) = match action {
        SidebarAction::Shortcut(code) => (code as Id, sel!(roamShortcut:)),
        SidebarAction::Tab(k) => (k, sel!(roamTab:)),
        SidebarAction::Topic(k) => (k, sel!(roamTopic:)),
        SidebarAction::Favorite(k) => (k, sel!(roamFavorite:)),
        SidebarAction::Group(_)
        | SidebarAction::Menu(_)
        | SidebarAction::Rename(_)
        | SidebarAction::RenameGroup(_)
        | SidebarAction::Drop(..)
        | SidebarAction::Reading
        | SidebarAction::ReadingItem(_) => {
            unreachable!("outline actions are dispatched by the outline")
        }
    };
    view.setTag(key as isize);
    // SAFETY: The thread-local target outlives every view, and each selector
    // accepts an NSButton sender.
    TARGET.with(|target| unsafe {
        view.setTarget(Some(target));
        view.setAction(Some(selector));
    });
    view
}

impl Window {
    /// Drain native accessibility and start-page actions.
    pub(in crate::browser) fn drain_sidebar(&mut self, tx: &mut Tx) -> bool {
        let actions = ACTIONS.with(|q| std::mem::take(&mut *q.borrow_mut()));
        let changed = !actions.is_empty() | self.drain_start(tx) | self.drain_favorites(tx);
        for action in actions {
            match action {
                SidebarAction::Shortcut(code) => self.command(code, tx),
                SidebarAction::Tab(key) => self.tab_action(96, key, tx),
                SidebarAction::Topic(key) => self.ws.side.topics.toggle(key),
                SidebarAction::Group(key) => {
                    if let Some(group) = self.ws.side.groups.iter_mut().find(|g| g.id == key) {
                        group.collapsed = !group.collapsed;
                        self.ws.persist();
                    }
                }
                SidebarAction::Menu(row) => self.show_menu(row),
                SidebarAction::Rename(key) => {
                    if let Some(i) = self.ws.index(key) {
                        self.activate(i, tx);
                        self.sidebar_command(35, tx);
                    }
                }
                SidebarAction::RenameGroup(key) => {
                    if let Some(name) = self.ws.group(key).map(|g| g.name.clone()) {
                        self.prompt(Editor::Rename(key), &name);
                    }
                }
                SidebarAction::Drop(src, dst) => {
                    self.ws.reorder(src, dst);
                    self.ws.persist();
                }
                SidebarAction::Reading => super::reading::toggle_expanded(),
                SidebarAction::ReadingItem(id) => self.open_reading_item(id, tx),
                SidebarAction::Favorite(key) => {
                    if let Some(url) = self
                        .ws
                        .index(key)
                        .and_then(|i| self.ws.link(&self.ws.tabs[i]))
                        .map(|link| link.url)
                    {
                        self.submit(&url, tx);
                    }
                }
            }
        }
        changed
    }

    /// Render the start page in the window's flipped content canvas.
    pub(in crate::browser) fn render_sidebar(&self, root: &NSView, w: f32, h: f32, start: bool) {
        let mtm = MainThreadMarker::new().expect("sidebar is on the main thread");
        let mut start_offset = 0.;
        for view in root.subviews().iter() {
            if let Some(scroll) = view.downcast_ref::<objc2_app_kit::NSScrollView>()
                && let Some(doc) = scroll.documentView()
            {
                let visible = doc.visibleRect();
                start_offset = if doc.isFlipped() {
                    visible.origin.y
                } else {
                    doc.bounds().size.height - visible.origin.y - visible.size.height
                };
            }
            view.removeFromSuperview();
        }
        if start {
            self.render_start(root, w, h, start_offset, mtm);
        }
        self.render_favorites(root, w, mtm);
    }

    /// The split controller supplies the sidebar's local, flipped content bounds.
    pub(in crate::browser) fn render_rail(&self, root: &NSView, width: f32, area_height: f32) {
        outline::render(self, root, width, area_height);
    }
}
