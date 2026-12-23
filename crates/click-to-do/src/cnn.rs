//! A small fp32 CNN engine for the text detector (PP-OCRv5 mobile), on the CPU.
//!
//! Tensors are `[H + 2B][C/16][W + 2B][16]` with a border of `B` zeros that no operator ever writes, so convolutions
//! read their padding from the tensor itself. Constant scale and offset steps are folded into the convolutions at load
//! time; what is left is a short list of [`Op`]s. Rows are shared between threads with rayon; the inner loops use
//! AVX-512 or AVX2 when the CPU has them.

use crate::onnx::{self, Data, Model, Node};
use rayon::prelude::*;
use std::collections::HashMap;

/// Border on every side, enough for a 5×5 kernel.
const B: usize = 2;
/// Channels per block.
const V: usize = 16;

#[derive(Debug, Clone, Default)]
pub struct Tensor {
    pub c: usize,
    pub h: usize,
    pub w: usize,
    pub d: Vec<f32>,
}

impl Tensor {
    fn blocks(&self) -> usize {
        self.c.div_ceil(V)
    }
    /// Floats from one pixel row to the next block of the same row.
    fn block(&self) -> usize {
        (self.w + 2 * B) * V
    }
    /// Floats from one row to the next.
    fn row(&self) -> usize {
        self.block() * self.blocks()
    }
    fn at(&self, c: usize, y: usize, x: usize) -> usize {
        (y + B) * self.row() + (c / V) * self.block() + (x + B) * V + c % V
    }
    pub fn get(&self, c: usize, y: usize, x: usize) -> f32 {
        self.d[self.at(c, y, x)]
    }
    pub fn zeros(c: usize, h: usize, w: usize) -> Tensor {
        let mut t = Tensor {
            c,
            h,
            w,
            d: Vec::new(),
        };
        t.d = vec![0.0; (h + 2 * B) * t.row()];
        t
    }
    /// The picture rows without the border, for writing: `w` pixels of 16 values, first block only.
    pub fn rows_mut(&mut self) -> impl IndexedParallelIterator<Item = &mut [f32]> {
        let (row, h, w) = (self.row(), self.h, self.w);
        self.d
            .par_chunks_mut(row)
            .skip(B)
            .take(h)
            .map(move |r| &mut r[B * V..][..w * V])
    }
    /// From one closure per value.
    pub fn from_fn(c: usize, h: usize, w: usize, f: impl Fn(usize, usize, usize) -> f32) -> Tensor {
        let mut t = Tensor::zeros(c, h, w);
        for i in 0..c {
            for y in 0..h {
                for x in 0..w {
                    let at = t.at(i, y, x);
                    t.d[at] = f(i, y, x);
                }
            }
        }
        t
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Act {
    None,
    Relu,
    /// `clamp(alpha * x + 0.5, 0, 1)`
    HardSigmoid(f32),
    /// `x * clamp(x / 6 + 0.5, 0, 1)`
    HardSwish,
}

#[derive(Debug, Clone)]
pub(crate) struct Conv {
    pub(crate) k: usize,
    pub(crate) stride: usize,
    pub(crate) depthwise: bool,
    pub(crate) cin: usize,
    pub(crate) cout: usize,
    /// ONNX order while loading, blocked `[ob][ib][ky][kx][i][o]` (depthwise `[b][ky][kx][c]`) afterwards.
    pub(crate) w: Vec<f32>,
    pub(crate) b: Vec<f32>,
    pub(crate) act: Act,
    /// Scale and offset after the activation.
    pub(crate) post: (f32, f32),
}

#[derive(Debug, Clone)]
pub(crate) enum Op {
    Conv(Conv),
    /// A 2×2 deconvolution at stride 2, as a 1×1 convolution to 4 × `cout` channels, phase by phase.
    Up(Conv),
    Gap,
    /// Second input is one value per channel.
    Mul,
    Add,
    Nearest(usize),
    Concat,
}

#[derive(Debug, Clone)]
pub(crate) struct Step {
    pub(crate) op: Op,
    pub(crate) inputs: Vec<usize>,
}

/// The loaded network: step `i` makes tensor `i + 1`, tensor 0 is the picture.
pub struct Net {
    steps: Vec<Step>,
    /// Last step that reads each tensor.
    last: Vec<usize>,
}

impl Net {
    pub fn load(bytes: &[u8]) -> Result<Net, String> {
        Ok(Net::new(Lower::run(onnx::load(bytes)?)?))
    }

    /// Steps with weights in ONNX order, ready to run.
    pub(crate) fn new(mut steps: Vec<Step>) -> Net {
        let mut last = vec![usize::MAX; steps.len() + 1];
        for (i, s) in steps.iter_mut().enumerate() {
            for &t in &s.inputs {
                last[t] = i;
            }
            if let Op::Conv(c) | Op::Up(c) = &mut s.op {
                c.pack();
            }
        }
        Net { steps, last }
    }

    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub(crate) fn steps(bytes: &[u8]) -> Result<Vec<Step>, String> {
        Lower::run(onnx::load(bytes)?)
    }

    /// One line per step, with the shapes for a `[3, h, w]` picture and the multiply-accumulates.
    pub fn describe(&self, h: usize, w: usize) -> String {
        let mut at = vec![(3, h, w)];
        let mut s = String::new();
        for (i, st) in self.steps.iter().enumerate() {
            let (c, h, w) = at[st.inputs[0]];
            let (y, what, macs) = match &st.op {
                Op::Conv(k) | Op::Up(k) => {
                    let up = matches!(st.op, Op::Up(_)) && i + 1 < self.steps.len();
                    let (h, w) = (h / k.stride, w / k.stride);
                    let per = if k.depthwise { 1 } else { k.cin };
                    let y = if up {
                        (k.cout / 4, h * 2, w * 2)
                    } else {
                        (k.cout, h, w)
                    };
                    let dw = if k.depthwise { "dw " } else { "" };
                    let what = format!(
                        "{dw}{}x{} s{} {:?} {:?}{}",
                        k.k,
                        k.k,
                        k.stride,
                        k.act,
                        k.post,
                        if up { " up" } else { "" }
                    );
                    (y, what, k.cout * h * w * per * k.k * k.k)
                }
                Op::Gap => ((c, 1, 1), "mean".into(), 0),
                Op::Mul => ((c, h, w), "mul".into(), 0),
                Op::Add => ((c, h, w), "add".into(), 0),
                Op::Nearest(n) => ((c, h * n, w * n), format!("nearest x{n}"), 0),
                Op::Concat => (
                    (st.inputs.iter().map(|&t| at[t].0).sum(), h, w),
                    "concat".into(),
                    0,
                ),
            };
            at.push(y);
            s += &format!(
                "{:3} {:?} -> {:?}  {what}  {:.1}M\n",
                i + 1,
                st.inputs,
                y,
                macs as f64 / 1e6
            );
        }
        s
    }

    /// Run on `[3, h, w]`, sides multiples of 32. The last activation (a sigmoid) is left out: compare logits. A
    /// final 2× deconvolution stays in its phases: `[4, h / 2, w / 2]`, channel `y % 2 * 2 + x % 2`.
    pub fn run(&self, x: Tensor) -> Tensor {
        self.run_with(x, |_, _| {})
    }

    /// [`Net::run`]; `tap` sees every tensor made, by its number.
    pub fn run_with(&self, x: Tensor, mut tap: impl FnMut(usize, &Tensor)) -> Tensor {
        let mut live: Vec<Option<Tensor>> = vec![None; self.steps.len() + 1];
        // Buffers of tensors nobody needs any more. Same shape, same border: only the inside is written again.
        let mut pool: Vec<Tensor> = Vec::new();
        live[0] = Some(x);
        for (i, s) in self.steps.iter().enumerate() {
            let y = {
                let ins: Vec<&Tensor> = s
                    .inputs
                    .iter()
                    .map(|&t| live[t].as_ref().unwrap())
                    .collect();
                let mut make = |c: usize, h: usize, w: usize| match pool
                    .iter()
                    .position(|t| (t.c, t.h, t.w) == (c, h, w))
                {
                    Some(p) => pool.swap_remove(p),
                    None => Tensor::zeros(c, h, w),
                };
                match &s.op {
                    Op::Up(c) if i + 1 == self.steps.len() => {
                        let mut y = make(c.cout, ins[0].h, ins[0].w);
                        c.run(ins[0], &mut y);
                        y
                    }
                    op => op.run(&ins, &mut make),
                }
            };
            for &t in &s.inputs {
                if self.last[t] == i
                    && let Some(t) = live[t].take()
                {
                    pool.push(t);
                    if pool.len() > 3 {
                        pool.remove(0);
                    }
                }
            }
            tap(i + 1, &y);
            live[i + 1] = Some(y);
        }
        live.pop().flatten().unwrap()
    }
}

impl Op {
    fn run(&self, x: &[&Tensor], make: &mut dyn FnMut(usize, usize, usize) -> Tensor) -> Tensor {
        let a = x[0];
        match self {
            Op::Conv(c) => {
                let mut y = make(c.cout, a.h / c.stride, a.w / c.stride);
                c.run(a, &mut y);
                y
            }
            Op::Up(c) => {
                let mut p = make(c.cout, a.h, a.w);
                c.run(a, &mut p);
                let mut y = make(c.cout / 4, a.h * 2, a.w * 2);
                let (row, w) = (y.row(), y.w);
                let (cs, blk) = (y.c, y.block());
                y.d.par_chunks_mut(row)
                    .skip(B)
                    .take(a.h * 2)
                    .enumerate()
                    .for_each(|(yy, out)| {
                        for ch in 0..cs {
                            for xx in 0..w {
                                out[ch / V * blk + (xx + B) * V + ch % V] =
                                    p.get(ch * 4 + yy % 2 * 2 + xx % 2, yy / 2, xx / 2);
                            }
                        }
                    });
                y
            }
            Op::Gap => {
                let mut y = make(a.c, 1, 1);
                let n = (a.h * a.w) as f32;
                for b in 0..a.blocks() {
                    let sum = (0..a.h)
                        .into_par_iter()
                        .map(|r| {
                            let from = a.at(b * V, r, 0);
                            let mut s = [0f32; V];
                            for px in a.d[from..from + a.w * V].as_chunks::<V>().0 {
                                for (s, v) in s.iter_mut().zip(px) {
                                    *s += v;
                                }
                            }
                            s
                        })
                        // In order, so the result does not depend on the threads.
                        .collect::<Vec<_>>();
                    let at = y.at(b * V, 0, 0);
                    for s in sum {
                        for (d, v) in y.d[at..at + V].iter_mut().zip(s) {
                            *d += v / n;
                        }
                    }
                }
                y
            }
            Op::Mul => {
                let (v, blk) = (x[1], a.block());
                let mut y = make(a.c, a.h, a.w);
                let row = a.row();
                y.d.par_chunks_mut(row)
                    .zip(a.d.par_chunks(row))
                    .for_each(|(o, i)| {
                        for (b, (o, i)) in
                            o.chunks_exact_mut(blk).zip(i.chunks_exact(blk)).enumerate()
                        {
                            let at = v.at(b * V, 0, 0);
                            let k: [f32; V] = v.d[at..at + V].try_into().unwrap();
                            for (o, i) in o
                                .as_chunks_mut::<V>()
                                .0
                                .iter_mut()
                                .zip(i.as_chunks::<V>().0)
                            {
                                for c in 0..V {
                                    o[c] = i[c] * k[c];
                                }
                            }
                        }
                    });
                y
            }
            Op::Add => {
                let mut y = make(a.c, a.h, a.w);
                let row = a.row();
                y.d.par_chunks_mut(row)
                    .zip(a.d.par_chunks(row).zip(x[1].d.par_chunks(row)))
                    .for_each(|(o, (a, b))| {
                        for ((o, a), b) in o.iter_mut().zip(a).zip(b) {
                            *o = a + b;
                        }
                    });
                y
            }
            &Op::Nearest(n) => {
                let mut y = make(a.c, a.h * n, a.w * n);
                let (row, blk, h, w) = (y.row(), y.block(), y.h, y.w);
                y.d.par_chunks_mut(row)
                    .skip(B)
                    .take(h)
                    .enumerate()
                    .for_each(|(yy, out)| {
                        for (b, out) in out.chunks_exact_mut(blk).enumerate() {
                            let src = &a.d[a.at(b * V, yy / n, 0)..][..a.w * V];
                            for xx in 0..w {
                                out[(xx + B) * V..][..V].copy_from_slice(&src[xx / n * V..][..V]);
                            }
                        }
                    });
                y
            }
            Op::Concat => {
                let mut y = make(x.iter().map(|t| t.c).sum(), a.h, a.w);
                let (row, blk, h, w) = (y.row(), y.block(), y.h, y.w);
                y.d.par_chunks_mut(row)
                    .skip(B)
                    .take(h)
                    .enumerate()
                    .for_each(|(yy, out)| {
                        let mut to = 0;
                        for t in x {
                            for c in 0..t.c {
                                let src = &t.d[t.at(c, yy, 0)..];
                                let dst = &mut out[to / V * blk + B * V + to % V..];
                                for xx in 0..w {
                                    dst[xx * V] = src[xx * V];
                                }
                                to += 1;
                            }
                        }
                    });
                y
            }
        }
    }
}

impl Conv {
    /// Weights into the order the kernels read them.
    fn pack(&mut self) {
        let (k2, bo, bi) = (self.k * self.k, self.cout.div_ceil(V), self.cin.div_ceil(V));
        let w = std::mem::take(&mut self.w);
        self.b.resize(bo * V, 0.0);
        if self.depthwise {
            self.w = vec![0.0; bo * k2 * V];
            for c in 0..self.cout {
                for t in 0..k2 {
                    self.w[(c / V * k2 + t) * V + c % V] = w[c * k2 + t];
                }
            }
            return;
        }
        self.w = vec![0.0; bo * bi * k2 * V * V];
        for o in 0..self.cout {
            for i in 0..self.cin {
                for t in 0..k2 {
                    let at = (((o / V * bi + i / V) * k2 + t) * V + i % V) * V + o % V;
                    self.w[at] = w[(o * self.cin + i) * k2 + t];
                }
            }
        }
    }

    fn run(&self, x: &Tensor, y: &mut Tensor) {
        let (row, blk, h, w) = (y.row(), y.block(), y.h, y.w);
        let level = level();
        y.d.par_chunks_mut(row)
            .skip(B)
            .take(h)
            .enumerate()
            .for_each(|(yy, out)| {
                for (ob, out) in out.chunks_exact_mut(blk).enumerate() {
                    let out = &mut out[B * V..][..w * V];
                    // SAFETY: `level` says which instructions this CPU has. The kernels read `x` at most `k / 2` <= B
                    // pixels outside its picture, which is its border, and weights packed for exactly these loops.
                    unsafe {
                        match level {
                            #[cfg(target_arch = "x86_64")]
                            2 => row512(self, x, ob, yy, out),
                            #[cfg(target_arch = "x86_64")]
                            1 => row256(self, x, ob, yy, out),
                            _ => self.row::<Plain, 4>(x, ob, yy, out),
                        }
                    }
                }
            });
    }

    /// One output row of one channel block, `T` pixels at a time.
    ///
    /// # Safety
    /// The CPU must have what `R` uses, and `x` and `out` the shapes [`Conv::run`] gives them.
    #[inline(always)]
    unsafe fn row<R: Vector, const T: usize>(
        &self,
        x: &Tensor,
        ob: usize,
        yy: usize,
        out: &mut [f32],
    ) {
        let w = out.len() / V;
        let mut at = 0;
        // SAFETY: as the caller's.
        unsafe {
            while at + T <= w {
                self.tile::<R, T>(x, ob, yy, at, &mut out[at * V..][..T * V]);
                at += T;
            }
            while at < w {
                self.tile::<R, 1>(x, ob, yy, at, &mut out[at * V..][..V]);
                at += 1;
            }
        }
    }

    /// # Safety
    /// As [`Conv::row`].
    #[inline(always)]
    unsafe fn tile<R: Vector, const T: usize>(
        &self,
        x: &Tensor,
        ob: usize,
        yy: usize,
        xx: usize,
        out: &mut [f32],
    ) {
        let (k, s, half) = (self.k, self.stride, self.k / 2);
        let (row, blk) = (x.row(), x.block());
        // SAFETY: as the caller's; every offset below stays inside `x.d`, `self.w`, `self.b` and `out`.
        unsafe {
            let mut acc = [R::load(self.b.as_ptr().add(ob * V)); T];
            let first =
                x.d.as_ptr()
                    .add((yy * s + B - half) * row + (xx * s + B - half) * V);
            if self.depthwise {
                let mut wp = self.w.as_ptr().add(ob * k * k * V);
                for ky in 0..k {
                    for kx in 0..k {
                        let p = first.add(ky * row + ob * blk + kx * V);
                        let wv = R::load(wp);
                        wp = wp.add(V);
                        for (t, a) in acc.iter_mut().enumerate() {
                            *a = R::fma(wv, R::load(p.add(t * s * V)), *a);
                        }
                    }
                }
            } else {
                let bi = self.cin.div_ceil(V);
                let mut wp = self.w.as_ptr().add(ob * bi * k * k * V * V);
                for ib in 0..bi {
                    let chans = (self.cin - ib * V).min(V);
                    for ky in 0..k {
                        for kx in 0..k {
                            let p = first.add(ky * row + ib * blk + kx * V);
                            for i in 0..chans {
                                let wv = R::load(wp.add(i * V));
                                for (t, a) in acc.iter_mut().enumerate() {
                                    *a = R::fma(wv, R::splat(*p.add(t * s * V + i)), *a);
                                }
                            }
                            wp = wp.add(V * V);
                        }
                    }
                }
            }
            let (zero, one, half) = (R::splat(0.0), R::splat(1.0), R::splat(0.5));
            let (pa, pb) = (R::splat(self.post.0), R::splat(self.post.1));
            for (t, a) in acc.into_iter().enumerate() {
                let y = match self.act {
                    Act::None => a,
                    Act::Relu => R::max(a, zero),
                    Act::HardSigmoid(al) => {
                        R::min(R::max(R::fma(a, R::splat(al), half), zero), one)
                    }
                    Act::HardSwish => {
                        let g = R::min(R::max(R::fma(a, R::splat(1.0 / 6.0), half), zero), one);
                        R::fma(a, g, zero)
                    }
                };
                R::store(out.as_mut_ptr().add(t * V), R::fma(y, pa, pb));
            }
        }
    }
}

/// 2: AVX-512, 1: AVX2 with FMA, 0: neither.
fn level() -> u8 {
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx512f") {
            return 2;
        }
        if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
            return 1;
        }
    }
    0
}

