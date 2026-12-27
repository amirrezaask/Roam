//! Download callbacks and native download views run on the CEF/AppKit UI thread.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
    ffi::{CStr, c_char},
    path::PathBuf,
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Status {
    Choosing,
    Active,
    Complete,
    Failed,
    Canceled,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Record {
    id: u64,
    name: String,
    path: String,
    received: i64,
    total: i64,
    status: Status,
    #[serde(skip)]
    scope: Option<PathBuf>,
}

#[derive(Default)]
struct State {
    next: u64,
    records: BTreeMap<u64, Record>,
    ids: HashMap<u32, u64>,
    choosing: HashMap<u64, BeforeDownloadCallback>,
    active: HashMap<u64, DownloadItemCallback>,
    loaded: HashSet<PathBuf>,
    dirty: bool,
    last_scope: Option<Option<PathBuf>>,
}
impl State {
    fn allocate(&mut self) -> u64 {
        self.next += 1;
        self.next
    }
    fn load(&mut self, scope: &Option<PathBuf>) {
        let Some(dir) = scope else { return };
        if self.loaded.contains(dir) {
            return;
        }
        self.loaded.insert(dir.clone());
        let Ok(bytes) = std::fs::read(dir.join("downloads.json")) else {
            return;
        };
        let Ok(records) = serde_json::from_slice::<Vec<Record>>(&bytes) else {
            return;
        };
        for mut record in records {
            if !matches!(record.status, Status::Complete | Status::Failed) {
                continue;
            }
            record.id = self.allocate();
            record.scope = Some(dir.clone());
            self.records.insert(record.id, record);
        }
        self.dirty = true;
    }
    fn persist(&self, scope: &Option<PathBuf>) {
        let Some(dir) = scope else { return };
        let records: Vec<_> = self
            .records
            .values()
            .filter(|r| &r.scope == scope && matches!(r.status, Status::Complete | Status::Failed))
            .collect();
        let Ok(bytes) = serde_json::to_vec(&records) else {
            return;
        };
        if std::fs::create_dir_all(dir).is_ok() {
            let temporary = dir.join(format!("downloads.{}.tmp", std::process::id()));
            if std::fs::write(&temporary, bytes).is_ok() {
                let _ = std::fs::rename(temporary, dir.join("downloads.json"));
            }
        }
    }
}
thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

#[repr(C)]
struct PromptResult {
    id: u64,
    path: *const c_char,
}
#[repr(C)]
struct Command {
    id: u64,
    action: i32,
}
unsafe extern "C" {
    fn ply_download_prompt(id: u64, name: *const u8, len: usize);
    fn ply_download_result(result: *mut PromptResult) -> bool;
    fn ply_download_command(command: *mut Command) -> bool;
    fn ply_download_sync(bytes: *const u8, len: usize);
    fn ply_download_show(manager: bool);
    fn ply_download_reveal(bytes: *const u8, len: usize);
}

wrap_download_handler! {
    pub struct Downloads;
    impl DownloadHandler {
        fn can_download(&self, _browser: Option<&mut Browser>, _url: Option<&CefString>, _method: Option<&CefString>) -> i32 {
            1
        }
        fn on_before_download(
            &self,
            _browser: Option<&mut Browser>,
            item: Option<&mut DownloadItem>,
            suggested: Option<&CefString>,
            callback: Option<&mut BeforeDownloadCallback>,
        ) -> i32 {
            let (Some(item), Some(callback)) = (item, callback) else { return 0 };
            let name = suggested.map(ToString::to_string)
                .unwrap_or_else(|| CefString::from(&item.suggested_file_name()).to_string());
            let scope = crate::data_dir();
            let id = STATE.with(|state| {
                let mut state = state.borrow_mut();
                state.load(&scope);
                let id = state.allocate();
                state.ids.insert(item.id(), id);
                state.choosing.insert(id, callback.clone());
                state.records.insert(id, Record {
                    id, name: name.clone(), path: String::new(),

                    received: 0, total: item.total_bytes(), status: Status::Choosing, scope,
                });
                state.dirty = true;
                id
            });
            // SAFETY: AppKit copies the suggested filename synchronously on the UI thread.
            unsafe { ply_download_prompt(id, name.as_ptr(), name.len()) };
            1
        }
        fn on_download_updated(
            &self,
            _browser: Option<&mut Browser>,
            item: Option<&mut DownloadItem>,
            callback: Option<&mut DownloadItemCallback>,
        ) {
            let Some(item) = item else { return };
            STATE.with(|state| {
                let mut state = state.borrow_mut();
                let Some(&id) = state.ids.get(&item.id()) else { return };
                let Some(record) = state.records.get_mut(&id) else { return };
                let old = record.clone();
                record.received = item.received_bytes();
                record.total = item.total_bytes();
                let path = CefString::from(&item.full_path()).to_string();
                if !path.is_empty() {
                    record.path = path;
                }
                record.status = if item.is_complete() != 0 {
                    Status::Complete
                } else if item.is_interrupted() != 0 {
                    Status::Failed
                } else if item.is_canceled() != 0 {
                    Status::Canceled
                } else if item.is_in_progress() != 0 && record.status != Status::Choosing {
                    Status::Active
                } else {
                    record.status.clone()
                };
                let changed = *record != old;
                let terminal = matches!(record.status, Status::Complete | Status::Failed | Status::Canceled);
                let scope = record.scope.clone();
                let persist = changed && matches!(record.status, Status::Complete | Status::Failed);
                if let Some(callback) = callback && !terminal {
                    state.active.insert(id, callback.clone());
                }
                if terminal {
                    state.active.remove(&id);
                    state.choosing.remove(&id);
                    state.ids.remove(&item.id());
                }
                state.dirty |= changed;
                if persist {
                    state.persist(&scope);
                }
            });
        }
    }
}

pub(super) fn pump() {
    loop {
        let mut result = PromptResult {
            id: 0,
            path: std::ptr::null(),
        };
        // SAFETY: AppKit fills the result and keeps its path alive until the next dequeue.
        if !unsafe { ply_download_result(&mut result) } {
            break;
        }
        let path = if result.path.is_null() {
            String::new()
        } else {
            // SAFETY: the native queue returns a NUL-terminated string.
            unsafe { CStr::from_ptr(result.path) }
                .to_string_lossy()
                .into_owned()
        };
        let callback = STATE.with(|state| {
            let mut state = state.borrow_mut();
            let callback = state.choosing.remove(&result.id);
            if path.is_empty() {
                state.records.remove(&result.id);
                state.ids.retain(|_, value| *value != result.id);
            } else if let Some(record) = state.records.get_mut(&result.id) {
                record.path.clone_from(&path);
                record.status = Status::Active;
            }
            state.dirty = true;
            callback
        });
        if let Some(callback) = callback
            && !path.is_empty()
        {
            callback.cont(Some(&CefString::from(path.as_str())), 0);
            // SAFETY: present the native popover on the main thread.
            unsafe { ply_download_show(false) };
        }
    }
    loop {
        let mut command = Command { id: 0, action: 0 };
        // SAFETY: AppKit writes the next command to this initialized structure.
        if !unsafe { ply_download_command(&mut command) } {
            break;
        }
        let (cancel, reveal) = STATE.with(|state| {
            let state = state.borrow();
            let record = state.records.get(&command.id);
            let cancel = (command.action == 1
                && record.is_some_and(|r| r.status == Status::Active))
            .then(|| state.active.get(&command.id).cloned())
            .flatten();
            let reveal = record
                .filter(|r| command.action == 2 && r.status == Status::Complete)
                .map(|r| r.path.clone());
            (cancel, reveal)
        });
        if let Some(callback) = cancel {
            callback.cancel();
        }
        if let Some(path) = reveal {
            // SAFETY: AppKit copies this live path during the call.
            unsafe { ply_download_reveal(path.as_ptr(), path.len()) };
        }
    }
    sync();
}

fn sync() {
    let bytes = STATE.with(|state| {
        let mut state = state.borrow_mut();
        if !state.dirty && state.last_scope.is_some() {
            return None;
        }
        let scope = crate::data_dir();
        state.load(&scope);
        state.last_scope = Some(scope.clone());
        state.dirty = false;
        let records: Vec<_> = state
            .records
            .values()
            .rev()
            .filter(|r| r.scope == scope)
            .collect();
        serde_json::to_vec(&records).ok()
    });
    if let Some(bytes) = bytes {
        // SAFETY: AppKit parses and copies this JSON synchronously.
        unsafe { ply_download_sync(bytes.as_ptr(), bytes.len()) };
    }
}

impl Engine {
    pub fn downloads(&self, manager: bool) {
        sync();
        // SAFETY: native UI is owned by AppKit on this thread.
        unsafe { ply_download_show(manager) };
    }

    pub fn save_page(&self, id: usize, url: &str) {
        if !url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https")) {
            return;
        }
        if let Some(host) = self
            .pages
            .iter()
            .find(|p| p.id == id)
            .and_then(|p| p.browser.host())
        {
            host.start_download(Some(&CefString::from(url)));
        }
    }
}

