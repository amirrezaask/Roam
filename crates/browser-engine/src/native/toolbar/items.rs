//! Native window toolbar items and their customization and overflow representations.
use std::cell::RefCell;
use std::collections::BTreeMap;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{ClassType, DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSButton, NSCellImagePosition, NSControlSize, NSGlassEffectView,
    NSMenu, NSMenuItem, NSProgressIndicator, NSProgressIndicatorStyle, NSSegmentSwitchTracking,
    NSSegmentedControl, NSToolbar, NSToolbarDelegate, NSToolbarItem, NSToolbarItemGroup,
    NSToolbarItemGroupSelectionMode, NSView,
};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSString};

use super::{
    ToolbarTarget, button, flag, label, list, number, rect, set_accessibility, string, symbol,
};
use crate::native::{address, emit, mtm, root, widgets};

const PREFIX: &str = "roam.extension.";

#[derive(Default)]
struct State {
    target: Option<Retained<ToolbarTarget>>,
    defaults: Vec<String>,
    allowed: Vec<String>,
    items: BTreeMap<String, Retained<NSToolbarItem>>,
    address: Option<AddressParts>,
    model: serde_json::Value,
}

struct AddressParts {
    field: Retained<objc2_app_kit::NSTextField>,
    privacy: Retained<NSButton>,
    reload: Retained<NSButton>,
    progress: Retained<NSProgressIndicator>,
}

define_class!(
    // SAFETY: The toolbar calls its retained delegate on the main thread.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = RefCell<State>]
    struct Delegate;
    unsafe impl NSObjectProtocol for Delegate {}
    unsafe impl NSToolbarDelegate for Delegate {
        #[unsafe(method_id(toolbarDefaultItemIdentifiers:))]
        fn defaults(&self, _: &NSToolbar) -> Retained<NSArray<NSString>> {
            strings(&self.ivars().borrow().defaults)
        }

        #[unsafe(method_id(toolbarAllowedItemIdentifiers:))]
        fn allowed(&self, _: &NSToolbar) -> Retained<NSArray<NSString>> {
            strings(&self.ivars().borrow().allowed)
        }

        #[unsafe(method_id(toolbarImmovableItemIdentifiers:))]
        fn immovable(&self, _: &NSToolbar) -> Retained<objc2_foundation::NSSet<NSString>> {
            if flag(&self.ivars().borrow().model, "private") {
                objc2_foundation::NSSet::from_slice(&[&*string("address"), &*string("private")])
            } else {
                objc2_foundation::NSSet::from_slice(&[&*string("address")])
            }
        }

        #[unsafe(method_id(toolbar:itemForItemIdentifier:willBeInsertedIntoToolbar:))]
        fn item(&self, _: &NSToolbar, identifier: &NSString, inserted: bool) -> Option<Retained<NSToolbarItem>> {
            (|| {
                let id = identifier.to_string();
                let target = self.ivars().borrow().target.clone()?;
                let (item, address) = make_item(&id, &target, inserted)?;
                if inserted {
                    let mut state = self.ivars().borrow_mut();
                    state.items.insert(id, item.clone());
                    if let Some(address) = address { state.address = Some(address); }
                }
                Some(item)
            })()
        }

        #[unsafe(method(toolbarDidRemoveItem:))]
        fn removed(&self, notification: &objc2_foundation::NSNotification) {
            // SAFETY: AppKit's notification stores an NSToolbarItem under this key.
            let item: Option<Retained<NSToolbarItem>> = unsafe {
                notification.userInfo()
                    .and_then(|info| info.objectForKey(objc2_app_kit::NSToolbarItemKey))
                    .map(|object| Retained::cast_unchecked(object))
            };
            if let Some(item) = item {
                let id = item.itemIdentifier().to_string();
                let mut state = self.ivars().borrow_mut();
                if state.items.get(&id).is_some_and(|old| std::ptr::eq(&**old, &*item)) {
                    state.items.remove(&id);
                    if id == "address" { state.address = None; }
                }
            }
        }
    }
);

fn strings(values: &[String]) -> Retained<NSArray<NSString>> {
    let values: Vec<_> = values.iter().map(|s| string(s)).collect();
    NSArray::from_retained_slice(&values)
}

