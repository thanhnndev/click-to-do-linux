//! Puts the ends of a link, an address or a number where its words end in the picture. The reader gives places for whole
//! lines only, so the place inside a line is an estimate, off by up to a letter or two.

use crate::geom::{Rect, rect};
use crate::picture::Picture;
use crate::text::{Line, Link};

/// Columns without ink inside `r`, as (first, after the last), at least `least` wide.
fn gaps(p: &Picture, r: &Rect, least: i32) -> Vec<(i32, i32)> {
    let r = r.intersect(&p.all());
    let mut lo = vec![255u8; r.w.max(0) as usize];
    let mut hi = vec![0u8; lo.len()];
    // The outer rows may belong to the neighbours, or to a line under the text.
    let edge = r.h / 6;
    for y in r.y + edge..r.bottom() - edge {
        let row = &p.row(y)[r.x as usize * 4..][..lo.len() * 4];
        for ((v, lo), hi) in row.as_chunks::<4>().0.iter().zip(&mut lo).zip(&mut hi) {
            // Green carries most of the brightness.
            *lo = v[1].min(*lo);
            *hi = v[1].max(*hi);
        }
    }
    let (mut out, mut from) = (Vec::new(), None);
    for x in 0..=lo.len() {
        let empty = x < lo.len() && hi[x] - lo[x] < 40;
        match (empty, from) {
            (true, None) => from = Some(x),
            (false, Some(f)) => {
                if (x - f) as i32 >= least {
                    out.push((r.x + f as i32, r.x + x as i32));
                }
                from = None;
            }
            _ => {}
        }
    }
    out
}

pub fn links(p: &Picture, lines: &[Line], links: &mut [Link]) {
    for r in links.iter_mut().flat_map(|l| &mut l.rects) {
        let Some(line) = lines.iter().find(|l| l.rect.intersect(r) == *r) else {
            continue;
        };
        let l = line.rect;
        let gaps = gaps(p, &l, (l.h / 6).max(2));
        // The nearest gap to an estimated place, not farther than a letter or two.
        let near = |x: i32| {
            gaps.iter()
                .min_by_key(|g| ((g.0 + g.1) / 2 - x).abs())
                .filter(|g| ((g.0 + g.1) / 2 - x).abs() <= l.h)
        };
        let (mut a, mut b) = (r.x, r.right());
        if a > l.x + 1
            && let Some(g) = near(a)
        {
            a = g.1;
        }
        if b < l.right() - 1
            && let Some(g) = near(b)
        {
            b = g.0;
        }
        if b - a > l.h / 2 {
            *r = rect(a, r.y, b - a, r.h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::{Canvas, Color, Font};
    use crate::text::Kind;

    #[test]
    fn the_ends_are_where_the_word_is() {
        let Some(f) = Font::sans(false) else { return };
        let mut p = Picture::new(900, 60).unwrap();
        let (before, word, after) = ("Willi mmm: ", "me@example.com", " illi");
        let (black, white) = (Color(0, 0, 0, 1.0), Color(255, 255, 255, 1.0));
        let mut c = Canvas::new(p.bytes_mut(), 900, 60);
        c.fill(&rect(0, 0, 900, 60), white);
        let end = c.text(
            &f,
            30.0,
            (10.0, 40.0),
            black,
            &format!("{before}{word}{after}"),
        );
        let left = 10 + f.width(30.0, before) as i32;
        let right = left + f.width(30.0, word) as i32;
        let line = Line {
            text: String::new(),
            rect: rect(8, 12, end as i32 - 6, 38),
        };
        for off in [-20, 0, 18] {
            let mut l = [Link {
                kind: Kind::Mail,
                url: String::new(),
                rects: vec![rect(left + off, 12, right - left, 38)],
            }];
            links(&p, std::slice::from_ref(&line), &mut l);
            let r = l[0].rects[0];
            assert!(
                (r.x - left).abs() <= 4 && (r.right() - right).abs() <= 4,
                "{off} {r:?} {left} {right}"
            );
        }
    }
}
