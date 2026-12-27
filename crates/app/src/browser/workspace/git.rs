use super::*;
use serde::Serialize;
use std::{
    path::Path,
    sync::mpsc::{self, Receiver, Sender},
};
use sync::{Outcome, Repo, Snapshot};

#[derive(Default, Serialize)]
struct Panel {
    remote: String,
    auto: bool,
    history: Vec<String>,
    status: String,
    conflict: bool,
    busy: bool,
}
struct Job {
    action: String,
    data: Snapshot,
}
struct Reply {
    panel: Panel,
    incoming: Option<(Snapshot, String)>,
}
pub(super) struct Client {
    panel: Panel,
    worker: Option<(Sender<Job>, Receiver<Reply>)>,
    revision: ((u64, u64), u64),
    start: bool,
    queue: std::collections::VecDeque<Job>,
    busy: bool,
    available: bool,
}
impl Client {
    pub(super) fn new() -> Self {
        let root = browser_engine::data_dir();
        let start = root.as_ref().is_some_and(|p| p.join("git.json").is_file());
        Self {
            start,
            available: root.is_some(),
            worker: None,
            revision: ((0, 0), 0),
            panel: Panel::default(),
            busy: false,
            queue: Default::default(),
        }
    }
    fn render(&self, engine: &Engine, open: bool) {
        engine.git_panel(&serde_json::to_string(&self.panel).unwrap(), open);
    }
    pub(super) fn show(&self, engine: &Engine) {
        if self.available {
            self.render(engine, true)
        } else {
            engine.address_error("Git Sync is unavailable in private windows")
        }
    }
    fn send(&mut self, engine: &Engine) {
        if self.busy || self.queue.is_empty() {
            return;
        }
        let Some(root) = browser_engine::data_dir() else {
            return;
        };
        let (send, _) = self.worker.get_or_insert_with(|| {
            let (send, jobs) = mpsc::channel();
            let (replies, recv) = mpsc::channel();
            std::thread::spawn(move || worker(&root, &jobs, &replies));
            (send, recv)
        });
        let job = self.queue.pop_front().unwrap();
        self.busy = send.send(job).is_ok();
        self.panel.busy = self.busy;
        self.panel.status = if self.busy {
            "Working…"
        } else {
            "Git worker stopped. Restart Ply."
        }
        .into();
        self.render(engine, false);
    }
}
fn run(root: &std::path::Path, repo: &mut Option<Repo>, job: &Job) -> Result<Outcome, String> {
    let action = job.action.as_str();
    if let Some(remote) = action.strip_prefix("connect ") {
        *repo = Some(Repo::connect(root, remote.trim().into())?);
    }
    let r = repo.as_mut().ok_or("Cannot open local Git history")?;
    if action == "disconnect" {
        r.disconnect()?;
        *repo = None;
        return Ok(Outcome::Status("Disconnected · local versions retained"));
    }
    if let Some(tip) = action.strip_prefix("accept ") {
        r.accept(&job.data, tip)?;
    } else {
        let changed = r.record(&job.data)?;
        if !changed && action == "edit" {
            return Ok(Outcome::Status("No portable changes"));
        }
        match action {
            "toggle" => r.toggle()?,
            "keep" => r.keep(&job.data)?,
            "remote" => return r.theirs(),
            "push" => return r.sync(true),
            "pull" | "start" => return r.sync(r.auto()),
            _ if action.starts_with("connect ") => return r.sync(false),
            _ if action.starts_with("restore ") => {
                return r.restore(&action[8..]);
            }
            _ => {}
        }
    }
    if r.auto() {
        r.sync(true)
    } else {
        Ok(Outcome::Status("Saved locally"))
    }
}
fn worker(root: &Path, jobs: &Receiver<Job>, replies: &Sender<Reply>) {
    let mut repo = Repo::open(root).ok();
    let mut conflict = false;
    for job in jobs {
        let mut panel = Panel::default();
        let mut incoming = None;
        match run(root, &mut repo, &job) {
            Ok(Outcome::Status(status)) => {
                panel.status = status.into();
                if job.action != "edit" && job.action != "toggle" {
                    conflict = false;
                }
            }
            Ok(Outcome::Conflict) => {
                conflict = true;
            }
            Ok(Outcome::Incoming(data, tip)) => {
                incoming = Some((data, tip));
            }
            Err(error) => panel.status = error,
        }
        if let Some(r) = &repo {
            panel.remote = r.remote().into();
            panel.auto = r.auto();
            panel.history = r.history();
        }
        panel.conflict = conflict;
        if conflict && panel.status.is_empty() {
            panel.status = "Both copies changed. Choose which settings to keep.".into();
        }
        if replies.send(Reply { panel, incoming }).is_err() {
            break;
        }
    }
}
impl Workspace {
    fn git_snapshot(&self) -> Result<Snapshot, String> {
        let [look, keys] = self.prefs.portable()?;
        Ok([
            look,
            keys,
            portable::export(self)?,
            privacy::guard().export_filters()?,
        ])
    }
    fn install(&mut self, data: &Snapshot) -> Result<(), String> {
        portable::validate(&data[2])?;
        privacy::Guard::validate_filters(&data[3])?;
        self.prefs.install(data)?;
        privacy::guard().import_filters(&data[3])?;
        portable::import(self, &data[2])
    }
    fn receive(&mut self, data: &Snapshot, tip: &str) -> Result<Job, String> {
        if !self.git.queue.is_empty() || self.prefs.pending_edit() {
            return Err("Edited during sync. Sync again to review changes.".into());
        }
        let old = self.git_snapshot()?;
        if let Err(e) = self.install(data) {
            if self.install(&old).is_err() {
                return Err("Import interrupted. Restore the previous version.".into());
            }
            return Err(e);
        }
        Ok(Job {
            action: format!("accept {tip}"),
            data: self.git_snapshot()?,
        })
    }
    pub(super) fn poll_git(&mut self, engine: &Engine, changed: bool) {
        if !self.git.available {
            return;
        }
        let request = engine.git_request();
        let active = self.git.start || self.git.busy || !self.git.panel.remote.is_empty();
        if !active && request.is_none() {
            return;
        }
        let rev = (self.portable_revision(), privacy::guard().filter_revision());
        let action = if std::mem::take(&mut self.git.start) {
            Some("start".into())
        } else if request.is_some() {
            request
        } else if changed || rev != self.git.revision {
            Some("edit".into())
        } else {
            None
        };
        self.git.revision = rev;
        if let Some(action) = action {
            match self.git_snapshot() {
                Ok(data) => self.git.queue.push_back(Job { action, data }),
                Err(e) => {
                    self.git.panel.status = e;
                    self.git.render(engine, false)
                }
            }
        }
        if let Some(reply) = self
            .git
            .worker
            .as_ref()
            .and_then(|(_, rx)| rx.try_recv().ok())
        {
            self.git.busy = false;
            self.git.panel = reply.panel;
            if let Some((data, tip)) = reply.incoming {
                match self.receive(&data, &tip) {
                    Ok(job) => self.git.queue.push_front(job),
                    Err(e) => self.git.panel.status = e,
                }
                self.git.revision = (self.portable_revision(), privacy::guard().filter_revision());
            }
            self.git.render(engine, self.git.panel.conflict);
        }
        self.git.send(engine);
    }
}
