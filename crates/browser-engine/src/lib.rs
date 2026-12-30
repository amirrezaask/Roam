//! CEF and AppKit share the main thread.
mod agent;
mod agent_server;
mod agent_turns;
mod permissions;
mod profile;
mod protection;
pub use profile::{data_dir, private_window};
mod chromium_tabs;
mod downloads;
mod extension_actions;
mod extensions;
mod external;
pub use extensions::ExtensionPage;
pub use external::local_file_url;
mod native;
pub use native::Library;
mod navigation;
mod page_navigation;
mod reader;
mod topics;
mod unload;
use cef::{args::Args, library_loader::LibraryLoader, *};
pub use navigation::site;
pub use navigation::{Action, Input, Navigation, Placement, Tile};
pub use page_navigation::HistoryEntry;
use std::{
    ffi::c_void,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
pub use topics::organize_tabs;

unsafe extern "C" {
    fn roam_bootstrap(regular: bool);
    #[cfg(debug_assertions)]
    fn roam_insert(bytes: *const u8, length: usize);
    fn roam_detach(handle: *mut c_void);
    fn roam_parent() -> *mut c_void;
}

#[derive(Default)]
struct Shared {
    blocked: std::sync::atomic::AtomicUsize,
    closed: AtomicBool,
    renderer_crashed: AtomicBool,
    unload_protected: AtomicBool,
    navigation_epoch: std::sync::atomic::AtomicUsize,
    title: Mutex<String>,
    navigation: Mutex<Navigation>,
    pane: usize,
    events: Arc<Mutex<PageEvents>>,
}

#[derive(Default)]
struct PageEvents {
    changed: std::collections::BTreeSet<usize>,
    links: std::collections::VecDeque<(usize, Placement, String)>,
}
wrap_life_span_handler! {
    struct Life {
        shared: Arc<Shared>,
    }
    impl LifeSpanHandler {
        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            self.shared.closed.store(true, Ordering::Release);
        }
    }
}
wrap_display_handler! {
    struct Display {
        shared: Arc<Shared>,
    }
    impl DisplayHandler {
        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            if let Some(title) = title {
                *self.shared.title.lock().unwrap() = title.to_string();
            }
        }
    }
}
/// Keep first-run extension windows out of the isolated library UI test.
pub fn library_fixture() -> bool {
    cfg!(debug_assertions)
        && std::env::var("ROAM_CHECK_LIBRARY").as_deref() == Ok("1")
        && std::env::var_os("ROAM_DATA_DIR").is_some_and(|root| {
            std::env::var_os("ROAM_CONFIG_DIR").as_ref() == Some(&root)
                && std::path::Path::new(&root)
                    .join(".library-fixture")
                    .is_file()
        })
        && std::env::var("ROAM_CHECK_M5_URL").is_ok_and(|url| url.starts_with("http://127.0.0.1:"))
}

// Only debug builds may load an unpacked extension from the isolated fixture.
fn extension_fixture() -> bool {
    cfg!(debug_assertions)
        && !private_window()
        && std::env::var("ROAM_CHECK_EXTENSIONS").as_deref() == Ok("1")
        && std::env::var("ROAM_CHECK_M5_URL").is_ok_and(|url| {
            url.strip_prefix("http://127.0.0.1:")
                .and_then(|tail| tail.strip_suffix('/'))
                .is_some_and(|port| port.parse::<u16>().is_ok())
        })
        && std::env::var_os("ROAM_DATA_DIR").is_some_and(|root| {
            let root = std::path::Path::new(&root);
            root.is_absolute()
                && root.join("extension/manifest.json").is_file()
                && root.join("startup.toml").is_file()
        })
}

