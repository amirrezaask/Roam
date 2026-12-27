//! Layout slots own dimensions. Moving a pane only moves its stable identifier.
pub type Id = usize;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}
use Direction::*;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rect {
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn edge(self, x: f32, y: f32) -> Option<Direction> {
        let u = (x - self.x) / self.w;
        let v = (y - self.y) / self.h;
        [(u, Left), (1. - u, Right), (v, Up), (1. - v, Down)]
            .into_iter()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .filter(|a| a.0 < 0.24)
            .map(|a| a.1)
    }
}
#[derive(Debug)]
struct Slot {
    id: Id,
    weight: f32,
}
#[derive(Debug)]
struct Column {
    rows: Vec<Slot>,
    width: f32,
}
#[derive(Debug)]
pub struct Canvas {
    cols: Vec<Column>,
    focus: Id,
    width: f32,
    pub zoom: bool,
    pub overview: bool,
    pub offset: f32,
    target: f32,
}
impl Canvas {
    pub fn new(id: Id, width: f32) -> Self {
        Self {
            cols: vec![Column {
                width,
                rows: vec![Slot { id, weight: 1. }],
            }],
            width,
            focus: id,
            zoom: false,
            overview: false,
            offset: 0.,
            target: 0.,
        }
    }
    pub fn focused(&self) -> Id {
        self.focus
    }
    pub fn ids(&self) -> impl Iterator<Item = Id> + '_ {
        self.cols.iter().flat_map(|c| c.rows.iter().map(|s| s.id))
    }
    fn pos(&self, id: Id) -> (usize, usize) {
        self.cols
            .iter()
            .enumerate()
            .find_map(|(i, c)| c.rows.iter().position(|s| s.id == id).map(|j| (i, j)))
            .expect("pane belongs to canvas")
    }
    pub fn focus(&mut self, id: Id) {
        if self.ids().any(|i| i == id) {
            self.focus = id;
        }
    }
    pub fn neighbor(&self, d: Direction) -> Id {
        let (i, j) = self.pos(self.focus);
        let n = self.cols.len();
        let m = self.cols[i].rows.len();
        let (x, y) = match d {
            Left => ((i + n - 1) % n, j),
            Right => ((i + 1) % n, j),
            Up => (i, (j + m - 1) % m),
            Down => (i, (j + 1) % m),
        };
        let rows = &self.cols[x].rows;
        rows[y.min(rows.len() - 1)].id
    }
    pub fn insert(&mut self, id: Id, d: Direction) {
        let (i, j) = self.pos(self.focus);
        let slot = Slot { id, weight: 1. };
        match d {
            Left | Right => self.cols.insert(
                i + usize::from(d == Right),
                Column {
                    width: self.width,
                    rows: vec![slot],
                },
            ),
            Up | Down => self.cols[i].rows.insert(j + usize::from(d == Down), slot),
        }
        self.focus = id;
        self.zoom = false;
        self.overview = false;
    }
    // The caller removes a one-pane canvas as a whole.
    pub fn remove(&mut self, id: Id) -> bool {
        if self.ids().nth(1).is_none() {
            return false;
        }
        let (i, j) = self.pos(id);
        self.cols[i].rows.remove(j);
        if self.cols[i].rows.is_empty() {
            self.cols.remove(i);
        }
        if self.focus == id {
            let rows = &self.cols[i.min(self.cols.len() - 1)].rows;
            self.focus = rows[j.min(rows.len() - 1)].id;
        }
        self.zoom = false;
        self.overview = false;
        true
    }
    pub fn place(&mut self, target: Id, edge: Option<Direction>) {
        let id = self.focus;
        if id == target {
            return;
        }
        if let Some(d) = edge {
            self.remove(id);
            self.focus = target;
            self.insert(id, d);
        } else {
            let (i, j) = self.pos(id);
            let (x, y) = self.pos(target);
            self.cols[i].rows[j].id = target;
            self.cols[x].rows[y].id = id;
        }
    }
    pub fn shift(&mut self, d: Direction) {
        let (i, j) = self.pos(self.focus);
        match d {
            Left | Right if self.cols[i].rows.len() > 1 => {
                let id = self.focus;
                self.remove(id);
                self.focus = self.cols[i].rows[0].id;
                self.insert(id, d);
            }
            Left | Right => {
                let n = self.cols.len();
                let to = if d == Left {
                    (i + n - 1) % n
                } else {
                    (i + 1) % n
                };
                let c = self.cols.remove(i);
                self.cols.insert(to, c);
            }
            Up | Down if self.cols[i].rows.len() > 1 => {
                let n = self.cols[i].rows.len();
                let to = if d == Up {
                    (j + n - 1) % n
                } else {
                    (j + 1) % n
                };
                self.cols[i].rows.swap(j, to);
            }
            Up | Down => self.place(self.neighbor(if d == Up { Left } else { Right }), Some(d)),
        }
    }
    pub fn rotate(&mut self) {
        let mut prev = self.ids().last().unwrap();
        for s in self.cols.iter_mut().flat_map(|c| &mut c.rows) {
            std::mem::swap(&mut s.id, &mut prev);
        }
    }
    pub fn equalize(&mut self) {
        for c in &mut self.cols {
            c.width = self.width;
            for s in &mut c.rows {
                s.weight = 1.;
            }
        }
    }
    pub fn resize(&mut self, id: Id, dx: f32, dy: f32, height: f32) {
        let (i, j) = self.pos(id);
        let c = &mut self.cols[i];
        c.width = (c.width + dx).clamp(240., 2400.);
        let n = c.rows.len();
        if n < 2 || dy == 0. {
            return;
        }
        let sum: f32 = c.rows.iter().map(|s| s.weight).sum();
        let a = j.min(n - 2);
        let b = a + 1;
        let total = c.rows[a].weight + c.rows[b].weight;
        let min = (sum * 100. / height.max(1.)).min(total * 0.45);
        let change = if j == a { dy } else { -dy };
        c.rows[a].weight =
            (c.rows[a].weight + change * sum / height.max(1.)).clamp(min, total - min);
        c.rows[b].weight = total - c.rows[a].weight;
    }
    fn widths(&self, w: f32, g: f32) -> impl Iterator<Item = f32> + '_ {
        let max = (w - 2. * g).max(1.);
        self.cols.iter().map(move |c| {
            if self.cols.len() == 1 {
                max
            } else {
                c.width.min(max)
            }
        })
    }
    pub fn scroll(&mut self, delta: f32, w: f32, g: f32) {
        let end = (self.widths(w, g).sum::<f32>() + g * (self.cols.len() + 1) as f32 - w).max(0.);
        self.target = (self.target + delta).clamp(0., end);
    }
    pub fn reveal(&mut self, w: f32, g: f32) {
        let (i, _) = self.pos(self.focus);
        let x = self.widths(w, g).take(i).sum::<f32>() + g * i as f32;
        let width = self.widths(w, g).nth(i).unwrap();
        if x < self.target || x + width + 2. * g > self.target + w {
            self.target = x + g + (width - w) * 0.5;
        }
        self.scroll(0., w, g);
    }
    pub fn tick(&mut self, factor: f32) -> bool {
        let diff = self.target - self.offset;
        if diff == 0. {
            return false;
        }
        self.offset = if diff.abs() < 0.5 || factor >= 1. {
            self.target
        } else {
            self.offset + diff * factor
        };
        true
    }
    pub fn layout(&self, r: Rect, g: f32) -> Vec<(Id, Rect)> {
        if self.zoom {
            return vec![(self.focus, r)];
        }
        if self.overview {
            let n = self.ids().count();
            let cols = ((n as f32 * r.w / r.h / 1.5).sqrt().ceil() as usize).clamp(1, n);
            let w = (r.w - g) / cols as f32;
            let h = (r.h - g) / n.div_ceil(cols) as f32;
            return self
                .ids()
                .enumerate()
                .map(|(i, id)| {
                    (
                        id,
                        Rect {
                            x: r.x + g + w * (i % cols) as f32,
                            y: r.y + g + h * (i / cols) as f32,
                            w: w - g,
                            h: h - g,
                        },
                    )
                })
                .collect();
        }
        let mut out = Vec::new();
        let mut x = r.x + g - self.offset;
        for (c, w) in self.cols.iter().zip(self.widths(r.w, g)) {
            let mut y = r.y + g;
            let sum: f32 = c.rows.iter().map(|s| s.weight).sum();
            let room = r.h - g * (c.rows.len() + 1) as f32;
            for s in &c.rows {
                let h = (room * s.weight / sum).max(1.);
                out.push((s.id, Rect { x, y, w, h }));
                y += h + g;
            }
            x += w + g;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const AREA: Rect = Rect {
        x: 0.,
        y: 52.,
        w: 1000.,
        h: 700.,
    };
    fn stack() -> Canvas {
        let mut c = Canvas::new(0, 600.);
        c.insert(1, Right);
        c.insert(2, Down);
        c
    }
    #[test]
    fn wraps_and_preserves_identity() {
        let mut c = stack();
        assert_eq!(c.neighbor(Down), 1);
        assert_eq!(c.neighbor(Right), 0);
        c.place(0, None);
        assert_eq!(c.ids().collect::<Vec<_>>(), [2, 1, 0]);
        c.rotate();
        assert_eq!(c.ids().collect::<Vec<_>>(), [0, 2, 1]);
        for d in [Left, Down, Right, Up] {
            c.shift(d);
            assert_eq!(c.focused(), 2);
            let mut ids = c.ids().collect::<Vec<_>>();
            ids.sort();
            assert_eq!(ids, [0, 1, 2]);
        }
    }
    #[test]
    fn resize_equalize_close() {
        let mut c = stack();
        let original = c.layout(AREA, 8.);
        c.resize(1, 80., 55., AREA.h);
        let rects = c.layout(AREA, 8.);
        assert!(rects[1].1.w > original[1].1.w && rects[1].1.h > original[1].1.h);
        assert_eq!(rects[2].1.y + rects[2].1.h, 744.);
        c.equalize();
        assert_eq!(c.layout(AREA, 8.), original);
        assert!(c.remove(2));
        assert_eq!(c.focused(), 1);
        assert!(c.remove(1));
        assert_eq!(c.layout(AREA, 8.)[0].1.w, 984.);
        assert!(!c.remove(0));
    }
    #[test]
    fn reveal_scroll_and_modes() {
        let mut c = stack();
        c.insert(3, Right);
        c.reveal(1000., 8.);
        assert!(c.tick(0.25));
        let halfway = c.offset;
        assert!(c.tick(1.));
        assert!(c.offset > halfway);
        let original = c.layout(AREA, 8.);
        assert_eq!(original.last().unwrap().1.x, 392.);
        c.zoom = true;
        assert_eq!(c.layout(AREA, 8.), [(3, AREA)]);
        c.zoom = false;
        c.overview = true;
        for (_, r) in c.layout(AREA, 8.) {
            assert!(r.x >= 0. && r.x + r.w <= AREA.w);
        }
        c.overview = false;
        assert_eq!(c.layout(AREA, 8.), original);
        c.scroll(-5000., 1000., 8.);
        c.tick(1.);
        assert_eq!(c.offset, 0.);
    }
    #[test]
    fn drop_zones_and_stack() {
        let mut c = stack();
        let r = c.layout(AREA, 8.)[0].1;
        assert_eq!(r.edge(300., 70.), Some(Up));
        assert_eq!(r.edge(300., 300.), None);
        c.place(0, Some(Up));
        assert_eq!(c.ids().collect::<Vec<_>>(), [2, 0, 1]);
        assert_eq!(c.neighbor(Down), 0);
    }
}
