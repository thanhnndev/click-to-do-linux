//! The detector's design on the NPU: plan, build, compare every tensor with the integer reference on noise, time.
//! npu <det.onnx> <cal> [cols=8 most=4 part=a..b n=200 plan=1 defs=-DKERNEL_NOP w=320 h=384]
use click_to_do::quant::{Calibration, Quantised};
use g14d_npu::host::Design;
use g14d_npu::ops::{cache, cnn};
use g14d_npu::toolchain::Toolchain;
use std::collections::HashMap;
use std::time::Instant;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let o: HashMap<&str, &str> = a[2..].iter().filter_map(|s| s.split_once('=')).collect();
    let n = |k: &str, d: usize| o.get(k).map_or(d, |v| v.parse().unwrap());
    let cal = Calibration::parse(&std::fs::read_to_string(&a[1]).unwrap()).unwrap();
    let q = Quantised::load(
        &std::fs::read(&a[0]).unwrap(),
        &cal,
        n("h", 384),
        n("w", 320),
    )
    .unwrap();
    let cols = n("cols", 8);
    let p = cnn::plan(&q.shapes, &q.steps, n("most", 4))
        .unwrap()
        .wide(cols);
    print!("{}", p.describe());
    println!("{} stages, buffers {:?}", p.stages(), p.sizes);
    if o.contains_key("plan") {
        return;
    }
    let part: Vec<usize> = o.get("part").map_or(vec![0, p.stages()], |v| {
        v.split("..").map(|n| n.parse().unwrap()).collect()
    });
    let defs: Vec<String> = o
        .get("defs")
        .map(|v| v.split(' ').map(String::from).collect())
        .unwrap_or_default();
    let tc = Toolchain::discover().unwrap();
    let t = Instant::now();
    let cuts: Vec<usize> = o.get("cuts").map_or(vec![], |v| {
        v.split(',').map(|n| n.parse().unwrap()).collect()
    });
    let elf = match cuts.is_empty() {
        true => p.build(part[0]..part[1], &defs, &cache::root(), Some(&tc)),
        false => p.build_cut(&cuts, &cache::root(), Some(&tc)),
    }
    .unwrap();
    println!(
        "{} {} KB, built in {:.1} s",
        elf.display(),
        std::fs::metadata(&elf).unwrap().len() / 1024,
        t.elapsed().as_secs_f32()
    );
    let mut s = 1u32;
    let shape = q.shapes[0];
    let xs: Vec<Vec<i8>> = (0..cols)
        .map(|k| {
            (0..shape.0 * shape.1 * shape.2)
                .map(|i| {
                    s ^= s << 13;
                    s ^= s >> 17;
                    s ^= s << 5;
                    // Blobs and noise.
                    (((s % 256) as i32 - 128) * ((i / 64 + k) % 5) as i32 / 4) as i8
                })
                .collect()
        })
        .collect();
    let t = Instant::now();
    let names: Vec<String> = (0..=cuts.len())
        .map(|i| format!("main:{}", g14d_npu::mlir::sequence(i)))
        .collect();
    let names: Vec<&str> = names.iter().map(|s| &s[..]).collect();
    let mut d = Design::full_elf_entries(&elf, &names, n("priority", 0) as u32).unwrap();
    println!("context after {:.1} ms", t.elapsed().as_secs_f32() * 1e3);
    let total = p.totals();
    for n in total {
        d.add_buffer(n).unwrap();
    }
    println!("opened in {:.1} ms", t.elapsed().as_secs_f32() * 1e3);
    d.buffer_mut(cnn::PRM)[..p.params.len()].copy_from_slice(&p.params);
    for (x, b) in xs.iter().zip(d.buffer_mut(cnn::IN).chunks_mut(p.sizes[0])) {
        let mut v = vec![0i8; p.sizes[0]];
        cnn::to_layout(x, shape, &mut v);
        b.iter_mut().zip(v).for_each(|(b, v)| *b = v as u8);
    }
    let t = Instant::now();
    d.dispatch(0b1111, 0b1100, 5000).unwrap();
    println!("first dispatch {:.1} ms", t.elapsed().as_secs_f32() * 1e3);
    for i in 1..names.len() {
        d.select(i);
        d.dispatch(0, 0b1100, 5000).unwrap();
    }
    if defs.is_empty() && part == [0, p.stages()] {
        let mut bad = 0;
        for (k, x) in xs.into_iter().enumerate() {
            let want = cnn::forward(&q.shapes, &q.steps, x);
            for (t, b, read) in p.tensors(&q.shapes) {
                let one = &d.buffer(b)[k * p.sizes[b]..][..p.sizes[b]];
                let one: Vec<i8> = one.iter().map(|v| *v as i8).collect();
                let wrong = read(&one)
                    .iter()
                    .zip(&want[t])
                    .filter(|(a, b)| a != b)
                    .count();
                if wrong > 0 {
                    println!(
                        "column {k} tensor {t} {:?}: {wrong} of {} differ",
                        q.shapes[t],
                        want[t].len()
                    );
                }
                bad += wrong;
            }
        }
        println!("{bad} values differ from the reference");
    }
    for (i, name) in names.iter().enumerate() {
        d.select(i);
        let mut v: Vec<f64> = (0..n("n", 200))
            .map(|_| {
                let t = Instant::now();
                d.dispatch(1, 1 << cnn::OUT, 5000).unwrap();
                t.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        v.sort_by(f64::total_cmp);
        println!(
            "{name}: dispatch p50 {:.3} ms, p99 {:.3} ms",
            v[v.len() / 2],
            v[v.len() * 99 / 100]
        );
    }
}
