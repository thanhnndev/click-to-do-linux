//! Movement of the overlay. The state ([`crate::ui::Ui`]) changes at once and input never waits; this only decides how
//! much of each thing is shown at a moment. When nothing moves, [`Motion::busy`] is false and nothing is drawn.
//! Opening and closing are not here: the compositor fades the whole window (see `overlay.rs`).

use crate::draw::Item;
use crate::geom::Rect;
use crate::paint::Color;
use crate::ui::Picked;

/// Milliseconds.
pub const OPEN: f64 = 150.0;
pub const CLOSE: f64 = 110.0;
const IN: f64 = 130.0;
const OUT: f64 = 90.0;
const HOT: f64 = 90.0;
/// The words light up from the top of the screen to the bottom.
const WAVE: f64 = 180.0;
const LIGHT: f64 = 180.0;
const LINE: f64 = 240.0;
/// Once along the note and back.
const SWEEP: f64 = 1400.0;

/// Fast at first, then slower.
pub fn ease(t: f64) -> f32 {
    let t = t.clamp(0.0, 1.0);
    (1.0 - (1.0 - t).powi(3)) as f32
}

impl Color {
    pub fn mix(self, to: Color, t: f32) -> Color {
        if t <= 0.0 {
            return self;
        }
        if t >= 1.0 {
            return to;
        }
        let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Color(
            m(self.0, to.0),
            m(self.1, to.1),
            m(self.2, to.2),
            self.3 + (to.3 - self.3) * t,
        )
    }
}

/// Things that come and go together: the bar, the note, what the pointer is on.
struct Slot<K> {
    key: Option<K>,
    /// With the time each came.
    live: Vec<(Item, f64)>,
    /// With the time each went, and how much of it was shown then.
    gone: Vec<(Item, f64, f32)>,
}

impl<K> Default for Slot<K> {
    fn default() -> Self {
        Slot {
            key: None,
            live: Vec::new(),
            gone: Vec::new(),
        }
    }
}

impl<K: PartialEq> Slot<K> {
    /// `rise`: how many pixels below its place a thing starts. Returns whether something still moves.
    fn show(
        &mut self,
        now: f64,
        key: Option<K>,
        items: Vec<Item>,
        rise: i32,
        out: &mut Vec<Item>,
    ) -> bool {
        let level = |born: f64| ease((now - born) / IN);
        if self.key == key && self.live.len() == items.len() {
            // The same thing, perhaps in another size or colour: it follows at once.
            for (l, i) in self.live.iter_mut().zip(items) {
                l.0 = i;
            }
        } else if self.key == key && key.is_some() {
            let born = self.live.first().map_or(now, |l| l.1);
            self.live = items.into_iter().map(|i| (i, born)).collect();
        } else {
            let mut old = std::mem::take(&mut self.live);
            for i in items {
                // What was there before stays as it is.
                let born = match old.iter().position(|o| o.0 == i) {
                    Some(at) => old.remove(at).1,
                    None => now,
                };
                self.live.push((i, born));
            }
            let left = old.into_iter().map(|(i, born)| (i, now, level(born)));
            self.gone.extend(left);
            self.key = key;
        }
        self.gone.retain(|g| now - g.1 < OUT);
        for (i, died, from) in &self.gone {
            let l = from * (1.0 - ease((now - died) / OUT));
            out.push(i.shown(l, 0));
        }
        for (i, born) in &self.live {
            let l = level(*born);
            out.push(i.shown(l, (rise as f32 * (1.0 - l)).round() as i32));
        }
        !self.gone.is_empty() || self.live.iter().any(|l| now - l.1 < IN)
    }
}

/// What a group is; when it changes, the old one goes and the new one comes.
#[derive(Default)]
pub struct Motion {
    on: bool,
    now: f64,
    last: f64,
    moving: bool,
    height: f64,
    /// When the first words, links and codes were there.
    words: Option<f64>,
    links: Option<f64>,
    codes: Option<f64>,
    hover: Slot<Picked>,
    picked: Slot<Picked>,
    note: Slot<String>,
    bar: Slot<Rect>,
    hot: Vec<f32>,
}

impl Motion {
    pub fn new(on: bool, height: i32) -> Motion {
        Motion {
            on,
            height: height.max(1) as f64,
            ..Motion::default()
        }
    }

    /// Before the items of a moment are made.
    pub fn begin(&mut self, now: f64) {
        (self.last, self.now, self.moving) = (self.now, now, false);
    }
    /// Whether the next moment looks different by itself.
    pub fn busy(&self) -> bool {
        self.moving
    }
    pub fn is_on(&self) -> bool {
        self.on
    }

    fn wave(&mut self, since: f64, y: i32, wave: f64, take: f64) -> f32 {
        if !self.on {
            return 1.0;
        }
        let t = (self.now - since - y as f64 / self.height * wave) / take;
        self.moving |= t < 1.0;
        ease(t)
    }
    /// How much a line of text at `y` is lit.
    pub fn word(&mut self, y: i32) -> f32 {
        let since = *self.words.get_or_insert(self.now);
        self.wave(since, y, WAVE, LIGHT)
    }
    /// How much of the line under a link at `y` is drawn.
    pub fn link(&mut self, y: i32) -> f32 {
        let since = *self.links.get_or_insert(self.now);
        self.wave(since, y, WAVE / 2.0, LINE)
    }
    pub fn code(&mut self) -> f32 {
        let since = *self.codes.get_or_insert(self.now);
        self.wave(since, 0, 0.0, LIGHT)
    }

