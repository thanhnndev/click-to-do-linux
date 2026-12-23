//! What the overlay does with the pointer and the keyboard. No Wayland and no drawing here: input goes in, the state
//! changes, and an [`Outcome`] says when the overlay closes and what to do then.

use crate::geom::{Rect, rect, union};
use crate::icon::Icon;
use crate::qr::Code;
use crate::text::{self, Kind, Line, Link};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Copy(String),
    Search(String),
    /// A web address or `mailto:`.
    Open(String),
    /// The digits to dial.
    Call(String),
    CopyImage(Rect),
    SaveImage(Rect),
    /// Copy the region with everything in it made unreadable.
    Redact(Rect),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Stay,
    Close,
    /// Close, then do this.
    Do(Action),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picked {
    Nothing,
    /// Indices into [`Ui::lines`], in reading order.
    Lines(Vec<usize>),
    Link(usize),
    Code(usize),
    /// `text`: Shift was held, it is about the words in it, not the picture.
    Region {
        rect: Rect,
        text: bool,
    },
}

/// A button of the bar beside the selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button {
    pub icon: Icon,
    pub label: &'static str,
    pub does: Does,
    pub main: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Does {
    Act(Action),
    /// The "one line" switch.
    Join,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pointer {
    Cross,
    Text,
    Hand,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Escape,
    Enter,
    Backspace,
    /// Ctrl+C
    Copy,
    /// Ctrl+F
    Find,
    /// Ctrl+A
    All,
    Char(char),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

/// The reading of the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reading {
    /// Colours only.
    Off,
    Working,
    Done,
    Failed(String),
}

pub struct Ui {
    pub w: i32,
    pub h: i32,
    pub scale: f32,
    pub lines: Vec<Line>,
    pub links: Vec<Link>,
    pub codes: Vec<Code>,
    pub reading: Reading,
    pub picked: Picked,
    pub hover: Picked,
    /// Join the lines of a selection into one when copying.
    pub join: bool,
    /// Text typed after Ctrl+F.
    pub find: Option<String>,
    pub picker: bool,
    /// A program for phone calls is installed.
    pub calls: bool,
    pub at: (i32, i32),
    /// The bar's buttons and where they are; set by [`Ui::place`].
    pub bar: Vec<(Button, Rect)>,
    pub bar_rect: Rect,
    pub hot: Option<usize>,
    /// Shift is held: more lines are being picked, and the bar is out of the way.
    pub adding: bool,
    press: Option<Press>,
    last_click: Option<(u32, (i32, i32))>,
}

struct Press {
    at: (i32, i32),
    button: Option<usize>,
    drag: bool,
}

const DOUBLE_CLICK_MS: u32 = 400;

impl Ui {
    pub fn new(w: i32, h: i32, scale: f32, picker: bool) -> Ui {
        Ui {
            w,
            h,
            scale,
            lines: Vec::new(),
            links: Vec::new(),
            codes: Vec::new(),
            reading: if picker {
                Reading::Off
            } else {
                Reading::Working
            },
            picked: Picked::Nothing,
            hover: Picked::Nothing,
            join: false,
            find: None,
            picker,
            calls: false,
            at: (-1, -1),
            bar: Vec::new(),
            bar_rect: Rect::default(),
            hot: None,
            adding: false,
            press: None,
            last_click: None,
        }
    }

    /// Logical pixels to pixels of the picture.
    pub fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    /// The finished reading. What the user has picked meanwhile stays.
    pub fn set_text(&mut self, lines: Vec<Line>) {
        let region = matches!(self.picked, Picked::Region { .. });
        if !region && !matches!(self.picked, Picked::Code(_)) {
            self.picked = Picked::Nothing;
        }
        self.hover = Picked::Nothing;
        self.links = text::links(&lines);
        let contacts = crate::contact::all(&lines, &self.links);
        self.links.extend(contacts);
        self.lines = lines;
        self.reading = Reading::Done;
        if self.press.is_none() && self.at.0 >= 0 {
            self.hover = self.under(self.at, false);
        }
    }

    pub fn set_codes(&mut self, codes: Vec<Code>) {
        self.codes = codes;
    }

    /// What a click at `p` would take. With Shift, links give way to the plain line under them.
    fn under(&self, p: (i32, i32), shift: bool) -> Picked {
        if !shift {
            if let Some(i) = self.links.iter().position(|l| l.contains(p)) {
                return Picked::Link(i);
            }
            if let Some(i) = self.codes.iter().position(|c| c.rect.contains(p)) {
                return Picked::Code(i);
            }
        }
        match self
            .lines
            .iter()
            .position(|l| l.rect.grow(self.px(1.0)).contains(p))
        {
            Some(i) => Picked::Lines(vec![i]),
            None => Picked::Nothing,
        }
    }

    pub fn pointer(&self) -> Pointer {
        if self.hot.is_some() {
            return Pointer::Hand;
        }
        match self.hover {
            _ if self.picker => Pointer::Cross,
            Picked::Link(_) | Picked::Code(_) => Pointer::Hand,
            Picked::Lines(_) => Pointer::Text,
            _ => Pointer::Cross,
        }
    }

    pub fn motion(&mut self, p: (i32, i32), shift: bool) {
        self.adding = shift;
        self.at = (p.0.clamp(0, self.w - 1), p.1.clamp(0, self.h - 1));
        if self.picker {
            return;
        }
        let far = self.px(4.0);
        if let Some(press) = &mut self.press {
            let moved = (p.0 - press.at.0).abs() + (p.1 - press.at.1).abs();
            if press.button.is_none() && (press.drag || moved > far) {
                press.drag = true;
                self.picked = Picked::Region {
                    rect: Rect::corners(press.at, self.at),
                    text: shift,
                };
                self.hover = Picked::Nothing;
                self.bar.clear();
                self.bar_rect = Rect::default();
            }
            return;
        }
        self.hot = self.button_at(p);
        self.hover = if !shift && self.bar_rect.contains(p) {
            Picked::Nothing
        } else {
            self.under(p, shift)
        };
    }

    fn button_at(&self, p: (i32, i32)) -> Option<usize> {
        if self.adding {
            return None;
        }
        self.bar.iter().position(|(_, r)| r.contains(p))
    }

    pub fn button(
        &mut self,
        b: MouseButton,
        down: bool,
        shift: bool,
        time_ms: u32,
        hex: impl Fn((i32, i32)) -> String,
    ) -> Outcome {
        match (b, down) {
            (MouseButton::Right, true) => Outcome::Close,
            (MouseButton::Middle, true) => Outcome::Do(Action::Copy(hex(self.at))),
            (MouseButton::Left, true) if self.picker => Outcome::Do(Action::Copy(hex(self.at))),
            (MouseButton::Left, true) => {
                self.press = Some(Press {
                    at: self.at,
                    button: self.button_at(self.at),
                    drag: false,
                });
                Outcome::Stay
            }
            (MouseButton::Left, false) => self.release(shift, time_ms),
            _ => Outcome::Stay,
        }
    }

    fn release(&mut self, shift: bool, time_ms: u32) -> Outcome {
        let Some(press) = self.press.take() else {
            return Outcome::Stay;
        };
        if let Some(i) = press.button {
            // A button acts when it is let go on itself.
            return match self.bar.get(i) {
                Some((b, r)) if r.contains(self.at) => match b.does.clone() {
                    Does::Act(a) => Outcome::Do(a),
                    Does::Join => {
                        self.join = !self.join;
                        self.place();
                        Outcome::Stay
                    }
                },
                _ => Outcome::Stay,
            };
        }
        if press.drag {
            let small = self.px(6.0);
            if let Picked::Region { rect, text } = &mut self.picked {
                if rect.w < small || rect.h < small {
                    self.picked = Picked::Nothing;
                } else {
                    *text = shift && !text::text_in(&self.lines, rect).is_empty();
                }
            }
            self.last_click = None;
            self.place();
            return Outcome::Stay;
        }
        if !shift && self.bar_rect.contains(self.at) {
            return Outcome::Stay;
        }
        let near = self.px(4.0);
        let double = self.last_click.take().is_some_and(|(t, p)| {
            time_ms.wrapping_sub(t) <= DOUBLE_CLICK_MS
                && (p.0 - self.at.0).abs() + (p.1 - self.at.1).abs() <= near
        });
        let hit = self.under(self.at, shift);
        if double && !shift {
            self.picked = hit.clone();
            if let Some(t) = self.text() {
                return Outcome::Do(Action::Copy(t));
            }
        }
        self.last_click = Some((time_ms, self.at));
        self.picked = match (hit, &self.picked) {
            // Shift+click adds a line to the picked ones, or takes it out.
            (Picked::Lines(new), Picked::Lines(old)) if shift => {
                let mut all = old.clone();
                match all.iter().position(|i| *i == new[0]) {
                    Some(at) => {
                        all.remove(at);
                    }
                    None => all.extend(new),
                }
                all.sort_unstable();
                if all.is_empty() {
                    Picked::Nothing
                } else {
                    Picked::Lines(all)
                }
            }
            (hit, _) => hit,
        };
        self.place();
        Outcome::Stay
    }

    pub fn key(&mut self, k: Key) -> Outcome {
        match k {
            Key::Escape => {
                if self.find.take().is_some() {
                    self.place();
                    return Outcome::Stay;
                }
                return Outcome::Close;
            }
            Key::Copy => {
                return match (self.text(), &self.picked) {
                    (Some(t), _) => Outcome::Do(Action::Copy(t)),
                    (None, Picked::Region { rect, .. }) => Outcome::Do(Action::CopyImage(*rect)),
                    _ => Outcome::Stay,
                };
            }
            Key::Find if !self.picker && self.find.is_none() => {
                self.find = Some(String::new());
                self.picked = Picked::Nothing;
                self.place();
            }
            Key::All if !self.picker && !self.lines.is_empty() => {
                self.picked = Picked::Lines((0..self.lines.len()).collect());
                self.place();
            }
            Key::Enter if self.find.is_some() => {
                let hits = self.matches();
                if !hits.is_empty() {
                    self.picked = Picked::Lines(hits);
                    self.place();
                }
            }
            Key::Backspace => {
                if let Some(f) = &mut self.find {
                    f.pop();
                }
            }
            Key::Char(c) if !c.is_control() => match &mut self.find {
                Some(f) => f.push(c),
                // To the colour picker and back.
                None if matches!(c, 'c' | 'C') && self.reading != Reading::Off => {
                    self.picker = !self.picker;
                    self.picked = Picked::Nothing;
                    self.press = None;
                    self.place();
                    self.motion(self.at, false);
                }
                None => {}
            },
            _ => {}
        }
        Outcome::Stay
    }

    /// Lines that contain the text typed after Ctrl+F; marks and case count only when they were typed.
    pub fn matches(&self) -> Vec<usize> {
        let Some(f) = self
            .find
            .as_deref()
            .map(str::trim)
            .filter(|f| !f.is_empty())
        else {
            return Vec::new();
        };
        let plain = f == text::plain(f);
        let want = f.to_lowercase();
        (0..self.lines.len())
            .filter(|&i| {
                let l = &self.lines[i].text;
                let l = if plain { text::plain(l) } else { l.clone() };
                l.to_lowercase().contains(&want)
            })
            .collect()
    }

    /// The text of the selection as it will be copied. `None` for a picture.
    pub fn text(&self) -> Option<String> {
        let t = match &self.picked {
            Picked::Nothing => return None,
            Picked::Lines(l) => {
                let l: Vec<&str> = l.iter().map(|&i| self.lines[i].text.as_str()).collect();
                l.join("\n")
            }
            Picked::Link(i) => return Some(self.links[*i].url.clone()),
            Picked::Code(i) => return Some(self.codes[*i].text.clone()),
            Picked::Region { text: false, .. } => return None,
            Picked::Region { rect, .. } => text::text_in(&self.lines, rect),
        };
        Some(if self.join { text::merge_lines(&t) } else { t })
    }

    /// The pixels of the selection.
    pub fn picked_rect(&self) -> Rect {
        match &self.picked {
            Picked::Nothing => Rect::default(),
            Picked::Lines(l) => union(l.iter().map(|&i| self.lines[i].rect)),
            Picked::Link(i) => self.links[*i].rect(),
            Picked::Code(i) => self.codes[*i].rect,
            Picked::Region { rect, .. } => *rect,
        }
    }

    fn buttons(&self) -> Vec<Button> {
        let act = |icon, label, a| Button {
            icon,
            label,
            does: Does::Act(a),
            main: false,
        };
        let mut b = Vec::new();
        let many = |t: &str| t.contains('\n');
        match &self.picked {
            Picked::Nothing => {}
            Picked::Link(i) => {
                let Link { kind, url, .. } = &self.links[*i];
                let url = url.clone();
                match kind {
                    Kind::Web => {
                        b.push(act(Icon::Copy, "Copy link", Action::Copy(url.clone())));
                        b.push(act(Icon::Open, "Open", Action::Open(url)));
                    }
                    Kind::Mail => {
                        b.push(act(Icon::Copy, "Copy address", Action::Copy(url.clone())));
                        b.push(act(
                            Icon::Mail,
                            "Write e-mail",
                            Action::Open(format!("mailto:{url}")),
                        ));
                    }
                    Kind::Phone => {
                        b.push(act(Icon::Copy, "Copy number", Action::Copy(url.clone())));
                        if self.calls {
                            b.push(act(Icon::Phone, "Call", Action::Call(url)));
                        }
                    }
                }
            }
            Picked::Code(i) => {
                let t = &self.codes[*i].text;
                if openable(t) {
                    b.push(act(Icon::Open, "Open", Action::Open(t.clone())));
                }
                b.push(act(Icon::Text, "Copy text", Action::Copy(t.clone())));
            }
            Picked::Region { rect, text: false } => {
                b.push(act(Icon::Image, "Copy image", Action::CopyImage(*rect)));
                let t = text::text_in(&self.lines, rect);
                if !t.is_empty() {
                    let copy = if self.join {
                        text::merge_lines(&t)
                    } else {
                        t.clone()
                    };
                    b.push(act(Icon::Text, "Copy text", Action::Copy(copy)));
                    if many(&t) {
                        b.push(self.join_button());
                    }
                }
                b.push(act(Icon::Hide, "Redact and copy", Action::Redact(*rect)));
                b.push(act(Icon::Save, "Save", Action::SaveImage(*rect)));
            }
            Picked::Lines(_) | Picked::Region { .. } => {
                let t = self.text().unwrap_or_default();
                let raw = match &self.picked {
                    Picked::Lines(l) => l.len() > 1,
                    _ => many(&t) || self.join,
                };
                b.push(act(Icon::Copy, "Copy", Action::Copy(t.clone())));
                if raw {
                    b.push(self.join_button());
                }
                if let Some(e) = text::emails(&t).first() {
                    b.push(act(
                        Icon::Mail,
                        "E-mail",
                        Action::Open(format!("mailto:{e}")),
                    ));
                }
                b.push(act(
                    Icon::Search,
                    "Search the web",
                    Action::Search(text::merge_lines(&t)),
                ));
            }
        }
        if let Some(first) = b.first_mut() {
            first.main = true;
        }
        b
    }

    fn join_button(&self) -> Button {
        Button {
            icon: Icon::Join,
            label: "One line",
            does: Does::Join,
            main: false,
        }
    }

    /// Lay the bar out for the selection: below it, or above when there is no room, always on the screen.
    pub fn place(&mut self) {
        let buttons = self.buttons();
        self.hot = None;
        self.bar_rect = Rect::default();
        self.bar.clear();
        if buttons.is_empty() {
            return;
        }
        let (pad, gap, h) = (self.px(10.0), self.px(8.0), self.px(36.0));
        let widths: Vec<i32> = buttons
            .iter()
            .map(|b| self.px(label_width(b.label) + ICON + 30.0))
            .collect();
        let w = widths.iter().sum::<i32>() + gap * (buttons.len() as i32 - 1) + 2 * pad;
        // One more row above the buttons says what would be copied or opened.
        let full = rect(0, 0, w.max(self.px(320.0)), h + 2 * pad + self.px(CAPTION));
        let r = self.picked_rect();
        let away = self.px(10.0);
        let mut y = r.bottom() + away;
        if y + full.h > self.h - away {
            y = r.y - away - full.h;
        }
        if y < away {
            y = self.h - away - full.h;
        }
        let x = (r.x + (r.w - full.w) / 2).clamp(away, (self.w - away - full.w).max(away));
        self.bar_rect = rect(x, y, full.w, full.h);
        let mut x = x + pad;
        let y = y + pad + self.px(CAPTION);
        for (b, w) in buttons.into_iter().zip(widths) {
            self.bar.push((b, rect(x, y, w, h)));
            x += w + gap;
        }
        self.hot = self.button_at(self.at);
    }

    /// The line of small text on top of the bar.
    pub fn caption(&self) -> String {
        match &self.picked {
            Picked::Region { rect, text: false } => format!("{} × {} pixels", rect.w, rect.h),
            Picked::Lines(l) if l.len() > 1 => format!("{} lines", l.len()),
            _ => text::merge_lines(&self.text().unwrap_or_default()),
        }
    }
}

/// Height of the caption row, logical pixels.
pub const CAPTION: f32 = 24.0;
/// An icon and the space after it, logical pixels.
pub const ICON: f32 = 24.0;

/// Width of a button label in logical pixels, measured by the painter's font at start.
fn label_width(s: &str) -> f32 {
    // Noto Sans Bold at 13 px averages 7.6 px a letter; the painter centres the label, so this only has to be enough.
    s.chars().count() as f32 * 7.6
}

/// Only addresses a browser or mail program should get from a picture. Not `file:`, `tel:` or an app's own scheme.
pub fn openable(t: &str) -> bool {
    let l = t.trim().to_lowercase();
    if l.contains(char::is_whitespace) {
        return false;
    }
    if l.starts_with("mailto:") {
        return l.contains('@');
    }
    (l.starts_with("https://") || l.starts_with("http://") || l.starts_with("www."))
        && text::urls(&l).len() == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ui() -> Ui {
        let mut u = Ui::new(1000, 700, 1.0, false);
        let l = |t: &str, y| Line {
            text: t.into(),
            rect: rect(30, y, 350, 20),
        };
        u.set_text(vec![
            l("https://example.com/long", 100),
            l("path?x=1", 125),
            l("Đây là dòng một", 250),
            l("và dòng hai", 275),
            l("write to me@example.com", 400),
        ]);
        u.set_codes(vec![Code {
            text: "WIFI:S:home;;".into(),
            rect: rect(600, 300, 100, 100),
        }]);
        u
    }
    fn hex(_: (i32, i32)) -> String {
        "#102030".into()
    }
    fn click(u: &mut Ui, p: (i32, i32), shift: bool, t: u32) -> Outcome {
        u.motion(p, shift);
        u.button(MouseButton::Left, true, shift, t, hex);
        u.button(MouseButton::Left, false, shift, t + 50, hex)
    }
    fn drag(u: &mut Ui, a: (i32, i32), b: (i32, i32), shift: bool) {
        u.motion(a, shift);
        u.button(MouseButton::Left, true, shift, 0, hex);
        u.motion(b, shift);
        assert_eq!(
            u.button(MouseButton::Left, false, shift, 300, hex),
            Outcome::Stay
        );
    }
    fn press(u: &mut Ui, label: &str) -> Outcome {
        let at = u
            .bar
            .iter()
            .find(|b| b.0.label == label)
            .unwrap_or_else(|| panic!("no {label}"))
            .1;
        click(u, (at.x + 3, at.y + 3), false, 5000)
    }
    fn copy(s: &str) -> Outcome {
        Outcome::Do(Action::Copy(s.into()))
    }
    const LINK: &str = "https://example.com/longpath?x=1";

    #[test]
    fn links_are_there_before_anything_is_picked() {
        let u = ui();
        assert_eq!(u.picked, Picked::Nothing);
        assert_eq!(u.links[0].url, LINK);
    }

    #[test]
    fn a_click_on_the_second_row_takes_the_whole_link() {
        let mut u = ui();
        click(&mut u, (45, 135), false, 0);
        assert_eq!(u.picked, Picked::Link(0));
        assert!(u.bar.iter().all(|b| b.0.does != Does::Join));
        assert_eq!(u.key(Key::Copy), copy(LINK));
        assert_eq!(press(&mut u, "Copy link"), copy(LINK));
        let mut u = ui();
        click(&mut u, (45, 135), false, 0);
        assert_eq!(
            press(&mut u, "Open"),
            Outcome::Do(Action::Open(LINK.into()))
        );
    }

    #[test]
    fn a_double_click_copies_a_slow_one_does_not() {
        let mut u = ui();
        assert_eq!(click(&mut u, (45, 260), false, 0), Outcome::Stay);
        assert_eq!(
            click(&mut u, (46, 260), false, 200),
            copy("Đây là dòng một")
        );
        let mut u = ui();
        click(&mut u, (45, 135), false, 0);
        assert_eq!(click(&mut u, (45, 135), false, 200), copy(LINK));
        let mut u = ui();
        click(&mut u, (45, 260), false, 0);
        assert_eq!(click(&mut u, (45, 260), false, 900), Outcome::Stay);
    }

    #[test]
    fn a_drag_after_a_link_is_about_the_region() {
        let mut u = ui();
        click(&mut u, (45, 135), false, 0);
        drag(&mut u, (20, 240), (400, 305), false);
        let r = rect(20, 240, 380, 65);
        assert_eq!(
            u.picked,
            Picked::Region {
                rect: r,
                text: false
            }
        );
        assert_eq!(u.key(Key::Copy), Outcome::Do(Action::CopyImage(r)));
        assert_eq!(press(&mut u, "One line"), Outcome::Stay);
        assert_eq!(
            press(&mut u, "Copy text"),
            copy("Đây là dòng một và dòng hai")
        );
        assert_eq!(
            press(&mut u, "Redact and copy"),
            Outcome::Do(Action::Redact(r))
        );
        assert_eq!(press(&mut u, "Save"), Outcome::Do(Action::SaveImage(r)));
    }

    #[test]
    fn shift_and_drag_takes_the_words() {
        let mut u = ui();
        drag(&mut u, (400, 305), (20, 240), true);
        assert_eq!(u.key(Key::Copy), copy("Đây là dòng một\nvà dòng hai"));
        press(&mut u, "One line");
        assert_eq!(u.key(Key::Copy), copy("Đây là dòng một và dòng hai"));
        // The switch stays reachable once it is on.
        press(&mut u, "One line");
        assert_eq!(u.key(Key::Copy), copy("Đây là dòng một\nvà dòng hai"));
    }

    #[test]
    fn shift_click_adds_and_removes_lines_in_reading_order() {
        let mut u = ui();
        click(&mut u, (45, 280), false, 0);
        click(&mut u, (45, 255), true, 1000);
        assert_eq!(u.picked, Picked::Lines(vec![2, 3]));
        assert_eq!(u.text().unwrap(), "Đây là dòng một\nvà dòng hai");
        click(&mut u, (45, 280), true, 1100);
        assert_eq!(u.picked, Picked::Lines(vec![2]));
        // Shift reaches the plain line under a link.
        let mut u = ui();
        click(&mut u, (45, 135), true, 0);
        assert_eq!(u.picked, Picked::Lines(vec![1]));
    }

    #[test]
    fn shift_reaches_the_line_under_the_bar() {
        let mut u = ui();
        click(&mut u, (45, 260), false, 0);
        assert!(u.bar_rect.contains((200, 290)));
        click(&mut u, (200, 290), false, 1000);
        assert_eq!(u.picked, Picked::Lines(vec![2]));
        click(&mut u, (200, 290), true, 2000);
        assert_eq!(u.picked, Picked::Lines(vec![2, 3]));
        // Without Shift the buttons work again.
        assert_eq!(press(&mut u, "Copy"), copy("Đây là dòng một\nvà dòng hai"));
    }

    #[test]
    fn searching_mail_and_calling() {
        let mut u = ui();
        click(&mut u, (300, 410), false, 0);
        assert_eq!(press(&mut u, "Copy address"), copy("me@example.com"));
        assert_eq!(
            press(&mut u, "Write e-mail"),
            Outcome::Do(Action::Open("mailto:me@example.com".into()))
        );
        let mut u = Ui::new(1000, 700, 1.0, false);
        u.set_text(vec![Line {
            text: "Gọi 0912 345 678".into(),
            rect: rect(30, 400, 350, 20),
        }]);
        click(&mut u, (300, 410), false, 0);
        assert_eq!(u.bar.len(), 1);
        assert_eq!(press(&mut u, "Copy number"), copy("0912345678"));
        u.calls = true;
        u.place();
        assert_eq!(
            press(&mut u, "Call"),
            Outcome::Do(Action::Call("0912345678".into()))
        );
        let mut u = ui();
        click(&mut u, (45, 410), true, 0);
        assert_eq!(
            press(&mut u, "Search the web"),
            Outcome::Do(Action::Search("write to me@example.com".into()))
        );
    }

    #[test]
    fn a_code_that_is_no_address_can_only_be_copied() {
        let mut u = ui();
        click(&mut u, (650, 350), false, 0);
        assert_eq!(u.bar.len(), 1);
        assert_eq!(press(&mut u, "Copy text"), copy("WIFI:S:home;;"));
        for (t, yes) in [
            ("https://example.com/a", true),
            ("HTTP://EXAMPLE.COM", true),
            ("mailto:a@b.example", true),
            ("javascript:alert(1)", false),
            ("file:///etc/passwd", false),
            ("https://a.example https://b.example", false),
            ("plain", false),
        ] {
            assert_eq!(openable(t), yes, "{t}");
        }
    }

    #[test]
    fn finding_text_with_and_without_marks() {
        let mut u = ui();
        u.key(Key::Find);
        "dong".chars().for_each(|c| {
            u.key(Key::Char(c));
        });
        assert_eq!(u.matches(), [2, 3]);
        for _ in 0..4 {
            u.key(Key::Backspace);
        }
        assert!(u.matches().is_empty());
        "Một".chars().for_each(|c| {
            u.key(Key::Char(c));
        });
        assert_eq!(u.matches(), [2]);
        u.key(Key::Enter);
        assert_eq!(u.picked, Picked::Lines(vec![2]));
        // Escape leaves the search first, then the overlay.
        assert_eq!(u.key(Key::Escape), Outcome::Stay);
        assert_eq!(u.key(Key::Escape), Outcome::Close);
    }

    #[test]
    fn colours() {
        let mut u = Ui::new(1000, 700, 1.0, true);
        u.motion((5, 5), false);
        assert_eq!(
            u.button(MouseButton::Left, true, false, 0, hex),
            copy("#102030")
        );
        assert_eq!(
            ui().button(MouseButton::Middle, true, false, 0, hex),
            copy("#102030")
        );
        assert_eq!(
            ui().button(MouseButton::Right, true, false, 0, hex),
            Outcome::Close
        );
    }

    #[test]
    fn c_switches_to_colours_and_back() {
        let mut u = ui();
        click(&mut u, (45, 260), false, 0);
        u.key(Key::Char('c'));
        assert!(u.picker && u.bar.is_empty() && u.pointer() == Pointer::Cross);
        u.motion((45, 260), false);
        assert_eq!(
            u.button(MouseButton::Left, true, false, 900, hex),
            copy("#102030")
        );
        u.key(Key::Char('c'));
        assert!(!u.picker);
        let mut only = Ui::new(1000, 700, 1.0, true);
        only.key(Key::Char('c'));
        assert!(only.picker);
    }

    #[test]
    fn the_bar_is_always_on_the_screen_and_holds_its_buttons() {
        for (a, b) in [
            ((0, 0), (30, 30)),
            ((960, 660), (999, 699)),
            ((0, 0), (999, 699)),
            ((0, 600), (999, 699)),
        ] {
            let mut u = ui();
            drag(&mut u, a, b, false);
            let all = rect(0, 0, 1000, 700);
            assert_eq!(u.bar_rect.intersect(&all), u.bar_rect);
            assert!(u.bar.iter().all(|(_, r)| r.intersect(&u.bar_rect) == *r));
            assert!(u.bar.windows(2).all(|w| w[0].1.right() < w[1].1.x));
        }
    }

    #[test]
    fn text_that_arrives_during_a_drag_does_not_end_it() {
        let mut u = Ui::new(1000, 700, 1.0, false);
        u.motion((20, 240), false);
        u.button(MouseButton::Left, true, false, 0, hex);
        u.motion((200, 300), false);
        u.set_text(ui().lines);
        u.motion((400, 305), false);
        u.button(MouseButton::Left, false, false, 300, hex);
        assert!(u.bar.iter().any(|b| b.0.label == "Copy text"));
    }
}
