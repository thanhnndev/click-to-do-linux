//! How long painting takes: the note, the bar, the light on the words, the whole screen. 2880×1800 at 2x, one thread.
use click_to_do::draw::{Fonts, changed, items, paint};
use click_to_do::geom::rect;
use click_to_do::motion::Motion;
use click_to_do::picture::Picture;
use click_to_do::text::Line;
use click_to_do::ui::{MouseButton, Ui};
use std::time::Instant;

fn main() {
    let p = Picture::new(2880, 1800).unwrap();
    let mut to = Picture::new(2880, 1800).unwrap();
    let fonts = Fonts::load().expect("no font");
    let mut ui = Ui::new(2880, 1800, 2.0, false);
    let mut m = Motion::new(true, 1800);
    let (mut shown, mut at) = (Vec::new(), 0.0);
    let mut run = |what: &str, ui: &Ui, at: &mut f64| {
        let mut t = Vec::new();
        for _ in 0..60 {
            let start = Instant::now();
            let new = items(ui, &p, Some(&fonts), &[], &mut m, *at);
            for r in changed(&shown, &new) {
                paint(&mut to, &p, &new, Some(&fonts), 35, &r);
            }
            shown = new;
            t.push(start.elapsed().as_secs_f64() * 1e3);
            *at += 8.3;
        }
        let first = t[0];
        t.sort_by(f64::total_cmp);
        println!(
            "{what:28} first {first:5.2}  p90 {:5.2}  max {:5.2} ms",
            t[54], t[59]
        );
    };
    run("note", &ui, &mut at);
    let line = |i: i32| Line {
        text: "Đường Nguyễn Huệ, phường Bến Nghé 0912 345 678".into(),
        rect: rect(100 + i % 2 * 1400, 100 + i / 2 * 50, 1100, 44),
    };
    ui.set_text((0..64).map(line).collect());
    run("words light up", &ui, &mut at);
    ui.motion((300, 420), false);
    ui.button(MouseButton::Left, true, false, 0, |_| String::new());
    ui.button(MouseButton::Left, false, false, 9, |_| String::new());
    run("bar", &ui, &mut at);
    for i in 0..3 {
        let start = Instant::now();
        paint(&mut to, &p, &shown, Some(&fonts), 35, &p.all());
        println!(
            "whole screen {i} {:26.2} ms",
            start.elapsed().as_secs_f64() * 1e3
        );
    }
}
