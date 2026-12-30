use super::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Navigation {
    pub url: String,
    pub loading: bool,
    pub progress: u8,
    pub back: bool,
    pub forward: bool,
    pub error: Option<String>,
    pub title: String,
    pub icon: Arc<[u8]>,
    pub favicon: Option<(u32, u32, Arc<[u8]>)>,
}

impl Shared {
    // Publish while holding the state lock. The consumer drains the set before
    // locking any individual page, so it always sees the completed edit.
    fn edit_navigation(&self) -> std::sync::MutexGuard<'_, Navigation> {
        let nav = self.navigation.lock().unwrap();
        self.events.lock().unwrap().changed.insert(self.pane);
        nav
    }

    fn renderer_terminated(&self) {
        let mut nav = self.edit_navigation();
        self.renderer_crashed.store(true, Ordering::Release);
        nav.loading = false;
        nav.progress = 0;
        nav.error = Some("Page crashed. Reload to try again.".into());
    }

    pub(super) fn begin_navigation(&self) {
        // Only a user-initiated navigation clears the crash latch. CEF may
        // deliver trailing load callbacks after the renderer has terminated.
        let _nav = self.navigation.lock().unwrap();
        self.renderer_crashed.store(false, Ordering::Release);
    }

    fn loading_changed(&self, loading: i32, back: i32, forward: i32) {
        let mut nav = self.edit_navigation();
        nav.loading = loading != 0 && !self.renderer_crashed.load(Ordering::Acquire);
        nav.back = back != 0;
        nav.forward = forward != 0;
        if nav.loading {
            nav.error = None;
        }
    }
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

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Input {
    pub code: i32,
    pub x: f32,
    pub y: f32,
}

pub struct Tile {
    pub rect: [f32; 4],
    pub selected: bool,
    pub hidden: bool,
    pub blank: bool,
    pub overview: bool,
    pub header: bool,
    pub radius: i32,
    pub hint: i32,
    pub grip: Option<[f32; 2]>,
    pub resizing: bool,
}

unsafe extern "C" {
    fn roam_settings_sync(bytes: *const u8, len: usize);
    fn roam_settings_request() -> *const std::ffi::c_char;
    fn roam_open_settings();
    fn roam_dark_mode() -> bool;
    fn roam_tile(id: i32) -> *mut c_void;
    fn roam_layout(handle: *mut c_void, rect: *const f32, flags: i32, radius: i32, hint: i32);
    fn roam_label(handle: *mut c_void, bytes: *const u8, n: usize, png: *const u8, len: usize);
    fn roam_float(handle: *mut c_void, floating: bool);
    fn roam_remove(handle: *mut c_void);
    fn roam_monitor(persistent: bool);
    fn roam_new_terminal(id: i32, parent: *mut c_void) -> *mut c_void;
    fn roam_terminal_busy(handle: *mut c_void) -> bool;
    fn roam_terminal_value(handle: *mut c_void, code: i32) -> *const std::ffi::c_char;
    fn roam_terminal_action(handle: *mut c_void, code: i32, query: *const std::ffi::c_char);
    fn roam_confirm_job(id: i32, tab: bool);
    pub(super) fn roam_hide_tab_usage();
    pub(super) fn roam_terminal_shutdown();
    fn roam_test_surface(id: i32) -> *mut c_void;
    fn roam_surface_focus(handle: *mut c_void);
    fn roam_surface_clear(handle: *mut c_void);
    fn roam_surface_dirty(handle: *mut c_void) -> bool;
    fn roam_surface_probe(handle: *mut c_void, compose: bool) -> bool;
    fn roam_pane_action(index: usize, code: *mut i32) -> *const std::ffi::c_char;
    fn roam_dispatch_pane(pane: i32, code: i32);
    fn roam_detached(pane: i32) -> bool;
    fn roam_confirm_quit();
    fn roam_cancel_test_quit();
    fn roam_link_modifier() -> i32;
    fn roam_check_close();
    fn roam_check_tab_close() -> bool;
    fn roam_click_blank(pane: i32, action: i32) -> bool;
    fn roam_check_address() -> bool;
    fn roam_check_browser_menus() -> bool;
    fn roam_check_suggestions() -> bool;
    fn roam_find_show(pane: i32);
    fn roam_find_probe(pane: i32, step: i32) -> i32;
    fn roam_find_query(pane: i32) -> *const std::ffi::c_char;
    fn roam_find_hide(pane: i32);
    fn roam_find_result(pane: i32, current: i32, total: i32);
    fn roam_agent_command(id: i32, code: i32);
    fn roam_check_restore() -> bool;
    fn roam_check_hover() -> bool;
    fn roam_check_aux_close() -> bool;
    fn roam_dock(handle: *mut c_void, id: i32, web: bool) -> *mut c_void;
    fn roam_dock_visible(handle: *mut c_void) -> bool;
    fn roam_undock(handle: *mut c_void);
    fn roam_address_show(bytes: *const u8, n: usize, toolbar: bool);
    fn roam_address_hide();
    fn roam_address_error(bytes: *const u8, n: usize);
    fn roam_address_text() -> *const std::ffi::c_char;
    fn roam_landscape(visible: bool, night: bool, moving: bool);
    fn roam_canvas(width: f32, top: f32, right: bool, hover: bool, duration: f32);
    fn roam_suggestions(bytes: *const u8, n: usize);
    fn roam_results(bytes: *const u8, n: usize);
    fn roam_library_status(bytes: *const u8, n: usize);
    fn roam_prompt(bytes: *const u8, n: usize);
    fn roam_toolbar_current() -> bool;
    fn roam_toolbar(bytes: *const u8, n: usize);
    fn roam_menu(bytes: *const u8, n: usize);
    fn roam_presentation_width(handle: *mut c_void) -> f32;
    fn roam_primary_button_down() -> bool;
    fn roam_reduce_motion() -> bool;
    fn roam_depart(handle: *mut c_void);
    fn roam_command(output: *mut Input) -> i32;
    fn roam_focus_shell();
}

