use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::{MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem, NSMenuItemValidation,
    NSTextView,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};
use serde_json::Value;

use super::{address, events, find, mtm, root, settings};

#[derive(Default)]
struct Menus {
    target: Option<Retained<MenuTarget>>,
    items: Vec<Retained<NSMenuItem>>,
    model: Value,
}

thread_local! {
    static MENUS: RefCell<Menus> = RefCell::new(Menus::default());
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and MenuTarget has no custom destructor.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct MenuTarget;

    // SAFETY: NSObjectProtocol has no additional requirements.
    unsafe impl NSObjectProtocol for MenuTarget {}

    // SAFETY: This implements the AppKit menu validation callback.
    unsafe impl NSMenuItemValidation for MenuTarget {
        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, item: &NSMenuItem) -> bool {
            validate(item)
        }
    }

    impl MenuTarget {
        #[unsafe(method(performCommand:))]
        fn perform_command(&self, item: &NSMenuItem) {
            events::dispatch_browser_command(item.tag() as i32);
        }
    }
);

impl MenuTarget {
    fn new() -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(());
        // SAFETY: NSObject's init initializes the allocated target.
        unsafe { msg_send![super(this), init] }
    }
}

fn string(value: &str) -> Retained<NSString> {
    NSString::from_str(value)
}

fn flag(model: &Value, key: &str) -> bool {
    model[key].as_bool().unwrap_or_default()
}

fn validate(item: &NSMenuItem) -> bool {
    let Some(window) = root().window() else {
        return false;
    };
    if !window.isKeyWindow()
        || window.attachedSheet().is_some()
        || (address::is_editing() && !address::anchored())
    {
        return false;
    }
    if let Some(responder) = window.firstResponder()
        && let Ok(text) = responder.downcast::<NSTextView>()
    {
        // SAFETY: NSTextView implements hasMarkedText.
        let marked: bool = unsafe { msg_send![&*text, hasMarkedText] };
        if marked {
            return false;
        }
    }
    let model = MENUS.with(|menus| menus.borrow().model.clone());
    let browser = flag(&model, "browser");
    let page = browser && model["address"].as_str().is_some_and(|s| !s.is_empty());
    match item.tag() {
        1 | 5 => browser,
        2 => browser && flag(&model, "back"),
        3 => browser && flag(&model, "forward"),
        4 => page && !flag(&model, "loading"),
        67 => browser && flag(&model, "loading"),
        17 => flag(&model, "canReopen"),
        28 => {
            let has_tabs = model["tabs"]
                .as_array()
                .is_some_and(|tabs| !tabs.is_empty());
            let title = if has_tabs {
                "Show Tabs…"
            } else if model["sidebar"].as_f64().unwrap_or_default() > 0.0 {
                "Hide Sidebar"
            } else {
                "Show Sidebar"
            };
            item.setTitle(&string(title));
            true
        }
        57 | 63 | 77 | 78 | 79 | 139 => page,
        141 | 142 => page && find::can_navigate(),
        _ => true,
    }
}

fn menu(title: &str) -> Retained<NSMenu> {
    NSMenu::initWithTitle(NSMenu::alloc(mtm()), &string(title))
}

fn title_for(code: i32, snapshot: &Value) -> String {
    let title = match code {
        1 => "Open Location…",
        4 => "Reload Page",
        17 => "Reopen Last Closed Tab or Pane",
        57 => "Add Bookmark…",
        58 => "Search Bookmarks…",
        59 => "Search History…",
        61 => "Show Downloads",
        63 => "Save Page…",
        139 => "Find on Page…",
        145 => "Manage Extensions…",
        146 => "Chrome Web Store…",
        147 => "Bitwarden in Chrome Web Store…",
        _ => "",
    };
    if !title.is_empty() {
        return title.to_owned();
    }
    snapshot["commands"]
        .as_array()
        .and_then(|commands| {
            commands
                .iter()
                .find(|c| c["code"].as_i64() == Some(i64::from(code)))
        })
        .and_then(|c| c["name"].as_str())
        .unwrap_or_default()
        .to_owned()
}

fn add_items(
    menu: &NSMenu,
    codes: &[i32],
    target: &MenuTarget,
    snapshot: &Value,
    items: &mut Vec<Retained<NSMenuItem>>,
    edit: bool,
) {
    let count = menu.numberOfItems();
    let first = if edit {
        (0..count)
            .rev()
            .find(|&i| {
                menu.itemAtIndex(i)
                    .is_some_and(|item| item.action() == Some(sel!(selectAll:)))
            })
            .map_or(count, |i| i + 1)
    } else {
        count
    };
    for (index, &code) in (first..).zip(codes) {
        if code == 0 {
            menu.insertItem_atIndex(&NSMenuItem::separatorItem(mtm()), index);
        } else {
            // SAFETY: MenuTarget implements performCommand: with an NSMenuItem argument.
            let item = unsafe {
                menu.insertItemWithTitle_action_keyEquivalent_atIndex(
                    &string(&title_for(code, snapshot)),
                    Some(sel!(performCommand:)),
                    &string(""),
                    index,
                )
            };
            item.setTag(code as isize);
            // SAFETY: The target is retained by Menus for the lifetime of the menu items.
            unsafe { item.setTarget(Some(target)) };
            items.push(item);
        }
    }
}

