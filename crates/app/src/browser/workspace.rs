mod bookmarks;
mod memory;
mod pane;
use pane::Pane;
mod git;
mod portable;
mod sidebar;
use super::*;
use browser_engine::{Input, Tile};
use multiplexer::{Canvas, Direction::*, Id, Rect};
use sidebar::{Closed, Editor, Sidebar, Tab};
use std::time::Instant;
use std::{cell::Cell, collections::BTreeMap};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Motion {
    Normal,
    Fast,
    Off,
}
impl Motion {
    fn from_env() -> Self {
        match std::env::var("ROAM_MOTION").as_deref() {
            Ok("fast") => Self::Fast,
            Ok("off") => Self::Off,
            _ => Self::Normal,
        }
    }
    fn seconds(self) -> f32 {
        match self {
            Self::Normal => 0.235,
            Self::Fast => 0.125,
            Self::Off => 0.,
        }
    }
    fn next(self) -> Self {
        match self {
            Self::Normal => Self::Fast,
            Self::Fast => Self::Off,
            Self::Off => Self::Normal,
        }
    }
}

fn fits_header(r: Rect) -> bool {
    r.w >= 132. && r.h >= 48.
}

#[derive(Clone, Copy)]
enum Drag {
    Header(f32, f32),
    Divider(Id, bool, f32, f32),
}

pub(super) struct Workspace {
    pub(super) prefs: preferences::Preferences,
    tabs: Vec<Tab>,
    active: usize,
    next: Id,
    closed: Vec<Closed>,
    confirming_quit: bool,
    test_panes: bool,
    floating: Vec<Id>,
    panes: BTreeMap<Id, Pane>,
    gap: f32,
    radius: i32,
    side: Sidebar,
    bookmarks: bookmarks::Bookmarks,
    git: git::Client,
    tracking_idle: bool,
    frozen: std::collections::BTreeSet<Id>,
    area: Cell<Rect>,
    arranged: Cell<Vec<Id>>,
    drag: Option<Drag>,
    hint: Option<(Id, i32)>,
    lift: Option<(f32, f32)>,
    departing: Vec<(Id, Instant)>,
    motion: Motion,
    badge_until: Option<Instant>,
}

fn setting(name: &str, default: f32, min: f32, max: f32) -> f32 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(default)
        .clamp(min, max)
}
fn domain(nav: &Navigation) -> String {
    Url::parse(&nav.url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| "New pane".into())
}
impl Workspace {
    pub(super) fn tracking(&self) -> bool {
        self.drag.is_some() || self.side.tracking()
    }
    pub(super) fn mark_session_changed(&mut self, changed: bool) {
        self.side.session_dirty |= changed;
    }
    pub(super) fn start() -> (Self, Engine) {
        // Detect a new profile before SQLite creates files in it.
        let prefs = preferences::Preferences::new();
        std::thread::scope(|scope| {
            // Profile reads and SQLite setup can overlap Chromium's main-thread
            // bootstrap. No page is created until both have finished.
            let profile = scope.spawn(|| (Sidebar::new(), bookmarks::Bookmarks::new()));
            let engine = Engine::browser(prefs.startup.remember);
            let (side, bookmarks) = profile.join().unwrap();
            (Self::with_profile(prefs, side, bookmarks), engine)
        })
    }

    #[cfg(test)]
    pub(super) fn new() -> Self {
        Self::with_profile(
            preferences::Preferences::new(),
            Sidebar::new(),
            bookmarks::Bookmarks::new(),
        )
    }

