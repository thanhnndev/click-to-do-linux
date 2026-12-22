//! What the overlay looks like. The state becomes a flat list of [`Item`]s; comparing the list with the one on the
//! screen gives the area to repaint, so moving the pointer over a 5-megapixel screen touches only a few lines.

use crate::geom::{Rect, rect, union};
use crate::paint::{Canvas, Color, Font};
use crate::picture::Picture;
use crate::ui::{CAPTION, Picked, Reading, Ui};

const CARD: Color = Color(0x1b, 0x1c, 0x20, 0.97);
const RAISED: Color = Color(0x26, 0x27, 0x2d, 1.0);
const EDGE: Color = Color(0x30, 0x32, 0x39, 1.0);
const ACCENT: Color = Color(0x02, 0x84, 0xc7, 1.0);
const TEXT: Color = Color(0xec, 0xee, 0xf2, 1.0);
const MUTED: Color = Color(0x9a, 0x9c, 0xa5, 1.0);
const WHITE: Color = Color(255, 255, 255, 1.0);

pub struct Fonts {
    pub regular: Font,
    pub bold: Font,
}
impl Fonts {
    pub fn load() -> Option<Fonts> {
        Some(Fonts {
            regular: Font::sans(false)?,
            bold: Font::sans(true)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// The screen as it was, not darkened.
    Lit(Rect),
    Fill(Rect, Color),
    Outline(Rect, i32, Color),
    /// Cut corner, edge thickness, fill, edge.
    Plate(Rect, i32, i32, Color, Color),
    /// Inside the rectangle only; the baseline starts at the point.
    Text {
        clip: Rect,
        bold: bool,
        size: f32,
        at: (f32, f32),
        color: Color,
        text: String,
    },
    /// Magnified pixels around a point; cells of this size.
    Loupe(Rect, (i32, i32), i32),
}

impl Item {
    pub fn bounds(&self) -> Rect {
        match self {
            Item::Lit(r)
            | Item::Fill(r, _)
            | Item::Outline(r, ..)
            | Item::Plate(r, ..)
            | Item::Loupe(r, ..) => *r,
            Item::Text { clip, .. } => *clip,
        }
    }
}

pub fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Cells along each side of the loupe.
const CELLS: i32 = 11;

struct List<'a> {
    out: Vec<Item>,
    ui: &'a Ui,
    fonts: Option<&'a Fonts>,
}

impl List<'_> {
    fn px(&self, v: f32) -> i32 {
        self.ui.px(v).max(1)
    }

    /// One line of text in `r`; `centre` or starting at the left.
    fn text(&mut self, r: Rect, bold: bool, size: f32, color: Color, centre: bool, s: &str) {
        let Some(fonts) = self.fonts else { return };
        let f = if bold { &fonts.bold } else { &fonts.regular };
        let size = size * self.ui.scale;
        let text = f.fit(size, s, r.w as f32);
        let x = if centre {
            r.x as f32 + (r.w as f32 - f.width(size, &text)) / 2.0
        } else {
            r.x as f32
        };
        self.out.push(Item::Text {
            clip: r,
            bold,
            size,
            at: (
                x.round(),
                (r.y as f32 + r.h as f32 / 2.0 + size * 0.36).round(),
            ),
            color,
            text,
        });
    }

    fn plate(&mut self, r: Rect, fill: Color, edge: Color) {
        let (cut, t) = (self.px(9.0), self.px(1.0));
        self.out.push(Item::Plate(r, cut, t, fill, edge));
    }

    /// The message at the top of the screen. Out of the way as soon as something is picked or the pointer comes near.
    fn note(&mut self, s: &str, color: Color) {
        let Some(fonts) = self.fonts else { return };
        let w = fonts.regular.width(13.0 * self.ui.scale, s) as i32 + self.px(32.0);
        let r = rect((self.ui.w - w) / 2, self.px(20.0), w, self.px(34.0));
        if r.grow(self.px(12.0)).contains(self.ui.at) {
            return;
        }
        self.plate(r, CARD, EDGE);
        let inner = rect(r.x + self.px(15.0), r.y, r.w - self.px(28.0), r.h);
        self.text(inner, false, 13.0, color, true, s);
    }

    fn find(&mut self, typed: &str, hits: usize) {
        let w = self.px(420.0).min(self.ui.w);
        let r = rect((self.ui.w - w) / 2, self.px(20.0), w, self.px(40.0));
        self.plate(r, CARD, ACCENT);
        let pad = self.px(14.0);
        let right = self.px(76.0);
        let left = rect(r.x + pad, r.y, r.w - right - 2 * pad, r.h);
        if typed.is_empty() {
            self.text(left, false, 14.0, MUTED, false, "Find on this screen");
        } else {
            self.text(left, false, 14.0, TEXT, false, &format!("{typed}|"));
        }
        let count = match (typed.trim().is_empty(), hits) {
            (true, _) => String::new(),
            (_, 1) => "1 line".into(),
            (_, n) => format!("{n} lines"),
        };
        let at = rect(r.right() - right - pad, r.y, right, r.h);
        self.text(at, false, 12.0, MUTED, true, &count);
    }

    fn loupe(&mut self, p: &Picture) {
        let at = self.ui.at;
        if at.0 < 0 {
            return;
        }
        let cell = self.px(11.0);
        let (side, label, away) = (cell * CELLS, self.px(30.0), self.px(20.0));
        let edge = self.px(2.0);
        let (w, h) = (side + 2 * edge, side + label + 2 * edge);
        // Beside the pointer, on the side with room.
        let place = |v: i32, size: i32, max: i32| {
            if v + away + size > max {
                v - away - size
            } else {
                v + away
            }
        };
        let r = rect(place(at.0, w, self.ui.w), place(at.1, h, self.ui.h), w, h);
        self.out.push(Item::Fill(r, CARD.alpha(1.0)));
        let view = rect(r.x + edge, r.y + edge, side, side);
        self.out.push(Item::Loupe(view, at, cell));
        self.out.push(Item::Outline(r, edge, ACCENT));
        let mid = rect(
            view.x + CELLS / 2 * cell,
            view.y + CELLS / 2 * cell,
            cell,
            cell,
        );
        let t = self.px(1.0);
        self.out
            .push(Item::Outline(mid.grow(t), t, Color(0, 0, 0, 1.0)));
        self.out.push(Item::Outline(mid, t, WHITE));
        let c = p.rgb(at.0, at.1);
        let row = rect(view.x, view.bottom(), side, label);
        let s = self.px(14.0);
        let swatch = rect(row.x + self.px(8.0), row.y + (label - s) / 2, s, s);
        self.out
            .push(Item::Fill(swatch, Color(c[0], c[1], c[2], 1.0)));
        self.out.push(Item::Outline(swatch, t, MUTED));
        let x = swatch.right() + self.px(8.0);
        let words = rect(x, row.y, row.right() - x, label);
        self.text(words, true, 14.0, TEXT, false, &hex(c));
    }

    fn bar(&mut self) {
        let ui = self.ui;
        if ui.bar.is_empty() {
            return;
        }
        let r = ui.bar_rect;
        self.plate(r, CARD, EDGE);
        let pad = self.px(10.0);
        let cap = rect(
            r.x + pad,
            r.y + self.px(5.0),
            r.w - 2 * pad - self.px(6.0),
            self.px(CAPTION),
        );
        self.text(cap, false, 12.0, MUTED, false, &ui.caption());
        for (i, (b, at)) in ui.bar.iter().enumerate() {
            let on = b.does == crate::ui::Does::Join && ui.join;
            let hot = ui.hot == Some(i);
            let (fill, edge) = match (b.main, on, hot) {
                (true, _, false) => (ACCENT, ACCENT),
                (true, _, true) => (Color(0xf0, 0x50, 0x55, 1.0), WHITE),
                (_, true, _) => (Color(0x3a, 0x14, 0x18, 1.0), ACCENT),
                (_, _, true) => (Color(0x34, 0x36, 0x3e, 1.0), MUTED),
                _ => (RAISED, EDGE),
            };
            self.plate(*at, fill, edge);
            self.text(*at, true, 13.0, TEXT, true, b.label);
        }
    }
}

/// Everything on top of the darkened screen, bottom first. `boxes`: lines found but not read yet.
pub fn items(ui: &Ui, p: &Picture, fonts: Option<&Fonts>, boxes: &[Rect]) -> Vec<Item> {
    let mut l = List {
        out: Vec::new(),
        ui,
        fonts,
    };
    if ui.picker {
        l.loupe(p);
        return l.out;
    }
    let (thin, thick, pad) = (l.px(1.0), l.px(2.0), l.px(2.0));
    let hits = ui.matches();
    let finding = ui.find.as_deref().is_some_and(|f| !f.trim().is_empty());
    if finding {
        for &i in &hits {
            let r = ui.lines[i].rect.grow(pad);
            l.out.push(Item::Lit(r));
            l.out.push(Item::Outline(r, thick, ACCENT));
        }
    } else {
        l.out.extend(boxes.iter().map(|b| Item::Lit(b.grow(pad))));
        l.out
            .extend(ui.lines.iter().map(|i| Item::Lit(i.rect.grow(pad))));
        for r in ui.links.iter().flat_map(|i| &i.rects) {
            let under = rect(r.x, r.bottom(), r.w, thick);
            l.out.push(Item::Fill(under, ACCENT));
        }
        for c in &ui.codes {
            let r = c.rect.grow(3 * pad);
            l.out.push(Item::Lit(r));
            l.out.push(Item::Outline(r, thick, ACCENT));
        }
    }
    match &ui.hover {
        Picked::Lines(i) => {
            for &i in i {
                let r = ui.lines[i].rect.grow(pad);
                l.out.push(Item::Fill(r, WHITE.alpha(0.10)));
                l.out.push(Item::Outline(r, thin, WHITE.alpha(0.8)));
            }
        }
        Picked::Link(i) => {
            for r in &ui.links[*i].rects {
                l.out.push(Item::Fill(r.grow(pad), ACCENT.alpha(0.18)));
                l.out.push(Item::Outline(r.grow(pad), thin, ACCENT));
            }
        }
        Picked::Code(i) => {
            let r = ui.codes[*i].rect.grow(3 * pad);
            l.out.push(Item::Fill(r, ACCENT.alpha(0.18)));
        }
        _ => {}
    }
    let pick = |l: &mut List, r: Rect| {
        l.out.push(Item::Fill(r, ACCENT.alpha(0.30)));
        l.out.push(Item::Outline(r, thick, ACCENT));
    };
    match &ui.picked {
        Picked::Nothing => {}
        Picked::Lines(i) => i
            .iter()
            .for_each(|&i| pick(&mut l, ui.lines[i].rect.grow(pad))),
        Picked::Link(i) => ui.links[*i]
            .rects
            .iter()
            .for_each(|r| pick(&mut l, r.grow(pad))),
        Picked::Code(i) => pick(&mut l, ui.codes[*i].rect.grow(3 * pad)),
        Picked::Region { rect, text } => {
            l.out.push(Item::Lit(*rect));
            if *text {
                for i in ui.lines.iter().filter(|i| i.rect.touches(rect)) {
                    let r = i.rect.intersect(rect);
                    l.out.push(Item::Fill(r, ACCENT.alpha(0.30)));
                }
            }
            l.out.push(Item::Outline(*rect, thick, ACCENT));
        }
    }
    if let Some(f) = &ui.find {
        l.find(f, hits.len());
    } else if ui.picked == Picked::Nothing {
        match &ui.reading {
            Reading::Off => {}
            Reading::Working => l.note("Reading the screen…", MUTED),
            Reading::Failed(e) => l.note(&format!("No text: {e}"), TEXT),
            Reading::Done => l.note(
                "Click text or a link   ·   Drag for a region   ·   Ctrl+F to find   ·   C for colours   ·   Esc to close",
                MUTED,
            ),
        }
    }
    l.bar();
    l.out
}

/// The area that differs between two lists drawn on the same screen.
pub fn changed(old: &[Item], new: &[Item]) -> Vec<Rect> {
    let same = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[same..], &new[same..]);
    let tail = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (old, new) = (&old[..old.len() - tail], &new[..new.len() - tail]);
    let gone = old.iter().filter(|i| !new.contains(i));
    let come = new.iter().filter(|i| !old.contains(i));
    let mut out: Vec<Rect> = Vec::new();
    for i in gone.chain(come) {
        let b = i.bounds();
        if !out.iter().any(|o| o.intersect(&b) == b) {
            out.push(b);
        }
    }
    simplify(out)
}

