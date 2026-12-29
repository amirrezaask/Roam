use super::*;
use std::ffi::{CStr, c_char, c_void};

// Include serialization and synchronous AppKit layout in the budget. Aim for
// one batch per 60 Hz frame, with room for input and paint on costly threads.
fn render_interval(cost: Duration) -> Duration {
    cost.saturating_mul(3)
        .clamp(Duration::from_millis(16), Duration::from_millis(32))
}

unsafe extern "C" {
    fn roam_agent_create(pane: i32) -> *mut c_void;
    fn roam_agent_model(p: *mut c_void, bytes: *const u8, n: usize);
    fn roam_agent_visible(p: *mut c_void) -> bool;
    fn roam_agent_event() -> *const c_char;
    fn roam_agent_executable() -> *const c_char;
    fn roam_agent_login(bytes: *const u8, n: usize);
    fn roam_agent_notify(id: i32, bytes: *const u8, n: usize);
    fn roam_agent_command(id: i32, code: i32);
}
pub(super) fn login(url: &str) {
    // SAFETY: URL bytes are borrowed synchronously on the main thread.
    unsafe { roam_agent_login(url.as_ptr(), url.len()) }
}
fn executable() -> String {
    // SAFETY: AppKit returns an autoreleased string valid through this copy.
    unsafe {
        CStr::from_ptr(roam_agent_executable())
            .to_string_lossy()
            .into_owned()
    }
}
fn next() -> Option<Value> {
    // SAFETY: the main-thread queue holds the current buffer until the next pop.
    unsafe {
        let ptr = roam_agent_event();
        if ptr.is_null() {
            return None;
        }
        serde_json::from_slice(CStr::from_ptr(ptr).to_bytes()).ok()
    }
}

