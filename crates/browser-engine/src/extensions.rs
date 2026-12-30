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

pub(super) fn bundled_bitwarden(profile: &Path, temporary: bool) -> Option<String> {
    if temporary
        || profile
            .join("Default/Extensions")
            .join(super::extension_actions::BITWARDEN)
            .is_dir()
    {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let path = exe.parent()?.parent()?.join("Resources/Bitwarden");
    let value = path.to_str()?;
    (path.join("manifest.json").is_file() && !value.contains(',')).then(|| value.to_owned())
}

pub(super) fn disable_password_saving(context: &RequestContext) {
    let mut disabled = value_create().expect("CEF boolean");
    disabled.set_bool(0);
    for name in [
        "credentials_enable_service",
        "credentials_enable_autosignin",
    ] {
        // CEF requires a non-null output string. Default passes a null pointer.
        let mut error = CefString::from("");
        if context.set_preference(
            Some(&CefString::from(name)),
            Some(&mut disabled),
            Some(&mut error),
        ) == 0
        {
            eprintln!("Cannot disable Chromium {name}: {error}");
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Windows(Rc<RefCell<Vec<Browser>>>);

// Chrome can open windows outside the Alloy pane tree, including first-run
// extension tabs. CEF requires those browsers to close before shutdown too.
thread_local! {
    static CHROME_WINDOWS: Windows = Windows::default();
}

wrap_browser_process_handler! {
    struct BrowserProcess {}
    impl BrowserProcessHandler {
        fn default_client(&self) -> Option<Client> {
            Some(WindowClient::new(Windows::current()))
        }
    }
}

pub(super) fn process_handler() -> BrowserProcessHandler {
    BrowserProcess::new()
}

impl Windows {
    pub(super) fn current() -> Self {
        CHROME_WINDOWS.with(Clone::clone)
    }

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
    fn roam_extensions_unavailable(temporary: bool);
}

impl Engine {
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
