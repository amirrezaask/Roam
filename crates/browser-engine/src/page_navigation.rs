//! Per-pane Chromium history, printing and PDF export.
use super::*;
use std::{cell::RefCell, rc::Rc, sync::atomic::AtomicI32};

const HISTORY_MENU_LIMIT: usize = 20;
const JUMP_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct HistoryEntry {
    pub index: usize,
    pub title: String,
    pub url: String,
}

#[derive(Default)]
pub(super) struct State {
    // The browser's navigation epoch and visible state invalidate this snapshot.
    snapshot: Option<(SnapshotKey, Rc<Snapshot>)>,
    // CEF requires the registration to remain alive until the CDP result arrives.
    jump: Option<Jump>,
}

type SnapshotKey = (usize, String, String, bool, bool);
type Snapshot = Vec<(HistoryEntry, bool)>;

struct Jump {
    _registration: Registration,
    finished: Arc<AtomicBool>,
    started: Instant,
}

fn display_url(value: &str) -> String {
    url::Url::parse(value).map_or_else(
        |_| value.to_owned(),
        |mut url| {
            let _ = url.set_username("");
            let _ = url.set_password(None);
            url.to_string()
        },
    )
}

wrap_navigation_entry_visitor! {
    struct Visitor {
        entries: Rc<RefCell<Vec<(HistoryEntry, bool)>>>,
    }
    impl NavigationEntryVisitor {
        fn visit(&self, entry: Option<&mut NavigationEntry>, current: i32, index: i32, _total: i32) -> i32 {
            if let Some(entry) = entry
                && entry.is_valid() != 0
                && let Ok(index) = usize::try_from(index)
            {
                let url = display_url(&CefString::from(&entry.url()).to_string());
                let title = CefString::from(&entry.title()).to_string();
                let title = if title.trim().is_empty() { url.clone() } else { title };
                self.entries.borrow_mut().push((HistoryEntry { index, title, url }, current != 0));
            }
            1
        }
    }
}

fn history_menu(entries: &[(HistoryEntry, bool)], forward: bool) -> Vec<HistoryEntry> {
    let Some(current) = entries
        .iter()
        .find_map(|(entry, current)| current.then_some(entry.index))
    else {
        return Vec::new();
    };
    let mut result: Vec<_> = entries
        .iter()
        .filter(|(entry, _)| {
            if forward {
                entry.index > current
            } else {
                entry.index < current
            }
        })
        .map(|(entry, _)| entry)
        .collect();
    if forward {
        result.sort_unstable_by_key(|entry| entry.index);
    } else {
        result.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.index));
    }
    result.truncate(HISTORY_MENU_LIMIT);
    result.into_iter().cloned().collect()
}

// CEF exposes the entries' positions, while CDP requires the corresponding
// navigation entry ID. Resolve the ID against a fresh snapshot before jumping.
fn history_id(bytes: &[u8], index: usize, expected_url: &str) -> Option<i32> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let entry = value.get("entries")?.as_array()?.get(index)?;
    if display_url(entry.get("url")?.as_str()?) != expected_url {
        return None;
    }
    i32::try_from(entry.get("id")?.as_i64()?).ok()
}

wrap_dev_tools_message_observer! {
    struct JumpObserver {
        message_id: Arc<AtomicI32>,
        finished: Arc<AtomicBool>,
        navigating: Arc<AtomicBool>,
        index: usize,
        url: String,
    }
    impl DevToolsMessageObserver {
        fn on_dev_tools_method_result(&self, browser: Option<&mut Browser>, message_id: i32, success: i32, result: Option<&[u8]>) {
            if message_id == 0 || message_id != self.message_id.load(Ordering::Acquire) {
                return;
            }
            if self.navigating.load(Ordering::Acquire) {
                self.finished.store(true, Ordering::Release);
                return;
            }
            let next = if success != 0
                && let Some(id) = result.and_then(|bytes| history_id(bytes, self.index, &self.url))
                && let Some(host) = browser.and_then(|browser| browser.host())
                && let Some(mut params) = dictionary_value_create()
                && params.set_int(Some(&CefString::from("entryId")), id) != 0
            {
                host.execute_dev_tools_method(
                    0, Some(&CefString::from("Page.navigateToHistoryEntry")), Some(&mut params),
                )
            } else { 0 };
            if next == 0 {
                self.finished.store(true, Ordering::Release);
            } else {
                self.navigating.store(true, Ordering::Release);
                self.message_id.store(next, Ordering::Release);
            }
        }
    }
}