    /// How much button `i` of `n` looks touched.
    pub fn hot(&mut self, i: usize, n: usize, touched: bool) -> f32 {
        let to = f32::from(u8::from(touched));
        if self.hot.len() != n {
            self.hot = vec![0.0; n];
        }
        if !self.on {
            return to;
        }
        let step = ((self.now - self.last) / HOT) as f32;
        let v = &mut self.hot[i];
        *v = if *v < to {
            (*v + step).min(to)
        } else {
            (*v - step).max(to)
        };
        self.moving |= *v != to;
        *v
    }

    /// Where the light on the note is, 0 to 1. Runs as long as it is asked for.
    pub fn sweep(&mut self) -> Option<f32> {
        if !self.on {
            return None;
        }
        self.moving = true;
        let t = (self.now % SWEEP) / SWEEP * 2.0;
        let t = if t > 1.0 { 2.0 - t } else { t };
        Some((t * t * (3.0 - 2.0 * t)) as f32)
    }

    pub fn show_hover(&mut self, key: &Picked, items: Vec<Item>, out: &mut Vec<Item>) {
        let key = (*key != Picked::Nothing).then(|| key.clone());
        if !self.on {
            return out.extend(items);
        }
        self.moving |= self.hover.show(self.now, key, items, 0, out);
    }
    pub fn show_picked(&mut self, key: &Picked, items: Vec<Item>, out: &mut Vec<Item>) {
        let key = match key {
            Picked::Nothing => None,
            // One region while it is dragged out.
            Picked::Region { .. } => Some(Picked::Region {
                rect: Rect::default(),
                text: false,
            }),
            k => Some(k.clone()),
        };
        if !self.on {
            return out.extend(items);
        }
        self.moving |= self.picked.show(self.now, key, items, 0, out);
    }
    pub fn show_note(
        &mut self,
        key: Option<String>,
        items: Vec<Item>,
        rise: i32,
        out: &mut Vec<Item>,
    ) {
        if !self.on {
            return out.extend(items);
        }
        self.moving |= self.note.show(self.now, key, items, rise, out);
    }
    pub fn show_bar(&mut self, at: Rect, items: Vec<Item>, rise: i32, out: &mut Vec<Item>) {
        let key = (!at.is_empty()).then_some(at);
        if !self.on {
            return out.extend(items);
        }
        self.moving |= self.bar.show(self.now, key, items, rise, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::rect;

    const C: Color = Color(10, 20, 30, 1.0);
    fn bar(m: &mut Motion, now: f64, at: Rect) -> Vec<Item> {
        let mut out = Vec::new();
        m.begin(now);
        let items = if at.is_empty() {
            vec![]
        } else {
            vec![Item::Fill(at, C)]
        };
        m.show_bar(at, items, 10, &mut out);
        out
    }

    #[test]
    fn a_bar_comes_rising_and_goes_fading() {
        let r = rect(10, 10, 50, 20);
        let mut m = Motion::new(true, 100);
        assert_eq!(
            bar(&mut m, 0.0, r),
            [Item::Fill(rect(10, 20, 50, 20), C.alpha(0.0))]
        );
        assert!(m.busy());
        let Item::Fill(at, c) = bar(&mut m, 40.0, r)[0] else {
            panic!()
        };
        assert!(at.y > 10 && at.y < 20 && c.3 > 0.0 && c.3 < 1.0);
        // At rest it is exactly itself.
        assert_eq!(bar(&mut m, 200.0, r), [Item::Fill(r, C)]);
        assert!(!m.busy());
        let Item::Fill(_, c) = bar(&mut m, 300.0, Rect::default())[0] else {
            panic!()
        };
        assert!(m.busy() && c.3 > 0.9);
        assert!(bar(&mut m, 400.0, Rect::default()).is_empty());
        assert!(!m.busy());
    }

    #[test]
    fn a_line_added_to_the_selection_leaves_the_others_alone() {
        let mut m = Motion::new(true, 100);
        let l = |n| Item::Fill(rect(0, n * 10, 50, 8), C);
        let mut show = |now, which: &[i32]| {
            m.begin(now);
            let mut out = Vec::new();
            let key = Picked::Lines(which.iter().map(|&i| i as usize).collect());
            m.show_picked(&key, which.iter().map(|&i| l(i)).collect(), &mut out);
            out
        };
        show(0.0, &[1]);
        let two = show(500.0, &[1, 2]);
        assert_eq!(two[0], l(1));
        assert_ne!(two[1], l(2));
        assert_eq!(show(900.0, &[1, 2]), [l(1), l(2)]);
    }

    #[test]
    fn a_region_follows_the_pointer_without_delay() {
        let mut m = Motion::new(true, 100);
        for (now, w) in [(0.0, 20), (300.0, 30), (310.0, 60)] {
            m.begin(now);
            let (r, mut out) = (rect(0, 0, w, 20), Vec::new());
            let key = Picked::Region {
                rect: r,
                text: false,
            };
            m.show_picked(&key, vec![Item::Fill(r, C)], &mut out);
            assert_eq!((out.len(), out[0].bounds()), (1, r));
        }
        assert!(!m.busy());
    }

    #[test]
    fn switched_off_everything_is_there_at_once() {
        let mut m = Motion::new(false, 100);
        let r = rect(10, 10, 50, 20);
        assert_eq!(bar(&mut m, 0.0, r), [Item::Fill(r, C)]);
        assert_eq!(
            (m.word(90), m.link(0), m.code(), m.hot(0, 1, true)),
            (1.0, 1.0, 1.0, 1.0)
        );
        assert!(m.sweep().is_none() && !m.busy());
    }
}
