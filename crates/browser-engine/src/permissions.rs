//! Use Chromium’s picker and site settings only in persistent Chrome panes.
use super::*;
use std::{
    cell::RefCell,
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

fn description(bits: u32) -> Option<String> {
    let allowed = [
        (
            MediaAccessPermissionTypes::DEVICE_AUDIO_CAPTURE.get_raw(),
            "microphone",
        ),
        (
            MediaAccessPermissionTypes::DEVICE_VIDEO_CAPTURE.get_raw(),
            "camera",
        ),
    ];
    let mut remaining = bits;
    let mut names = Vec::new();
    for (bit, name) in allowed {
        if bits & bit != 0 {
            remaining &= !bit;
            names.push(name);
        }
    }
    (bits != 0 && remaining == 0).then(|| names.join(" and "))
}

// The displayed origin is always an ASCII serialization of a secure origin.
fn secure_origin(input: &str, origin_only: bool) -> Option<String> {
    let url = url::Url::parse(input).ok()?;
    let loopback = url.scheme() == "http"
        && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if (!loopback && url.scheme() != "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || (origin_only && (url.path() != "/" || url.query().is_some() || url.fragment().is_some()))
    {
        return None;
    }
    Some(url.origin().ascii_serialization())
}

#[derive(Clone)]
enum Callback {
    Media(MediaAccessCallback, u32),
    Notifications(PermissionPromptCallback, u64),
}

impl Callback {
    fn finish(self, allow: bool) {
        match self {
            Self::Media(cb, bits) if allow => cb.cont(bits),
            Self::Media(cb, _) => cb.cancel(),
            Self::Notifications(cb, _) => cb.cont(if allow {
                PermissionRequestResult::ACCEPT
            } else {
                // A failed system request or navigation must not permanently block the site.
                PermissionRequestResult::DISMISS
            }),
        }
    }
}

struct Pending {
    id: u64,
    browser: Browser,
    frame: cef::Frame,
    shared: Arc<Shared>,
    origin: String,
    main_url: String,
    frame_url: String,
    frame_id: String,
    callback: Callback,
}

impl Pending {
    fn valid(&self) -> bool {
        if self.shared.closed.load(Ordering::Acquire)
            || self.browser.is_valid() == 0
            || self.frame.is_valid() == 0
        {
            return false;
        }
        let Some(main) = self.browser.main_frame() else {
            return false;
        };
        if main.is_valid() == 0 {
            return false;
        }
        let main_url = CefString::from(&main.url()).to_string();
        let frame_url = CefString::from(&self.frame.url()).to_string();
        main_url == self.main_url
            && frame_url == self.frame_url
            && CefString::from(&self.frame.identifier()).to_string() == self.frame_id
            && secure_origin(&main_url, false).as_deref() == Some(self.origin.as_str())
            && secure_origin(&frame_url, false).as_deref() == Some(self.origin.as_str())
            && visible(&self.browser, self.id)
    }
}

#[derive(Default)]
struct State {
    next: u64,
    pending: Option<Pending>,
}
thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

#[repr(C)]
struct ResultEvent {
    id: u64,
    allow: bool,
}

unsafe extern "C" {
    fn roam_permission_visible(view: *mut c_void, pending: u64) -> bool;
    fn roam_permission_show(
        id: u64,
        view: *mut c_void,
        origin: *const u8,
        origin_len: usize,
        description: *const u8,
        description_len: usize,
        notifications: bool,
    ) -> bool;
    fn roam_permission_result(event: *mut ResultEvent) -> bool;
    fn roam_permission_cancel(id: u64);
}

fn view(browser: &Browser) -> Option<*mut c_void> {
    if browser.is_valid() == 0 {
        return None;
    }
    let handle = browser.host()?.window_handle();
    (!handle.is_null()).then_some(handle)
}

fn visible(browser: &Browser, pending: u64) -> bool {
    view(browser).is_some_and(|handle| {
        // SAFETY: CEF owns the live NSView and this callback runs on the UI thread.
        unsafe { roam_permission_visible(handle, pending) }
    })
}

fn submit(
    shared: &Arc<Shared>,
    browser: Option<&mut Browser>,
    frame: Option<&mut cef::Frame>,
    origin: Option<&CefString>,
    callback: Callback,
) {
    // All rejected requests are explicitly completed, including malformed requests.
    let prepare = || {
        let description = match &callback {
            Callback::Media(_, bits) => description(*bits)?,
            Callback::Notifications(..) => "notifications".to_owned(),
        };
        let origin = secure_origin(&origin?.to_string(), true)?;
        let browser = browser?;
        if shared.closed.load(Ordering::Acquire) || !visible(browser, 0) {
            return None;
        }
        let main = browser.main_frame()?;
        let frame = frame.map(|f| f.clone()).unwrap_or_else(|| main.clone());
        if main.is_valid() == 0 || frame.is_valid() == 0 {
            return None;
        }
        let main_url = CefString::from(&main.url()).to_string();
        let frame_url = CefString::from(&frame.url()).to_string();
        let frame_id = CefString::from(&frame.identifier()).to_string();
        if frame_id.is_empty()
            || secure_origin(&main_url, false).as_deref() != Some(origin.as_str())
            || secure_origin(&frame_url, false).as_deref() != Some(origin.as_str())
        {
            return None;
        }
        let handle = view(browser)?;
        Some((
            description,
            origin,
            browser.clone(),
            frame,
            main_url,
            frame_url,
            frame_id,
            handle,
        ))
    };
    let Some((description, origin, browser, frame, main_url, frame_url, frame_id, handle)) =
        prepare()
    else {
        callback.finish(false);
        return;
    };
    let id = STATE.with(|state| {
        let mut state = state.borrow_mut();
        if state.pending.is_some() {
            return None;
        }
        let id = state.next.checked_add(1)?;
        state.next = id;
        state.pending = Some(Pending {
            id,
            browser,
            frame,
            shared: shared.clone(),
            origin: origin.clone(),
            main_url,
            frame_url,
            frame_id,
            callback: callback.clone(),
        });
        Some(id)
    });
    let Some(id) = id else {
        callback.finish(false);
        return;
    };
    // SAFETY: AppKit copies both UTF-8 strings synchronously on the UI thread.
    let shown = unsafe {
        roam_permission_show(
            id,
            handle,
            origin.as_ptr(),
            origin.len(),
            description.as_ptr(),
            description.len(),
            matches!(callback, Callback::Notifications(..)),
        )
    };
    if !shown && let Some(pending) = take(id) {
        pending.callback.finish(false);
    }
}

fn take(id: u64) -> Option<Pending> {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        if state.pending.as_ref().is_some_and(|p| p.id == id) {
            state.pending.take()
        } else {
            None
        }
    })
}

