//! The slim detector against the one it came from, on made-up screens.
//! slim <det.onnx> calibrate <out> <png>...  mean gates and largest values over many looks, <out>.<part left out>
//! slim <det.onnx> same <cal> <div> <png>...  the same lines in pictures as the original network?
//! slim <det.onnx> noise <cal> <png>...       error of every step in integers
//! slim <det.onnx> exact                   with a picture's own gates and no tiles: the same logits?
use click_to_do::demo::{self, Look};
use click_to_do::detect::{Cnn, NPU, Tiles};
use click_to_do::geom::Rect;
use click_to_do::paint::Font;
use click_to_do::picture::Picture;
use click_to_do::quant::{Calibration, Tops};

fn screen(i: usize, w: i32, h: i32) -> Picture {
    let files = [
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/Adwaita/AdwaitaMono-Regular.ttf",
        "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
    ];
    let fonts: Vec<Font> = files.iter().filter_map(|f| Font::first(&[f])).collect();
    let fonts: Vec<&Font> = fonts.iter().cycle().skip(i).take(fonts.len()).collect();
    let look = Look {
        w,
        h,
        scale: 1.5,
        dark: i.is_multiple_of(2),
        size: 11.0 + (i % 5) as f32 * 2.0,
    };
    demo::text_screen(&look, &fonts, 100 + i * 11).0
}

/// A PNG file as a frozen screen.
fn picture(path: &str) -> Picture {
    let mut d = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    d.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = d.read_info().unwrap();
    let mut b = vec![0; r.output_buffer_size().unwrap()];
    let i = r.next_frame(&mut b).unwrap();
    let n = i.color_type.samples();
    let mut p = Picture::new(i.width as i32, i.height as i32).unwrap();
    let w = i.width as usize;
    for y in 0..p.h {
        let row = &b[y as usize * i.line_size..];
        for (d, s) in p.bytes_mut()[y as usize * w * 4..][..w * 4]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(row.chunks_exact(n))
        {
            let rgb = if n < 3 { [s[0]; 3] } else { [s[0], s[1], s[2]] };
            d.copy_from_slice(&[rgb[2], rgb[1], rgb[0], 255]);
        }
    }
    p
}

fn overlap(a: &Rect, b: &Rect) -> f64 {
    let area = |r: &Rect| r.w.max(0) as f64 * r.h.max(0) as f64;
    let i = area(&a.intersect(b));
    i / (area(a) + area(b) - i)
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let full = Cnn::open(a[0].as_ref()).unwrap();
    match a[1].as_str() {
        "calibrate" => {
            let mut sum: Vec<Vec<f32>> = Vec::new();
            let mut spread = Vec::new();
            // (picture, how much smaller the network sees it)
            let mut all: Vec<(Picture, f64)> =
                (0..12).map(|i| (screen(i, 2560, 1600), 2.25)).collect();
            all.extend(a[3..].iter().map(|f| (picture(f), 1.25)));
            let n = all.len();
            for (p, div) in &all {
                let g = full.gates(p, *div);
                if sum.is_empty() {
                    sum = g.iter().map(|g| vec![0.0; g.len()]).collect();
                    spread = g.iter().map(|g| vec![(1f32, 0f32); g.len()]).collect();
                }
                for (k, g) in g.iter().enumerate() {
                    for (c, v) in g.iter().enumerate() {
                        sum[k][c] += v / n as f32;
                        let s = &mut spread[k][c];
                        *s = (s.0.min(*v), s.1.max(*v));
                    }
                }
            }
            for s in &spread {
                let mut d: Vec<f32> = s.iter().map(|s| s.1 - s.0).collect();
                d.sort_by(f32::total_cmp);
                println!(
                    "{:4} channels, spread of a gate: median {:.3} max {:.3}",
                    d.len(),
                    d[d.len() / 2],
                    d[d.len() - 1]
                );
            }
            let slim = Cnn::slim(a[0].as_ref(), &sum, NPU).unwrap();
            let mut tops = Tops::new(slim.tensors());
            for (p, div) in &all {
                slim.tap(p, *div, |t, x| tops.add(t, x));
            }
            for clip in [0.0, 1e-5, 1e-4, 1e-3] {
                let c = Calibration {
                    gates: sum.clone(),
                    top: tops.top(clip),
                };
                std::fs::write(format!("{}.{clip:e}", a[2]), c.text()).unwrap();
            }
        }
        "noise" => {
            let c = Calibration::parse(&std::fs::read_to_string(&a[2]).unwrap()).unwrap();
            let int = Cnn::integer(a[0].as_ref(), &c, NPU).unwrap();
            let all: Vec<_> = a[3..].iter().map(|f| (picture(f), 1.0)).collect();
            print!("{}", int.noise(&all));
        }
        "same" => {
            let c = Calibration::parse(&std::fs::read_to_string(&a[2]).unwrap()).unwrap();
            let int = Cnn::integer(a[0].as_ref(), &c, NPU).unwrap();
            let slim = Cnn::slim(a[0].as_ref(), &c.gates, NPU).unwrap();
            let div: f64 = a[3].parse().unwrap();
            for f in &a[4..] {
                let p = picture(f);
                let want = full.lines_at(&p, div);
                print!(
                    "{:40} {:3} lines",
                    f.rsplit('/').next().unwrap(),
                    want.len()
                );
                for (name, d) in [("slim", &slim), ("int", &int)] {
                    let got = d.lines_at(&p, div);
                    let best =
                        |r: &Rect, v: &[Rect]| v.iter().map(|b| overlap(r, b)).fold(0.0, f64::max);
                    let lost = want.iter().filter(|r| best(r, &got) < 0.5).count();
                    let new = got.iter().filter(|r| best(r, &want) < 0.5).count();
                    let mean = want.iter().map(|r| best(r, &got)).sum::<f64>() / want.len() as f64;
                    print!("   {name}: {lost} lost {new} new, overlap {mean:.3}");
                }
                println!();
            }
        }
        _ => {
            let p = screen(3, 960, 960);
            let (w, h) = (320, 320);
            let g = full.gates(&p, 3.0);
            let slim = Cnn::slim(a[0].as_ref(), &g, Tiles { w, h, edge: 0 }).unwrap();
            let (x, y) = (full.map(&p, w, h), slim.map(&p, w, h));
            let d = x
                .iter()
                .zip(&y)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            println!(
                "largest difference of a logit {d}, logits {:?}",
                x.iter()
                    .fold((0f32, 0f32), |m, v| (m.0.min(*v), m.1.max(*v)))
            );
        }
    }
}