    fn with_profile(
        prefs: preferences::Preferences,
        side: Sidebar,
        bookmarks: bookmarks::Bookmarks,
    ) -> Self {
        Self {
            prefs,
            tabs: vec![Tab::new(0, 0)],
            active: 0,
            next: 1,
            closed: vec![],
            confirming_quit: false,
            test_panes: std::env::var("ROAM_TEST_PANES").as_deref() == Ok("1"),
            floating: vec![],
            panes: BTreeMap::from([(0, Pane::browser(Navigation::default()))]),
            gap: setting("ROAM_GAP", 8., 4., 24.),
            radius: setting("ROAM_RADIUS", 10., 0., 24.) as i32,
            side,
            bookmarks,
            git: git::Client::new(),
            tracking_idle: false,
            frozen: Default::default(),
            area: Cell::new(Rect::default()),
            arranged: Cell::default(),
            drag: None,
            hint: None,
            lift: None,
            departing: Vec::new(),
            motion: Motion::from_env(),
            badge_until: None,
        }
    }
    fn tab(&self) -> &Canvas {
        &self.tabs[self.active]
    }
    // A standalone page always owns the full content area, independent of
    // sibling tabs. Use the same geometry for pointer dispatch and presentation.
    fn page_layout(&self, area: Rect) -> Vec<(Id, Rect)> {
        if self.tab().ids().nth(1).is_none() && self.panes[&self.id()].kind() == PaneKind::Browser {
            vec![(self.id(), area)]
        } else {
            self.tab().layout(area, self.gap)
        }
    }
    fn has_headers(&self, count: usize) -> bool {
        count > 1
            || (self.panes[&self.id()].kind() != PaneKind::Browser
                && self.vertical_tabs()
                && !self.tab().zoom)
    }
    fn tab_mut(&mut self) -> &mut Canvas {
        &mut self.tabs[self.active]
    }
    pub(super) fn id(&self) -> Id {
        self.tab().focused()
    }
    fn remove(&mut self, id: Id) -> bool {
        if self.tab_mut().remove(id) {
            return true;
        }
        if self.tabs.len() == 1 {
            return false;
        }
        let removed = self.tabs.remove(self.active);
        self.side.forget_tab(removed.key());
        if removed.pinned {
            self.persist();
        }
        self.active = self.active.min(self.tabs.len() - 1);
        true
    }
    fn extract(&mut self) {
        let id = self.id();
        if self.tab_mut().remove(id) {
            self.tabs.push(Tab::new(self.side.key(), id));
            self.active = self.tabs.len() - 1;
            self.side.visible = true;
        }
    }
    fn transfer(&mut self, to: usize) {
        if to == self.active || to >= self.tabs.len() {
            return;
        }
        let id = self.id();
        let old = self.active;
        let n = self.tabs.len();
        self.remove(id);
        self.active = to - usize::from(old < to && n != self.tabs.len());
        self.tab_mut().insert(id, Right);
    }
}