fn desktop_capture(bits: u32) -> bool {
    let video = MediaAccessPermissionTypes::DESKTOP_VIDEO_CAPTURE.get_raw();
    let audio = MediaAccessPermissionTypes::DESKTOP_AUDIO_CAPTURE.get_raw();
    bits == video || bits == (video | audio)
}

fn site_prompt(bits: u32) -> bool {
    bits == PermissionRequestTypes::GEOLOCATION.get_raw()
        || bits == PermissionRequestTypes::NOTIFICATIONS.get_raw()
}

fn eligible(browser: Option<&Browser>, origin: Option<&CefString>) -> bool {
    let Some(browser) = browser.filter(|b| visible(b, 0)) else {
        return false;
    };
    let Some(origin) = origin.and_then(|s| secure_origin(&s.to_string(), true)) else {
        return false;
    };
    browser.main_frame().is_some_and(|frame| {
        frame.is_valid() != 0
            && secure_origin(&CefString::from(&frame.url()).to_string(), false) == Some(origin)
    })
}

wrap_permission_handler! {
    struct Permissions { shared: Arc<Shared>, persistent_tab: bool }
    impl PermissionHandler {
        fn on_request_media_access_permission(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut cef::Frame>,
            origin: Option<&CefString>,
            requested: u32,
            callback: Option<&mut MediaAccessCallback>,
        ) -> i32 {
            // A capture request can remain active after the permission UI closes.
            self.shared.unload_protected.store(true, Ordering::Release);
            if self.persistent_tab && description(requested).is_some()
                && eligible(browser.as_deref(), origin)
                && frame.as_ref().is_some_and(|f| f.is_valid() != 0
                    && secure_origin(&CefString::from(&f.url()).to_string(), false)
                        == origin.and_then(|s| secure_origin(&s.to_string(), true)))
                && let Some(origin) = origin.and_then(|s| secure_origin(&s.to_string(), true))
            {
                observe(&origin);
                // CEF can invoke this handler even when a site setting exists.
                // Honor an explicit block before showing an Allow Once prompt.
                if let Some(context) = browser.as_deref().and_then(|b| b.host())
                    .and_then(|h| h.request_context())
                {
                    let url = CefString::from(origin.as_str());
                    let mut all_allowed = true;
                    let mut blocked = false;
                    for (bit, category) in [
                        (MediaAccessPermissionTypes::DEVICE_AUDIO_CAPTURE.get_raw(), ContentSettingTypes::MEDIASTREAM_MIC),
                        (MediaAccessPermissionTypes::DEVICE_VIDEO_CAPTURE.get_raw(), ContentSettingTypes::MEDIASTREAM_CAMERA),
                    ] {
                        if requested & bit != 0 {
                            let value = context.content_setting(Some(&url), Some(&url), category);
                            blocked |= value == ContentSettingValues::BLOCK;
                            all_allowed &= value == ContentSettingValues::ALLOW;
                        }
                    }
                    if let Some(callback) = callback.as_deref() {
                        if blocked {
                            callback.cancel();
                            return 1;
                        }
                        if all_allowed {
                            callback.cont(requested);
                            return 1;
                        }
                    }
                }
            }
            // Returning 0 leaves source selection and Stop Sharing to Chromium.
            // Never approve desktop bits via MediaAccessCallback::cont.
            if self.persistent_tab && desktop_capture(requested)
                && frame.as_ref().is_some_and(|f| f.is_valid() != 0 && f.is_main() != 0)
                && eligible(browser.as_deref(), origin) {
                return 0;
            }
            if let Some(callback) = callback {
                // A missing requesting frame must never be treated as the main frame.
                if frame.is_none() {
                    callback.cancel();
                } else {
                    submit(&self.shared, browser, frame, origin, Callback::Media(callback.clone(), requested));
                }
            }
            1
        }
        fn on_show_permission_prompt(
            &self,
            browser: Option<&mut Browser>,
            prompt_id: u64,
            origin: Option<&CefString>,
            requested: u32,
            callback: Option<&mut PermissionPromptCallback>,
        ) -> i32 {
            if self.persistent_tab && site_prompt(requested) && eligible(browser.as_deref(), origin) {
                if let Some(origin) = origin.and_then(|s| secure_origin(&s.to_string(), true)) {
                    observe(&origin);
                }
                if requested == PermissionRequestTypes::GEOLOCATION.get_raw() {
                    return 0;
                }
                if let Some(cb) = callback {
                    submit(&self.shared, browser, None, origin, Callback::Notifications(cb.clone(), prompt_id));
                }
                return 1;
            }
            if let Some(callback) = callback {
                callback.cont(PermissionRequestResult::DENY);
            }
            1
        }
        fn on_dismiss_permission_prompt(&self, browser: Option<&mut Browser>, prompt_id: u64, _result: PermissionRequestResult) {
            let id = STATE.with(|state| {
                let state = state.borrow();
                let p = state.pending.as_ref()?;
                (matches!(&p.callback, Callback::Notifications(_, id) if *id == prompt_id)
                    && p.browser.identifier() == browser?.identifier()).then_some(p.id)
            });
            if let Some(id) = id {
                take(id);
                // SAFETY: CEF dismissed this prompt on the shared AppKit thread.
                unsafe { roam_permission_cancel(id) };
            }
        }
    }
}