/// Few rectangles instead of many.
pub fn simplify(mut r: Vec<Rect>) -> Vec<Rect> {
    r.retain(|r| !r.is_empty());
    if r.len() > 24 {
        return vec![union(r)];
    }
    r
}

/// Paint `area` of the overlay into `to`, a picture of the same size.
pub fn paint(
    to: &mut Picture,
    p: &Picture,
    items: &[Item],
    fonts: Option<&Fonts>,
    dim: u8,
    area: &Rect,
) {
    let area = area.intersect(&p.all());
    if area.is_empty() {
        return;
    }
    let (w, h) = (p.w, p.h);
    let keep = 256 - dim as u32 * 256 / 100;
    let copy = |to: &mut [u8], r: &Rect, keep: u32| {
        for y in r.y..r.bottom() {
            let from = &p.row(y)[r.x as usize * 4..][..r.w as usize * 4];
            let to = &mut to[(y as usize * w as usize + r.x as usize) * 4..][..r.w as usize * 4];
            if keep == 256 {
                to.copy_from_slice(from);
            } else {
                for (t, f) in to.iter_mut().zip(from) {
                    *t = ((*f as u32 * keep) >> 8) as u8;
                }
            }
        }
    };
    copy(to.bytes_mut(), &area, keep);
    for i in items.iter().filter(|i| i.bounds().touches(&area)) {
        if let Item::Lit(r) = i {
            copy(to.bytes_mut(), &r.intersect(&area), 256);
            continue;
        }
        let mut c = Canvas::new(to.bytes_mut(), w, h);
        let mut c = c.clip(&area);
        match i {
            Item::Lit(_) => {}
            Item::Fill(r, color) => c.fill(r, *color),
            Item::Outline(r, t, color) => c.outline(r, *t, *color),
            Item::Plate(r, cut, t, fill, edge) => c.plate(r, *cut, *t, *fill, *edge),
            Item::Text {
                clip,
                bold,
                size,
                at,
                color,
                text,
            } => {
                if let Some(f) = fonts {
                    let f = if *bold { &f.bold } else { &f.regular };
                    c.clip(clip).text(f, *size, *at, *color, text);
                }
            }
            Item::Loupe(r, at, cell) => {
                for y in 0..CELLS {
                    for x in 0..CELLS {
                        let (px, py) = (at.0 + x - CELLS / 2, at.1 + y - CELLS / 2);
                        let color = if p.all().contains((px, py)) {
                            let v = p.rgb(px, py);
                            Color(v[0], v[1], v[2], 1.0)
                        } else {
                            Color(0, 0, 0, 1.0)
                        };
                        c.fill(&rect(r.x + x * cell, r.y + y * cell, *cell, *cell), color);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Line;
    use crate::ui::{Key, MouseButton};

    /// Repainting only what changed must give the same picture as painting everything.
    #[test]
    fn partial_repaints_equal_full_ones() {
        let (w, h) = (900, 600);
        let mut p = Picture::new(w, h).unwrap();
        for (i, b) in p.bytes_mut().iter_mut().enumerate() {
            *b = (i * 7 % 251) as u8;
        }
        let fonts = Fonts::load();
        let mut ui = Ui::new(w, h, 1.5, false);
        let l = |t: &str, y| Line {
            text: t.into(),
            rect: rect(40, y, 400, 24),
        };
        let text = vec![
            l("https://example.com/a", 90),
            l("xin chào", 200),
            l("mail me@example.com", 300),
        ];
        let mut now = Picture::new(w, h).unwrap();
        let mut shown = Vec::new();
        paint(&mut now, &p, &[], None, 35, &p.all());
        let mut step = |ui: &Ui, boxes: &[Rect]| {
            let new = items(ui, &p, fonts.as_ref(), boxes);
            for r in changed(&shown, &new) {
                paint(&mut now, &p, &new, fonts.as_ref(), 35, &r);
            }
            let mut full = Picture::new(w, h).unwrap();
            paint(&mut full, &p, &new, fonts.as_ref(), 35, &p.all());
            assert!(now.bytes() == full.bytes());
            shown = new;
        };
        step(&ui, &[]);
        step(&ui, &[rect(40, 90, 400, 24)]);
        ui.set_text(text);
        step(&ui, &[]);
        let hex = |_| String::new();
        for (x, y, shift) in [
            (50, 95, false),
            (60, 210, false),
            (60, 305, true),
            (450, 30, false),
        ] {
            ui.motion((x, y), shift);
            step(&ui, &[]);
            ui.button(MouseButton::Left, true, shift, 0, hex);
            ui.button(MouseButton::Left, false, shift, 1, hex);
            step(&ui, &[]);
        }
        ui.motion((100, 100), false);
        ui.button(MouseButton::Left, true, false, 0, hex);
        for at in [(300, 400), (700, 500), (20, 30)] {
            ui.motion(at, false);
            step(&ui, &[]);
        }
        ui.button(MouseButton::Left, false, false, 0, hex);
        step(&ui, &[]);
        for k in [Key::Find, Key::Char('x'), Key::Char('i'), Key::Escape] {
            ui.key(k);
            step(&ui, &[]);
        }
        ui.key(Key::Char('c'));
        for at in [(5, 5), (890, 590), (400, 300)] {
            ui.motion(at, false);
            step(&ui, &[]);
        }
    }

    #[test]
    fn colours_as_text() {
        assert_eq!(hex([1, 171, 255]), "#01ABFF");
    }
}
