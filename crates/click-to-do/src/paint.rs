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
            let row = self.row(y, r.x, r.x + r.w);
            if c.3 >= 1.0 {
                row.as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .for_each(|p| p[..3].copy_from_slice(&[c.2, c.1, c.0]));
            } else {
                row.as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .for_each(|p| Self::blend(p, c, c.3));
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

    /// The app's panel: the top-right corner cut by `cut`, a `t` pixel edge.
    pub fn plate(&mut self, r: &Rect, cut: i32, t: i32, fill: Color, edge: Color) {
        let inside = r.intersect(&self.clip);
        for y in inside.y..inside.bottom() {
            // Right end of this row; the half pixel makes the slope smooth.
            let end = |inset: i32| {
                let straight = (r.right() - inset) as f32;
                let slope = (r.right() - cut + (y - r.y)) as f32 + 0.5 - inset as f32 * 0.414;
                straight.min(slope)
            };
            let border = y < r.y + t || y >= r.bottom() - t;
            for x in inside.x..inside.right() {
                let cover = |e: f32| (e - x as f32).clamp(0.0, 1.0);
                let out = cover(end(0));
                if out <= 0.0 {
                    break;
                }
                let inner = if border || x < r.x + t {
                    0.0
                } else {
                    cover(end(t))
                };
                let p = self.row(y, x, x + 1);
                Self::blend(p, edge, out * edge.3);
                if inner > 0.0 {
                    Self::blend(p, fill, inner * fill.3);
                }
            }
        }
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
    fn a_plate_has_one_cut_corner() {
        let mut d = vec![0u8; 40 * 30 * 4];
        let white = Color(255, 255, 255, 1.0);
        Canvas::new(&mut d, 40, 30).plate(&rect(0, 0, 40, 30), 10, 1, white, white);
        let v = |x: usize, y: usize| d[(y * 40 + x) * 4];
        assert_eq!(
            (v(0, 0), v(0, 29), v(39, 29), v(39, 0), v(25, 0)),
            (255, 255, 255, 0, 255)
        );
    }
}
