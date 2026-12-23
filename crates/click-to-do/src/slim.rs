//! The text detector with less in it: the same convolutions, but only operators the NPU has.
//!
//! * The gates (mean over the picture → two small layers → a factor per channel) become constants, their mean over
//!   made-up screens. A gate has one value per channel for the whole picture, and on screens it hardly moves.
//! * The neck has no activations: `lateral(a) + up(b)` is one convolution over `a` and `up(b)` side by side, and
//!   convolutions without an activation between them are one convolution.
//! * The first layer (3×3 at stride 2) reads the picture with each 2×2 square as channels, at stride 1.
//! * The last enlargement stays in its phases, as channels.

use crate::cnn::{Act, Conv, Net, Op, Step};

/// Tensor numbers of the loaded PP-OCRv5 mobile detector. The file is pinned by its sha256.
mod t {
    /// (gate, gated, `x + x * gate` instead of `x * gate`)
    pub const GATES: [(usize, usize, bool); 10] = [
        (25, 22, false),
        (31, 28, false),
        (45, 42, true),
        (51, 48, true),
        (57, 54, true),
        (63, 60, true),
        (75, 72, true),
        (81, 78, true),
        (87, 84, true),
        (93, 90, true),
    ];
    pub const STEPS: usize = 102;
}

/// Tensors whose mean values [`steps`] needs, in the order it wants them.
pub fn gates() -> impl Iterator<Item = usize> {
    t::GATES.iter().map(|g| g.0)
}

fn conv(s: &[Step], t: usize) -> Result<Conv, String> {
    match s.get(t - 1).map(|s| &s.op) {
        Some(Op::Conv(c) | Op::Up(c)) => Ok(c.clone()),
        o => Err(format!("tensor {t} is not made by a convolution: {o:?}")),
    }
}

/// `k * (l · x)`: a convolution after a 1×1 one without activation, as one.
fn after(k: &Conv, l: &Conv) -> Conv {
    assert!(l.k == 1 && !l.depthwise && l.act == Act::None && l.post == (1.0, 0.0) && !k.depthwise);
    assert_eq!(k.cin, l.cout);
    let kk = k.k * k.k;
    let mut c = k.clone();
    c.cin = l.cin;
    c.w = vec![0.0; k.cout * l.cin * kk];
    for o in 0..k.cout {
        for m in 0..k.cin {
            for t in 0..kk {
                let v = k.w[(o * k.cin + m) * kk + t];
                c.b[o] += v * l.b[m];
                for i in 0..l.cin {
                    c.w[(o * l.cin + i) * kk + t] += v * l.w[m * l.cin + i];
                }
            }
        }
    }
    c
}

/// `l · a + b` as a 1×1 convolution over `a` and `b` side by side. `a` has `pad` channels, the last ones unused.
fn plus(l: &Conv, pad: usize) -> Conv {
    let n = l.cout;
    let mut c = l.clone();
    c.cin = pad + n;
    c.w = vec![0.0; n * c.cin];
    for o in 0..n {
        c.w[o * c.cin..][..l.cin].copy_from_slice(&l.w[o * l.cin..][..l.cin]);
        c.w[o * c.cin + pad + o] = 1.0;
    }
    c
}

/// More output channels, all zero, up to a multiple of 8.
fn widen(mut c: Conv) -> Conv {
    let n = c.cout.next_multiple_of(8);
    c.w.resize(c.w.len() / c.cout * n, 0.0);
    c.b.resize(n, 0.0);
    c.cout = n;
    c
}

/// The first layer over 2×2 squares: 16 input channels, colour `c` of the pixel (dy, dx) in channel `c * 4 + dy * 2 +
/// dx`, the last four unused.
fn unshuffled(q: &Conv) -> Conv {
    let mut c = q.clone();
    (c.cin, c.stride) = (16, 1);
    c.w = vec![0.0; c.cout * 16 * 9];
    for o in 0..c.cout {
        for i in 0..3 {
            for t in 0..9 {
                // Offsets -1..=1 of the pixel, seen from the square: square -1 or 0, and the place in it.
                let (y, x) = (t / 3 + 1, t % 3 + 1);
                let (ch, tap) = (i * 4 + y % 2 * 2 + x % 2, y / 2 * 3 + x / 2);
                c.w[(o * 16 + ch) * 9 + tap] = q.w[(o * 3 + i) * 9 + t];
            }
        }
    }
    c
}

