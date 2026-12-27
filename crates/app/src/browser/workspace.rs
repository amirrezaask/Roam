use super::*;
use browser_engine::{Input, Tile};
use multiplexer::{Canvas, Direction::*, Id, Rect};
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
        match std::env::var("PLY_MOTION").as_deref() {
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
    tabs: Vec<Canvas>,
    active: usize,
    next: Id,
    closed: Vec<String>,
    inspectors: BTreeMap<Id, Id>,
    floating: Vec<Id>,
    pages: BTreeMap<Id, Navigation>,
    gap: f32,
    radius: i32,
    rail: bool,
    area: Cell<Rect>,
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
    pub(super) fn new() -> Self {
        Self {
            tabs: vec![Canvas::new(0)],
            active: 0,
            next: 1,
            closed: vec![],
            inspectors: BTreeMap::new(),
            floating: vec![],
            pages: BTreeMap::from([(0, Navigation::default())]),
            gap: setting("PLY_GAP", 8., 4., 24.),
            radius: setting("PLY_RADIUS", 10., 0., 24.) as i32,
            rail: false,
            area: Cell::new(Rect::default()),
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
        self.tabs.remove(self.active);
        self.active = self.active.min(self.tabs.len() - 1);
        true
    }
    fn extract(&mut self) {
        let id = self.id();
        if self.tab_mut().remove(id) {
            self.tabs.push(Canvas::new(id));
            self.active = self.tabs.len() - 1;
            self.rail = true;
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
        self.ws.departing.retain(|&(id, deadline)| {
            if now < deadline {
                return true;
            }
            self.engine.close_page(id);
            false
        });
        let mut dirty = self.ws.badge_until.is_some_and(|end| now >= end);
        if dirty {
            self.ws.badge_until = None;
        }
        for (&id, old) in &mut self.ws.pages {
            if self.ws.inspectors.contains_key(&id) {
                continue;
            }
            if let Some(nav) = self
                .engine
                .navigation(id, self.initial.is_none().then_some(old))
            {
                if nav.url != old.url || nav.icon != old.icon || self.initial.is_some() {
                    self.engine.label(id, &domain(&nav), &nav.icon);
                }
                *old = nav;
                dirty = true;
            }
        }
        let id = self.ws.id();
        if self.initial.is_some() && self.engine.navigation(id, None).is_some() {
            self.nav.clone_from(&self.ws.pages[&id]);
            let first = self.initial.take().unwrap();
            if !first.is_empty() {
                self.submit(&first, tx);
            }
            dirty = true;
        } else if self.nav != self.ws.pages[&id] {
            self.nav.clone_from(&self.ws.pages[&id]);
            dirty = true;
        }
        dirty
    }
    fn select(&mut self, tx: &mut Tx) {
        let id = self.ws.id();
        self.nav.clone_from(&self.ws.pages[&id]);
        self.engine.hide_address();
        self.editing = false;
        tx.blur();
        self.engine.action(id, Action::Page);
    }
    fn split(&mut self, down: bool, url: &str, tx: &mut Tx) {
        let id = self.ws.next;
        self.ws.next += 1;
        self.engine.open_web_page(id);
        self.ws.pages.insert(id, Navigation::default());
        self.engine.label(id, "New pane", &[]);
        self.ws
            .tab_mut()
            .insert(id, if down { Down } else { Right });
        self.select(tx);
        if !url.is_empty() && url != HOME {
            self.engine.navigate(id, url);
        }
    }
    pub(super) fn focused_kind(&self) -> PaneKind {
        if self.ws.inspectors.contains_key(&self.ws.id()) {
            PaneKind::Inspector
        } else {
            PaneKind::Browser
        }
    }
    pub(super) fn inspect(&mut self, tx: &mut Tx) {
        let source = self.ws.id();
        if self.focused_kind() == PaneKind::Inspector {
            self.close(tx);
            return;
        }
        if let Some((&id, _)) = self.ws.inspectors.iter().find(|&(_, v)| *v == source) {
            self.dismiss_tools(id);
            self.select(tx);
            return;
        }
        let id = self.ws.next;
        if !self.engine.inspect(source, id) {
            return;
        }
        self.ws.next += 1;
        self.ws.inspectors.insert(id, source);
        self.ws.pages.insert(id, Navigation::default());
        self.engine.label(id, "Developer Tools", &[]);
        self.ws.tab_mut().insert(id, Right);
        self.select(tx);
    }
    fn dismiss_tools(&mut self, id: Id) {
        let source = self.ws.inspectors.remove(&id).unwrap();
        if let Some(i) = self
            .ws
            .tabs
            .iter()
            .position(|tab| tab.ids().any(|v| v == id))
            && !self.ws.tabs[i].remove(id)
        {
            self.ws.tabs.remove(i);
            if self.ws.active >= i {
                self.ws.active = self.ws.active.saturating_sub(1);
            }
        }
        self.ws.floating.retain(|v| *v != id);
        self.ws.pages.remove(&id);
        self.engine.close_page(id);
        if !self.ws.tabs.is_empty() && self.ws.tab().ids().any(|v| v == source) {
            self.ws.tab_mut().focus(source);
        }
    }
    fn close(&mut self, tx: &mut Tx) -> bool {
        let id = self.ws.id();
        if self.focused_kind() == PaneKind::Inspector {
            self.dismiss_tools(id);
            if self.ws.tabs.is_empty() {
                tx.quit();
                return false;
            }
            self.select(tx);
            return true;
        }
        if let Some((&tools, _)) = self.ws.inspectors.iter().find(|&(_, v)| *v == id) {
            self.dismiss_tools(tools);
        }
        if !self.ws.remove(id) {
            tx.quit();
            return false;
        }
        self.ws.closed.push(self.ws.pages.remove(&id).unwrap().url);
        let duration = self.duration();
        if duration > 0. {
            self.engine.depart(id);
            self.ws.departing.push((
                id,
                Instant::now() + Duration::from_secs_f32(duration * 0.65),
            ));
        } else {
            self.engine.close_page(id);
        }
        self.select(tx);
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
            13 | 14 => return self.split(code == 14, "", tx),
            15 => {
                self.close(tx);
                return;
            }
            16 => {
                let tab = self.ws.tab_mut();
                tab.zoom = !tab.zoom;
                tab.overview = false;
            }
            17 => {
                if let Some(url) = self.ws.closed.pop() {
                    self.split(false, &url, tx);
                }
                return;
            }
            18 => {
                let tab = self.ws.tab_mut();
                tab.overview = !tab.overview;
                tab.zoom = false;
            }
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
                self.ws.active = (self.ws.active + if code == 26 { n - 1 } else { 1 }) % n;
                self.select(tx);
                return;
            }
            28 => {
                self.ws.rail = !self.ws.rail;
                return;
            }
            29 => {
                let members: Vec<_> = self.ws.tab().ids().collect();
                while members.contains(&self.ws.id()) {
                    if !self.close(tx) {
                        break;
                    }
                }
                return;
            }
            30 => tx.quit(),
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
    pub(super) fn input(&mut self, event: Input, tx: &mut Tx) -> bool {
        let Input { code, x, y } = event;
        // Escape, shortcuts and a new gesture cancel any in-flight drag.
        if code < 80 || matches!(code, 81 | 82 | 90) {
            self.ws.drag = None;
            self.ws.lift = None;
            self.ws.hint = None;
        }
        if code == 32 {
            if let Some(value) = self.engine.address_text() {
                self.submit(&value, tx);
            }
            return true;
        }
        if code == 31 {
            return true;
        }
        if let Some(a) = Engine::shortcut(code) {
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
        let rects = self.ws.tab().layout(a, g);
        let hit = rects.iter().copied().find(|(_, r)| r.contains(x, y));
        let id = self.ws.id();
        match code {
            81 | 82 => {
                self.ws.drag = None;
                if x < a.x && y >= a.y {
                    let i = ((y - a.y) / 42.) as usize;
                    if i < self.ws.tabs.len() {
                        self.ws.active = i;
                        self.select(tx);
                    }
                    return true;
                }
                if let Some((to, r)) = hit {
                    let grid = self.ws.tab().overview;
                    self.ws.tab_mut().focus(to);
                    self.ws.tab_mut().overview = false;
                    self.select(tx);
                    if !grid
                        && (rects.len() > 1 || (self.ws.tabs.len() > 1 && !self.ws.tab().zoom))
                        && fits_header(r)
                        && y < r.y + 31.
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
                            if x < 0. || y < 0. || x > a.x + a.w || y > a.y + a.h {
                                self.detach();
                            } else if x < a.x && y >= a.y {
                                let index = ((y - a.y) / 42.) as usize;
                                if index < self.ws.tabs.len() {
                                    self.ws.transfer(index);
                                } else {
                                    self.ws.extract();
                                }
                            } else if let Some((to, r)) = hit {
                                self.ws.tab_mut().place(to, r.edge(x, y));
                            }
                            self.select(tx);
                        }
                    }
                    _ => {}
                }
            }
            _ => return false,
        }
        true
    }
    pub(super) fn tiles(&self, mut root: El, w: f32, h: f32, top: f32, d: f32) -> El {
        let ws = &self.ws;
        let tab = ws.tab();
        let theme = tok::theme(true);
        let left = if ws.rail { 148. } else { 0. };
        let area = Rect {
            x: left,
            y: top,
            w: w - left,
            h: h - top,
        };
        ws.area.set(area);
        self.engine.canvas(left, d);
        if ws.badge_until.is_some() && w > 630. {
            let name = if self.engine.reduce_motion() {
                "Reduce Motion".to_string()
            } else {
                format!("Motion · {:?}", ws.motion)
            };
            root = root.child(
                el().key("motion-mode")
                    .absolute(w - 349., 11.)
                    .size(130., 30.)
                    .radius(8.)
                    .fill(theme.control_off)
                    .center()
                    .transition(rune::Transition::opacity())
                    .transition_motion(ease(d), ease(d))
                    .child(text(name).font(tok::type_::BODY).color(theme.text)),
            );
        }
        if ws.rail {
            for (i, t) in ws.tabs.iter().enumerate() {
                let name: String = if ws.inspectors.contains_key(&t.focused()) {
                    "Developer Tools".into()
                } else {
                    domain(&ws.pages[&t.focused()]).chars().take(14).collect()
                };
                root = root.child(
                    el().key(format!("tab-{i}"))
                        .transition(
                            rune::Transition::move_edge(rune::Edge::Leading)
                                .combined(rune::Transition::opacity()),
                        )
                        .transition_motion(ease(d), ease(d * 0.7))
                        .motion(if d > 0. {
                            rune::Spring::new(d, 0.)
                        } else {
                            rune::Spring::NONE
                        })
                        .absolute(6., top + 42. * i as f32)
                        .size(left - 12., 38.)
                        .radius(8.)
                        .center()
                        .fill(if i == ws.active {
                            theme.control_off
                        } else {
                            theme.bg
                        })
                        .child(
                            text(format!("{}   {}", name, t.ids().count()))
                                .font(tok::type_::BODY)
                                .color(theme.text),
                        ),
                );
            }
            root = root.child(
                text("Drop for new tab")
                    .key("drop-tab")
                    .transition(rune::Transition::opacity())
                    .transition_motion(ease(d), ease(d * 0.5))
                    .absolute(14., top + 42. * ws.tabs.len() as f32 + 10.)
                    .color(theme.text_secondary),
            );
        }
        let rects = tab.layout(area, ws.gap);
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
            root = root.child(
                el().key("active-divider")
                    .absolute(x, y)
                    .size(width, height)
                    .fill(tok::accent(0, true))
                    .radius(1.5)
                    .transition(rune::Transition::opacity())
                    .transition_motion(ease(d * 0.3), ease(d * 0.75)),
            );
        }
        let header = rects.len() > 1 || (ws.tabs.len() > 1 && !tab.zoom);
        for (&id, nav) in &ws.pages {
            let pos = rects.iter().find(|(i, _)| *i == id);
            let mut r = pos.map(|p| p.1).unwrap_or_default();
            let grip = if id == tab.focused()
                && let (Some(Drag::Header(px, py)), Some((dx, dy))) = (ws.drag, ws.lift)
            {
                root = root.child(
                    el().key("drag-origin")
                        .absolute(r.x, r.y)
                        .size(r.w, r.h)
                        .radius(ws.radius as f32)
                        .fill(theme.control_off)
                        .border(1., tok::accent(0, true).alpha(0.35))
                        .transition(rune::Transition::opacity())
                        .transition_motion(ease(d * 0.4), ease(d * 0.55)),
                );
                let grip = [px - r.x, py - r.y];
                r.x += dx;
                r.y += dy;
                Some(grip)
            } else {
                None
            };
            let blank = !ws.inspectors.contains_key(&id) && (nav.url.is_empty() || nav.url == HOME);
            self.engine.arrange(
                id,
                &Tile {
                    rect: [r.x, r.y, r.w, r.h],
                    selected: tab.focused() == id,
                    grip,
                    resizing: matches!(ws.drag, Some(Drag::Divider(..))),
                    hidden: pos.is_none() || (!header && blank),
                    blank,
                    overview: tab.overview,
                    header: header && fits_header(r),
                    radius: ws.radius,
                    hint: ws.hint.filter(|(to, _)| *to == id).map_or(0, |(_, k)| k),
                },
            );
        }
        root
    }
    pub(super) fn zoomed(&self) -> bool {
        self.ws.tab().zoom
    }
    pub(super) fn unzoom(&mut self, tx: &mut Tx) {
        if self.zoomed() {
            self.command(16, tx);
        }
    }
    pub(super) fn single(&self) -> bool {
        self.ws.tab().zoom || (self.ws.tabs.len() == 1 && self.ws.tab().ids().nth(1).is_none())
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
pub(super) use check::Check;
