use super::*;
use objc2_app_kit::{
    NSBezelStyle, NSControlBorderShape, NSImageScaling, NSImageSymbolConfiguration, NSScrollView,
};

const PITCH: f32 = 106.;
const ROW: f32 = 118.;
const HEADER: f32 = 44.;

struct Tile {
    name: String,
    image: Option<Retained<NSImage>>,
    action: SidebarAction,
}

fn columns(width: f32) -> usize {
    ((width - 32.) / PITCH).floor().clamp(1., 8.) as usize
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

impl Window {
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
        let private = browser_engine::private_window();
        let active = ws.displayed().key;
        let mut tiles: Vec<_> = ws
            .tabs
            .iter()
            .filter(|t| {
                t.favorite && t.key != active && ws.link(t).is_some_and(|link| link.url != HOME)
            })
            .map(|t| Tile {
                name: ws.tab_title(t),
                image: ws
                    .tab_icon(t)
                    .favicon
                    .and_then(|id| ws.side.icons.get(&id))
                    .and_then(Favicon::image),
                action: SidebarAction::Favorite(t.key),
            })
            .collect();
        let heading = if tiles.is_empty() {
            for (name, icon, code) in [
                ("Bookmarks", "book", 58),
                ("History", "clock.arrow.circlepath", 59),
                ("Downloads", "arrow.down.circle", 61),
            ] {
                if private && code == 59 {
                    continue;
                }
                tiles.push(Tile {
                    name: name.into(),
                    image: symbol(icon),
                    action: SidebarAction::Shortcut(code),
                });
            }
            "Quick Links"
        } else {
            "Favorites"
        };

        let scroll =
            NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(left, top, width, height));
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        root.addSubview(&scroll);
        let width = scroll.contentSize().width as f32;
        let count = columns(width).min(tiles.len());
        let pitch = PITCH.min(width);
        let margin = (width - count as f32 * pitch) / 2.;
        let header = if private { HEADER + 36. } else { HEADER };
        let content = header + tiles.len().div_ceil(count) as f32 * ROW;
        let page = height.max(content + 48.);
        // The document uses AppKit's bottom-left coordinates, unlike the workspace canvas.
        let y = page - ((page - content) * 0.32).max(24.);
        let doc = NSView::initWithFrame(NSView::alloc(mtm), rect(0., 0., width, page));
        let side = 76_f32.min(pitch);
        let inset = if count == 1 {
            0.
        } else {
            margin + (pitch - side) / 2.
        };
        let title_width = width - 2. * inset;
        if private {
            let badge = label(
                mtm,
                "Private Browsing",
                rect(inset, y - 23., title_width, 22.),
                15.,
                0.3,
            );
            if count == 1 {
                badge.setAlignment(NSTextAlignment::Center);
            }
            badge.setTextColor(Some(&NSColor::secondaryLabelColor()));
            doc.addSubview(&badge);
        }
        let title = label(
            mtm,
            heading,
            rect(inset, y - header + 13., title_width, 30.),
            22.,
            0.4,
        );
        if count == 1 {
            title.setAlignment(NSTextAlignment::Center);
        }
        doc.addSubview(&title);
        for (i, tile) in tiles.into_iter().enumerate() {
            let x = margin + (i % count) as f32 * pitch;
            let y = y - header - (i / count) as f32 * ROW - side;
            let initial = tile
                .name
                .chars()
                .find(|c| c.is_alphanumeric())
                .unwrap_or('★')
                .to_uppercase()
                .collect::<String>();
            let control = button(
                mtm,
                rect(x + (pitch - side) / 2., y, side, side),
                &initial,
                &NSFont::systemFontOfSize_weight(28., 0.3),
                tile.image.as_deref(),
                tile.action,
            );
            control.setBordered(true);
            control.setBezelStyle(NSBezelStyle::Glass);
            control.setBorderShape(NSControlBorderShape::RoundedRectangle);
            control.setAlignment(NSTextAlignment::Center);
            if let Some(image) = &tile.image {
                if matches!(tile.action, SidebarAction::Shortcut(_)) {
                    control.setSymbolConfiguration(Some(
                        &NSImageSymbolConfiguration::configurationWithPointSize_weight(28., 0.),
                    ));
                    control.setContentTintColor(Some(&NSColor::controlAccentColor()));
                } else {
                    // Favicon::image creates a fresh image for this button.
                    image.setSize(NSSize::new(32., 32.));
                }
                control.setImagePosition(NSCellImagePosition::ImageOnly);
                control.setImageScaling(NSImageScaling::ScaleProportionallyDown);
            }
            let name = NSString::from_str(&tile.name);
            control.setToolTip(Some(&name));
            // SAFETY: NSButton implements the NSAccessibility label setter on the main thread.
            unsafe {
                let _: () = msg_send![&*control, setAccessibilityLabel: &*name];
            }
            doc.addSubview(&control);
            let caption = label(
                mtm,
                &tile.name,
                rect(x + 2., y - 25., pitch - 4., 19.),
                13.,
                0.,
            );
            caption.setAlignment(NSTextAlignment::Center);
            doc.addSubview(&caption);
        }
        scroll.setDocumentView(Some(&doc));
        let overflow = f64::from(page - height);
        doc.scrollPoint(NSPoint::new(0., overflow - offset.clamp(0., overflow)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