wrap_download_image_callback! {
    struct Icon { shared: Arc<Shared>, page: String }
    impl DownloadImageCallback {
        fn on_download_image_finished(&self, _url: Option<&CefString>, _status: i32, image: Option<&mut Image>) {
            let Some(image) = image else { return };
            // CEF requires both output dimensions even for the encoded PNG.
            let (mut width, mut height) = (0, 0);
            let Some(png) = image.as_png(1., 1, Some(&mut width), Some(&mut height)) else { return };
            if png.size() >= 262144 { return; }
            let Some(bitmap) = image.as_bitmap(1., ColorType::RGBA_8888, AlphaType::POSTMULTIPLIED,
                                               Some(&mut width), Some(&mut height)) else { return };
            if !(1..=128).contains(&width) || !(1..=128).contains(&height)
                || bitmap.size() != (width * height * 4) as usize { return; }
            let mut nav = self.shared.edit_navigation();
            if nav.url != self.page { return; }
            let mut data = vec![0; png.size()];
            png.data(Some(&mut data), 0);
            let mut rgba = vec![0; bitmap.size()];
            bitmap.data(Some(&mut rgba), 0);
            nav.icon = data.into();
            nav.favicon = Some((width as u32, height as u32, rgba.into()));
        }
    }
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
                self.shared.navigation_epoch.fetch_add(1, Ordering::AcqRel);
                let mut nav = self.shared.edit_navigation();
                nav.url = url.to_string();
                nav.icon = Arc::default();nav.favicon=None;nav.title.clear();
            }
        }
        fn on_favicon_urlchange(&self, browser: Option<&mut Browser>, urls: Option<&mut CefStringList>) {
            if let Some(host) = browser.and_then(|b| b.host())
                && let Some(url) = urls.and_then(|u| std::mem::take(u).into_iter().next())
                && (url.starts_with("https://") || url.starts_with("http://") || url.starts_with("data:image/"))
            {
                let page = self.shared.navigation.lock().unwrap().url.clone();
                let mut callback = Icon::new(self.shared.clone(), page);
                host.download_image(Some(&CefString::from(url.as_str())), 1, 32, 0, Some(&mut callback));
            }
        }
        fn on_loading_progress_change(&self, _browser: Option<&mut Browser>, progress: f64) {
            let mut nav = self.shared.edit_navigation();
            if !self.shared.renderer_crashed.load(Ordering::Acquire) {
                nav.progress = (progress.clamp(0.,1.)*100.).round() as u8;
            }
        }
        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            if let Some(title) = title {
                self.shared.edit_navigation().title=title.to_string();
                *self.shared.title.lock().unwrap() = title.to_string();
            }
        }
    }
}

