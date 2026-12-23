//! Rectangles in screen pixels (the pixels of the frozen picture, not logical ones).

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub const fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    /// From two corners in any order.
    pub fn corners(a: (i32, i32), b: (i32, i32)) -> Rect {
        rect(
            a.0.min(b.0),
            a.1.min(b.1),
            (a.0 - b.0).abs(),
            (a.1 - b.1).abs(),
        )
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    pub fn grow(&self, by: i32) -> Rect {
        rect(self.x - by, self.y - by, self.w + 2 * by, self.h + 2 * by)
    }
    pub fn contains(&self, (x, y): (i32, i32)) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        rect(
            x,
            y,
            (self.right().min(o.right()) - x).max(0),
            (self.bottom().min(o.bottom()) - y).max(0),
        )
    }
    pub fn touches(&self, o: &Rect) -> bool {
        !self.intersect(o).is_empty()
    }
    /// The smallest rectangle around both; an empty one does not count.
    pub fn union(&self, o: &Rect) -> Rect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        rect(
            x,
            y,
            self.right().max(o.right()) - x,
            self.bottom().max(o.bottom()) - y,
        )
    }
}

pub fn union(all: impl IntoIterator<Item = Rect>) -> Rect {
    all.into_iter().fold(Rect::default(), |a, b| a.union(&b))
}