pub(super) fn handler(shared: Arc<Shared>, persistent_tab: bool) -> PermissionHandler {
    Permissions::new(shared, persistent_tab)
}

// Called before a main-frame navigation, including reloads of the same URL.
pub(super) fn invalidate(browser: &Browser) {
    let id = STATE.with(|state| {
        state
            .borrow()
            .pending
            .as_ref()
            .filter(|p| p.browser.identifier() == browser.identifier())
            .map(|p| p.id)
    });
    if let Some(id) = id {
        cancel(id);
    }
}

fn cancel(id: u64) {
    if let Some(pending) = take(id) {
        // SAFETY: the native sheet is canceled only if its ID matches.
        unsafe { roam_permission_cancel(id) };
        pending.callback.finish(false);
    }
}

pub(super) fn pump() {
    website_tick();
    let id = STATE.with(|state| state.borrow().pending.as_ref().map(|p| p.id));
    if let Some(id) = id {
        let valid = STATE.with(|state| state.borrow().pending.as_ref().is_some_and(Pending::valid));
        if !valid {
            cancel(id);
        }
    }
    loop {
        let mut event = ResultEvent {
            id: 0,
            allow: false,
        };
        // SAFETY: AppKit writes the next result into the supplied structure.
        if !unsafe { roam_permission_result(&mut event) } {
            break;
        }
        if let Some(pending) = take(event.id) {
            let allow = event.allow && pending.valid();
            // SAFETY: clear the completed system request on the shared AppKit thread.
            unsafe { roam_permission_cancel(event.id) };
            pending.callback.finish(allow);
        }
    }
}

