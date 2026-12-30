use super::*;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained, runtime::ProtocolObject, sel,
};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSBitmapFormat, NSBitmapImageRep, NSBox, NSBoxType, NSButton,
    NSCellImagePosition, NSColor, NSControlTextEditingDelegate, NSDeviceRGBColorSpace, NSFont,
    NSImage, NSLineBreakMode, NSTableCellView, NSTableColumn, NSTableView, NSTableViewDataSource,
    NSTableViewDelegate, NSTableViewStyle, NSTextAlignment, NSTextField, NSTitlePosition, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectView,
};
use objc2_foundation::{NSIndexSet, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use std::cell::RefCell;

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
    fn image(&self) -> Option<Retained<NSImage>> {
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

// The workspace owns scrolling, reordering and tab identity. The source list
// presents its visible slice, using the same row pitch as the drag hit tests.
#[derive(Default)]
struct SourceRows {
    cells: Vec<(Retained<NSView>, Option<Id>)>,
    selected: Option<usize>,
}

define_class!(
    // SAFETY: The table owns its visible cells on the AppKit thread. AppKit's
    // delegate and data source references are weak.
    #[unsafe(super(NSTableView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = SourceRows]
    struct TabList;

    // SAFETY: NSTableView inherits NSObject's protocol implementation.
    unsafe impl NSObjectProtocol for TabList {}
    // SAFETY: The list has no editable text and uses the default callbacks.
    unsafe impl NSControlTextEditingDelegate for TabList {}
    // SAFETY: Both callbacks read the same immutable snapshot of rows.
    unsafe impl NSTableViewDataSource for TabList {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn row_count(&self, _: &NSTableView) -> isize {
            self.ivars().cells.len() as isize
        }
    }
    // SAFETY: AppKit receives a retained view for each valid row.
    unsafe impl NSTableViewDelegate for TabList {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn cell(
            &self,
            _: &NSTableView,
            _: Option<&NSTableColumn>,
            row: isize,
        ) -> Option<Retained<NSView>> {
            self.ivars()
                .cells
                .get(row as usize)
                .map(|(view, _)| view.clone())
        }
        #[unsafe(method(tableView:shouldSelectRow:))]
        fn selectable(&self, _: &NSTableView, row: isize) -> bool {
            self.ivars()
                .cells
                .get(row as usize)
                .is_some_and(|(_, tab)| tab.is_some())
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_changed(&self, _: &objc2_foundation::NSNotification) {
            let Ok(index) = usize::try_from(self.selectedRow()) else {
                return;
            };
            // Restoring the active tab during rendering must not trigger navigation.
            if Some(index) != self.ivars().selected
                && let Some((_, Some(id))) = self.ivars().cells.get(index)
            {
                ACTIONS.with(|q| q.borrow_mut().push(SidebarAction::Tab(*id)));
            }
        }
    }
);

impl SourceRows {
    fn install(self, parent: &NSView, frame: NSRect, pitch: f64, mtm: MainThreadMarker) {
        let selected = self.selected;
        let alloc = TabList::alloc(mtm).set_ivars(self);
        // SAFETY: Initialize the allocated NSTableView subclass with the visible sidebar bounds.
        let table: Retained<TabList> = unsafe { msg_send![super(alloc), initWithFrame: frame] };
        table.setStyle(NSTableViewStyle::SourceList);
        table.setBackgroundColor(&NSColor::clearColor());
        table.setUsesAutomaticRowHeights(false);
        table.setIntercellSpacing(NSSize::ZERO);
        table.setRowHeight(pitch);
        table.setAllowsMultipleSelection(false);
        table.setAllowsEmptySelection(true);
        let column = NSTableColumn::initWithIdentifier(
            NSTableColumn::alloc(mtm),
            &NSString::from_str("Tabs"),
        );
        column.setWidth(frame.size.width - 16.);
        table.addTableColumn(&column);
        // SAFETY: The delegate and data source are the table itself and cannot
        // disappear before it. The table has a single, headerless column.
        unsafe {
            let _: () = msg_send![&*table, setHeaderView: None::<&NSObject>];
            table.setDataSource(Some(ProtocolObject::from_ref(&*table)));
            table.setDelegate(Some(ProtocolObject::from_ref(&*table)));
        }
        parent.addSubview(&table);
        table.reloadData();
        table.sizeLastColumnToFit();
        debug_assert_eq!(table.numberOfRows() as usize, table.ivars().cells.len());
        if let Some(index) = selected {
            table.selectRowIndexes_byExtendingSelection(
                &NSIndexSet::indexSetWithIndex(index),
                false,
            );
            debug_assert_eq!(table.selectedRow(), index as isize);
        }
    }
}

fn plate(root: &NSView, mtm: MainThreadMarker, frame: NSRect, color: &NSColor, radius: f64) {
    let box_view = NSBox::new(mtm);
    box_view.setBoxType(NSBoxType::Custom);
    box_view.setTitlePosition(NSTitlePosition::NoTitle);
    box_view.setBorderWidth(0.);
    box_view.setCornerRadius(radius);
    box_view.setFillColor(color);
    box_view.setFrame(frame);
    root.addSubview(&box_view);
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
        SidebarAction::Tab(k) => (k, sel!(roamTab:)),
        SidebarAction::Topic(k) => (k, sel!(roamTopic:)),
        SidebarAction::Favorite(k) => (k, sel!(roamFavorite:)),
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
        let changed = !actions.is_empty();
        for action in actions {
            match action {
                SidebarAction::Tab(key) => self.tab_action(96, key, tx),
                SidebarAction::Topic(key) => self.ws.side.topics.toggle(key),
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

    /// The root is a flipped, dedicated AppKit view below the native pane hosts.
    pub(in crate::browser) fn render_sidebar(&self, root: &NSView, w: f32, h: f32, start: bool) {
        let mtm = MainThreadMarker::new().expect("sidebar is on the main thread");
        let old = root.subviews();
        for view in old.iter() {
            view.removeFromSuperview();
        }
        let ws = &self.ws;
        let theme = ws.prefs.theme();
        let font = ws.prefs.font(f64::from(ws.prefs.look.size));
        let active = ws.displayed().key;

        if ws.vertical_tabs() && ws.side.visible {
            let width = ws.side.width(w);
            let x = if ws.side.right() { w - width } else { 0. };
            let area = ws.area.get();
            let tint = theme.text.alpha(f32::from(ws.prefs.look.tint) / 100.);
            let bounds = rect(x, area.y, width, area.h);
            let material =
                NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), bounds);
            material.setMaterial(NSVisualEffectMaterial::Sidebar);
            material.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
            root.addSubview(&material);
            plate(root, mtm, bounds, &tint.ns(), 0.);
            let mut list = SourceRows::default();
            let mut rows = ws.rows();
            let limit = ws.capacity();
            let offset = ws.side.offset.get().min(rows.len().saturating_sub(limit));
            ws.side.offset.set(offset);
            let end = rows.len().min(offset + limit);
            let visible = &mut rows[offset..end];
            let _ = ws.side.preview_order(visible);
            let height = ws.prefs.row();
            for (i, &row) in visible.iter().enumerate() {
                let cell = rect(0., 0., width - 2. * ROW_INSET, height);
                let (title, icon, selected, action) = match row {
                    Row::Heading(name) => {
                        let label = NSTextField::labelWithString(&NSString::from_str(name), mtm);
                        label.setFrame(cell);
                        label.setFont(Some(&NSFont::systemFontOfSize_weight(11.5, 0.3)));
                        label.setTextColor(Some(&theme.text_secondary.ns()));
                        list.cells.push((label.into_super().into_super(), None));
                        continue;
                    }
                    Row::Tab(k) => {
                        let Some(t) = ws.index(k).map(|i| &ws.tabs[i]) else {
                            continue;
                        };
                        let icon = ws.tab_icon(t);
                        let image = icon
                            .favicon
                            .and_then(|id| ws.side.icons.get(&id))
                            .and_then(Favicon::image)
                            .or_else(|| symbol(icon.symbol));
                        (ws.label(t), image, k == active, Some(SidebarAction::Tab(k)))
                    }
                    Row::Topic(k) => {
                        let Some(g) = ws.side.topics.header(k) else {
                            continue;
                        };
                        let name = if g.suggested {
                            "plus"
                        } else if g.collapsed {
                            "chevron.right"
                        } else {
                            "chevron.down"
                        };
                        (
                            format!("{}  {}", g.name, g.keys.len()),
                            symbol(name),
                            g.collapsed && g.keys.contains(&active),
                            Some(SidebarAction::Topic(k)),
                        )
                    }
                    Row::Group(k) => {
                        let Some(g) = ws.group(k) else { continue };
                        (
                            g.name.clone(),
                            symbol(ICONS[g.icon % ICONS.len()]),
                            g.collapsed && ws.displayed().group == Some(k),
                            None,
                        )
                    }
                    Row::Add => ("New Group".into(), symbol("plus"), false, None),
                    _ => {
                        list.cells.push((NSView::new(mtm), None));
                        continue;
                    }
                };
                if selected {
                    list.selected = Some(i);
                }
                if let Some(action) = action {
                    let container =
                        NSTableCellView::initWithFrame(NSTableCellView::alloc(mtm), cell);
                    let content = rect(4., 0., width - 2. * ROW_INSET - 34., height);
                    let control = button(mtm, content, &title, &font, icon.as_deref(), action);
                    control.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
                    container.addSubview(&control);
                    if matches!(row, Row::Topic(_)) {
                        control.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
                    }
                    let tab = if let SidebarAction::Tab(id) = action {
                        Some(id)
                    } else {
                        None
                    };
                    list.cells.push((container.into_super(), tab));
                } else {
                    let label = NSTextField::labelWithString(&NSString::from_str(&title), mtm);
                    label.setFont(Some(&font));
                    list.cells.push((label.into_super().into_super(), None));
                }
            }
            list.install(
                root,
                rect(x, ws.row_y(0), width, height * visible.len() as f32),
                f64::from(height),
                mtm,
            );
        }

        if start {
            let (left, width) = ws.home_rect(w);
            let center = (h - ws.chrome_height()) * 0.39 + ws.chrome_height();
            let columns = ((width - 40.) / 94.).floor().clamp(1., 8.) as usize;
            let favorites: Vec<_> = ws
                .tabs
                .iter()
                .filter(|t| t.favorite && t.key != active)
                .filter_map(|t| Some((t.key, ws.label(t), ws.link(t)?.url)))
                .filter(|(_, _, url)| url != HOME)
                .take(columns)
                .collect();
            if favorites.is_empty() {
                let title = NSTextField::new(mtm);
                title.setFrame(rect(left, center - 30., width, 60.));
                title.setStringValue(&NSString::from_str(if browser_engine::private_window() {
                    "Private Browsing"
                } else {
                    "Roam"
                }));
                title.setFont(Some(&NSFont::boldSystemFontOfSize(
                    if browser_engine::private_window() {
                        27.
                    } else {
                        42.
                    },
                )));
                title.setTextColor(Some(&theme.text.ns()));
                title.setAlignment(NSTextAlignment::Center);
                title.setEditable(false);
                title.setSelectable(false);
                title.setBordered(false);
                title.setDrawsBackground(false);
                root.addSubview(&title);
            } else {
                let x = left + (width - favorites.len() as f32 * 94.) / 2.;
                let top = (center - 48.).max(ws.chrome_height() + 40.);
                let title = NSTextField::new(mtm);
                title.setFrame(rect(x + 11., top - 35., width.min(200.), 30.));
                title.setStringValue(&NSString::from_str("Favorites"));
                title.setFont(Some(&NSFont::boldSystemFontOfSize(21.)));
                title.setTextColor(Some(&theme.text.ns()));
                title.setEditable(false);
                title.setSelectable(false);
                title.setBordered(false);
                title.setDrawsBackground(false);
                root.addSubview(&title);
                for (i, (key, label, _)) in favorites.into_iter().enumerate() {
                    let x = x + i as f32 * 94.;
                    plate(
                        root,
                        mtm,
                        rect(x + 11., top, 72., 72.),
                        &ws.prefs.accent().alpha(0.16).ns(),
                        17.,
                    );
                    let initial = label
                        .chars()
                        .find(|c| c.is_alphanumeric())
                        .unwrap_or('★')
                        .to_uppercase()
                        .collect::<String>();
                    let favorite = button(
                        mtm,
                        rect(x + 11., top, 72., 72.),
                        &initial,
                        &NSFont::systemFontOfSize(34.),
                        None,
                        SidebarAction::Favorite(key),
                    );
                    root.addSubview(&favorite);
                    let caption = NSTextField::new(mtm);
                    caption.setFrame(rect(x + 3., top + 78., 88., 18.));
                    caption.setStringValue(&NSString::from_str(&label));
                    caption.setFont(Some(&NSFont::systemFontOfSize(12.)));
                    caption.setTextColor(Some(&theme.text.ns()));
                    caption.setAlignment(NSTextAlignment::Center);
                    caption.setEditable(false);
                    caption.setSelectable(false);
                    caption.setBordered(false);
                    caption.setDrawsBackground(false);
                    root.addSubview(&caption);
                }
            }
        }
    }
}
