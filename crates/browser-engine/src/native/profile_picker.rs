use std::collections::BTreeSet;

use block2::RcBlock;
use objc2::{MainThreadOnly, Message, msg_send, rc::Retained};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSPopUpButton, NSTextField,
    NSWindow,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use super::{mtm, root};
use crate::profile;

fn string(value: &str) -> Retained<NSString> {
    NSString::from_str(value)
}

fn frame(width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height))
}

fn error(window: &NSWindow, message: &str) {
    let alert = NSAlert::new(mtm());
    alert.setMessageText(&string("Couldn’t open profile"));
    alert.setInformativeText(&string(message));
    alert.addButtonWithTitle(&string("OK"));
    alert.beginSheetModalForWindow_completionHandler(window, None);
}

fn create(window: &NSWindow, base: std::path::PathBuf) {
    let alert = NSAlert::new(mtm());
    alert.setMessageText(&string("Create a profile"));
    alert.setInformativeText(&string(
        "Each profile keeps its own website data, history, and saved tabs.",
    ));
    let name = NSTextField::textFieldWithString(&string(""), mtm());
    name.setPlaceholderString(Some(&string("Profile name")));
    name.setFrame(frame(300.0, 24.0));
    // SAFETY: NSTextField is an NSView accepted by NSAlert as an accessory.
    unsafe {
        let _: () = msg_send![&*alert, setAccessoryView: &*name];
    }
    alert.addButtonWithTitle(&string("Create"));
    alert
        .addButtonWithTitle(&string("Cancel"))
        .setKeyEquivalent(&string("\u{1b}"));
    // The sheet retains the completion and its input until the user responds.
    // Retaining the window also keeps the error sheet's parent valid.
    let parent = window.retain();
    let completion = RcBlock::new(move |response: isize| {
        if response != NSAlertFirstButtonReturn {
            return;
        }
        let value = name.stringValue().to_string();
        let value = value.trim();
        match profile::create_named(&base, value) {
            Ok(created) => {
                if let Err(e) = profile::launch_profile(&base, Some(&created.id)) {
                    error(&parent, &e.to_string());
                }
            }
            Err(e) => error(&parent, &e.to_string()),
        }
    });
    alert.beginSheetModalForWindow_completionHandler(window, Some(&completion));
}

fn show() {
    let Some(window) = root().window() else {
        return;
    };
    if window.attachedSheet().is_some() {
        return;
    }
    let Some(base) = profile::profile_base() else {
        return;
    };
    let current = profile::current_id();
    let named = profile::named_profiles(&base);
    let mut ids = vec![None];
    let popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm()),
        frame(300.0, 28.0),
        false,
    );
    let default = if current.is_none() {
        "Default · Current"
    } else {
        "Default"
    };
    popup.addItemWithTitle(&string(default));
    let mut titles = BTreeSet::from([default.to_owned()]);
    for (index, item) in named.into_iter().enumerate() {
        let selected = current.as_deref() == Some(item.id.as_str());
        let title = if selected {
            format!("{} · Current", item.name)
        } else {
            item.name
        };
        let mut unique = title.clone();
        let mut suffix = 2;
        while !titles.insert(unique.clone()) {
            unique = format!("{title} ({suffix})");
            suffix += 1;
        }
        popup.addItemWithTitle(&string(&unique));
        ids.push(Some(item.id));
        if selected {
            popup.selectItemAtIndex((index + 1) as isize);
        }
    }
    let alert = NSAlert::new(mtm());
    alert.setMessageText(&string("Browser profiles"));
    alert.setInformativeText(&string("Open a profile in its own Roam window."));
    // SAFETY: NSPopUpButton is an NSView accepted by NSAlert as an accessory.
    unsafe {
        let _: () = msg_send![&*alert, setAccessoryView: &*popup];
    }
    alert.addButtonWithTitle(&string("Open"));
    alert.addButtonWithTitle(&string("New Profile…"));
    alert
        .addButtonWithTitle(&string("Cancel"))
        .setKeyEquivalent(&string("\u{1b}"));
    let parent = window.clone();
    let completion = RcBlock::new(move |response: isize| {
        if response == NSAlertSecondButtonReturn {
            create(&parent, base.clone());
        } else if response == NSAlertFirstButtonReturn {
            let index = popup.indexOfSelectedItem();
            let Some(id) = usize::try_from(index).ok().and_then(|i| ids.get(i)) else {
                return;
            };
            if *id != current
                && let Err(e) = profile::launch_profile(&base, id.as_deref())
            {
                error(&parent, &e.to_string());
            }
        }
    });
    alert.beginSheetModalForWindow_completionHandler(&window, Some(&completion));
}

impl crate::Engine {
    pub fn profile_picker(&self) {
        // Private and fallback sessions must never create or open a persistent profile.
        if self.runtime.profile.temporary() {
            if let Some(window) = root().window()
                && window.attachedSheet().is_none()
            {
                error(
                    &window,
                    "Profiles are available in regular browser windows.",
                );
            }
            return;
        }
        show();
    }
}
