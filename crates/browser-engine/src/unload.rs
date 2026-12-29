//! Conservative, asynchronous eligibility check for discarding a web page.
use super::*;
use std::sync::atomic::AtomicI32;

const TIMEOUT: Duration = Duration::from_secs(2);

pub(super) struct Probe {
    pub(super) id: usize,
    url: String,
    epoch: usize,
    started: Instant,
    result: Arc<Mutex<Option<bool>>>,
    // The registration keeps the observer attached until the probe is canceled.
    _registration: Registration,
}

wrap_dev_tools_message_observer! {
    struct Observer {
        result: Arc<Mutex<Option<bool>>>,
        message_id: Arc<AtomicI32>,
    }
    impl DevToolsMessageObserver {
        fn on_dev_tools_method_result(
            &self,
            _browser: Option<&mut Browser>,
            message_id: i32,
            success: i32,
            result: Option<&[u8]>,
        ) {
            if message_id != 0 && message_id == self.message_id.load(Ordering::Acquire) {
                let eligible = success != 0 && result.is_some_and(evaluation_is_safe);
                *self.result.lock().unwrap() = Some(eligible);
            }
        }
    }
}

fn evaluation_is_safe(bytes: &[u8]) -> bool {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return false;
    };
    value.get("exceptionDetails").is_none()
        && value.pointer("/result/type").and_then(|v| v.as_str()) == Some("boolean")
        && value.pointer("/result/value").and_then(|v| v.as_bool()) == Some(true)
}

// Reject forms and embedded documents conservatively, including fields modified
// without a user input event. User activation covers interaction in this document.
fn expression(url: &str) -> Option<String> {
    let url = serde_json::to_string(url).ok()?;
    Some(format!(
        r#"(() => {{
            if (location.href !== {url} || document.readyState !== 'complete') return false;
            if (!navigator.userActivation || navigator.userActivation.hasBeenActive) return false;
            if (typeof getEventListeners !== 'function' || window.onbeforeunload ||
                getEventListeners(window).beforeunload?.length) return false;
            if (document.fullscreenElement || document.pictureInPictureElement) return false;
            if (document.querySelector('form, input, textarea, select, [contenteditable], iframe, frame, audio, video, object, embed')) return false;
            const elements = document.getElementsByTagName('*');
            if (elements.length > 10000) return false;
            for (const element of elements) {{
                if (element.shadowRoot || element.localName.includes('-')) return false;
            }}
            return true;
        }})()"#
    ))
}

impl Engine {
    pub fn has_page(&self, id: usize) -> bool {
        self.page(id).is_some()
    }

    pub fn cancel_unload(&mut self) {
        self.unload_probe = None;
    }

    /// Poll one candidate. A missing, stale, timed-out, or failed probe is protected.
    pub fn check_unload(&mut self, id: usize, url: &str) -> Option<bool> {
        let valid_url = url::Url::parse(url)
            .ok()
            .filter(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.username().is_empty()
                    && url.password().is_none()
            })
            .map(|url| url.to_string());
        let Some(url) = valid_url else {
            self.cancel_unload();
            return Some(false);
        };
        let Some(page) = self.page(id) else {
            self.cancel_unload();
            return Some(false);
        };
        let nav = page.shared.navigation.lock().unwrap();
        let epoch = page.shared.navigation_epoch.load(Ordering::Acquire);
        let safe_navigation = !nav.loading
            && !nav.back
            && !nav.forward
            && nav.error.is_none()
            && url::Url::parse(&nav.url)
                .ok()
                .is_some_and(|u| u.as_str() == url);
        drop(nav);
        let host = page.browser.host();
        let safe = safe_navigation
            && page.browser.is_valid() != 0
            && !page.shared.closed.load(Ordering::Acquire)
            && !page.shared.renderer_crashed.load(Ordering::Acquire)
            && !page.shared.unload_protected.load(Ordering::Acquire)
            && host.as_ref().is_some_and(|host| host.has_dev_tools() == 0)
            && page.browser.main_frame().is_some_and(|frame| {
                frame.is_valid() != 0 && CefString::from(&frame.url()).to_string() == url
            });
        if !safe {
            self.cancel_unload();
            return Some(false);
        }
        if let Some(probe) = self.unload_probe.as_ref()
            && probe.id == id
            && probe.url == url
        {
            if probe.epoch != epoch || probe.started.elapsed() >= TIMEOUT {
                self.cancel_unload();
                return Some(false);
            }
            let result = *probe.result.lock().unwrap();
            if result.is_some() {
                self.cancel_unload();
            }
            return result;
        }
        self.cancel_unload();
        let Some(host) = host else { return Some(false) };
        let Some(expression) = expression(&url) else {
            return Some(false);
        };
        let result = Arc::new(Mutex::new(None));
        let message_id = Arc::new(AtomicI32::new(0));
        let mut observer = Observer::new(result.clone(), message_id.clone());
        let Some(registration) = host.add_dev_tools_message_observer(Some(&mut observer)) else {
            return Some(false);
        };
        let Some(mut params) = dictionary_value_create() else {
            return Some(false);
        };
        if params.set_string(
            Some(&CefString::from("expression")),
            Some(&CefString::from(expression.as_str())),
        ) == 0
            || params.set_bool(Some(&CefString::from("returnByValue")), 1) == 0
            || params.set_bool(Some(&CefString::from("includeCommandLineAPI")), 1) == 0
        {
            return Some(false);
        }
        let assigned = host.execute_dev_tools_method(
            0,
            Some(&CefString::from("Runtime.evaluate")),
            Some(&mut params),
        );
        if assigned == 0 {
            return Some(false);
        }
        message_id.store(assigned, Ordering::Release);
        self.unload_probe = Some(Probe {
            id,
            url,
            epoch,
            started: Instant::now(),
            result,
            _registration: registration,
        });
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_successful_boolean_result_is_eligible() {
        assert!(evaluation_is_safe(
            br#"{"result":{"type":"boolean","value":true}}"#
        ));
        for value in [
            br#"{"result":{"type":"boolean","value":false}}"#.as_slice(),
            br#"{"result":{"type":"string","value":"true"}}"#.as_slice(),
            br#"{"result":{"type":"boolean","value":true},"exceptionDetails":{}}"#.as_slice(),
            b"invalid".as_slice(),
        ] {
            assert!(!evaluation_is_safe(value));
        }
    }
}