fn install() -> Option<(Retained<MenuTarget>, Vec<Retained<NSMenuItem>>)> {
    let snapshot = settings::snapshot();
    let app = NSApplication::sharedApplication(mtm());
    let bar = app.mainMenu()?;
    let edit = bar.itemWithTitle(&string("Edit"))?.submenu()?;
    if snapshot["commands"]
        .as_array()
        .is_none_or(|commands| commands.is_empty())
    {
        return None;
    }
    let target = MenuTarget::new();
    let mut items = Vec::new();
    for name in ["File", "View", "History", "Bookmarks", "Extensions"] {
        let before = if name == "File" { "Edit" } else { "Window" };
        let index = bar.indexOfItemWithTitle(&string(before));
        let index = if index < 0 {
            bar.numberOfItems()
        } else {
            index
        };
        // SAFETY: A nil action creates a top-level submenu holder.
        let item = unsafe {
            bar.insertItemWithTitle_action_keyEquivalent_atIndex(
                &string(name),
                None,
                &string(""),
                index,
            )
        };
        item.setSubmenu(Some(&menu(name)));
    }
    for (name, codes) in [
        ("File", &[33, 60, 68, 0, 1, 63, 0, 15, 29][..]),
        ("Edit", &[0, 139, 141, 142][..]),
        ("View", &[28, 61, 0, 67, 4, 0, 79, 77, 78, 0, 5][..]),
        ("History", &[2, 3, 0, 17, 59][..]),
        ("Extensions", &[145, 146, 0, 147][..]),
        ("Bookmarks", &[58, 0, 57][..]),
    ] {
        let submenu = if name == "Edit" {
            Some(edit.clone())
        } else {
            bar.itemWithTitle(&string(name))
                .and_then(|item| item.submenu())
        };
        if let Some(submenu) = submenu {
            add_items(
                &submenu,
                codes,
                &target,
                &snapshot,
                &mut items,
                name == "Edit",
            );
        }
    }
    Some((target, items))
}

fn set_shortcut(item: &NSMenuItem, chord: &str) {
    let mut flags = NSEventModifierFlags::empty();
    let mut base = chord;
    while let Some(c) = base.chars().next() {
        flags |= match c {
            '⌃' => NSEventModifierFlags::Control,
            '⌥' => NSEventModifierFlags::Option,
            '⇧' => NSEventModifierFlags::Shift,
            '⌘' => NSEventModifierFlags::Command,
            _ => break,
        };
        base = &base[c.len_utf8()..];
    }
    let key = match base {
        "Return" => "\r".to_owned(),
        "Tab" => "\t".to_owned(),
        "Space" => " ".to_owned(),
        "←" => "\u{f702}".to_owned(),
        "→" => "\u{f703}".to_owned(),
        "↓" => "\u{f701}".to_owned(),
        "↑" => "\u{f700}".to_owned(),
        _ => base.to_lowercase(),
    };
    item.setKeyEquivalent(&string(&key));
    item.setKeyEquivalentModifierMask(flags);
}

pub(super) fn sync_browser_menus(model: &Value, bindings_changed: bool) {
    let installed = MENUS.with(|menus| menus.borrow().target.is_some());
    let mut changed = bindings_changed;
    if !installed {
        let Some((target, items)) = install() else {
            return;
        };
        MENUS.with(|menus| {
            let mut menus = menus.borrow_mut();
            menus.target = Some(target);
            menus.items = items;
        });
        changed = true;
    }
    let items = MENUS.with(|menus| {
        let mut menus = menus.borrow_mut();
        menus.model = model.clone();
        if changed {
            menus.items.clone()
        } else {
            Vec::new()
        }
    });
    for item in items {
        set_shortcut(
            &item,
            settings::browser_shortcut(item.tag() as i32)
                .as_deref()
                .unwrap_or_default(),
        );
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_extensions_unavailable(temporary: bool) {
    let alert = NSAlert::new(mtm());
    alert.setMessageText(&string(if temporary {
        "Extensions need a persistent profile"
    } else {
        "Couldn’t open the extensions window"
    }));
    alert.setInformativeText(&string(if temporary {
        "In Settings → Startup, enable “Keep website logins between launches”, then restart Roam. Use the main window outside private browsing."
    } else {
        "Try restarting Roam."
    }));
    if let Some(window) = root().window() {
        alert.beginSheetModalForWindow_completionHandler(&window, None);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_check_browser_menus() -> bool {
    let Some(bar) = NSApplication::sharedApplication(mtm()).mainMenu() else {
        return false;
    };
    for name in ["File", "Edit", "View", "History", "Bookmarks", "Window"] {
        if bar
            .itemWithTitle(&string(name))
            .and_then(|item| item.submenu())
            .is_none()
        {
            return false;
        }
    }
    let submenu = |name| {
        bar.itemWithTitle(&string(name))
            .and_then(|item| item.submenu())
    };
    let Some(extensions) = submenu("Extensions") else {
        return false;
    };
    for code in 145..=147 {
        let Some(item) = extensions.itemWithTag(code) else {
            return false;
        };
        if item.target().is_none() {
            return false;
        }
    }
    let Some(file) = submenu("File") else {
        return false;
    };
    let Some(open) = file.itemWithTag(1) else {
        return false;
    };
    if open.target().is_none() || file.itemWithTag(33).is_none() {
        return false;
    }
    for (name, code) in [
        ("Edit", 139),
        ("View", 28),
        ("History", 2),
        ("Bookmarks", 57),
    ] {
        if submenu(name)
            .and_then(|menu| menu.itemWithTag(code))
            .is_none()
        {
            return false;
        }
    }
    if settings::shortcut("browser", "⌘L") == 1
        && (open.keyEquivalent().to_string() != "l"
            || open.keyEquivalentModifierMask() != NSEventModifierFlags::Command)
    {
        return false;
    }
    let count = events::count();
    file.performActionForItemAtIndex(file.indexOfItem(&open));
    if events::count() != count + 1 {
        return false;
    }
    events::pop_last().is_some_and(|event| event.code == 1)
}