// Mock Keychain is restricted to disposable storage.
wrap_app! {
    struct BrowserApp { temporary: bool, bitwarden: Option<String>, }
    impl App {
        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(extensions::process_handler())
        }
        fn on_before_command_line_processing(
            &self,
            _process: Option<&CefString>,
            cmd: Option<&mut CommandLine>,
        ) {
            if let Some(cmd) = cmd {
                // Loopback fixture captures unexpected browser traffic during checks.
                if self.temporary
                    && let Ok(port)=std::env::var("ROAM_FIXTURE_PROXY")
                    && port.parse::<u16>().is_ok()
                    && std::env::var("ROAM_CHECK_M5_URL").as_deref()==Ok(format!("http://127.0.0.1:{port}/").as_str())
                {
                    cmd.append_switch_with_value(Some(&CefString::from("proxy-server")),
                        Some(&CefString::from(format!("http://127.0.0.1:{port}").as_str())));
                }
                if let Some(path) = &self.bitwarden {
                    cmd.append_switch_with_value(Some(&CefString::from("load-extension")),
                        Some(&CefString::from(path.as_str())));
                }
                if (self.temporary && chromium_tabs::fixture() || extension_fixture())
                    && let Ok(root) = std::env::var("ROAM_DATA_DIR")
                    && !root.contains(',')
                    && std::path::Path::new(&root).is_absolute()
                {
                    // Live windows ignore CLI switches. Only load the local check's fixture.
                    cmd.append_switch_with_value(Some(&CefString::from("load-extension")),
                        Some(&CefString::from(format!("{root}/extension").as_str())));
                }
                if self.temporary || extension_fixture() {
                    cmd.append_switch(Some(&CefString::from("use-mock-keychain")));
                }
                let key=CefString::from("disable-features");
                let previous=CefString::from(&cmd.switch_value(Some(&key))).to_string();
                let mut features=previous;
                if !features.is_empty(){features.push(',');}
                features.push_str("NetworkTimeServiceQuerying,OptimizationHints,AutofillServerCommunication,SearchEnginePreconnect,PreconnectToSearch,AimEnabled,AimServerRequestOnStartupEnabled,AimServerEligibilityEnabled");
                cmd.remove_switch(Some(&key));
                cmd.append_switch_with_value(Some(&key),Some(&CefString::from(features.as_str())));
                for name in [
                    "disable-background-networking",
                    "disable-sync",
                    "disable-component-update",
                    "disable-breakpad",
                    "disable-crash-reporter",
                    "disable-domain-reliability",
                    "metrics-recording-only",
                    "no-first-run",
                ] {
                    cmd.append_switch(Some(&CefString::from(name)));
                }
            }
        }
    }
}
struct Page {
    dock: Option<*mut std::ffi::c_void>,
    id: usize,
    browser: Browser,
    shared: Arc<Shared>,
    history: std::cell::RefCell<page_navigation::State>,
}
// Retain the framework until AppKit has drained delayed AppKit callbacks.
pub struct Runtime {
    profile: profile::Profile,
    _library: LibraryLoader,
}
pub struct Engine {
    agents: agent::Hub,
    stopped: bool,
    extension_profile: bool,
    tab_backed: bool,
    pending_focus: std::cell::Cell<Option<usize>>,
    surfaces: std::collections::BTreeMap<usize, std::ptr::NonNull<std::ffi::c_void>>,
    context: Option<RequestContext>,
    extension_toolbar: extension_actions::Toolbar,
    extension_windows: extensions::Windows,
    pages: Vec<Page>,
    unload_probe: Option<unload::Probe>,
    page_index: std::collections::HashMap<usize, usize>,
    events: Arc<Mutex<PageEvents>>,
    retiring: Vec<Arc<Shared>>,
    runtime: std::rc::Rc<Runtime>,
}
impl Engine {
    pub fn browser(remember: bool) -> Self {
        // Load rules during CEF bootstrap. The scope joins before the first
        // pump can create a page or issue any navigation requests.
        std::thread::scope(|scope| {
            scope.spawn(|| privacy::start(data_dir()).tick());
            Self::initialize(remember)
        })
    }
    fn initialize(remember: bool) -> Self {
        let exe = std::env::current_exe().unwrap();
        let loader = LibraryLoader::new(&exe, false);
        assert!(loader.load());
        api_hash(sys::CEF_API_VERSION_LAST, 0);
        // SAFETY: called once on the main thread before the application starts.
        unsafe {
            roam_bootstrap(
                !private_window()
                    && !std::env::args_os()
                        .nth(1)
                        .is_some_and(|s| s == "--open-group"),
            )
        };
        let args = Args::new();
        let main = Some(args.as_main_args());
        assert_eq!(execute_process(main, None, std::ptr::null_mut()), -1);
        let profile = profile::Profile::new(remember);
        let temporary = profile.temporary();
        // Decide after acquiring the profile lock. A secondary launch may have
        // requested persistent storage but fallen back to an isolated profile.
        let extension_profile = !temporary || chromium_tabs::fixture();
        let path = CefString::from(profile.path.to_str().unwrap());
        let settings = Settings {
            external_message_pump: 1,
            command_line_args_disabled: 1,
            cache_path: if extension_profile {
                path.clone()
            } else {
                CefString::default()
            },
            root_cache_path: path,
            ..Default::default()
        };
        let mut app = BrowserApp::new(
            temporary,
            if extension_fixture() || library_fixture() {
                None
            } else {
                extensions::bundled_bitwarden(&profile.path, temporary)
            },
        );
        assert_eq!(
            initialize(main, Some(&settings), Some(&mut app), std::ptr::null_mut()),
            1
        );
        let flags = command_line_get_global().expect("CEF command line");
        assert_eq!(
            flags.has_switch(Some(&CefString::from("use-mock-keychain"))),
            i32::from(temporary || extension_fixture())
        );
        assert_eq!(flags.has_switch(Some(&CefString::from("no-sandbox"))), 0);
        if temporary {
            eprintln!("Roam disposable profile: mock Keychain enabled, sandbox enabled");
        }
        Self {
            stopped: false,
            extension_profile,
            pending_focus: Default::default(),
            tab_backed: chromium_tabs::enabled(
                extension_profile,
                std::env::var("ROAM_CHROMIUM_TABS").ok().as_deref(),
            ),
            surfaces: Default::default(),
            agents: Default::default(),
            context: None,
            extension_toolbar: Default::default(),
            extension_windows: extensions::Windows::current(),
            pages: Vec::new(),
            unload_probe: None,
            page_index: Default::default(),
            events: Default::default(),
            retiring: Vec::new(),
            runtime: std::rc::Rc::new(Runtime {
                profile,
                _library: loader,
            }),
        }
    }
    pub fn runtime(&self) -> std::rc::Rc<Runtime> {
        self.runtime.clone()
    }
    pub fn pump(&mut self) {
        if self.stopped {
            return;
        }
        do_message_loop_work();
        downloads::pump();
        permissions::pump();
        self.privacy_tick();
        if self.extension_toolbar.watching() {
            self.extension_toolbar
                .pump(&self.runtime.profile.path, &self.extension_windows);
        }
        self.retiring.retain(|p| !p.closed.load(Ordering::Acquire));
        // A live window can have only native panes after the initial browser closes.
        if self.context.is_some() || !self.pages.is_empty() {
            return;
        }
        // SAFETY: wait until the native workspace has installed its root view.
        if unsafe { roam_parent() }.is_null() {
            return;
        }
        self.open_web_page(0);
        extensions::disable_password_saving(self.context.as_ref().unwrap());
        if self.extension_profile {
            self.extension_toolbar.watch(self.context.as_ref().unwrap());
        }
    }
    /// Drive the real toolbar and manager in the isolated extension check.
    pub fn check_extension_toolbar(&self, close: bool) -> bool {
        assert!(extension_fixture() && !self.runtime.profile.temporary());
        let id = std::env::var("ROAM_EXTENSION_ID").expect("fixture extension ID");
        if !self.extension_toolbar.fixture_ready(&id) {
            return false;
        }
        self.extension_toolbar.probe(close);
        if close {
            self.open_extensions(ExtensionPage::Manager);
            assert!(
                !self.extension_windows.empty(),
                "extension manager did not open"
            );
        }
        true
    }