wrap_pdf_print_callback! {
    struct PdfCallback {
        window: objc2::rc::Retained<objc2_app_kit::NSWindow>,
    }
    impl PdfPrintCallback {
        fn on_pdf_print_finished(&self, _path: Option<&CefString>, ok: i32) {
            if ok == 0 {
                let Some(mtm) = objc2_foundation::MainThreadMarker::new() else { return };
                let alert = objc2_app_kit::NSAlert::new(mtm);
                alert.setMessageText(&objc2_foundation::NSString::from_str("Couldn’t save the PDF"));
                alert.setInformativeText(&objc2_foundation::NSString::from_str("Check the destination and try again."));
                alert.beginSheetModalForWindow_completionHandler(&self.window, None);
            }
        }
    }
}

fn pdf_name(title: &str) -> String {
    let name: String = title
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | ':' | '\\') {
                '-'
            } else {
                c
            }
        })
        .take(120)
        .collect();
    let name = name.trim().trim_end_matches('.');
    let name = if name.is_empty() { "Page" } else { name };
    if name.to_ascii_lowercase().ends_with(".pdf") {
        name.to_owned()
    } else {
        format!("{name}.pdf")
    }
}

impl Engine {
    fn history_snapshot(&self, id: usize) -> Rc<Snapshot> {
        let Some(page) = self.page(id) else {
            return Rc::default();
        };
        {
            let mut state = page.history.borrow_mut();
            if state.jump.as_ref().is_some_and(|jump| {
                jump.finished.load(Ordering::Acquire) || jump.started.elapsed() >= JUMP_TIMEOUT
            }) {
                state.jump = None;
            }
        }
        let nav = page.shared.navigation.lock().unwrap();
        let key = (
            page.shared.navigation_epoch.load(Ordering::Acquire),
            nav.url.clone(),
            nav.title.clone(),
            nav.back,
            nav.forward,
        );
        drop(nav);
        if let Some((cached_key, entries)) = &page.history.borrow().snapshot
            && cached_key == &key
        {
            return Rc::clone(entries);
        }
        let entries = Rc::new(RefCell::new(Vec::new()));
        if (key.3 || key.4)
            && let Some(host) = page.browser.host()
        {
            let mut visitor = Visitor::new(entries.clone());
            host.navigation_entries(Some(&mut visitor), 0);
        }
        let entries = Rc::new(entries.take());
        page.history.borrow_mut().snapshot = Some((key, Rc::clone(&entries)));
        entries
    }

    pub fn history_entries(&self, id: usize, forward: bool) -> Vec<HistoryEntry> {
        history_menu(&self.history_snapshot(id), forward)
    }

    pub fn go_to_history(&self, id: usize, index: usize) {
        let Some(entry) = self
            .history_snapshot(id)
            .iter()
            .find_map(|(entry, current)| (entry.index == index && !current).then(|| entry.clone()))
        else {
            return;
        };
        let Some(page) = self.page(id) else { return };
        let Some(host) = page.browser.host() else {
            return;
        };
        let mut state = page.history.borrow_mut();
        state.jump = None;
        let message_id = Arc::new(AtomicI32::new(0));
        let finished = Arc::new(AtomicBool::new(false));
        let mut observer = JumpObserver::new(
            message_id.clone(),
            finished.clone(),
            Arc::new(AtomicBool::new(false)),
            index,
            entry.url,
        );
        let Some(registration) = host.add_dev_tools_message_observer(Some(&mut observer)) else {
            return;
        };
        let assigned = host.execute_dev_tools_method(
            0,
            Some(&CefString::from("Page.getNavigationHistory")),
            None,
        );
        if assigned != 0 {
            message_id.store(assigned, Ordering::Release);
            state.jump = Some(Jump {
                _registration: registration,
                finished,
                started: Instant::now(),
            });
            page.shared.begin_navigation();
        }
    }

