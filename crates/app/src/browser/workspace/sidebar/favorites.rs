use super::*;
use objc2::{MainThreadOnly, define_class, msg_send, rc::Retained, sel};
use objc2_app_kit::{
    NSBox, NSBoxType, NSButton, NSCellImagePosition, NSColor, NSFont, NSImage, NSLineBreakMode,
    NSMenu, NSMenuItem, NSTextAlignment, NSTextField, NSTitlePosition, NSView,
};
use objc2_foundation::{MainThreadMarker, NSObject, NSObjectProtocol, NSPoint, NSSize, NSString};
use std::cell::RefCell;

const HEIGHT: f32 = 32.;
const GAP: f32 = 3.;
const OVERFLOW: f32 = 30.;
const INSET: f32 = 9.;

enum Entry {
    Tab { key: Id, title: String, url: String },
    Folder { title: String, links: Vec<Link> },
}

impl Entry {
    fn title(&self) -> &str {
        match self {
            Self::Tab { title, .. } | Self::Folder { title, .. } => title,
        }
    }
}

enum Action {
    Tab(Id),
    Url(String),
}

thread_local! {
    static ACTIONS: RefCell<Vec<Action>> = const { RefCell::new(Vec::new()) };
    static TARGET: Retained<FavoriteTarget> = FavoriteTarget::new();
}

define_class!(
    // SAFETY: This target is retained on the main thread for the lifetime of the app.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct FavoriteTarget;

    impl FavoriteTarget {
        #[unsafe(method(openFavoriteTab:))]
        fn open_tab(&self, sender: &NSButton) {
            ACTIONS.with(|q| q.borrow_mut().push(Action::Tab(sender.tag() as Id)));
        }

        #[unsafe(method(openFavoriteLink:))]
        fn open_link(&self, sender: &NSMenuItem) {
            if let Some(url) = sender.representedObject()
                .and_then(|object| object.downcast_ref::<NSString>().map(ToString::to_string))
            {
                ACTIONS.with(|q| q.borrow_mut().push(Action::Url(url)));
            }
        }

        #[unsafe(method(showFavoriteMenu:))]
        fn show_menu(&self, sender: &NSButton) {
            if let Some(menu) = sender.menu() {
                menu.popUpMenuPositioningItem_atLocation_inView(
                    None,
                    NSPoint::new(0., 0.),
                    Some(sender),
                );
            }
        }
    }

    unsafe impl NSObjectProtocol for FavoriteTarget {}
);

