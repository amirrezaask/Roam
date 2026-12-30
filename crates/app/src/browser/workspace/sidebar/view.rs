use super::*;
use crate::browser::preferences::Color;
use objc2::{
    AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, sel,
};
use objc2_app_kit::{NSAccessibility, NSAccessibilityCustomAction};
use objc2_app_kit::{
    NSBitmapFormat, NSBitmapImageRep, NSBox, NSBoxType, NSButton, NSColor, NSDeviceRGBColorSpace,
    NSFont, NSImage, NSImageScaling, NSImageView, NSTextAlignment, NSTextField, NSTitlePosition,
    NSView,
};
use objc2_foundation::NSArray;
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

#[derive(Clone, Copy)]
enum SidebarCommand {
    Press(SidebarAction),
    TabMenu(Id),
    Options,
    Close(Id),
}
thread_local! {
    static ACTIONS: RefCell<Vec<SidebarCommand>> = const { RefCell::new(Vec::new()) };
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
            ACTIONS.with(|q| q.borrow_mut().push(SidebarCommand::Press(SidebarAction::Tab(sender.tag() as Id))));
        }

        #[unsafe(method(roamTopic:))]
        fn topic(&self, sender: &NSButton) {
            ACTIONS.with(|q| q.borrow_mut().push(SidebarCommand::Press(SidebarAction::Topic(sender.tag() as Id))));
        }

        #[unsafe(method(roamFavorite:))]
        fn favorite(&self, sender: &NSButton) {
            ACTIONS.with(|q| q.borrow_mut().push(SidebarCommand::Press(SidebarAction::Favorite(sender.tag() as Id))));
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

// Preserve the original twenty-point tab outlines, including the page
// icon used when Chromium has no favicon for a document.
fn tab_image(name: &'static str) -> Option<Retained<NSImage>> {
    use objc2_app_kit::{NSBezierPath, NSLineCapStyle, NSLineJoinStyle};
    if !matches!(
        name,
        "star" | "pin.fill" | "globe" | "terminal" | "sparkles"
    ) {
        return symbol(name);
    }
    let draw = block2::RcBlock::new(move |_: NSRect| {
        let path = NSBezierPath::new();
        let p = NSPoint::new;
        path.setLineWidth(1.6);
        path.setLineCapStyle(NSLineCapStyle::Round);
        path.setLineJoinStyle(NSLineJoinStyle::Round);
        let polygon = |points: &[(f64, f64)]| {
            path.moveToPoint(p(points[0].0, points[0].1));
            for &(x, y) in &points[1..] {
                path.lineToPoint(p(x, y));
            }
            path.closePath();
        };
        match name {
            "star" => polygon(&[
                (10., 2.),
                (12.5, 7.),
                (18., 8.),
                (14., 12.),
                (15., 18.),
                (10., 15.),
                (5., 18.),
                (6., 12.),
                (2., 8.),
                (7.5, 7.),
            ]),
            "pin.fill" => {
                polygon(&[
                    (7., 3.),
                    (13., 3.),
                    (12., 8.),
                    (16., 12.),
                    (4., 12.),
                    (8., 8.),
                ]);
                path.moveToPoint(p(10., 12.));
                path.lineToPoint(p(10., 18.));
            }
            "sparkles" => {
                for (x, y, r) in [(8., 11., 6.), (15., 5., 3.5)] {
                    path.moveToPoint(p(x, y - r));
                    for (dx, dy) in [(r, 0.), (0., r), (-r, 0.), (0., -r)] {
                        path.curveToPoint_controlPoint(
                            p(x + dx, y + dy),
                            p(x + 0.14 * (dx + dy), y + 0.14 * (dy - dx)),
                        );
                    }
                    path.closePath();
                }
            }
            _ => {
                path.appendBezierPathWithRoundedRect_xRadius_yRadius(
                    rect(2., 3., 16., 14.),
                    2.,
                    2.,
                );
                if name == "terminal" {
                    path.moveToPoint(p(5.5, 7.));
                    path.lineToPoint(p(8.5, 10.));
                    path.lineToPoint(p(5.5, 13.));
                    path.moveToPoint(p(10.5, 13.));
                    path.lineToPoint(p(14.5, 13.));
                } else {
                    path.moveToPoint(p(2., 7.));
                    path.lineToPoint(p(18., 7.));
                }
            }
        }
        NSColor::blackColor().setStroke();
        path.stroke();
        objc2::runtime::Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(20., 20.), true, &draw);
    image.setTemplate(true);
    Some(image)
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

fn plate(
    root: &NSView,
    mtm: MainThreadMarker,
    frame: NSRect,
    color: &NSColor,
    radius: f64,
) -> Retained<NSBox> {
    let box_view = NSBox::new(mtm);
    box_view.setBoxType(NSBoxType::Custom);
    box_view.setTitlePosition(NSTitlePosition::NoTitle);
    box_view.setBorderWidth(0.);
    box_view.setCornerRadius(radius);
    box_view.setFillColor(color);
    box_view.setFrame(frame);
    root.addSubview(&box_view);
    box_view
}

fn label(
    root: &NSView,
    frame: NSRect,
    title: &str,
    font: &NSFont,
    color: Color,
    align: NSTextAlignment,
) {
    let text = NSTextField::labelWithString(&NSString::from_str(title), root.mtm());
    text.setFrame(frame);
    text.setFont(Some(font));
    text.setTextColor(Some(&color.ns()));
    text.setAlignment(align);
    text.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
    root.addSubview(&text);
}

fn button(root: &NSView, frame: NSRect, title: &str, action: SidebarAction, selected: bool) {
    let view = NSButton::new(root.mtm());
    view.setFrame(frame);
    view.setBordered(false);
    view.setTitle(&NSString::from_str(""));
    let name = NSString::from_str(title);
    view.setToolTip(Some(&name));
    view.setAccessibilityLabel(Some(&name));
    if let SidebarAction::Tab(key) = action {
        view.setAccessibilitySelected(selected);
        let actions = [
            ("Tab Actions…", SidebarCommand::TabMenu(key)),
            ("Sidebar Options…", SidebarCommand::Options),
            ("Close Tab", SidebarCommand::Close(key)),
        ]
        .map(|(name, command)| {
            let handler = block2::RcBlock::new(move || {
                if MainThreadMarker::new().is_none() {
                    return objc2::runtime::Bool::NO;
                }
                ACTIONS.with_borrow_mut(|q| q.push(command));
                objc2::runtime::Bool::YES
            });
            NSAccessibilityCustomAction::initWithName_handler(
                NSAccessibilityCustomAction::alloc(),
                &NSString::from_str(name),
                Some(&handler),
            )
        });
        view.setAccessibilityCustomActions(Some(&NSArray::from_retained_slice(&actions)));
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
                SidebarCommand::TabMenu(key) => self.tab_action(97, key, tx),
                SidebarCommand::Close(key) => self.tab_action(98, key, tx),
                SidebarCommand::Options => self.show_menu(Row::Options),
                SidebarCommand::Press(SidebarAction::Tab(key)) => self.tab_action(96, key, tx),
                SidebarCommand::Press(SidebarAction::Topic(key)) => self.ws.side.topics.toggle(key),
                SidebarCommand::Press(SidebarAction::Favorite(key)) => {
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
        HOVER.with_borrow_mut(Vec::clear);
        let old = root.subviews();
        for view in old.iter() {
            view.removeFromSuperview();
        }
        let ws = &self.ws;
        let theme = ws.prefs.theme();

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
            let drag = ws.side.preview_order(visible);
            let height = ws.prefs.row().min(37.);
            let mut rows: Vec<_> = visible.iter().copied().enumerate().collect();
            rows.sort_by_key(|(_, r)| drag.is_some_and(|(source, _, _)| source == *r));
            for (i, row) in rows {
                let left = x + ROW_INSET;
                let lifted = drag.filter(|(source, _, _)| *source == row);
                let y = lifted.map_or_else(
                    || ws.row_y(i),
                    |(_, from, delta)| {
                        (ws.row_y(from) + delta)
                            .clamp(area.y, (h - RAIL_PADDING - height).max(area.y))
                    },
                );
                let center = y + (height / 2.).round();
                let mut accessory = String::new();
                let mut indent = 10.;
                let mut tile = false;
                let mut backing = false;
                let mut tint = theme.text_secondary;
                let heading = matches!(row, Row::Heading(_));
                let topic = matches!(row, Row::Topic(_));
                let (title, icon, selected, action) = match row {
                    Row::Heading(name) => (name.to_owned(), None, false, None),
                    Row::Tab(k) => {
                        let Some(t) = ws.index(k).map(|i| &ws.tabs[i]) else {
                            continue;
                        };
                        let ic = ws.tab_icon(t);
                        let favicon = ic.favicon.and_then(|id| ws.side.icons.get(&id));
                        tile = favicon.is_some();
                        backing = ws.prefs.dark && favicon.is_some_and(|f| f.dark);
                        if let Some(g) = t.visible_group().and_then(|id| ws.group(id)) {
                            indent = 30.;
                            tint = ws.prefs.tile_color(g.color).alpha(0.82);
                        }
                        if t.ids().count() > 1 {
                            accessory = t.ids().count().to_string();
                        }
                        let image = favicon
                            .and_then(Favicon::image)
                            .or_else(|| tab_image(ic.symbol));
                        (ws.label(t), image, k == active, Some(SidebarAction::Tab(k)))
                    }
                    Row::Topic(k) => {
                        let Some(g) = ws.side.topics.header(k) else {
                            continue;
                        };
                        accessory = g.keys.len().to_string();
                        indent = 12.;
                        (
                            g.name.clone(),
                            symbol(if g.suggested {
                                "plus"
                            } else if g.collapsed {
                                "chevron.right"
                            } else {
                                "chevron.down"
                            }),
                            g.collapsed && g.keys.contains(&active),
                            Some(SidebarAction::Topic(k)),
                        )
                    }
                    Row::Group(k) => {
                        let Some(g) = ws.group(k) else { continue };
                        tint = ws.prefs.tile_color(g.color);
                        indent = 26.;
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
                let frame = rect(left, y, width - 2. * ROW_INSET, height);
                let fill = |hover| {
                    if lifted.is_some() {
                        theme.control_off
                    } else if ws.side.target == Some(row)
                        && !(drag.is_some() && matches!(row, Row::Tab(_)))
                    {
                        ws.prefs.accent().alpha(0.24)
                    } else if selected {
                        if ws.prefs.dark {
                            theme.text.alpha(if hover { 0.16 } else { 0.12 })
                        } else {
                            Color::srgb(0xffffff).alpha(if hover { 0.94 } else { 0.76 })
                        }
                    } else if topic {
                        theme.text.alpha(if hover {
                            0.16
                        } else if ws.prefs.dark {
                            0.11
                        } else {
                            0.085
                        })
                    } else {
                        theme.text.alpha(if hover { 0.055 } else { 0. })
                    }
                };
                if !heading {
                    let bg = plate(root, mtm, frame, &fill(false).ns(), f64::from(height / 2.));
                    if selected || lifted.is_some() {
                        let shadow = objc2_app_kit::NSShadow::new();
                        shadow.setShadowOffset(NSSize::new(0., -1.));
                        shadow.setShadowBlurRadius(3.);
                        shadow.setShadowColor(Some(&Color::srgb(0).alpha(0.045).ns()));
                        bg.setWantsLayer(true);
                        bg.setShadow(Some(&shadow));
                        bg.setBorderWidth(1.);
                        bg.setBorderColor(
                            &Color::srgb(0)
                                .alpha(if ws.prefs.dark { 0.58 } else { 0.13 })
                                .ns(),
                        );
                    }
                    track(bg, fill(false), fill(true));
                }
                if let Some(image) = icon {
                    let size = if topic {
                        12.
                    } else if backing {
                        18.
                    } else {
                        20.
                    };
                    let ix = if topic { width - 38. } else { indent };
                    if backing {
                        plate(
                            root,
                            mtm,
                            rect(left + ix, center - 10., 20., 20.),
                            &NSColor::whiteColor(),
                            4.,
                        );
                    }
                    let view = NSImageView::new(mtm);
                    view.setFrame(rect(
                        left + ix + if backing { 1. } else { 0. },
                        center - size / 2.,
                        size,
                        size,
                    ));
                    view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
                    view.setImage(Some(&image));
                    if !tile {
                        view.setContentTintColor(Some(&tint.ns()));
                    }
                    root.addSubview(&view);
                    if !topic {
                        indent += 28.;
                    }
                }
                let reserve = if matches!(row, Row::Tab(_)) {
                    24.
                } else if topic {
                    14.
                } else {
                    0.
                };
                let weight = if heading || topic {
                    600
                } else if selected || ws.prefs.dark {
                    500
                } else {
                    400
                };
                let font = ws.prefs.shell_font(
                    if heading {
                        11.5
                    } else {
                        ws.prefs.look.size.into()
                    },
                    weight,
                );
                let color = if heading || row == Row::Add {
                    theme.text_secondary
                } else {
                    theme.text.alpha(if selected && !ws.prefs.dark {
                        0.72
                    } else {
                        0.86
                    })
                };
                label(
                    root,
                    rect(
                        left + indent - 2.,
                        center - if heading { 7. } else { 8. },
                        width - indent - reserve - if accessory.is_empty() { 28. } else { 54. },
                        height / 2. + 8.,
                    ),
                    &title,
                    &font,
                    color,
                    NSTextAlignment::Left,
                );
                if !accessory.is_empty() {
                    label(
                        root,
                        rect(left + width - reserve - 65., center - 8., 32., 18.),
                        &accessory,
                        &ws.prefs.shell_font(12., 500),
                        theme.text_secondary,
                        NSTextAlignment::Right,
                    );
                }
                if let Some(action) = action {
                    button(root, frame, &title, action, selected);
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
                let private = browser_engine::private_window();
                label(
                    root,
                    rect(left, center - 28., width, 60.),
                    if private { "Private Browsing" } else { "Roam" },
                    &ws.prefs.shell_font(if private { 27. } else { 42. }, 600),
                    theme.text,
                    NSTextAlignment::Center,
                );
            } else {
                let x = left + ((width - favorites.len() as f32 * 94.) / 2.).round();
                let top = (center - 48.).max(ws.chrome_height() + 40.);
                label(
                    root,
                    rect(x + 9., top - 35., width.min(200.), 30.),
                    "Favorites",
                    &ws.prefs.shell_font(21., 600),
                    theme.text,
                    NSTextAlignment::Left,
                );
                for (i, (key, title, url)) in favorites.into_iter().enumerate() {
                    let x = x + i as f32 * 94.;
                    let color = ws.prefs.tile_color(key);
                    let bg = plate(
                        root,
                        mtm,
                        rect(x + 11., top, 72., 72.),
                        &color.alpha(0.16).ns(),
                        17.,
                    );
                    track(bg, color.alpha(0.16), color.alpha(0.25));
                    let initial = title
                        .chars()
                        .find(|c| c.is_alphanumeric())
                        .unwrap_or('★')
                        .to_uppercase()
                        .collect::<String>();
                    label(
                        root,
                        rect(x, top + 14., 94., 48.),
                        &initial,
                        &ws.prefs.shell_font(34., 500),
                        color,
                        NSTextAlignment::Center,
                    );
                    label(
                        root,
                        rect(x + 3., top + 78., 88., 18.),
                        &title,
                        &ws.prefs.shell_font(12., 400),
                        theme.text,
                        NSTextAlignment::Center,
                    );
                    button(
                        root,
                        rect(x, top, 94., 100.),
                        &format!("{title} · {url}"),
                        SidebarAction::Favorite(key),
                        false,
                    );
                }
            }
        }
    }

    pub(in crate::browser) fn update_hover(&self, root: &NSView) {
        let Some(window) = root.window() else { return };
        let point = root.convertPoint_fromView(window.mouseLocationOutsideOfEventStream(), None);
        let duration = self.duration();
        HOVER.with_borrow_mut(|views| {
            for hover in views {
                let frame = hover.view.frame();
                let inside = point.x >= frame.origin.x
                    && point.x < frame.origin.x + frame.size.width
                    && point.y >= frame.origin.y
                    && point.y < frame.origin.y + frame.size.height;
                hover.update(inside, duration);
            }
        });
    }
}

struct Hover {
    view: Retained<NSBox>,
    idle: Color,
    over: Color,
    inside: bool,
    start: std::time::Instant,
    from: f32,
    progress: f32,
}

impl Hover {
    fn update(&mut self, inside: bool, duration: f32) {
        let target = if inside { 1. } else { 0. };
        if self.inside != inside {
            self.inside = inside;
            self.from = self.progress;
            self.start = std::time::Instant::now();
        }
        if self.progress == target {
            return;
        }
        let seconds = duration * if inside { 0.42 } else { 0.62 };
        let fraction = if seconds > 0. {
            (self.start.elapsed().as_secs_f32() / seconds).min(1.)
        } else {
            1.
        };
        self.progress = target + (self.from - target) * (1. - fraction).powi(3);
        let color = self
            .idle
            .ns()
            .blendedColorWithFraction_ofColor(self.progress.into(), &self.over.ns());
        if let Some(color) = color {
            self.view.setFillColor(&color);
        }
    }
}
thread_local! {
    static HOVER:RefCell<Vec<Hover>>=const{RefCell::new(Vec::new())};
}
fn track(view: Retained<NSBox>, idle: Color, over: Color) {
    HOVER.with_borrow_mut(|v| {
        v.push(Hover {
            view,
            idle,
            over,
            inside: false,
            start: std::time::Instant::now(),
            from: 0.,
            progress: 0.,
        })
    });
}
