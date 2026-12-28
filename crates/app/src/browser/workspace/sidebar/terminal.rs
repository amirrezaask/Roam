//! Native callbacks carry a stable pane ID, independent of current focus.
use super::*;

impl Window {
    pub(in crate::browser::workspace) fn terminal_event(&mut self, code: i32, id: Id, tx: &mut Tx) {
        match code {
            110 => self.insert_pane(Pane::Terminal("Terminal".into()), false, tx),
            111..=117 if self.focused_kind() == PaneKind::Terminal => {
                self.engine.terminal_action(self.ws.id(), code, "")
            }
            118 => {
                self.prompt(Editor::New(None), "$ ");
                self.engine.prompt("Search live terminals");
            }
            127 => {
                if let Some(Pane::Terminal(title)) = self.ws.panes.get_mut(&id) {
                    let label = self.engine.terminal_value(id, 0);
                    if !label.is_empty() {
                        *title = label
                            .chars()
                            .filter(|c| !c.is_control())
                            .take(128)
                            .collect();
                        self.engine.label(id, title, &[]);
                    }
                }
            }
            128..=130
                if matches!(self.ws.panes.get(&id), Some(Pane::Terminal(_)))
                    || (code == 130 && self.engine.agent_busy(id)) =>
            {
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
                let Some(i) = self.ws.tabs.iter().position(|t| t.ids().any(|v| v == id)) else {
                    return;
                };
                let active = self.ws.tabs[self.ws.active].key;
                let focus = self.ws.id();
                self.ws.active = i;
                self.ws.tab_mut().focus(id);
                if code == 129 {
                    let link = self.engine.terminal_value(id, 1);
                    if Url::parse(&link).is_ok_and(|url| matches!(url.scheme(), "http" | "https")) {
                        self.split(false, &link, tx);
                    }
                    return;
                }
                if self.ws.tabs.len() == 1 && self.ws.tab().ids().count() == 1 {
                    if code == 128 {
                        self.create_tab("", None, String::new(), tx);
                        self.ws.active = i;
                    } else {
                        tx.quit();
                        return;
                    }
                }
                if !self.remove_focused(tx, true) {
                    return;
                }
                if let Some(index) = self.ws.index(active) {
                    self.ws.active = index;
                    if focus != id && self.ws.tab().ids().any(|v| v == focus) {
                        self.ws.tab_mut().focus(focus);
                    }
                }
                if focus == id {
                    self.select(tx);
                }
            }
            131 => {
                if let Some(i) = self.ws.index(id) {
                    self.close_tab_confirmed(i, tx);
                }
            }
            _ => {}
        }
    }
}