impl Window {
    pub(super) fn duration(&self) -> f32 {
        if self.engine.reduce_motion() {
            0.
        } else {
            self.ws.motion.seconds()
        }
    }
    pub(super) fn update_pages(&mut self, tx: &mut Tx) -> bool {
        let now = Instant::now();
        let hide = self.ws.side.hide_at.is_some_and(|t| t <= now)
            && self.ws.drag.is_none()
            && !self.ws.side.busy()
            && !self.editing;
        if hide {
            self.ws.side.hide_at = None;
            self.ws.side.visible = false;
        }
        self.ws.departing.retain(|&(id, deadline)| {
            if now < deadline {
                return true;
            }
            self.engine.close_pane(id);
            false
        });
        let mut dirty = self.ws.badge_until.is_some_and(|end| now >= end);
        if dirty {
            self.ws.badge_until = None;
        }
        let focused = self.ws.id();
        let area = self.ws.area.get();
        if self.ws.side.pending.contains(&focused) && area.w > 0. && area.h > 0. {
            self.select(tx);
            dirty = true;
        }
        for id in self.engine.changed_pages() {
            if self.ws.side.pending.contains(&id) {
                continue;
            }
            let Some(Pane::Browser(old)) = self.ws.panes.get_mut(&id) else {
                continue;
            };
            if let Some(nav) = self.engine.navigation(
                id,
                (self.initial.is_none() && !self.ws.side.restoring.contains(&id))
                    .then_some(old.as_ref()),
            ) {
                if self.ws.side.restoring.contains(&id) {
                    if nav.error.is_none() && (nav.url.is_empty() || nav.url == HOME) {
                        continue;
                    }
                    self.ws.side.restoring.remove(&id);
                }
                self.ws.side.session_dirty |= nav.url != old.url;
                // Only the focused toolbar displays load progress and navigation controls.
                dirty |= id == focused
                    || nav.url != old.url
                    || nav.title != old.title
                    || nav.icon != old.icon
                    || nav.error != old.error
                    || self.initial.is_some();
                if nav.url != old.url || nav.icon != old.icon || self.initial.is_some() {
                    self.engine.label(id, &domain(&nav), &nav.icon);
                    self.ws.side.icons.remove(&id);
                    if let Some((w, h, bytes)) = &nav.favicon {
                        self.ws
                            .side
                            .icons
                            .insert(id, sidebar::Favicon::new(*w, *h, bytes.clone()));
                    }
                }
                **old = nav;
            }
        }
        let id = self.ws.id();
        if self.initial.is_some() && self.engine.navigation(id, None).is_some() {
            // The first pump can precede AppKit’s first layout. A hidden 1×1
            // placeholder must never be the viewport seen by a site's scripts.
            let area = self.ws.area.get();
            if area.w <= 0. || area.h <= 0. {
                return true;
            }
            self.nav = self.ws.panes[&id].navigation().cloned().unwrap_or_default();
            self.sync_native_layout(false);
            let mut first = self.initial.take().unwrap();
            if first.is_empty() && !self.ws.prefs.startup.restore {
                first = self.next_link().unwrap_or_default();
            }
            self.restore_pins(self.ws.prefs.startup.restore, tx);
            self.incoming(tx);
            if first.is_empty()
                && self.ws.id() == 0
                && !self.ws.side.restoring.contains(&0)
                && self.focused_kind() == PaneKind::Browser
                && !self.editing
                && (self.nav.url.is_empty() || self.nav.url == HOME)
            {
                self.perform(Action::Address, tx);
            }
            if !first.is_empty() {
                if self.ws.prefs.startup.restore
                    && (!self.ws.side.restoring.is_empty() || !self.ws.side.pending.is_empty())
                    && let Ok(url) = destination(&first)
                {
                    self.create_tab(&url, None, String::new(), tx);
                } else {
                    self.submit(&first, tx);
                }
            }
            dirty = true;
        } else if self.ws.panes[&id]
            .navigation()
            .is_some_and(|nav| nav != &self.nav)
        {
            let was_blank = self.nav.url.is_empty() || self.nav.url == HOME;
            self.nav = self.ws.panes[&id].navigation().cloned().unwrap_or_default();
            // The first page focus depends on native layout. AppKit may coalesce
            // the draw while the shell is behind another window.
            if was_blank != (self.nav.url.is_empty() || self.nav.url == HOME) {
                self.sync_native_layout(false);
            }
            dirty = true;
        }
        dirty |= self.menu_links(tx);
        self.links(tx) || dirty || hide
    }
    pub(super) fn lifecycle(&mut self, now: Instant) {
        let ws = &mut self.ws;
        let save = ws.prefs.startup.memory_saver && !browser_engine::private_window();
        let track = save || ws.prefs.startup.suspend;
        if !track && !ws.tracking_idle && ws.frozen.is_empty() {
            return;
        }
        ws.tracking_idle = track;
        ws.frozen.retain(|id| ws.panes.contains_key(id));
        for (index, tab) in ws.tabs.iter_mut().enumerate() {
            let pause = if index == ws.active || !track {
                tab.inactive_since = None;
                tab.checked_at = None;
                false
            } else {
                let since = *tab.inactive_since.get_or_insert(now);
                ws.prefs.startup.suspend
                    && now.saturating_duration_since(since) >= Duration::from_secs(900)
            };
            if !pause && ws.frozen.is_empty() {
                continue;
            }
            for id in tab.ids() {
                if ws.side.pending.contains(&id) {
                    continue;
                }
                let Some(nav) = ws.panes[&id].navigation() else {
                    continue;
                };
                if pause == ws.frozen.contains(&id) {
                    continue;
                }
                if pause
                    && (nav.loading
                        || ws
                            .panes
                            .values()
                            .any(|pane| matches!(pane,Pane::Inspector{source} if *source==id)))
                {
                    continue;
                }
                if self.engine.set_frozen(id, pause) {
                    if pause {
                        ws.frozen.insert(id);
                    } else {
                        ws.frozen.remove(&id);
                    }
                }
            }
        }
        if save {
            self.trim_memory(now);
        } else {
            self.engine.cancel_unload();
        }
    }
    fn select(&mut self, _tx: &mut Tx) {
        self.ws.side.session_dirty = true;
        // A transfer can reveal a dormant sibling without focusing it.
        if !self.ws.side.pending.is_empty() {
            let pending: Vec<_> = self
                .ws
                .tab()
                .ids()
                .filter(|id| self.ws.side.pending.contains(id))
                .collect();
            for id in pending {
                self.materialize_restored(id);
            }
        }
        let now = Instant::now();
        self.ws.tabs[self.ws.active].last_selected = now;
        self.lifecycle(now);
        let id = self.ws.id();
        self.nav = self.ws.panes[&id].navigation().cloned().unwrap_or_default();
        self.ws.side.editor = Editor::Address;
        self.engine.hide_address();
        self.editing = false;
        // A newly selected browser can navigate before the next AppKit frame.
        // Establish its real viewport before Chromium runs any page scripts.
        if self.focused_kind() == PaneKind::Browser && self.nav.url.is_empty() {
            // The previous pane may have supplied a completely different toolbar.
            self.sync_native_layout(true);
        }
        self.engine.action(id, Action::Page);
    }
    fn split(&mut self, down: bool, url: &str, tx: &mut Tx) {
        self.insert_pane(Pane::browser(Navigation::default()), down, tx);
        let id = self.ws.id();
        if url.is_empty() || url == HOME {
            self.perform(Action::Address, tx);
        } else {
            self.engine.navigate(id, url);
        }
    }
    pub(super) fn focused_kind(&self) -> PaneKind {
        self.ws.panes[&self.ws.id()].kind()
    }
    pub(super) fn inspect(&mut self, tx: &mut Tx) {
        let source = self.ws.id();
        match self.focused_kind() {
            PaneKind::Inspector => {
                self.close(tx);
            }
            PaneKind::Browser => {
                if let Some(id) = self.ws.inspector_for(source) {
                    self.dismiss_tools(id);
                    self.select(tx);
                } else {
                    self.insert_pane(Pane::Inspector { source }, false, tx);
                }
            }
            PaneKind::Metal | PaneKind::Terminal | PaneKind::Agent => {}
        }
    }
    fn dismiss_tools(&mut self, id: Id) {
        let Some(Pane::Inspector { source }) = self.ws.panes.remove(&id) else {
            unreachable!()
        };
        if let Some(i) = self
            .ws
            .tabs
            .iter()
            .position(|tab| tab.ids().any(|v| v == id))
            && !self.ws.tabs[i].remove(id)
        {
            let removed = self.ws.tabs.remove(i);
            self.ws.side.forget_tab(removed.key());
            if self.ws.active >= i {
                self.ws.active = self.ws.active.saturating_sub(1);
            }
        }
        self.ws.floating.retain(|v| *v != id);
        self.engine.close_pane(id);
        if !self.ws.tabs.is_empty() && self.ws.tab().ids().any(|v| v == source) {
            self.ws.tab_mut().focus(source);
        }
    }
    fn close(&mut self, tx: &mut Tx) -> bool {
        if self.engine.job_running(self.ws.id()) {
            self.engine.confirm_job(self.ws.id(), false);
            return false;
        }
        if !self.remove_focused(tx, true) {
            return false;
        }
        self.select(tx);
        true
    }
    fn remove_focused(&mut self, tx: &mut Tx, animate: bool) -> bool {
        let id = self.ws.id();
        if self.focused_kind() == PaneKind::Inspector {
            self.dismiss_tools(id);
            if self.ws.tabs.is_empty() {
                tx.quit();
                return false;
            }
            return true;
        }
        if let Some(tools) = self.ws.inspector_for(id) {
            self.dismiss_tools(tools);
        }
        let snapshot = (self.ws.tab().ids().nth(1).is_none()).then(|| self.ws.snapshot());
        if !self.ws.remove(id) {
            self.request_quit(tx);
            return false;
        }
        self.ws.side.icons.remove(&id);
        self.ws.side.pending.remove(&id);
        self.ws.side.restoring.remove(&id);
        if let Some(Pane::Browser(nav)) = self.ws.panes.remove(&id) {
            self.ws
                .closed
                .push(snapshot.unwrap_or(Closed::Pane(nav.url)));
        }
        let duration = self.duration();
        if animate && duration > 0. {
            self.engine.depart(id);
            self.ws.departing.push((
                id,
                Instant::now() + Duration::from_secs_f32(duration * 0.65),
            ));
        } else {
            self.engine.close_pane(id);
        }
        true
    }
    fn detach(&mut self) {
        let id = self.ws.id();
        if self.ws.remove(id) {
            self.ws.floating.push(id);
            self.engine.float(id, true);
        }
    }
    pub(super) fn command(&mut self, code: i32, tx: &mut Tx) {
        let id = self.ws.id();
        let area = self.ws.area.get();
        let n = self.ws.tabs.len();
        match code {
            150 | 152..=154 | 158 | 163 if self.focused_kind() != PaneKind::Browser => return,
            150 => return self.engine.share_page(&self.nav.url, &self.nav.title),
            151 => {
                let tabs = self
                    .ws
                    .tabs
                    .iter()
                    .enumerate()
                    .map(|(i, tab)| {
                        serde_json::json!([
                            tab.key(),
                            self.ws.tab_title(tab),
                            i == self.ws.active,
                            self.engine.browser_identifier(tab.focused())
                        ])
                    })
                    .collect();
                return self.engine.tab_overview(
                    &serde_json::Value::Array(tabs),
                    browser_engine::private_window(),
                );
            }
            152 => return self.engine.page_menu(&self.nav.url),
            163 => return self.engine.save_page_pdf(id),
            153 => return self.engine.print_page(id),
            154 => return self.engine.reader(id),
            155 => return self.edit_bookmarks(tx),
            156 => return self.show_history(tx),
            157 => return self.show_reading_list(tx),
            158 => return self.add_reading_list(tx),
            159 => return self.toggle_favorites_bar(tx),
            160 => return self.engine.profile_picker(),
            161 => return self.engine.website_settings(),
            139..=143 if self.focused_kind() == PaneKind::Browser => {
                if self.editing {
                    self.perform(Action::Page, tx);
                }
                self.engine.find_on_page(id, code);
                return;
            }
            66 => return self.ws.git.show(&self.engine),
            65 if self.focused_kind() == PaneKind::Browser => return self.engine.privacy(id),
            57 | 63 | 64 if self.focused_kind() != PaneKind::Browser => return,
            57..=64 => return self.library_command(code, tx),
            33..=38 => return self.sidebar_command(code, tx),
            13 | 14 => return self.request_split(code == 14, tx),
            68 | 69 => return self.split(false, "", tx),
            74 => return self.engine.clear_surface(id),
            77..=79 => return self.engine.zoom_content(id, code),
            75 | 76 if self.ws.confirming_quit => {
                self.ws.confirming_quit = false;
                if code == 75 {
                    tx.quit();
                }
                return;
            }
            15 => {
                self.close(tx);
                return;
            }
            16 => {
                let tab = self.ws.tab_mut();
                tab.zoom = !tab.zoom;
                tab.overview = false;
                self.sync_native_layout(true);
            }
            17 => return self.reopen(tx),

            19 => self.ws.tab_mut().rotate(),
            20 => self.ws.tab_mut().equalize(),
            21 if self.focused_kind() == PaneKind::Browser => {
                return self.split(false, &self.nav.url.clone(), tx);
            }
            22 => self.ws.extract(),
            23 if n > 1 => self.ws.transfer((self.ws.active + n - 1) % n),
            24 => self.detach(),
            25 => {
                self.ws.motion = self.ws.motion.next();
                self.ws.badge_until = Some(Instant::now() + Duration::from_secs(1));
                return;
            }
            26 | 27 => {
                self.activate(self.ws.switch(code == 27), tx);
                return;
            }
            28 if !self.ws.vertical_tabs() => return self.tab_picker(),
            28 => {
                self.ws.side.visible = !self.ws.side.visible;
                self.ws.side.hide_at = None;
                return;
            }
            29 => return self.close_tab(self.ws.active, tx),
            30 => return self.request_quit(tx),
            40..=55 => {
                let gap = self.ws.gap;
                let dir = [Left, Right, Down, Up][code as usize % 4];
                let tab = self.ws.tab_mut();
                let to = tab.neighbor(dir);
                match code {
                    40..=43 => tab.focus(to),
                    44..=47 => tab.shift(dir),
                    48..=51 => tab.place(to, None),
                    _ => {
                        let (dx, dy) = match dir {
                            Left => (-40., 0.),
                            Right => (40., 0.),
                            Up => (0., -32.),
                            Down => (0., 32.),
                        };
                        tab.resize(id, dx, dy, area, gap);
                    }
                }
            }
            _ => return,
        }
        self.select(tx);
    }
    pub(super) fn preferences(&mut self, tx: &mut Tx) -> bool {
        let inspector = self.focused_kind() == PaneKind::Inspector;
        let changed = self.ws.prefs.poll(&self.engine, inspector, tx);
        self.ws.poll_git(&self.engine, changed);
        if !changed {
            return false;
        }
        let a = &self.ws.prefs.look;
        self.ws.gap = setting("ROAM_GAP", a.gap.into(), 4., 24.);
        self.ws.radius = setting("ROAM_RADIUS", a.radius.into(), 0., 24.) as i32;
        if std::env::var_os("ROAM_MOTION").is_none() {
            self.ws.motion = match a.motion.as_str() {
                "Fast" => Motion::Fast,
                "Off" => Motion::Off,
                _ => Motion::Normal,
            };
        }
        true
    }
    pub(super) fn input(&mut self, event: Input, tx: &mut Tx) -> bool {
        let Input { mut code, x, y } = event;
        if code == 162 {
            self.engine.go_to_history(self.ws.id(), x as usize);
            return true;
        }
        if (150..=161).contains(&code) || code == 163 {
            if self.editing {
                self.perform(Action::Page, tx);
            }
            self.command(code, tx);
            return true;
        }
        if (145..=148).contains(&code) {
            use browser_engine::ExtensionPage;
            self.engine.open_extensions(match code {
                145 => ExtensionPage::Manager,
                146 => ExtensionPage::Store,
                147 => ExtensionPage::Bitwarden,
                _ => ExtensionPage::SiteSettings,
            });
            return false;
        }
        if code == 144 {
            self.engine.find_on_page(x as Id, code);
            return false;
        }
        if (139..=143).contains(&code) {
            // Search controls carry the originating pane. A keyboard or palette
            // command acts on whichever pane has focus when dispatched.
            if y != 0. && x as Id != self.ws.id() {
                return false;
            }
            if code == 139 && self.focused_kind() == PaneKind::Terminal {
                self.terminal_event(111, self.ws.id(), tx);
            } else {
                self.command(code, tx);
            }
            return true;
        }
        // A context menu belongs to the clicked pane, even if another pane
        // still has keyboard focus. Ignore actions from a stale menu.
        if code == 132 {
            let id = x as Id;
            code = y as i32;
            if self.ws.floating.contains(&id) {
                if matches!(code, 77..=79) {
                    self.engine.zoom_content(id, code);
                    return true;
                }
                if matches!(code, 111 | 112) {
                    self.engine.terminal_action(id, code, "");
                    return true;
                }
                if code != 90 {
                    return false;
                }
            } else if !self.ws.tab().ids().any(|i| i == id) {
                return false;
            } else if id != self.ws.id() {
                self.ws.tab_mut().focus(id);
                self.select(tx);
            }
        }
        if matches!(code, 71 | 72 | 138) {
            self.replace_blank(code, tx);
            return true;
        }
        if (133..=137).contains(&code) {
            match code {
                133 => self.agent_split(false, "", tx),
                136 => self.engine.agent_command(self.ws.id(), code),
                _ if self.focused_kind() == PaneKind::Agent => {
                    self.engine.agent_command(self.ws.id(), code)
                }
                _ => {}
            }
            return true;
        }
        if (110..=131).contains(&code) {
            self.terminal_event(code, x as Id, tx);
            return true;
        }
        if code == 67 {
            self.perform(Action::Stop, tx);
            return true;
        }
        if code == 56 {
            self.engine.open_settings();
            return true;
        }
        // Escape, shortcuts and a new gesture cancel any in-flight drag.
        if code < 80 || matches!(code, 81 | 82 | 90) {
            self.ws.drag = None;
            self.ws.hint = None;
            if self.ws.lift.take().is_some() {
                self.sync_native_layout(false);
            }
        }
        if let Some(dirty) = self.side_input(code, x, y, tx) {
            return dirty;
        }
        if matches!(code, 32 | 39) {
            if let Some(value) = self.engine.address_text() {
                self.finish_editor(&value, code == 39, x as usize, tx);
            }
            return true;
        }
        if code == 31 {
            return true;
        }
        if let Some(a) = Engine::shortcut(code) {
            self.ws.side.editor = Editor::Address;
            self.perform(a, tx);
            return true;
        }
        if code < 80 {
            self.command(code, tx);
            return true;
        }
        let a = self.ws.area.get();
        let g = self.ws.gap;
        if code == 90 {
            let id = x as Id;
            if let Some(i) = self.ws.floating.iter().position(|p| *p == id) {
                self.ws.floating.remove(i);
                self.engine.float(id, false);
                self.ws.tab_mut().insert(id, Right);
                self.select(tx);
            }
            return true;
        }
        if code == 91 {
            self.ws.tab_mut().focus(x as Id);
            self.select(tx);
            return true;
        }
        if matches!(code, 83 | 84) && self.ws.drag.is_none() {
            return false;
        }
        let rects = self.ws.page_layout(a);
        let hit = rects.iter().copied().find(|(_, r)| r.contains(x, y));
        let id = self.ws.id();
        match code {
            81 | 82 => {
                self.ws.drag = None;
                if let Some((to, r)) = hit {
                    let grid = self.ws.tab().overview;
                    self.ws.tab_mut().focus(to);
                    self.ws.tab_mut().overview = false;
                    self.select(tx);
                    if !grid && self.ws.has_headers(rects.len()) && fits_header(r) && y < r.y + 31.
                    {
                        let right = r.x + r.w - x;
                        if right < 30. {
                            self.command(15, tx);
                        } else if right < 58. || code == 82 {
                            self.command(16, tx);
                        } else if right < 86. {
                            self.command(13, tx);
                        } else {
                            self.ws.drag = Some(Drag::Header(x, y));
                        }
                    }
                } else {
                    for (to, r) in rects {
                        let vertical = r.x + r.w < a.x + a.w - g - 0.1
                            && x >= r.x + r.w
                            && x <= r.x + r.w + g
                            && y >= r.y
                            && y <= r.y + r.h;
                        let horizontal = r.y + r.h < a.y + a.h - g - 0.1
                            && y >= r.y + r.h
                            && y <= r.y + r.h + g
                            && x >= r.x
                            && x <= r.x + r.w;
                        if vertical || horizontal {
                            if code == 82 {
                                self.command(20, tx);
                            } else {
                                self.ws.drag = Some(Drag::Divider(to, vertical, x, y));
                            }
                            break;
                        }
                    }
                }
            }
            83 | 84 => {
                let lifted = self.ws.lift.is_some();
                if code == 84 {
                    self.ws.lift = None;
                }
                let drag = self.ws.drag.take();
                self.ws.hint = None;
                match drag {
                    Some(Drag::Divider(to, vertical, px, py)) => {
                        self.ws.tab_mut().resize(
                            to,
                            if vertical { x - px } else { 0. },
                            if vertical { 0. } else { y - py },
                            a,
                            g,
                        );
                        if code == 83 {
                            self.ws.drag = Some(Drag::Divider(to, vertical, x, y));
                        }
                    }
                    Some(Drag::Header(px, py)) => {
                        if code == 83 {
                            self.ws.drag = drag;
                            if (x - px).hypot(y - py) > 5. || self.ws.lift.is_some() {
                                self.ws.lift = Some((x - px, y - py));
                            } else {
                                return false;
                            }
                            if let Some((to, r)) = hit
                                && to != id
                            {
                                self.ws.hint = Some((
                                    to,
                                    match r.edge(x, y) {
                                        Some(Left) => 1,
                                        Some(Right) => 2,
                                        Some(Up) => 3,
                                        Some(Down) => 4,
                                        None => 5,
                                    },
                                ));
                            }
                        } else if (x - px).hypot(y - py) > 5. {
                            if x < 0. || y < 0. || x > a.w + self.ws.rail_width() || y > a.y + a.h {
                                self.detach();
                            } else if (x < a.x || x >= a.x + a.w) && y >= a.y {
                                self.pane_drop(x, y);
                            } else if let Some((to, r)) = hit {
                                self.ws.tab_mut().place(to, r.edge(x, y));
                            }
                            self.select(tx);
                        }
                    }
                    _ => {}
                }
                if lifted != self.ws.lift.is_some() {
                    self.sync_native_layout(false);
                }
            }
            _ => return false,
        }
        true
    }
    pub(super) fn tiles(&self, root: &objc2_app_kit::NSView, w: f32, h: f32, top: f32) {
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSBox, NSBoxType, NSTextField, NSTitlePosition};
        use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

