//! Runtime state belongs to a stable pane ID, independent of its layout slot.
use super::*;

pub(super) enum Pane {
    Browser(Box<Navigation>),
    Inspector { source: Id },
    Terminal(String),
    Agent { title: String, state: String },
    Metal,
}

impl Pane {
    pub(super) fn browser(nav: Navigation) -> Self {
        Self::Browser(Box::new(nav))
    }
    pub(super) fn kind(&self) -> PaneKind {
        match self {
            Self::Browser(_) => PaneKind::Browser,
            Self::Inspector { .. } => PaneKind::Inspector,
            Self::Agent { .. } => PaneKind::Agent,
            Self::Terminal(_) => PaneKind::Terminal,
            Self::Metal => PaneKind::Metal,
        }
    }
    pub(super) fn navigation(&self) -> Option<&Navigation> {
        match self {
            Self::Browser(nav) => Some(nav),
            _ => None,
        }
    }
    pub(super) fn label(&self) -> &str {
        match self {
            Self::Browser(_) => "New pane",
            Self::Inspector { .. } => "Developer Tools",
            Self::Agent { title, .. } => title,
            Self::Terminal(label) => label,
            Self::Metal => "Metal Test",
        }
    }
}

impl Workspace {
    pub(super) fn inspector_for(&self, target: Id) -> Option<Id> {
        self.panes.iter().find_map(|(&id, pane)| {
            matches!(pane, Pane::Inspector {source} if *source==target).then_some(id)
        })
    }
}

impl Window {
    pub(super) fn create_pane(&mut self, pane: Pane) -> Option<Id> {
        let id = self.ws.next;
        match &pane {
            Pane::Browser(_) => self.engine.open_web_page(id),
            Pane::Inspector { source } => {
                if !self.engine.inspect(*source, id) {
                    return None;
                }
            }
            Pane::Terminal(_) => {
                if !self.engine.open_terminal(id, self.ws.id()) {
                    eprintln!("Could not create Ghostty surface");
                    return None;
                }
            }
            Pane::Agent { .. } => {
                if !self.engine.open_agent(id, self.ws.id(), "") {
                    return None;
                }
            }
            Pane::Metal => {
                if !self.ws.test_panes || !self.engine.open_test_surface(id) {
                    return None;
                }
            }
        }
        self.ws.next += 1;
        self.engine.label(id, pane.label(), &[]);
        self.ws.panes.insert(id, pane);
        Some(id)
    }
    pub(super) fn insert_pane(&mut self, pane: Pane, down: bool, tx: &mut Tx) {
        if let Some(id) = self.create_pane(pane) {
            self.ws
                .tab_mut()
                .insert(id, if down { Down } else { Right });
            self.select(tx);
        }
    }
}

impl Window {
    pub(super) fn request_quit(&mut self, tx: &mut Tx) {
        if self.ws.confirming_quit {
            return;
        }
        if self.engine.needs_quit_confirmation() {
            self.ws.confirming_quit = true;
            self.engine.confirm_quit();
        } else {
            tx.quit();
        }
    }
    pub(super) fn request_split(&mut self, down: bool, choose: bool, tx: &mut Tx) {
        let default = self.ws.prefs.look.split.as_str();
        if choose || default == "Ask" {
            if self.ws.pending_split.is_none() {
                self.ws.pending_split = Some((self.ws.id(), down));
                let area = self.ws.area.get();
                let r = self
                    .ws
                    .tab()
                    .layout(area, self.ws.gap)
                    .into_iter()
                    .find(|(id, _)| *id == self.ws.id())
                    .map_or(area, |(_, r)| r);
                self.engine.pick_pane(
                    self.ws.test_panes,
                    down,
                    r.x + r.w / 2.,
                    r.y + (r.h / 4.).min(60.),
                );
            }
        } else if default == "Agent"
            || (default == "Same type" && self.focused_kind() == PaneKind::Agent)
        {
            self.agent_split(down, "", tx);
        } else if default == "Terminal"
            || (default == "Same type" && self.focused_kind() == PaneKind::Terminal)
        {
            self.insert_pane(Pane::Terminal("Terminal".into()), down, tx);
        } else if default == "Same type" && self.focused_kind() == PaneKind::Metal {
            self.insert_pane(Pane::Metal, down, tx);
        } else {
            self.split(down, "", tx);
        }
    }
    pub(super) fn finish_split(&mut self, code: i32, tx: &mut Tx) {
        let Some((source, down)) = self.ws.pending_split.take() else {
            return;
        };
        if source != self.ws.id() {
            return;
        }
        match code {
            70 => self.split(down, "", tx),
            72 => self.insert_pane(Pane::Terminal("Terminal".into()), down, tx),
            138 => self.agent_split(down, "", tx),
            71 => self.insert_pane(Pane::Metal, down, tx),
            _ => {}
        }
    }
}

impl Window {
    pub(super) fn agent_split(&mut self, down: bool, thread: &str, tx: &mut Tx) {
        let pane = Pane::Agent {
            title: "Agent".into(),
            state: String::new(),
        };
        if thread.is_empty() {
            self.insert_pane(pane, down, tx);
            return;
        }
        let id = self.ws.next;
        if !self.engine.open_agent(id, self.ws.id(), thread) {
            return;
        }
        self.ws.next += 1;
        self.ws.panes.insert(id, pane);
        self.ws
            .tab_mut()
            .insert(id, if down { Down } else { Right });
        self.select(tx);
    }
    pub(in crate::browser) fn update_agents(&mut self, tx: &mut Tx) -> bool {
        let Some((id, e)) = self.engine.poll_agents() else {
            return false;
        };
        if let Some(Pane::Agent { title, state }) = self.ws.panes.get_mut(&id) {
            match e["action"].as_str() {
                Some("status") => {
                    *title = e["title"].as_str().unwrap_or("Agent").into();
                    *state = e["state"].as_str().unwrap_or_default().into();
                    self.engine.label(id, title, &[]);
                }
                Some("jump" | "open" | "link") => {
                    if self.ws.floating.contains(&id) {
                        self.input(
                            Input {
                                code: 90,
                                x: id as f32,
                                y: 0.,
                            },
                            tx,
                        );
                    }
                    if let Some(i) = self.ws.tabs.iter().position(|t| t.ids().any(|v| v == id)) {
                        self.ws.tabs[i].focus(id);
                        self.activate(i, tx);
                        if e["action"] == "link"
                            && let Some(url) = e["url"].as_str()
                        {
                            self.split(false, url, tx);
                        } else if e["action"] == "open"
                            && let Some(thread) = e["threadId"].as_str()
                        {
                            self.agent_split(false, thread, tx);
                        }
                    }
                }
                _ => return false,
            }
            return true;
        }
        false
    }
}
