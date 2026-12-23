//! What the overlay looks like. The state becomes a flat list of [`Item`]s; comparing the list with the one on the
//! screen gives the area to repaint, so moving the pointer over a 5-megapixel screen touches only a few lines.

use crate::geom::{Rect, rect, union};
use crate::icon::{self, Icon};
use crate::motion::Motion;
use crate::paint::{Canvas, Color, Font, cover};
use crate::picture::Picture;
use crate::ui::{CAPTION, ICON, Picked, Reading, Ui};

const CARD: Color = Color(0x1b, 0x1c, 0x20, 0.97);
/// The bar must stand out from dark windows as well as from light ones.
const BAR: Color = Color(0x2c, 0x30, 0x40, 1.0);
const BAR_BUTTON: Color = Color(0x42, 0x48, 0x5e, 1.0);
const BAR_TOUCHED: Color = Color(0x58, 0x60, 0x7c, 1.0);
const BAR_TEXT: Color = Color(0xc6, 0xcc, 0xdc, 1.0);
const EDGE: Color = Color(0x30, 0x32, 0x39, 1.0);
const ACCENT: Color = Color(0x02, 0x84, 0xc7, 1.0);
const BRIGHT: Color = Color(0x0e, 0x9f, 0xe8, 1.0);
const CHOSEN: Color = Color(0x0c, 0x32, 0x47, 1.0);
const TEXT: Color = Color(0xec, 0xee, 0xf2, 1.0);
const MUTED: Color = Color(0x9a, 0x9c, 0xa5, 1.0);
const NONE: Color = Color(0, 0, 0, 0.0);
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
    /// The screen as it was, not darkened; 0 is as dark as around it. Then the corner radius.
    Lit(Rect, u8, i32),
    Fill(Rect, Color),
    Outline(Rect, i32, Color),
    /// Corner radius, edge thickness, fill, edge.
    Plate(Rect, i32, i32, Color, Color),
    /// Around a panel: its corner radius, how far it reaches, how dark it is.
    Shadow(Rect, i32, i32, f32),
    /// A ring in the aurora's colours: corner radius, thickness, how far its light reaches, how strong it is.
    Glow(Rect, i32, i32, i32, f32),
    Icon(Rect, Icon, Color),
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
            Item::Lit(r, ..)
            | Item::Fill(r, _)
            | Item::Outline(r, ..)
            | Item::Plate(r, ..)
            | Item::Loupe(r, ..) => *r,
            Item::Text { clip, .. } => *clip,
            Item::Icon(r, ..) => *r,
            Item::Glow(r, _, _, reach, _) => r.grow(*reach),
            Item::Shadow(r, _, reach, _) => r.grow(reach + reach / 4),
        }
    }

    /// A part of it, 0 to 1, moved down by `dy`.
    pub fn shown(&self, a: f32, dy: i32) -> Item {
        let mut i = self.clone();
        if a >= 1.0 && dy == 0 {
            return i;
        }
        let less = |c: &mut Color| c.3 *= a;
        match &mut i {
            Item::Lit(r, l, _) => {
                r.y += dy;
                *l = (*l as f32 * a).round() as u8;
            }
            Item::Fill(r, c) | Item::Outline(r, _, c) => {
                r.y += dy;
                less(c);
            }
            Item::Plate(r, _, _, c, d) => {
                r.y += dy;
                less(c);
                less(d);
            }
            Item::Text {
                clip, at, color, ..
            } => {
                clip.y += dy;
                at.1 += dy as f32;
                less(color);
            }
            Item::Icon(r, _, c) => {
                r.y += dy;
                less(c);
            }
            Item::Glow(r, _, _, _, v) | Item::Shadow(r, _, _, v) => {
                r.y += dy;
                *v *= a;
            }
            Item::Loupe(r, ..) => r.y += dy,
        }
        i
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

    /// A floating panel.
    fn panel(&mut self, r: Rect, radius: f32, edge: Color) {
        let (radius, reach, t) = (self.px(radius), self.px(18.0), self.px(1.0));
        self.out.push(Item::Shadow(r, radius, reach, 0.38));
        self.out.push(Item::Plate(r, radius, t, CARD, edge));
    }

    /// Something marked on the screen.
    fn mark(&self, r: Rect, t: i32, fill: Color, edge: Color) -> Item {
        Item::Plate(r, self.px(5.0), t, fill, edge)
    }

    /// The message at the top of the screen. Out of the way as soon as something is picked or the pointer comes near.
    fn note(&mut self, s: &str, color: Color) {
        let Some(fonts) = self.fonts else { return };
        let w = fonts.regular.width(13.0 * self.ui.scale, s) as i32 + self.px(32.0);
        let r = rect((self.ui.w - w) / 2, self.px(20.0), w, self.px(34.0));
        if r.grow(self.px(12.0)).contains(self.ui.at) {
            return;
        }
        self.panel(r, 17.0, EDGE);
        let inner = rect(r.x + self.px(15.0), r.y, r.w - self.px(28.0), r.h);
        self.text(inner, false, 13.0, color, true, s);
    }

    fn find(&mut self, typed: &str, hits: usize) {
        let w = self.px(420.0).min(self.ui.w);
        let r = rect((self.ui.w - w) / 2, self.px(20.0), w, self.px(40.0));
        self.panel(r, 20.0, ACCENT);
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
        let round = self.px(14.0);
        self.out.push(Item::Shadow(r, round, self.px(18.0), 0.38));
        self.out
            .push(Item::Plate(r, round, 0, CARD.alpha(1.0), ACCENT));
        let view = rect(r.x + edge, r.y + edge, side, side);
        self.out.push(Item::Loupe(view, at, cell));
        self.out.push(Item::Plate(r, round, edge, NONE, ACCENT));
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
        self.out.push(Item::Plate(
            swatch,
            s / 2,
            t,
            Color(c[0], c[1], c[2], 1.0),
            MUTED,
        ));
        let x = swatch.right() + self.px(8.0);
        let words = rect(x, row.y, row.right() - x, label);
        self.text(words, true, 14.0, TEXT, false, &hex(c));
    }

    fn bar(&mut self, m: &mut Motion) {
        let ui = self.ui;
        if ui.bar.is_empty() || ui.adding {
            return;
        }
        let r = ui.bar_rect;
        let round = self.px(18.0);
        self.out.push(Item::Shadow(r, round, self.px(30.0), 0.55));
        self.out.push(Item::Plate(r, round, 0, BAR, BAR));
        self.out
            .push(Item::Glow(r, round, self.px(1.5), self.px(16.0), 1.0));
        let pad = self.px(16.0);
        let cap = rect(
            r.x + pad,
            r.y + self.px(7.0),
            r.w - 2 * pad,
            self.px(CAPTION - 2.0),
        );
        self.text(cap, false, 12.5, BAR_TEXT, false, &ui.caption());
        for (i, (b, at)) in ui.bar.iter().enumerate() {
            let on = b.does == crate::ui::Does::Join && ui.join;
            let hot = m.hot(i, ui.bar.len(), ui.hot == Some(i));
            let (rest, touched) = match (b.main, on) {
                (true, _) => (ACCENT, BRIGHT),
                (_, true) => (CHOSEN, CHOSEN.mix(ACCENT, 0.4)),
                _ => (BAR_BUTTON, BAR_TOUCHED),
            };
            let fill = rest.mix(touched, hot);
            let edge = if on { BRIGHT } else { fill };
            self.out
                .push(Item::Plate(*at, at.h / 2, self.px(1.0), fill, edge));
            // Icon and label together in the middle.
            let (side, step) = (self.px(17.0), self.px(ICON));
            let size = 13.0 * ui.scale;
            let label = self.fonts.map_or(0, |f| f.bold.width(size, b.label) as i32);
            let x = at.x + (at.w - step - label).max(0) / 2;
            let icon = rect(x, at.y + (at.h - side) / 2, side, side);
            self.out.push(Item::Icon(icon, b.icon, WHITE));
            let words = rect(x + step, at.y, at.right() - x - step, at.h);
            self.text(words, true, 13.0, WHITE, false, b.label);
        }
    }

    /// What can be done here: keys as keys, with room between the hints.
    fn hints(&mut self) {
        const HINTS: [(&str, &str); 5] = [
            ("Click", "text or a link"),
            ("Drag", "a region"),
            ("Ctrl F", "find"),
            ("C", "colours"),
            ("Esc", "close"),
        ];
        let Some(fonts) = self.fonts else { return };
        let size = 12.5 * self.ui.scale;
        let (pad, apart, gap) = (self.px(8.0), self.px(20.0), self.px(8.0));
        let widths = HINTS.map(|(k, t)| {
            let k = fonts.bold.width(size, k).ceil() as i32 + 2 * pad;
            (k, fonts.regular.width(size, t).ceil() as i32 + self.px(1.0))
        });
        let all: i32 = widths.iter().map(|(k, t)| k + gap + t).sum();
        let w = all + apart * (HINTS.len() as i32 - 1) + 2 * self.px(14.0);
        let r = rect((self.ui.w - w) / 2, self.px(20.0), w, self.px(40.0));
        if r.grow(self.px(12.0)).contains(self.ui.at) {
            return;
        }
        self.panel(r, 20.0, EDGE);
        let mut x = r.x + self.px(14.0);
        for ((k, t), (kw, tw)) in HINTS.into_iter().zip(widths) {
            let h = self.px(24.0);
            let key = rect(x, r.y + (r.h - h) / 2, kw, h);
            let (round, t1) = (self.px(7.0), self.px(1.0));
            self.out.push(Item::Plate(key, round, t1, BAR, BAR_BUTTON));
            let inner = rect(key.x + pad, key.y, kw - 2 * pad + t1, h);
            self.text(inner, true, 12.5, TEXT, false, k);
            self.text(
                rect(x + kw + gap, r.y, tw, r.h),
                false,
                12.5,
                BAR_TEXT,
                false,
                t,
            );
            x += kw + gap + tw + apart;
        }
    }
}