fn specification(id: &str) -> Option<(usize, &'static str, &'static str)> {
    Some(match id {
        "sidebar" => (28, "sidebar.left", "Toggle Sidebar"),
        "split.right" => (13, "rectangle.split.2x1", "Split Right"),
        "split.down" => (14, "rectangle.split.1x2", "Split Down"),
        "downloads" => (61, "arrow.down.circle", "Downloads"),
        "devtools" => (
            5,
            "chevron.left.forwardslash.chevron.right",
            "Developer Tools",
        ),
        "devtools.close" => (5, "xmark", "Close Developer Tools"),
        "share" => (150, "square.and.arrow.up", "Share"),
        "overview" => (151, "square.grid.2x2", "Tab Overview"),
        "page" => (152, "ellipsis.circle", "Page Menu"),
        "new" => (33, "plus", "New Tab"),
        "zoom" => (16, "arrow.down.right.and.arrow.up.left", "Unzoom Pane"),
        "agent.new" => (134, "square.and.pencil", "New Conversation"),
        "agent.history" => (135, "clock", "Conversation History"),
        "agent.activity" => (136, "waveform.circle", "Agent Activity"),
        "terminal.find" => (111, "magnifyingglass", "Find in Terminal"),
        "terminal.clear" => (112, "eraser", "Clear Terminal"),
        "terminal.directory" => (113, "folder", "Terminal Directory"),
        "metal.clear" => (74, "eraser", "Clear Test Text"),
        _ => return None,
    })
}

fn menu_item(title: &str, code: usize, target: &ToolbarTarget) -> Retained<NSMenuItem> {
    // SAFETY: The target implements toolbarAction: and is retained for the toolbar lifetime.
    unsafe {
        let item = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm()),
            &string(title),
            Some(sel!(toolbarAction:)),
            &string(""),
        );
        item.setTarget(Some(target));
        item.setTag(code as isize);
        item
    }
}

fn history_control(target: &ToolbarTarget) -> Retained<NSSegmentedControl> {
    let control = NSSegmentedControl::initWithFrame(
        NSSegmentedControl::alloc(mtm()),
        rect(0.0, 0.0, 72.0, 32.0),
    );
    control.setSegmentCount(2);
    control.setTrackingMode(NSSegmentSwitchTracking::Momentary);
    control.setControlSize(NSControlSize::Large);
    for (i, icon, title) in [(0, "chevron.left", "Back"), (1, "chevron.right", "Forward")] {
        control.setImage_forSegment(symbol(icon).as_deref(), i);
        control.setToolTip_forSegment(Some(&string(title)), i);
        control.setWidth_forSegment(36.0, i);
    }
    // SAFETY: target implements navigateHistory: and is retained by the delegate.
    unsafe {
        control.setTarget(Some(target));
        control.setAction(Some(sel!(navigateHistory:)));
    }
    control
}