pub(super) fn shutdown() {
    let id = STATE.with(|state| state.borrow().pending.as_ref().map(|p| p.id));
    if let Some(id) = id {
        cancel(id);
    }
    // Release the retained request context before CEF shuts down.
    WEBSITES.with(|state| *state.borrow_mut() = Websites::default());
}

// Chromium owns the decisions. This index only makes origins discoverable in
// the native settings window, including origins whose prompts have been dismissed.
#[derive(Default)]
struct Websites {
    initialized: bool,
    origins: BTreeSet<String>,
    index: Option<PathBuf>,
    context: Option<RequestContext>,
    registration: Option<Registration>,
    dirty: bool,
}

wrap_setting_observer! {
    struct WebsiteObserver {}
    impl SettingObserver {
        fn on_setting_changed(
            &self,
            _requesting: Option<&CefString>,
            _top_level: Option<&CefString>,
            _category: ContentSettingTypes,
        ) {
            WEBSITES.with(|state| state.borrow_mut().dirty = true);
        }
    }
}

thread_local! {
    static WEBSITES: RefCell<Websites> = RefCell::new(Websites::default());
}

const CATEGORIES: [ContentSettingTypes; 4] = [
    ContentSettingTypes::MEDIASTREAM_CAMERA,
    ContentSettingTypes::MEDIASTREAM_MIC,
    ContentSettingTypes::GEOLOCATION,
    ContentSettingTypes::NOTIFICATIONS,
];

fn read_json(path: &Path) -> Option<serde_json::Value> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    if !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= LIMIT)
        .then(|| serde_json::from_slice(&bytes).ok())
        .flatten()
}

fn exception_origin(pattern: &str) -> Option<String> {
    let (primary, secondary) = pattern.split_once(',')?;
    if primary.contains('*') {
        return None;
    }
    let origin = secure_origin(primary, true)?;
    (secondary == "*" || secure_origin(secondary, true).as_ref() == Some(&origin)).then_some(origin)
}

