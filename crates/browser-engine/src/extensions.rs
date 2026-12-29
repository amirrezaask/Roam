//! Chrome UI lives outside the Alloy pane tree, on the same global profile.
use super::Engine;
use cef::*;
use std::{cell::RefCell, path::Path, rc::Rc};

pub enum ExtensionPage {
    Manager,
    SiteSettings,
    Store,
    Bitwarden,
}
impl ExtensionPage {
    pub(super) fn url(self) -> &'static str {
        match self {
            Self::SiteSettings => "chrome://settings/content",
            Self::Manager => "chrome://extensions/",
            Self::Store => "https://chromewebstore.google.com/category/extensions",
            Self::Bitwarden => {
                "https://chromewebstore.google.com/detail/bitwarden-password-manage/nngceckbapebfimnlniiiahkandclblb"
            }
        }
    }
}

fn first_offer(path: &Path, temporary: bool) -> bool {
    if temporary || path.join("ply-bitwarden-offered").exists() {
        return false;
    }
    match std::fs::File::create_new(path.join("roam-bitwarden-offered")) {
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(e) => {
            eprintln!("Could not record Bitwarden offer: {e}");
            false
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Windows(Rc<RefCell<Vec<Browser>>>);

impl Windows {
    pub(super) fn close(&self) {
        // Closing may synchronously remove a tab from the list.
        let tabs = self.0.borrow().clone();
        for tab in tabs {
            if let Some(host) = tab.host() {
                host.close_browser(1);
            }
        }
    }

    pub(super) fn empty(&self) -> bool {
        self.0.borrow().is_empty()
    }
}

wrap_life_span_handler! {
    struct WindowLife { windows: Windows, }
    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            if let Some(browser) = browser {
                self.windows.0.borrow_mut().push(browser.clone());
            }
        }
        fn on_before_close(&self, browser: Option<&mut Browser>) {
            if let Some(browser) = browser {
                self.windows.0.borrow_mut().retain(|tab| tab.identifier() != browser.identifier());
            }
        }
    }
}
wrap_client! {
    struct WindowClient { windows: Windows, }
    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(WindowLife::new(self.windows.clone()))
        }
    }
}

unsafe extern "C" {
    fn roam_offer_bitwarden();
    fn roam_extensions_unavailable(temporary: bool);
}

impl Engine {
    pub(super) fn offer_bitwarden(&self) {
        let profile = &self.runtime.profile;
        if first_offer(&profile.path, profile.temporary()) {
            // SAFETY: The first pane and AppKit event queue are ready on the main thread.
            unsafe { roam_offer_bitwarden() };
        }
    }

    pub fn open_extensions(&self, page: ExtensionPage) {
        self.open_extension_url(page.url());
    }

    /// The location field passes a normalized HTTP(S) URL. Match the complete
    /// origin so a lookalike host cannot open a Chromium management window.
    pub fn open_store_address(&self, url: &str) -> bool {
        if self.runtime.profile.temporary()
            || !url.starts_with("https://chromewebstore.google.com/")
        {
            return false;
        }
        self.open_extension_url(url);
        true
    }

    fn open_extension_url(&self, url: &str) {
        let temporary = self.runtime.profile.temporary();
        if temporary || !self.extension_windows.open(url) {
            // SAFETY: Menu actions run on the AppKit thread.
            unsafe { roam_extensions_unavailable(temporary) };
        }
    }
}

impl Windows {
    pub(super) fn popup(
        &self,
        parent_view: *mut std::ffi::c_void,
        bounds: Rect,
        url: &str,
    ) -> Option<Browser> {
        self.create(
            &WindowInfo {
                parent_view,
                bounds,
                runtime_style: RuntimeStyle::ALLOY,
                ..Default::default()
            },
            url,
        )
    }
    pub(super) fn open(&self, url: &str) -> bool {
        self.create(
            &WindowInfo {
                runtime_style: RuntimeStyle::CHROME,
                ..Default::default()
            },
            url,
        )
        .is_some()
    }
    fn create(&self, info: &WindowInfo, url: &str) -> Option<Browser> {
        let mut client = WindowClient::new(self.clone());
        browser_host_create_browser_sync(
            Some(info),
            Some(&mut client),
            Some(&CefString::from(url)),
            Some(&BrowserSettings::default()),
            None,
            None,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_offer_once_per_persistent_profile() {
        let dir = std::env::temp_dir().join(format!("roam-offer-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        assert!(!first_offer(&dir, true));
        assert_eq!(dir.read_dir().unwrap().count(), 0);
        assert!(first_offer(&dir, false));
        assert!(!first_offer(&dir, false));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
