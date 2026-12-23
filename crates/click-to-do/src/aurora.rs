//! Northern lights along the edge of the screen while the overlay is open: a soft band whose inner side is a travelling
//! wave, in four colours that travel too. It is a small picture on a surface of its own, which the compositor stretches
//! over the screen; that also makes it soft. The frozen picture below is not repainted for it.

use crate::geom::Rect;
use crate::motion::ease;
use crate::paint::Color;
use std::f32::consts::TAU;

/// Sky, indigo, violet, pink: the app's colours since its first version.
pub const COLOURS: [Color; 4] = [
    Color(56, 189, 248, 1.0),
    Color(129, 140, 248, 1.0),
    Color(192, 132, 252, 1.0),
    Color(244, 114, 182, 1.0),
];
/// Logical pixels per pixel of the small picture.
pub const STEP: i32 = 6;
/// Deepest reach into the screen, logical pixels.
const REACH: f32 = 84.0;
/// How strong it is while the screen is read, and afterwards.
const READING: f32 = 0.95;
const RESTING: f32 = 0.55;
/// Around a panel it comes back over this many logical pixels.
const SOFT: f32 = 60.0;
/// It stands still after this long without the user doing anything.
const PATIENCE: f64 = 20_000.0;

/// The colour at `t` of the way around; 1 is where 0 is.
pub fn colour(t: f32) -> Color {
    let t = t.rem_euclid(1.0) * 4.0;
    let i = t as usize % 4;
    COLOURS[i].mix(COLOURS[(i + 1) % 4], t.fract())
}

fn goal(reading: bool, off: bool) -> f32 {
    match (off, reading) {
        (true, _) => 0.0,
        (_, true) => READING,
        _ => RESTING,
    }
}

struct Cell {
    at: usize,
    /// Direction from the middle of the screen, 0 to 255.
    way: u8,
    /// Logical pixels to the left or right edge, and to the upper or lower one.
    x: f32,
    y: f32,
}

pub struct Aurora {
    pub w: i32,
    pub h: i32,
    cells: Vec<Cell>,
    level: f32,
    last: f64,
}

impl Aurora {
    /// For a screen of this many logical pixels.
    pub fn new(w: i32, h: i32) -> Aurora {
        let (w, h) = ((w / STEP).max(2), (h / STEP).max(2));
        let mut cells = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let near = |v: i32, max: i32| (v.min(max - 1 - v) as f32 + 0.5) * STEP as f32;
                let (dx, dy) = (near(x, w), near(y, h));
                if dx < REACH || dy < REACH {
                    let (a, b) = (x as f32 / w as f32 - 0.5, y as f32 / h as f32 - 0.5);
                    cells.push(Cell {
                        at: (y * w + x) as usize * 4,
                        way: (b.atan2(a) / TAU * 256.0).rem_euclid(256.0) as u8,
                        x: dx,
                        y: dy,
                    });
                }
            }
        }
        Aurora {
            w,
            h,
            cells,
            level: 0.0,
            last: 0.0,
        }
    }

    /// Milliseconds to the next picture; `None`: it stands still. `quiet`: time since the user did something.
    pub fn next(&self, reading: bool, off: bool, quiet: f64) -> Option<f64> {
        let goal = goal(reading, off);
        if (self.level - goal).abs() > 0.01 {
            Some(16.0)
        } else if quiet < PATIENCE && !off {
            // Slow and soft: 30 a second look the same as 120.
            Some(33.0)
        } else {
            None
        }
    }

    /// Paint it for the time `now` (ms) into `to`: blue, green, red, opacity, multiplied by the opacity. `hide`: logical
    /// rectangles of panels that must stay readable. `out`: 1, down to 0 while the overlay closes.
    pub fn paint(
        &mut self,
        to: &mut [u8],
        now: f64,
        reading: bool,
        off: bool,
        hide: &[Rect],
        out: f32,
    ) {
        let goal = goal(reading, off);
        let step = ((now - self.last).clamp(0.0, 50.0) / 450.0) as f32;
        self.last = now;
        self.level += (goal - self.level).clamp(-step, step);
        let t = (now / 1000.0) as f32;
        // One turn: how deep, how strong and which colour in each direction.
        let around: Vec<(f32, f32, Color)> = (0..256)
            .map(|i| {
                let u = i as f32 / 256.0;
                let wave = |n: f32, period: f32, at: f32| (TAU * (n * u - t / period + at)).sin();
                let (a, b, c) = (
                    wave(3.0, 5.0, 0.0),
                    wave(-7.0, 7.0, 0.37),
                    wave(2.0, 11.0, 0.7),
                );
                let depth = 46.0 + 20.0 * a + 9.0 * b + 7.0 * c;
                let strong = 0.62 + 0.2 * a + 0.12 * b;
                (depth, strong, colour(u + t / 9.0 + 0.05 * c))
            })
            .collect();
        to.fill(0);
        let level = self.level * out;
        for c in &self.cells {
            let (depth, strong, color) = around[c.way as usize];
            // Both edges together in a corner, without a seam.
            let side = |d: f32| {
                let v = (1.0 - d / depth).max(0.0);
                v * v
            };
            let mut a = 1.0 - (1.0 - side(c.x)) * (1.0 - side(c.y));
            if a <= 0.0 {
                continue;
            }
            a *= strong * level;
            let (x, y) = (
                (c.at as i32 / 4 % self.w) * STEP,
                (c.at as i32 / 4 / self.w) * STEP,
            );
            for r in hide {
                // Weaker the nearer it is, without an edge of its own.
                let away = |v: i32, from: i32, to: i32| (from - v).max(v - to).max(0) as f32;
                let (x, y) = (x + STEP / 2, y + STEP / 2);
                let d = away(x, r.x, r.right()).hypot(away(y, r.y, r.bottom()));
                let t = (d / SOFT).min(1.0);
                a *= 0.1 + 0.9 * t * t * (3.0 - 2.0 * t);
            }
            let v = |v: u8| (v as f32 * a) as u8;
            to[c.at..c.at + 4].copy_from_slice(&[
                v(color.2),
                v(color.1),
                v(color.0),
                (a * 255.0) as u8,
            ]);
        }
    }
}

