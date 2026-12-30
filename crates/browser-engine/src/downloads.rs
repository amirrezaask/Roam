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
    progress: HashSet<u64>,
    last_scope: Option<Option<PathBuf>>,
}

enum SyncData {
    Snapshot(Vec<u8>),
    Progress(Vec<u8>),
}

#[derive(Serialize)]
struct Progress {
    id: u64,
    received: i64,
    total: i64,
}

impl State {
    fn allocate(&mut self) -> u64 {
        self.next += 1;
        self.next
    }
    fn snapshot_changed(&mut self) {
        self.dirty = true;
        self.progress.clear();
    }
    fn progress_changed(&mut self, id: u64) {
        if !self.dirty {
            self.progress.insert(id);
        }
    }
    fn prepare_sync(&mut self, scope: &Option<PathBuf>, snapshot: bool) -> Option<SyncData> {
        if snapshot || self.last_scope.as_ref() != Some(scope) {
            self.snapshot_changed();
        }
        self.load(scope);
        if self.dirty {
            let records: Vec<_> = self
                .records
                .values()
                .rev()
                .filter(|r| &r.scope == scope)
                .collect();
            let bytes = serde_json::to_vec(&records).ok()?;
            self.dirty = false;
            self.progress.clear();
            self.last_scope = Some(scope.clone());
            Some(SyncData::Snapshot(bytes))
        } else if !self.progress.is_empty() {
            let progress: Vec<_> = self
                .progress
                .iter()
                .filter_map(|id| self.records.get(id))
                .filter(|r| &r.scope == scope && r.status == Status::Active)
                .map(|r| Progress {
                    id: r.id,
                    received: r.received,
                    total: r.total,
                })
                .collect();
            let bytes = serde_json::to_vec(&progress).ok()?;
            self.progress.clear();
            if progress.is_empty() {
                None
            } else {
                Some(SyncData::Progress(bytes))
            }
        } else {
            None
        }
    }
    // Clearing changes history records only. In-progress and choosing downloads remain.
    fn clear_finished(&mut self, scope: &Option<PathBuf>) {
        if self.last_scope.as_ref() != Some(scope) {
            return;
        }
        let before = self.records.len();
        self.records.retain(|_, record| {
            &record.scope != scope
                || !matches!(
                    record.status,
                    Status::Complete | Status::Failed | Status::Canceled
                )
        });
        if self.records.len() != before {
            self.snapshot_changed();
            self.persist(scope);
        }
    }
    fn remove_finished(&mut self, id: u64, scope: &Option<PathBuf>) {
        if self.last_scope.as_ref() != Some(scope) {
            return;
        }
        if self.records.get(&id).is_some_and(|r| {
            &r.scope == scope
                && matches!(
                    r.status,
                    Status::Complete | Status::Failed | Status::Canceled
                )
        }) {
            self.records.remove(&id);
            self.snapshot_changed();
            self.persist(scope);
        }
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
        self.snapshot_changed();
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
    fn roam_download_prompt(id: u64, name: *const u8, len: usize);
    fn roam_download_result(result: *mut PromptResult) -> bool;
    fn roam_download_command(command: *mut Command) -> bool;
    fn roam_download_sync(bytes: *const u8, len: usize);
    fn roam_download_progress(bytes: *const u8, len: usize);
    fn roam_download_view_state() -> i32;
    fn roam_download_show(manager: bool);
    fn roam_download_reveal(bytes: *const u8, len: usize);
}

wrap_download_handler! {
    pub struct Downloads { shared: Arc<Shared> }
    impl DownloadHandler {
        fn can_download(&self, _browser: Option<&mut Browser>, _url: Option<&CefString>, _method: Option<&CefString>) -> i32 {
            self.shared.unload_protected.store(true, Ordering::Release);
            1
        }
        fn on_before_download(
            &self,
            _browser: Option<&mut Browser>,
            item: Option<&mut DownloadItem>,
            suggested: Option<&CefString>,
            callback: Option<&mut BeforeDownloadCallback>,
        ) -> i32 {
            self.shared.unload_protected.store(true, Ordering::Release);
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
                state.snapshot_changed();
                id
            });
            // SAFETY: AppKit copies the suggested filename synchronously on the UI thread.
            unsafe { roam_download_prompt(id, name.as_ptr(), name.len()) };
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
                let old_status = record.status.clone();
                let old_received = record.received;
                let old_total = record.total;
                let mut path_changed = false;
                record.received = item.received_bytes();
                record.total = item.total_bytes();
                let path = CefString::from(&item.full_path()).to_string();
                if !path.is_empty() && path != record.path {
                    record.path = path;
                    path_changed = true;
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
                let structure_changed = path_changed || record.status != old_status;
                let changed = structure_changed || record.received != old_received || record.total != old_total;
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
                if structure_changed {
                    state.snapshot_changed();
                } else if changed {
                    state.progress_changed(id);
                }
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
        if !unsafe { roam_download_result(&mut result) } {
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
            state.snapshot_changed();
            callback
        });
        if let Some(callback) = callback
            && !path.is_empty()
        {
            callback.cont(Some(&CefString::from(path.as_str())), 0);
            // SAFETY: present the native popover on the main thread.
            unsafe { roam_download_show(false) };
        }
    }
    loop {
        let mut command = Command { id: 0, action: 0 };
        // SAFETY: AppKit writes the next command to this initialized structure.
        if !unsafe { roam_download_command(&mut command) } {
            break;
        }
        if command.action == 4 {
            STATE.with(|state| {
                state
                    .borrow_mut()
                    .remove_finished(command.id, &crate::data_dir())
            });
            continue;
        }
        if command.action == 3 {
            STATE.with(|state| state.borrow_mut().clear_finished(&crate::data_dir()));
            continue;
        }
        let (cancel, reveal) = STATE.with(|state| {
            let state = state.borrow();
            let scope = crate::data_dir();
            let record = state.records.get(&command.id).filter(|r| r.scope == scope);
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
            unsafe { roam_download_reveal(path.as_ptr(), path.len()) };
        }
    }
    sync();
}

fn sync() {
    // SAFETY: AppKit reports visibility and whether a newly shown view needs a snapshot.
    let view = unsafe { roam_download_view_state() };
    if view & 1 == 0 {
        return;
    }
    let data = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let scope = crate::data_dir();
        state.prepare_sync(&scope, view & 2 != 0)
    });
    match data {
        // SAFETY: AppKit parses and copies this JSON synchronously.
        Some(SyncData::Snapshot(bytes)) => unsafe {
            roam_download_sync(bytes.as_ptr(), bytes.len())
        },
        // SAFETY: AppKit applies these progress updates synchronously.
        Some(SyncData::Progress(bytes)) => unsafe {
            roam_download_progress(bytes.as_ptr(), bytes.len())
        },
        None => {}
    }
}