/// Everything on top of the darkened screen, bottom first. `boxes`: lines found but not read yet. `now`: milliseconds.
pub fn items(
    ui: &Ui,
    p: &Picture,
    fonts: Option<&Fonts>,
    boxes: &[Rect],
    m: &mut Motion,
    now: f64,
) -> Vec<Item> {
    m.begin(now);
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
    let round = l.px(5.0);
    let lit = |r: Rect, a: f32| Item::Lit(r, (a * 255.0).round() as u8, round);
    let hits = ui.matches();
    let finding = ui.find.as_deref().is_some_and(|f| !f.trim().is_empty());
    if finding {
        for &i in &hits {
            let r = ui.lines[i].rect.grow(pad);
            l.out.push(lit(r, 1.0));
            l.out.push(l.mark(r, thick, NONE, ACCENT));
        }
    } else {
        for r in boxes.iter().chain(ui.lines.iter().map(|i| &i.rect)) {
            l.out.push(lit(r.grow(pad), m.word(r.y)));
        }
        for r in ui.links.iter().flat_map(|i| &i.rects) {
            let w = (r.w as f32 * m.link(r.y)).round() as i32;
            l.out.push(Item::Plate(
                rect(r.x, r.bottom(), w, thick),
                thick,
                0,
                ACCENT,
                ACCENT,
            ));
        }
        for c in &ui.codes {
            let r = c.rect.grow(3 * pad);
            let a = m.code();
            l.out.push(lit(r, a));
            l.out.push(l.mark(r, thick, NONE, ACCENT).shown(a, 0));
        }
    }

    let mut part = Vec::new();
    match &ui.hover {
        Picked::Lines(i) => {
            for &i in i {
                let r = ui.lines[i].rect.grow(pad);
                part.push(l.mark(r, thin, WHITE.alpha(0.10), WHITE.alpha(0.8)));
            }
        }
        Picked::Link(i) => {
            for r in &ui.links[*i].rects {
                part.push(l.mark(r.grow(pad), thin, ACCENT.alpha(0.18), ACCENT));
            }
        }
        Picked::Code(i) => {
            let r = ui.codes[*i].rect.grow(3 * pad);
            part.push(l.mark(r, 0, ACCENT.alpha(0.18), ACCENT));
        }
        _ => {}
    }
    m.show_hover(&ui.hover, std::mem::take(&mut part), &mut l.out);

    let mut pick = |r: Rect| part.push(l.mark(r, thick, ACCENT.alpha(0.30), ACCENT));
    match &ui.picked {
        Picked::Nothing => {}
        Picked::Lines(i) => i.iter().for_each(|&i| pick(ui.lines[i].rect.grow(pad))),
        Picked::Link(i) => ui.links[*i].rects.iter().for_each(|r| pick(r.grow(pad))),
        Picked::Code(i) => pick(ui.codes[*i].rect.grow(3 * pad)),
        Picked::Region { rect, text } => {
            part.push(lit(*rect, 1.0));
            if *text {
                for i in ui.lines.iter().filter(|i| i.rect.touches(rect)) {
                    let r = i.rect.intersect(rect);
                    part.push(Item::Fill(r, ACCENT.alpha(0.30)));
                }
            }
            part.push(Item::Glow(*rect, round, thick, l.px(3.0), 1.0));
        }
    }
    m.show_picked(&ui.picked, part, &mut l.out);

    // The note, the search field and the bar come out of nothing, moving a little.
    let under = std::mem::take(&mut l.out);
    let mut key = None;
    if let Some(f) = &ui.find {
        l.find(f, hits.len());
        key = Some("find".to_string());
    } else if ui.picked == Picked::Nothing {
        match &ui.reading {
            Reading::Off => {}
            Reading::Working => l.note("Reading the screen…", MUTED),
            Reading::Failed(e) => l.note(&format!("No text: {e}"), TEXT),
            Reading::Done => l.hints(),
        }
        // Without fonts, or with the pointer there, it is not drawn.
        key = (!l.out.is_empty()).then(|| format!("{:?}", ui.reading));
    }
    let note = std::mem::replace(&mut l.out, under);
    let plate = note.iter().find_map(|i| match i {
        Item::Plate(r, ..) => Some(*r),
        _ => None,
    });
    let rise = l.px(10.0);
    m.show_note(key, note, -rise, &mut l.out);
    if let (Some(r), Reading::Working, None) = (plate, &ui.reading, &ui.find)
        && let Some(at) = m.sweep()
    {
        let (w, edge) = (l.px(44.0), l.px(20.0));
        let x = r.x + edge + ((r.w - 2 * edge - w) as f32 * at) as i32;
        l.out.push(Item::Plate(
            rect(x, r.bottom() - 2 * thick, w, thick),
            thick,
            0,
            ACCENT,
            ACCENT,
        ));
    }

    let under = std::mem::take(&mut l.out);
    l.bar(m);
    let bar = std::mem::replace(&mut l.out, under);
    // Away from what it belongs to.
    let below = ui.bar_rect.y >= ui.picked_rect().y;
    let at = if ui.adding {
        Rect::default()
    } else {
        ui.bar_rect
    };
    m.show_bar(at, bar, if below { -rise } else { rise }, &mut l.out);
    l.out
}