fn address_view(
    target: &ToolbarTarget,
    inserted: bool,
) -> (Retained<NSView>, Option<AddressParts>) {
    let host = super::view(rect(0.0, 0.0, 380.0, 36.0));
    // Width constraints let AppKit compress the field and move secondary items to overflow.
    host.setTranslatesAutoresizingMaskIntoConstraints(false);
    // SAFETY: NSView exposes layout anchors for its dimensions.
    let width: Retained<AnyObject> = unsafe { msg_send![&*host, widthAnchor] };
    // SAFETY: NSView exposes layout anchors for its dimensions.
    let height: Retained<AnyObject> = unsafe { msg_send![&*host, heightAnchor] };
    // SAFETY: These anchors are NSLayoutDimensions and the constraints share the host.
    unsafe {
        let min: Retained<AnyObject> =
            msg_send![&*width, constraintGreaterThanOrEqualToConstant: 170.0_f64];
        let max: Retained<AnyObject> =
            msg_send![&*width, constraintLessThanOrEqualToConstant: 620.0_f64];
        let ideal: Retained<AnyObject> = msg_send![&*width, constraintEqualToConstant: 380.0_f64];
        let _: () = msg_send![&*ideal, setPriority: 250.0_f32];
        let tall: Retained<AnyObject> = msg_send![&*height, constraintEqualToConstant: 36.0_f64];
        for constraint in [&*min, &*max, &*ideal, &*tall] {
            let _: () = msg_send![constraint, setActive: true];
        }
    }
    if !inserted {
        return (host, None);
    }
    let glass = NSGlassEffectView::initWithFrame(NSGlassEffectView::alloc(mtm()), host.bounds());
    glass.setCornerRadius(18.0);
    glass.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    let content = super::view(host.bounds());
    content.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    glass.setContentView(Some(&content));
    host.addSubview(&glass);
    let privacy = button(rect(2.0, 2.0, 32.0, 32.0), target, 65);
    privacy.setImage(symbol("shield.lefthalf.filled").as_deref());
    set_accessibility(&privacy, "Privacy");
    privacy.setToolTip(Some(&string("Privacy")));
    content.addSubview(&privacy);
    let field = address::location_field();
    field.setFrame(rect(36.0, 4.0, 308.0, 28.0));
    field.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    content.addSubview(&field);
    address::set_location(&field);
    let reload = button(rect(346.0, 2.0, 32.0, 32.0), target, 4);
    reload.setImage(symbol("arrow.clockwise").as_deref());
    reload.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
    set_accessibility(&reload, "Reload");
    content.addSubview(&reload);
    let progress = NSProgressIndicator::initWithFrame(
        NSProgressIndicator::alloc(mtm()),
        rect(18.0, 0.0, 344.0, 2.0),
    );
    progress.setStyle(NSProgressIndicatorStyle::Bar);
    progress.setIndeterminate(false);
    progress.setMinValue(0.0);
    progress.setMaxValue(100.0);
    progress.setDisplayedWhenStopped(true);
    progress.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    progress.setHidden(true);
    content.addSubview(&progress);
    (
        host,
        Some(AddressParts {
            field,
            privacy,
            reload,
            progress,
        }),
    )
}

