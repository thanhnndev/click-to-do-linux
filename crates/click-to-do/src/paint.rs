//! Drawing into blue-green-red-unused pixels, always inside a clip rectangle, so a small change on a 5-megapixel
//! overlay repaints only its own area.

use crate::geom::{Rect, rect};
use ab_glyph::{Font as _, FontVec, Glyph, PxScale, ScaleFont, point};
use std::path::Path;

/// Red, green, blue, opacity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color(pub u8, pub u8, pub u8, pub f32);

impl Color {
    pub const fn alpha(self, a: f32) -> Color {
        Color(self.0, self.1, self.2, a)
    }
}

pub struct Font(FontVec);

impl Font {
    /// The first of `files` that is a font.
    pub fn first(files: &[&str]) -> Option<Font> {
        files.iter().find_map(|f| Font::open(Path::new(f)))
    }
    pub fn open(file: &Path) -> Option<Font> {
        FontVec::try_from_vec(std::fs::read(file).ok()?)
            .ok()
            .map(Font)
    }
    /// Noto Sans, or whatever fontconfig has for it.
    pub fn sans(bold: bool) -> Option<Font> {
        let (name, style) = if bold {
            ("Bold", "bold")
        } else {
            ("Regular", "regular")
        };
        Font::first(&[
            &format!("/usr/share/fonts/noto/NotoSans-{name}.ttf"),
            &format!("/usr/share/fonts/TTF/NotoSans-{name}.ttf"),
        ])
        .or_else(|| {
            let o = std::process::Command::new("fc-match")
                .args([
                    "-f",
                    "%{file}",
                    &format!("sans-serif:style={style}:lang=vi"),
                ])
                .output()
                .ok()?;
            Font::open(Path::new(std::str::from_utf8(&o.stdout).ok()?))
        })
    }

    fn glyphs(&self, size: f32, s: &str) -> (Vec<Glyph>, f32) {
        // `size` is pixels per em, as in CSS.
        let scale = PxScale::from(
            size * self.0.height_unscaled() / self.0.units_per_em().unwrap_or(1000.0),
        );
        let f = self.0.as_scaled(scale);
        let (mut x, mut last, mut out) = (0.0, None, Vec::new());
        for c in s.chars() {
            let id = f.glyph_id(c);
            if let Some(l) = last {
                x += f.kern(l, id);
            }
            out.push(id.with_scale_and_position(scale, point(x, 0.0)));
            x += f.h_advance(id);
            last = Some(id);
        }
        (out, x)
    }
    pub fn width(&self, size: f32, s: &str) -> f32 {
        self.glyphs(size, s).1
    }
    /// `s`, shortened with "…" to fit `max` pixels.
    pub fn fit(&self, size: f32, s: &str, max: f32) -> String {
        if self.width(size, s) <= max {
            return s.into();
        }
        let mut n = s.chars().count();
        loop {
            n -= 1;
            let t: String = s.chars().take(n).chain(['…']).collect();
            if n == 0 || self.width(size, &t) <= max {
                return t;
            }
        }
    }
}

/// From the middle of a pixel to the edge of a round-cornered rectangle; negative inside.
fn distance(r: &Rect, radius: f32, x: i32, y: i32) -> f32 {
    let (hw, hh) = (r.w as f32 / 2.0, r.h as f32 / 2.0);
    let dx = (x as f32 + 0.5 - r.x as f32 - hw).abs() - hw + radius;
    let dy = (y as f32 + 0.5 - r.y as f32 - hh).abs() - hh + radius;
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius
}

/// How much of a pixel lies inside a round-cornered rectangle.
pub fn cover(r: &Rect, radius: f32, x: i32, y: i32) -> f32 {
    (0.5 - distance(r, radius, x, y)).clamp(0.0, 1.0)
}

pub struct Canvas<'a> {
    data: &'a mut [u8],
    w: i32,
    clip: Rect,
}

impl<'a> Canvas<'a> {
    pub fn new(data: &'a mut [u8], w: i32, h: i32) -> Canvas<'a> {
        assert_eq!(data.len(), (w * h * 4) as usize);
        Canvas {
            data,
            w,
            clip: rect(0, 0, w, h),
        }
    }
    /// The same canvas, drawing only inside `r`.
    pub fn clip(&mut self, r: &Rect) -> Canvas<'_> {
        Canvas {
            clip: self.clip.intersect(r),
            data: self.data,
            w: self.w,
        }
    }
    pub fn area(&self) -> Rect {
        self.clip
    }

