use super::*;
use browser_engine::{Input, Tile};
use multiplexer::{Canvas, Direction::*, Id, Rect};
use std::{cell::Cell, collections::BTreeMap, time::Instant};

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
    floating: Vec<Id>,
    pages: BTreeMap<Id, Navigation>,
    width: f32,
    gap: f32,
    radius: i32,
    rail: bool,
    area: Cell<Rect>,
    last_width: f32,
    drag: Option<Drag>,
    hint: Option<(Id, i32)>,
    motion: usize,
    last: Instant,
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
        let width = setting("PLY_WIDTH", 578., 240., 2400.);
        Self {
            tabs: vec![Canvas::new(0, width)],
            active: 0,
            next: 1,
            closed: vec![],
            floating: vec![],
            pages: BTreeMap::from([(0, Navigation::default())]),
            width,
            gap: setting("PLY_GAP", 8., 4., 24.),
            radius: setting("PLY_RADIUS", 10., 0., 24.) as i32,
            rail: false,
            area: Cell::new(Rect::default()),
            last_width: 0.,
            drag: None,
            hint: None,
            motion: match std::env::var("PLY_MOTION").as_deref() {
                Ok("fast") => 1,
                Ok("off") => 2,
                _ => 0,
            },
            last: Instant::now(),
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
    fn reveal(&mut self) {
        let w = self.area.get().w;
        let g = self.gap;
        self.tab_mut().reveal(w, g);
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
            self.tabs.push(Canvas::new(id, self.width));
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
    fn tick(&mut self) -> bool {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32();
        self.last = now;
        let w = self.area.get().w;
        if w != self.last_width {
            self.last_width = w;
            self.reveal();
        }
        let factor = match self.motion {
            0 => 1. - (-17. * dt).exp(),
            1 => 1. - (-35. * dt).exp(),
            _ => 1.,
        };
        self.tab_mut().tick(factor)
    }
}

impl Window {
    pub(super) fn update_pages(&mut self, tx: &mut Tx) -> bool {
        let mut dirty = self.ws.tick();
        for (&id, old) in &mut self.ws.pages {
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
            if first.is_empty() {
                self.perform(Action::Address, tx);
            } else {
                self.field = TextEdit::new(&first);
                self.submit(tx);
            }
            dirty = true;
        } else if self.nav != self.ws.pages[&id] {
            let moved = self.nav.url != self.ws.pages[&id].url;
            self.nav.clone_from(&self.ws.pages[&id]);
            if moved && !self.editing {
                self.restore();
            }
            dirty = true;
        }
        dirty
    }
    fn select(&mut self, tx: &mut Tx, reveal: bool) {
        if reveal {
            self.ws.reveal();
        }
        let id = self.ws.id();
        self.nav.clone_from(&self.ws.pages[&id]);
        self.restore();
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
        self.select(tx, true);
        if url.is_empty() || url == HOME {
            self.perform(Action::Address, tx);
        } else {
            self.engine.navigate(id, url);
        }
    }
    fn close(&mut self, tx: &mut Tx) -> bool {
        let id = self.ws.id();
        if !self.ws.remove(id) {
            tx.quit();
            return false;
        }
        self.ws.closed.push(self.ws.pages.remove(&id).unwrap().url);
        self.engine.close_page(id);
        self.select(tx, true);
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
            21 => return self.split(false, &self.nav.url.clone(), tx),
            22 => self.ws.extract(),
            23 if n > 1 => self.ws.transfer((self.ws.active + n - 1) % n),
            24 => self.detach(),
            25 => {
                self.ws.motion = (self.ws.motion + 1) % 3;
                return;
            }
            26 | 27 => {
                self.ws.active = (self.ws.active + if code == 26 { n - 1 } else { 1 }) % n;
                self.select(tx, false);
                return;
            }
            28 => {
                self.ws.rail = !self.ws.rail;
                return;
            }
            29 => {
                let count = self.ws.tab().ids().count();
                for _ in 0..count {
                    if !self.close(tx) {
                        break;
                    }
                }
                return;
            }
            30 => tx.quit(),
            40..=55 => {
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
                        tab.resize(id, dx, dy, area.h);
                    }
                }
            }
            _ => return,
        }
        self.select(tx, true);
    }
    pub(super) fn input(&mut self, event: Input, tx: &mut Tx) -> bool {
        let Input { code, x, y } = event;
        if code < 80 {
            self.ws.drag = None;
            self.ws.hint = None;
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
                self.select(tx, true);
            }
            return true;
        }
        if code == 85 {
            if !self.ws.tab().zoom && !self.ws.tab().overview {
                self.ws.tab_mut().scroll(x, a.w, g);
            }
            return true;
        }
        if code == 80
            && (x < a.x
                || y < a.y
                || self.editing
                || self.ws.tab().overview
                || self.ws.drag.is_some())
        {
            return false;
        }
        if matches!(code, 83 | 84) && self.ws.drag.is_none() {
            return false;
        }
        let rects = self.ws.tab().layout(a, g);
        let hit = rects.iter().copied().find(|(_, r)| r.contains(x, y));
        let id = self.ws.id();
        match code {
            80 => {
                if let Some((to, _)) = hit
                    && to != id
                {
                    self.ws.tab_mut().focus(to);
                    self.select(tx, false);
                    return true;
                }
                return false;
            }
            81 | 82 => {
                self.ws.drag = None;
                if x < a.x && y >= a.y {
                    let i = ((y - a.y) / 42.) as usize;
                    if i < self.ws.tabs.len() {
                        self.ws.active = i;
                        self.select(tx, false);
                    }
                    return true;
                }
                if let Some((to, r)) = hit {
                    let grid = self.ws.tab().overview;
                    self.ws.tab_mut().focus(to);
                    self.ws.tab_mut().overview = false;
                    self.select(tx, grid);
                    if !grid
                        && (rects.len() > 1 || (self.ws.tabs.len() > 1 && !self.ws.tab().zoom))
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
                        let vertical =
                            x >= r.x + r.w && x <= r.x + r.w + g && y >= r.y && y <= r.y + r.h;
                        let horizontal =
                            y >= r.y + r.h && y <= r.y + r.h + g && x >= r.x && x <= r.x + r.w;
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
                let drag = self.ws.drag.take();
                self.ws.hint = None;
                match drag {
                    Some(Drag::Divider(to, vertical, px, py)) => {
                        self.ws.tab_mut().resize(
                            to,
                            if vertical { x - px } else { 0. },
                            if vertical { 0. } else { y - py },
                            a.h,
                        );
                        if code == 83 {
                            self.ws.drag = Some(Drag::Divider(to, vertical, x, y));
                        }
                    }
                    Some(Drag::Header(px, py)) => {
                        if code == 83 {
                            self.ws.drag = drag;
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
                            self.select(tx, true);
                        }
                    }
                    _ => {}
                }
            }
            _ => return false,
        }
        true
    }
    pub(super) fn tiles(&self, mut root: El, w: f32, h: f32, top: f32) -> El {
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
        self.engine.canvas(left);
        if ws.rail {
            for (i, t) in ws.tabs.iter().enumerate() {
                let name: String = domain(&ws.pages[&t.focused()]).chars().take(14).collect();
                root = root.child(
                    el().absolute(6., top + 42. * i as f32)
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
                    .absolute(14., top + 42. * ws.tabs.len() as f32 + 10.)
                    .color(theme.text_secondary),
            );
        }
        let rects = tab.layout(area, ws.gap);
        let header = rects.len() > 1 || (ws.tabs.len() > 1 && !tab.zoom);
        for (&id, nav) in &ws.pages {
            let pos = rects.iter().find(|(i, _)| *i == id);
            let r = pos.map(|p| p.1).unwrap_or_default();
            let blank = nav.url.is_empty() || nav.url == HOME;
            self.engine.arrange(
                id,
                &Tile {
                    rect: [r.x, r.y, r.w, r.h],
                    selected: tab.focused() == id,
                    hidden: pos.is_none() || (!header && blank),
                    blank,
                    overview: tab.overview,
                    header,
                    radius: ws.radius,
                    hint: ws.hint.filter(|(to, _)| *to == id).map_or(0, |(_, k)| k),
                },
            );
        }
        root
    }
    pub(super) fn single(&self) -> bool {
        self.ws.tab().zoom || (self.ws.tabs.len() == 1 && self.ws.tab().ids().nth(1).is_none())
    }
}

mod check;
pub(super) use check::Check;