/// The slim network from the loaded one and the gates' mean values. Input `[16, h / 2, w / 2]` as [`unshuffled`]
/// wants it, output `[16, h / 4, w / 4]`: logits, channel `(y / 2 % 2 * 2 + x / 2 % 2) * 4 + y % 2 * 2 + x % 2`.
pub(crate) fn steps(full: &[Step], gates: &[Vec<f32>]) -> Result<Vec<Step>, String> {
    if full.len() != t::STEPS || gates.len() != t::GATES.len() {
        return Err("not the detector this was made for".into());
    }
    let mut full = full.to_vec();
    for (g, &(_, x, plus)) in gates.iter().zip(&t::GATES) {
        let mut c = conv(&full, x)?;
        if g.len() != c.cout {
            return Err(format!("gate {x}: {} values", g.len()));
        }
        let g: Vec<f32> = g.iter().map(|v| v + plus as u8 as f32).collect();
        let per = c.w.len() / c.cout;
        if c.act == Act::None {
            for o in 0..c.cout {
                c.w[o * per..][..per].iter_mut().for_each(|w| *w *= g[o]);
                c.b[o] *= g[o];
            }
            full[x - 1].op = Op::Conv(c);
        } else {
            // After an activation: into the 1×1 convolution that reads it, past the multiplication.
            let next = x + 5;
            let mut c = conv(&full, next)?;
            for (i, w) in c.w.iter_mut().enumerate() {
                *w *= g[i % c.cin];
            }
            full[next - 1].op = Op::Conv(c);
        }
    }
    let c = |t| conv(&full, t);
    let mut s: Vec<Step> = Vec::new();
    let mut add = |op: Op, inputs: &[usize]| {
        s.push(Step {
            op,
            inputs: inputs.to_vec(),
        });
        s.len()
    };
    let conv = Op::Conv;
    // Backbone.
    let mut x = add(conv(unshuffled(&c(1)?)), &[0]);
    let mut at = [0; 38];
    for t in (2..=22).chain([27, 28]).chain(33..=37) {
        x = add(conv(c(t)?), &[x]);
        at[t] = x;
    }
    // Neck.
    let n5 = add(conv(after(&c(42)?, &c(41)?)), &[x]);
    let s4 = add(conv(widen(c(40)?)), &[at[21]]);
    let u5 = add(Op::Nearest(2), &[n5]);
    let n4 = c(48)?;
    let j = add(Op::Concat, &[s4, u5]);
    let n4 = add(conv(plus(&n4, n4.cin.next_multiple_of(8))), &[j]);
    let s3 = add(conv(widen(c(39)?)), &[at[11]]);
    let u4 = add(Op::Nearest(2), &[n4]);
    let n3 = c(54)?;
    let j = add(Op::Concat, &[s3, u4]);
    let n3 = add(conv(plus(&n3, n3.cin.next_multiple_of(8))), &[j]);
    let s2 = add(conv(widen(c(38)?)), &[at[7]]);
    let u3 = add(Op::Nearest(2), &[n3]);
    let n2 = c(60)?;
    let j = add(Op::Concat, &[s2, u3]);
    let q2 = add(
        conv(after(&c(90)?, &plus(&n2, n2.cin.next_multiple_of(8)))),
        &[j],
    );
    // Every scale to a quarter of the picture, step by step.
    let q5 = add(conv(c(72)?), &[n5]);
    let q4 = add(conv(c(78)?), &[n4]);
    let q3 = add(conv(c(84)?), &[n3]);
    let u = add(Op::Nearest(2), &[q5]);
    let j = add(Op::Concat, &[u, q4]);
    let u = add(Op::Nearest(2), &[j]);
    let j = add(Op::Concat, &[u, q3]);
    let u = add(Op::Nearest(2), &[j]);
    let j = add(Op::Concat, &[u, q2]);
    // Head: the two enlargements as phases. The last layer sees each phase of the one before on its own.
    let h = add(conv(c(100)?), &[j]);
    let up = c(101)?;
    let h = add(conv(up.clone()), &[h]);
    let end = c(102)?;
    let (n, m) = (end.cin, end.cout);
    let mut e = end.clone();
    (e.cin, e.cout) = (4 * n, 4 * m);
    e.w = vec![0.0; 16 * m * n];
    e.b = (0..4 * m).map(|o| end.b[o % m]).collect();
    for p in 0..4 {
        for o in 0..m {
            for i in 0..n {
                e.w[(p * m + o) * 4 * n + i * 4 + p] = end.w[o * n + i];
            }
        }
    }
    add(conv(e), &[h]);
    Ok(s)
}

/// The slim network, runnable on the CPU.
pub fn net(onnx: &[u8], gates: &[Vec<f32>]) -> Result<Net, String> {
    Ok(Net::new(steps(&Net::steps(onnx)?, gates)?))
}