    fn blend(p: &mut [u8], c: Color, a: f32) {
        for (d, s) in p.iter_mut().zip([c.2, c.1, c.0]) {
            *d = (*d as f32 + (s as f32 - *d as f32) * a + 0.5) as u8;
        }
    }
    fn row(&mut self, y: i32, x0: i32, x1: i32) -> &mut [u8] {
        let at = |x: i32| (y as usize * self.w as usize + x as usize) * 4;
        &mut self.data[at(x0)..at(x1)]
    }

    pub fn fill(&mut self, r: &Rect, c: Color) {
        let r = r.intersect(&self.clip);
        for y in r.y..r.bottom() {
            if c.3 >= 1.0 {
                self.row(y, r.x, r.x + r.w)
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .for_each(|p| p[..3].copy_from_slice(&[c.2, c.1, c.0]));
            } else {
                self.run(y, r.x, r.x + r.w, c, c.3);
            }
        }
    }

    /// The inside edge of `r`, `t` pixels thick.
    pub fn outline(&mut self, r: &Rect, t: i32, c: Color) {
        let mid = r.h - 2 * t;
        self.fill(&rect(r.x, r.y, r.w, t), c);
        self.fill(&rect(r.x, r.bottom() - t, r.w, t), c);
        self.fill(&rect(r.x, r.y + t, t, mid), c);
        self.fill(&rect(r.right() - t, r.y + t, t, mid), c);
    }

    /// One pixel, `a` covered.
    pub fn dot(&mut self, x: i32, y: i32, c: Color, a: f32) {
        if self.clip.contains((x, y)) {
            self.run(y, x, x + 1, c, a * c.3);
        }
    }

    /// A ring `t` pixels thick around `r` in the aurora's colours from left to right, and its light `reach` pixels around.
    pub fn glow(&mut self, r: &Rect, radius: i32, t: i32, reach: i32, a: f32) {
        let inside = r.grow(reach).intersect(&self.clip);
        // Three of the four colours, so that both ends differ.
        let colours: Vec<Color> = (inside.x..inside.right())
            .map(|x| {
                let u = (x - r.x).clamp(0, r.w) as f32 / r.w.max(1) as f32;
                crate::aurora::colour(u * 0.75)
            })
            .collect();
        let deep = radius.max(t + 1);
        for y in inside.y..inside.bottom() {
            // Nothing is drawn inside the ring; most of a wide panel is that.
            let hole = if y > r.y + t && y < r.bottom() - t - 1 {
                r.x + deep..r.right() - deep
            } else {
                0..0
            };
            for (x, &c) in (inside.x..).zip(&colours) {
                if hole.contains(&x) {
                    continue;
                }
                let d = distance(r, radius as f32, x, y);
                let ring = (0.5 - d).clamp(0.0, 1.0) - (0.5 - d - t as f32).clamp(0.0, 1.0);
                let far = 1.0 - d / reach as f32;
                let light = if d > 0.0 && far > 0.0 {
                    0.42 * far * far * far
                } else {
                    0.0
                };
                let v = ring.max(light);
                if v > 0.0 {
                    self.run(y, x, x + 1, c, v * a);
                }
            }
        }
    }

    /// Blend a run of pixels of one row.
    fn run(&mut self, y: i32, x0: i32, x1: i32, c: Color, a: f32) {
        let a = (a * 256.0).round() as u32;
        if x0 >= x1 || a == 0 {
            return;
        }
        let (add, keep) = ([c.2, c.1, c.0].map(|v| v as u32 * a + 128), 256 - a);
        for p in self.row(y, x0, x1).as_chunks_mut::<4>().0 {
            p[0] = ((p[0] as u32 * keep + add[0]) >> 8) as u8;
            p[1] = ((p[1] as u32 * keep + add[1]) >> 8) as u8;
            p[2] = ((p[2] as u32 * keep + add[2]) >> 8) as u8;
        }
    }

    /// For each row of `r` inside the clip: the pixels one by one near the left and right ends, `inset` wide, and the
    /// ones between as a single run, because there the distance to the edge does not depend on x.
    fn rows(&mut self, r: &Rect, inset: i32, mut f: impl FnMut(&mut Self, i32, i32, i32)) {
        let inside = r.intersect(&self.clip);
        let (a, b) = (inside.x, inside.right());
        let from = (r.x + inset).clamp(a, b.max(a));
        let to = (r.right() - inset).clamp(from, b.max(from));
        for y in inside.y..inside.bottom() {
            (a..from).for_each(|x| f(self, y, x, x + 1));
            if from < to {
                f(self, y, from, to);
            }
            (to..b).for_each(|x| f(self, y, x, x + 1));
        }
    }

