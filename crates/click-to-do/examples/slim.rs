//! The slim detector against the one it came from, on made-up screens.
//! slim <det.onnx> calibrate <out>         mean gates and largest values over many looks, <out>.<part left out>
//! slim <det.onnx> exact                   with a picture's own gates and no tiles: the same logits?
use click_to_do::demo::{self, Look};
use click_to_do::detect::{Cnn, NPU, Tiles};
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
        dark: i % 2 == 0,
        size: 11.0 + (i % 5) as f32 * 2.0,
    };
    demo::text_screen(&look, &fonts, 100 + i * 11).0
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let full = Cnn::open(a[0].as_ref()).unwrap();
    match a[1].as_str() {
        "calibrate" => {
            let mut sum: Vec<Vec<f32>> = Vec::new();
            let mut spread = Vec::new();
            let n = 20;
            for i in 0..n {
                let g = full.gates(&screen(i, 2560, 1600), 2.25);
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
            for i in 0..n {
                slim.tap(&screen(i, 2560, 1600), 2.25, |t, x| tops.add(t, x));
            }
            for clip in [0.0, 1e-5, 1e-4, 1e-3] {
                let c = Calibration {
                    gates: sum.clone(),
                    top: tops.top(clip),
                };
                std::fs::write(format!("{}.{clip:e}", a[2]), c.text()).unwrap();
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