impl Engine {
    pub fn downloads(&self, manager: bool) {
        // SAFETY: native UI is owned by AppKit on this thread.
        unsafe { roam_download_show(manager) };
        sync();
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
    fn progress_only_sends_changed_active_rows_and_reopening_refreshes() {
        let scope = Some(PathBuf::from("/normal-profile"));
        let mut state = State::default();
        for n in 0..20_002 {
            let id = state.allocate();
            state.records.insert(
                id,
                Record {
                    id,
                    name: format!("file-{n}"),
                    path: format!("/downloads/file-{n}"),
                    received: 0,
                    total: 100,
                    status: if n < 20_000 {
                        Status::Complete
                    } else {
                        Status::Active
                    },
                    scope: scope.clone(),
                },
            );
        }
        let Some(SyncData::Snapshot(full)) = state.prepare_sync(&scope, true) else {
            panic!("expected snapshot")
        };
        state.records.get_mut(&20_001).unwrap().received = 42;
        state.progress_changed(20_001);
        state.progress_changed(20_001);
        let Some(SyncData::Progress(bytes)) = state.prepare_sync(&scope, false) else {
            panic!("expected progress")
        };
        assert!(bytes.len() < 100 && full.len() > bytes.len() * 1_000);
        let rows: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            rows,
            serde_json::json!([{"id": 20_001, "received": 42, "total": 100}])
        );
        assert!(state.prepare_sync(&scope, false).is_none());
        assert!(matches!(
            state.prepare_sync(&scope, true),
            Some(SyncData::Snapshot(_))
        ));
        state.records.get_mut(&20_001).unwrap().status = Status::Canceled;
        state.snapshot_changed();
        assert!(matches!(
            state.prepare_sync(&scope, false),
            Some(SyncData::Snapshot(_))
        ));
    }