fn make_item(
    id: &str,
    target: &ToolbarTarget,
    inserted: bool,
) -> Option<(Retained<NSToolbarItem>, Option<AddressParts>)> {
    let identifier = string(id);
    if id == "split" {
        let images = [
            symbol("rectangle.split.2x1")?,
            symbol("rectangle.split.1x2")?,
        ];
        let labels = [string("Split Right"), string("Split Down")];
        // SAFETY: groupAction: is implemented on the retained target.
        let group = unsafe {
            NSToolbarItemGroup::groupWithItemIdentifier_images_selectionMode_labels_target_action(
                &identifier,
                &NSArray::from_retained_slice(&images),
                NSToolbarItemGroupSelectionMode::Momentary,
                Some(&NSArray::from_retained_slice(&labels)),
                Some(target),
                Some(sel!(groupAction:)),
                mtm(),
            )
        };
        group.setLabel(&string("Split"));
        group.setPaletteLabel(&string("Split"));
        return Some((group.into_super(), None));
    }
    let item = NSToolbarItem::initWithItemIdentifier(NSToolbarItem::alloc(mtm()), &identifier);
    if id == "private" {
        item.setLabel(&string("Private"));
        item.setPaletteLabel(&string("Private Browsing"));
        item.setVisibilityPriority(2000);
        let badge = objc2_app_kit::NSTextField::labelWithString(&string("Private"), mtm());
        badge.setTextColor(Some(&objc2_app_kit::NSColor::systemPurpleColor()));
        badge.setFont(Some(&super::font(12.0, 0.3)));
        badge.setFrameSize(objc2_foundation::NSSize::new(54.0, 22.0));
        item.setView(Some(&badge));
        return Some((item, None));
    }
    if id == "address" {
        let (host, parts) = address_view(target, inserted);
        item.setLabel(&string("Address"));
        item.setPaletteLabel(&string("Address"));
        item.setView(Some(&host));
        item.setVisibilityPriority(2000);
        // SAFETY: toolbarAction: accepts a menu item with tag 1.
        item.setMenuFormRepresentation(Some(&menu_item("Search or enter an address", 1, target)));
        return Some((item, parts));
    }
    if id == "history" {
        item.setLabel(&string("Navigation"));
        item.setPaletteLabel(&string("Navigation"));
        item.setView(Some(&history_control(target)));
        item.setVisibilityPriority(1000);
        let actions = NSMenu::new(mtm());
        actions.setAutoenablesItems(false);
        actions.addItem(&menu_item("Back", 2, target));
        actions.addItem(&menu_item("Forward", 3, target));
        let overflow = NSMenuItem::new(mtm());
        overflow.setTitle(&string("Navigation"));
        overflow.setSubmenu(Some(&actions));
        item.setMenuFormRepresentation(Some(&overflow));
        return Some((item, None));
    }
    if let Some(ext) = id.strip_prefix(PREFIX) {
        let b = widgets::extension_button(ext)?;
        let menu = widgets::extension_menu_item(ext)?;
        item.setLabel(&menu.title());
        item.setPaletteLabel(&menu.title());
        item.setImage(b.image().as_deref());
        if inserted {
            item.setView(Some(&b));
        }
        item.setMenuFormRepresentation(Some(&menu));
        item.setVisibilityPriority(-1000);
        return Some((item, None));
    }
    let (code, icon, title) = specification(id)?;
    item.setLabel(&string(title));
    item.setPaletteLabel(&string(title));
    item.setImage(symbol(icon).as_deref());
    item.setVisibilityPriority(if id == "new" { 1000 } else { 0 });
    // SAFETY: toolbarAction: accepts toolbar items and menu items with a tag.
    unsafe {
        item.setTarget(Some(target));
        item.setAction(Some(sel!(toolbarAction:)));
    }
    item.setTag(code as isize);
    item.setMenuFormRepresentation(Some(&menu_item(title, code, target)));
    if inserted
        && matches!(
            id,
            "downloads" | "new" | "zoom" | "share" | "overview" | "page" | "terminal.directory"
        )
    {
        let b = if id == "new" {
            let b = NSButton::initWithFrame(NSButton::alloc(mtm()), rect(0.0, 0.0, 32.0, 32.0));
            b.setBordered(false);
            b.setTitle(&string(""));
            b.setImagePosition(NSCellImagePosition::ImageOnly);
            b.setTag(code as isize);
            super::set_target(&b, target, sel!(toolbarAction:));
            b
        } else if id == "terminal.directory" {
            let b = NSButton::initWithFrame(NSButton::alloc(mtm()), rect(0.0, 0.0, 150.0, 32.0));
            b.setBordered(false);
            b.setTag(code as isize);
            b.setImagePosition(NSCellImagePosition::ImageLeft);
            super::set_target(&b, target, sel!(toolbarAction:));
            b
        } else {
            button(rect(0.0, 0.0, 32.0, 32.0), target, code)
        };
        b.setImage(symbol(icon).as_deref());
        set_accessibility(&b, title);
        b.setToolTip(Some(&string(title)));
        item.setView(Some(&b));
    }
    Some((item, None))
}

struct Native {
    delegate: Retained<Delegate>,
    toolbar: Retained<NSToolbar>,
}
thread_local! {
    static NATIVE: RefCell<Option<Native>> = const { RefCell::new(None) };
}

fn identifiers(m: &serde_json::Value) -> (Vec<String>, Vec<String>) {
    let mut defaults = Vec::new();
    if flag(m, "canToggleSidebar") {
        defaults.push("sidebar".into());
    }
    if flag(m, "private") {
        defaults.push("private".into());
    }
    if flag(m, "browser") {
        defaults.extend(["history", "address"].map(str::to_owned));
        defaults.extend(
            widgets::extension_ids()
                .into_iter()
                .map(|id| format!("{PREFIX}{id}")),
        );
    } else {
        if flag(m, "agent") {
            defaults.extend(["agent.new", "agent.history", "agent.activity"].map(str::to_owned));
        } else if flag(m, "terminal") {
            defaults.extend(
                ["terminal.find", "terminal.clear", "terminal.directory"].map(str::to_owned),
            );
        } else if flag(m, "metal") {
            defaults.push("metal.clear".into());
        } else {
            defaults.push("devtools.close".into());
        }
    }
    if flag(m, "zoom") {
        defaults.push("zoom".into());
    }
    if number(m, "working") > 0.0 && !flag(m, "agent") {
        defaults.push("agent.activity".into());
    }
    defaults.extend(["split", "downloads"].map(str::to_owned));
    if flag(m, "browser") {
        defaults.extend(["devtools", "share", "overview", "page"].map(str::to_owned));
    }
    defaults.push("new".into());
    let mut allowed = defaults.clone();
    allowed.extend(["split.right", "split.down"].map(str::to_owned));
    (defaults, allowed)
}

