use super::*;
use privacy::guard;

fn kind(ty: ResourceType) -> &'static str {
    match ty {
        ResourceType::SUB_FRAME => "subdocument",
        ResourceType::SCRIPT | ResourceType::WORKER | ResourceType::SHARED_WORKER => "script",
        ResourceType::STYLESHEET => "stylesheet",
        ResourceType::IMAGE | ResourceType::FAVICON => "image",
        ResourceType::FONT_RESOURCE => "font",
        ResourceType::MEDIA => "media",
        ResourceType::XHR => "xmlhttprequest",
        ResourceType::PING => "ping",
        ResourceType::OBJECT => "object",
        _ => "other",
    }
}

// Speculative loads can precede on_address_change. Chromium already knows
// the top-level site for those requests. Opaque contexts fall back to the pane.
fn top_site(req: &Request, shared: &Shared) -> String {
    let first = CefString::from(&req.first_party_for_cookies()).to_string();
    if first.starts_with("https://") || first.starts_with("http://") {
        first
    } else {
        shared.navigation.lock().unwrap().url.clone()
    }
}

wrap_cookie_access_filter! {
    struct DenyCookies;
    impl CookieAccessFilter {
        fn can_send_cookie(&self, _browser:Option<&mut Browser>, _frame:Option<&mut cef::Frame>,
            _request:Option<&mut Request>, _cookie:Option<&Cookie>)->i32 { 0 }
        fn can_save_cookie(&self, _browser:Option<&mut Browser>, _frame:Option<&mut cef::Frame>,
            _request:Option<&mut Request>, _response:Option<&mut Response>, _cookie:Option<&Cookie>)->i32 { 0 }
    }
}
wrap_resource_request_handler! {
    struct Filter { shared:Arc<Shared>, }
    impl ResourceRequestHandler {
        fn cookie_access_filter(&self, _browser:Option<&mut Browser>, _frame:Option<&mut cef::Frame>,
            request:Option<&mut Request>)->Option<CookieAccessFilter>{
            let req=request?;
            if req.resource_type()==ResourceType::MAIN_FRAME { return None }
            let target=CefString::from(&req.url()).to_string();
            (!guard().allow_cookie(&top_site(req,&self.shared),&target)).then(DenyCookies::new)
        }
        fn on_before_resource_load(&self, _browser:Option<&mut Browser>, _frame:Option<&mut cef::Frame>,
            request:Option<&mut Request>, _cb:Option<&mut Callback>)->ReturnValue {
            let Some(req)=request else {return ReturnValue::CONTINUE};
            let url=CefString::from(&req.url()).to_string();
            let method=CefString::from(&req.method()).to_string();
            if req.resource_type()==ResourceType::MAIN_FRAME {
                if method=="GET" && let Some(secure)=guard().upgrade(&url) {
                    req.set_url(Some(&CefString::from(secure.as_str())));
                }
            } else if guard().blocks(&top_site(req,&self.shared),&url,kind(req.resource_type()),&method) {
                self.shared.blocked.fetch_add(1,Ordering::Relaxed);
                return ReturnValue::CANCEL;
            }
            ReturnValue::CONTINUE
        }
    }
}

pub(super) fn filter(shared: Arc<Shared>) -> ResourceRequestHandler {
    Filter::new(shared)
}
pub(super) fn cosmetics(shared: &Shared, frame: &cef::Frame) {
    let url = CefString::from(&frame.url()).to_string();
    let page = shared.navigation.lock().unwrap().url.clone();
    let rules = guard().selectors(&page, &url);
    if rules.is_empty() {
        return;
    }
    // List text is only JSON data. Apply selectors individually through the CSSOM,
    // never execute scriptlets, remote resources or procedural actions.
    let json = serde_json::to_string(&rules).unwrap();
    let js = format!(
        r#"(()=>{{const sheet=new CSSStyleSheet();for(const s of {json}){{try{{sheet.insertRule(s+'{{display:none!important}}')}}catch{{}}}} document.adoptedStyleSheets=[...document.adoptedStyleSheets,sheet]}})()"#
    );
    frame.execute_java_script(Some(&CefString::from(js.as_str())), None, 0);
}

unsafe extern "C" {
    fn roam_shield(bytes: *const u8, len: usize, id: usize);
    fn roam_shield_edit(id: *mut usize) -> *const std::ffi::c_char;
    fn roam_shield_result(bytes: *const u8, len: usize);
    fn roam_filter_lists(bytes: *const u8, len: usize);
    fn roam_filter_edit() -> *const std::ffi::c_char;
    fn roam_filter_result(bytes: *const u8, len: usize);
}
impl Engine {
    /// Open the global filter source editor from Settings.
    pub fn filter_lists(&self) {
        let data = guard().summary("", 0);
        // SAFETY: AppKit copies the borrowed snapshot on the main thread.
        unsafe { roam_filter_lists(data.as_ptr(), data.len()) }
    }

    pub fn privacy(&self, id: usize) {
        if let Some(p) = self.pages.iter().find(|p| p.id == id) {
            let data = guard().summary(
                &p.shared.navigation.lock().unwrap().url,
                p.shared.blocked.load(Ordering::Relaxed),
            );
            // SAFETY: AppKit copies the borrowed snapshot on the main thread.
            unsafe { roam_shield(data.as_ptr(), data.len(), id) }
        }
    }
    pub(super) fn privacy_tick(&self) {
        guard().tick();
        let mut id = 0;
        // SAFETY: the main-thread queue retains the NUL-terminated edit until next dequeue.
        let data = unsafe { roam_shield_edit(&mut id) };
        if data.is_null() {
            // SAFETY: The native queue retains the edit until the next dequeue.
            let lists = unsafe { roam_filter_edit() };
            if lists.is_null() {
                return;
            }
            // SAFETY: The native queue returns a NUL-terminated string.
            let raw = unsafe { std::ffi::CStr::from_ptr(lists) }.to_string_lossy();
            let error = match guard().apply(&raw) {
                Ok(()) => {
                    guard().tick();
                    String::new()
                }
                Err(message) => message,
            };
            // SAFETY: AppKit copies the message immediately on this thread.
            unsafe { roam_filter_result(error.as_ptr(), error.len()) };
            return;
        }
        // SAFETY: non-null pointer from the retained native buffer above.
        let raw = unsafe { std::ffi::CStr::from_ptr(data) }.to_string_lossy();
        let error = match guard().apply(&raw) {
            Ok(()) => {
                guard().tick();
                if let Some(page) = self.pages.iter().find(|p| p.id == id) {
                    page.browser.reload();
                }
                String::new()
            }
            Err(msg) => msg,
        };
        // SAFETY: AppKit copies the message immediately on this thread.
        unsafe { roam_shield_result(error.as_ptr(), error.len()) }
    }
}