        // This view is a dedicated flipped decoration layer below the native
        // pane hosts. Its children can be replaced without affecting them.
        for child in root.subviews().to_vec() {
            child.removeFromSuperview();
        }
        let mtm = MainThreadMarker::new().expect("tile decorations require the main thread");
        let rect = |x: f32, y: f32, width: f32, height: f32| {
            NSRect::new(
                NSPoint::new(x.into(), y.into()),
                NSSize::new(width.into(), height.into()),
            )
        };
        let box_at =
            |frame, fill: preferences::Color, radius: f32, border: Option<preferences::Color>| {
                let view = NSBox::initWithFrame(mtm.alloc(), frame);
                view.setBoxType(NSBoxType::Custom);
                view.setTitlePosition(NSTitlePosition::NoTitle);
                view.setFillColor(&fill.ns());
                view.setCornerRadius(radius.into());
                view.setBorderWidth(if border.is_some() { 1. } else { 0. });
                if let Some(border) = border {
                    view.setBorderColor(&border.ns());
                }
                root.addSubview(&view);
            };

        let ws = &self.ws;
        let tab = ws.tab();
        let theme = ws.prefs.theme();
        let width = ws.sidebar_width(w);
        ws.side.measured.set(width);
        let area = Rect {
            x: if ws.side.right() { 0. } else { width },
            y: top,
            w: w - width,
            h: h - top,
        };
        ws.area.set(area);
        self.engine.canvas(
            width,
            ws.chrome_height(),
            ws.side.right(),
            ws.side.hover() && ws.vertical_tabs(),
            self.duration(),
        );

