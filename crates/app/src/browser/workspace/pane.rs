//! Runtime state belongs to a stable pane ID, independent of its layout slot.
use super::*;

pub(super) enum Pane {
    Browser(Box<Navigation>),
    Inspector { source: Id },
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
            Self::Metal => PaneKind::Metal,
        }
    }
    pub(super) fn navigation(&self) -> Option<&Navigation> {
        match self {
            Self::Browser(nav) => Some(nav),
            _ => None,
        }
    }
    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Browser(_) => "New pane",
            Self::Inspector { .. } => "Developer Tools",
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
        if choose || (default == "Ask" && self.ws.test_panes) {
            if self.ws.pending_split.is_none() {
                self.ws.pending_split = Some((self.ws.id(), down));
                self.engine.pick_pane(self.ws.test_panes);
            }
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
            71 => self.insert_pane(Pane::Metal, down, tx),
            _ => {}
        }
    }
}