/// Where the panels are; the aurora keeps off them.
pub fn panels(items: &[Item]) -> impl Iterator<Item = Rect> + '_ {
    items.iter().filter_map(|i| match i {
        Item::Shadow(r, ..) => Some(*r),
        _ => None,
    })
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

/// Few rectangles instead of many, and little painted twice: two that overlap much become one.
pub fn simplify(mut r: Vec<Rect>) -> Vec<Rect> {
    r.retain(|r| !r.is_empty());
    let area = |r: &Rect| r.w as i64 * r.h as i64;
    let mut out: Vec<Rect> = Vec::new();
    for mut i in r {
        while let Some(at) = out
            .iter()
            .position(|o| area(&o.union(&i)) <= area(o) + area(&i))
        {
            i = i.union(&out.swap_remove(at));
        }
        out.push(i);
    }
    let all = union(out.iter().copied());
    if out.len() > 300 || out.iter().map(area).sum::<i64>() > area(&all) {
        return vec![all];
    }
    out
}

/// The frozen picture at `keep` of 256 where that is brighter than what is there: lines of text overlap a little.
fn brighten(to: &mut Picture, p: &Picture, r: &Rect, keep: u32) {
    let w = p.w as usize;
    for y in r.y..r.bottom() {
        let from = &p.row(y)[r.x as usize * 4..][..r.w as usize * 4];
        let to = &mut to.bytes_mut()[(y as usize * w + r.x as usize) * 4..][..r.w as usize * 4];
        for (t, f) in to.iter_mut().zip(from) {
            *t = (*t).max(((*f as u32 * keep) >> 8) as u8);
        }
    }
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
        if let Item::Lit(whole, level, radius) = i {
            let r = whole.intersect(&area);
            let radius = (*radius).min(whole.w / 2).min(whole.h / 2);
            for y in r.y..r.bottom() {
                // Pixels between the two corners of this row.
                let corner = y < whole.y + radius || y >= whole.bottom() - radius;
                let inset = if corner { radius } else { 0 };
                let mid = rect(whole.x + inset, y, whole.w - 2 * inset, 1).intersect(&r);
                if *level == 255 {
                    copy(to.bytes_mut(), &mid, 256);
                } else {
                    brighten(to, p, &mid, keep + (256 - keep) * *level as u32 / 255);
                }
                if corner {
                    for x in (r.x..mid.x.clamp(r.x, r.right())).chain(mid.right()..r.right()) {
                        let a = cover(whole, radius as f32, x, y) * *level as f32 / 255.0;
                        let k = keep + ((256 - keep) as f32 * a) as u32;
                        brighten(to, p, &rect(x, y, 1, 1), k);
                    }
                }
            }
            continue;
        }
        let mut c = Canvas::new(to.bytes_mut(), w, h);
        let mut c = c.clip(&area);
        match i {
            Item::Lit(..) => {}
            Item::Fill(r, color) => c.fill(r, *color),
            Item::Outline(r, t, color) => c.outline(r, *t, *color),
            Item::Plate(r, cut, t, fill, edge) => c.plate(r, *cut, *t, *fill, *edge),
            Item::Shadow(r, radius, reach, a) => c.shadow(r, *radius, *reach, *a),
            Item::Glow(r, radius, t, reach, a) => c.glow(r, *radius, *t, *reach, *a),
            Item::Icon(r, icon, color) => icon::draw(&mut c, r, *icon, *color),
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
                        let at = rect(r.x + x * cell, r.y + y * cell, *cell, *cell);
                        // The two upper corners follow the frame's.
                        if y == 0 && (x == 0 || x == CELLS - 1) {
                            let mut c = c.clip(&at);
                            let big = rect(r.x, r.y, r.w, r.h * 2);
                            c.plate(&big, *cell * 12 / 11, 0, color, color);
                        } else {
                            c.fill(&at, color);
                        }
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
        let (mut motion, mut time, mut count) = (Motion::new(true, h), 0.0, 0);
        paint(&mut now, &p, &[], None, 35, &p.all());
        let mut step = |ui: &Ui, boxes: &[Rect]| {
            // Halfway through the movement, at rest, and some changes before it is over.
            count += 1;
            let moments: &[f64] = if count % 3 == 0 {
                &[0.0, 40.0]
            } else {
                &[0.0, 50.0, 120.0, 900.0]
            };
            for t in moments {
                let new = items(ui, &p, fonts.as_ref(), boxes, &mut motion, time + t);
                for r in changed(&shown, &new) {
                    paint(&mut now, &p, &new, fonts.as_ref(), 35, &r);
                }
                let mut full = Picture::new(w, h).unwrap();
                paint(&mut full, &p, &new, fonts.as_ref(), 35, &p.all());
                assert!(now.bytes() == full.bytes());
                shown = new;
            }
            time += moments[moments.len() - 1] + 8.0;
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