        if ws.badge_until.is_some() && w > 630. {
            let name = if self.engine.reduce_motion() {
                "Reduce Motion".to_string()
            } else {
                format!("Motion · {:?}", ws.motion)
            };
            box_at(rect(w - 349., 11., 130., 30.), theme.control_off, 8., None);
            let label = NSTextField::labelWithString(&NSString::from_str(&name), mtm);
            label.setFont(Some(&ws.prefs.font(13.)));
            label.setTextColor(Some(&theme.text.ns()));
            label.setFrame(rect(w - 349., 17., 130., 20.));
            // NSTextAlignmentCenter is represented by 1.
            label.setAlignment(objc2_app_kit::NSTextAlignment(1));
            root.addSubview(&label);
        }

        let rects = ws.page_layout(area);
        if let Some(Drag::Divider(to, vertical, _, _)) = ws.drag
            && let Some((_, r)) = rects.iter().find(|(i, _)| *i == to)
        {
            let (x, y, width, height) = if vertical {
                (
                    r.x + r.w + ws.gap * 0.5 - 1.5,
                    top + ws.gap,
                    3.,
                    area.h - 2. * ws.gap,
                )
            } else {
                (r.x, r.y + r.h + ws.gap * 0.5 - 1.5, r.w, 3.)
            };
            box_at(rect(x, y, width, height), ws.prefs.accent(), 1.5, None);
        }
        if matches!(ws.drag, Some(Drag::Header(..)))
            && ws.lift.is_some()
            && let Some((_, r)) = rects.iter().find(|(id, _)| *id == tab.focused())
        {
            box_at(
                rect(r.x, r.y, r.w, r.h),
                theme.control_off,
                ws.radius as f32,
                Some(ws.prefs.accent().alpha(0.35)),
            );
        }
        self.arrange_native_tiles(&rects);
    }

    // A native transition must start with the input event even if AppKit
    // coalesces the background draw. Subsequent pointer motion uses tiles().
    fn sync_native_layout(&self, toolbar: bool) {
        let area = self.ws.area.get();
        if area.w <= 0. || area.h <= 0. {
            return;
        }
        // The last measured bounds may still include the previous tab bar.
        let width = area.w + self.ws.rail_width();
        let rail = self.ws.sidebar_width(width);
        let top = self.ws.chrome_height() + if self.nav.error.is_some() { 34. } else { 0. };
        let area = Rect {
            x: if self.ws.side.right() { 0. } else { rail },
            y: top,
            w: width - rail,
            h: area.y + area.h - top,
        };
        self.engine.canvas(
            rail,
            self.ws.chrome_height(),
            self.ws.side.right(),
            self.ws.side.hover() && self.ws.vertical_tabs(),
            self.duration(),
        );
        self.arrange_native_tiles(&self.ws.page_layout(area));
        if toolbar {
            self.toolbar(area.w + rail);
        }
    }

    fn arrange_native_tiles(&self, rects: &[(Id, Rect)]) {
        let ws = &self.ws;
        let tab = ws.tab();
        let header = ws.has_headers(rects.len());
        let mut layout = BTreeMap::new();
        let mut previous = ws.arranged.take();
        for id in previous.drain(..) {
            layout.insert(id, None);
        }
        for &(id, rect) in rects {
            layout.insert(id, Some(rect));
            previous.push(id);
        }
        for &id in &ws.floating {
            layout.entry(id).or_default();
            previous.push(id);
        }
        ws.arranged.set(previous);
        for (id, pos) in layout {
            let Some(pane) = ws.panes.get(&id) else {
                continue;
            };
            let mut r = pos.unwrap_or_default();
            let grip = if id == tab.focused()
                && let (Some(Drag::Header(px, py)), Some((dx, dy))) = (ws.drag, ws.lift)
            {
                let grip = [px - r.x, py - r.y];
                r.x += dx;
                r.y += dy;
                Some(grip)
            } else {
                None
            };
            let blank = pane
                .navigation()
                .is_some_and(|nav| nav.url.is_empty() || nav.url == HOME);
            self.engine.arrange(
                id,
                &Tile {
                    rect: [r.x, r.y, r.w, r.h],
                    selected: tab.focused() == id,
                    grip,
                    resizing: matches!(ws.drag, Some(Drag::Divider(..))),
                    hidden: pos.is_none() || (blank && self.uses_start_page()),
                    blank,
                    overview: tab.overview,
                    header: header && fits_header(r),
                    radius: ws.radius,
                    hint: ws.hint.filter(|(to, _)| *to == id).map_or(0, |(_, k)| k),
                },
            );
        }
    }
    pub(super) fn zoomed(&self) -> bool {
        self.ws.tab().zoom
    }
    pub(super) fn unzoom(&mut self, tx: &mut Tx) {
        if self.zoomed() {
            self.command(16, tx);
        }
    }
    pub(super) fn uses_start_page(&self) -> bool {
        let tab = &self.ws.tabs[self.ws.active];
        tab.dial_pane != Some(tab.focused()) && (tab.zoom || tab.ids().nth(1).is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn motion_cycle_preserves_the_default() {
        let default = Motion::Normal;
        assert!(default.seconds() > default.next().seconds());
        assert_eq!(default.next().next().seconds(), 0.);
        assert_eq!(default.next().next().next(), default);
    }
}
mod check;
mod check_agent;
pub(super) use check::Check;
