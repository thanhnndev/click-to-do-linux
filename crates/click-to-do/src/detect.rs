//! Where the text lines are.

use crate::cnn::{Net, Tensor};
use crate::geom::{Rect, rect};
use crate::picture::Picture;
use rayon::prelude::*;
use std::path::{Path, PathBuf};

/// Finds text lines. The network runs on the CPU today; an NPU version only has to provide this.
pub trait FindLines: Send + Sync {
    /// Boxes around single lines of text, in pixels of the picture. `scale` is the output's scale.
    fn lines(&self, p: &Picture, scale: f64) -> Vec<Rect>;
}

/// PP-OCRv5 mobile text detection (Apache-2.0), unchanged file from PaddlePaddle.
pub const MODEL: &str = "ppocrv5_mobile_det.onnx";
pub const MODEL_SHA256: &str = "a431985659dc921974177a95adcfbb90fd9e51989a5e04d70d0b75f597b6e61d";

/// The model file: `$CLICK_TO_DO_MODELS`, the user's data directory or the system's.
pub fn model_path() -> Option<PathBuf> {
    let env = |k| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let user = env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share")));
    [
        env("CLICK_TO_DO_MODELS"),
        user.map(|d| d.join("click-to-do/models")),
        Some(PathBuf::from("/usr/share/click-to-do/models")),
    ]
    .into_iter()
    .flatten()
    .map(|d| d.join(MODEL))
    .find(|p| p.is_file())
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
                for (y0, ys) in Tiles::along(h, t.h, t.edge) {
                    for (x0, xs) in Tiles::along(w, t.w, t.edge) {
                        let piece = Tensor::from_fn(16, t.h / 2, t.w / 2, |c, y, xx| {
                            let (y, xx) = (y0 + y * 2 + c / 2 % 2, x0 + xx * 2 + c % 2);
                            match c < 12 && y < h && xx < w {
                                true => x.get(c / 4, y, xx),
                                false => 0.0,
                            }
                        });
                        let m = self.net.run(piece);
                        for y in ys.clone() {
                            for xx in xs.clone() {
                                let (a, b) = (y - y0, xx - x0);
                                let c = (a / 2 % 2 * 2 + b / 2 % 2) * 4 + a % 2 * 2 + b % 2;
                                on[y * w + xx] = m.get(c, a / 4, b / 4);
                            }
                        }
                    }
                }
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

fn size(p: &Picture, div: f64) -> (usize, usize) {
    let n = |v: i32| (v as f64 / div).round() as usize;
    (n(p.w), n(p.h))
}

/// Boxes in the picture from the map of its `w` × `h` version.
fn boxes(p: &Picture, map: Vec<f32>, w: usize, h: usize) -> Vec<Rect> {
    let (sx, sy) = (p.w as f32 / w as f32, p.h as f32 / h as f32);
    cores(map, w, h)
        .into_iter()
        .map(|(x0, y0, x1, y1)| {
            let (bw, bh) = ((x1 - x0) as f32, (y1 - y0) as f32);
            let d = bw * bh * UNCLIP / (2.0 * (bw + bh));
            let (l, t) = ((x0 as f32 - d) * sx, (y0 as f32 - d) * sy);
            let (r, b) = ((x1 as f32 + d) * sx, (y1 as f32 + d) * sy);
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

impl FindLines for Cnn {
    fn lines(&self, p: &Picture, scale: f64) -> Vec<Rect> {
        self.lines_at(p, scale.clamp(1.0, 3.0) * SHRINK)
    }
}

/// The picture at `w` × `h` (area average), blue first, normalised as in training, in a tensor of `th` × `tw`.
fn input(p: &Picture, w: usize, h: usize, th: usize, tw: usize) -> Tensor {
    const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
    const STD: [f32; 3] = [0.229, 0.224, 0.225];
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