    pub fn print_page(&self, id: usize) {
        if let Some(host) = self.page(id).and_then(|page| page.browser.host()) {
            host.print();
        }
    }

    pub fn save_page_pdf(&self, id: usize) {
        use block2::RcBlock;
        use objc2::msg_send;
        use objc2_app_kit::NSSavePanel;
        use objc2_foundation::{MainThreadMarker, NSArray, NSString};

        let Some(page) = self.page(id) else { return };
        let Some(window) = crate::native::root().window() else {
            return;
        };
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let nav = page.shared.navigation.lock().unwrap();
        let title = if nav.title.is_empty() {
            nav.url.clone()
        } else {
            nav.title.clone()
        };
        drop(nav);
        let browser = page.browser.clone();
        let panel = NSSavePanel::savePanel(mtm);
        panel.setTitle(Some(&NSString::from_str("Save Page as PDF")));
        panel.setNameFieldStringValue(&NSString::from_str(&pdf_name(&title)));
        let types = NSArray::from_slice(&[&*NSString::from_str("pdf")]);
        // SAFETY: NSSavePanel accepts an NSArray of file extensions.
        unsafe {
            let _: () = msg_send![&*panel, setAllowedFileTypes: &*types];
        }
        let captured = panel.clone();
        let callback_window = window.clone();
        let completion = RcBlock::new(move |response: isize| {
            if response != 1 {
                return;
            }
            let Some(path) = captured
                .URL()
                .and_then(|url| url.path())
                .map(|path| path.to_string())
            else {
                return;
            };
            let Some(host) = browser.host() else { return };
            let mut callback = PdfCallback::new(callback_window.clone());
            let settings = PdfPrintSettings {
                print_background: 1,
                prefer_css_page_size: 1,
                ..Default::default()
            };
            host.print_to_pdf(
                Some(&CefString::from(path.as_str())),
                Some(&settings),
                Some(&mut callback),
            );
        });
        panel.beginSheetModalForWindow_completionHandler(&window, &completion);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_is_directional_and_nearest_first() {
        let entries: Vec<_> = (0..5)
            .map(|index| {
                (
                    HistoryEntry {
                        index,
                        title: index.to_string(),
                        url: format!("https://example.org/{index}"),
                    },
                    index == 2,
                )
            })
            .collect();
        let indexes = |forward| {
            history_menu(&entries, forward)
                .into_iter()
                .map(|e| e.index)
                .collect::<Vec<_>>()
        };
        assert_eq!(indexes(false), [1, 0]);
        assert_eq!(indexes(true), [3, 4]);
        assert!(history_menu(&[], false).is_empty());
    }

    #[test]
    fn jump_rejects_stale_entries() {
        let bytes = br#"{"entries":[{"id":42,"url":"https://example.org/"}]}"#;
        assert_eq!(history_id(bytes, 0, "https://example.org/"), Some(42));
        assert_eq!(history_id(bytes, 0, "https://other.example/"), None);
        assert_eq!(history_id(bytes, 1, "https://example.org/"), None);
    }

    #[test]
    fn pdf_names_cannot_escape_the_selected_directory() {
        assert_eq!(pdf_name("../a:b"), "..-a-b.pdf");
        assert_eq!(pdf_name(""), "Page.pdf");
        assert_eq!(pdf_name("Report.PDF"), "Report.PDF");
    }
}
