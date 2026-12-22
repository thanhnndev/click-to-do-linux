//! Time the text detector: <model.onnx> <width> <height> [runs]. RAYON_NUM_THREADS sets the threads.
use click_to_do::cnn::{Net, Tensor};
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (w, h) = (a[2].parse().unwrap(), a[3].parse().unwrap());
    let t = Instant::now();
    let net = Net::load(&std::fs::read(&a[1]).unwrap()).unwrap();
    println!("load {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    let mut ms: Vec<f64> = (0..a.get(4).map_or(20, |n| n.parse().unwrap()))
        .map(|_| {
            let x = Tensor::from_fn(3, h, w, |c, y, x| ((x * y + c) % 7) as f32 / 7.0);
            let t = Instant::now();
            std::hint::black_box(net.run(x));
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    let first = ms[0];
    ms.sort_by(f64::total_cmp);
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    let hwm = s.lines().find(|l| l.starts_with("VmHWM")).unwrap();
    println!(
        "{w}x{h}: first {first:.0} p50 {:.0} max {:.0} ms  {hwm}",
        ms[ms.len() / 2],
        ms[ms.len() - 1]
    );
}
