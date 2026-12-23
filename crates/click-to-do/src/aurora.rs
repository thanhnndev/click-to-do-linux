//! Northern lights along the edge of the screen while the overlay is open: a soft band whose inner side is a travelling
//! wave, in four colours that travel too. It is a small picture on a surface of its own, which the compositor stretches
//! over the screen; that also makes it soft. When something is picked the light leaves the edge and gathers around it. The frozen picture below is not repainted for it.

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
/// How hard the frame is pulled to its place, per second: there in under half a second, soft at both ends.
const PULL: f32 = 13.0;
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

/// What the aurora has to do with at a moment.
#[derive(Default, Clone, Copy)]
pub struct Scene<'a> {
    pub reading: bool,
    /// Not wanted now.
    pub off: bool,
    /// What the user has picked, logical pixels: the light gathers around it.
    pub focus: Option<Rect>,
    /// Panels that must stay readable, logical pixels.
    pub hide: &'a [Rect],
}

/// A value on a spring that never swings over; the goal may move at any time.
#[derive(Clone, Copy)]
struct Spring {
    at: f32,
    speed: f32,
}

impl Spring {
    fn go(&mut self, to: f32, dt: f32) {
        let d = self.at - to;
        let step = (self.speed + PULL * d) * dt;
        let e = (-PULL * dt).exp();
        self.speed = (self.speed - PULL * step) * e;
        self.at = to + (d + step) * e;
    }
}

pub struct Aurora {
    pub w: i32,
    pub h: i32,
    size: (f32, f32),
    level: f32,
    last: f64,
    /// Left, top, right and bottom of the frame the light lies along: the screen's, or that of the selection.
    frame: [Spring; 4],
    /// 0: along the screen's edge, shining inwards. 1: around the selection, shining outwards.
    gathered: Spring,
    /// How far the colours have turned; faster around a selection.
    turn: f32,
    /// Lights up when the frame arrives, after a way worth it.
    flash: f32,
    armed: bool,
    moving: bool,
}

impl Aurora {
    /// For a screen of this many logical pixels.
    pub fn new(w: i32, h: i32) -> Aurora {
        let size = (w as f32, h as f32);
        Aurora {
            w: (w / STEP).max(2),
            h: (h / STEP).max(2),
            size,
            level: 0.0,
            last: 0.0,
            frame: [0.0, 0.0, size.0, size.1].map(|at| Spring { at, speed: 0.0 }),
            gathered: Spring {
                at: 0.0,
                speed: 0.0,
            },
            turn: 0.0,
            flash: 0.0,
            armed: false,
            moving: false,
        }
    }

    fn target(&self, s: &Scene) -> [f32; 4] {
        s.focus.map_or([0.0, 0.0, self.size.0, self.size.1], |r| {
            [r.x, r.y, r.right(), r.bottom()].map(|v| v as f32)
        })
    }

    /// Milliseconds to the next picture; `None`: it stands still. `quiet`: time since the user did something.
    pub fn next(&self, s: &Scene, quiet: f64) -> Option<f64> {
        let away = self.frame.iter().zip(self.target(s));
        if !s.off && (self.moving || away.into_iter().any(|(f, t)| (f.at - t).abs() > 0.5)) {
            Some(8.0)
        } else if (self.level - goal(s.reading, s.off)).abs() > 0.01 {
            Some(16.0)
        } else if quiet < PATIENCE && !s.off {
            // Slow and soft: 30 a second look the same as 120.
            Some(33.0)
        } else {
            None
        }
    }

    /// Move everything to the time `now`; returns how far the frame still has to go.
    fn step(&mut self, now: f64, s: &Scene) -> f32 {
        let ms = (now - self.last).clamp(0.0, 50.0) as f32;
        self.last = now;
        self.level += (goal(s.reading, s.off) - self.level).clamp(-ms / 450.0, ms / 450.0);
        let mut left = 0f32;
        let target = self.target(s);
        for (f, to) in self.frame.iter_mut().zip(target) {
            f.go(to, ms / 1000.0);
            left = left.max((f.at - to).abs());
        }
        self.gathered
            .go(f32::from(u8::from(s.focus.is_some())), ms / 1000.0);
        self.turn += ms / 9000.0 * (1.0 + 1.5 * self.gathered.at.clamp(0.0, 1.0));
        if left > 60.0 {
            self.armed = s.focus.is_some();
        } else if left < 12.0 && self.armed {
            (self.armed, self.flash) = (false, 1.0);
        }
        self.flash *= (-ms / 260.0).exp();
        self.moving = left > 0.5 || self.flash > 0.02;
        left
    }