wrap_load_handler! {
    struct Load {
        pane: i32,
        shared: Arc<Shared>,
    }
    impl LoadHandler {
        fn on_load_start(&self, _browser: Option<&mut Browser>, frame: Option<&mut cef::Frame>,
            _transition: TransitionType) {
            if frame.is_some_and(|frame| frame.is_main() != 0) {
                // SAFETY: CEF commits a new document on the UI thread. Discard its predecessor's matches.
                unsafe { roam_find_hide(self.pane) };
            }
        }
        fn on_load_end(&self,_browser:Option<&mut Browser>,frame:Option<&mut cef::Frame>,_status:i32){
            if !self.shared.renderer_crashed.load(Ordering::Acquire) && let Some(frame)=frame{protection::cosmetics(&self.shared,frame);}
        }
        fn on_loading_state_change(
            &self,
            _browser: Option<&mut Browser>,
            loading: i32,
            back: i32,
            forward: i32,
        ) {
            self.shared.loading_changed(loading, back, forward);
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
                let mut state = self.shared.edit_navigation();
                if self.shared.renderer_crashed.load(Ordering::Acquire) {
                    return;
                }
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

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Placement {
    Current,
    Pane,
    Tab,
}

pub fn site(url: &url::Url) -> Option<&str> {
    let host = url.host_str()?;
    Some(psl::domain_str(host).unwrap_or(host))
}
fn placement(from: &str, to: &str, modifier: i32, external: Placement) -> Placement {
    if modifier == 1 {
        return Placement::Tab;
    }
    if modifier == 2 {
        return Placement::Current;
    }
    if let (Ok(a), Ok(b)) = (url::Url::parse(from), url::Url::parse(to))
        && matches!(a.scheme(), "http" | "https")
        && site(&a) != site(&b)
    {
        return external;
    }
    Placement::Current
}
fn route(shared: &Shared, to: String, disposition: WindowOpenDisposition, popup: bool) -> i32 {
    if !to.starts_with("https://") && !to.starts_with("http://") {
        return i32::from(popup);
    }
    // SAFETY: CEF calls these handlers on the AppKit UI thread.
    let mut modifier = unsafe { roam_link_modifier() };
    if modifier == 0 && disposition == WindowOpenDisposition::NEW_BACKGROUND_TAB {
        modifier = 1
    }
    let external = match std::env::var("ROAM_EXTERNAL_LINKS").as_deref() {
        Ok("current") => Placement::Current,
        Ok("tab") => Placement::Tab,
        _ => Placement::Pane,
    };
    let where_to = placement(
        &shared.navigation.lock().unwrap().url,
        &to,
        modifier,
        external,
    );
    if !popup && where_to == Placement::Current {
        return 0;
    }
    shared
        .events
        .lock()
        .unwrap()
        .links
        .push_back((shared.pane, where_to, to));
    1
}
wrap_request_handler! {
    struct Links{shared:Arc<Shared>,}
    impl RequestHandler{
        fn on_render_process_terminated(
            &self,
            _browser: Option<&mut Browser>,
            _status: TerminationStatus,
            _error_code: i32,
            _error_string: Option<&CefString>,
        ) {
            // Recovery is explicit. Automatically reloading a page that crashes
            // on startup can otherwise repeatedly terminate the renderer.
            self.shared.renderer_terminated();
        }
        fn resource_request_handler(&self,_browser:Option<&mut Browser>,_frame:Option<&mut cef::Frame>,_request:Option<&mut Request>,_nav:i32,_download:i32,_origin:Option<&CefString>,_disable:Option<&mut i32>)->Option<ResourceRequestHandler>{
            Some(protection::filter(self.shared.clone()))
        }
        fn on_before_browse(&self,browser:Option<&mut Browser>,frame:Option<&mut cef::Frame>,request:Option<&mut Request>,gesture:i32,redirect:i32)->i32{
            if let Some(browser)=browser{permissions::invalidate(browser);}
            if frame.as_ref().is_some_and(|f| f.is_main()!=0) {
                self.shared.blocked.store(0,Ordering::Relaxed);
                self.shared.navigation_epoch.fetch_add(1, Ordering::AcqRel);
                if !request.as_ref().is_some_and(|r| CefString::from(&r.method()).to_string() == "GET") {
                    self.shared.unload_protected.store(true, Ordering::Release);
                }
            }
            if gesture==0||redirect!=0||!frame.is_some_and(|f|f.is_main()!=0){return 0}
            if let Some(req)=request && req.transition_type()==TransitionType::LINK && CefString::from(&req.method()).to_string()=="GET"{
                return route(&self.shared,CefString::from(&req.url()).to_string(),WindowOpenDisposition::CURRENT_TAB,false);
            }
            0
        }
        fn on_open_urlfrom_tab(&self,_browser:Option<&mut Browser>,_frame:Option<&mut cef::Frame>,url:Option<&CefString>,disposition:WindowOpenDisposition,gesture:i32)->i32{
            if gesture!=0&&let Some(url)=url{return route(&self.shared,url.to_string(),disposition,true);}
            0
        }
    }
}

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
            disposition: WindowOpenDisposition,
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
                return route(&self.shared,url.to_string(),disposition,true);
            }
            1
        }
        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            self.shared.closed.store(true, Ordering::Release);
        }
    }
}

// CEF reserves 26500..=28500 for application menu IDs.
const PANE_MENU_BASE: i32 = 26500;
fn menu_actions(pane: i32, browser: bool) -> impl Iterator<Item = (i32, &'static str)> {
    // SAFETY: CEF context menu callbacks run on the AppKit thread.
    let detached = unsafe { roam_detached(pane) };
    [(21, "Duplicate Pane"), (5, "Developer Tools")]
        .into_iter()
        .filter(move |_| browser && !detached)
        .chain(detached.then_some((90, "Return to Workspace")))
        .chain((0..).take_while(move |_| !detached).map_while(|i| {
            let mut code = 0;
            // SAFETY: CEF invokes menu handlers on the AppKit thread. The bridge
            // returns a static UTF-8 literal or null at the end of the list.
            unsafe {
                let ptr = roam_pane_action(i, &mut code);
                if ptr.is_null() {
                    return None;
                }
                Some((code, std::ffi::CStr::from_ptr(ptr).to_str().ok()?))
            }
        }))
}
wrap_context_menu_handler! {
    struct PaneMenu { pane: i32, web: bool, }
    impl ContextMenuHandler {
        fn on_before_context_menu(&self,_browser:Option<&mut Browser>,_frame:Option<&mut cef::Frame>,
            _params:Option<&mut ContextMenuParams>,model:Option<&mut MenuModel>) {
            let Some(menu)=model else {return};
            for (code,title) in menu_actions(self.pane,self.web) {
                if matches!(code,21|13|90) && menu.count()>0 {menu.add_separator();}
                menu.add_item(PANE_MENU_BASE+code,Some(&CefString::from(title)));
            }
        }
        fn on_context_menu_command(&self,_browser:Option<&mut Browser>,_frame:Option<&mut cef::Frame>,
            _params:Option<&mut ContextMenuParams>,command_id:i32,_flags:EventFlags)->i32 {
            for (code,_) in menu_actions(self.pane,self.web) {
                if command_id==PANE_MENU_BASE+code {
                    // SAFETY: Queue IDs only. AppKit verifies membership before dispatch.
                    unsafe { roam_dispatch_pane(self.pane,code) }
                    return 1;
                }
            }
            0
        }
    }
}

wrap_find_handler! {
    struct PageMatches { pane: i32 }
    impl FindHandler {
        fn on_find_result(&self, _browser: Option<&mut Browser>, _identifier: i32, count: i32,
            _selection: Option<&cef::Rect>, current: i32, _complete: i32) {
            // SAFETY: CEF delivers find updates on the shared AppKit UI thread.
            unsafe { roam_find_result(self.pane, current, count) };
        }
    }
}

