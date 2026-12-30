mod check;
mod completion;
mod favorites;
mod input;
mod menu;
mod palette;
pub(super) mod reading;
mod search;
mod session;
mod storage;
mod strip;
mod terminal;
mod topics;
mod view;
mod visits;
use super::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use view::ICONS;

pub(super) struct Favicon {
    width: u32,
    height: u32,
    bytes: std::sync::Arc<[u8]>,
    dark: bool,
}

impl Favicon {
    pub(super) fn new(w: u32, h: u32, bytes: std::sync::Arc<[u8]>) -> Self {
        // Ignore transparent pixels and classify once when Chromium supplies the icon.
        let (mut weight, mut light) = (0_u64, 0_u64);
        for pixel in bytes.as_chunks::<4>().0 {
            let alpha = u64::from(pixel[3]);
            weight += alpha;
            light +=
                alpha * (3 * u64::from(pixel[0]) + 6 * u64::from(pixel[1]) + u64::from(pixel[2]));
        }
        Self {
            width: w,
            height: h,
            bytes,
            dark: light < 800 * weight,
        }
    }
}

pub(super) enum Closed {
    Pane(String),
    Tab {
        name: String,
        group: Option<Id>,
        urls: Vec<String>,
    },
}

pub(super) struct Tab {
    key: Id,
    canvas: Canvas,
    pub(super) dial_pane: Option<Id>,
    name: String,
    group: Option<Id>,
    pub(super) pinned: bool,
    favorite: bool,
    pub(super) inactive_since: Option<Instant>,
    pub(super) last_selected: Instant,
    pub(super) checked_at: Option<Instant>,
}
impl Tab {
    pub(super) fn key(&self) -> Id {
        self.key
    }
    fn visible_group(&self) -> Option<Id> {
        self.group.filter(|_| TAB_GROUPS)
    }
    pub(super) fn new(key: Id, pane: Id) -> Self {
        Self {
            key,
            canvas: Canvas::new(pane),
            dial_pane: None,
            name: String::new(),
            group: None,
            pinned: false,
            favorite: false,
            inactive_since: None,
            last_selected: Instant::now(),
            checked_at: None,
        }
    }
}
impl std::ops::Deref for Tab {
    type Target = Canvas;
    fn deref(&self) -> &Canvas {
        &self.canvas
    }
}
impl std::ops::DerefMut for Tab {
    fn deref_mut(&mut self) -> &mut Canvas {
        &mut self.canvas
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(super) struct Group {
    pub(super) id: Id,
    pub(super) name: String,
    pub(super) color: usize,
    pub(super) icon: usize,
    pub(super) collapsed: bool,
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(super) struct Link {
    pub(super) name: String,
    pub(super) url: String,
}
#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
enum StartBackground {
    #[default]
    Automatic,
    Daylight,
    Dusk,
    Plain,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct StartOptions {
    favorites: bool,
    recent: bool,
    background: StartBackground,
}
impl Default for StartOptions {
    fn default() -> Self {
        Self {
            favorites: true,
            recent: false,
            background: StartBackground::Automatic,
        }
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Library {
    pub(super) saved: Vec<(Group, Vec<Link>)>,
    pinned: Vec<(bool, Link)>,
    #[serde(default)]
    session: Option<session::Session>,
    #[serde(default)]
    right: bool,
    #[serde(default)]
    width: Option<f32>,
    #[serde(default)]
    mode: Mode,
    #[serde(default)]
    switching: Switching,
    #[serde(default)]
    start: StartOptions,
    #[serde(default)]
    favorites_bar: bool,
}
#[derive(Default, Clone, Copy, Serialize, Deserialize, PartialEq)]
enum Switching {
    #[default]
    Immediate,
    Preview,
    Recent,
}
#[derive(Default, Clone, Copy, Serialize, Deserialize, PartialEq)]
enum Mode {
    #[default]
    Fixed,
    Hover,
    Shortcut,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Topic(Id),
    Tab(Id),
    Group(Id),
    Reading,
    ReadingItem(i64),
    Heading(&'static str),
    Add,
    Options,
    Picker,
}
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Editor {
    #[default]
    Address,
    New(Option<Id>),
    Group,
    Name(Id),
    Rename(Id),
}
pub(super) struct Sidebar {
    topics: topics::Topics,
    groups: Vec<Group>,
    next: Id,
    pub(super) library: Library,
    revision: Cell<u64>,
    path: Option<PathBuf>,
    history: Option<session::History>,
    completion: completion::Completion,
    search: search::Search,
    pub(super) pending: std::collections::BTreeSet<Id>,
    pub(super) session_dirty: bool,
    storage: storage::Writer,
    toolbar: std::cell::RefCell<Option<strip::Toolbar>>,
    session_synced: Option<Instant>,
    secondary: bool,
    pub(super) restoring: std::collections::BTreeSet<Id>,
    offset: Cell<usize>,
    pub(super) measured: Cell<f32>,
    pub(super) icons: BTreeMap<Id, Favicon>,
    delta: Option<f32>,
    preview: Option<(Id, bool)>,
    recent: Vec<Id>,
    drag: Option<(Row, f32)>,
    target: Option<Row>,
    menu: Option<Row>,
    pub(super) editor: Editor,
    pub(super) visible: bool,
    pub(super) hide_at: Option<Instant>,
}
impl Sidebar {
    pub(super) fn forget_tab(&mut self, key: Id) {
        self.recent.retain(|v| *v != key);
    }
    pub(super) fn new() -> Self {
        let dir = if cfg!(test) {
            None
        } else {
            browser_engine::data_dir()
        };
        let path = dir.as_ref().map(|dir| dir.join("sidebar.json"));
        let history = dir.as_ref().and_then(|dir| session::History::open(dir));
        let library: Library = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        Self {
            topics: topics::Topics::default(),
            groups: vec![],
            next: 1,
            visible: library.mode == Mode::Fixed,
            library,
            revision: Cell::new(0),
            path,
            history,
            completion: completion::Completion::default(),
            session_synced: None,
            pending: Default::default(),
            session_dirty: true,
            storage: Default::default(),
            toolbar: Default::default(),
            search: Default::default(),
            secondary: std::env::args().nth(1).as_deref() == Some("--open-group"),
            restoring: std::collections::BTreeSet::new(),
            offset: Cell::new(0),
            measured: Cell::new(0.),
            icons: BTreeMap::new(),
            delta: None,
            preview: None,
            recent: vec![0],
            drag: None,
            target: None,
            menu: None,
            editor: Editor::Address,
            hide_at: None,
        }
    }
    pub(super) fn key(&mut self) -> Id {
        let k = self.next;
        self.next += 1;
        k
    }
    pub(super) fn width(&self, w: f32) -> f32 {
        if self.visible {
            Self::bounded_width(w, self.library.width.unwrap_or(w * 400. / 1920.))
        } else {
            0.
        }
    }
    fn bounded_width(w: f32, width: f32) -> f32 {
        width.round().clamp(180., 400.).min((w * 0.45).floor())
    }
    pub(super) fn right(&self) -> bool {
        self.library.right
    }
    pub(super) fn tracking(&self) -> bool {
        self.drag.is_some()
    }
    fn track_row(&mut self, delta: f32, hit: Option<Row>) -> bool {
        // The threshold only starts a drag. Crossing the origin must not freeze it.
        if self.delta.is_none() && delta.abs() <= 4. {
            return false;
        }
        let changed = self.delta != Some(delta) || self.target != hit;
        self.delta = Some(delta);
        self.target = hit;
        changed
    }

    pub(super) fn busy(&self) -> bool {
        self.tracking() || self.preview.is_some()
    }
    pub(super) fn hover(&self) -> bool {
        self.library.mode == Mode::Hover
    }
    pub(super) fn revision(&self) -> u64 {
        self.revision.get()
    }
    pub(super) fn save(&mut self) -> std::io::Result<()> {
        self.storage.flush();
        if let Some(p) = &self.path {
            let mut library = self.library.clone();
            if self.secondary {
                library.session = std::fs::read(p)
                    .ok()
                    .and_then(|data| serde_json::from_slice::<Library>(&data).ok())
                    .and_then(|library| library.session);
            }
            storage::write(p, &library)?;
        }
        Ok(())
    }
    fn saved_groups_changed(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
    }
}

const RAIL_PADDING: f32 = 8.;
const ROW_INSET: f32 = 8.;
impl Workspace {
    pub(super) fn snapshot(&self) -> Closed {
        let t = &self.tabs[self.active];
        let urls = t
            .ids()
            .filter_map(|id| self.panes[&id].navigation().map(|n| n.url.clone()))
            .collect();
        Closed::Tab {
            name: t.name.clone(),
            group: t.group,
            urls,
        }
    }
    fn index(&self, key: Id) -> Option<usize> {
        self.tabs.iter().position(|t| t.key == key)
    }
    fn group(&self, id: Id) -> Option<&Group> {
        self.side.groups.iter().find(|g| g.id == id)
    }
    fn attention(&self, t: &Tab) -> &'static str {
        let mut mark = "";
        for id in t.ids() {
            if let Some(Pane::Agent { state, .. }) = self.panes.get(&id) {
                match state.as_str() {
                    "Needs input" => return "Reply · ",
                    "Attention" => return "Error · ",
                    "Working" => mark = "◌ ",
                    "Stopping" => mark = "Stopping · ",
                    "Opening" => mark = "Opening · ",
                    _ => {}
                }
            }
        }
        mark
    }
    fn label(&self, t: &Tab) -> String {
        let mark = self.attention(t);
        if mark.is_empty() {
            self.tab_title(t)
        } else {
            format!("{mark}{}", self.tab_title(t))
        }
    }
    fn tab_label_pane(&self, t: &Tab) -> Id {
        // A fresh split owns keyboard focus before it has a page to identify the tab.
        let has_content = |id: &Id| {
            self.panes[id]
                .navigation()
                .is_none_or(|n| !n.url.is_empty() && n.url != HOME)
        };
        let focus = t.focused();
        if has_content(&focus) {
            focus
        } else {
            t.ids().find(has_content).unwrap_or(focus)
        }
    }
    pub(super) fn tab_title(&self, t: &Tab) -> String {
        if !t.name.is_empty() {
            return t.name.clone();
        }
        self.pane_title(self.tab_label_pane(t))
    }
    fn pane_title(&self, id: Id) -> String {
        let pane = &self.panes[&id];
        let Some(n) = pane.navigation() else {
            return pane.label().into();
        };
        if !n.title.is_empty() && n.title != HOME && !n.url.is_empty() && n.url != HOME {
            return n.title.clone();
        }
        if n.url.is_empty() || n.url == HOME {
            "New Tab".into()
        } else {
            domain(n)
        }
    }
    fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for (heading, fav) in [("Favorites", true), ("Pinned", false)] {
            let mut list = self
                .tabs
                .iter()
                .filter(|t| t.pinned && t.favorite == fav)
                .peekable();
            if list.peek().is_some() {
                rows.push(Row::Heading(heading));
                rows.extend(list.map(|t| Row::Tab(t.key)));
            }
        }
        rows.push(Row::Heading("Library"));
        rows.push(Row::Reading);
        if TAB_GROUPS && !self.side.groups.is_empty() {
            rows.push(Row::Heading("Groups"));
            for g in &self.side.groups {
                rows.push(Row::Group(g.id));
                if !g.collapsed {
                    rows.extend(
                        self.tabs
                            .iter()
                            .filter(|t| !t.pinned && t.group == Some(g.id))
                            .map(|t| Row::Tab(t.key)),
                    )
                }
            }
        }
        if !rows.is_empty()
            && self
                .tabs
                .iter()
                .any(|t| !t.pinned && t.visible_group().is_none())
        {
            rows.push(Row::Heading("Tabs"));
        }
        let ordinary = self
            .order()
            .into_iter()
            .filter(|&i| {
                let t = &self.tabs[i];
                !t.pinned && (!TAB_GROUPS || t.group.is_none())
            })
            .collect::<Vec<_>>();
        rows.extend(self.topic_rows(&ordinary));
        rows
    }
    fn capacity(&self) -> usize {
        ((self.area.get().h - RAIL_PADDING - 4.) / self.prefs.row())
            .floor()
            .max(1.) as usize
    }
    fn displayed(&self) -> &Tab {
        self.side
            .preview
            .and_then(|(key, _)| self.index(key))
            .map_or(&self.tabs[self.active], |i| &self.tabs[i])
    }
    fn row_y(&self, i: usize) -> f32 {
        self.area.get().y + RAIL_PADDING + i as f32 * self.prefs.row()
    }
    fn reveal(&self) {
        let t = self.displayed();
        let rows = self.rows();
        let pos = rows.iter().position(|r| *r == Row::Tab(t.key)).or_else(|| {
            rows.iter()
                .position(|r| matches!(r,Row::Group(k) if Some(*k)==t.group) || matches!(r, Row::Topic(k) if self.side.topics.header(*k).is_some_and(|g|g.keys.contains(&t.key))))
        });
        if let Some(i) = pos {
            self.side.offset.set(
                self.side
                    .offset
                    .get()
                    .clamp((i + 1).saturating_sub(self.capacity()), i),
            )
        }
    }
    fn hit_row(&self, x: f32, y: f32) -> Option<Row> {
        let a = self.area.get();
        if !self.vertical_tabs()
            || !self.side.visible
            || y < a.y
            || y > a.y + a.h
            || (x >= a.x && x < a.x + a.w)
        {
            return None;
        }
        let left = if self.side.right() { a.w } else { 0. };
        if y < self.row_y(0) {
            return None;
        }
        if let Some(row) = view::hit_rail(y - self.row_y(0)) {
            return row;
        }
        let i = ((y - self.row_y(0)) / self.prefs.row()).floor() as usize;
        if i >= self.capacity() {
            return None;
        }
        let r = *self.rows().get(i + self.side.offset.get())?;
        if r == Row::Heading("Groups") && x - left > self.rail_width() - 44. {
            Some(Row::Add)
        } else {
            Some(r)
        }
    }
    pub(super) fn rail_width(&self) -> f32 {
        self.side.measured.get()
    }
    pub(super) fn switch(&self, forward: bool) -> usize {
        let order = self.order();
        let pos = order.iter().position(|&i| i == self.active).unwrap();
        order[(pos + if forward { 1 } else { order.len() - 1 }) % order.len()]
    }
    fn order(&self) -> Vec<usize> {
        let mut order: Vec<_> = (0..self.tabs.len()).collect();
        order.sort_by_key(|&i| {
            let t = &self.tabs[i];
            if t.favorite {
                0
            } else if t.pinned {
                1
            } else if !TAB_GROUPS {
                2
            } else {
                self.side
                    .groups
                    .iter()
                    .position(|g| Some(g.id) == t.group)
                    .unwrap_or(self.side.groups.len())
                    + 2
            }
        });
        if !self.side.topics.groups.is_empty() {
            let mut first = BTreeMap::new();
            for (position, &i) in order.iter().enumerate() {
                let key = self.tabs[i].key;
                first.insert(key, position);
            }
            order.sort_by_key(|&i| {
                let key = self.tabs[i].key;
                if self.tabs[i].pinned || self.tabs[i].visible_group().is_some() {
                    return first[&key];
                }
                self.side
                    .topics
                    .containing(key)
                    .filter(|g| !g.suggested)
                    .and_then(|g| first.get(&g.keys[0]))
                    .copied()
                    .unwrap_or(first[&key])
            });
        }
        order
    }
    pub(in crate::browser) fn home_rect(&self, w: f32) -> (f32, f32) {
        let rail = self.sidebar_width(w);
        (if self.side.right() { 0. } else { rail }, w - rail)
    }
    fn assign(&mut self, key: Id, group: Option<Id>) {
        if group.is_some_and(|id| self.group(id).is_none()) {
            return;
        }
        if let Some(t) = self.tabs.iter_mut().find(|t| t.key == key) {
            if TAB_GROUPS {
                t.group = group;
            }
            t.pinned = false;
            t.favorite = false;
        }
        self.side.topics.forget(key);
        if !TAB_GROUPS {
            return;
        }
        for g in &mut self.side.groups {
            if Some(g.id) == group {
                g.collapsed = false
            }
        }
    }
    fn reorder(&mut self, src: Row, dst: Row) {
        if !TAB_GROUPS && matches!((src, dst), (Row::Group(_), _) | (_, Row::Group(_))) {
            return;
        }
        let active = self.tabs[self.active].key;
        match (src, dst) {
            (Row::Tab(k), Row::Group(g)) => self.assign(k, Some(g)),
            (Row::Tab(k), Row::Heading("Tabs")) => self.assign(k, None),
            (Row::Tab(k), Row::Tab(to)) if k != to => {
                let (Some(i), Some(j)) = (self.index(k), self.index(to)) else {
                    return;
                };
                let target = &self.tabs[j];
                let info = (
                    if TAB_GROUPS {
                        target.group
                    } else {
                        self.tabs[i].group
                    },
                    target.pinned,
                    target.favorite,
                );
                let mut t = self.tabs.remove(i);
                (t.group, t.pinned, t.favorite) = info;
                if t.group.is_some() || t.pinned {
                    self.side.topics.forget(k);
                }
                self.tabs.insert(j, t);
                self.active = self.index(active).unwrap();
            }
            (Row::Group(g), Row::Group(to)) => {
                let groups = &mut self.side.groups;
                if let (Some(i), Some(j)) = (
                    groups.iter().position(|v| v.id == g),
                    groups.iter().position(|v| v.id == to),
                ) {
                    let item = groups.remove(i);
                    groups.insert(j, item);
                }
            }
            _ => {}
        }
    }
    fn link(&self, t: &Tab) -> Option<Link> {
        // A session stores one link per tab. Keep a loaded address ahead of
        // about:blank even when the new split is the one with keyboard focus.
        let mut blank = None;
        let url = std::iter::once(t.focused())
            .chain(t.ids())
            .find_map(|id| {
                let url = &self.panes[&id].navigation()?.url;
                if url == HOME {
                    blank = Some(url);
                    return None;
                }
                session::web_url(url).map(|_| url)
            })
            .or(blank)?;
        Some(Link {
            name: t.name.clone(),
            url: url.clone(),
        })
    }
    fn update_pins(&mut self) {
        self.side.library.pinned = self
            .tabs
            .iter()
            .filter(|t| t.pinned)
            .filter_map(|t| Some((t.favorite, self.link(t)?)))
            .collect();
    }
    pub(super) fn persist(&mut self) {
        self.side.session_dirty = true;
        self.update_pins();
        if let Err(e) = self.side.save() {
            eprintln!("Roam sidebar save failed: {e}");
        }
    }
}
impl Window {
    pub(in crate::browser) fn flush_session(&mut self) {
        self.ws.side.storage.flush();
    }
    pub(super) fn reopen(&mut self, tx: &mut Tx) {
        match self.ws.closed.pop() {
            Some(Closed::Pane(url)) => self.split(false, &url, tx),
            Some(Closed::Tab { name, group, urls }) => {
                let mut urls = urls.into_iter();
                if let Some(first) = urls.next() {
                    self.create_tab(
                        &first,
                        group.filter(|id| self.ws.group(*id).is_some()),
                        name,
                        tx,
                    );
                    for url in urls {
                        self.split(false, &url, tx)
                    }
                }
            }
            None => {}
        }
    }
    pub(super) fn activate(&mut self, i: usize, tx: &mut Tx) {
        if i >= self.ws.tabs.len() {
            return;
        }
        let key = self.ws.tabs[i].key;
        let old = self.ws.tabs[self.ws.active].key;
        self.ws.side.recent.retain(|v| *v != key && *v != old);
        if old != key {
            self.engine
                .capture_tab_preview(self.ws.id(), browser_engine::private_window());
            self.ws.side.recent.insert(0, old)
        }
        self.ws.side.recent.insert(0, key);
        self.ws.active = i;
        self.ws.side.topics.expand(key);
        self.ws.reveal();
        self.select(tx);
    }
    pub(super) fn links(&mut self, tx: &mut Tx) -> bool {
        use browser_engine::Placement;
        let (id, target, url) = loop {
            let Some(event) = self.engine.take_link() else {
                return false;
            };
            if self.ws.panes.contains_key(&event.0) {
                break event;
            }
        };
        if target == Placement::Current {
            self.engine.navigate(id, &url);
            return true;
        }
        if let Some(i) = self.ws.tabs.iter().position(|t| t.ids().any(|v| v == id)) {
            self.ws.active = i;
            self.ws.tab_mut().focus(id);
        }
        if target == Placement::Tab {
            self.create_tab(
                &url,
                self.ws.tabs[self.ws.active].visible_group(),
                String::new(),
                tx,
            )
        } else {
            self.split(false, &url, tx)
        }
        true
    }
    pub(in crate::browser) fn create_tab(
        &mut self,
        url: &str,
        group: Option<Id>,
        name: String,
        tx: &mut Tx,
    ) {
        let pane = self
            .create_pane(Pane::browser(Navigation::default()))
            .expect("browser creation");
        let mut tab = Tab::new(self.ws.side.key(), pane);
        tab.dial_pane = (url == HOME).then_some(pane);
        tab.name = name;
        tab.group = group;
        if TAB_GROUPS && let Some(g) = self.ws.side.groups.iter_mut().find(|g| Some(g.id) == group)
        {
            g.collapsed = false;
        }
        self.ws.tabs.push(tab);
        self.activate(self.ws.tabs.len() - 1, tx);
        if url != HOME {
            self.engine.navigate(pane, url);
        }
    }
    pub(super) fn restore_pins(&mut self, restore: bool, tx: &mut Tx) {
        self.restore_session(restore, tx);
    }
    fn prompt(&mut self, editor: Editor, value: &str) {
        self.ws.side.editor = editor;
        self.edit(value, false);
        self.results(value);
        self.editing = true;
        self.engine.prompt(match editor {
            Editor::Group => "Name a new group",
            Editor::Rename(_) => "Rename group",
            Editor::Name(_) => "Name this tab",
            _ => "Search or enter an address",
        });
    }
    fn new_group(&mut self, name: String) -> Id {
        let id = self.ws.side.key();
        let color = self.ws.side.groups.len() % 6;
        self.ws.side.groups.push(Group {
            id,
            name,
            color,
            icon: 0,
            collapsed: false,
        });
        self.ws.side.visible = true;
        self.ws.side.hide_at = None;
        id
    }
    pub(super) fn sidebar_command(&mut self, code: i32, tx: &mut Tx) {
        let t = &self.ws.tabs[self.ws.active];
        match code {
            33 => {
                self.create_tab(HOME, t.visible_group(), String::new(), tx);
                self.perform(Action::Address, tx);
            }
            34 | 38 if !TAB_GROUPS => {}
            34 => self.prompt(Editor::Group, ""),
            35 => self.prompt(Editor::Name(t.key), &self.ws.label(t)),
            36 => self.prompt(Editor::New(None), ">"),
            37 => self.prompt(Editor::New(None), "@"),
            38 => self.prompt(Editor::New(None), "#"),
            _ => self.menu_action(code, tx),
        }
    }
}

impl Window {
    pub(super) fn close_tab(&mut self, index: usize, tx: &mut Tx) {
        // Pane removal operates on the active slot. Defer focus changes until
        // the entire tab is gone so a background close never activates it.
        if self.ws.tabs.len() == 1 {
            self.request_quit(tx);
            return;
        }
        if self.ws.tabs[index]
            .ids()
            .any(|id| self.engine.job_running(id))
        {
            self.engine.confirm_job(self.ws.tabs[index].key, true);
            return;
        }
        self.close_tab_confirmed(index, tx);
    }
    pub(super) fn close_tab_confirmed(&mut self, index: usize, tx: &mut Tx) {
        let selected = self.ws.tabs[self.ws.active].key;
        let focus = self.ws.id();
        let foreground = self.ws.active == index;
        self.ws.active = index;
        let members: Vec<_> = self.ws.tab().ids().collect();
        let closed = self.ws.closed.len();
        let snapshot = self.ws.snapshot();
        while members.contains(&self.ws.id()) {
            if !self.remove_focused(tx, foreground) {
                return;
            }
        }
        if self.ws.closed.len() > closed {
            self.ws.closed.truncate(closed);
            self.ws.closed.push(snapshot);
        }
        if let Some(i) = self.ws.index(selected) {
            self.ws.active = i;
        }
        if self.ws.id() != focus {
            self.ws.reveal();
            self.select(tx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn workspace() -> Workspace {
        let mut ws = Workspace::new();
        ws.area.set(Rect {
            x: 248.,
            y: 52.,
            w: 932.,
            h: 728.,
        });
        ws.side.measured.set(248.);
        for key in 1..4 {
            ws.tabs.push(Tab::new(key, key));
            ws.panes.insert(key, Pane::browser(Navigation::default()));
        }
        ws
    }
    fn groups(ws: &mut Workspace) {
        for id in [10, 11] {
            ws.side.groups.push(Group {
                id,
                name: format!("Group {id}"),
                color: 0,
                icon: 0,
                collapsed: false,
            });
        }
    }
    #[test]
    fn topics_share_order_and_collapse_state_across_layouts() {
        let mut ws = workspace();
        for key in [1, 3] {
            ws.panes.insert(
                key,
                Pane::browser(Navigation {
                    url: format!("http://127.0.0.1/{key}"),
                    ..Default::default()
                }),
            );
        }
        ws.active = 3;
        assert!(ws.update_topics(Instant::now()));
        assert_eq!(ws.side.topics.header(1).unwrap().name, "127.0.0.1");
        assert_eq!(ws.order(), [0, 1, 3, 2]);
        assert_eq!(&ws.rows()[3..], ws.topic_rows(&ws.members()).as_slice());
        ws.side.topics.toggle(1);
        ws.prefs.look.tabs = "Horizontal".into();
        assert_eq!(
            ws.topic_rows(&ws.members()),
            [Row::Tab(0), Row::Topic(1), Row::Tab(2)]
        );
        assert_eq!(ws.id(), 3);
        ws.side.topics.expand(3);
        assert!(ws.rows().contains(&Row::Tab(3)));
        ws.tabs[1].pinned = true;
        ws.update_topics(Instant::now());
        assert!(ws.side.topics.groups.is_empty());
    }
    #[test]
    fn horizontal_tabs_include_all_restored_tabs_without_changing_panes() {
        let mut ws = workspace();
        groups(&mut ws);
        assert!(!ws.horizontal());
        ws.prefs.look.tabs = "Horizontal".into();
        ws.tabs[1].group = Some(10);
        ws.tabs[3].group = Some(10);
        ws.active = 3;
        ws.panes.insert(12, Pane::browser(Navigation::default()));
        ws.tab_mut().insert(12, Right);
        assert_eq!(ws.chrome_height(), 88.);
        assert_eq!(ws.sidebar_width(1180.), 0.);
        assert_eq!(ws.members(), [1, 3]);
        assert!(ws.picker_items().iter().any(|s| s.contains("Group 10")));
        ws.prefs.look.tabs = "Vertical".into();
        assert_eq!(ws.chrome_height(), 52.);
        assert!(ws.sidebar_width(1180.) > 0.);
        assert_eq!(ws.tab().ids().collect::<Vec<_>>(), [3, 12]);
    }
    #[test]
    fn collapsed_group_keeps_canvas_and_keyboard_order() {
        let mut ws = workspace();
        groups(&mut ws);
        ws.active = 2;
        ws.tab_mut().insert(12, Right);
        ws.tabs[2].group = Some(10);
        ws.side.groups[0].collapsed = true;
        assert!(!ws.rows().contains(&Row::Tab(2)));
        assert!(ws.rows().contains(&Row::Group(10)));
        assert_eq!(ws.id(), 12);
        assert_eq!(ws.switch(true), 0);
        ws.reorder(Row::Tab(2), Row::Group(11));
        assert_eq!(ws.tab().ids().collect::<Vec<_>>(), [2, 12]);
        assert!(ws.rows().contains(&Row::Tab(2)));
    }
    #[test]
    fn reordering_tabs_and_groups_preserves_selection() {
        let mut ws = workspace();
        groups(&mut ws);
        ws.active = 1;
        ws.tabs[1].group = Some(10);
        ws.tabs[2].group = Some(11);
        ws.reorder(Row::Group(10), Row::Group(11));
        assert_eq!(ws.order(), [2, 1, 0, 3]);
        ws.reorder(Row::Tab(1), Row::Tab(2));
        assert_eq!(ws.id(), 1);
        assert_eq!(ws.tabs[ws.active].group, Some(11));
        ws.reorder(Row::Tab(1), Row::Heading("Tabs"));
        assert_eq!(ws.tabs[ws.active].group, None);
    }

    #[test]
    fn manual_groups_remove_automatic_topic_membership() {
        let mut ws = workspace();
        groups(&mut ws);
        for key in [1, 3] {
            ws.panes.insert(
                key,
                Pane::browser(Navigation {
                    url: format!("https://example.org/{key}"),
                    ..Default::default()
                }),
            );
        }
        ws.update_topics(Instant::now());
        assert!(ws.side.topics.containing(1).is_some());
        ws.assign(1, Some(10));
        assert!(ws.side.topics.containing(1).is_none());
        ws.update_topics(Instant::now());
        assert!(ws.side.topics.containing(1).is_none());
        assert_eq!(
            ws.rows().iter().filter(|&&row| row == Row::Tab(1)).count(),
            1
        );
        ws.assign(1, Some(999));
        assert_eq!(ws.tabs[1].group, Some(10));
    }
    #[test]
    fn single_tab_reclaims_both_bars_even_with_split_panes() {
        for layout in ["Vertical", "Horizontal"] {
            let mut ws = workspace();
            ws.prefs.look.tabs = layout.into();
            ws.tabs.truncate(1);
            ws.tab_mut().insert(1, Right);
            assert_eq!(ws.chrome_height(), BAR);
            assert_eq!(ws.sidebar_width(1180.), 0.);
            assert_eq!(ws.hit_row(12., ws.row_y(0) + 10.), None);
            ws.tabs.push(Tab::new(2, 2));
            assert_eq!(
                ws.chrome_height(),
                if layout == "Horizontal" { 88. } else { BAR }
            );
            assert_eq!(
                ws.sidebar_width(1180.),
                if layout == "Vertical" { 246. } else { 0. }
            );
            ws.active = 1;
            assert!(ws.remove(2));
            assert_eq!(ws.chrome_height(), BAR);
            assert_eq!(ws.sidebar_width(1180.), 0.);
            assert_eq!(ws.prefs.look.tabs, layout);
            assert!(ws.side.visible);
        }
    }

    #[test]
    fn single_browser_keeps_its_viewport_when_other_tabs_open() {
        let mut ws = workspace();
        let area = ws.area.get();
        let layout = ws.page_layout(area);
        assert_eq!(layout.len(), 1);
        assert!(!ws.has_headers(layout.len()));
        let r = layout[0].1;
        assert_eq!((r.x, r.y, r.w, r.h), (area.x, area.y, area.w, area.h));
        ws.transfer(2);
        assert_eq!(ws.id(), 0);
        assert!(ws.has_headers(ws.page_layout(area).len()));
        assert_eq!(ws.tab().ids().collect::<Vec<_>>(), [2, 0]);
    }
    #[test]
    fn dark_favicon_detection_ignores_transparent_padding() {
        assert!(Favicon::new(2, 1, [255, 255, 255, 0, 21, 21, 21, 255].into()).dark);
        assert!(!Favicon::new(2, 1, [0, 0, 0, 0, 0, 185, 140, 255].into()).dark);
        assert!(!Favicon::new(1, 1, [0, 0, 0, 0].into()).dark);
    }

    #[test]
    fn tab_icons_follow_content_even_for_favorites_and_blank_splits() {
        let mut ws = workspace();
        ws.tabs[0].favorite = true;
        ws.tabs[0].pinned = true;
        ws.panes.insert(
            0,
            Pane::browser(Navigation {
                url: "https://example.test/".into(),
                ..Default::default()
            }),
        );
        assert_eq!(ws.tab_icon(&ws.tabs[0]).symbol, "star");
        ws.side
            .icons
            .insert(0, Favicon::new(1, 1, [20, 20, 20, 255].into()));
        ws.panes.insert(12, Pane::browser(Navigation::default()));
        ws.tab_mut().insert(12, Right);
        assert_eq!(ws.tab_icon(&ws.tabs[0]).favicon, Some(0));
        ws.panes.insert(12, Pane::Terminal("Shell".into()));
        let terminal = ws.tab_icon(&ws.tabs[0]);
        assert_eq!(terminal.symbol, "terminal");
        assert_eq!(terminal.favicon, None);
        ws.panes.insert(
            12,
            Pane::Agent {
                title: "Agent".into(),
                state: String::new(),
            },
        );
        let agent = ws.tab_icon(&ws.tabs[0]);
        assert_eq!(agent.symbol, "sparkles");
        assert_eq!(agent.favicon, None);
    }
    #[test]
    fn blank_split_keeps_the_other_page_title_until_it_navigates() {
        let mut ws = workspace();
        let page = |title: &str| {
            Pane::browser(Navigation {
                url: "https://example.test/".into(),
                title: title.into(),
                ..Default::default()
            })
        };
        ws.panes.insert(0, page("Reference"));
        ws.panes.insert(12, Pane::browser(Navigation::default()));
        ws.tab_mut().insert(12, Right);
        assert_eq!(ws.label(&ws.tabs[0]), "Reference");
        assert_eq!(ws.id(), 12);
        ws.panes.insert(
            12,
            Pane::browser(Navigation {
                url: HOME.into(),
                ..Default::default()
            }),
        );
        assert_eq!(ws.link(&ws.tabs[0]).unwrap().url, "https://example.test/");
        assert_eq!(ws.label(&ws.tabs[0]), "Reference");
        ws.panes.insert(12, page("Next page"));
        assert_eq!(ws.label(&ws.tabs[0]), "Next page");
        ws.tabs[0].name = "Research".into();
        assert_eq!(ws.label(&ws.tabs[0]), "Research");
        ws.panes.insert(
            0,
            Pane::browser(Navigation {
                url: HOME.into(),
                ..Default::default()
            }),
        );
        ws.panes.insert(
            12,
            Pane::browser(Navigation {
                url: "https://user:pass@example.org/".into(),
                ..Default::default()
            }),
        );
        assert_eq!(ws.link(&ws.tabs[0]).unwrap().url, HOME);
    }
    #[test]
    fn drag_follows_reversals_without_changing_saved_order() {
        let mut ws = workspace();
        let original = ws.rows();
        let side = &mut ws.side;
        side.drag = Some((Row::Tab(1), 100.));
        assert!(side.tracking());
        assert!(!side.track_row(3., Some(Row::Tab(1))));
        for (delta, target) in [(80., 3), (0., 1), (-2., 1), (-40., 0)] {
            assert!(side.track_row(delta, Some(Row::Tab(target))));
            assert_eq!(side.delta, Some(delta));
            assert_eq!(side.target, Some(Row::Tab(target)));
        }
        assert_eq!(ws.rows(), original);
    }
    #[test]
    fn sidebar_hits_follow_density_and_scroll() {
        let mut ws = workspace();
        for density in ["Compact", "Regular", "Relaxed"] {
            ws.prefs.look.density = density.into();
            ws.side.offset.set(1);
            assert_eq!(ws.hit_row(44., ws.row_y(0) - 1.), None);
            assert_eq!(ws.hit_row(44., ws.row_y(3) - 1.), Some(Row::Tab(0)));
            assert_eq!(ws.hit_row(44., ws.row_y(3)), Some(Row::Tab(1)));
        }
    }
    #[test]
    fn tabs_can_use_the_former_footer() {
        let ws = workspace();
        ws.area.set(Rect {
            h: 124.,
            ..ws.area.get()
        });
        ws.side.offset.set(3);
        assert_eq!(ws.capacity(), 3);
        assert_eq!(ws.hit_row(44., 151.), Some(Row::Tab(2)));
        assert_eq!(ws.hit_row(44., 175.), None);
    }
    #[test]
    fn custom_width_survives_narrow_windows_and_restart() {
        let mut ws = workspace();
        ws.side.library.width = Some(380.);
        assert_eq!(ws.side.width(540.), 243.);
        let json = serde_json::to_string(&ws.side.library).unwrap();
        ws.side.library = serde_json::from_str(&json).unwrap();
        assert_eq!(ws.side.width(1180.), 380.);
        assert_eq!(Sidebar::bounded_width(1180., -5.), 180.);
        assert_eq!(Sidebar::bounded_width(1180., 600.), 400.);
    }
    #[test]
    fn right_rail_and_left_rail_hit_same_rows() {
        let mut ws = workspace();
        assert_eq!(ws.side.width(1920.), 400.);
        assert_eq!(ws.side.width(1180.), 246.);
        assert_eq!(ws.side.width(540.), 180.);
        assert_eq!(ws.row_y(0), 60.);
        assert_eq!(ws.hit_row(44., ws.row_y(3) + 10.), Some(Row::Tab(0)));
        assert_eq!(ws.hit_row(220., 750.), None);
        ws.side.library.right = true;
        ws.area.set(Rect {
            x: 0.,
            ..ws.area.get()
        });
        assert_eq!(ws.hit_row(976., ws.row_y(3) + 10.), Some(Row::Tab(0)));
        assert_eq!(ws.hit_row(1152., 750.), None);
        assert_eq!(ws.hit_row(44., 78.), None);
    }
    #[test]
    fn only_explicit_items_survive_serialization() {
        let mut ws = workspace();
        groups(&mut ws);
        for (i, p) in &mut ws.panes {
            let Pane::Browser(nav) = p else {
                unreachable!()
            };
            nav.url = format!("https://example.org/{i}");
        }
        ws.tabs[2].pinned = true;
        ws.tabs[2].favorite = true;
        ws.tabs[2].name = "Research".into();
        ws.tabs[3].pinned = true;
        ws.panes.insert(
            3,
            Pane::browser(Navigation {
                url: "https://user:pass@example.org/".into(),
                ..Navigation::default()
            }),
        );
        ws.persist();
        let data = serde_json::to_string(&ws.side.library).unwrap();
        let restored: Library = serde_json::from_str(&data).unwrap();
        assert_eq!(restored.pinned.len(), 1);
        assert_eq!(restored.pinned[0].1.name, "Research");
        assert!(!data.contains("pass") && !data.contains("/1") && !data.contains("Group 10"));
    }
}