    /// A panel with round corners and a `t` pixel edge; `t` = 0: none. A transparent `fill` leaves only the edge.
    pub fn plate(&mut self, r: &Rect, radius: i32, t: i32, fill: Color, edge: Color) {
        let radius = radius.min(r.w / 2).min(r.h / 2).max(0);
        self.rows(r, radius.max(t + 1), |c, y, x0, x1| {
            // In a run every pixel is as far from the edge as the one in the middle.
            let d = distance(r, radius as f32, (x0 + x1 - 1) / 2, y);
            let out = (0.5 - d).clamp(0.0, 1.0);
            let inner = if t > 0 {
                (0.5 - d - t as f32).clamp(0.0, 1.0)
            } else {
                out
            };
            c.run(y, x0, x1, fill, inner * fill.3);
            c.run(y, x0, x1, edge, (out - inner) * edge.3);
        });
    }

    /// A soft shadow around `r`, `reach` pixels wide, a little lower than the thing itself.
    pub fn shadow(&mut self, r: &Rect, radius: i32, reach: i32, a: f32) {
        let low = rect(r.x, r.y + reach / 4, r.w, r.h);
        let black = Color(0, 0, 0, 1.0);
        self.rows(&low.grow(reach), reach + radius, |c, y, x0, x1| {
            let d = distance(&low, radius as f32, (x0 + x1 - 1) / 2, y).max(0.0) / reach as f32;
            if d < 1.0 {
                c.run(y, x0, x1, black, a * (1.0 - d) * (1.0 - d));
            }
        });
    }

    /// Text with its baseline at `y`; returns where it ends.
    pub fn text(&mut self, f: &Font, size: f32, (x, y): (f32, f32), c: Color, s: &str) -> f32 {
        let (glyphs, w) = f.glyphs(size, s);
        for mut g in glyphs {
            g.position.x += x;
            g.position.y += y;
            let Some(o) = f.0.outline_glyph(g) else {
                continue;
            };
            let b = o.px_bounds();
            let (bx, by) = (b.min.x as i32, b.min.y as i32);
            let clip = self.clip;
            if !rect(bx, by, b.width() as i32, b.height() as i32).touches(&clip) {
                continue;
            }
            o.draw(|gx, gy, v| {
                let (px, py) = (bx + gx as i32, by + gy as i32);
                if v > 0.0 && clip.contains((px, py)) {
                    Self::blend(self.row(py, px, px + 1), c, v.min(1.0) * c.3);
                }
            });
        }
        x + w
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_drawn_outside_the_clip() {
        let mut d = vec![10u8; 50 * 40 * 4];
        let inside = rect(10, 10, 20, 10);
        {
            let mut c = Canvas::new(&mut d, 50, 40);
            let mut c = c.clip(&inside);
            let red = Color(255, 0, 0, 0.5);
            c.fill(&rect(-5, -5, 100, 100), red);
            c.plate(&rect(5, 5, 40, 30), 8, 1, red, red);
            c.outline(&rect(8, 8, 30, 14), 3, red);
            c.shadow(&rect(8, 8, 30, 14), 5, 12, 0.5);
            if let Some(f) = Font::sans(false) {
                c.text(&f, 24.0, (0.0, 22.0), red, "Tiếng Việt");
            }
        }
        for (i, p) in d.as_chunks::<4>().0.iter().enumerate() {
            let hit = p[..3] != [10, 10, 10];
            assert_eq!(hit, inside.contains((i as i32 % 50, i as i32 / 50)));
        }
    }

    #[test]
    fn a_plate_has_four_equal_round_corners() {
        let mut d = vec![0u8; 40 * 30 * 4];
        let white = Color(255, 255, 255, 1.0);
        Canvas::new(&mut d, 40, 30).plate(&rect(0, 0, 40, 30), 10, 1, white, white);
        let v = |x: usize, y: usize| d[(y * 40 + x) * 4];
        assert_eq!((v(0, 0), v(20, 0), v(0, 15), v(20, 15)), (0, 255, 255, 255));
        for (x, y) in [(3, 2), (2, 3), (5, 1), (9, 0)] {
            let all = [v(39 - x, y), v(x, 29 - y), v(39 - x, 29 - y)];
            assert_eq!(all, [v(x, y); 3]);
        }
        // The slope is smooth, not a staircase.
        assert!((0..10).any(|x| (1..255).contains(&v(x, 2))));
    }
}