/// Sixteen floats.
trait Vector: Copy {
    unsafe fn load(p: *const f32) -> Self;
    unsafe fn store(p: *mut f32, v: Self);
    unsafe fn splat(v: f32) -> Self;
    /// `a * b + c`
    unsafe fn fma(a: Self, b: Self, c: Self) -> Self;
    unsafe fn min(a: Self, b: Self) -> Self;
    unsafe fn max(a: Self, b: Self) -> Self;
}

#[derive(Clone, Copy)]
struct Plain([f32; V]);
impl Vector for Plain {
    unsafe fn load(p: *const f32) -> Self {
        // SAFETY: the caller's.
        Plain(unsafe { p.cast::<[f32; V]>().read_unaligned() })
    }
    unsafe fn store(p: *mut f32, v: Self) {
        // SAFETY: the caller's.
        unsafe { p.cast::<[f32; V]>().write_unaligned(v.0) }
    }
    unsafe fn splat(v: f32) -> Self {
        Plain([v; V])
    }
    unsafe fn fma(a: Self, b: Self, c: Self) -> Self {
        Plain(std::array::from_fn(|i| a.0[i] * b.0[i] + c.0[i]))
    }
    unsafe fn min(a: Self, b: Self) -> Self {
        Plain(std::array::from_fn(|i| a.0[i].min(b.0[i])))
    }
    unsafe fn max(a: Self, b: Self) -> Self {
        Plain(std::array::from_fn(|i| a.0[i].max(b.0[i])))
    }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::Vector;
    use std::arch::x86_64::*;