wrap_client! {
    struct WebClient { pane:i32, persistent_tab: bool,
        shared: Arc<Shared>,
    }
    impl Client {
        fn context_menu_handler(&self)->Option<ContextMenuHandler>{Some(PaneMenu::new(self.pane,true))}
        fn find_handler(&self) -> Option<FindHandler> { Some(PageMatches::new(self.pane)) }
        fn permission_handler(&self)->Option<PermissionHandler>{Some(permissions::handler(self.shared.clone(), self.persistent_tab))}
        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(downloads::Downloads::new(self.shared.clone()))
        }
        fn request_handler(&self)->Option<RequestHandler>{Some(Links::new(self.shared.clone()))}
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(Location::new(self.shared.clone()))
        }
        fn load_handler(&self) -> Option<LoadHandler> {
            Some(Load::new(self.pane, self.shared.clone()))
        }
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(WebLife::new(self.shared.clone()))
        }
    }
}

fn tile_info(parent: *mut c_void) -> WindowInfo {
    WindowInfo {
        parent_view: parent,
        runtime_style: RuntimeStyle::ALLOY,
        bounds: Rect {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        },
        ..Default::default()
    }
}

type Created = std::rc::Rc<std::cell::RefCell<Option<Browser>>>;
wrap_life_span_handler! {
    struct ToolsLife { created: Created, shared: Arc<Shared>, }
    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            *self.created.borrow_mut() = browser.cloned();
        }
        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            self.shared.closed.store(true, Ordering::Release);
        }
    }
}
wrap_client! {
    struct ToolsClient { pane:i32, created: Created, shared: Arc<Shared>, }
    impl Client {
        fn context_menu_handler(&self)->Option<ContextMenuHandler>{Some(PaneMenu::new(self.pane,false))}
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(ToolsLife::new(self.created.clone(),self.shared.clone()))
        }
        fn display_handler(&self)->Option<DisplayHandler> {
            Some(Location::new(self.shared.clone()))
        }
    }
}

impl Engine {
    // Engine and AppKit share the main thread. The host copies snapshots
    // synchronously and retains each returned string until the next dequeue.
    pub fn settings_sync(&self, data: &str) {
        // SAFETY: The host copies the valid byte slice before returning.
        unsafe { roam_settings_sync(data.as_ptr(), data.len()) }
    }
    pub fn settings_request(&self) -> Option<String> {
        // SAFETY: The host retains the NUL-terminated buffer until the next dequeue.
        unsafe {
            let p = roam_settings_request();
            if p.is_null() {
                None
            } else {
                Some(std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned())
            }
        }
    }
    pub fn open_settings(&self) {
        // SAFETY: Engine runs on the AppKit main thread.
        unsafe { roam_open_settings() }
    }
    pub fn dark_mode(&self) -> bool {
        // SAFETY: Appearance is queried on the AppKit main thread.
        unsafe { roam_dark_mode() }
    }

    pub fn click_id(&self, id: usize, x: i32, y: i32) {
        if let Some(i) = self.page_index.get(&id).copied() {
            self.click(i, x, y);
        }
    }
    pub fn click_blank(&self, id: usize, code: i32) {
        // SAFETY: the isolated UI check runs on the main thread with a live window.
        assert!(unsafe { roam_click_blank(id as i32, code) });
    }
    pub fn check_address(&self) {
        // SAFETY: the isolated browser fixture owns the live AppKit window on the main thread.
        let valid = unsafe { roam_check_address() };
        assert!(valid, "address field placement or focus failed");
    }
    pub fn check_suggestions(&self) {
        // SAFETY: the isolated browser fixture owns the live AppKit editor on the main thread.
        let valid = unsafe { roam_check_suggestions() };
        assert!(valid, "address suggestion navigation failed");
    }
    pub fn check_browser_menus(&self) {
        // SAFETY: the isolated M3 fixture owns the AppKit menus and event queue on the main thread.
        let valid = unsafe { roam_check_browser_menus() };
        assert!(valid, "browser menu routing failed");
    }
    pub fn check_tab_close(&self) {
        // SAFETY: the isolated M3 fixture owns the live AppKit controls on the main thread.
        let valid = unsafe { roam_check_tab_close() };
        assert!(valid, "tab close control failed");
    }
    pub fn check_page_zoom(&self, id: usize) {
        let host = self.page(id).unwrap().browser.host().unwrap();
        let initial = host.zoom_level();
        self.zoom_content(id, 77);
        assert!(host.zoom_level() > initial, "CEF did not zoom in");
        self.zoom_content(id, 78);
        assert!(
            (host.zoom_level() - initial).abs() < 0.001,
            "CEF did not zoom out"
        );
        self.zoom_content(id, 79);
    }
    pub fn check_restore(&self) {
        // SAFETY: the isolated M10 probe runs on the AppKit thread.
        let restored = unsafe { roam_check_restore() };
        assert!(restored, "floating unzoom control failed");
    }
    pub fn check_hover(&self) {
        // SAFETY: the isolated M2 probe owns the live AppKit controls on the main thread.
        let valid = unsafe { roam_check_hover() };
        assert!(valid, "toolbar or pane hover failed");
    }
    pub fn check_aux_close(&self) {
        // SAFETY: the isolated M2 probe owns all three live AppKit windows.
        assert!(unsafe { roam_check_aux_close() });
    }
    pub fn check_close_button(&self) {
        // SAFETY: the M2 probe owns the live main window on the AppKit thread.
        unsafe { roam_check_close() }
    }
    pub fn inspect(&mut self, source: usize, id: usize) -> bool {
        let Some(host) = self.page(source).and_then(|p| p.browser.host()) else {
            return false;
        };
        if host.has_dev_tools() != 0 {
            return false;
        }
        let info = WindowInfo::default();
        let created = Created::default();
        let shared = Arc::new(Shared::default());
        let mut client = ToolsClient::new(id as i32, created.clone(), shared.clone());
        host.show_dev_tools(
            Some(&info),
            Some(&mut client),
            Some(&BrowserSettings::default()),
            None,
        );
        let Some(browser) = created.take() else {
            eprintln!("DevTools creation deferred");
            return false;
        };
        // SAFETY: main thread, freshly created DevTools view.
        let dock =
            Some(unsafe { roam_dock(browser.host().unwrap().window_handle(), id as i32, false) });
        self.add_page(Page {
            dock,
            id,
            browser,
            shared,
            history: Default::default(),
        });
        true
    }

