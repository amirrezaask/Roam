//! CEF and Rune share the main thread.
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
mod navigation;
mod topics;
mod unload;
use cef::{args::Args, library_loader::LibraryLoader, *};
pub use navigation::site;
pub use navigation::{Action, Input, Navigation, Placement, Tile};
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
    fn roam_begin_pump() -> bool;
    fn roam_end_pump();
    fn roam_insert(bytes: *const u8, length: usize);
    fn roam_number() -> i64;
    fn roam_detach(handle: *mut c_void);
    fn roam_parent() -> *mut c_void;
    fn roam_scale() -> f64;
    fn roam_place(handle: *mut c_void, x: i32, y: i32, w: i32, h: i32, hidden: bool);
}

#[derive(Default)]
struct Surface {
    rect: Rect,
    scale: f32,
    frame: Option<Frame>,
    spare: Vec<u8>,
}
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
#[derive(Default)]
struct Shared {
    blocked: std::sync::atomic::AtomicUsize,
    surface: Mutex<Surface>,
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
fn swizzle(bytes: &mut [u8]) {
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
}
wrap_render_handler! {
    struct Paint {
        shared: Arc<Shared>,
    }
    impl RenderHandler {
        fn view_rect(&self, _browser: Option<&mut Browser>, rect: Option<&mut Rect>) {
            if let Some(r) = rect {
                *r = self.shared.surface.lock().unwrap().rect.clone();
            }
        }
        fn screen_info(&self, _browser: Option<&mut Browser>, info: Option<&mut ScreenInfo>) -> i32 {
            let Some(info) = info else { return 0 };
            let s = self.shared.surface.lock().unwrap();
            info.device_scale_factor = s.scale;
            info.rect = s.rect.clone();
            info.available_rect = s.rect.clone();
            1
        }
        fn on_paint(
            &self,
            _browser: Option<&mut Browser>,
            kind: PaintElementType,
            _dirty: Option<&[Rect]>,
            buffer: *const u8,
            w: i32,
            h: i32,
        ) {
            if kind != PaintElementType::VIEW || buffer.is_null() || w <= 0 || h <= 0 {
                return;
            }
            let mut s = self.shared.surface.lock().unwrap();
            let mut rgba = std::mem::take(&mut s.spare);
            rgba.clear();
            // SAFETY: CEF supplies a complete w×h BGRA view valid for this callback only.
            rgba.extend_from_slice(unsafe {
                std::slice::from_raw_parts(buffer, w as usize * h as usize * 4)
            });
            swizzle(&mut rgba);
            s.frame = Some(Frame {
                width: w as u32,
                height: h as u32,
                rgba,
            });
        }
    }
}
wrap_client! {
    struct ProbeClient {
        shared: Arc<Shared>,
        offscreen: bool,
    }
    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(Life::new(self.shared.clone()))
        }
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(Display::new(self.shared.clone()))
        }
        fn render_handler(&self) -> Option<RenderHandler> {
            self.offscreen.then(|| Paint::new(self.shared.clone()))
        }
    }
}
// Mock Keychain is restricted to disposable storage.
wrap_app! {
    struct BrowserApp { temporary: bool, bitwarden: Option<String>, }
    impl App {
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
                if self.temporary && chromium_tabs::fixture()
                    && let Ok(root) = std::env::var("ROAM_DATA_DIR")
                    && !root.contains(',')
                    && std::path::Path::new(&root).is_absolute()
                {
                    // Live windows ignore CLI switches. Only load the local check's fixture.
                    cmd.append_switch_with_value(Some(&CefString::from("load-extension")),
                        Some(&CefString::from(format!("{root}/extension").as_str())));
                }
                if self.temporary {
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
}
// Retain the framework until Rune has drained delayed AppKit callbacks.
pub struct Runtime {
    profile: profile::Profile,
    _library: LibraryLoader,
}
pub struct Engine {
    agents: agent::Hub,
    stopped: bool,
    live: bool,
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
    offscreen: bool,
    runtime: std::rc::Rc<Runtime>,
}
impl Engine {
    pub fn start(offscreen: bool) -> Self {
        Self::initialize(offscreen, false, false)
    }
    pub fn browser(remember: bool) -> Self {
        // Load rules during CEF bootstrap. The scope joins before the first
        // pump can create a page or issue any navigation requests.
        std::thread::scope(|scope| {
            scope.spawn(|| privacy::start(data_dir()).tick());
            Self::initialize(false, true, remember)
        })
    }
    fn initialize(offscreen: bool, live: bool, remember: bool) -> Self {
        let exe = std::env::current_exe().unwrap();
        let loader = LibraryLoader::new(&exe, false);
        assert!(loader.load());
        api_hash(sys::CEF_API_VERSION_LAST, 0);
        // SAFETY: called once on the main thread before Rune creates NSApplication.
        unsafe {
            roam_bootstrap(
                live && !private_window()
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
            command_line_args_disabled: live.into(),
            windowless_rendering_enabled: offscreen.into(),
            // M0 also exercises an extension inside its own disposable directory.
            cache_path: if !extension_profile
                && (live || std::env::var_os("ROAM_EXTENSION_FIXTURE").is_none())
            {
                CefString::default()
            } else {
                path.clone()
            },
            root_cache_path: path,
            ..Default::default()
        };
        let mut app = BrowserApp::new(
            temporary,
            extensions::bundled_bitwarden(&profile.path, temporary),
        );
        assert_eq!(
            initialize(main, Some(&settings), Some(&mut app), std::ptr::null_mut()),
            1
        );
        let flags = command_line_get_global().expect("CEF command line");
        assert_eq!(
            flags.has_switch(Some(&CefString::from("use-mock-keychain"))),
            i32::from(temporary)
        );
        assert_eq!(flags.has_switch(Some(&CefString::from("no-sandbox"))), 0);
        if temporary {
            eprintln!("Roam disposable profile: mock Keychain enabled, sandbox enabled");
        }
        Self {
            stopped: false,
            live,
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
            extension_windows: Default::default(),
            pages: Vec::new(),
            unload_probe: None,
            page_index: Default::default(),
            events: Default::default(),
            retiring: Vec::new(),
            offscreen,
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
        // SAFETY: this poll runs on AppKit’s main thread. A nested CEF pump
        // would consume mouse-up events owned by AppKit tracking loops.
        if self.stopped || !unsafe { roam_begin_pump() } {
            return;
        }
        do_message_loop_work();
        // SAFETY: balances the successful main-thread entry above.
        unsafe { roam_end_pump() };
        if self.live {
            downloads::pump();
            permissions::pump();
            self.privacy_tick();
        }
        if self.extension_toolbar.watching() {
            self.extension_toolbar
                .pump(&self.runtime.profile.path, &self.extension_windows);
        }
        self.retiring.retain(|p| !p.closed.load(Ordering::Acquire));
        // A live window can have only native panes after the initial browser closes.
        if self.context.is_some() || !self.pages.is_empty() {
            return;
        }
        // SAFETY: parent is borrowed from the live Rune window on the main thread.
        let parent = unsafe { roam_parent() };
        if parent.is_null() {
            return;
        }
        // SAFETY: the Rune content view is live on the main thread.
        let number = unsafe { roam_number() };
        eprintln!("probe window {number} scale {}", scale());
        if self.live {
            self.open_web_page(0);
            extensions::disable_password_saving(self.context.as_ref().unwrap());
            if self.extension_profile {
                self.extension_toolbar.watch(self.context.as_ref().unwrap());
            }
            return;
        }
        for index in 0..2 {
            let shared = Arc::new(Shared::default());
            let bounds = Rect {
                x: 0,
                y: 0,
                width: 400,
                height: 400,
            };
            {
                let mut s = shared.surface.lock().unwrap();
                s.rect = bounds.clone();
                s.scale = scale();
            }
            let mut client = ProbeClient::new(shared.clone(), self.offscreen);
            let info = WindowInfo {
                parent_view: parent,
                bounds,
                runtime_style: RuntimeStyle::ALLOY,
                windowless_rendering_enabled: self.offscreen.into(),
                ..Default::default()
            };
            let html = include_str!("fixture.html")
                .replace("PANE", if index == 0 { "Pacific" } else { "Alpine" });
            let url = format!(
                "data:text/html;base64,{}",
                CefString::from(&base64_encode(Some(html.as_bytes())))
            );
            let browser = browser_host_create_browser_sync(
                Some(&info),
                Some(&mut client),
                Some(&CefString::from(url.as_str())),
                Some(&BrowserSettings {
                    windowless_frame_rate: 60,
                    ..Default::default()
                }),
                None,
                None,
            )
            .expect("create CEF browser");
            self.add_page(Page {
                dock: None,
                id: index,
                browser,
                shared,
            });
        }
    }
    pub fn probe_extension(&mut self, id: &str) {
        if !self.live
            && let Ok(port) = std::env::var("ROAM_EXTENSION_FIXTURE")
            && let Ok(port) = port.parse::<u16>()
            && let Some(frame) = self.pages.get(1).and_then(|p| p.browser.main_frame())
        {
            self.extension_toolbar
                .watch(&request_context_get_global_context().unwrap());
            frame.load_url(Some(&CefString::from(
                format!("http://127.0.0.1:{port}/").as_str(),
            )));
            self.toolbar(
                r#"{"browser":true,"width":1080,"address":"127.0.0.1","tabs":[],"rail":[]}"#,
            );
            return;
        }
        if id.len() == 32
            && id.bytes().all(|c| (b'a'..=b'p').contains(&c))
            && let Some(frame) = self.pages.first().and_then(|p| p.browser.main_frame())
        {
            let url = format!("chrome-extension://{id}/popup/index.html");
            frame.load_url(Some(&CefString::from(url.as_str())));
        }
    }
    pub fn checking_tabs(&self) -> bool {
        self.live && chromium_tabs::fixture()
    }

    pub fn probe_toolbar(&self, close: bool) {
        if (self.live && !self.checking_tabs()) || !self.extension_toolbar.watching() {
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
        if close && !self.live {
            assert!(self.extension_windows.open(ExtensionPage::Manager.url()));
        }
    }
    pub fn title(&self, i: usize) -> String {
        self.pages
            .get(i)
            .map(|p| p.shared.title.lock().unwrap().clone())
            .unwrap_or_default()
    }
    pub fn frame(&self, i: usize) -> Option<Frame> {
        self.pages
            .get(i)?
            .shared
            .surface
            .lock()
            .unwrap()
            .frame
            .take()
    }
    pub fn recycle(&self, i: usize, spare: Vec<u8>) {
        self.pages[i].shared.surface.lock().unwrap().spare = spare;
    }
    pub fn layout(&self, i: usize, [x, y, w, h]: [i32; 4], hidden: bool) {
        let Some(p) = self.pages.get(i) else { return };
        let Some(host) = p.browser.host() else { return };
        if self.offscreen {
            let mut s = p.shared.surface.lock().unwrap();
            let scale = scale();
            if s.rect.width != w || s.rect.height != h || s.scale != scale {
                s.rect.width = w;
                s.rect.height = h;
                s.scale = scale;
                drop(s);
                host.notify_screen_info_changed();
                host.was_resized();
            }
        } else {
            // SAFETY: Alloy returns the browser's NSView while its host is live.
            unsafe { roam_place(host.window_handle(), x, y, w, h, hidden) }
        }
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
    pub fn commit(&self, i: usize, text: &str) {
        if let Some(host) = self.pages.get(i).and_then(|p| p.browser.host()) {
            let invalid = Range {
                from: u32::MAX,
                to: u32::MAX,
            };
            let edit = CefString::from(text);
            if self.offscreen {
                host.ime_set_composition(
                    Some(&edit),
                    None,
                    Some(&invalid),
                    Some(&Range {
                        from: 0,
                        to: text.encode_utf16().count() as u32,
                    }),
                );
                host.ime_finish_composing_text(0);
            } else {
                // SAFETY: send the fixture string to the current native first responder.
                unsafe { roam_insert(text.as_ptr(), text.len()) };
            }
        }
    }
}
fn scale() -> f32 {
    // SAFETY: queried on the main thread with a live Rune window.
    unsafe { roam_scale().max(1.) as f32 }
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
        if self.live {
            permissions::shutdown();
        }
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
                if self.live {
                    navigation::remove(&h);
                } else if !self.offscreen {
                    // SAFETY: detach the live Alloy child before its Rune parent is destroyed.
                    unsafe { roam_detach(h.window_handle()) };
                }
                if self.offscreen && !p.shared.closed.load(Ordering::Acquire) {
                    h.close_browser(1);
                }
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

#[cfg(test)]
mod tests {
    #[test]
    fn converts_bgra_and_preserves_alpha() {
        let mut px = [9, 8, 7, 6, 5, 4, 3, 2];
        super::swizzle(&mut px);
        assert_eq!(px, [7, 8, 9, 6, 3, 4, 5, 2]);
    }
}
