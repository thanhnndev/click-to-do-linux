//! Looks at a made-up screen again and again on the NPU, as a load for whoever shares it (the microphone).
//! look-loop [secs=10 gap=200 rest=0 open=0 priority=640]: µs between dispatches, ms between looks, open=1: a new context each time
use click_to_do::demo::{self, Look};
use click_to_do::detect;
use click_to_do::npu::Npu;
use click_to_do::paint::Font;
use std::time::{Duration, Instant};

fn main() {
    let n = |k: &str, d: u64| {
        std::env::args()
            .find_map(|a| a.strip_prefix(&format!("{k}="))?.parse().ok())
            .unwrap_or(d)
    };
    let look = Look {
        w: 2880,
        h: 1800,
        scale: 2.0,
        dark: true,
        size: 14.0,
    };
    let f = Font::first(&["/usr/share/fonts/noto/NotoSans-Regular.ttf"]).expect("a font");
    let (p, _) = demo::text_screen(&look, &[&f], 0);
    let open = || {
        let mut d = Npu::open_with(&detect::npu_dirs(), n("priority", 0x280) as u32).unwrap();
        d.gap = Duration::from_micros(n("gap", d.gap.as_micros() as u64));
        d
    };
    let t = Instant::now();
    let mut d = open();
    print!("first open {:.1} ms, ", t.elapsed().as_secs_f64() * 1e3);
    let t = Instant::now();
    d.lines_at(&p, 3.0).unwrap();
    println!("first look {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    let (t, mut ms, mut failed) = (Instant::now(), vec![0.0], 0);
    while t.elapsed().as_secs() < n("secs", 10) {
        let one = Instant::now();
        if n("open", 0) > 0 {
            d = open();
        }
        if let Err(e) = d.lines_at(&p, 3.0) {
            println!("{e} after {:.0} ms", one.elapsed().as_secs_f64() * 1e3);
            failed += 1;
            d = open();
            continue;
        }
        ms.push(one.elapsed().as_secs_f64() * 1e3);
        std::thread::sleep(Duration::from_millis(n("rest", 0)));
    }
    ms.sort_by(f64::total_cmp);
    println!(
        "{} looks, {failed} failed, p50 {:.1} ms, p99 {:.1} ms",
        ms.len() - 1,
        ms[ms.len() / 2],
        ms[ms.len() * 99 / 100]
    );
}
