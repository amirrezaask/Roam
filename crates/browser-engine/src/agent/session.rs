use super::*;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;

#[derive(Default, Serialize, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Draft {
    pub text: String,
    pub attachments: Vec<String>,
    pub queue: Vec<Value>,
    pub cwd: String,
    pub options: Value,
    pub uncertain: Vec<Value>,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Store {
    pub drafts: BTreeMap<String, Draft>,
    pub recent: Vec<String>,
    pub defaults: Value,
}
impl Store {
    pub fn load() -> Self {
        crate::data_dir()
            .and_then(|d| std::fs::read(d.join("agent-drafts.json")).ok())
            .and_then(|v| serde_json::from_slice(&v).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) -> std::io::Result<()> {
        let Some(dir) = crate::data_dir() else {
            return Ok(());
        };
        std::fs::create_dir_all(&dir)?;
        let tmp = dir.join(format!("agent-drafts.{}.tmp", std::process::id()));
        let mut file = std::fs::File::options()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        serde_json::to_writer(&mut file, self)?;
        file.flush()?;
        std::fs::rename(tmp, dir.join("agent-drafts.json"))
    }
    pub fn remember(&mut self, cwd: &str) {
        if cwd.is_empty() {
            return;
        }
        self.recent.retain(|p| p != cwd);
        self.recent.insert(0, cwd.into());
        self.recent.truncate(12);
    }
}

#[derive(Default)]
pub(super) struct Session {
    pub key: String,
    pub token: u64,
    pub policy_overridden: bool,
    pub revision: u64,
    pub display: (String, &'static str),
    pub thread: String,
    pub title: String,
    pub draft: Draft,
    pub turns: Turns,
    pub active: String,
    pub pending: bool,
    pub resuming: bool,
    pub stopping: bool,
    pub paused: bool,
    pub loaded: bool,
    pub skills: Vec<Value>,
    pub requests: Vec<Value>,
    pub usage: String,
    pub error: String,
    pub dirty: bool,
    pub base: Value,
}
impl Session {
    pub fn busy(&self) -> bool {
        self.pending || !self.active.is_empty() || !self.requests.is_empty()
    }
    pub fn state(&self) -> &'static str {
        if !self.requests.is_empty() {
            "Needs input"
        } else if self.stopping {
            "Stopping"
        } else if self.resuming {
            "Opening"
        } else if self.busy() {
            "Working"
        } else if !self.error.is_empty() {
            "Attention"
        } else {
            "Ready"
        }
    }
    pub fn recover(&mut self) {
        // Never put an unacknowledged turn into the dispatch queue.
        self.pending = false;
        self.paused = true;
        self.dirty = true;
    }
    pub fn options(&self) -> &Value {
        &self.draft.options
    }
    // The native selector consumes presentation data and returns an opaque ID.
    // Only the harness adapter translates IDs into server policy fields.
    pub fn permission_menu(&self) -> Value {
        let inherited_full = self.base["sandbox"]["type"] == "dangerFullAccess"
            || self.base["sandboxMode"] == "danger-full-access";
        json!({
            "title":"How should Codex actions be approved?",
            "help":"https://developers.openai.com/codex/agent-approvals-security/",
            "choices":[
                {"id":"ask","title":"Ask for approval","detail":"Ask before accessing the network or writing outside the workspace"},
                {"id":"auto","title":"Approve for me","detail":"Codex reviews approval requests and may deny risky actions"},
                {"id":"full","title":"Full access","detail":"Unrestricted network and file access without approval","warning":true},
                {"id":"Read Only","title":"Read only","detail":"No file changes or network access","separate":true},
                {"id":"Default","title":if inherited_full {"Default · Full access"} else {"Default"},"detail":"Use the original Codex permissions for this conversation","warning":inherited_full}
            ]
        })
    }

    pub fn permission_id(&self) -> &str {
        match string(self.options(), "permission") {
            "Workspace Write" => "ask",
            id @ ("ask" | "auto" | "full" | "Read Only") => id,
            _ => "Default",
        }
    }

    pub fn turn(&self, msg: &Value, steer: bool) -> Value {
        let mut input = vec![];
        let text = string(msg, "text");
        let mut body = text.to_owned();
        for path in array(&msg["attachments"]).iter().filter_map(Value::as_str) {
            let ext = std::path::Path::new(path)
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp") {
                input.push(json!({"type":"localImage","path":path}));
            } else {
                body.push_str("\nReferenced path: ");
                body.push_str(&serde_json::to_string(path).unwrap_or_default());
            }
        }
        input.insert(0, json!({"type":"text","text":body,"text_elements":[]}));
        for skill in &self.skills {
            let name = string(skill, "name");
            if !name.is_empty()
                && text
                    .split_whitespace()
                    .any(|w| w.strip_prefix('$') == Some(name))
            {
                input.push(json!({"type":"skill","name":name,"path":skill["path"]}));
            }
        }
        let mut p = json!({"threadId":self.thread,"input":input});
        if steer {
            p["expectedTurnId"] = json!(self.active);
            return p;
        }
        let o = self.options();
        for key in ["model", "effort"] {
            if !string(o, key).is_empty() {
                p[key] = o[key].clone();
            }
        }
        if o["fast"] == true {
            p["serviceTier"] = json!("fast");
        } else if o["fast"] == false {
            p["serviceTier"] = Value::Null;
        }
        if o["plan"].is_boolean() {
            let model = if string(o, "model").is_empty() {
                &self.base["model"]
            } else {
                &o["model"]
            };
            if !model.as_str().unwrap_or_default().is_empty() {
                p["collaborationMode"] = json!({"mode":if o["plan"]==true{"plan"}else{"default"},
                    "settings":{"model":model,"reasoning_effort":p["effort"],"developer_instructions":null}});
            }
        }
        if !self.draft.cwd.is_empty() {
            p["cwd"] = json!(self.draft.cwd);
        }
        let mode = self.permission_id();
        if mode == "Default" {
            if self.policy_overridden {
                for (field, source, default) in [
                    (
                        "sandboxPolicy",
                        "sandbox",
                        json!({"type":"readOnly","networkAccess":false}),
                    ),
                    ("approvalPolicy", "approvalPolicy", json!("on-request")),
                    ("approvalsReviewer", "approvalsReviewer", json!("user")),
                ] {
                    p[field] = self
                        .base
                        .get(source)
                        .filter(|v| !v.is_null())
                        .cloned()
                        .unwrap_or(default);
                }
            }
        } else {
            p["approvalsReviewer"] = json!(if mode == "auto" {
                "auto_review"
            } else {
                "user"
            });
            p["approvalPolicy"] = json!(if matches!(mode, "full" | "Read Only") {
                "never"
            } else {
                "on-request"
            });
            p["sandboxPolicy"] = match mode {
                "full" => json!({"type":"dangerFullAccess"}),
                "Read Only" => json!({"type":"readOnly","networkAccess":false}),
                _ => {
                    json!({"type":"workspaceWrite","writableRoots":[self.draft.cwd],"networkAccess":false,"excludeTmpdirEnvVar":true,"excludeSlashTmp":true})
                }
            };
        }
        p
    }
}
