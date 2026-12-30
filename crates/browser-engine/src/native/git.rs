use std::cell::RefCell;
use std::ffi::{CString, c_char};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertSecondButtonReturn, NSAppearanceCustomization, NSBackingStoreType,
    NSBezelStyle, NSButton, NSButtonType, NSColor, NSGridCellPlacement, NSGridView,
    NSLineBreakMode, NSPopUpButton, NSProgressIndicator, NSProgressIndicatorStyle, NSStackView,
    NSTextField, NSTextFieldBezelStyle, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use serde_json::Value;

use super::{font, mtm, root};

const CONNECT: isize = 1;
const TOGGLE: isize = 2;
const PULL: isize = 3;
const PUSH: isize = 4;
const RESTORE: isize = 5;
const KEEP: isize = 6;
const REMOTE: isize = 7;
const DISCONNECT: isize = 8;
const DONE: isize = 9;

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct GitTarget;
    unsafe impl NSObjectProtocol for GitTarget {}
    impl GitTarget {
        #[unsafe(method(gitAction:))]
        fn action(&self, sender: &NSButton) {
            match sender.tag() {
                CONNECT => {
                    let field = UI.with(|ui| ui.borrow().field.clone());
                    if let Some(field) = field {
                        let draft = field.stringValue().to_string();
                        UI.with(|ui| ui.borrow_mut().draft.clone_from(&draft));
                        send(format!("connect {draft}"));
                    }
                }
                TOGGLE => send("toggle"),
                PULL => send("pull"),
                PUSH => send("push"),
                KEEP => confirm("keep".into(), "Keep local settings?",
                    "This resolves the conflict in favor of your local settings. Automatic pushing may publish this choice.", "Keep Local"),
                DISCONNECT => confirm("disconnect".into(), "Disconnect Git Sync?",
                    "Automatic syncing stops. Local Git history remains available.", "Disconnect"),
                RESTORE => {
                    let hash = UI.with(|ui| {
                        let ui = ui.borrow();
                        let index = ui.versions.as_ref()?.indexOfSelectedItem();
                        let entry = ui.history.get(usize::try_from(index).ok()?)?;
                        Some(entry.split(' ').next()?.to_owned())
                    });
                    if let Some(hash) = hash {
                        confirm(format!("restore {hash}"), "Restore this version?",
                            "This replaces portable settings, bookmarks, saved groups and filter presets. The previous version stays in Git.", "Restore");
                    }
                }
                REMOTE => confirm("remote".into(), "Use remote settings?",
                    "This replaces the local portable settings, bookmarks, saved groups and filter presets. The previous version stays in Git.", "Use Remote"),
                DONE => {
                    let sheet = UI.with(|ui| ui.borrow().sheet.clone());
                    if let Some(sheet) = sheet
                        && let Some(parent) = sheet.sheetParent()
                    {
                        parent.endSheet(&sheet);
                    }
                }
                _ => {}
            }
        }
    }
);

#[derive(Default)]
struct GitUi {
    target: Option<Retained<GitTarget>>,
    sheet: Option<Retained<NSWindow>>,
    field: Option<Retained<NSTextField>>,
    versions: Option<Retained<NSPopUpButton>>,
    history: Vec<String>,
    draft: String,
    pending: Option<String>,
    last: Option<CString>,
}

thread_local! {
    static UI: RefCell<GitUi> = RefCell::new(GitUi::default());
}

fn send(action: impl Into<String>) {
    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        if ui.pending.is_none() {
            ui.pending = Some(action.into());
        }
    });
}

fn string(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn label(title: &str, muted: bool) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&string(title), mtm());
    label.setFont(Some(&font(if muted { 12.0 } else { 13.0 }, 0.0)));
    label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    if muted {
        label.setTextColor(Some(&NSColor::secondaryLabelColor()));
    }
    label
}

fn button(target: &GitTarget, title: &str, tag: isize) -> Retained<NSButton> {
    let b = NSButton::initWithFrame(NSButton::alloc(mtm()), NSRect::ZERO);
    b.setTitle(&string(title));
    b.setBezelStyle(NSBezelStyle::Push);
    b.setTag(tag);
    // SAFETY: the retained target implements gitAction: and outlives the controls.
    unsafe {
        b.setTarget(Some(target));
        b.setAction(Some(sel!(gitAction:)));
    }
    b
}