    macro_rules! vector {
        ($name:ident, $t:ty, $v:ident => $load:expr, $store:expr, $splat:expr, $fma:expr, $min:expr, $max:expr) => {
            #[derive(Clone, Copy)]
            pub struct $name($t);
            // SAFETY (all): the caller checked the CPU and the pointers.
            impl Vector for $name {
                #[inline(always)]
                unsafe fn load(p: *const f32) -> Self {
                    unsafe { $name($load(p)) }
                }
                #[inline(always)]
                unsafe fn store(p: *mut f32, v: Self) {
                    unsafe { $store(p, v.0) }
                }
                #[inline(always)]
                unsafe fn splat(v: f32) -> Self {
                    unsafe { $name($splat(v)) }
                }
                #[inline(always)]
                unsafe fn fma(a: Self, b: Self, c: Self) -> Self {
                    unsafe { $name($fma(a.0, b.0, c.0)) }
                }
                #[inline(always)]
                unsafe fn min(a: Self, b: Self) -> Self {
                    unsafe { $name($min(a.0, b.0)) }
                }
                #[inline(always)]
                unsafe fn max(a: Self, b: Self) -> Self {
                    unsafe { $name($max(a.0, b.0)) }
                }
            }
        };
    }
    type Two = [__m256; 2];
    vector!(Avx512, __m512, v => _mm512_loadu_ps, _mm512_storeu_ps, _mm512_set1_ps, _mm512_fmadd_ps, _mm512_min_ps, _mm512_max_ps);
    vector!(Avx2, Two, v =>
        |p: *const f32| [_mm256_loadu_ps(p), _mm256_loadu_ps(p.add(8))],
        |p: *mut f32, v: Two| {
            _mm256_storeu_ps(p, v[0]);
            _mm256_storeu_ps(p.add(8), v[1])
        },
        |v: f32| [_mm256_set1_ps(v); 2],
        |a: Two, b: Two, c: Two| [_mm256_fmadd_ps(a[0], b[0], c[0]), _mm256_fmadd_ps(a[1], b[1], c[1])],
        |a: Two, b: Two| [_mm256_min_ps(a[0], b[0]), _mm256_min_ps(a[1], b[1])],
        |a: Two, b: Two| [_mm256_max_ps(a[0], b[0]), _mm256_max_ps(a[1], b[1])]);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe fn row512(c: &Conv, x: &Tensor, ob: usize, yy: usize, out: &mut [f32]) {
    // SAFETY: the caller's.
    unsafe { c.row::<x86::Avx512, 12>(x, ob, yy, out) }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn row256(c: &Conv, x: &Tensor, ob: usize, yy: usize, out: &mut [f32]) {
    // SAFETY: the caller's.
    unsafe { c.row::<x86::Avx2, 6>(x, ob, yy, out) }
}

/// ONNX graph → [`Net`].
struct Lower {
    m: Model,
    steps: Vec<Step>,
    /// ONNX name → tensor.
    map: HashMap<String, usize>,
    /// Identity outputs → what they stand for.
    alias: HashMap<String, String>,
    uses: HashMap<String, usize>,
}

impl Lower {
    fn run(m: Model) -> Result<Vec<Step>, String> {
        let mut alias = HashMap::new();
        for n in m.nodes.iter().filter(|n| n.op == "Identity") {
            alias.insert(n.outputs[0].clone(), n.inputs[0].clone());
        }
        let nodes = m.nodes.clone();
        let input = m.inputs[0].clone();
        let mut l = Lower {
            m,
            steps: Vec::new(),
            map: HashMap::from([(input, 0)]),
            alias,
            uses: HashMap::new(),
        };
        for n in nodes.iter().filter(|n| n.op != "Identity") {
            for i in &n.inputs {
                *l.uses.entry(l.name(i)).or_default() += 1;
            }
        }
        let mut skip = Vec::new();
        for n in nodes.iter().filter(|n| n.op != "Identity") {
            if skip.contains(&n.outputs[0]) {
                continue;
            }
            l.node(n, &nodes, &mut skip)
                .map_err(|e| format!("{} {}: {e}", n.op, n.outputs[0]))?;
        }
        Ok(l.steps)
    }

    fn name(&self, n: &str) -> String {
        let mut n = n;
        while let Some(a) = self.alias.get(n) {
            n = a;
        }
        n.to_string()
    }
    fn konst(&self, n: &str) -> Option<&onnx::Tensor> {
        self.m.inits.get(&self.name(n))
    }
    fn tensor(&self, n: &str) -> Result<usize, String> {
        let n = self.name(n);
        self.map.get(&n).copied().ok_or(format!("{n} is unknown"))
    }
    fn push(&mut self, op: Op, inputs: Vec<usize>, out: &str) {
        self.steps.push(Step { op, inputs });
        self.map.insert(out.into(), self.steps.len());
    }
    /// The convolution that made tensor `t`, if it is the newest step (so nothing else has read it).
    fn conv(&mut self, t: usize) -> Result<&mut Conv, String> {
        match self.steps.get_mut(t.wrapping_sub(1)).map(|s| &mut s.op) {
            Some(Op::Conv(c) | Op::Up(c)) => Ok(c),
            _ => Err("not after a convolution".into()),
        }
    }

    fn node(&mut self, n: &Node, all: &[Node], skip: &mut Vec<String>) -> Result<(), String> {
        let out = n.outputs[0].clone();
        match n.op.as_str() {
            "Conv" | "ConvTranspose" => {
                let x = self.tensor(&n.inputs[0])?;
                let w = self.konst(&n.inputs[1]).ok_or("weights are not constant")?;
                let [a, b, k, k2] = w.dims[..] else {
                    return Err("weights are not 4-D".into());
                };
                let (stride, groups) = (
                    n.ints("strides").map_or(1, |s| s[0]) as usize,
                    n.int("group", 1),
                );
                let pads = n.ints("pads").unwrap_or(&[0; 4]);
                if k != k2 || k > 2 * B + 1 {
                    return Err(format!("{k}×{k2} kernel"));
                }
                let up = n.op == "ConvTranspose";
                let mut c = Conv {
                    k,
                    stride,
                    depthwise: groups > 1,
                    cin: b,
                    cout: a,
                    w: w.floats().to_vec(),
                    b: vec![0.0; a],
                    act: Act::None,
                    post: (1.0, 0.0),
                };
                if up {
                    if (k, stride, groups) != (2, 2, 1) || pads.iter().any(|&p| p != 0) {
                        return Err("only 2×2 at stride 2".into());
                    }
                    // [cin, cout, 2, 2] → output channel o * 4 + phase of a 1×1 convolution.
                    let src = std::mem::take(&mut c.w);
                    (c.k, c.stride, c.cin, c.cout) = (1, 1, a, b * 4);
                    c.w = (0..b * 4)
                        .flat_map(|o| (0..a).map(move |i| (i * b + o / 4) * 4 + o % 4))
                        .map(|at| src[at])
                        .collect();
                    c.b = vec![0.0; b * 4];
                } else {
                    if k % 2 == 0 || pads.iter().any(|&p| p as usize != k / 2) {
                        return Err(format!("padding {pads:?}"));
                    }
                    if c.depthwise {
                        if groups as usize != a || b != 1 {
                            return Err(format!("{groups} groups"));
                        }
                        c.cin = a;
                    }
                }
                if let Some(b) = n.inputs.get(2).and_then(|b| self.konst(b)) {
                    c.b = b.floats().to_vec();
                }
                self.push(if up { Op::Up(c) } else { Op::Conv(c) }, vec![x], &out);
            }
            "BatchNormalization" => {
                let t = self.tensor(&n.inputs[0])?;
                let v = |i: usize| -> Result<Vec<f32>, String> {
                    Ok(self
                        .konst(&n.inputs[i])
                        .ok_or("not constant")?
                        .floats()
                        .to_vec())
                };
                let (g, b, mean, var) = (v(1)?, v(2)?, v(3)?, v(4)?);
                let eps = n.float("epsilon", 1e-5);
                let scale: Vec<f32> = g
                    .iter()
                    .zip(&var)
                    .map(|(g, v)| g / (v + eps).sqrt())
                    .collect();
                let off: Vec<f32> = (0..b.len()).map(|i| b[i] - mean[i] * scale[i]).collect();
                self.affine(t, &scale, &off)?;
                self.map.insert(out, t);
            }
            "Add" | "Mul" => {
                let mul = n.op == "Mul";
                let k = (0..2).find(|&i| self.konst(&n.inputs[i]).is_some());
                if let Some(k) = k {
                    let v = self.konst(&n.inputs[k]).unwrap();
                    let Data::F(v) = &v.data else {
                        return Err("integer constant".into());
                    };
                    let v = v.clone();
                    let t = self.tensor(&n.inputs[1 - k])?;
                    if self.uses[&self.name(&n.inputs[1 - k])] != 1 {
                        return Err("the value before it is used elsewhere".into());
                    }
                    if mul {
                        self.affine(t, &v, &[0.0])?;
                    } else {
                        self.affine(t, &[1.0], &v)?;
                    }
                    self.map.insert(out, t);
                } else {
                    let ins = vec![self.tensor(&n.inputs[0])?, self.tensor(&n.inputs[1])?];
                    self.push(if mul { Op::Mul } else { Op::Add }, ins, &out);
                }
            }
            "Relu" | "HardSigmoid" => {
                let t = self.tensor(&n.inputs[0])?;
                let from = self.name(&n.inputs[0]);
                let uses = self.uses[&from];
                // x * hardsigmoid(x)
                let me = self.name(&out);
                let swish = all.iter().find(|m| {
                    let mut i = m.inputs.iter().map(|i| self.name(i));
                    m.op == "Mul" && i.clone().any(|i| i == me) && i.any(|i| i == from)
                });
                let alpha = n.float("alpha", 0.2);
                let c = self.conv(t)?;
                if c.act != Act::None || c.post != (1.0, 0.0) {
                    return Err("two activations".into());
                }
                let result = match (n.op.as_str(), swish) {
                    ("Relu", _) if uses == 1 => {
                        c.act = Act::Relu;
                        out
                    }
                    ("HardSigmoid", Some(m)) if uses == 2 && (alpha - 1.0 / 6.0).abs() < 1e-5 => {
                        c.act = Act::HardSwish;
                        skip.push(m.outputs[0].clone());
                        m.outputs[0].clone()
                    }
                    ("HardSigmoid", None) if uses == 1 => {
                        c.act = Act::HardSigmoid(alpha);
                        out
                    }
                    _ => return Err("activation shared with another step".into()),
                };
                self.map.insert(result, t);
            }
            "GlobalAveragePool" => {
                let x = self.tensor(&n.inputs[0])?;
                self.push(Op::Gap, vec![x], &out);
            }
            "Resize" => {
                let x = self.tensor(&n.inputs[0])?;
                let s = self
                    .konst(&n.inputs[2])
                    .ok_or("scales are not constant")?
                    .floats();
                if n.str("mode") != Some("nearest")
                    || s[..2] != [1.0, 1.0]
                    || s[2] != s[3]
                    || s[2].fract() != 0.0
                {
                    return Err(format!("resize by {s:?}"));
                }
                let f = s[2] as usize;
                self.push(Op::Nearest(f), vec![x], &out);
            }
            "Concat" if n.int("axis", 1) == 1 => {
                let ins = n
                    .inputs
                    .iter()
                    .map(|i| self.tensor(i))
                    .collect::<Result<_, _>>()?;
                self.push(Op::Concat, ins, &out);
            }
            "Sigmoid" if self.name(&self.m.outputs[0]) == out => {
                let t = self.tensor(&n.inputs[0])?;
                self.map.insert(out, t);
            }
            _ => return Err("no such operator here".into()),
        }
        Ok(())
    }

    /// Fold `v * scale + off` into the convolution that made `t`. One value, or one per channel.
    fn affine(&mut self, t: usize, scale: &[f32], off: &[f32]) -> Result<(), String> {
        let up = matches!(
            self.steps.get(t.wrapping_sub(1)).map(|s| &s.op),
            Some(Op::Up(_))
        );
        let c = self.conv(t)?;
        if c.act != Act::None {
            let ([s], [o]) = (scale, off) else {
                return Err("per-channel scale after an activation".into());
            };
            c.post = (c.post.0 * s, c.post.1 * s + o);
            return Ok(());
        }
        // The four phases of an up-convolution share their channel's numbers.
        let pick = |v: &[f32], o: usize| {
            if v.len() == 1 {
                v[0]
            } else {
                v[if up { o / 4 } else { o }]
            }
        };
        let per = c.w.len() / c.cout;
        for o in 0..c.cout {
            let s = pick(scale, o);
            c.w[o * per..][..per].iter_mut().for_each(|w| *w *= s);
            c.b[o] = c.b[o] * s + pick(off, o);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(n: usize) -> Vec<f32> {
        let mut s = 0x9e37_79b9_u32;
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                s as f32 / u32::MAX as f32 - 0.5
            })
            .collect()
    }

    /// Every kernel against the definition of a convolution, with channels that do not fill a block.
    #[test]
    fn convolution_matches_its_definition() {
        for (k, stride, dw, cin, cout) in [
            (1, 1, false, 24, 40),
            (3, 1, false, 20, 24),
            (3, 2, false, 3, 16),
            (3, 2, true, 24, 24),
            (5, 1, true, 40, 40),
        ] {
            let (h, w) = (10, 26);
            let x = noise(cin * h * w);
            let t = Tensor::from_fn(cin, h, w, |c, y, xx| x[(c * h + y) * w + xx]);
            let weights = noise(if dw { cout } else { cout * cin } * k * k);
            let mut c = Conv {
                k,
                stride,
                depthwise: dw,
                cin,
                cout,
                w: weights.clone(),
                b: noise(cout),
                act: Act::HardSwish,
                post: (2.0, 0.25),
            };
            let bias = c.b.clone();
            c.pack();
            let mut y = Tensor::zeros(cout, h / stride, w / stride);
            c.run(&t, &mut y);
            let mut plain = Tensor::zeros(cout, h / stride, w / stride);
            for ob in 0..cout.div_ceil(V) {
                for yy in 0..plain.h {
                    let from = plain.at(ob * V, yy, 0);
                    let n = plain.w * V;
                    // SAFETY: plain Rust floats, shapes as in `run`.
                    unsafe { c.row::<Plain, 4>(&t, ob, yy, &mut plain.d[from..from + n]) };
                }
            }
            for (o, &b) in bias.iter().enumerate().take(cout) {
                for yy in 0..h / stride {
                    for xx in 0..w / stride {
                        let mut v = b;
                        for i in if dw { o..o + 1 } else { 0..cin } {
                            for ky in 0..k {
                                for kx in 0..k {
                                    let (sy, sx) = (yy * stride + ky, xx * stride + kx);
                                    if sy < k / 2
                                        || sx < k / 2
                                        || sy - k / 2 >= h
                                        || sx - k / 2 >= w
                                    {
                                        continue;
                                    }
                                    let at = if dw { o } else { o * cin + i } * k * k + ky * k + kx;
                                    v += weights[at] * x[(i * h + sy - k / 2) * w + sx - k / 2];
                                }
                            }
                        }
                        let want = v * (v / 6.0 + 0.5).clamp(0.0, 1.0) * 2.0 + 0.25;
                        for got in [y.get(o, yy, xx), plain.get(o, yy, xx)] {
                            assert!((got - want).abs() < 1e-3, "k{k} s{stride}: {got} {want}");
                        }
                    }
                }
            }
        }
    }
}
