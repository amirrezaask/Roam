use super::*;
impl Window {
    pub(in crate::browser) fn sidebar_geometry(&self, window_width: f32) -> (f32, bool) {
        (self.ws.sidebar_width(window_width), self.ws.side.right())
    }

    pub(in crate::browser) fn sidebar_resized(&mut self, width: f32, window_width: f32) {
        if width <= 0. || !width.is_finite() || !window_width.is_finite() {
            return;
        }
        let width = Sidebar::bounded_width(window_width, width);
        if self.ws.side.library.width != Some(width) {
            self.ws.side.library.width = Some(width);
            self.ws.persist();
        }
    }

    pub(in crate::browser) fn sidebar_reset_width(&mut self) {
        if self.ws.side.library.width.take().is_some() {
            self.ws.persist();
        }
    }

    fn preview_tab(&mut self, forward: bool, tx: &mut Tx) {
        let mode = self.ws.side.library.switching;
        if mode == Switching::Immediate {
            self.activate(self.ws.switch(forward), tx);
            return;
        }
        let mut order = self.ws.order();
        if mode == Switching::Recent {
            order.sort_by_key(|&i| {
                self.ws
                    .side
                    .recent
                    .iter()
                    .position(|k| *k == self.ws.tabs[i].key)
                    .unwrap_or(usize::MAX)
            });
        }
        let current = self.ws.displayed().key;
        let index = order
            .iter()
            .position(|&i| self.ws.tabs[i].key == current)
            .unwrap();
        let next = order[(index + if forward { 1 } else { order.len() - 1 }) % order.len()];
        let visible = self
            .ws
            .side
            .preview
            .map_or(self.ws.side.visible, |(_, v)| v);
        self.ws.side.preview = Some((self.ws.tabs[next].key, visible));
        self.ws.side.visible = true;
        self.ws.reveal();
    }
    pub(in crate::browser::workspace) fn side_input(
        &mut self,
        code: i32,
        x: f32,
        y: f32,
        tx: &mut Tx,
    ) -> Option<bool> {
        if code == 149 {
            let (src, dst) = (x as Id, y as Id);
            if src != dst && self.ws.index(src).is_some() && self.ws.index(dst).is_some() {
                self.ws.reorder(Row::Tab(src), Row::Tab(dst));
                self.ws.persist();
            }
            return Some(true);
        }
        if matches!(code, 93 | 94) {
            if self.ws.tabs.len() == 1 {
                return Some(false);
            }
            self.preview_tab(code == 93, tx);
            return Some(true);
        }
        if (code < 80 || matches!(code, 81 | 82 | 95))
            && let Some((key, was_visible)) = self.ws.side.preview.take()
        {
            self.ws.side.visible = was_visible;
            if code == 95
                && let Some(i) = self.ws.index(key)
            {
                self.activate(i, tx);
                return Some(true);
            }
        }
        if matches!(code, 99 | 109) {
            if code == 109 {
                self.show_menu(Row::Topic(x as Id));
            } else {
                self.ws.side.topics.toggle(x as Id);
            }
            return Some(true);
        }
        if matches!(code, 96..=98) {
            self.tab_action(code, x as Id, tx);
            return Some(true);
        }
        if code == 95 {
            return Some(false);
        }
        if (100..=108).contains(&code) {
            let order = self.ws.order();
            if let Some(&i) = order.get(if code == 108 {
                order.len() - 1
            } else {
                (code - 100) as usize
            }) {
                self.activate(i, tx);
            }
            return Some(true);
        }
        if code == 92 {
            if let Some(value) = self.engine.address_text() {
                self.results(&value);
            }
            return Some(false);
        }
        if code >= 1000 || matches!(code, 33..=38) {
            self.sidebar_command(code, tx);
            return Some(true);
        }
        if code == 85 || code == 86 {
            if !self.ws.vertical_tabs()
                || !self.ws.side.hover()
                || self.editing
                || self.ws.side.preview.is_some()
            {
                return Some(false);
            }
            if code == 85 {
                self.ws.side.visible = true;
                self.ws.side.hide_at = None;
            } else {
                self.ws.side.hide_at = Some(Instant::now() + Duration::from_millis(280));
            }
            return Some(true);
        }
        if code == 31 || matches!(code,1..=79|100..=108) {
            self.ws.side.delta = None;
            self.ws.side.drag = None;
            self.ws.side.target = None;
        }
        if !matches!(code, 81..=84 | 88) {
            return None;
        }
        let hit = self.ws.hit_row(x, y);
        if matches!(code, 83 | 84) && matches!(self.ws.drag, Some(Drag::Header(..))) {
            self.ws.side.target = if code == 83 { hit } else { None };
        }
        if matches!(code, 83 | 84) {
            let (src, sy) = self.ws.side.drag?;
            if code == 83 {
                return Some(self.ws.side.track_row(y - sy, hit));
            } else {
                self.ws.side.delta = None;
                self.ws.side.drag = None;
                self.ws.side.target = None;
                if let Some(dst) = hit {
                    if src != dst {
                        self.ws.reorder(src, dst);
                        self.ws.persist();
                    } else if let Row::Group(k) = src
                        && let Some(g) = self.ws.side.groups.iter_mut().find(|g| g.id == k)
                    {
                        g.collapsed = !g.collapsed;
                        self.ws.persist();
                    }
                }
            }
            return Some(true);
        }
        self.ws.side.delta = None;
        self.ws.side.drag = None;
        self.ws.side.target = None;
        if code == 88 {
            // AppKit only sends this event for a context click inside the rail.
            self.show_menu(match hit {
                Some(row @ (Row::Group(_) | Row::Topic(_) | Row::Tab(_))) => row,
                _ => Row::Options,
            });
            return Some(true);
        }
        let row = hit?;
        match row {
            Row::Topic(key) if code == 81 => self.ws.side.topics.toggle(key),
            Row::Add => self.sidebar_command(34, tx),
            Row::Tab(k) => {
                self.activate(self.ws.index(k).unwrap(), tx);
                if code == 82 {
                    self.sidebar_command(35, tx)
                } else {
                    self.ws.side.drag = Some((row, y));
                }
            }
            Row::Group(k) if code == 82 => {
                let name = self.ws.group(k).unwrap().name.clone();
                self.prompt(Editor::Rename(k), &name);
            }
            Row::Group(_) => self.ws.side.drag = Some((row, y)),
            _ => {}
        }
        Some(true)
    }
    pub(in crate::browser::workspace) fn pane_drop(&mut self, x: f32, y: f32) {
        match self.ws.hit_row(x, y) {
            Some(Row::Tab(k)) => {
                if let Some(i) = self.ws.index(k) {
                    self.ws.transfer(i)
                }
            }
            Some(Row::Group(g)) => {
                self.ws.extract();
                let key = self.ws.tabs[self.ws.active].key;
                self.ws.assign(key, Some(g));
            }
            _ => self.ws.extract(),
        }
    }
}