// Release CEF callbacks before shutting down the CEF runtime.
pub(super) fn shutdown() {
    let (choosing, active) = STATE.with(|state| {
        let mut state = state.borrow_mut();
        (
            std::mem::take(&mut state.choosing),
            std::mem::take(&mut state.active),
        )
    });
    drop(choosing);
    drop(active);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn persist_only_normal_finished_downloads() {
        let dir = std::env::temp_dir().join(format!("ply-download-check-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let normal = Some(dir.clone());
        let mut state = State::default();
        for (status, scope) in [
            (Status::Complete, None),
            (Status::Failed, None),
            (Status::Active, normal.clone()),
            (Status::Canceled, normal.clone()),
            (Status::Complete, normal.clone()),
            (Status::Failed, normal.clone()),
        ] {
            let id = state.allocate();
            state.records.insert(
                id,
                Record {
                    id,
                    status,
                    scope,
                    name: format!("file-{id}"),

                    path: String::new(),
                    received: 0,
                    total: 0,
                },
            );
        }
        state.persist(&None);
        assert!(!dir.join("downloads.json").exists());
        state.persist(&normal);
        let mut restored = State::default();
        restored.load(&normal);
        assert_eq!(
            restored
                .records
                .values()
                .map(|r| r.name.as_str())
                .collect::<Vec<_>>(),
            ["file-5", "file-6"]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
