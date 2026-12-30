//! Page actions use the current browser pane, even when invoked from the menu bar.
use super::{emit, mtm, root, toolbar};
use objc2::{AnyThread, MainThreadOnly, define_class, rc::Retained, runtime::AnyObject, sel};
use objc2_app_kit::{NSAlert, NSMenu, NSMenuItem, NSSharingServicePicker, NSView};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSPoint, NSRectEdge, NSString, NSURL};

define_class!(
    // SAFETY: Stateless target retained throughout synchronous menu tracking.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct PageTarget;
    unsafe impl NSObjectProtocol for PageTarget {}
    impl PageTarget {
        #[unsafe(method(performPageAction:))]
        fn perform(&self, item: &NSMenuItem) {
            emit(item.tag() as i32,0.,0.);
        }
    }
);

fn anchor(code: usize) -> Retained<NSView> {
    toolbar::tool_button(code)
        .or_else(toolbar::location)
        .filter(|b| b.window().is_some() && !b.isHiddenOrHasHiddenAncestor())
        .map_or_else(root, |b| b.into_super().into_super())
}

fn web_url(raw: &str) -> Option<url::Url> {
    let url = url::Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.host().is_some())
    .then_some(url)
}

impl crate::Engine {
    pub fn share_page(&self, raw: &str, title: &str) {
        let Some(url) =
            web_url(raw).and_then(|u| NSURL::URLWithString(&NSString::from_str(u.as_str())))
        else {
            if let Some(window) = root().window() {
                let alert = NSAlert::new(mtm());
                alert.setMessageText(&NSString::from_str("Open a website to share its link."));
                alert.beginSheetModalForWindow_completionHandler(&window, None);
            }
            return;
        };
        let title = NSString::from_str(title);
        let mut values: Vec<&AnyObject> = vec![&url];
        if title.length() > 0 && !crate::private_window() {
            values.push(&title);
        }
        let items = NSArray::from_slice(&values);
        // SAFETY: The array contains only supported NSURL and NSString objects.
        let picker = unsafe {
            NSSharingServicePicker::initWithItems(NSSharingServicePicker::alloc(), &items)
        };
        let view = anchor(150);
        picker.showRelativeToRect_ofView_preferredEdge(
            view.bounds(),
            &view,
            if view.isFlipped() {
                NSRectEdge::MaxY
            } else {
                NSRectEdge::MinY
            },
        );
    }

    pub fn page_menu(&self, raw: &str) {
        let menu = NSMenu::new(mtm());
        menu.setAutoenablesItems(false);
        let alloc = PageTarget::alloc(mtm()).set_ivars(());
        // SAFETY: NSObject initializes the allocated target on the main thread.
        let target: Retained<PageTarget> = unsafe { objc2::msg_send![super(alloc), init] };
        let web = web_url(raw).is_some();
        for (code, title) in [
            (154, "Reader"),
            (139, "Find on Page…"),
            (0, ""),
            (77, "Zoom In"),
            (78, "Zoom Out"),
            (79, "Actual Size"),
            (0, ""),
            (57, "Add Bookmark…"),
            (158, "Add to Reading List"),
            (150, "Share…"),
            (0, ""),
            (65, "Privacy"),
            (161, "Website Settings…"),
            (153, "Print…"),
            (163, "Save as PDF…"),
        ] {
            if code == 0 {
                menu.addItem(&NSMenuItem::separatorItem(mtm()));
                continue;
            }
            // SAFETY: PageTarget implements performPageAction: and lives until the menu closes.
            unsafe {
                let item = menu.addItemWithTitle_action_keyEquivalent(
                    &NSString::from_str(title),
                    Some(sel!(performPageAction:)),
                    &NSString::from_str(""),
                );
                item.setTarget(Some(&target));
                item.setTag(code);
                item.setEnabled(web || !matches!(code, 154 | 57 | 158 | 150));
            }
        }
        let view = anchor(152);
        let y = if view.isFlipped() {
            view.bounds().size.height
        } else {
            0.
        };
        menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(0., y), Some(&view));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn share_only_credential_free_web_links() {
        for raw in [
            "file:///tmp/private",
            "about:blank",
            "https://user:pass@example.org",
            "javascript:alert(1)",
            "chrome://settings",
        ] {
            assert!(web_url(raw).is_none());
        }
        assert!(web_url("https://example.org/a?q=1#heading").is_some());
    }
}