fn confirm(action: String, title: &str, message: &str, button_title: &str) {
    let sheet = UI.with(|ui| ui.borrow().sheet.clone());
    let Some(sheet) = sheet else { return };
    let alert = NSAlert::new(mtm());
    alert.setMessageText(&string(title));
    alert.setInformativeText(&string(message));
    alert.addButtonWithTitle(&string("Cancel"));
    alert.addButtonWithTitle(&string(button_title));
    let handler = RcBlock::new(move |response| {
        if response == NSAlertSecondButtonReturn {
            send(action.clone());
        }
    });
    alert.beginSheetModalForWindow_completionHandler(&sheet, Some(&handler));
}

// AppKit creates these constraints for the actual view dimensions, including
// the intrinsic sizes of the native controls inside each stack and grid.
fn size(view: &NSView, width: f64, height: f64) {
    // SAFETY: NSView exposes layout anchors, and the returned objects implement
    // NSLayoutDimension and NSLayoutConstraint respectively.
    unsafe {
        let _: () = msg_send![view, setTranslatesAutoresizingMaskIntoConstraints: false];
        for (selector, value) in [(sel!(widthAnchor), width), (sel!(heightAnchor), height)] {
            let anchor: Retained<NSObject> = msg_send![view, performSelector: selector];
            let constraint: Retained<NSObject> =
                msg_send![&*anchor, constraintEqualToConstant: value];
            let _: () = msg_send![&*constraint, setActive: true];
        }
    }
}

fn stack(vertical: bool, spacing: f64) -> Retained<NSStackView> {
    let stack = NSStackView::new(mtm());
    // SAFETY: these are NSUserInterfaceLayoutOrientation and NSLayoutAttribute values.
    unsafe {
        let _: () = msg_send![&*stack, setOrientation: if vertical { 1_isize } else { 0_isize }];
        let _: () = msg_send![&*stack, setAlignment: if vertical { 5_isize } else { 16_isize }];
    }
    stack.setSpacing(spacing);
    stack
}

fn append(stack: &NSStackView, view: &NSView, width: f64, height: f64) {
    size(view, width, height);
    stack.addArrangedSubview(view);
}

fn grid(caption: &NSTextField, control: &NSView) -> Retained<NSGridView> {
    let row = NSArray::<NSView>::from_slice(&[caption, control]);
    let rows = NSArray::from_slice(&[&*row]);
    let grid = NSGridView::gridViewWithViews(&rows, mtm());
    grid.setColumnSpacing(12.0);
    grid.setYPlacement(NSGridCellPlacement::Center);
    grid.setXPlacement(NSGridCellPlacement::Fill);
    grid.columnAtIndex(0).setWidth(88.0);
    grid.columnAtIndex(1).setWidth(338.0);
    grid
}