    #[test]
    fn switching_scopes_always_replaces_the_snapshot() {
        let normal = Some(PathBuf::from("/normal-profile"));
        let mut state = State::default();
        for (scope, name) in [(normal.clone(), "normal-file"), (None, "private-file")] {
            let id = state.allocate();
            state.records.insert(
                id,
                Record {
                    id,
                    name: name.into(),
                    path: String::new(),
                    received: 0,
                    total: 1,
                    status: Status::Active,
                    scope,
                },
            );
        }
        let Some(SyncData::Snapshot(normal_bytes)) = state.prepare_sync(&normal, false) else {
            panic!("expected normal snapshot")
        };
        assert!(String::from_utf8_lossy(&normal_bytes).contains("normal-file"));
        assert!(!String::from_utf8_lossy(&normal_bytes).contains("private-file"));
        let Some(SyncData::Snapshot(private_bytes)) = state.prepare_sync(&None, false) else {
            panic!("expected private snapshot")
        };
        assert!(String::from_utf8_lossy(&private_bytes).contains("private-file"));
        assert!(!String::from_utf8_lossy(&private_bytes).contains("normal-file"));
        state.progress_changed(2);
        let Some(SyncData::Snapshot(returned)) = state.prepare_sync(&normal, false) else {
            panic!("expected normal snapshot")
        };
        assert!(!String::from_utf8_lossy(&returned).contains("private-file"));
    }

    #[test]
    fn clearing_finished_removes_only_current_scope_records() {
        let dir =
            std::env::temp_dir().join(format!("roam-clear-download-check-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("download.txt");
        std::fs::write(&file, b"keep this file").unwrap();
        let normal = Some(dir.clone());
        let mut state = State::default();
        for (status, scope) in [
            (Status::Complete, normal.clone()),
            (Status::Failed, normal.clone()),
            (Status::Canceled, normal.clone()),
            (Status::Active, normal.clone()),
            (Status::Choosing, normal.clone()),
            (Status::Complete, None),
        ] {
            let id = state.allocate();
            state.records.insert(
                id,
                Record {
                    id,
                    status,
                    scope,
                    name: format!("file-{id}"),
                    path: file.to_string_lossy().into_owned(),
                    received: 0,
                    total: 0,
                },
            );
        }
        // A stale view must not clear another profile's history.
        state.last_scope = Some(normal.clone());
        state.clear_finished(&None);
        assert_eq!(state.records.len(), 6);
        state.clear_finished(&normal);
        assert_eq!(state.records.keys().copied().collect::<Vec<_>>(), [4, 5, 6]);
        assert!(state.dirty);
        assert_eq!(std::fs::read(&file).unwrap(), b"keep this file");
        state.remove_finished(4, &normal);
        state.remove_finished(6, &normal);
        assert!(state.records.contains_key(&4) && state.records.contains_key(&6));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn persist_only_normal_finished_downloads() {
        let dir = std::env::temp_dir().join(format!("roam-download-check-{}", std::process::id()));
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