    pub fn open_web_page(&mut self, id: usize) {
        let shared = Arc::new(Shared {
            pane: id,
            events: self.events.clone(),
            ..Default::default()
        });
        self.events.lock().unwrap().changed.insert(id);
        let mut client = WebClient::new(
            id as i32,
            self.tab_backed && !self.runtime.profile.temporary(),
            shared.clone(),
        );
        // Only normal windows with persistent storage may use the disk-backed global context.
        let context = self.context.get_or_insert_with(|| {
            if !self.extension_profile {
                request_context_create_context(Some(&RequestContextSettings::default()), None)
            } else {
                request_context_get_global_context()
            }
            .expect("web request context")
        });
        let (browser, dock) = if self.tab_backed {
            let browser =
                crate::chromium_tabs::create(&mut client, context).expect("create Chrome tab");
            let host = browser.host().unwrap();
            // SAFETY: the live Chrome child window belongs to this tab on the main thread.
            let dock = unsafe { roam_dock(host.window_handle(), id as i32, true) };
            (browser, Some(dock))
        } else {
            // SAFETY: the live AppKit root retains this new wrapper on the main thread.
            let parent = unsafe { roam_tile(id as i32) };
            let info = tile_info(parent);
            let browser = browser_host_create_browser_sync(
                Some(&info),
                Some(&mut client),
                Some(&CefString::from("about:blank")),
                Some(&BrowserSettings::default()),
                None,
                Some(context),
            )
            .expect("create Chromium view");
            (browser, None)
        };
        self.add_page(Page {
            dock,
            id,
            browser,
            shared,
            history: Default::default(),
        });
        if self.pages.len() > 1 {
            return;
        }
        // SAFETY: install once on the main thread after the AppKit window exists.
        unsafe { roam_monitor(!self.runtime.profile.temporary()) };
    }

