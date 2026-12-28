//! One connection per workspace. A pane owns at most one loaded thread.
//! Responses are matched by request ID and conversation generation, never focus.
mod session;
mod ui;
use crate::{agent_server::Server, agent_turns::Turns};
use serde_json::{Value, json};
use session::{Draft, Session, Store};
use std::{
    collections::{BTreeMap, VecDeque},
    time::{Duration, Instant},
};

fn array(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn string<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn topic(text: &str) -> String {
    let first = text
        .split(['\n', '.', '?', '!'])
        .find(|s| !s.trim().is_empty())
        .unwrap_or(text);
    let mut words = first.split_whitespace();
    let mut title = words.by_ref().take(7).collect::<Vec<_>>().join(" ");
    if words.next().is_some() {
        title.push('…');
    }
    summary(&title)
}
fn summary(text: &str) -> String {
    text.split_whitespace()
        .take(40)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(78)
        .collect()
}

#[derive(Default)]
pub(crate) struct Hub {
    server: Server,
    sessions: BTreeMap<usize, Session>,
    store: Store,
    pending: BTreeMap<u64, (usize, u64, &'static str)>,
    counter: u64,
    abandoned: BTreeMap<u64, String>,
    ready: bool,
    started: bool,
    signed_out: bool,
    error: String,
    history: Vec<Value>,
    cursor: String,
    models: Vec<Value>,
    limits: String,
    limit_details: Value,
    changes: VecDeque<(usize, Value)>,
    saved_at: Option<Instant>,
    rendered: Option<Instant>,
}
impl Hub {
    pub(crate) fn has(&self, id: usize) -> bool {
        self.sessions.contains_key(&id)
    }
    fn request(&mut self, id: usize, method: &'static str, params: Value) {
        if !self.ready {
            return;
        }
        self.counter += 1;
        let key = self.sessions.get(&id).map(|s| s.token).unwrap_or_default();
        self.pending.insert(self.counter, (id, key, method));
        let mut message = json!({"id":self.counter,"method":method});
        message["params"] = params;
        self.server.send(message);
    }
    fn all(&mut self) {
        for s in self.sessions.values_mut() {
            s.dirty = true;
        }
    }
    fn owner(&self, key: &str) -> Option<usize> {
        self.sessions
            .iter()
            .find(|(_, s)| s.key == key || (!key.is_empty() && s.thread == key))
            .map(|(&id, _)| id)
    }
    fn save(&mut self, id: usize) {
        if let Some(s) = self.sessions.get(&id) {
            if s.thread.is_empty()
                && s.draft.text.is_empty()
                && s.draft.attachments.is_empty()
                && s.draft.queue.is_empty()
                && s.draft.uncertain.is_empty()
            {
                self.store.drafts.remove(&s.key);
            } else {
                self.store.drafts.insert(s.key.clone(), s.draft.clone());
            }
            self.saved_at.get_or_insert_with(Instant::now);
        }
    }
    fn flush(&mut self) {
        if self.saved_at.take().is_some() && self.store.save().is_err() {
            self.error = "Could not save Agent drafts on this Mac.".into();
            self.all();
        }
    }
    fn open(&mut self, id: usize, thread: &str, cwd: String) {
        if let Some(owner) = self.owner(thread) {
            self.changes.push_back((owner, json!({"action":"jump"})));
            return;
        }
        if self.sessions.get(&id).is_some_and(Session::busy) {
            self.fail(id, "Stop this turn or open another Agent pane first.");
            return;
        }
        self.save(id);
        self.counter += 1;
        let key = if thread.is_empty() {
            format!(
                "draft:{}:{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos(),
                self.counter
            )
        } else {
            thread.to_owned()
        };
        let mut draft = self
            .store
            .drafts
            .get(&key)
            .cloned()
            .unwrap_or_else(|| Draft {
                options: if thread.is_empty() {
                    self.store.defaults.clone()
                } else {
                    Value::Null
                },
                ..Draft::default()
            });
        let resume = !key.starts_with("draft:");
        if draft.cwd.is_empty() && !resume {
            draft.cwd = cwd;
        }
        self.sessions.insert(
            id,
            Session {
                token: self.counter,
                key,
                thread: if resume { thread.into() } else { String::new() },
                draft,
                dirty: true,
                paused: true,
                ..Session::default()
            },
        );
        if self.ready {
            self.connect_session(id);
        }
        self.all();
    }
    fn connect_session(&mut self, id: usize) {
        let Some(s) = self.sessions.get_mut(&id) else {
            return;
        };
        if !s.thread.is_empty() && !s.loaded && !s.resuming {
            s.resuming = true;
            let params = json!({"threadId":s.thread});
            self.request(id, "thread/resume", params);
        } else {
            self.folder_options(id);
        }
    }
    fn folder_options(&mut self, id: usize) {
        let cwd = &self.sessions[&id].draft.cwd;
        if cwd.is_empty() {
            return;
        }
        let params = json!({"cwds":[cwd]});
        if self.sessions[&id].thread.is_empty() {
            let config = json!({"cwd":cwd,"includeLayers":false,"excludeOrigins":true});
            self.request(id, "config/read", config);
        }
        self.request(id, "skills/list", params);
    }
    fn list(&mut self, more: bool) {
        if self.pending.values().any(|(_, _, m)| *m == "thread/list") {
            return;
        }
        let mut p = json!({"limit":50,"modelProviders":[],"sourceKinds":["cli","vscode","appServer","unknown","exec"]});
        if more && !self.cursor.is_empty() {
            p["cursor"] = json!(self.cursor)
        } else {
            self.cursor.clear();
        }
        self.request(usize::MAX, "thread/list", p);
    }
    fn fail(&mut self, id: usize, message: &str) {
        if let Some(s) = self.sessions.get_mut(&id) {
            s.error = message.into();
            s.dirty = true;
        }
    }
    fn branch(&mut self, id: usize, turn: &str) {
        let Some(s) = self.sessions.get(&id) else {
            return;
        };
        if !self.ready || !s.loaded || s.thread.is_empty() || turn.is_empty() {
            return;
        }
        // Codex forks through a completed turn, inclusively. Only allow a
        // turn containing an assistant message from this conversation.
        let valid = s.turns.as_slice().iter().any(|t| {
            t["id"] == turn
                && matches!(
                    t["status"].as_str(),
                    Some("completed" | "interrupted" | "failed")
                )
                && array(&t["items"])
                    .iter()
                    .any(|item| item["type"] == "agentMessage")
        });
        if !valid {
            self.fail(id, "Choose a finished assistant response to branch from.");
            return;
        }
        if self.pending.values().any(|(pane, token, method)| {
            *pane == id && *token == s.token && *method == "thread/fork"
        }) {
            return;
        }
        let params = json!({"threadId":s.thread,"lastTurnId":turn});
        self.request(id, "thread/fork", params);
    }
    fn send(&mut self, id: usize, msg: Value, steer: bool) {
        let Some(s) = self.sessions.get_mut(&id) else {
            return;
        };
        if !self.ready || self.signed_out || s.resuming || (!s.thread.is_empty() && !s.loaded) {
            return;
        }
        if string(&msg, "text").trim().is_empty() && array(&msg["attachments"]).is_empty() {
            return;
        }
        let queued = s.busy() && (!steer || s.active.is_empty() || s.pending || s.stopping);
        if queued {
            s.draft.queue.push(msg);
        } else {
            s.error.clear();
            s.paused = false;
            s.begin_submission(msg);
        }
        s.draft.text.clear();
        s.draft.attachments.clear();
        s.dirty = true;

        let start = s.thread.is_empty();
        self.save(id);
        if queued {
            return;
        }
        self.flush();
        if start {
            let s = &self.sessions[&id];
            let mut p = json!({"cwd":s.draft.cwd});
            if !string(s.options(), "model").is_empty() {
                p["model"] = s.options()["model"].clone();
            }
            self.request(id, "thread/start", p);
        } else {
            self.dispatch(id, steer)
        }
    }
    fn dispatch(&mut self, id: usize, steer: bool) {
        let s = &self.sessions[&id];
        if let Some(msg) = s.draft.uncertain.last() {
            // The queue or thread startup can outlive a file selected in the editor.
            if let Some(path) = paths(msg).iter().find(|p| {
                let path = std::path::Path::new(p);
                if path.is_dir() {
                    path.read_dir().is_err()
                } else {
                    !path.is_file() || std::fs::File::open(path).is_err()
                }
            }) {
                self.response(id, if steer {"turn/steer"} else {"turn/start"},
                    json!({"error":{"message":format!("Attachment unavailable: {path}. Reattach or remove it before sending.")}}));
                return;
            }
            let params = s.turn(msg, steer);
            // Codex carries overrides into subsequent turns. Keep restoring the
            // original policy even if a previous restore request failed.
            if !steer && s.permission_id() != "Default" {
                self.sessions.get_mut(&id).unwrap().policy_overridden = true;
            }
            self.request(id, if steer { "turn/steer" } else { "turn/start" }, params);
        }
    }
    fn advance(&mut self, id: usize) {
        let s = self.sessions.get_mut(&id).unwrap();
        if s.busy() || s.paused || s.draft.queue.is_empty() || !s.loaded {
            return;
        }
        let msg = s.draft.queue.remove(0);
        s.begin_submission(msg);
        self.save(id);
        self.flush();
        self.dispatch(id, false);
    }
    fn interrupt(&mut self, id: usize) {
        let Some(s) = self.sessions.get_mut(&id) else {
            return;
        };
        s.paused = true;
        s.stopping = true;
        s.dirty = true;
        if !s.active.is_empty() {
            let params = json!({"threadId":s.thread,"turnId":s.active});
            self.request(id, "turn/interrupt", params);
        }
    }
    pub(crate) fn close(&mut self, id: usize) {
        if !self.sessions.contains_key(&id) {
            return;
        }
        self.save(id);
        self.interrupt(id);
        // An in-flight start may have no turn ID until after the pane closes.
        let s = &self.sessions[&id];
        if s.active.is_empty() && s.pending {
            for (&request, &(_, token, method)) in &self.pending {
                if token == s.token && method == "turn/start" {
                    self.abandoned.insert(request, s.thread.clone());
                }
            }
        }
        self.sessions.remove(&id);
        self.all();
        self.flush();
    }
    pub(crate) fn shutdown(&mut self) {
        for id in self.sessions.keys().copied().collect::<Vec<_>>() {
            self.close(id);
        }
        self.server.stop();
    }
}

impl Hub {
    fn receive(&mut self, mut v: Value) {
        let Some(method) = v["method"].as_str().map(str::to_owned) else {
            if let Some(request) = v["id"].as_u64()
                && let Some(thread) = self.abandoned.remove(&request)
            {
                self.pending.remove(&request);
                if let Some(turn) = v["result"]["turn"]["id"].as_str() {
                    self.request(
                        usize::MAX,
                        "turn/interrupt",
                        json!({"threadId":thread,"turnId":turn}),
                    );
                }
                return;
            }
            if let Some((id, key, method)) = v["id"].as_u64().and_then(|n| self.pending.remove(&n))
                && (id == usize::MAX || self.sessions.get(&id).is_some_and(|s| s.token == key))
            {
                self.response(id, method, v);
            }
            return;
        };
        let p = &v["params"];
        match method.as_str() {
            "ply/ready" => {
                self.ready = true;
                self.error.clear();
                self.request(usize::MAX, "account/read", json!({}));
                self.request(usize::MAX, "model/list", json!({}));
                self.request(usize::MAX, "account/rateLimits/read", json!({}));
                self.list(false);
                for id in self.sessions.keys().copied().collect::<Vec<_>>() {
                    self.connect_session(id);
                }
                self.all();
                return;
            }
            "ply/error" => {
                self.ready = false;
                self.pending.clear();
                self.abandoned.clear();
                self.error = string(p, "message").into();
                for s in self.sessions.values_mut() {
                    s.active.clear();
                    s.loaded = false;
                    s.resuming = false;
                    s.stopping = false;
                    s.requests.clear();
                    s.recover();
                }
                return;
            }
            "account/updated" | "account/login/completed" => {
                self.request(usize::MAX, "account/read", json!({}));
                self.request(usize::MAX, "model/list", json!({}));
                return;
            }
            "account/rateLimits/updated" => {
                self.rates(&p["rateLimits"]);
                return;
            }
            _ => {}
        }
        let thread = string(p, "threadId");
        let target = self.owner(thread).or_else(|| {
            if thread.is_empty() {
                return None;
            }
            self.sessions
                .iter()
                .find(|(_, s)| {
                    s.turns.as_slice().iter().any(|t| {
                        array(&t["items"]).iter().any(|item| {
                            array(&item["receiverThreadIds"])
                                .iter()
                                .any(|x| x == thread)
                        })
                    })
                })
                .map(|(&id, _)| id)
        });
        if !v["id"].is_null() {
            if let Some(id) = target
                && matches!(
                    method.as_str(),
                    "item/commandExecution/requestApproval"
                        | "item/fileChange/requestApproval"
                        | "item/permissions/requestApproval"
                        | "item/tool/requestUserInput"
                        | "mcpServer/elicitation/request"
                )
            {
                let s = self.sessions.get_mut(&id).unwrap();
                if s.requests.iter().any(|q| q["id"] == v["id"]) {
                    return;
                }
                if method == "item/fileChange/requestApproval"
                    && let Some(item) = s
                        .turns
                        .as_slice()
                        .iter()
                        .rev()
                        .flat_map(|t| array(&t["items"]))
                        .find(|x| x["id"] == p["itemId"])
                {
                    v["params"]["changes"] = item["changes"].clone();
                }
                s.requests.push(v);
                self.all();
                self.notice(id, "Needs your input");
            } else {
                self.server.send(json!({"id":v["id"],"error":{"code":-32601,"message":"Unsupported or unavailable request"}}));
            }
            return;
        }
        let Some(id) = target else { return };
        let s = self.sessions.get_mut(&id).unwrap();
        if method == "serverRequest/resolved" {
            s.requests.retain(|q| q["id"] != p["requestId"]);
            self.all();
            return;
        }
        if s.thread != thread {
            return;
        }
        if s.turns.update(&method, p) {
            s.dirty = true;
        }
        match method.as_str() {
            "turn/started" => {
                let turn = string(&p["turn"], "id");
                if !turn.is_empty()
                    && !s
                        .turns
                        .as_slice()
                        .iter()
                        .any(|t| t["id"] == turn && t["status"] != "inProgress")
                {
                    s.active = turn.into();
                    self.all();
                }
            }
            "turn/completed" => {
                let turn = &p["turn"];
                if s.active != turn["id"] {
                    return;
                }
                s.active.clear();
                s.stopping = false;
                s.requests.retain(|q| q["params"]["turnId"] != turn["id"]);
                if turn["status"] != "completed" {
                    s.paused = true;
                    s.error = string(&turn["error"], "message").into();
                }
                self.all();
                self.advance(id);
                if !self.sessions[&id].busy() {
                    self.notice(id, "Turn finished");
                }
            }
            "thread/name/updated" => {
                s.title = summary(string(p, "threadName"));
                self.all();
            }
            "thread/tokenUsage/updated" => {
                let usage = &p["tokenUsage"];
                let tokens = usage["last"]["totalTokens"].as_u64().unwrap_or_default();
                s.usage_details = json!({
                    "tokens": usage["last"]["totalTokens"],
                    "contextWindow": usage["modelContextWindow"]
                });
                s.usage = match usage["modelContextWindow"].as_u64() {
                    Some(max) if max > 0 => {
                        format!("{}% context", tokens.saturating_mul(100) / max)
                    }
                    _ => format!("{tokens} tokens"),
                };
                s.dirty = true;
            }
            "error" if p["willRetry"] != true => {
                s.error = string(&p["error"], "message").into();
                s.dirty = true;
            }
            _ => {}
        }
    }
    fn rates(&mut self, v: &Value) {
        self.limit_details = json!({ "primary": v["primary"], "secondary": v["secondary"] });
        self.limits = ["primary", "secondary"]
            .iter()
            .filter_map(|&k| {
                let used = v[k]["usedPercent"].as_i64()?;
                let minutes = v[k]["windowDurationMins"].as_i64().unwrap_or_default();
                Some(format!("{}% left · {}h", 100 - used, minutes / 60))
            })
            .collect::<Vec<_>>()
            .join("   ");
        self.all();
    }
    fn response(&mut self, id: usize, method: &str, mut v: Value) {
        if method == "thread/fork" {
            if !v["error"].is_null() {
                self.fail(id, string(&v["error"], "message"));
                return;
            }
            let thread = string(&v["result"]["thread"], "id");
            if thread.is_empty() || self.sessions.get(&id).is_none_or(|s| s.thread == thread) {
                self.fail(id, "Codex returned an unexpected branch.");
                return;
            }
            // Opening a separate pane leaves the source session and its draft intact.
            self.changes
                .push_back((id, json!({"action":"open","threadId":thread})));
            return;
        }
        if !v["error"].is_null() {
            let message = string(&v["error"], "message");
            if let Some(s) = self.sessions.get_mut(&id) {
                if matches!(method, "skills/list" | "config/read") {
                    return;
                }
                s.error = message.into();
                s.resuming = false;
                s.stopping = false;
                if matches!(method, "thread/start" | "turn/start" | "turn/steer") {
                    s.recover();
                    if let Some(m) = s.draft.uncertain.pop() {
                        if s.draft.text.is_empty() && s.draft.attachments.is_empty() {
                            s.revision += 1;
                            s.draft.text = string(&m, "text").into();
                            s.draft.attachments = paths(&m);
                        } else {
                            s.draft.queue.insert(0, m);
                        }
                    }
                    self.save(id);
                }
            } else if method != "account/rateLimits/read" {
                self.error = format!("{method} · {message}");
            }
            self.all();
            return;
        }
        let r = &mut v["result"];
        match method {
            "account/read" => {
                self.signed_out = r["account"].is_null() && r["requiresOpenaiAuth"] == true;
            }
            "account/login/start" => {
                if string(r, "authUrl").starts_with("https://") {
                    ui::login(string(r, "authUrl"));
                }
            }
            "model/list" => self.models = array(&r["data"]).to_vec(),
            "thread/list" => {
                if self.cursor.is_empty() {
                    self.history.clear();
                }
                self.history.extend(array(&r["data"]).iter().map(|t|json!({"id":t["id"],"cwd":t["cwd"],"originator":t["originator"],"source":t["source"],"name":t["name"],"preview":summary(string(t,"preview")),"updatedAt":t["updatedAt"]})));
                self.cursor = string(r, "nextCursor").into();
            }
            "account/rateLimits/read" => self.rates(&r["rateLimits"]),
            "config/read" => {
                let s = self.sessions.get_mut(&id).unwrap();
                // Keep only the display defaults needed before thread/start.
                if s.thread.is_empty() {
                    s.base = json!({"model":r["config"]["model"],"reasoningEffort":r["config"]["model_reasoning_effort"],"sandboxMode":r["config"]["sandbox_mode"],"approvalPolicy":r["config"]["approval_policy"],"approvalsReviewer":r["config"]["approvals_reviewer"]});
                }
            }
            "skills/list" => {
                let s = self.sessions.get_mut(&id).unwrap();
                if let Some(row) = array(&r["data"]).iter().find(|x| x["cwd"] == s.draft.cwd) {
                    s.skills=array(&row["skills"]).iter().filter(|x|x["enabled"]!=false).map(|x|json!({"name":x["name"],"path":x["path"],"description":x["description"]})).collect();
                }
            }
            "thread/start" | "thread/resume" => {
                let t = r["thread"].take();
                let s = self.sessions.get_mut(&id).unwrap();
                s.resuming = false;
                let tid = string(&t, "id");
                if tid.is_empty() || (!s.thread.is_empty() && s.thread != tid) {
                    s.error = "Codex returned an unexpected conversation.".into();
                    s.recover();
                    return;
                }
                self.store.drafts.remove(&s.key);
                s.thread = tid.into();
                s.key = tid.into();
                s.loaded = true;
                s.title = t["name"]
                    .as_str()
                    .map(summary)
                    .unwrap_or_else(|| topic(string(&t, "preview")));
                if s.title.is_empty()
                    && let Some(m) = s.draft.uncertain.last()
                {
                    s.title = topic(string(m, "text"));
                }
                if s.draft.cwd.is_empty()
                    && let Some(cwd) = t["cwd"].as_str().or_else(|| r["cwd"].as_str())
                {
                    s.draft.cwd = cwd.into();
                }
                s.base = r.take();
                s.turns.load(array(&t["turns"]).to_vec());
                if let Some(last) = s.turns.as_slice().last()
                    && last["status"] == "inProgress"
                    && t["status"]["type"] == "active"
                {
                    s.active = string(last, "id").into();
                }
                self.store.remember(&s.draft.cwd);
                let send = method == "thread/start" && !s.stopping;
                if s.stopping {
                    s.pending = false;
                    s.stopping = false;
                }
                self.folder_options(id);
                self.save(id);
                self.flush();
                if send {
                    self.dispatch(id, false);
                }
            }
            "turn/start" | "turn/steer" => {
                let s = self.sessions.get_mut(&id).unwrap();
                s.pending = false;
                if method == "turn/start" {
                    let turn = &r["turn"];
                    if !s
                        .turns
                        .as_slice()
                        .iter()
                        .any(|t| t["id"] == turn["id"] && t["status"] != "inProgress")
                    {
                        s.active = string(turn, "id").into();
                        s.turns.update("turn/started", r);
                    }
                }
                s.draft.uncertain.pop();
                if s.stopping {
                    self.interrupt(id);
                }
                self.save(id);
                self.advance(id);
            }
            _ => {}
        }
        self.all();
    }
}
fn paths(v: &Value) -> Vec<String> {
    array(&v["attachments"])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_reply_cannot_bind_a_reused_pane() {
        let mut hub = Hub::default();
        hub.sessions.insert(
            1,
            Session {
                token: 2,
                ..Session::default()
            },
        );
        hub.pending.insert(3, (1, 1, "thread/start"));
        hub.receive(json!({"id":3,"result":{"thread":{"id":"old"}}}));
        assert!(hub.sessions[&1].thread.is_empty());
        assert!(hub.pending.is_empty());
    }

    #[test]
    fn branch_opens_a_new_thread_without_changing_the_source() {
        let mut hub = Hub {
            ready: true,
            ..Hub::default()
        };
        let mut session = Session {
            token: 1,
            thread: "source".into(),
            loaded: true,
            active: "later".into(),
            ..Session::default()
        };
        session.draft.text = "unsent".into();
        session.turns.load(vec![
            json!({"id":"first","status":"completed","items":[{"type":"agentMessage","id":"answer"}]}),
            json!({"id":"later","status":"inProgress","items":[]}),
        ]);
        hub.sessions.insert(1, session);
        hub.branch(1, "first");
        assert_eq!(hub.pending[&1], (1, 1, "thread/fork"));
        hub.branch(1, "first");
        assert_eq!(hub.pending.len(), 1);
        hub.receive(json!({"id":1,"result":{"thread":{"id":"fork"}}}));
        assert_eq!(
            hub.changes.pop_front(),
            Some((1, json!({"action":"open","threadId":"fork"})))
        );
        let source = &hub.sessions[&1];
        assert_eq!(source.thread, "source");
        assert_eq!(source.active, "later");
        assert_eq!(source.draft.text, "unsent");
        assert_eq!(source.turns.as_slice().len(), 2);
    }

    #[test]
    fn branch_rejects_unfinished_turns_and_preserves_state_on_error() {
        let mut hub = Hub {
            ready: true,
            ..Hub::default()
        };
        let mut session = Session {
            token: 1,
            thread: "source".into(),
            loaded: true,
            active: "running".into(),
            stopping: true,
            ..Session::default()
        };
        session.turns.load(vec![
            json!({"id":"first","status":"completed","items":[{"type":"agentMessage","id":"answer"}]}),
            json!({"id":"running","status":"inProgress","items":[{"type":"agentMessage","id":"partial"}]}),
        ]);
        hub.sessions.insert(1, session);
        hub.branch(1, "running");
        assert!(hub.pending.is_empty());
        hub.branch(1, "first");
        hub.receive(json!({"id":1,"error":{"message":"Fork failed"}}));
        let source = &hub.sessions[&1];
        assert_eq!(source.active, "running");
        assert!(source.stopping);
        assert_eq!(source.error, "Fork failed");
        assert!(hub.changes.is_empty());
    }

    #[test]
    fn disconnect_keeps_unacknowledged_send_separate_from_queue() {
        let mut hub = Hub::default();
        let mut session = Session {
            token: 1,
            pending: true,
            ..Session::default()
        };
        session.draft.uncertain.push(json!({"text":"first"}));
        hub.sessions.insert(1, session);
        hub.ready = true;
        hub.send(1, json!({"text":"later"}), false);
        hub.receive(json!({"method":"ply/error","params":{"message":"offline"}}));
        let s = &hub.sessions[&1];
        assert!(!s.busy() && s.paused);
        assert_eq!(s.draft.queue, [json!({"text":"later"})]);
        assert_eq!(s.draft.uncertain, [json!({"text":"first"})]);
    }

    #[test]
    fn pending_prompt_survives_ack_until_echo_and_clears_on_recovery() {
        let mut s = Session::default();
        s.begin_submission(json!({"text":"first"}));
        s.pending = false;
        s.active = "turn".into();
        s.reconcile_preview();
        assert!(s.preview.is_some());
        s.turns.load(vec![
            json!({"id":"turn","items":[{"type":"userMessage","id":"p"}]}),
        ]);
        s.reconcile_preview();
        assert!(s.preview.is_none());
        s.begin_submission(json!({"text":"second"}));
        s.recover();
        assert!(s.preview.is_none());
        assert_eq!(s.submission, 2);
    }

    #[test]
    fn permission_modes_restore_all_inherited_fields() {
        let mut s = Session {
            base: json!({"sandbox":{"type":"readOnly"},"approvalPolicy":"untrusted","approvalsReviewer":"user"}),
            ..Session::default()
        };
        for (id, sandbox, policy, reviewer) in [
            ("full", "dangerFullAccess", "never", "user"),
            ("auto", "workspaceWrite", "on-request", "auto_review"),
            ("ask", "workspaceWrite", "on-request", "user"),
            ("Read Only", "readOnly", "never", "user"),
            ("Default", "readOnly", "untrusted", "user"),
        ] {
            s.draft.options = json!({"permission":id});
            let p = s.turn(&json!({"text":"test"}), false);
            assert_eq!(p["sandboxPolicy"]["type"], sandbox);
            assert_eq!(p["approvalPolicy"], policy);
            assert_eq!(p["approvalsReviewer"], reviewer);
            s.policy_overridden = true;
        }
    }

    #[test]
    fn turn_inherits_codex_policy_until_explicit_override() {
        let mut s = Session {
            base: json!({"sandbox":{"type":"readOnly"}}),
            ..Session::default()
        };
        let msg = json!({"text":"review"});
        assert!(s.turn(&msg, false).get("sandboxPolicy").is_none());
        s.draft.options = json!({"permission":"Workspace Write"});
        assert_eq!(
            s.turn(&msg, false)["sandboxPolicy"]["type"],
            "workspaceWrite"
        );
        assert!(s.turn(&msg, true).get("sandboxPolicy").is_none());
    }
}