impl FavoriteTarget {
    fn new() -> Retained<Self> {
        let mtm = MainThreadMarker::new().expect("favorites bar is on the main thread");
        let this = mtm.alloc::<Self>().set_ivars(());
        // SAFETY: The allocated target is initialized exactly once.
        unsafe { msg_send![super(this), init] }
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> objc2_foundation::NSRect {
    objc2_foundation::NSRect::new(
        NSPoint::new(x.into(), y.into()),
        NSSize::new(w.max(0.).into(), h.max(0.).into()),
    )
}

// Reserve room for the overflow menu only when at least one entry does not fit.
fn visible_count(widths: &[f32], available: f32) -> usize {
    let total: f32 = widths.iter().sum::<f32>() + GAP * widths.len().saturating_sub(1) as f32;
    if total <= available {
        return widths.len();
    }
    let mut used = 0.;
    let mut count = 0;
    for &width in widths {
        let next = used + (if count == 0 { 0. } else { GAP }) + width;
        if next + GAP + OVERFLOW > available {
            break;
        }
        used = next;
        count += 1;
    }
    count
}

fn link_name(link: &Link) -> String {
    if !link.name.is_empty() {
        return link.name.clone();
    }
    Url::parse(&link.url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| link.url.clone())
}

fn add_link(menu: &NSMenu, title: &str, url: &str) {
    // SAFETY: The selector is implemented by FavoriteTarget, which is retained
    // in the thread-local TARGET for the lifetime of every menu item.
    let item = unsafe {
        menu.addItemWithTitle_action_keyEquivalent(
            &NSString::from_str(title),
            Some(sel!(openFavoriteLink:)),
            &NSString::from_str(""),
        )
    };
    let value = NSString::from_str(url);
    // SAFETY: The thread-local target implements openFavoriteLink: for the menu lifetime.
    TARGET.with(|target| unsafe {
        item.setTarget(Some(target));
        // The menu item retains the URL string.
        item.setRepresentedObject(Some(&value));
    });
}

fn add_entry(menu: &NSMenu, entry: &Entry) {
    match entry {
        Entry::Tab { title, url, .. } => add_link(menu, title, url),
        Entry::Folder { title, links } => {
            let mtm = MainThreadMarker::new().expect("favorites menu is on the main thread");
            let title = NSString::from_str(title);
            let folder = NSMenu::initWithTitle(NSMenu::alloc(mtm), &title);
            folder.setAutoenablesItems(false);
            for link in links {
                add_link(&folder, &link_name(link), &link.url);
            }
            // SAFETY: The folder item has no action and owns its submenu.
            let item = unsafe {
                menu.addItemWithTitle_action_keyEquivalent(&title, None, &NSString::from_str(""))
            };
            item.setSubmenu(Some(&folder));
        }
    }
}

fn menu_for(entries: &[Entry], mtm: MainThreadMarker) -> Retained<NSMenu> {
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Favorites"));
    menu.setAutoenablesItems(false);
    for entry in entries {
        add_entry(&menu, entry);
    }
    menu
}

fn control(title: &str, icon: Option<&NSImage>, mtm: MainThreadMarker) -> Retained<NSButton> {
    let button = NSButton::new(mtm);
    button.setBordered(false);
    button.setTitle(&NSString::from_str(title));
    button.setFont(Some(&NSFont::systemFontOfSize(12.)));
    button.setAlignment(NSTextAlignment::Left);
    button.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    button.setToolTip(Some(&NSString::from_str(title)));
    if let Some(icon) = icon {
        button.setImage(Some(icon));
        button.setImagePosition(NSCellImagePosition::ImageLeading);
    }
    button
}

fn bind(button: &NSButton, menu: Option<&NSMenu>, key: Option<Id>) {
    if let Some(key) = key {
        button.setTag(key as isize);
    }
    // SAFETY: TARGET outlives the controls, and both selectors accept an NSButton.
    unsafe {
        if let Some(menu) = menu {
            button.setMenu(Some(menu));
        }
        TARGET.with(|target| {
            button.setTarget(Some(target));
            button.setAction(Some(if key.is_some() {
                sel!(openFavoriteTab:)
            } else {
                sel!(showFavoriteMenu:)
            }));
        });
    }
}

impl Workspace {
    pub(in crate::browser) fn favorites_height(&self) -> f32 {
        if self.side.library.favorites_bar {
            HEIGHT
        } else {
            0.
        }
    }

    fn favorite_entries(&self) -> Vec<Entry> {
        let mut entries: Vec<_> = self
            .tabs
            .iter()
            .filter(|tab| tab.favorite)
            .filter_map(|tab| {
                let link = self.link(tab)?;
                (link.url != HOME).then(|| Entry::Tab {
                    key: tab.key,
                    title: self.tab_title(tab),
                    url: link.url,
                })
            })
            .collect();
        entries.extend(
            self.side
                .library
                .saved
                .iter()
                .filter(|(_, links)| !links.is_empty())
                .map(|(group, links)| Entry::Folder {
                    title: group.name.clone(),
                    links: links.clone(),
                }),
        );
        entries
    }
}

impl Window {
    pub(in crate::browser::workspace) fn toggle_favorites_bar(&mut self, _tx: &mut Tx) {
        self.ws.side.library.favorites_bar = !self.ws.side.library.favorites_bar;
        self.ws.persist();
        self.sync_native_layout(true);
    }

    pub(super) fn drain_favorites(&mut self, tx: &mut Tx) -> bool {
        let actions = ACTIONS.with(|q| std::mem::take(&mut *q.borrow_mut()));
        let changed = !actions.is_empty();
        for action in actions {
            let url = match action {
                Action::Tab(key) => self
                    .ws
                    .index(key)
                    .and_then(|i| self.ws.link(&self.ws.tabs[i]))
                    .map(|link| link.url),
                Action::Url(url) => Some(url),
            };
            if let Some(url) = url {
                self.submit(&url, tx);
            }
        }
        changed
    }

    pub(super) fn render_favorites(&self, root: &NSView, width: f32, mtm: MainThreadMarker) {
        if self.ws.favorites_height() == 0. {
            return;
        }
        // The root is flipped and the bar spans the window beneath the toolbar.
        let top = self.ws.chrome_height() - HEIGHT;
        let line = NSBox::new(mtm);
        line.setBoxType(NSBoxType::Custom);
        line.setTitlePosition(NSTitlePosition::NoTitle);
        line.setBorderWidth(0.);
        line.setFillColor(&NSColor::separatorColor());
        line.setFrame(rect(0., top + HEIGHT - 1., width, 1.));
        root.addSubview(&line);

        let entries = self.ws.favorite_entries();
        if entries.is_empty() {
            let label = NSTextField::labelWithString(&NSString::from_str("No Favorites"), mtm);
            label.setFont(Some(&NSFont::systemFontOfSize(12.)));
            label.setTextColor(Some(&NSColor::secondaryLabelColor()));
            label.setFrame(rect(INSET + 4., top + 7., 110., 20.));
            root.addSubview(&label);
            return;
        }

        let mut controls = Vec::with_capacity(entries.len());
        let mut widths = Vec::with_capacity(entries.len());
        for entry in &entries {
            let image = match entry {
                Entry::Tab { key, .. } => self
                    .ws
                    .index(*key)
                    .map(|i| self.ws.tab_icon(&self.ws.tabs[i]))
                    .and_then(|icon| icon.favicon)
                    .and_then(|id| self.ws.side.icons.get(&id))
                    .and_then(Favicon::image),
                Entry::Folder { .. } => {
                    NSImage::imageWithSystemSymbolName_accessibilityDescription(
                        &NSString::from_str("folder"),
                        None,
                    )
                }
            };
            if let Some(image) = &image {
                image.setSize(NSSize::new(16., 16.));
            }
            let button = control(entry.title(), image.as_deref(), mtm);
            button.sizeToFit();
            let width = (button.frame().size.width as f32 + 14.).clamp(34., 180.);
            widths.push(width);
            controls.push(button);
        }

        let available = (width - 2. * INSET).max(0.);
        let count = visible_count(&widths, available);
        let mut x = INSET;
        for i in 0..count {
            let button = &controls[i];
            button.setFrame(rect(x, top + 3., widths[i], HEIGHT - 6.));
            match &entries[i] {
                Entry::Tab { key, .. } => bind(button, None, Some(*key)),
                Entry::Folder { .. } => {
                    let menu = menu_for(&entries[i..=i], mtm);
                    // A folder button opens its contents directly.
                    if let Some(folder) = menu.itemAtIndex(0).and_then(|item| item.submenu()) {
                        bind(button, Some(&folder), None);
                    }
                }
            }
            root.addSubview(button);
            x += widths[i] + GAP;
        }
        if count < entries.len() {
            let icon = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str("chevron.right.2"),
                None,
            );
            let button = control("", icon.as_deref(), mtm);
            button.setToolTip(Some(&NSString::from_str("More Favorites")));
            button.setFrame(rect(x, top + 3., OVERFLOW.min(available), HEIGHT - 6.));
            let menu = menu_for(&entries[count..], mtm);
            bind(&button, Some(&menu), None);
            root.addSubview(&button);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflow_reserves_space_only_when_needed() {
        assert_eq!(visible_count(&[], 0.), 0);
        assert_eq!(visible_count(&[40., 50.], 93.), 2);
        assert_eq!(visible_count(&[40., 50.], 92.), 1);
        assert_eq!(visible_count(&[40., 50.], 72.), 0);
        assert_eq!(visible_count(&[40., 50.], 73.), 1);
        assert_eq!(visible_count(&[40.], 20.), 0);
    }
}
