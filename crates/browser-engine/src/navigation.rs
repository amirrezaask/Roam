use super::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Navigation {
    pub url: String,
    pub loading: bool,
    pub back: bool,
    pub forward: bool,
    pub error: Option<String>,
    popup: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Address,
    Back,
    Forward,
    Reload,
    Stop,
    DevTools,
    Page,
    Copy,
    Paste,
    Cut,
    SelectAll,
    Undo,
    Redo,
}

unsafe extern "C" {
    fn ply_monitor();
    fn ply_command() -> i32;
    fn ply_focus_shell();
}

wrap_display_handler! {
    struct Location {
        shared: Arc<Shared>,
    }
    impl DisplayHandler {
        fn on_address_change(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut cef::Frame>,
            url: Option<&CefString>,
        ) {
            if frame.is_some_and(|f| f.is_main() != 0)
                && let Some(url) = url
            {
                self.shared.navigation.lock().unwrap().url = url.to_string();
            }
        }
        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            if let Some(title) = title {
                *self.shared.title.lock().unwrap() = title.to_string();
            }
        }
    }
}

wrap_load_handler! {
    struct Load {
        shared: Arc<Shared>,
    }
    impl LoadHandler {
        fn on_loading_state_change(
            &self,
            _browser: Option<&mut Browser>,
            loading: i32,
            back: i32,
            forward: i32,
        ) {
            let mut state = self.shared.navigation.lock().unwrap();
            state.loading = loading != 0;
            state.back = back != 0;
            state.forward = forward != 0;
            if state.loading {
                state.error = None;
            }
        }
        fn on_load_error(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut cef::Frame>,
            code: Errorcode,
            detail: Option<&CefString>,
            failed: Option<&CefString>,
        ) {
            if code != Errorcode::ABORTED && frame.is_some_and(|f| f.is_main() != 0) {
                let mut state = self.shared.navigation.lock().unwrap();
                state.error = Some(
                    detail
                        .map(ToString::to_string)
                        .unwrap_or_else(|| "Page unavailable".into()),
                );
                if let Some(url) = failed {
                    state.url = url.to_string();
                }
            }
        }
    }
}

// Until tabs exist, a user-initiated web popup navigates this pane on the next pump.
wrap_life_span_handler! {
    struct WebLife {
        shared: Arc<Shared>,
    }
    impl LifeSpanHandler {
        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut cef::Frame>,
            _id: i32,
            url: Option<&CefString>,
            _name: Option<&CefString>,
            _disposition: WindowOpenDisposition,
            gesture: i32,
            _features: Option<&PopupFeatures>,
            _window: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra: Option<&mut Option<DictionaryValue>>,
            _no_js: Option<&mut i32>,
        ) -> i32 {
            if gesture != 0
                && let Some(url) = url
            {
                let url = url.to_string();
                if url.starts_with("https://") || url.starts_with("http://") {
                    self.shared.navigation.lock().unwrap().popup = Some(url);
                }
            }
            1
        }
        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            self.shared.closed.store(true, Ordering::Release);
        }
    }
}

wrap_client! {
    struct WebClient {
        shared: Arc<Shared>,
    }
    impl Client {
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(Location::new(self.shared.clone()))
        }
        fn load_handler(&self) -> Option<LoadHandler> {
            Some(Load::new(self.shared.clone()))
        }
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(WebLife::new(self.shared.clone()))
        }
    }
}

impl Engine {
    pub(super) fn open_web_page(&mut self, parent: *mut c_void) {
        let shared = Arc::new(Shared::default());
        let mut client = WebClient::new(shared.clone());
        let info = WindowInfo {
            parent_view: parent,
            runtime_style: RuntimeStyle::ALLOY,
            bounds: Rect {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            ..Default::default()
        };
        // Empty cache path keeps cookies and site storage in memory for M1.
        let mut context =
            request_context_create_context(Some(&RequestContextSettings::default()), None)
                .expect("in-memory web context");
        let browser = browser_host_create_browser_sync(
            Some(&info),
            Some(&mut client),
            Some(&CefString::from("about:blank")),
            Some(&BrowserSettings::default()),
            None,
            Some(&mut context),
        )
        .expect("create Chromium view");
        self.pages.push(Page { browser, shared });
        // SAFETY: install once on the main thread after the Rune window exists.
        unsafe { ply_monitor() };
    }

    pub fn navigation(&self, previous: Option<&Navigation>) -> Option<Navigation> {
        let p = self.pages.first()?;
        let mut state = p.shared.navigation.lock().unwrap();
        let popup = state.popup.take();
        if let Some(url) = popup {
            drop(state);
            self.navigate(&url);
            return None;
        }
        (previous != Some(&*state)).then(|| state.clone())
    }

    pub fn navigate(&self, url: &str) {
        if let Some(frame) = self.pages.first().and_then(|p| p.browser.main_frame()) {
            frame.load_url(Some(&CefString::from(url)));
        }
    }

    pub fn shortcut(&self) -> Option<Action> {
        // SAFETY: drain AppKit's main-thread event queue from Rune's main-thread poll.
        match unsafe { ply_command() } {
            1 => Some(Action::Address),
            2 => Some(Action::Back),
            3 => Some(Action::Forward),
            4 => Some(Action::Reload),
            5 => Some(Action::DevTools),
            6 => Some(Action::Page),
            7 => Some(Action::Copy),
            8 => Some(Action::Paste),
            9 => Some(Action::Cut),
            10 => Some(Action::SelectAll),
            11 => Some(Action::Undo),
            12 => Some(Action::Redo),
            _ => None,
        }
    }

    pub fn action(&self, action: Action) {
        let Some(p) = self.pages.first() else { return };
        let b = &p.browser;
        let Some(host) = b.host() else { return };
        match action {
            Action::Address => {
                host.set_focus(0);
                // SAFETY: parent and native child live on the Rune main thread.
                unsafe { ply_focus_shell() };
            }
            Action::Page => host.set_focus(1),
            Action::Back => b.go_back(),
            Action::Forward => b.go_forward(),
            Action::Reload => b.reload(),
            Action::Stop => b.stop_load(),
            Action::DevTools => {
                if host.has_dev_tools() != 0 {
                    host.close_dev_tools();
                } else {
                    host.show_dev_tools(
                        Some(&WindowInfo::default()),
                        None,
                        Some(&BrowserSettings::default()),
                        None,
                    );
                }
            }
            edit => {
                if let Some(f) = b.focused_frame() {
                    match edit {
                        Action::Copy => f.copy(),
                        Action::Paste => f.paste(),
                        Action::Cut => f.cut(),
                        Action::SelectAll => f.select_all(),
                        Action::Undo => f.undo(),
                        Action::Redo => f.redo(),
                        _ => unreachable!(),
                    }
                }
            }
        }
    }
}
