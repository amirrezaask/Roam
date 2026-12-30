use super::*;

type TabItem = (
    Id,
    String,
    bool,
    &'static str,
    Option<Id>,
    bool,
    Option<Id>,
    usize,
);
type UsagePane = (Id, String, Option<i32>, bool);
type RailItem = (Id, String, bool, f32, f32, f32, f32);

#[derive(Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(super) struct Toolbar {
    single_tab: bool,
    chrome_height: f32,
    #[serde(rename = "paneID")]
    pane_id: Id,
    can_reopen: bool,
    multiple: bool,
    can_detach: bool,
    pane_right: f32,
    pane_top: f32,
    width: f32,
    usage: std::collections::BTreeMap<Id, Vec<UsagePane>>,
    rail: Vec<RailItem>,
    tabs: Vec<TabItem>,
    private: bool,
    agent: bool,
    working: usize,
    terminal: bool,
    directory: String,
    shell: String,
    metal: bool,
    browser: bool,
    zoom: bool,
    address: String,
    share_url: Option<String>,
    overview: Vec<(Id, String, bool, &'static str)>,
    sidebar: f32,
    right_sidebar: bool,
    back: bool,
    forward: bool,
    loading: bool,
    progress: u8,
}

fn share_url(kind: PaneKind, value: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    (kind == PaneKind::Browser
        && matches!(url.scheme(), "https" | "http")
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.into())
}

// Keep the origin legible at rest. The native editor receives the full URL.
fn address_label(value: &str) -> String {
    if value.is_empty() || value == HOME {
        return String::new();
    }
    Url::parse(value)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .map_or_else(
            || value.to_owned(),
            |url| {
                let origin = url.origin().ascii_serialization();
                origin
                    .strip_prefix("https://")
                    .unwrap_or(&origin)
                    .to_owned()
            },
        )
}

impl Workspace {
    pub(in crate::browser) fn chrome_height(&self) -> f32 {
        BAR + if self.horizontal() { 36. } else { 0. }
    }
    pub(in crate::browser) fn horizontal(&self) -> bool {
        self.tabs.len() > 1 && self.prefs.look.tabs == "Horizontal"
    }
    pub(in crate::browser::workspace) fn vertical_tabs(&self) -> bool {
        self.tabs.len() > 1 && self.prefs.look.tabs == "Vertical"
    }
    pub(in crate::browser::workspace) fn sidebar_width(&self, w: f32) -> f32 {
        if self.vertical_tabs() {
            self.side.width(w)
        } else {
            0.
        }
    }
    pub(super) fn members(&self) -> Vec<usize> {
        if !TAB_GROUPS {
            return self.order();
        }
        let group = self.displayed().group;
        self.order()
            .into_iter()
            .filter(|&i| self.tabs[i].group == group)
            .collect()
    }
    pub(super) fn picker_items(&self) -> Vec<String> {
        let active = self.displayed();
        let mark = |on| if on { "✓  " } else { "" };
        let mut items = Vec::new();
        if TAB_GROUPS {
            items.push(format!("{}Ungrouped", mark(active.group.is_none())));
            for g in &self.side.groups {
                items.push(format!("{}{}", mark(active.group == Some(g.id)), g.name));
            }
            items.push("New Group…".into());
            if active.group.is_some() {
                items.push("Manage Group…".into());
            }
        }
        items.extend(["Tab Actions…", "More…"].map(String::from));
        for i in self.members() {
            let t = &self.tabs[i];
            items.push(format!("{}{}", mark(active.key == t.key), self.label(t)));
        }
        items
    }
}