fn actions() -> Retained<NSStackView> {
    stack(false, 8.0)
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_git_request() -> *const c_char {
    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        let Some(pending) = ui.pending.take() else {
            return std::ptr::null();
        };
        // Pasted text may contain a NUL.
        ui.last = CString::new(pending).ok();
        ui.last.as_ref().map_or(std::ptr::null(), |s| s.as_ptr())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn roam_git_panel(data: *const u8, len: usize, open: bool) {
    let bytes = if data.is_null() || len == 0 {
        &[]
    } else {
        // SAFETY: the caller supplies a readable buffer of len bytes for this call.
        unsafe { std::slice::from_raw_parts(data, len) }
    };
    let model: Value = serde_json::from_slice(bytes).unwrap_or(Value::Null);
    let parent = root().window();
    let existing = UI.with(|ui| ui.borrow().sheet.clone());
    let fresh = existing.is_none();
    let sheet = if let Some(sheet) = existing {
        sheet
    } else {
        let Some(parent) = parent.as_ref() else {
            return;
        };
        if !open || parent.attachedSheet().is_some() {
            return;
        }
        // SAFETY: the supplied frame and style are valid for a titled AppKit window.
        let sheet = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm()),
                rect(0.0, 0.0, 490.0, 390.0),
                NSWindowStyleMask::Titled,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        sheet.setTitle(&string("Git Sync"));
        sheet.setAppearance(parent.appearance().as_deref());
        // SAFETY: the UI retains the sheet until its completion handler runs.
        unsafe { sheet.setReleasedWhenClosed(false) };
        UI.with(|ui| ui.borrow_mut().sheet = Some(sheet.clone()));
        sheet
    };
    let target = UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        // Keep any typed repository address when a worker update redraws the sheet.
        if let Some(field) = &ui.field {
            ui.draft = field.stringValue().to_string();
        }
        ui.target
            .get_or_insert_with(|| {
                let this = GitTarget::alloc(mtm()).set_ivars(());
                // SAFETY: NSObject's initializer consumes the allocated instance.
                unsafe { msg_send![super(this), init] }
            })
            .clone()
    });
    let body = NSView::initWithFrame(NSView::alloc(mtm()), rect(0.0, 0.0, 490.0, 390.0));
    sheet.setContentView(Some(&body));
    let column = stack(true, 12.0);
    let mut height = 0.0;
    let mut add = |view: &NSView, h: f64| {
        if height > 0.0 {
            height += 12.0;
        }
        height += h;
        append(&column, view, 438.0, h);
    };
    let title = label("Git Sync", false);
    title.setFont(Some(&font(20.0, 0.3)));
    add(&title, 28.0);
    let subtitle = label(
        "Settings, shortcuts, bookmarks, saved groups and public filter presets",
        true,
    );
    subtitle.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
    subtitle.setPreferredMaxLayoutWidth(438.0);
    add(&subtitle, 32.0);

    let busy = model["busy"].as_bool().unwrap_or(false);
    let conflict = model["conflict"].as_bool().unwrap_or(false);
    let remote = model["remote"].as_str().unwrap_or_default();
    let mut focus = None;
    let selected_version = UI.with(|ui| {
        let ui = ui.borrow();
        let index = usize::try_from(ui.versions.as_ref()?.indexOfSelectedItem()).ok()?;
        Some(ui.history.get(index)?.split(' ').next()?.to_owned())
    });
    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        ui.field = None;
        ui.versions = None;
        ui.history = model["history"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
    });
    let caption = label("Repository", true);
    if remote.is_empty() {
        let field = NSTextField::initWithFrame(NSTextField::alloc(mtm()), NSRect::ZERO);
        field.setPlaceholderString(Some(&string(
            "HTTPS, ssh://git@host/path or an absolute path",
        )));
        let draft = UI.with(|ui| ui.borrow().draft.clone());
        field.setStringValue(&string(&draft));
        field.setBezelStyle(NSTextFieldBezelStyle::RoundedBezel);
        field.setEnabled(!busy);
        let repository = grid(&caption, &field);
        add(&repository, 30.0);
        let hint = label(
            "Use a trusted private repository. Roam uses a separate roam branch.",
            true,
        );
        hint.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
        hint.setPreferredMaxLayoutWidth(438.0);
        add(&hint, 32.0);
        let hint = label(
            "Changes commit locally. Publishing is off until you choose to push.",
            true,
        );
        hint.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
        hint.setPreferredMaxLayoutWidth(438.0);
        add(&hint, 32.0);
        UI.with(|ui| ui.borrow_mut().field = Some(field.clone()));
        if !busy {
            focus = Some(field);
        }
    } else {
        UI.with(|ui| ui.borrow_mut().draft.clear());
        let path = label(remote, false);
        path.setToolTip(Some(&string(remote)));
        path.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        let repository = grid(&caption, &path);
        add(&repository, 30.0);

        let row = actions();
        let auto = button(&target, "Push automatically", TOGGLE);
        auto.setButtonType(NSButtonType::Switch);
        auto.setState(if model["auto"].as_bool().unwrap_or(false) {
            1
        } else {
            0
        });
        auto.setEnabled(!busy);
        append(&row, &auto, 198.0, 24.0);
        let pull = button(&target, "Sync Now", PULL);
        pull.setEnabled(!busy);
        append(&row, &pull, 110.0, 32.0);
        let push = button(&target, "Push", PUSH);
        push.setEnabled(!busy);
        append(&row, &push, 106.0, 32.0);
        add(&row, 32.0);

        let versions = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm()),
            NSRect::ZERO,
            false,
        );
        let history = UI.with(|ui| ui.borrow().history.clone());
        for (i, entry) in history.iter().enumerate() {
            let hash: String = entry.chars().take(9).collect();
            let date = entry.split(' ').next_back().unwrap_or_default();
            versions.addItemWithTitle(&string(&format!(
                "{date}   ·   {hash}{}",
                if i == 0 { "   ·   Current" } else { "" }
            )));
        }
        let selected = selected_version
            .as_deref()
            .and_then(|hash| {
                history
                    .iter()
                    .position(|entry| entry.split(' ').next() == Some(hash))
            })
            .filter(|&index| index > 0)
            .or_else(|| (history.len() > 1).then_some(1));
        if let Some(index) = selected {
            versions.selectItemAtIndex(index as isize);
        }
        versions.setEnabled(!busy && history.len() > 1);
        UI.with(|ui| ui.borrow_mut().versions = Some(versions.clone()));
        let version_caption = label("Version", true);
        let version_grid = grid(&version_caption, &versions);
        add(&version_grid, 30.0);
        // Restore belongs to the selected version and is confirmed before use.
        let row = actions();
        let restore = button(&target, "Restore…", RESTORE);
        restore.setEnabled(!busy && history.len() > 1);
        append(&row, &restore, 112.0, 32.0);
        if conflict {
            let keep = button(&target, "Keep Local…", KEEP);
            keep.setEnabled(!busy);
            append(&row, &keep, 120.0, 32.0);
            let remote = button(&target, "Use Remote…", REMOTE);
            remote.setEnabled(!busy);
            append(&row, &remote, 124.0, 32.0);
        }
        add(&row, 32.0);
    }

    let status_row = actions();
    if busy {
        let spinner = NSProgressIndicator::new(mtm());
        spinner.setStyle(NSProgressIndicatorStyle::Spinning);
        spinner.setIndeterminate(true);
        // SAFETY: a native progress indicator supports startAnimation:.
        unsafe { spinner.startAnimation(None) };
        append(&status_row, &spinner, 16.0, 16.0);
    }
    let status = label(model["status"].as_str().unwrap_or_default(), true);
    status.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
    status.setPreferredMaxLayoutWidth(if busy { 414.0 } else { 438.0 });
    status.setMaximumNumberOfLines(2);
    if conflict {
        status.setTextColor(Some(&NSColor::systemOrangeColor()));
    }
    append(&status_row, &status, if busy { 414.0 } else { 438.0 }, 40.0);
    add(&status_row, 40.0);

    let footer = actions();
    if !remote.is_empty() {
        let disconnect = button(&target, "Disconnect…", DISCONNECT);
        disconnect.setEnabled(!busy);
        append(&footer, &disconnect, 128.0, 32.0);
    }
    let spacer = NSView::initWithFrame(NSView::alloc(mtm()), NSRect::ZERO);
    append(
        &footer,
        &spacer,
        if remote.is_empty() { 204.0 } else { 188.0 },
        1.0,
    );
    if remote.is_empty() {
        let connect = button(&target, "Connect", CONNECT);
        connect.setEnabled(!busy);
        connect.setKeyEquivalent(&string("\r"));
        append(&footer, &connect, 112.0, 32.0);
    }
    let done = button(&target, "Done", DONE);
    done.setKeyEquivalent(&string("\u{1b}"));
    append(&footer, &done, 106.0, 32.0);
    add(&footer, 32.0);
    // The column is laid out from the top of the fixed-size sheet.
    body.addSubview(&column);
    column.setFrame(rect(26.0, 390.0 - 22.0 - height, 438.0, height));
    if fresh {
        let Some(parent) = parent else { return };
        let handler = RcBlock::new(move |_| {
            UI.with(|ui| {
                let mut ui = ui.borrow_mut();
                ui.sheet = None;
                ui.field = None;
                ui.versions = None;
                ui.draft.clear();
            });
        });
        parent.beginSheet_completionHandler(&sheet, Some(&handler));
    }
    if let Some(field) = focus {
        sheet.makeFirstResponder(Some(&field));
    }
}