    /// Paint it for the time `now` (ms) into `to`: blue, green, red, opacity, multiplied by the opacity. `out`: 1, down
    /// to 0 while the overlay closes.
    pub fn paint(&mut self, to: &mut [u8], now: f64, s: &Scene, out: f32) {
        let left = self.step(now, s);
        to.fill(0);
        let level = self.level * out;
        if level <= 0.0 {
            return;
        }
        let t = (now / 1000.0) as f32;
        let g = self.gathered.at.clamp(0.0, 1.0);
        // The light left behind on the way: the farther to go, the longer.
        let tail = g * (left * 0.45).min(220.0);
        // It is strongest on the way in and when it arrives.
        let power = 1.0 + g * (0.45 + 0.5 * (left / 200.0).min(1.0)) + self.flash * 0.6;
        // One turn: how deep, how strong and which colour in each direction. The first is there again at the end.
        let around: Vec<(f32, f32, Color)> = (0..=256)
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
                (depth, strong, colour(u + self.turn + 0.05 * c))
            })
            .collect();
        let [x0, y0, x1, y1] = self.frame.map(|f| f.at);
        let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let (hw, hh) = (((x1 - x0) / 2.0).max(1.0), ((y1 - y0) / 2.0).max(1.0));
        let far = 90.0 + tail + 24.0;
        for (y, row) in to.chunks_exact_mut(self.w as usize * 4).enumerate() {
            let py = (y as f32 + 0.5) * STEP as f32;
            let dy = (y0 - py).max(py - y1);
            if dy > far {
                continue;
            }
            for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let px = (x as f32 + 0.5) * STEP as f32;
                // Positive outside the frame.
                let dx = (x0 - px).max(px - x1);
                let outside = dx > 0.0 || dy > 0.0;
                if dx > far || (!outside && (g > 0.99 || dx.max(dy) < -90.0)) {
                    continue;
                }
                let way = ((py - my) / hh).atan2((px - mx) / hw) / TAU;
                let (depth, strong, color) = around[(way.rem_euclid(1.0) * 256.0) as usize];
                let a = if outside {
                    let d = dx.max(0.0).hypot(dy.max(0.0));
                    // Around a small thing the waves are smaller too: no gaps in the light.
                    let deep = 40.0 + 0.4 * (depth - 46.0) + 24.0 * self.flash;
                    let near = (1.0 - d / deep).max(0.0);
                    let behind = (1.0 - d / (depth + tail)).max(0.0);
                    (near * near).max(0.5 * behind * behind * (tail / 60.0).min(1.0))
                } else {
                    // Both edges together in a corner, without a seam.
                    let side = |d: f32| {
                        let v = (1.0 + d / depth).max(0.0);
                        v * v
                    };
                    (1.0 - (1.0 - side(dx)) * (1.0 - side(dy))) * (1.0 - g)
                };
                if a <= 0.0 {
                    continue;
                }
                let mut a = a * strong * level * power;
                for r in s.hide {
                    // Weaker the nearer it is, without an edge of its own.
                    let away =
                        |v: f32, from: i32, to: i32| (from as f32 - v).max(v - to as f32).max(0.0);
                    let d = away(px, r.x, r.right()).hypot(away(py, r.y, r.bottom()));
                    let t = (d / (SOFT * (1.0 - 0.7 * g))).min(1.0);
                    a *= 0.1 + 0.9 * t * t * (3.0 - 2.0 * t);
                }
                let a = a.min(0.95);
                let v = |v: u8| (v as f32 * a) as u8;
                *p = [v(color.2), v(color.1), v(color.0), (a * 255.0) as u8];
            }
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

    const READ: Scene = Scene {
        reading: true,
        off: false,
        focus: None,
        hide: &[],
    };
    const OFF: Scene = Scene {
        reading: false,
        off: true,
        ..READ
    };

    fn shine(a: &mut Aurora, from: f64, ms: f64, hide: &[Rect]) -> Vec<u8> {
        let mut b = vec![0; (a.w * a.h * 4) as usize];
        for i in 0..=(ms / 16.0) as i32 {
            let s = Scene {
                reading: true,
                hide,
                ..Scene::default()
            };
            a.paint(&mut b, from + i as f64 * 16.0, &s, 1.0);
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
        assert_eq!(a.next(&READ, 0.0), Some(33.0));
        assert_ne!(one, shine(&mut a, 1500.0, 0.0, &[]));
        assert_eq!(a.next(&Scene::default(), 0.0), Some(16.0));
        assert_eq!(a.next(&READ, PATIENCE), None);
        // Not while colours are picked.
        let mut b = vec![255; (a.w * a.h * 4) as usize];
        for i in 0..60 {
            a.paint(&mut b, 1600.0 + i as f64 * 16.0, &OFF, 1.0);
        }
        assert!(b.iter().all(|v| *v == 0) && a.next(&OFF, 0.0).is_none());
    }

    #[test]
    fn it_gathers_around_the_selection_and_goes_back() {
        let mut a = Aurora::new(1440, 900);
        shine(&mut a, 0.0, 700.0, &[]);
        let r = rect(600, 400, 240, 120);
        let picked = Scene {
            focus: Some(r),
            ..READ
        };
        let mut b = vec![0; (a.w * a.h * 4) as usize];
        let light = |b: &[u8], x: i32, y: i32| b[((y / STEP * 240 + x / STEP) * 4 + 3) as usize];
        let (mut now, mut widths) = (716.0, Vec::new());
        assert_eq!(a.next(&picked, 0.0), Some(8.0));
        for _ in 0..200 {
            a.paint(&mut b, now, &picked, 1.0);
            now += 8.0;
            widths.push(a.frame[2].at - a.frame[0].at);
        }
        // Always closer, never smaller than the selection.
        assert!(widths.windows(2).all(|w| w[1] <= w[0] + 0.01) && widths[199] >= 239.9);
        // Most of the way in a third of a second.
        assert!(widths[42] < 340.0, "{}", widths[42]);
        assert!(light(&b, 720, 392) > 60 && light(&b, 590, 460) > 60);
        assert_eq!(
            (light(&b, 720, 460), light(&b, 2, 450), light(&b, 720, 2)),
            (0, 0, 0)
        );
        assert_eq!(a.next(&picked, 0.0), Some(33.0));
        for _ in 0..150 {
            a.paint(&mut b, now, &READ, 1.0);
            now += 8.0;
        }
        assert!(light(&b, 720, 392) == 0 && light(&b, 2, 450) > 60);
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