impl Websites {
    fn initialize(&mut self, profile: &Path) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        let index = profile.join("roam-website-origins.json");
        if let Some(values) = read_json(&index).and_then(|v| v.as_array().cloned()) {
            self.origins.extend(
                values
                    .iter()
                    .filter_map(|v| secure_origin(v.as_str()?, true)),
            );
        }
        // Discover existing Chromium exceptions in profiles created before the
        // origin index. Ignore wildcard and third-party patterns.
        for path in [
            profile.join("Preferences"),
            profile.join("Default/Preferences"),
        ] {
            let Some(prefs) = read_json(&path) else {
                continue;
            };
            let exceptions = &prefs["profile"]["content_settings"]["exceptions"];
            for category in [
                "media_stream_camera",
                "media_stream_mic",
                "geolocation",
                "notifications",
            ] {
                let Some(entries) = exceptions[category].as_object() else {
                    continue;
                };
                self.origins.extend(
                    entries
                        .keys()
                        .filter_map(|pattern| exception_origin(pattern)),
                );
            }
        }
        self.index = Some(index);
    }

    fn save_index(&self) {
        let Some(path) = self.index.as_ref() else {
            return;
        };
        let Ok(bytes) = serde_json::to_vec(&self.origins) else {
            return;
        };
        // A new file followed by rename keeps an interrupted write from
        // corrupting the index. The profile lock excludes another Roam writer.
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos());
        let temp = path.with_extension(format!("json.{}.{nonce}.tmp", std::process::id()));
        let Ok(mut file) = fs::File::options().write(true).create_new(true).open(&temp) else {
            return;
        };
        let written = (|| -> std::io::Result<()> {
            use std::io::Write;
            file.write_all(&bytes)?;
            drop(file);
            fs::rename(&temp, path)
        })();
        if written.is_err() {
            let _ = fs::remove_file(temp);
        }
    }
}

fn observe(origin: &str) {
    // The caller has already checked that this is a persistent, visible
    // first-party request. Private and temporary contexts never initialize it.
    let Some(profile) = profile::data_dir().map(|p| p.join("Chromium")) else {
        return;
    };
    WEBSITES.with(|state| {
        let mut state = state.borrow_mut();
        state.initialize(&profile);
        if state.origins.insert(origin.to_owned()) {
            state.save_index();
            state.dirty = true;
        }
    });
}

fn setting_value(value: ContentSettingValues) -> u32 {
    if value == ContentSettingValues::ALLOW {
        1
    } else if value == ContentSettingValues::BLOCK {
        2
    } else {
        0
    }
}

fn website_model(context: &RequestContext, origins: &BTreeSet<String>) -> Vec<(String, [u32; 4])> {
    origins
        .iter()
        .map(|origin| {
            let url = CefString::from(origin.as_str());
            let values = CATEGORIES.map(|category| {
                setting_value(context.content_setting(Some(&url), Some(&url), category))
            });
            (origin.clone(), values)
        })
        .collect()
}

fn publish_websites() {
    let (context, origins) = WEBSITES.with(|state| {
        let mut state = state.borrow_mut();
        state.dirty = false;
        (state.context.clone(), state.origins.clone())
    });
    if let Some(context) = context {
        native::websites::update(website_model(&context, &origins));
    }
}

fn website_tick() {
    let refresh = WEBSITES.with(|state| {
        let state = state.borrow();
        state.dirty && state.context.is_some()
    });
    if refresh {
        publish_websites();
    }
    while let Some(edit) = native::websites::take_edit() {
        let (context, known) = WEBSITES.with(|state| {
            let state = state.borrow();
            (state.context.clone(), state.origins.contains(edit.origin()))
        });
        let Some(context) = context.filter(|_| known) else {
            continue;
        };
        let Some(origin) = secure_origin(edit.origin(), true) else {
            continue;
        };
        let url = CefString::from(origin.as_str());
        match edit {
            native::websites::Edit::Set {
                category, choice, ..
            } => {
                let Some(category) = CATEGORIES.get(category).copied() else {
                    continue;
                };
                let value = match choice {
                    0 => ContentSettingValues::DEFAULT,
                    1 => ContentSettingValues::ALLOW,
                    2 => ContentSettingValues::BLOCK,
                    _ => continue,
                };
                context.set_content_setting(Some(&url), Some(&url), category, value);
            }
            native::websites::Edit::Reset { .. } => {
                for category in CATEGORIES {
                    context.set_content_setting(
                        Some(&url),
                        Some(&url),
                        category,
                        ContentSettingValues::DEFAULT,
                    );
                }
                WEBSITES.with(|state| {
                    let mut state = state.borrow_mut();
                    state.origins.remove(&origin);
                    state.save_index();
                });
            }
        }
        publish_websites();
    }
}

