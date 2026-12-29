//! Use Chromium’s picker and site settings only in persistent Chrome panes.
use super::*;
use std::cell::RefCell;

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
}

#[cfg(test)]
mod tests {
    use super::*;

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