impl Hub {
    pub(super) fn notice(&self, id: usize, message: &str) {
        // SAFETY: the notification API copies the bytes before returning.
        unsafe { roam_agent_notify(id as i32, message.as_ptr(), message.len()) }
    }
    fn event(&mut self, mut e: Value) {
        let Some(id) = e["paneID"].as_u64().map(|n| n as usize) else {
            return;
        };
        let action = string(&e, "action").to_string();
        if action == "jump" {
            if let Some(target) = e["pane"].as_u64()
                && self.sessions.contains_key(&(target as usize))
            {
                self.changes
                    .push_back((target as usize, json!({"action":"jump"})));
            }
            return;
        }
        let Some(s) = self.sessions.get_mut(&id) else {
            return;
        };
        if string(&e, "key").parse::<u64>().ok() != Some(s.token) {
            return;
        }
        match action.as_str() {
            "send" | "steer" | "draft" => {
                let text = string(&e, "text");
                let attachments = paths(&e);
                if action == "draft" {
                    s.draft.text = text.into();
                    s.draft.attachments = attachments;
                    self.save(id);
                } else {
                    self.send(
                        id,
                        json!({"text":text,"attachments":attachments}),
                        action == "steer",
                    );
                }
            }
            "options" => {
                s.draft.options = json!({"model":string(&e,"model"),"effort":string(&e,"effort"),"permission":string(&e,"permission"),"fast":e["fast"]==true,"plan":e["plan"]==true});
                s.dirty = true;
                self.save(id);
            }
            "defaults" => {
                self.store.defaults = s.draft.options.clone();
                self.save(id);
            }
            "queue" => {
                s.draft.queue = array(&e["queue"]).to_vec();
                s.dirty = true;
                self.save(id);
            }
            "runQueue" => {
                s.paused = false;
                self.advance(id);
            }
            "restore" | "discard" if !s.pending && !s.draft.uncertain.is_empty() => {
                let msg = s.draft.uncertain.remove(0);
                if action == "restore" {
                    if !s.draft.text.is_empty() || !s.draft.attachments.is_empty() {
                        s.draft
                            .queue
                            .push(json!({"text":s.draft.text,"attachments":s.draft.attachments}));
                    }
                    s.draft.text = string(&msg, "text").into();
                    s.draft.attachments = paths(&msg);
                    s.revision += 1;
                }
                s.dirty = true;
                self.save(id);
            }
            "cwd" if !s.busy() => {
                let path = string(&e, "path");
                if std::path::Path::new(path).is_dir() {
                    s.draft.cwd = path.into();
                    s.dirty = true;
                    s.skills.clear();
                    self.store.remember(path);
                    self.save(id);
                    self.pending
                        .retain(|_, (pane, _, method)| *pane != id || *method != "config/read");
                    self.folder_options(id);
                }
            }
            "new" | "resume" => {
                let cwd = s.draft.cwd.clone();
                let thread = string(&e, "threadId");
                if thread != s.key {
                    self.open(id, thread, cwd);
                }
            }
            "branch" => self.branch(id, string(&e, "turnId")),
            "link" => {
                let url = string(&e, "url");
                if url.starts_with("https://") || url.starts_with("http://") {
                    self.changes.push_back((id, e));
                }
            }
            "open" => {
                let tid = string(&e, "threadId");
                if let Some(owner) = self.owner(tid) {
                    self.changes.push_back((owner, json!({"action":"jump"})));
                } else if !tid.is_empty() {
                    self.changes.push_back((id, e));
                }
            }
            "history" => self.list(false),
            "more" => self.list(true),
            "stop" => self.interrupt(id),
            "answer" | "reject" => {
                if let Some(i) = s.requests.iter().position(|q| q["id"] == e["id"]) {
                    s.requests.remove(i);
                    let reply = if action == "answer" {
                        json!({"id":e["id"],"result":e["result"].take()})
                    } else {
                        json!({"id":e["id"],"error":{"code":-32000,"message":"Declined by user"}})
                    };
                    self.server.send(reply);
                    self.all();
                }
            }
            "login" => self.request(usize::MAX, "account/login/start", json!({"type":"chatgpt"})),
            "retry" => {
                if self.sessions.values().any(Session::busy) {
                    self.fail(id, "Stop active turns before reconnecting.");
                    return;
                }
                self.server.stop();
                self.ready = false;
                self.pending.clear();
                self.error.clear();
                for s in self.sessions.values_mut() {
                    self.counter += 1;
                    s.token = self.counter;
                    s.delivery_version = 0;
                    s.requests.clear();
                    s.loaded = false;
                    s.resuming = false;
                    s.error.clear();
                    s.dirty = true;
                }
                self.server.start(&executable());
            }
            "transcriptResync" => {
                s.delivery_version = 0;
                s.dirty = true;
            }
            "dismiss" => {
                s.error.clear();
                self.error.clear();
                self.all();
            }
            _ => {}
        }
    }
    fn records(&self, active: bool) -> Vec<Value> {
        let mut rows = Vec::new();
        for (&id, s) in &self.sessions {
            if active && !s.busy() {
                continue;
            }
            rows.push(json!({"owner":id,"id":s.key,"name":if s.title.is_empty(){"New conversation"}else{&s.title},"preview":summary(&s.draft.text),"originator":"Roam","state":s.state(),"cwd":s.draft.cwd}));
        }
        if !active {
            for (key, draft) in self.store.drafts.iter().rev() {
                if self.owner(key).is_none()
                    && (key.starts_with("draft:")
                        || !draft.text.is_empty()
                        || !draft.attachments.is_empty()
                        || !draft.queue.is_empty()
                        || !draft.uncertain.is_empty())
                {
                    rows.push(json!({"id":key,"name":"Saved draft","preview":summary(&draft.text),"originator":"Roam","cwd":draft.cwd}));
                }
            }
            let mut ids: std::collections::BTreeSet<_> =
                rows.iter().map(|r| string(r, "id").to_owned()).collect();
            for t in &self.history {
                if ids.insert(string(t, "id").to_owned()) {
                    rows.push(t.clone());
                }
            }
        }
        rows
    }
    fn model(&self, id: usize) -> Value {
        let s = &self.sessions[&id];
        let o = s.options();
        let model = o["model"]
            .as_str()
            .filter(|v| !v.is_empty())
            .or_else(|| s.base["model"].as_str())
            .or_else(|| {
                self.models
                    .iter()
                    .find(|m| m["isDefault"] == true)
                    .map(|m| string(m, "model"))
            })
            .unwrap_or_default();
        let error = if self.error.is_empty() {
            &s.error
        } else {
            &self.error
        };
        let unresolved = !s.pending && !s.draft.uncertain.is_empty();
        json!({
            "key":s.token.to_string(),"threadId":s.thread,"title":s.title,"state":s.state(),"connected":self.ready,
            "signedOut":self.signed_out,"error":error,"ready":s.loaded||s.thread.is_empty(),
            "draft":s.draft.text,"attachments":s.draft.attachments,"draftRevision":s.revision,
            "queue":s.draft.queue,"paused":s.paused,"uncertain":unresolved,
            "disabled":!self.ready||self.signed_out||s.resuming||(!s.thread.is_empty()&&!s.loaded),
            "running":s.busy(),"cwd":s.draft.cwd,"recent":self.store.recent,
            "models":self.models,"model":model,"effort":o["effort"].as_str().or_else(||s.base["reasoningEffort"].as_str()).unwrap_or_default(),
            "harnessName":"Codex","permissionMenu":s.permission_menu(),"permission":s.permission_id(),"plan":o["plan"]==true,
            "fast":o["fast"].as_bool().unwrap_or(s.base["serviceTier"]=="fast"),
            "usageDetails":s.usage_details,
            "limitDetails":self.limit_details,"skills":s.skills,
            "submission":s.submission,"preview":s.preview.as_ref().map(|(_,msg)|msg),
            "requests":s.requests,
            "more":!self.cursor.is_empty(),"activity":self.records(true),"history":self.records(false)
        })
    }
}
impl crate::Engine {
    pub fn open_agent(&mut self, id: usize, source: usize, thread: &str) -> bool {
        if self.surfaces.contains_key(&id) {
            return false;
        }
        // SAFETY: the tile retains its AppKit child until close_pane.
        let Some(view) = std::ptr::NonNull::new(unsafe { roam_agent_create(id as i32) }) else {
            return false;
        };
        let cwd = self
            .agents
            .sessions
            .get(&source)
            .map(|s| s.draft.cwd.clone())
            .unwrap_or_else(|| self.terminal_value(source, 3));
        self.surfaces.insert(id, view);
        let hub = &mut self.agents;
        if !hub.started {
            hub.started = true;
            hub.store = Store::load();
            hub.server.start(&executable());
        }
        let cwd = if cwd.is_empty() {
            hub.store
                .recent
                .first()
                .cloned()
                .unwrap_or_else(|| std::env::var("HOME").unwrap_or_else(|_| "/".into()))
        } else {
            cwd
        };
        hub.open(id, thread, cwd);
        true
    }
    pub fn agent_command(&mut self, id: usize, code: i32) {
        // SAFETY: AppKit resolves the identifier against live views.
        unsafe { roam_agent_command(id as i32, code) }
    }
    pub fn agent_busy(&self, id: usize) -> bool {
        self.agents.sessions.get(&id).is_some_and(Session::busy)
    }
    pub fn agent_count(&self) -> usize {
        self.agents.sessions.values().filter(|s| s.busy()).count()
    }
    pub fn poll_agents(&mut self) -> Option<(usize, Value)> {
        let hub = &mut self.agents;
        if !hub.started {
            return None;
        }
        while let Some(e) = next() {
            hub.event(e);
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(3) {
            let Some(v) = hub.server.poll() else { break };
            hub.receive(v);
        }
        if hub
            .saved_at
            .is_some_and(|t| t.elapsed() > Duration::from_millis(350))
        {
            hub.flush();
        }
        let now = Instant::now();
        if hub.next_render.is_none_or(|deadline| now >= deadline) {
            // A concealed pane may become visible without any further server events.
            let ids: Vec<_> = hub
                .sessions
                .iter()
                .filter(|(_, s)| s.dirty || s.deferred)
                .map(|(&id, _)| id)
                .collect();
            for id in ids {
                let Some(view) = self.surfaces.get(&id) else {
                    continue;
                };
                // SAFETY: the registered surface is retained and queried on the main thread.
                let visible = unsafe { roam_agent_visible(view.as_ptr()) };
                let s = hub.sessions.get_mut(&id).unwrap();
                if !visible {
                    if !s.dirty && s.deferred {
                        continue;
                    }
                    s.reconcile_preview();
                    // Send control changes promptly even while transcript rendering is deferred.
                    let control = json!({"key":s.token.to_string(),"state":s.state(),"title":s.title,
                        "requests":s.requests,"error":s.error,"hubError":hub.error,"ready":hub.ready,
                        "loaded":s.loaded,"resuming":s.resuming,"thread":s.thread,
                        "signedOut":hub.signed_out,"paused":s.paused,"queue":s.draft.queue,
                        "running":s.busy(),"uncertain":!s.pending && !s.draft.uncertain.is_empty()});
                    let send = s.hidden_control != control;
                    s.hidden_control = control;
                    s.deferred = true;
                    s.dirty = false;
                    if send {
                        let mut model = hub.model(id);
                        model["deferTranscript"] = json!(true);
                        let data = serde_json::to_vec(&model).unwrap_or_default();
                        // SAFETY: AppKit copies the borrowed JSON synchronously.
                        unsafe { roam_agent_model(view.as_ptr(), data.as_ptr(), data.len()) };
                    }
                } else {
                    if !s.dirty && !s.deferred {
                        continue;
                    }
                    s.reconcile_preview();
                    let full =
                        s.delivery_version == 0 || s.deferred || s.turns.delivery_needs_full();
                    let base = s.delivery_version;
                    let version = base + 1;
                    let mut model = hub.model(id);
                    let s = &hub.sessions[&id];
                    model["transcriptVersion"] = json!(version);
                    if full {
                        model["turns"] = json!(s.turns.as_slice());
                    } else {
                        model["transcriptBase"] = json!(base);
                        model["turnChanges"] = Value::Array(s.turns.delivery_changes());
                    }
                    if let Ok(data) = serde_json::to_vec(&model) {
                        // SAFETY: the registered surface is retained and the bridge decodes synchronously.
                        unsafe { roam_agent_model(view.as_ptr(), data.as_ptr(), data.len()) };
                        let s = hub.sessions.get_mut(&id).unwrap();
                        s.delivery_version = version;
                        s.turns.delivered();
                        s.deferred = false;
                        s.hidden_control = Value::Null;
                        s.dirty = false;
                    }
                }
                let s = &hub.sessions[&id];
                let title = if s.title.is_empty() {
                    "Agent"
                } else {
                    &s.title
                };
                let state = (title.to_string(), s.state());
                if s.display != state {
                    hub.changes.push_back((
                        id,
                        json!({"action":"status","title":title,"state":s.state()}),
                    ));
                    hub.sessions.get_mut(&id).unwrap().display = state;
                }
            }
            hub.next_render = Some(now + render_interval(now.elapsed()));
        }
        hub.changes.pop_front()
    }
}

impl crate::Engine {
    pub fn agent_probe(&self, id: usize, code: i32) -> bool {
        unsafe extern "C" {
            fn roam_agent_probe(pane: i32, code: i32) -> bool;
        }
        // SAFETY: identifiers only. The native probe requires the isolated test environment.
        unsafe { roam_agent_probe(id as i32, code) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_interval_reserves_time_for_input_and_bounds_latency() {
        for (cost, interval) in [(0, 16), (4, 16), (8, 24), (12, 32), (100, 32)] {
            assert_eq!(
                render_interval(Duration::from_millis(cost)),
                Duration::from_millis(interval)
            );
        }
    }
}
