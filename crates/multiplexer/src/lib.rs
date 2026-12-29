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
    weight: f32,
}
#[derive(Debug)]
pub struct Canvas {
    cols: Vec<Column>,
    focus: Id,
    pub zoom: bool,
    pub overview: bool,
}
impl Canvas {
    pub fn new(id: Id) -> Self {
        Self {
            cols: vec![Column {
                weight: 1.,
                rows: vec![Slot { id, weight: 1. }],
            }],
            focus: id,
            zoom: false,
            overview: false,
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
    pub fn replace_focused(&mut self, id: Id) {
        assert!(!self.ids().any(|other| other == id));
        let (i, j) = self.pos(self.focus);
        self.cols[i].rows[j].id = id;
        self.focus = id;
    }
    pub fn insert(&mut self, id: Id, d: Direction) {
        let (i, j) = self.pos(self.focus);
        let slot = Slot { id, weight: 1. };
        match d {
            Left | Right => self.cols.insert(
                i + usize::from(d == Right),
                Column {
                    weight: 1.,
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
            let scale = self.cols.len() as f32 / self.cols.iter().map(|c| c.weight).sum::<f32>();
            for c in &mut self.cols {
                c.weight *= scale;
            }
        } else {
            let rows = &mut self.cols[i].rows;
            let scale = rows.len() as f32 / rows.iter().map(|s| s.weight).sum::<f32>();
            for row in rows {
                row.weight *= scale;
            }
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
            c.weight = 1.;
            for s in &mut c.rows {
                s.weight = 1.;
            }
        }
    }
    pub fn resize(&mut self, id: Id, dx: f32, dy: f32, area: Rect, gap: f32) {
        let (i, j) = self.pos(id);
        adjust(&mut self.cols, i, dx, area.w, gap, |c| &mut c.weight);
        adjust(&mut self.cols[i].rows, j, dy, area.h, gap, |s| {
            &mut s.weight
        });
    }
    pub fn layout(&self, r: Rect, g: f32) -> Vec<(Id, Rect)> {
        if self.zoom {
            return vec![(self.focus, r)];
        }
        if self.overview {
            let n = self.ids().count();
            let cols = ((n as f32 * r.w / r.h / 1.5).sqrt().ceil() as usize).clamp(1, n);
            let rows = n.div_ceil(cols);
            let vertical = Axis::new(r.h, g, rows, rows as f32);
            let h = vertical.size(1.);
            return self
                .ids()
                .enumerate()
                .map(|(i, id)| {
                    let row = i / cols;
                    let count = cols.min(n - row * cols);
                    let horizontal = Axis::new(r.w, g, count, count as f32);
                    let w = horizontal.size(1.);
                    (
                        id,
                        Rect {
                            x: r.x + horizontal.gap + (w + horizontal.gap) * (i % cols) as f32,
                            y: r.y + vertical.gap + (h + vertical.gap) * row as f32,
                            w,
                            h,
                        },
                    )
                })
                .collect();
        }
        let mut out = Vec::new();
        let columns = Axis::new(
            r.w,
            g,
            self.cols.len(),
            self.cols.iter().map(|c| c.weight).sum(),
        );
        let mut x = r.x + columns.gap;
        for c in &self.cols {
            let w = columns.size(c.weight);
            let rows = Axis::new(r.h, g, c.rows.len(), c.rows.iter().map(|s| s.weight).sum());
            let mut y = r.y + rows.gap;
            for slot in &c.rows {
                let h = rows.size(slot.weight);
                out.push((slot.id, Rect { x, y, w, h }));
                y += h + rows.gap;
            }
            x += w + columns.gap;
        }
        out
    }
}

// Use identical geometry for pointer deltas and layout. Shrink gaps first
// when a dense split would leave less than a display point per tile.
struct Axis {
    gap: f32,
    base: f32,
    scale: f32,
}
impl Axis {
    fn new(length: f32, gap: f32, count: usize, sum: f32) -> Self {
        let n = count as f32;
        let base = (length / n).min(1.);
        let rest = (length - base * n).max(0.);
        let gap = gap.min(rest / (n + 1.) * 0.9);
        Self {
            gap,
            base,
            scale: (rest - gap * (n + 1.)) / sum,
        }
    }
    fn size(&self, weight: f32) -> f32 {
        self.base + self.scale * weight
    }
}

fn adjust<T>(
    items: &mut [T],
    index: usize,
    delta: f32,
    length: f32,
    gap: f32,
    weight: fn(&mut T) -> &mut f32,
) {
    let n = items.len();
    if n < 2 || delta == 0. {
        return;
    }
    let sum = items.iter_mut().map(|item| *weight(item)).sum();
    let axis = Axis::new(length, gap, n, sum);
    if axis.scale <= 0. {
        return;
    }
    let neighbor = if index + 1 < n { index + 1 } else { index - 1 };
    let current = *weight(&mut items[index]);
    let total = current + *weight(&mut items[neighbor]);
    let floor = (total * 0.25).min(0.0001);
    let next = (current + delta / axis.scale).clamp(floor, total - floor);
    *weight(&mut items[index]) = next;
    *weight(&mut items[neighbor]) = total - next;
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
    #[test]
    fn replacement_preserves_resized_stack() {
        let mut c = stack();
        c.resize(c.focused(), 42., 28., AREA, 6.);
        let old = c.focused();
        let mut expected = c.layout(AREA, 6.);
        expected.iter_mut().find(|(id, _)| *id == old).unwrap().0 = 99;
        c.replace_focused(99);
        assert_eq!(c.focused(), 99);
        assert_eq!(c.layout(AREA, 6.), expected);
    }
    fn stack() -> Canvas {
        let mut c = Canvas::new(0);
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
        c.resize(1, 80., 55., AREA, 8.);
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
    fn fit_and_modes() {
        let mut c = stack();
        c.insert(3, Right);
        let original = c.layout(AREA, 8.);
        let last = original.last().unwrap().1;
        assert!((last.x + last.w - 992.).abs() < 0.001);
        c.zoom = true;
        assert_eq!(c.layout(AREA, 8.), [(3, AREA)]);
        c.zoom = false;
        c.overview = true;
        for (_, r) in c.layout(AREA, 8.) {
            assert!(r.x >= 0. && r.x + r.w <= AREA.w);
        }
        c.overview = false;
        assert_eq!(c.layout(AREA, 8.), original);
    }
    #[test]
    fn wide_window_and_dense_tiling() {
        let mut c = stack();
        let wide = Rect { w: 1800., ..AREA };
        let tiles = c.layout(wide, 8.);
        assert_eq!(tiles[0].1.w, 888.);
        assert_eq!(tiles[1].1.w, 888.);
        assert_eq!(tiles[2].1.x + tiles[2].1.w, 1792.);
        c.resize(0, 120., 0., wide, 8.);
        let resized = c.layout(wide, 8.);
        assert_eq!(resized[0].1.w.round(), 1008.);
        assert_eq!(resized[1].1.w.round(), 768.);
        for i in 3..40 {
            c.insert(i, Right);
        }
        for i in 40..75 {
            c.insert(i, Down);
        }
        let small = Rect {
            x: 148.,
            y: 52.,
            w: 392.,
            h: 230.,
        };
        let rects = c.layout(small, 8.);
        assert_eq!(rects.len(), 75);
        for (_, r) in rects {
            assert!(r.w > 0. && r.h > 0. && r.x >= 148. && r.y >= 52.);
            assert!(r.x + r.w <= 540.001 && r.y + r.h <= 282.001);
        }
    }
    #[test]
    fn closing_after_extreme_resize_restores_balanced_splits() {
        let mut c = stack();
        c.resize(0, 5000., 0., AREA, 8.);
        c.remove(0);
        c.insert(3, Right);
        let tiles = c.layout(AREA, 8.);
        assert_eq!(tiles[0].1.w, tiles[2].1.w);
        c.overview = true;
        let last = c.layout(AREA, 8.)[2].1;
        assert_eq!(last.x + last.w, 992.);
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