impl Engine {
    /// Open permission settings for the persistent browser profile only.
    pub fn website_settings(&self) {
        if self.runtime.profile.temporary() {
            return;
        }
        let Some(context) = self.context.clone() else {
            return;
        };
        let register = WEBSITES.with(|state| {
            let mut state = state.borrow_mut();
            state.initialize(&self.runtime.profile.path);
            state.context = Some(context.clone());
            state.registration.is_none()
        });
        if register {
            let mut observer = WebsiteObserver::new();
            let registration = context.add_setting_observer(Some(&mut observer));
            WEBSITES.with(|state| state.borrow_mut().registration = registration);
        }
        publish_websites();
        native::websites::show();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_first_party_exceptions_are_discovered() {
        assert_eq!(
            exception_origin("https://example.com:443,*").as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            exception_origin("https://example.com,https://example.com:443").as_deref(),
            Some("https://example.com")
        );
        for pattern in [
            "https://[*.]example.com,*",
            "https://example.com,https://other.example",
            "https://example.com,*://example.com",
            "*,*",
            "http://example.com,*",
            "https://user@example.com,*",
        ] {
            assert!(exception_origin(pattern).is_none(), "{pattern}");
        }
    }

    #[test]
    fn only_secure_matching_origins_can_be_displayed() {
        assert_eq!(
            secure_origin("https://Example.com:443/", true).as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            secure_origin("https://example.com:8443/path?q=1", false).as_deref(),
            Some("https://example.com:8443")
        );
        for input in [
            "http://example.com/",
            "https://user@example.com/",
            "https://example.com/path",
            "https://example.com/?query",
            "https://example.com/#fragment",
            "file:///tmp/test",
            "data:text/plain,hello",
        ] {
            assert!(secure_origin(input, true).is_none(), "{input}");
        }
        assert_ne!(
            secure_origin("https://example.com/", true),
            secure_origin("https://example.com.evil/", true)
        );
    }

    #[test]
    fn native_prompts_exclude_mixed_and_unknown_requests() {
        let video = MediaAccessPermissionTypes::DESKTOP_VIDEO_CAPTURE.get_raw();
        let audio = MediaAccessPermissionTypes::DESKTOP_AUDIO_CAPTURE.get_raw();
        assert!(desktop_capture(video));
        assert!(desktop_capture(video | audio));
        assert!(!desktop_capture(audio));
        assert!(!desktop_capture(
            video | MediaAccessPermissionTypes::DEVICE_AUDIO_CAPTURE.get_raw()
        ));
        let geo = PermissionRequestTypes::GEOLOCATION.get_raw();
        let notify = PermissionRequestTypes::NOTIFICATIONS.get_raw();
        assert!(site_prompt(geo) && site_prompt(notify));
        for bits in [0, geo | notify, u32::MAX] {
            assert!(!site_prompt(bits) && !desktop_capture(bits));
        }
    }

    #[test]
    fn only_device_media_permissions_are_prompted() {
        let mic = MediaAccessPermissionTypes::DEVICE_AUDIO_CAPTURE.get_raw();
        let camera = MediaAccessPermissionTypes::DEVICE_VIDEO_CAPTURE.get_raw();
        assert_eq!(
            description(mic | camera).as_deref(),
            Some("microphone and camera")
        );
        assert!(description(0).is_none());
        assert!(description(mic | 4).is_none());
    }
}
