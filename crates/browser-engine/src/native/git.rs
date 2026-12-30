use std::cell::RefCell;
use std::ffi::{CString, c_char};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{ClassType, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertSecondButtonReturn, NSAppearanceCustomization, NSBackingStoreType,
    NSBezelStyle, NSButton, NSButtonType, NSColor, NSLineBreakMode, NSPopUpButton, NSTextField,
    NSTextFieldBezelStyle, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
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
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    struct GitBody;
    unsafe impl NSObjectProtocol for GitBody {}
    impl GitBody {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool { true }
    }
);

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
                KEEP => send("keep"),
                DISCONNECT => send("disconnect"),
                RESTORE => {
                    let hash = UI.with(|ui| {
                        let ui = ui.borrow();
                        let index = ui.versions.as_ref()?.indexOfSelectedItem();
                        let entry = ui.history.get(usize::try_from(index).ok()?)?;
                        Some(entry.split(' ').next()?.to_owned())
                    });
                    if let Some(hash) = hash {
                        confirm(format!("restore {hash}"), "Restore this version?");
                    }
                }
                REMOTE => confirm("remote".to_owned(), "Use remote settings?"),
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

fn label(body: &NSView, frame: NSRect, title: &str, muted: bool) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&string(title), mtm());
    label.setFrame(frame);
    label.setFont(Some(&font(
        if muted { 12.0 } else { 13.0 },
        if muted { 0.23 } else { 0.0 },
    )));
    label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    if muted {
        label.setTextColor(Some(&NSColor::secondaryLabelColor()));
    }
    body.addSubview(&label);
    label
}

fn button(
    body: &NSView,
    target: &GitTarget,
    frame: NSRect,
    title: &str,
    tag: isize,
) -> Retained<NSButton> {
    let b = NSButton::initWithFrame(NSButton::alloc(mtm()), frame);
    b.setTitle(&string(title));
    b.setBezelStyle(NSBezelStyle::Push);
    b.setTag(tag);
    // SAFETY: the retained target implements gitAction: and outlives the controls.
    unsafe {
        b.setTarget(Some(target));
        b.setAction(Some(sel!(gitAction:)));
    }
    body.addSubview(&b);
    b
}