    pub(super) fn add_page(&mut self, page: Page) {
        self.page_index.insert(page.id, self.pages.len());
        self.pages.push(page);
    }
    pub(super) fn page(&self, id: usize) -> Option<&Page> {
        self.pages.get(*self.page_index.get(&id)?)
    }
    pub fn open_terminal(&mut self, id: usize, source: usize) -> bool {
        if self.handle(id).is_some() {
            return false;
        }
        let parent = self
            .surfaces
            .get(&source)
            .map_or(std::ptr::null_mut(), |v| v.as_ptr());
        // SAFETY: AppKit retains the view through its tile. Parent is borrowed synchronously.
        let Some(view) = std::ptr::NonNull::new(unsafe { roam_new_terminal(id as i32, parent) })
        else {
            return false;
        };
        self.surfaces.insert(id, view);
        true
    }
    pub fn terminal_value(&self, id: usize, code: i32) -> String {
        let Some(v) = self.surfaces.get(&id) else {
            return String::new();
        };
        // SAFETY: registered UI-thread view, copy the borrowed UTF-8 before the pool drains.
        unsafe {
            let value = roam_terminal_value(v.as_ptr(), code);
            if value.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(value)
                    .to_string_lossy()
                    .into_owned()
            }
        }
    }
    pub fn zoom_content(&self, id: usize, code: i32) {
        let command = match code {
            77 => ZoomCommand::IN,
            78 => ZoomCommand::OUT,
            79 => ZoomCommand::RESET,
            _ => return,
        };
        if self.agents.has(id) {
            // SAFETY: active pane ID resolved on the AppKit thread.
            unsafe { roam_agent_command(id as i32, code) }
        } else if let Some(host) = self.page(id).and_then(|page| page.browser.host()) {
            host.zoom(command);
        } else {
            self.terminal_action(id, code, "");
        }
    }
    pub fn terminal_action(&self, id: usize, code: i32, query: &str) {
        if let Some(v) = self.surfaces.get(&id)
            && let Ok(q) = std::ffi::CString::new(query)
        {
            // SAFETY: the view stays registered and the string is copied during this call.
            unsafe { roam_terminal_action(v.as_ptr(), code, q.as_ptr()) }
        }
    }
    pub fn job_running(&self, id: usize) -> bool {
        if self.agent_busy(id) {
            return true;
        }
        // SAFETY: the view is registered on the UI thread.
        self.surfaces
            .get(&id)
            .is_some_and(|v| unsafe { roam_terminal_busy(v.as_ptr()) })
    }
    pub fn confirm_job(&self, id: usize, tab: bool) {
        // SAFETY: the main window is live on this thread.
        unsafe { roam_confirm_job(id as i32, tab) }
    }
    pub fn open_test_surface(&mut self, id: usize) -> bool {
        if self.handle(id).is_some() {
            return false;
        }
        // SAFETY: AppKit retains the view through its tile until close_pane on this thread.
        let Some(view) = std::ptr::NonNull::new(unsafe { roam_test_surface(id as i32) }) else {
            return false;
        };
        self.surfaces.insert(id, view);
        true
    }
    pub fn browser_count(&self) -> usize {
        self.pages.len()
    }
    pub fn test_surface_probe(&self, id: usize, compose: bool) -> bool {
        // SAFETY: only attached AppKit views are registered.
        self.surfaces
            .get(&id)
            .is_some_and(|v| unsafe { roam_surface_probe(v.as_ptr(), compose) })
    }
    pub fn clear_surface(&self, id: usize) {
        if let Some(v) = self.surfaces.get(&id) {
            // SAFETY: the registered view is still attached.
            unsafe { roam_surface_clear(v.as_ptr()) }
        }
    }
    pub fn needs_quit_confirmation(&self) -> bool {
        if self.agent_count() > 0 {
            return true;
        }
        // SAFETY: all registered views remain attached on the UI thread.
        self.surfaces
            .values()
            .any(|v| unsafe { roam_surface_dirty(v.as_ptr()) })
    }
    pub fn confirm_quit(&self) {
        // SAFETY: the main window is live on the UI thread.
        unsafe { roam_confirm_quit() }
    }
    pub fn cancel_test_quit(&self) {
        // SAFETY: UI thread, nil alert is a no-op.
        unsafe { roam_cancel_test_quit() }
    }
    fn handle(&self, id: usize) -> Option<*mut c_void> {
        if let Some(view) = self.surfaces.get(&id) {
            return Some(view.as_ptr());
        }
        let page = self.page(id)?;
        page.dock
            .or_else(|| Some(page.browser.host()?.window_handle()))
    }
    pub fn close_pane(&mut self, id: usize) {
        if self
            .unload_probe
            .as_ref()
            .is_some_and(|probe| probe.id == id)
        {
            self.cancel_unload();
        }
        self.agents.close(id);
        if let Some(view) = self.surfaces.remove(&id) {
            // SAFETY: remove the tile once, after invalidating the borrowed handle.
            unsafe { roam_remove(view.as_ptr()) }
            return;
        }
        if let Some(i) = self.page_index.get(&id).copied() {
            let p = self.pages.swap_remove(i);
            self.page_index.remove(&id);
            if let Some(moved) = self.pages.get(i) {
                self.page_index.insert(moved.id, i);
            }
            if let Some(dock) = p.dock {
                undock(dock);
                if let Some(h) = p.browser.host() {
                    h.close_browser(1);
                }
            } else if let Some(h) = p.browser.host() {
                if h.has_dev_tools() != 0 {
                    h.close_dev_tools();
                }
                remove(&h);
            }
            self.retiring.push(p.shared);
        }
    }
    pub fn dock_visible(&self, id: usize) -> bool {
        let Some(dock) = self.page(id).and_then(|page| page.dock) else {
            return false;
        };
        // SAFETY: the live page owns this dock on the AppKit thread.
        unsafe { roam_dock_visible(dock) }
    }
    pub fn presentation_width(&self, id: usize) -> Option<f32> {
        let handle = self.handle(id)?;
        // SAFETY: sample an attached live wrapper synchronously on the main thread.
        Some(unsafe { roam_presentation_width(handle) })
    }
    pub fn primary_button_down(&self) -> bool {
        // SAFETY: AppKit is queried on the engine main thread.
        unsafe { roam_primary_button_down() }
    }
    pub fn reduce_motion(&self) -> bool {
        // SAFETY: the AppKit shell queries NSWorkspace on the main thread.
        unsafe { roam_reduce_motion() }
    }
    pub fn depart(&self, id: usize) {
        if let Some(h) = self.handle(id) {
            // SAFETY: this wrapper remains attached until close_pane or engine shutdown.
            unsafe { roam_depart(h) }
        }
    }
    pub fn canvas(&self, width: f32, top: f32, right: bool, hover: bool, duration: f32) {
        // SAFETY: the AppKit view calls this on the main thread.
        unsafe { roam_canvas(width, top, right, hover, duration) }
    }
    pub fn landscape(&self, visible: bool, night: bool, moving: bool) {
        // SAFETY: the AppKit view calls this after laying out the canvas on the UI thread.
        unsafe { roam_landscape(visible, night, moving) }
    }
    pub fn arrange(&self, id: usize, t: &Tile) {
        if let Some(handle) = self.handle(id) {
            let flags = i32::from(t.hidden)
                | i32::from(t.selected) << 1
                | i32::from(t.blank) << 2
                | i32::from(t.overview) << 3
                | i32::from(t.header) << 4
                | i32::from(t.grip.is_some()) << 5
                | i32::from(t.resizing) << 6;
            let [x, y, w, h] = t.rect;
            let [gx, gy] = t.grip.unwrap_or_default();
            let geometry = [x, y, w, h, gx, gy];
            // SAFETY: native code reads these six scalars synchronously on the main thread.
            unsafe { roam_layout(handle, geometry.as_ptr(), flags, t.radius, t.hint) }
            if self.pending_focus.get() == Some(id)
                && t.selected
                && !t.hidden
                && !t.blank
                && self.dock_visible(id)
            {
                self.action(id, Action::Page);
            }
        }
    }
    pub fn label(&self, id: usize, name: &str, icon: &[u8]) {
        if let Some(h) = self.handle(id) {
            // SAFETY: both slices remain live while AppKit copies them into the tile.
            unsafe { roam_label(h, name.as_ptr(), name.len(), icon.as_ptr(), icon.len()) }
        }
    }
    pub fn float(&self, id: usize, yes: bool) {
        if let Some(h) = self.handle(id) {
            // SAFETY: only the enclosing tile is reparented on the main thread.
            unsafe { roam_float(h, yes) }
            if yes && self.surfaces.contains_key(&id) {
                self.action(id, Action::Page);
            }
        }
    }
    pub fn page_title(&self, id: usize) -> String {
        self.page(id)
            .map(|p| p.shared.title.lock().unwrap().clone())
            .unwrap_or_default()
    }
    pub fn navigation(&self, id: usize, previous: Option<&Navigation>) -> Option<Navigation> {
        let p = self.page(id)?;
        let state = p.shared.navigation.lock().unwrap();
        (previous != Some(&*state)).then(|| state.clone())
    }

    pub fn changed_pages(&self) -> std::collections::BTreeSet<usize> {
        std::mem::take(&mut self.events.lock().unwrap().changed)
    }

    pub fn take_link(&self) -> Option<(usize, Placement, String)> {
        self.events.lock().unwrap().links.pop_front()
    }
    pub fn navigate(&self, id: usize, url: &str) {
        if let Some(page) = self.page(id)
            && let Some(frame) = page.browser.main_frame()
        {
            page.shared.begin_navigation();
            frame.load_url(Some(&CefString::from(url)));
        }
    }

    pub fn input(&self) -> Option<Input> {
        let mut event = Input::default();
        // SAFETY: the main thread copies one queued event into initialized storage.
        (unsafe { roam_command(&mut event) } != 0).then_some(event)
    }
    pub fn shortcut(code: i32) -> Option<Action> {
        match code {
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

    pub fn suggestions(&self, model: &str) {
        // SAFETY: AppKit copies the borrowed JSON synchronously on the main thread.
        unsafe { roam_suggestions(model.as_ptr(), model.len()) }
    }
    pub fn results(&self, rows: &str) {
        // SAFETY: AppKit copies the borrowed text on the main thread.
        unsafe { roam_results(rows.as_ptr(), rows.len()) }
    }
    pub fn library_status(&self, status: &str) {
        // SAFETY: AppKit copies the borrowed text on the main thread.
        unsafe { roam_library_status(status.as_ptr(), status.len()) }
    }

    pub fn prompt(&self, label: &str) {
        // SAFETY: the main thread copies the string before returning.
        unsafe { roam_prompt(label.as_ptr(), label.len()) }
    }
    pub fn toolbar_current(&self) -> bool {
        // SAFETY: the toolbar and find panel are owned by this main thread.
        unsafe { roam_toolbar_current() }
    }
    pub fn toolbar(&self, model: &str) {
        // SAFETY: the main-thread bridge copies the serialized controls synchronously.
        unsafe { roam_toolbar(model.as_ptr(), model.len()) }
    }
    pub fn menu(&self, items: &str) {
        // SAFETY: AppKit copies all labels before scheduling presentation.
        unsafe { roam_menu(items.as_ptr(), items.len()) }
    }
    pub fn show_address(&self, value: &str, toolbar: bool) {
        // SAFETY: AppKit copies the borrowed UTF-8 bytes synchronously on the UI thread.
        unsafe { roam_address_show(value.as_ptr(), value.len(), toolbar) }
    }
    pub fn address_error(&self, message: &str) {
        // SAFETY: AppKit copies the borrowed UTF-8 bytes synchronously on the UI thread.
        unsafe { roam_address_error(message.as_ptr(), message.len()) }
    }
    pub fn hide_address(&self) {
        // SAFETY: Engine is confined to the AppKit thread.
        unsafe { roam_address_hide() }
    }
    pub fn address_text(&self) -> Option<String> {
        // SAFETY: Copy the field's NUL-terminated UTF-8 before the main run loop drains.
        unsafe {
            let ptr = roam_address_text();
            if ptr.is_null() {
                return None;
            }
            Some(std::ffi::CStr::from_ptr(ptr).to_str().ok()?.to_owned())
        }
    }

    pub fn find_probe(&self, id: usize, step: i32) -> i32 {
        // SAFETY: the isolated loopback fixture runs on AppKit's main thread.
        unsafe { roam_find_probe(id as i32, step) }
    }
    pub fn find_on_page(&self, id: usize, code: i32) {
        let Some(host) = self.page(id).and_then(|page| page.browser.host()) else {
            return;
        };
        let pane = id as i32;
        if matches!(code, 143 | 144) {
            host.stop_finding(1);
            if code == 143 {
                // SAFETY: A focus change already removed the view. Only explicit dismissal
                // removes a matching search view here on AppKit's main thread.
                unsafe { roam_find_hide(pane) };
                self.action(id, Action::Page);
            }
            return;
        }
        // SAFETY: The field lives on this thread. Copy its text before calling CEF.
        let raw = unsafe { roam_find_query(pane) };
        if code == 139 || raw.is_null() {
            if code != 140 {
                host.set_focus(0);
                // SAFETY: AppKit creates or selects its own field on the shared UI thread.
                unsafe { roam_find_show(pane) };
            }
            return;
        }
        // SAFETY: The non-null NSString UTF-8 bytes live through the current event.
        let query = unsafe { std::ffi::CStr::from_ptr(raw) }.to_string_lossy();
        if query.is_empty() {
            host.stop_finding(1);
        } else {
            host.find(
                Some(&CefString::from(query.as_ref())),
                i32::from(code != 142),
                0,
                i32::from(code != 140),
            );
        }
    }

    pub fn action(&self, id: usize, action: Action) {
        if matches!(action, Action::Address | Action::Page) {
            self.pending_focus.set(None);
        }
        if let Some(view) = self.surfaces.get(&id) {
            if matches!(action, Action::Page) {
                // SAFETY: the registered view is attached on the AppKit thread.
                unsafe { roam_surface_focus(view.as_ptr()) }
            }
            return;
        }
        let Some(p) = self.page(id) else { return };
        let b = &p.browser;
        let Some(host) = b.host() else { return };
        match action {
            Action::Address => {
                host.set_focus(0);
                // SAFETY: parent and native child live on the AppKit main thread.
                unsafe { roam_focus_shell() };
            }
            Action::Page => {
                if p.dock.is_some() && self.tab_backed {
                    // Activating a hidden Chrome window brings its placeholder
                    // onscreen. Wait for layout to show the selected page first.
                    if !self.dock_visible(id) {
                        self.pending_focus.set(Some(id));
                        return;
                    }
                    if let Some(view) = browser_view_get_for_browser(Some(&mut b.clone()))
                        && let Some(window) = view.window()
                    {
                        // Chrome tracks the last active window separately from renderer focus.
                        window.activate();
                        view.request_focus();
                    }
                }
                host.set_focus(1);
            }
            Action::Back => {
                if b.can_go_back() != 0 {
                    p.shared.begin_navigation();
                    b.go_back();
                }
            }
            Action::Forward => {
                if b.can_go_forward() != 0 {
                    p.shared.begin_navigation();
                    b.go_forward();
                }
            }
            Action::Reload => {
                p.shared.begin_navigation();
                b.reload();
            }
            Action::Stop => b.stop_load(),
            Action::DevTools => unreachable!("workspace owns inspector placement"),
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

pub(super) fn remove(host: &BrowserHost) {
    // SAFETY: detach exactly once on the main thread before releasing the browser.
    unsafe { roam_remove(host.window_handle()) }
}

pub(super) fn undock(handle: *mut c_void) {
    // SAFETY: the canvas retains the proxy until this one main-thread removal.
    unsafe { roam_undock(handle) }
}

// Use Chromium's document lifecycle so a suspended tab keeps its DOM and history.
impl Engine {
    pub fn set_frozen(&self, id: usize, frozen: bool) -> bool {
        let Some(host) = self.page(id).and_then(|p| p.browser.host()) else {
            return false;
        };
        let Some(mut params) = dictionary_value_create() else {
            return false;
        };
        let state = if frozen { "frozen" } else { "active" };
        params.set_string(
            Some(&CefString::from("state")),
            Some(&CefString::from(state)),
        ) != 0
            && host.execute_dev_tools_method(
                0,
                Some(&CefString::from("Page.setWebLifecycleState")),
                Some(&mut params),
            ) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes_coalesce_until_drained() {
        let shared = Shared {
            pane: 17,
            ..Default::default()
        };
        shared.loading_changed(1, 0, 0);
        shared.edit_navigation().progress = 42;
        assert_eq!(shared.events.lock().unwrap().changed.pop_first(), Some(17));
        assert!(shared.events.lock().unwrap().changed.is_empty());
        shared.renderer_terminated();
        assert_eq!(shared.events.lock().unwrap().changed.pop_first(), Some(17));
    }

    #[test]
    fn renderer_crash_waits_for_explicit_navigation() {
        let shared = Shared::default();
        {
            let mut nav = shared.navigation.lock().unwrap();
            nav.url = "https://example.org/".into();
            nav.loading = true;
            nav.progress = 75;
        }
        shared.renderer_terminated();
        shared.loading_changed(1, 1, 0);
        shared.loading_changed(0, 1, 0);
        {
            let nav = shared.navigation.lock().unwrap();
            assert_eq!(nav.url, "https://example.org/");
            assert!(!nav.loading);
            assert_eq!(nav.progress, 0);
            assert_eq!(
                nav.error.as_deref(),
                Some("Page crashed. Reload to try again.")
            );
            assert!(nav.back);
        }
        shared.begin_navigation();
        shared.loading_changed(1, 1, 0);
        {
            let nav = shared.navigation.lock().unwrap();
            assert!(nav.loading);
            assert!(nav.error.is_none());
        }
        shared.renderer_terminated();
        shared.loading_changed(1, 0, 0);
        assert!(shared.navigation.lock().unwrap().error.is_some());
        assert!(!shared.navigation.lock().unwrap().loading);
    }

    #[test]
    fn routing() {
        use Placement::*;
        let src = "https://a.example.co.uk";
        assert_eq!(
            placement(src, "https://b.example.co.uk/path", 0, Pane),
            Current
        );
        assert_eq!(placement(src, "https://other.co.uk", 0, Pane), Pane);
        assert_eq!(placement(src, src, 1, Pane), Tab);
        assert_eq!(placement(src, "https://example.net", 2, Pane), Current);
        assert_eq!(
            placement("https://a.github.io", "https://b.github.io", 0, Pane),
            Pane
        );
    }
}

unsafe extern "C" {
    fn roam_git_panel(data: *const u8, len: usize, open: bool);
    fn roam_git_request() -> *const std::ffi::c_char;
}
impl Engine {
    pub fn git_panel(&self, data: &str, open: bool) {
        // SAFETY: the main-thread sheet copies the bytes before returning.
        unsafe { roam_git_panel(data.as_ptr(), data.len(), open) }
    }
    pub fn git_request(&self) -> Option<String> {
        // SAFETY: AppKit retains the NUL-terminated request until the next poll.
        unsafe {
            let p = roam_git_request();
            (!p.is_null()).then(|| std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned())
        }
    }
}
