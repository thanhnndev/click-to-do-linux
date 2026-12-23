//! The icons of the bar: a few strokes each on a 24 by 24 grid, drawn at any size.

use crate::geom::Rect;
use crate::paint::{Canvas, Color};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Copy,
    Open,
    Search,
    Mail,
    Phone,
    Image,
    Text,
    Hide,
    Save,
    Join,
}

/// Lines through points, and how thick they are.
type Stroke = (Vec<(f32, f32)>, f32);

const THIN: f32 = 2.0;

fn arc((x, y): (f32, f32), r: f32, from: f32, to: f32) -> Vec<(f32, f32)> {
    let n = ((to - from).abs() / 12.0).ceil().max(1.0);
    (0..=n as i32)
        .map(|i| {
            let a = (from + (to - from) * i as f32 / n).to_radians();
            (x + r * a.cos(), y + r * a.sin())
        })
        .collect()
}

/// A closed rectangle with round corners.
fn frame(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<(f32, f32)> {
    let (a, b) = (x + w, y + h);
    let mut p = arc((x + r, y + r), r, 180.0, 270.0);
    p.extend(arc((a - r, y + r), r, 270.0, 360.0));
    p.extend(arc((a - r, b - r), r, 0.0, 90.0));
    p.extend(arc((x + r, b - r), r, 90.0, 180.0));
    p.push(p[0]);
    p
}

fn strokes(i: Icon) -> Vec<Stroke> {
    let thin = |v: Vec<Vec<(f32, f32)>>| v.into_iter().map(|p| (p, THIN)).collect::<Vec<_>>();
    match i {
        Icon::Copy => thin(vec![
            frame(9.0, 9.0, 12.0, 12.0, 2.5),
            vec![
                (5.5, 15.0),
                (4.6, 14.7),
                (3.5, 13.8),
                (3.0, 12.5),
                (3.0, 5.5),
                (3.7, 3.7),
                (5.5, 3.0),
                (12.5, 3.0),
                (13.8, 3.5),
                (14.7, 4.6),
                (15.0, 5.5),
            ],
        ]),
        Icon::Open => thin(vec![
            vec![(14.0, 3.5), (20.5, 3.5), (20.5, 10.0)],
            vec![(20.0, 4.0), (11.0, 13.0)],
            vec![
                (18.5, 14.0),
                (18.5, 18.5),
                (17.5, 20.5),
                (5.5, 20.5),
                (3.5, 18.5),
                (3.5, 7.0),
                (5.0, 5.5),
                (10.0, 5.5),
            ],
        ]),
        Icon::Search => thin(vec![
            arc((10.5, 10.5), 7.0, 0.0, 360.0),
            vec![(15.7, 15.7), (20.5, 20.5)],
        ]),
        Icon::Mail => thin(vec![
            frame(2.5, 4.5, 19.0, 15.0, 2.5),
            vec![(3.5, 7.0), (12.0, 13.0), (20.5, 7.0)],
        ]),
        Icon::Phone => vec![
            (arc((19.5, 4.5), 13.0, 95.0, 175.0), 3.0),
            (vec![(5.4, 4.6), (8.0, 8.4)], 4.6),
            (vec![(15.6, 16.0), (19.4, 18.6)], 4.6),
        ],
        Icon::Image => thin(vec![
            frame(3.0, 3.0, 18.0, 18.0, 2.5),
            arc((8.7, 8.7), 1.7, 0.0, 360.0),
            vec![(4.0, 19.5), (15.5, 11.0), (20.5, 15.5)],
        ]),
        Icon::Text => thin(vec![
            vec![(4.5, 7.5), (4.5, 4.5), (19.5, 4.5), (19.5, 7.5)],
            vec![(12.0, 4.5), (12.0, 19.5)],
            vec![(9.0, 19.5), (15.0, 19.5)],
        ]),
        Icon::Hide => thin(vec![
            arc((12.0, 18.5), 12.0, 213.0, 327.0),
            arc((12.0, 5.5), 12.0, 33.0, 147.0),
            arc((12.0, 12.0), 2.6, 0.0, 360.0),
            vec![(4.0, 3.5), (20.0, 20.5)],
        ]),
        Icon::Save => thin(vec![
            vec![(12.0, 3.5), (12.0, 15.0)],
            vec![(7.0, 10.0), (12.0, 15.0), (17.0, 10.0)],
            vec![
                (3.5, 15.5),
                (3.5, 18.5),
                (5.5, 20.5),
                (18.5, 20.5),
                (20.5, 18.5),
                (20.5, 15.5),
            ],
        ]),
        Icon::Join => thin(vec![
            vec![
                (3.5, 6.0),
                (17.0, 6.0),
                (19.6, 7.2),
                (20.5, 9.5),
                (19.6, 11.8),
                (17.0, 13.0),
                (5.0, 13.0),
            ],
            vec![(9.0, 8.8), (4.8, 13.0), (9.0, 17.2)],
        ]),
    }
}

fn to_line((x, y): (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx * dx + dy * dy;
    let t = if len > 0.0 {
        (((x - a.0) * dx + (y - a.1) * dy) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (x - a.0 - t * dx).hypot(y - a.1 - t * dy)
}

pub fn draw(c: &mut Canvas, r: &Rect, i: Icon, color: Color) {
    let strokes = strokes(i);
    let k = r.w as f32 / 24.0;
    let inside = r.intersect(&c.area());
    for y in inside.y..inside.bottom() {
        for x in inside.x..inside.right() {
            let p = (
                (x as f32 + 0.5 - r.x as f32) / k,
                (y as f32 + 0.5 - r.y as f32) / k,
            );
            let d = strokes
                .iter()
                .flat_map(|(s, w)| s.windows(2).map(move |s| to_line(p, s[0], s[1]) - w / 2.0))
                .fold(f32::MAX, f32::min);
            c.dot(x, y, color, (0.5 - d * k).clamp(0.0, 1.0));
        }
    }
}