fn confirm(action: String, title: &str) {
    let sheet = UI.with(|ui| ui.borrow().sheet.clone());
    let Some(sheet) = sheet else { return };
    let alert = NSAlert::new(mtm());
    alert.setMessageText(&string(title));
    alert.setInformativeText(&string("This replaces the portable settings, bookmarks, saved groups and filter presets. The previous version stays in Git."));
    alert.addButtonWithTitle(&string("Cancel"));
    alert.addButtonWithTitle(&string("Replace"));
    let handler = RcBlock::new(move |response| {
        if response == NSAlertSecondButtonReturn {
            send(action.clone());
        }
    });
    alert.beginSheetModalForWindow_completionHandler(&sheet, Some(&handler));
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_git_request() -> *const c_char {
    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        let Some(pending) = ui.pending.take() else {
            return std::ptr::null();
        };
        // Actions are constructed from UI text, which may contain a NUL in a pasted value.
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
                rect(0.0, 0.0, 490.0, 358.0),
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
        ui.target
            .get_or_insert_with(|| {
                let this = GitTarget::alloc(mtm()).set_ivars(());
                // SAFETY: NSObject's initializer consumes the allocated instance.
                unsafe { msg_send![super(this), init] }
            })
            .clone()
    });
    let this = GitBody::alloc(mtm()).set_ivars(());
    // SAFETY: NSView's initializer consumes the allocated instance.
    let body: Retained<GitBody> =
        unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 490.0, 358.0)] };
    sheet.setContentView(Some(&body));
    let busy = model["busy"].as_bool().unwrap_or(false);
    let conflict = model["conflict"].as_bool().unwrap_or(false);
    let remote = model["remote"].as_str().unwrap_or_default();
    let title = label(&body, rect(26.0, 20.0, 430.0, 28.0), "Git Sync", false);
    title.setFont(Some(&font(20.0, 0.3)));
    label(
        &body,
        rect(27.0, 52.0, 440.0, 20.0),
        "Settings, shortcuts, bookmarks, saved groups and public filter presets",
        true,
    );
    let mut focus = None;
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
    if remote.is_empty() {
        label(&body, rect(26.0, 100.0, 430.0, 20.0), "Repository", false);
        let field =
            NSTextField::initWithFrame(NSTextField::alloc(mtm()), rect(26.0, 128.0, 438.0, 27.0));
        field.setPlaceholderString(Some(&string(
            "HTTPS, ssh://git@host/path or an absolute path",
        )));
        let draft = UI.with(|ui| ui.borrow().draft.clone());
        field.setStringValue(&string(&draft));
        field.setBezelStyle(NSTextFieldBezelStyle::RoundedBezel);
        body.addSubview(&field);
        label(
            &body,
            rect(27.0, 165.0, 440.0, 20.0),
            "Use a trusted private repository. Roam uses a separate roam branch.",
            true,
        );
        label(
            &body,
            rect(27.0, 186.0, 440.0, 20.0),
            "Changes commit locally. Publishing is off until you choose to push.",
            true,
        );
        let connect = button(
            &body,
            &target,
            rect(350.0, 218.0, 118.0, 32.0),
            "Connect",
            CONNECT,
        );
        connect.setKeyEquivalent(&string("\r"));
        UI.with(|ui| ui.borrow_mut().field = Some(field.clone()));
        focus = Some(field);
    } else {
        UI.with(|ui| ui.borrow_mut().draft.clear());
        let path = label(&body, rect(27.0, 85.0, 436.0, 21.0), remote, false);
        path.setToolTip(Some(&string(remote)));
        path.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        let auto = button(
            &body,
            &target,
            rect(25.0, 118.0, 200.0, 24.0),
            "Push automatically",
            TOGGLE,
        );
        auto.setButtonType(NSButtonType::Switch);
        auto.setState(if model["auto"].as_bool().unwrap_or(false) {
            1
        } else {
            0
        });
        button(
            &body,
            &target,
            rect(248.0, 112.0, 112.0, 32.0),
            "Sync Now",
            PULL,
        );
        button(
            &body,
            &target,
            rect(360.0, 112.0, 106.0, 32.0),
            "Push",
            PUSH,
        );
        let versions = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm()),
            rect(21.0, 166.0, 320.0, 30.0),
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
        body.addSubview(&versions);
        if history.len() > 1 {
            versions.selectItemAtIndex(1);
        }
        UI.with(|ui| ui.borrow_mut().versions = Some(versions));
        let restore = button(
            &body,
            &target,
            rect(352.0, 165.0, 114.0, 32.0),
            "Restore…",
            RESTORE,
        );
        restore.setEnabled(history.len() > 1);
        if conflict {
            button(
                &body,
                &target,
                rect(20.0, 217.0, 156.0, 32.0),
                "Keep Local",
                KEEP,
            );
            button(
                &body,
                &target,
                rect(182.0, 217.0, 156.0, 32.0),
                "Use Remote…",
                REMOTE,
            );
        }
        button(
            &body,
            &target,
            rect(20.0, 306.0, 124.0, 32.0),
            "Disconnect",
            DISCONNECT,
        );
    }
    let status = label(
        &body,
        rect(27.0, 257.0, 436.0, 41.0),
        model["status"].as_str().unwrap_or_default(),
        true,
    );
    status.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
    status.setMaximumNumberOfLines(2);
    if conflict {
        status.setTextColor(Some(&NSColor::systemOrangeColor()));
    }
    if busy {
        for child in body.subviews().iter() {
            if child.isKindOfClass(NSButton::class()) {
                // SAFETY: only NSButton subclasses receive setEnabled: here.
                let _: () = unsafe { msg_send![&*child, setEnabled: false] };
            }
        }
    }
    let done = button(
        &body,
        &target,
        rect(360.0, 306.0, 106.0, 32.0),
        "Done",
        DONE,
    );
    done.setKeyEquivalent(&string("\u{1b}"));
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
        // SAFETY: NSTextField is an NSResponder.
        sheet.makeFirstResponder(Some(&field));
    }
}
