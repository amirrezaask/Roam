use super::*;
use objc2::{
    AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, sel,
};
use objc2_app_kit::{
    NSBitmapFormat, NSBitmapImageRep, NSBox, NSBoxType, NSButton, NSCellImagePosition, NSColor,
    NSDeviceRGBColorSpace, NSFont, NSImage, NSTextAlignment, NSTextField, NSTitlePosition, NSView,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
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
    root: &NSView,
    mtm: MainThreadMarker,
    frame: NSRect,
    title: &str,
    font: &NSFont,
    icon: Option<&NSImage>,
    action: SidebarAction,
) {
    let view = NSButton::new(mtm);
    view.setFrame(frame);
    view.setBordered(false);
    view.setTitle(&NSString::from_str(title));
    view.setFont(Some(font));
    view.setAlignment(NSTextAlignment::Left);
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
    root.addSubview(&view);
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
            plate(root, mtm, rect(x, area.y, width, area.h), &tint.ns(), 0.);
            let mut rows = ws.rows();
            let limit = ws.capacity();
            let offset = ws.side.offset.get().min(rows.len().saturating_sub(limit));
            ws.side.offset.set(offset);
            let end = rows.len().min(offset + limit);
            let visible = &mut rows[offset..end];
            let _ = ws.side.preview_order(visible);
            let height = ws.prefs.row().min(37.);
            for (i, &row) in visible.iter().enumerate() {
                let y = ws.row_y(i);
                let (title, icon, selected, action) = match row {
                    Row::Heading(name) => {
                        let label = NSTextField::new(mtm);
                        label.setFrame(rect(x + 17., y + 5., width - 34., height - 8.));
                        label.setStringValue(&NSString::from_str(name));
                        label.setEditable(false);
                        label.setSelectable(false);
                        label.setBordered(false);
                        label.setDrawsBackground(false);
                        label.setFont(Some(&NSFont::boldSystemFontOfSize(11.5)));
                        label.setTextColor(Some(&theme.text_secondary.ns()));
                        root.addSubview(&label);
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
                    _ => continue,
                };
                if selected || matches!(row, Row::Topic(_)) {
                    plate(
                        root,
                        mtm,
                        rect(x + ROW_INSET, y, width - 2. * ROW_INSET, height),
                        &theme.text.alpha(if selected { 0.13 } else { 0.08 }).ns(),
                        f64::from(height / 2.),
                    );
                }
                if let Some(action) = action {
                    button(
                        root,
                        mtm,
                        rect(x + 16., y, width - 32., height),
                        &title,
                        &font,
                        icon.as_deref(),
                        action,
                    );
                } else {
                    let label = NSTextField::new(mtm);
                    label.setFrame(rect(x + 30., y + 5., width - 45., height - 8.));
                    label.setStringValue(&NSString::from_str(&title));
                    label.setEditable(false);
                    label.setSelectable(false);
                    label.setBordered(false);
                    label.setDrawsBackground(false);
                    label.setFont(Some(&font));
                    root.addSubview(&label);
                }
            }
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
                    button(
                        root,
                        mtm,
                        rect(x + 11., top, 72., 72.),
                        &initial,
                        &NSFont::systemFontOfSize(34.),
                        None,
                        SidebarAction::Favorite(key),
                    );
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