pub(super) fn install(target: &ToolbarTarget, m: &serde_json::Value) {
    if NATIVE.with_borrow(|n| n.is_some()) {
        return;
    }
    let Some(window) = root().window() else {
        return;
    };
    let (defaults, allowed) = identifiers(m);
    // SAFETY: The caller holds the target while the delegate retains it.
    let target = unsafe { Retained::retain(target as *const _ as *mut ToolbarTarget) }
        .expect("live toolbar target");
    let delegate = Delegate::alloc(mtm()).set_ivars(RefCell::new(State {
        target: Some(target),
        defaults,
        allowed,
        model: m.clone(),
        ..State::default()
    }));
    // SAFETY: NSObject initializes the delegate after its state has been installed.
    let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
    let toolbar = NSToolbar::initWithIdentifier(NSToolbar::alloc(mtm()), &string("Roam Browser"));
    toolbar.setAllowsUserCustomization(true);
    toolbar.setAutosavesConfiguration(true);
    toolbar.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    NATIVE.with_borrow_mut(|n| {
        *n = Some(Native {
            delegate,
            toolbar: toolbar.clone(),
        })
    });
    window.setToolbar(Some(&toolbar));
}

pub(super) fn update(m: &serde_json::Value) {
    let Some((delegate, toolbar)) =
        NATIVE.with_borrow(|n| n.as_ref().map(|n| (n.delegate.clone(), n.toolbar.clone())))
    else {
        return;
    };
    let (defaults, allowed) = identifiers(m);
    let previous = {
        let mut state = delegate.ivars().borrow_mut();
        let previous = state.defaults.clone();
        state.defaults.clone_from(&defaults);
        state.allowed.clone_from(&allowed);
        state.model.clone_from(m);
        previous
    };
    if previous != defaults {
        // Preserve the user's ordering and removals while adding newly applicable items.
        let current = toolbar.itemIdentifiers();
        let mut ids: Vec<String> = current
            .iter()
            .map(|s| s.to_string())
            .filter(|id| !previous.contains(id) || allowed.contains(id))
            .collect();
        for (i, id) in defaults.iter().enumerate() {
            if previous.contains(id) || ids.contains(id) {
                continue;
            }
            let at = defaults[i + 1..]
                .iter()
                .find_map(|next| ids.iter().position(|v| v == next))
                .unwrap_or(ids.len());
            ids.insert(at, id.clone());
        }
        toolbar.setItemIdentifiers(&strings(&ids));
    }
    let state = delegate.ivars().borrow();
    if let Some(parts) = &state.address {
        address::update_location(&label(m, "address"));
        let loading = flag(m, "loading") && flag(m, "browser");
        parts.reload.setTag(if loading { 67 } else { 4 });
        parts
            .reload
            .setImage(symbol(if loading { "xmark" } else { "arrow.clockwise" }).as_deref());
        parts
            .reload
            .setToolTip(Some(&string(if loading { "Stop" } else { "Reload" })));
        set_accessibility(&parts.reload, if loading { "Stop" } else { "Reload" });
        parts
            .reload
            .setEnabled(loading || !label(m, "address").is_empty());
        parts.reload.setHidden(!flag(m, "browser"));
        parts.privacy.setHidden(!flag(m, "browser"));
        parts.field.setHidden(!flag(m, "browser"));
        parts.progress.setHidden(!loading);
        parts.progress.setDoubleValue(number(m, "progress"));
    }
    if let Some(sidebar) = state.items.get("sidebar") {
        sidebar.setImage(
            symbol(if flag(m, "rightSidebar") {
                "sidebar.right"
            } else {
                "sidebar.left"
            })
            .as_deref(),
        );
    }
    if let Some(item) = state.items.get("terminal.directory")
        && let Some(view) = item.view()
        && view.isKindOfClass(NSButton::class())
    {
        // SAFETY: The class check establishes the concrete control type.
        let button: &NSButton = unsafe { &*(&*view as *const NSView as *const NSButton) };
        let directory = label(m, "directory");
        let name = std::path::Path::new(&directory)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        button.setTitle(&string(&format!("  {name}  ·  {}", label(m, "shell"))));
        button.setToolTip(Some(&string(&directory)));
    }
    if let Some(item) = state.items.get("history")
        && let Some(view) = item.view()
        && view.isKindOfClass(NSSegmentedControl::class())
    {
        // SAFETY: The class check establishes the view's concrete type.
        let control: &NSSegmentedControl =
            unsafe { &*(&*view as *const NSView as *const NSSegmentedControl) };
        if let Some(actions) = item.menuFormRepresentation().and_then(|i| i.submenu()) {
            for (index, key) in [(0, "back"), (1, "forward")] {
                if let Some(command) = actions.itemAtIndex(index) {
                    command.setEnabled(flag(m, key));
                }
            }
        }
        control.setEnabled_forSegment(flag(m, "back"), 0);
        control.setEnabled_forSegment(flag(m, "forward"), 1);
        for (index, key) in [(0, "backHistory"), (1, "forwardHistory")] {
            let menu = NSMenu::new(mtm());
            for entry in list(m, key) {
                let Some(i) = entry["index"].as_u64() else {
                    continue;
                };
                let title = entry["title"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or_else(|| entry["url"].as_str())
                    .unwrap_or_default();
                let item = menu_item(title, 162, state.target.as_ref().unwrap());
                // SAFETY: The menu retains the immutable history index string.
                unsafe {
                    item.setRepresentedObject(Some(&NSString::from_str(&i.to_string())));
                }
                menu.addItem(&item);
            }
            control.setMenu_forSegment(
                if menu.numberOfItems() > 0 {
                    Some(&menu)
                } else {
                    None
                },
                index,
            );
            control.setShowsMenuIndicator_forSegment(false, index);
        }
    }
}

pub(super) fn button_for(code: usize) -> Option<Retained<NSButton>> {
    NATIVE.with_borrow(|n| {
        let state = n.as_ref()?.delegate.ivars().borrow();
        if code == 4 || code == 67 {
            return state.address.as_ref().map(|a| a.reload.clone());
        }
        if code == 65 {
            return state.address.as_ref().map(|a| a.privacy.clone());
        }
        let item = state
            .items
            .values()
            .find(|item| item.tag() == code as isize)?;
        let view = item.view()?;
        if !view.isKindOfClass(NSButton::class()) {
            return None;
        }
        view.downcast::<NSButton>().ok()
    })
}

pub(super) fn action(sender: &AnyObject) {
    // SAFETY: Only NSControl, NSToolbarItem and NSMenuItem send toolbarAction:.
    let code: isize = unsafe { msg_send![sender, tag] };
    if code == 162 {
        // SAFETY: Only a history NSMenuItem carries code 162 and its represented object is an NSString.
        let index: Option<Retained<NSString>> = unsafe { msg_send![sender, representedObject] };
        if let Some(index) = index.and_then(|s| s.to_string().parse::<usize>().ok()) {
            emit(162, index as f32, 0.0);
        }
    } else {
        emit(code as i32, 0.0, 0.0);
    }
}

pub(super) fn group_action(sender: &AnyObject) {
    // SAFETY: The sender is the split NSToolbarItemGroup.
    let index: isize = unsafe { msg_send![sender, selectedIndex] };
    match index {
        0 => emit(13, 0.0, 0.0),
        1 => emit(14, 0.0, 0.0),
        _ => {}
    }
}

pub(super) fn check_navigation() -> bool {
    NATIVE.with_borrow(|native| {
        let Some(native) = native.as_ref() else {
            return false;
        };
        let state = native.delegate.ivars().borrow();
        let Some(view) = state.items.get("history").and_then(|item| item.view()) else {
            return false;
        };
        if !view.isKindOfClass(NSSegmentedControl::class()) {
            return false;
        }
        // SAFETY: The class check establishes the concrete control type.
        let control: &NSSegmentedControl =
            unsafe { &*(&*view as *const NSView as *const NSSegmentedControl) };
        control.segmentCount() == 2
            && control.trackingMode() == NSSegmentSwitchTracking::Momentary
            && control.isEnabledForSegment(0) == flag(&state.model, "back")
            && control.isEnabledForSegment(1) == flag(&state.model, "forward")
            && button_for(33).is_some_and(|b| !b.isHiddenOrHasHiddenAncestor())
    })
}
