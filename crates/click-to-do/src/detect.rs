//! Where the text lines are.

use crate::cnn::{Net, Tensor};
use crate::geom::{Rect, rect};
use crate::npu::Npu;
use crate::picture::Picture;
use crate::quant::{Calibration, MEAN, Quantised, STD};
use g14d_npu::ops::cnn;
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Finds text lines.
pub trait FindLines: Send + Sync {
    /// Boxes around single lines of text, in pixels of the picture. `scale` is the output's scale.
    fn lines(&self, p: &Picture, scale: f64) -> Vec<Rect>;
}

/// PP-OCRv5 mobile text detection (Apache-2.0), unchanged file from PaddlePaddle.
pub const MODEL: &str = "ppocrv5_mobile_det.onnx";
pub const MODEL_SHA256: &str = "a431985659dc921974177a95adcfbb90fd9e51989a5e04d70d0b75f597b6e61d";

/// Folders with this program's data, the user's first.
pub fn data_dirs() -> Vec<PathBuf> {
    let env = |k| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let user = env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share")));
    [
        user.map(|d| d.join("click-to-do")),
        Some(PathBuf::from("/usr/share/click-to-do")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The model file: `$CLICK_TO_DO_MODELS`, the user's data directory or the system's.
pub fn model_path() -> Option<PathBuf> {
    std::env::var_os("CLICK_TO_DO_MODELS")
        .map(PathBuf::from)
        .into_iter()
        .chain(data_dirs().into_iter().map(|d| d.join("models")))
        .map(|d| d.join(MODEL))
        .find(|p| p.is_file())
}

/// The folders that may have the NPU's design, the user's first.
pub fn npu_dirs() -> Vec<PathBuf> {
    data_dirs().into_iter().map(|d| d.join("npu")).collect()
}

/// The detector of a capture: on the NPU, on the CPU where that does not work.
pub struct Best {
    npu: Mutex<Result<Npu, String>>,
}

impl Best {
    /// `npu`: whether to use the NPU at all.
    pub fn open(npu: bool) -> Best {
        let npu = match npu {
            true => Npu::open(&npu_dirs()),
            false => Err("turned off".into()),
        };
        Best {
            npu: Mutex::new(npu),
        }
    }

    /// Why the CPU does the work, if it does.
    pub fn why_not(&self) -> Option<String> {
        self.npu.lock().unwrap().as_ref().err().cloned()
    }

    pub fn lines(&self, p: &Picture, scale: f64) -> Result<Vec<Rect>, String> {
        let mut npu = self.npu.lock().unwrap();
        if let Ok(n) = &mut *npu {
            match n.lines_at(p, div(scale)) {
                Ok(v) => return Ok(v),
                Err(e) => *npu = Err(e),
            }
        }
        let model = model_path().ok_or("the text detection model is not installed")?;
        Ok(Cnn::open(&model)?.lines(p, scale))
    }
}

fn div(scale: f64) -> f64 {
    scale.clamp(1.0, 3.0) * SHRINK
}

/// Probability above which a pixel belongs to a line's core, and the mean a core needs to count.
const PIXEL: f32 = 0.3;
const LINE: f32 = 0.55;
/// The network marks a shrunken core of each line; this undoes it (the model's own "unclip ratio").
const UNCLIP: f32 = 1.6;

/// The network looks at the screen this much smaller than its logical size. Measured: at 1.5 nothing is lost down to
/// 10 px text and it takes half the time of 1.0; at 2.0 lines of 11 px text go missing.
pub const SHRINK: f64 = 1.5;

pub struct Cnn {
    net: Net,
    kind: Kind,
}

enum Kind {
    /// The network as it comes, over the whole picture.
    Full,
    /// [`crate::slim`], in tiles.
    Slim(Tiles),
    /// The same in integers, computed on the CPU: what the NPU must answer. Slow.
    Integer(Tiles, Quantised),
}

/// Pieces the picture is looked at in: each `w` × `h`, of which `edge` pixels at sides that are not the picture's end
/// are only there for the network to see around.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tiles {
    pub w: usize,
    pub h: usize,
    pub edge: usize,
}

impl Tiles {
    /// Starts of the pieces that cover `n` pixels, evenly spread, and for each the part it is asked for.
    fn along(n: usize, size: usize, edge: usize) -> Vec<(usize, std::ops::Range<usize>)> {
        if n <= size {
            return vec![(0, 0..n)];
        }
        let step = size - 2 * edge;
        let k = (n - 2 * edge).div_ceil(step);
        // Multiples of 4, the network's output grid.
        let at: Vec<usize> = (0..k)
            .map(|i| (i * (n - size) / (k - 1)).next_multiple_of(4))
            .collect();
        let cut = |i: usize| (at[i] + at[i - 1] + size) / 2;
        (0..k)
            .map(|i| {
                let from = if i == 0 { 0 } else { cut(i) };
                (at[i], from..if i + 1 == k { n } else { cut(i + 1) })
            })
            .collect()
    }
}

/// The pieces the NPU's design is made for: one per column of the array, eight cover the whole screen.
pub const NPU: Tiles = Tiles {
    w: 320,
    h: 384,
    edge: 16,
};

pub(crate) type Span = std::ops::Range<usize>;

impl Tiles {
    /// Every piece that covers `w` × `h`: its corner, and the columns and rows it is asked for.
    pub(crate) fn each(&self, w: usize, h: usize, mut f: impl FnMut((usize, usize), (Span, Span))) {
        for (y0, ys) in Tiles::along(h, self.h, self.edge) {
            for (x0, xs) in Tiles::along(w, self.w, self.edge) {
                f((x0, y0), (xs, ys.clone()));
            }
        }
    }
}

impl Cnn {
    pub fn open(model: &Path) -> Result<Cnn, String> {
        let bytes = std::fs::read(model).map_err(|e| format!("{}: {e}", model.display()))?;
        Ok(Cnn {
            net: Net::load(&bytes)?,
            kind: Kind::Full,
        })
    }

    /// The slim network with these gates.
    pub fn slim(model: &Path, gates: &[Vec<f32>], tiles: Tiles) -> Result<Cnn, String> {
        let bytes = std::fs::read(model).map_err(|e| format!("{}: {e}", model.display()))?;
        Ok(Cnn {
            net: crate::slim::net(&bytes, gates)?,
            kind: Kind::Slim(tiles),
        })
    }

    /// The integer network of the NPU, on the CPU.
    pub fn integer(model: &Path, cal: &Calibration, tiles: Tiles) -> Result<Cnn, String> {
        let bytes = std::fs::read(model).map_err(|e| format!("{}: {e}", model.display()))?;
        let steps = crate::slim::steps(&Net::steps(&bytes)?, &cal.gates)?;
        let q = crate::quant::quantise(&steps, &cal.top, tiles.h, tiles.w)?;
        Ok(Cnn {
            net: Net::new(steps),
            kind: Kind::Integer(tiles, q),
        })
    }

    /// How far the integer network is from the slim one: a line per tensor with the signal over the error in dB, of
    /// everything so far and of the last step alone.
    pub fn noise(&self, pictures: &[(Picture, f64)]) -> String {
        let Kind::Integer(t, q) = &self.kind else {
            return String::new();
        };
        let mut sum = vec![[0f64; 3]; q.shapes.len()];
        for (p, div) in pictures {
            let (w, h) = size(p, *div);
            let x = input(p, w, h, h, w);
            t.each(w, h, |(x0, y0), _| {
                let piece = piece(&x, t, x0, y0);
                let v = stored(&piece, q, (w - x0.min(w), h - y0.min(h)));
                let mut want: Vec<Vec<f32>> = vec![Vec::new(); q.shapes.len()];
                let dense = |x: &Tensor| {
                    let mut v = Vec::with_capacity(x.c * x.h * x.w);
                    for c in 0..x.c {
                        for y in 0..x.h {
                            v.extend((0..x.w).map(|k| x.get(c, y, k)));
                        }
                    }
                    v
                };
                want[0] = dense(&piece);
                self.net.run_with(piece, |t, x| {
                    if let Some(k) = q.slim.iter().position(|s| *s == t) {
                        want[k] = dense(x);
                    }
                });
                let store = |k: usize| -> Vec<i8> {
                    let n = q.shapes[k].1 * q.shapes[k].2;
                    let of = |(c, p): (usize, &[f32])| -> Vec<i8> {
                        p.iter().map(|v| q.stores[k].int(c, *v)).collect()
                    };
                    want[k].chunks(n).enumerate().flat_map(of).collect()
                };
                let whole = cnn::forward(&q.shapes, &q.steps, v);
                for k in 1..q.shapes.len() {
                    let s = &q.steps[k - 1];
                    let mut shapes: Vec<_> = s.inputs.iter().map(|&i| q.shapes[i]).collect();
                    let x: Vec<i8> = s.inputs.iter().flat_map(|&i| store(i)).collect();
                    shapes[0].0 = shapes.iter().map(|s| s.0).sum();
                    let one = cnn::Step {
                        op: s.op.clone(),
                        inputs: vec![0],
                    };
                    let alone = cnn::forward(&[shapes[0], q.shapes[k]], &[one], x)
                        .pop()
                        .unwrap();
                    let n = q.shapes[k].1 * q.shapes[k].2;
                    for (i, w) in want[k].iter().enumerate() {
                        let c = i / n;
                        let real = |v: i8| q.stores[k].real(c, v);
                        // Without the constant part, in steps of the channel, so that every channel counts.
                        let g = 1.0 / q.stores[k].scale[c];
                        let e = |v: i8| (((real(v) - w) * g) as f64).powi(2);
                        sum[k][0] += (((w - q.stores[k].shift[c]) * g) as f64).powi(2);
                        sum[k][1] += e(whole[k][i]);
                        sum[k][2] += e(alone[i]);
                    }
                }
            });
        }
        let db = |a: f64, b: f64| 10.0 * (a / b.max(1e-9)).log10();
        (1..q.shapes.len())
            .map(|k| {
                let [s, a, b] = sum[k];
                let what = match &q.steps[k - 1].op {
                    cnn::Op::Conv(c) | cnn::Op::With(c, _) => {
                        format!(
                            "{}{} s{}",
                            if c.depthwise { "dw" } else { "conv" },
                            c.k,
                            c.stride
                        )
                    }
                    o => format!("{o:?}"),
                };
                format!(
                    "{k:3} {:?} {what:9} so far {:5.1} dB, alone {:5.1} dB\n",
                    q.shapes[k],
                    db(s, a),
                    db(s, b)
                )
            })
            .collect()
    }

    pub fn tensors(&self) -> usize {
        self.net.len()
    }

    /// The slim network's tensors on a picture, piece by piece.
    pub fn tap(&self, p: &Picture, div: f64, mut f: impl FnMut(usize, &Tensor)) {
        let Kind::Slim(t) = &self.kind else { return };
        let (w, h) = size(p, div);
        let x = input(p, w, h, h, w);
        for (y0, _) in Tiles::along(h, t.h, t.edge) {
            for (x0, _) in Tiles::along(w, t.w, t.edge) {
                self.net.run_with(piece(&x, t, x0, y0), &mut f);
            }
        }
    }

    /// The gates' values on a picture, for [`Cnn::slim`].
    pub fn gates(&self, p: &Picture, div: f64) -> Vec<Vec<f32>> {
        let (w, h) = size(p, div);
        let want: Vec<usize> = crate::slim::gates().collect();
        let mut v = Vec::new();
        let x = input(p, w, h, h.next_multiple_of(32), w.next_multiple_of(32));
        self.net.run_with(x, |t, x| {
            if want.contains(&t) {
                v.push((0..x.c).map(|c| x.get(c, 0, 0)).collect());
            }
        });
        v
    }

    /// The network's answer for the picture at `w` × `h`: a logit per pixel.
    pub fn map(&self, p: &Picture, w: usize, h: usize) -> Vec<f32> {
        let mut on = vec![f32::NEG_INFINITY; w * h];
        match &self.kind {
            Kind::Full => {
                let x = input(p, w, h, h.next_multiple_of(32), w.next_multiple_of(32));
                let y = self.net.run(x);
                on.par_chunks_mut(w).enumerate().for_each(|(r, row)| {
                    for (x, v) in row.iter_mut().enumerate() {
                        *v = y.get(r % 2 * 2 + x % 2, r / 2, x / 2);
                    }
                });
            }
            Kind::Slim(t) => {
                let x = input(p, w, h, h, w);
                t.each(w, h, |(x0, y0), (xs, ys)| {
                    let m = self.net.run(piece(&x, t, x0, y0));
                    for y in ys {
                        for xx in xs.clone() {
                            let (c, r, k) = phase(xx - x0, y - y0);
                            on[y * w + xx] = m.get(c, r, k);
                        }
                    }
                });
            }
            Kind::Integer(t, q) => {
                let x = input(p, w, h, h, w);
                t.each(w, h, |(x0, y0), (xs, ys)| {
                    let piece = piece(&x, t, x0, y0);
                    let v = stored(&piece, q, (w - x0.min(w), h - y0.min(h)));
                    let m = cnn::forward(&q.shapes, &q.steps, v).pop().unwrap();
                    let (_, _, mw) = *q.shapes.last().unwrap();
                    let mh = m.len() / 16 / mw;
                    for y in ys {
                        for xx in xs.clone() {
                            let (c, r, k) = phase(xx - x0, y - y0);
                            on[y * w + xx] = m[(c * mh + r) * mw + k] as f32 * q.out;
                        }
                    }
                });
            }
        }
        on
    }

    /// As [`FindLines::lines`], with the picture divided by `div` first.
    pub fn lines_at(&self, p: &Picture, div: f64) -> Vec<Rect> {
        let (w, h) = size(p, div);
        boxes(p, self.map(p, w, h), w, h)
    }
}

/// A piece as the integer network reads it; `w` × `h` of it are picture.
fn stored(piece: &Tensor, q: &Quantised, (w, h): (usize, usize)) -> Vec<i8> {
    let (c, th, tw) = q.shapes[0];
    let mut v = Vec::with_capacity(c * th * tw);
    for c in 0..c {
        for y in 0..th {
            for x in 0..tw {
                let inside = c < 12 && x * 2 + c % 2 < w && y * 2 + c / 2 % 2 < h;
                v.push(match inside {
                    true => q.stores[0].int(c, piece.get(c, y, x)),
                    false => 0,
                });
            }
        }
    }
    v
}

/// Where the slim network has the logit of a pixel: channel, row, column.
pub(crate) fn phase(x: usize, y: usize) -> (usize, usize, usize) {
    (
        (y / 2 % 2 * 2 + x / 2 % 2) * 4 + y % 2 * 2 + x % 2,
        y / 4,
        x / 4,
    )
}

/// The slim network's input for the piece at (x0, y0) of the picture `x`.
fn piece(x: &Tensor, t: &Tiles, x0: usize, y0: usize) -> Tensor {
    Tensor::from_fn(16, t.h / 2, t.w / 2, |c, y, xx| {
        let (y, xx) = (y0 + y * 2 + c / 2 % 2, x0 + xx * 2 + c % 2);
        match c < 12 && y < x.h && xx < x.w {
            true => x.get(c / 4, y, xx),
            false => 0.0,
        }
    })
}

pub(crate) fn size(p: &Picture, div: f64) -> (usize, usize) {
    let n = |v: i32| (v as f64 / div).round() as usize;
    (n(p.w), n(p.h))
}

/// Boxes in the picture from the map of its `w` × `h` version.
pub(crate) fn boxes(p: &Picture, map: Vec<f32>, w: usize, h: usize) -> Vec<Rect> {
    let (sx, sy) = (p.w as f32 / w as f32, p.h as f32 / h as f32);
    let cores = cores(map, w, h);
    cores
        .iter()
        .map(|c| {
            let &(x0, y0, x1, y1) = c;
            let (bw, bh) = ((x1 - x0) as f32, (y1 - y0) as f32);
            let d = bw * bh * UNCLIP / (2.0 * (bw + bh));
            let (up, down) = room(&cores, c);
            let (l, t) = ((x0 as f32 - d) * sx, (y0 as f32 - d.min(up)) * sy);
            let (r, b) = ((x1 as f32 + d) * sx, (y1 as f32 + d.min(down)) * sy);
            rect(
                l.floor() as i32,
                t.floor() as i32,
                (r.ceil() - l.floor()) as i32,
                (b.ceil() - t.floor()) as i32,
            )
            .intersect(&p.all())
        })
        .filter(|r| r.w >= 4 && r.h >= 4)
        .collect()
}

type Core = (usize, usize, usize, usize);

/// How far a core may grow up and down: half the way to the next line there. In dense text the full growth would
/// take in the feet of the line above and the marks of the one below, and the reader stumbles over them.
fn room(cores: &[Core], c: &Core) -> (f32, f32) {
    let &(x0, y0, x1, y1) = c;
    let (mut up, mut down) = (f32::INFINITY, f32::INFINITY);
    for &(a0, b0, a1, b1) in cores {
        if a0 >= x1 || a1 <= x0 {
            continue;
        }
        // By the middles: the cores of slanted lines overlap.
        let (mid, other) = (y0 + y1, b0 + b1);
        if other + (y1 - y0) < mid {
            up = up.min((y0 as f32 - b1 as f32) / 2.0);
        } else if other > mid + (y1 - y0) {
            down = down.min((b0 as f32 - y1 as f32) / 2.0);
        }
    }
    (up, down)
}

impl FindLines for Cnn {
    fn lines(&self, p: &Picture, scale: f64) -> Vec<Rect> {
        self.lines_at(p, div(scale))
    }
}

/// The picture at `w` × `h` (area average), blue first, normalised as in training, in a tensor of `th` × `tw`.
pub(crate) fn input(p: &Picture, w: usize, h: usize, th: usize, tw: usize) -> Tensor {
    // For each output pixel: the first input pixel and the weights of the ones it covers.
    let cover = |n: usize, from: usize| -> Vec<(usize, Vec<f32>)> {
        let s = from as f64 / n as f64;
        (0..n)
            .map(|i| {
                let (a, b) = (i as f64 * s, (i + 1) as f64 * s);
                let first = a.floor() as usize;
                let last = (b.ceil() as usize).min(from).max(first + 1);
                let part = |j: usize| ((j + 1) as f64).min(b) - (j as f64).max(a);
                (first, (first..last).map(|j| (part(j) / s) as f32).collect())
            })
            .collect()
    };
    let (xs, ys) = (cover(w, p.w as usize), cover(h, p.h as usize));
    let mut t = Tensor::zeros(3, th, tw);
    t.rows_mut().zip(&ys).for_each(|(out, (y0, wy))| {
        let mut row = vec![0f32; p.w as usize * 3];
        for (j, wy) in wy.iter().enumerate() {
            for (d, s) in row
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .zip(p.row((y0 + j) as i32).as_chunks::<4>().0)
            {
                for c in 0..3 {
                    d[c] += s[c] as f32 * wy;
                }
            }
        }
        for (out, (x0, wx)) in out.as_chunks_mut::<16>().0.iter_mut().zip(&xs) {
            let mut v = [0f32; 3];
            for (s, wx) in row[x0 * 3..].as_chunks::<3>().0.iter().zip(wx) {
                for c in 0..3 {
                    v[c] += s[c] * wx;
                }
            }
            for c in 0..3 {
                out[c] = (v[c] / 255.0 - MEAN[c]) / STD[c];
            }
        }
    });
    t
}

/// Boxes (x0, y0, x1, y1) of the connected areas above [`PIXEL`] in a map of logits.
fn cores(mut on: Vec<f32>, w: usize, h: usize) -> Vec<(usize, usize, usize, usize)> {
    let low = (PIXEL / (1.0 - PIXEL)).ln();
    let (mut out, mut todo) = (Vec::new(), Vec::new());
    for start in 0..w * h {
        if on[start] <= low {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        let (mut sum, mut n) = (0f32, 0f32);
        todo.push(start);
        let mut take = |i: usize, todo: &mut Vec<usize>| {
            if on[i] > low {
                sum += 1.0 / (1.0 + (-on[i]).exp());
                n += 1.0;
                on[i] = f32::NEG_INFINITY;
                todo.push(i);
            }
        };
        todo.clear();
        take(start, &mut todo);
        while let Some(i) = todo.pop() {
            let (x, y) = (i % w, i / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            if x > 0 {
                take(i - 1, &mut todo);
            }
            if x + 1 < w {
                take(i + 1, &mut todo);
            }
            if y > 0 {
                take(i - w, &mut todo);
            }
            if y + 1 < h {
                take(i + w, &mut todo);
            }
        }
        if n >= 6.0 && sum / n >= LINE {
            out.push((x0, y0, x1, y1));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map with a certain core in every given area (x0, y0, x1, y1).
    fn map(w: usize, h: usize, at: &[Core]) -> Vec<f32> {
        let mut m = vec![-9.0; w * h];
        for &(x0, y0, x1, y1) in at {
            for y in y0..y1 {
                m[y * w + x0..y * w + x1].fill(9.0);
            }
        }
        m
    }

    #[test]
    fn boxes_of_dense_lines_stop_halfway() {
        let p = Picture::new(400, 100).unwrap();
        // Three lines 16 apart and one alone on the right.
        let at = [
            (20, 20, 220, 30),
            (20, 36, 220, 46),
            (20, 52, 220, 62),
            (300, 36, 360, 46),
        ];
        let mut b = boxes(&p, map(400, 100, &at), 400, 100);
        b.sort_by_key(|r| (r.x, r.y));
        let v: Vec<_> = b.iter().map(|r| (r.y, r.y + r.h)).collect();
        assert_eq!(v[1], (33, 49));
        assert!(v[0].0 < 14 && v[0].1 == 33, "{v:?}");
        assert!(v[2].0 == 49 && v[2].1 > 68, "{v:?}");
        // Nothing above or below it: the full growth.
        assert!(v[3].0 < 31 && v[3].1 > 51, "{v:?}");
    }
}