impl Window {
    pub(in crate::browser::workspace) fn tab_picker(&mut self) {
        self.show_menu(Row::Picker);
    }
    pub(super) fn pick(&mut self, i: usize, tx: &mut Tx) {
        if !TAB_GROUPS {
            match i {
                0 => self.show_menu(Row::Tab(self.ws.tabs[self.ws.active].key)),
                1 => self.show_menu(Row::Options),
                _ => {
                    if let Some(&idx) = self.ws.members().get(i - 2) {
                        self.activate(idx, tx);
                    }
                }
            }
            return;
        }
        let n = self.ws.side.groups.len();
        if i <= n {
            let group = i.checked_sub(1).map(|k| self.ws.side.groups[k].id);
            if self.ws.tabs[self.ws.active].group == group {
                return;
            }
            if let Some(idx) = self
                .ws
                .side
                .recent
                .iter()
                .filter_map(|&k| self.ws.index(k))
                .find(|&j| self.ws.tabs[j].group == group)
                .or_else(|| self.ws.tabs.iter().position(|t| t.group == group))
            {
                self.activate(idx, tx);
            } else {
                self.create_tab(HOME, group, String::new(), tx);
            }
            return;
        }
        let t = &self.ws.tabs[self.ws.active];
        let action = i - n;
        match action + usize::from(action > 1 && t.group.is_none()) {
            1 => self.sidebar_command(34, tx),
            2 => {
                if let Some(g) = t.group {
                    self.show_menu(Row::Group(g))
                }
            }
            3 => self.show_menu(Row::Tab(t.key)),
            4 => self.show_menu(Row::Options),
            j => {
                if let Some(&idx) = self.ws.members().get(j - 5) {
                    self.activate(idx, tx)
                }
            }
        }
    }
    pub(in crate::browser) fn toolbar(&self, w: f32) {
        let ws = &self.ws;
        let mut usage = std::collections::BTreeMap::new();
        let mut describe = |tab: &Tab| {
            usage.insert(
                tab.key,
                tab.ids()
                    .map(|id| {
                        (
                            id,
                            ws.pane_title(id),
                            self.engine.browser_identifier(id),
                            matches!(ws.panes[&id], Pane::Terminal(_)),
                        )
                    })
                    .collect(),
            );
        };
        let mut rail = Vec::new();
        let mut tabs = Vec::new();
        if ws.horizontal() {
            let rows = ws.topic_rows(&ws.members());
            let active = ws.displayed().key;
            let index = rows
                .iter()
                .position(|row| match *row {
                    Row::Tab(k) => k == active,
                    Row::Topic(k) => ws
                        .side
                        .topics
                        .header(k)
                        .is_some_and(|g| g.collapsed && g.keys.contains(&active)),
                    _ => false,
                })
                .unwrap_or_default();
            let min_width = if ws.side.topics.groups.is_empty() {
                116.
            } else {
                96.
            };
            let count = rows
                .len()
                .min(((w - 16.) / min_width).floor().max(1.) as usize);
            let start = index.saturating_sub(count / 2).min(rows.len() - count);
            let mut visible = rows[start..start + count].to_vec();
            if count > 1
                && let Some(group) = ws.side.topics.containing(active)
                && !group.suggested
                && !group.collapsed
                && !visible.contains(&Row::Topic(group.keys[0]))
            {
                visible[0] = Row::Topic(group.keys[0]);
            }
            for row in visible {
                match row {
                    Row::Topic(key) => {
                        let Some(g) = ws.side.topics.header(key) else {
                            continue;
                        };
                        let symbol = if g.suggested {
                            "plus"
                        } else if g.collapsed {
                            "chevron.right"
                        } else {
                            "chevron.down"
                        };
                        tabs.push((
                            key,
                            g.name.clone(),
                            g.collapsed && g.keys.contains(&active),
                            symbol,
                            None,
                            false,
                            Some(key),
                            g.keys.len(),
                        ));
                    }
                    Row::Tab(key) => {
                        let Some(i) = ws.index(key) else { continue };
                        let t = &ws.tabs[i];
                        describe(t);
                        let icon = ws.tab_icon(t);
                        let group = ws
                            .side
                            .topics
                            .containing(key)
                            .filter(|g| !g.suggested)
                            .map(|g| g.keys[0]);
                        tabs.push((
                            key,
                            ws.label(t),
                            key == active,
                            icon.symbol,
                            icon.favicon,
                            icon.favicon.is_some_and(|id| ws.side.icons[&id].dark),
                            group,
                            0,
                        ));
                    }
                    _ => {}
                }
            }
        } else if ws.vertical_tabs() && ws.side.visible && !ws.side.busy() {
            let width = ws.side.width(w);
            let x = if ws.side.right() { w - width } else { 0. };
            for (i, &row) in ws
                .rows()
                .iter()
                .skip(ws.side.offset.get())
                .take(ws.capacity())
                .enumerate()
            {
                if let Row::Tab(key) = row
                    && let Some(index) = ws.index(key)
                {
                    describe(&ws.tabs[index]);
                    rail.push((
                        key,
                        ws.label(&ws.tabs[index]),
                        index == ws.active,
                        x + ROW_INSET,
                        ws.row_y(i),
                        width - 2. * ROW_INSET,
                        ws.prefs.row().min(37.),
                    ));
                }
            }
        }
        let kind = self.focused_kind();
        let multiple = ws.tab().ids().nth(1).is_some();
        let model = Toolbar {
            single_tab: ws.tabs.len() == 1,
            chrome_height: ws.chrome_height(),
            pane_id: ws.id(),
            can_reopen: !ws.closed.is_empty(),
            multiple,
            can_detach: ws.tabs.len() > 1 || multiple,
            pane_right: ws.area.get().x + ws.area.get().w,
            pane_top: ws.area.get().y,
            width: w,
            usage,
            rail,
            tabs,
            private: browser_engine::private_window(),
            agent: kind == PaneKind::Agent,
            working: self.engine.agent_count(),
            terminal: kind == PaneKind::Terminal,
            directory: self.engine.terminal_value(ws.id(), 3),
            shell: self.engine.terminal_value(ws.id(), 8),
            metal: kind == PaneKind::Metal,
            browser: kind == PaneKind::Browser,
            zoom: self.zoomed(),
            address: address_label(&self.nav.url),
            share_url: share_url(kind, &self.nav.url),
            overview: ws
                .order()
                .into_iter()
                .map(|i| {
                    let tab = &ws.tabs[i];
                    (
                        tab.key,
                        ws.label(tab),
                        i == ws.active,
                        ws.tab_icon(tab).symbol,
                    )
                })
                .collect(),
            sidebar: ws.sidebar_width(w),
            right_sidebar: ws.side.right(),
            back: self.nav.back,
            forward: self.nav.forward,
            loading: self.nav.loading,
            progress: self.nav.progress,
        };
        if ws.side.toolbar.borrow().as_ref() == Some(&model) && self.engine.toolbar_current() {
            return;
        }
        self.engine
            .toolbar(&serde_json::to_string(&model).expect("finite toolbar geometry"));
        ws.side.toolbar.replace(Some(model));
    }
    pub(super) fn tab_action(&mut self, code: i32, key: Id, tx: &mut Tx) {
        if let Some(i) = self.ws.index(key) {
            if code == 98 {
                self.close_tab(i, tx);
            } else if code == 97 {
                self.show_menu(Row::Tab(key));
            } else {
                self.activate(i, tx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_only_the_focused_web_page() {
        let page = "https://example.org/article?q=one#section";
        assert_eq!(share_url(PaneKind::Browser, page).as_deref(), Some(page));
        assert_eq!(share_url(PaneKind::Terminal, page), None);
        for value in [
            HOME,
            "",
            "https://user:pass@example.org/",
            "file:///tmp/foo",
            "chrome://settings",
        ] {
            assert_eq!(share_url(PaneKind::Browser, value), None);
        }
    }

    #[test]
    fn resting_address_distinguishes_origins_and_omits_credentials() {
        assert_eq!(address_label(HOME), "");
        assert_eq!(
            address_label("https://user:pass@example.org:8443/path?q=1"),
            "example.org:8443"
        );
        assert_eq!(address_label("http://[::1]:8000/test"), "http://[::1]:8000");
        assert_eq!(address_label("https://example.org/"), "example.org");
    }
}
