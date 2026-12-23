//! The slim detector ([`crate::slim`]) in 8-bit integers, as `g14d_npu::ops::cnn` runs it on the NPU.
//!
//! Every channel of every tensor has its own scale; `real = scale * (q - zero) + shift`. The zero lets an activation
//! that is almost never negative use all 256 values; it and the shift disappear into the bias of the convolution that
//! reads the tensor.

use crate::cnn::{Act, Conv, Op, Step, Tensor};
use g14d_npu::ops::cnn;

/// What calibration found: the gates' mean values, and the largest value of every channel of every slim tensor.
#[derive(Debug, Clone, PartialEq)]
pub struct Calibration {
    pub gates: Vec<Vec<f32>>,
    pub top: Vec<Vec<f32>>,
}

impl Calibration {
    /// A line of numbers per gate, an empty line, a line per tensor.
    pub fn text(&self) -> String {
        let lines = |v: &[Vec<f32>]| -> String {
            v.iter()
                .map(|l| {
                    l.iter()
                        .map(|x| format!("{x:.4}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                        + "\n"
                })
                .collect()
        };
        lines(&self.gates) + "\n" + &lines(&self.top)
    }
    pub fn parse(t: &str) -> Option<Calibration> {
        let lines = |t: &str| -> Option<Vec<Vec<f32>>> {
            t.lines()
                .map(|l| l.split(' ').map(|v| v.parse().ok()).collect())
                .collect()
        };
        let (gates, top) = t.split_once("\n\n")?;
        Some(Calibration {
            gates: lines(gates)?,
            top: lines(top)?,
        })
    }
}

/// Mean and deviation the network was trained with, blue first.
pub const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
pub const STD: [f32; 3] = [0.229, 0.224, 0.225];

/// Stored value of a zero under HardSwish: below it is room for its smallest value, -3/8.
const ZERO: i8 = -96;
/// Largest gain of a channel over the smallest in one convolution.
const SPREAD: f32 = 512.0;
/// Logits beyond this are as good as certain.
pub const CERTAIN: f32 = 8.0;

/// How the channels of a tensor are stored.
#[derive(Debug, Clone, Default)]
pub struct Store {
    pub scale: Vec<f32>,
    pub zero: Vec<i32>,
    pub shift: Vec<f32>,
}

impl Store {
    pub fn real(&self, c: usize, q: i8) -> f32 {
        self.scale[c] * (q as i32 - self.zero[c]) as f32 + self.shift[c]
    }
    pub fn int(&self, c: usize, v: f32) -> i8 {
        ((v - self.shift[c]) / self.scale[c] + self.zero[c] as f32).round() as i8
    }
}

pub struct Quantised {
    pub shapes: Vec<cnn::Shape>,
    pub steps: Vec<cnn::Step>,
    /// real = scale · q for the logits.
    pub out: f32,
    pub stores: Vec<Store>,
    /// Slim tensor of every tensor here.
    pub slim: Vec<usize>,
}

impl Quantised {
    pub fn load(onnx: &[u8], cal: &Calibration, h: usize, w: usize) -> Result<Quantised, String> {
        let steps = crate::slim::steps(&crate::cnn::Net::steps(onnx)?, &cal.gates)?;
        quantise(&steps, &cal.top, h, w)
    }
}

/// The slim network's input: a pixel's value − 128 in the first 12 channels, nothing in the others.
pub fn pixels() -> Store {
    let colour = |c: usize| c / 4;
    Store {
        scale: (0..16)
            .map(|c| {
                if c < 12 {
                    1.0 / 255.0 / STD[colour(c)]
                } else {
                    1.0
                }
            })
            .collect(),
        zero: (0..16).map(|c| if c < 12 { -128 } else { 0 }).collect(),
        shift: (0..16)
            .map(|c| {
                if c < 12 {
                    -MEAN[colour(c)] / STD[colour(c)]
                } else {
                    0.0
                }
            })
            .collect(),
    }
}

/// The network for pieces of `h` × `w` pixels.
pub(crate) fn quantise(
    steps: &[Step],
    top: &[Vec<f32>],
    h: usize,
    w: usize,
) -> Result<Quantised, String> {
    let mut q = Quantised {
        shapes: vec![(16, h / 2, w / 2)],
        steps: Vec::new(),
        out: CERTAIN / 127.0,
        stores: Vec::new(),
        slim: vec![0],
    };
    let mut stores = vec![pixels()];
    // Slim tensor → the tensors it is made of here; concatenations are not steps.
    let mut parts: Vec<Vec<usize>> = vec![vec![0]];
    if top.len() != steps.len() {
        return Err("the calibration is of another network".into());
    }
    for (i, s) in steps.iter().enumerate() {
        let inputs: Vec<usize> = s.inputs.iter().flat_map(|&t| parts[t].clone()).collect();
        if matches!(s.op, Op::Concat) {
            parts.push(inputs);
            continue;
        }
        let mut from = Store::default();
        for &t in &inputs {
            from.scale.extend(&stores[t].scale);
            from.zero.extend(&stores[t].zero);
            from.shift.extend(&stores[t].shift);
        }
        let (_, hi, wi) = q.shapes[inputs[0]];
        let last = i + 1 == steps.len();
        let (op, store, shape) = match &s.op {
            Op::Nearest(2) => {
                let c = from.scale.len();
                (cnn::Op::Near2, from, (c, hi * 2, wi * 2))
            }
            Op::Conv(c) | Op::Up(c) => {
                let limit = if last {
                    vec![CERTAIN; c.cout]
                } else {
                    top[i].clone()
                };
                let (op, store) = convolution(c, &from, &limit)?;
                (op, store, (c.cout, hi / c.stride, wi / c.stride))
            }
            o => return Err(format!("step {i}: {o:?} on the NPU")),
        };
        q.steps.push(cnn::Step { op, inputs });
        q.shapes.push(shape);
        stores.push(store);
        q.slim.push(i + 1);
        parts.push(vec![q.steps.len()]);
    }
    q.stores = stores;
    Ok(q)
}

fn convolution(c: &Conv, from: &Store, top: &[f32]) -> Result<(cnn::Op, Store), String> {
    let kk = c.k * c.k;
    let per = c.w.len() / c.cout;
    let input = |o: usize, j: usize| if c.depthwise { o } else { j / kk };
    // A channel that hardly moves keeps a usable scale.
    let most = top.iter().fold(0f32, |a, v| a.max(*v));
    let swish = c.act == Act::HardSwish;
    let (gain, shift) = c.post;
    if !swish && c.post != (1.0, 0.0) || matches!(c.act, Act::HardSigmoid(_)) || gain <= 0.0 {
        return Err("activation the NPU does not have".into());
    }
    let zero = if swish { ZERO as i32 } else { 0 };
    let so: Vec<f32> = top
        .iter()
        .map(|t| {
            let t = t.max(most / 64.0).max(1e-6);
            match swish {
                true => ((t - shift).max(0.0) / (127 - zero) as f32)
                    .max(0.375 * gain / (128 + zero) as f32),
                false => t / 127.0,
            }
        })
        .collect();
    // Weights that act on the stored input, and the scale of the sum they make.
    let real: Vec<f32> = (0..c.w.len())
        .map(|i| c.w[i] * from.scale[input(i / per, i % per)])
        .collect();
    let mut sw: Vec<f32> = real
        .chunks(per)
        .map(|w| w.iter().fold(0f32, |a, v| a.max(v.abs())) / 127.0)
        .collect();

    // HardSwish: z has `a` steps to one, such that z * g / 2^shift2 is the stored output.
    let (mut shift2, mut a) = (0, vec![]);
    if swish {
        let cap = |o: usize| (32767.0 / ((top[o] - shift) / gain).max(3.0) / 1.1).min(5400.0);
        let need = |o: usize| 6.0 * so[o] / gain;
        shift2 = (0..c.cout)
            .map(|o| (need(o) * cap(o) * cap(o)).log2().floor() as i32)
            .min()
            .unwrap();
        a = (0..c.cout)
            .map(|o| ((shift2 as f32).exp2() / need(o)).sqrt())
            .collect();
    }
    // One step of the sum in steps of what follows the multiplier.
    let unit = |o: usize| if swish { 1.0 / a[o] } else { so[o] };
    let largest = (0..c.cout).map(|o| sw[o] / unit(o)).fold(0f32, f32::max);
    for (o, s) in sw.iter_mut().enumerate() {
        // Gains share one shift to 16 bits; the smallest keeps enough of them.
        *s = s.max(largest / SPREAD * unit(o));
    }
    let gains: Vec<f32> = (0..c.cout).map(|o| sw[o] / unit(o)).collect();
    // The sum of every channel, as large as it matters, fits 16 bits after `pre`.
    let reach = |o: usize| match swish {
        true => ((top[o] - shift) / gain).max(3.0) * 1.1,
        false => 127.5 * so[o],
    };
    let most = (0..c.cout).map(|o| reach(o) / sw[o]).fold(0f32, f32::max);
    let pre = (most / 32767.0).log2().ceil().max(0.0) as i32;
    let shift1 = (32767.0 / (largest * (pre as f32).exp2())).log2().floor() as i32;
    if shift1 < 0 {
        return Err("a gain too large for the multiplier".into());
    }
    let mut q = cnn::Conv {
        k: c.k,
        stride: c.stride,
        pad: [c.k / 2; 4],
        depthwise: c.depthwise,
        w: Vec::with_capacity(c.w.len()),
        b: Vec::with_capacity(c.cout),
        m: Vec::with_capacity(c.cout),
        pre,
        shift: shift1,
        relu: c.act == Act::Relu,
    };
    for o in 0..c.cout {
        let w: Vec<i8> = real[o * per..][..per]
            .iter()
            .map(|v| (v / sw[o]).round() as i8)
            .collect();
        let mut b = c.b[o];
        let mut z = 0i64;
        for (j, v) in w.iter().enumerate() {
            let i = input(o, j);
            b += c.w[o * per + j] * from.shift[i];
            z += *v as i64 * from.zero[i] as i64;
        }
        q.w.extend(w);
        q.b.push(((b / sw[o]).round().clamp(-1e9, 1e9) as i64 - z) as i32);
        q.m.push((gains[o] as f64 * ((pre + shift1) as f64).exp2()).round() as i16);
    }
    let store = Store {
        scale: so,
        zero: vec![zero; c.cout],
        shift: vec![shift; c.cout],
    };
    let more = cnn::More {
        swish: swish.then(|| cnn::Swish {
            t3: a.iter().map(|a| (3.0 * a).round() as i16).collect(),
            shift: shift2,
            off: ZERO,
        }),
        // Padding is a real zero, as in training.
        fill: c
            .depthwise
            .then(|| (0..c.cout).map(|o| from.int(o, 0.0)).collect()),
    };
    let op = match more == cnn::More::default() {
        true => cnn::Op::Conv(q),
        false => cnn::Op::With(q, more),
    };
    Ok((op, store))
}

/// The largest value of every channel of every tensor, leaving out the `clip` part of them.
pub struct Tops {
    /// Per tensor and channel, how often a value was in each step of [`Tops::bin`].
    seen: Vec<Vec<Vec<u32>>>,
}

const BINS: usize = 640;

impl Tops {
    pub fn new(tensors: usize) -> Tops {
        Tops {
            seen: vec![Vec::new(); tensors],
        }
    }
    /// 32 steps for every doubling, from 1/1024.
    fn bin(v: f32) -> usize {
        (((v.abs().max(1.0 / 1024.0)).log2() + 10.0) * 32.0).min(BINS as f32 - 1.0) as usize
    }
    /// Tensor `t` (1: the first step's) of the slim network on the CPU.
    pub fn add(&mut self, t: usize, x: &Tensor) {
        let s = &mut self.seen[t - 1];
        s.resize(x.c, vec![0; BINS]);
        for (c, s) in s.iter_mut().enumerate() {
            for y in 0..x.h {
                for xx in 0..x.w {
                    s[Self::bin(x.get(c, y, xx))] += 1;
                }
            }
        }
    }
    pub fn top(&self, clip: f64) -> Vec<Vec<f32>> {
        let one = |h: &Vec<u32>| {
            let mut left = (h.iter().map(|&n| n as f64).sum::<f64>() * clip) as u64;
            for (i, &n) in h.iter().enumerate().rev() {
                if n as u64 > left {
                    return ((i + 1) as f32 / 32.0 - 10.0).exp2();
                }
                left -= n as u64;
            }
            0.0
        };
        self.seen
            .iter()
            .map(|t| t.iter().map(one).collect())
            .collect()
    }
}
