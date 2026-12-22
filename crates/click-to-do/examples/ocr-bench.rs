//! Accuracy and time of the text pipeline on made-up screens (`click_to_do::demo`).
//! ocr-bench <detector.onnx> [key=value ...]: w h scale size div height pad border threads runs show=1 save=<dir>;
//! slim network in tiles: cal=<file> tw th edge, int=1: in integers; npu=1: on the NPU (after click-to-do setup), open=1: loaded anew for every screen
use click_to_do::demo::{self, Look};
use click_to_do::detect::{self, Cnn, Tiles};
use click_to_do::npu::Npu;
use click_to_do::paint::Font;
use click_to_do::quant::Calibration;
use click_to_do::read;
use click_to_do::tesseract::Tuning;
use std::collections::HashMap;
use std::time::Instant;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let o: HashMap<&str, &str> = a[1..].iter().filter_map(|s| s.split_once('=')).collect();
    let n = |k: &str, d: f64| o.get(k).map_or(d, |v| v.parse().unwrap());
    let (w, h, scale) = (
        n("w", 2560.0) as i32,
        n("h", 1600.0) as i32,
        n("scale", 1.5),
    );
    let tuning = Tuning {
        height: n("height", Tuning::default().height as f64) as usize,
        pad: n("pad", Tuning::default().pad as f64) as i32,
        border: n("border", Tuning::default().border as f64) as usize,
    };
    let threads = n("threads", read::READERS as f64) as usize;
    let show = n("show", 0.0) > 0.0;
    let d = match o.get("cal") {
        None => Cnn::open(a[0].as_ref()).unwrap(),
        Some(f) => {
            let c = Calibration::parse(&std::fs::read_to_string(f).unwrap()).unwrap();
            let tiles = Tiles {
                w: n("tw", 320.0) as usize,
                h: n("th", 384.0) as usize,
                edge: n("edge", 16.0) as usize,
            };
            match n("int", 0.0) > 0.0 {
                false => Cnn::slim(a[0].as_ref(), &c.gates, tiles).unwrap(),
                true => Cnn::integer(a[0].as_ref(), &c, tiles).unwrap(),
            }
        }
    };
    let mut npu = (n("npu", 0.0) > 0.0).then(|| Npu::open(&detect::npu_dirs()).unwrap());
    let files = [
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/Adwaita/AdwaitaMono-Regular.ttf",
        "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/noto/NotoSerif-Regular.ttf",
    ];
    let fonts: Vec<Font> = files.iter().filter_map(|f| Font::first(&[f])).collect();
    let (mut det, mut rec, mut all) = (vec![], vec![], vec![]);
    let (mut chars, mut edits, mut marks, mut marks_ok, mut missed, mut lines, mut exact) =
        (0, 0, 0, 0, 0, 0, 0);
    let mut extra = 0;
    for run in 0..n("runs", 6.0) as usize {
        let look = Look {
            w,
            h,
            scale: scale as f32,
            dark: run % 2 == 0,
            size: n("size", 14.0) as f32,
        };
        let fonts: Vec<&Font> = fonts.iter().cycle().skip(run).take(fonts.len()).collect();
        let (p, truth) = demo::text_screen(&look, &fonts, run * 7);
        if let Some(dir) = o.get("save") {
            std::fs::write(
                format!("{dir}/screen{run}.png"),
                p.crop(&p.all()).png().unwrap(),
            )
            .unwrap();
        }
        let t = Instant::now();
        let div = n("div", scale * click_to_do::detect::SHRINK);
        let boxes = match npu.as_mut() {
            None => d.lines_at(&p, div),
            Some(npu) => {
                if n("open", 0.0) > 0.0 {
                    *npu = Npu::open(&detect::npu_dirs()).unwrap();
                }
                npu.lines_at(&p, div).unwrap()
            }
        };
        det.push(t.elapsed().as_secs_f64() * 1e3);
        let got = read::lines(&p, &boxes, threads, tuning, |_| {}).unwrap();
        all.push(t.elapsed().as_secs_f64() * 1e3);
        if npu.is_some() && o.contains_key("int") {
            assert_eq!(boxes, d.lines_at(&p, div), "not the reference's boxes");
        }
        rec.push(all[run] - det[run]);
        extra += got
            .iter()
            .filter(|g| !truth.iter().any(|t| t.rect.touches(&g.rect)))
            .count();
        for t in &truth {
            let g = demo::text_over(&got, &t.rect);
            let (e, ok) = demo::compare(&t.text, &g);
            lines += 1;
            missed += usize::from(g.is_empty());
            exact += usize::from(e == 0);
            edits += e;
            chars += ok.len();
            for (c, ok) in t.text.chars().zip(ok) {
                if click_to_do::text::marked(c) {
                    marks += 1;
                    marks_ok += usize::from(ok);
                }
            }
            if show && e > 0 {
                println!("- {}\n+ {g}", t.text);
            }
        }
    }
    let q = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        format!(
            "p50 {:.0} p99 {:.0}",
            v[v.len() / 2],
            v[(v.len() * 99 / 100).min(v.len() - 1)]
        )
    };
    println!(
        "{lines} lines ({:.0} a screen): characters {:.2} %, marked letters {:.2} % of {marks}, exact lines {:.1} %, missed {missed}, extra {extra}",
        lines as f64 / det.len() as f64,
        100.0 * (1.0 - edits as f64 / chars as f64),
        100.0 * marks_ok as f64 / marks as f64,
        100.0 * exact as f64 / lines as f64,
    );
    println!(
        "ms: detect {}, read {}, all {}",
        q(&mut det),
        q(&mut rec),
        q(&mut all)
    );
}