    pub fn checking_tabs(&self) -> bool {
        chromium_tabs::fixture()
    }

    pub fn probe_toolbar(&self, close: bool) {
        if !self.checking_tabs() || !self.extension_toolbar.watching() {
            return;
        }
        if self.checking_tabs() {
            // The split pages have been sampling for several seconds by
            // the time the fixture opens the third page.
            for page in self.pages.iter().take(2) {
                let sample = roam_tab_sample(page.browser.identifier());
                if self.pages.len() >= 3 {
                    assert!(
                        sample.memory > 0 && sample.cpu >= 0.,
                        "missing split pane usage"
                    );
                }
            }
        }
        self.extension_toolbar.probe(close);
    }
    pub fn click(&self, i: usize, x: i32, y: i32) {
        if let Some(host) = self.pages.get(i).and_then(|p| p.browser.host()) {
            host.set_focus(1);
            let event = MouseEvent { x, y, modifiers: 0 };
            for up in [0, 1] {
                host.send_mouse_click_event(Some(&event), MouseButtonType::LEFT, up, 1);
            }
        }
    }
    pub fn scroll(&self, i: usize, dy: i32) {
        if let Some(host) = self.pages.get(i).and_then(|p| p.browser.host()) {
            host.send_mouse_wheel_event(
                Some(&MouseEvent {
                    x: 80,
                    y: 100,
                    modifiers: 0,
                }),
                0,
                dy,
            );
        }
    }
    /// Insert text through the active native responder for the smoke check.
    #[cfg(debug_assertions)]
    pub fn check_insert_text(&self, text: &str) {
        // SAFETY: AppKit copies the UTF-8 bytes synchronously on the main thread.
        unsafe { roam_insert(text.as_ptr(), text.len()) };
    }
    #[cfg(debug_assertions)]
    pub fn check_scroll(&self, id: usize, dy: i32) {
        let index = *self.page_index.get(&id).expect("live smoke page");
        self.scroll(index, dy);
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}
impl Engine {
    pub fn stop(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        // SAFETY: cancel AppKit sampling on the UI thread before CEF stops.
        unsafe { navigation::roam_hide_tab_usage() };
        self.cancel_unload();
        self.extension_toolbar.stop();
        self.extension_windows.close();
        self.agents.shutdown();
        while let Some(&id) = self.surfaces.keys().next() {
            self.close_pane(id);
        }
        // SAFETY: all native surfaces have been retired on the main thread.
        unsafe { navigation::roam_terminal_shutdown() };
        permissions::shutdown();
        downloads::shutdown();
        for p in &self.pages {
            if let Some(dock) = p.dock {
                navigation::undock(dock);
                if let Some(host) = p.browser.host() {
                    host.close_browser(1);
                }
            }
        }
        for p in &self.pages {
            if p.dock.is_none()
                && !p.shared.closed.load(Ordering::Acquire)
                && let Some(h) = p.browser.host()
            {
                if h.has_dev_tools() != 0 {
                    h.close_dev_tools();
                }
                navigation::remove(&h);
            }
        }
        let start = Instant::now();
        while !self.extension_windows.empty()
            || self
                .retiring
                .iter()
                .any(|p| !p.closed.load(Ordering::Acquire))
            || self
                .pages
                .iter()
                .any(|p| !p.shared.closed.load(Ordering::Acquire))
        {
            if start.elapsed() > Duration::from_secs(5) {
                for p in &self.pages {
                    eprintln!(
                        "page {} closed {}",
                        p.id,
                        p.shared.closed.load(Ordering::Acquire)
                    );
                }
                eprintln!("retiring {}", self.retiring.len());
                eprintln!("CEF close timeout");
                std::process::exit(1);
            }
            do_message_loop_work();
            std::thread::sleep(Duration::from_millis(2));
        }
        self.pages.clear();
        self.page_index.clear();
        self.context = None;
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        shutdown();

        eprintln!("CEF shutdown complete");
    }
}
impl Engine {
    pub fn browser_identifier(&self, pane: usize) -> Option<i32> {
        self.page(pane).map(|page| page.browser.identifier())
    }
}

#[repr(C)]
struct TabSample {
    memory: i64,
    cpu: f64,
}

// AppKit calls only on the CEF UI thread while a tab card is open.
#[unsafe(no_mangle)]
extern "C" fn roam_tab_sample(browser: i32) -> TabSample {
    let unknown = TabSample {
        memory: -1,
        cpu: -1.,
    };
    TASKS.with_borrow_mut(|tasks| {
        if tasks.is_none() {
            *tasks = cef::task_manager_get();
        }
        let Some(manager) = tasks else {
            return unknown;
        };
        let task = manager.task_id_for_browser_id(browser);
        // The generated task_info wrapper writes into a temporary clone.
        let mut info: sys::cef_task_info_t = cef::TaskInfo::default().into();
        let raw = manager.get_raw();
        // SAFETY: manager owns the live UI-thread object for this call. The sized
        // output is initialized above and its CEF-owned title is released once.
        let ok = unsafe {
            let Some(read) = (*raw).get_task_info else {
                return unknown;
            };
            let success = task >= 0 && read(raw, task, &mut info) != 0;
            sys::cef_string_utf16_clear(&mut info.title);
            success
        };
        if !ok || info.memory == 0 {
            return unknown;
        }
        TabSample {
            memory: info.memory,
            cpu: info.cpu_usage,
        }
    })
}

// CEF samples asynchronously over the lifetime of the task manager.
thread_local! {
    static TASKS: std::cell::RefCell<Option<TaskManager>> = const { std::cell::RefCell::new(None) };
}

#[unsafe(no_mangle)]
extern "C" fn roam_end_sampling() {
    TASKS.set(None);
}