/// How much is left `since` ms after closing began.
pub fn leaving(since: f64) -> f32 {
    1.0 - ease(since / crate::motion::CLOSE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::rect;

    fn shine(a: &mut Aurora, from: f64, ms: f64, hide: &[Rect]) -> Vec<u8> {
        let mut b = vec![0; (a.w * a.h * 4) as usize];
        for i in 0..=(ms / 16.0) as i32 {
            a.paint(&mut b, from + i as f64 * 16.0, true, false, hide, 1.0);
        }
        b
    }

    #[test]
    fn it_lies_along_the_edges_and_leaves_the_middle_free() {
        let mut a = Aurora::new(1440, 900);
        let b = shine(&mut a, 0.0, 700.0, &[]);
        let at = |x: i32, y: i32| b[((y / STEP * a.w + x / STEP) * 4 + 3) as usize];
        for (x, y) in [
            (2, 450),
            (1436, 450),
            (720, 2),
            (720, 896),
            (2, 2),
            (1436, 896),
        ] {
            assert!(at(x, y) > 60, "{x} {y} {}", at(x, y));
        }
        for (x, y) in [(720, 450), (100, 450), (720, 100)] {
            assert_eq!(at(x, y), 0);
        }
        // Colours multiplied by the opacity, as Wayland wants them.
        assert!(
            b.as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[..3].iter().all(|v| *v <= p[3]))
        );
    }

    #[test]
    fn it_moves_calms_down_and_rests() {
        let mut a = Aurora::new(1440, 900);
        let one = shine(&mut a, 0.0, 700.0, &[]);
        assert_eq!(a.next(true, false, 0.0), Some(33.0));
        assert_ne!(one, shine(&mut a, 1500.0, 0.0, &[]));
        assert_eq!(a.next(false, false, 0.0), Some(16.0));
        assert_eq!(a.next(true, false, PATIENCE), None);
        // Not while colours are picked.
        let mut b = vec![255; (a.w * a.h * 4) as usize];
        for i in 0..60 {
            a.paint(&mut b, 1600.0 + i as f64 * 16.0, false, true, &[], 1.0);
        }
        assert!(b.iter().all(|v| *v == 0) && a.next(false, true, 0.0).is_none());
    }

    #[test]
    fn panels_stay_readable() {
        let mut a = Aurora::new(1440, 900);
        let free = shine(&mut a, 0.0, 700.0, &[]);
        let mut a = Aurora::new(1440, 900);
        let under = shine(&mut a, 0.0, 700.0, &[rect(600, 10, 240, 34)]);
        let at = (18 / STEP * a.w + 720 / STEP) as usize * 4 + 3;
        assert!(under[at] * 4 < free[at]);
    }

    #[test]
    fn the_colours_go_around_without_a_jump() {
        assert_eq!(colour(0.0), colour(1.0));
        assert_eq!(colour(0.25), COLOURS[1]);
    }
}
