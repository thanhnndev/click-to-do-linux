//! The text detector on the NPU: [`crate::slim`] in the integers of [`crate::quant`], one piece of the screen per
//! column of the array, eight at once.
//!
//! `click-to-do setup` builds the design once (aiecc and Peano, 20 s), checks it against the reference bit for bit and
//! leaves two files; a capture only loads them. A look at the screen is five dispatches of 1 to 2.5 ms: the NPU runs one
//! program at a time, and a microphone filter that needs it every 10 ms gets its turn in between. The context is closed
//! right after.

use crate::cnn::Tensor;
use crate::detect::{self, NPU, Tiles};
use crate::geom::Rect;
use crate::picture::Picture;
use crate::quant::{Calibration, Quantised, Store};
use g14d_npu::host::Design;
use g14d_npu::mlir::sequence;
use g14d_npu::ops::cnn;
use g14d_npu::toolchain::Toolchain;
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Gates and ranges of the network, measured by `examples/slim.rs calibrate`.
pub const CALIBRATION: &str = include_str!("detector.cal");
const COLUMNS: usize = 8;
/// Steps per stage at most, and the stages that start another dispatch.
const MOST: usize = 4;
const CUTS: [usize; 4] = [2, 7, 14, 20];
/// Pause between two dispatches.
const GAP: Duration = Duration::from_micros(200);
const TIMEOUT_MS: u32 = 100;
/// `AMDXDNA_QOS_LOW_PRIORITY`: everyone else first.
const PRIORITY: u32 = 0x280;

/// First bytes of the file with the parameters; another number when its meaning or the design changes.
const MAGIC: &[u8; 8] = b"CTDNPU\0\x01";
const FILE: &str = "detector.bin";
/// Bytes of an input and of an output row of one column: 16 channels.
const IN_ROW: usize = NPU.w / 2 * 16;
const OUT_ROW: usize = NPU.w / 4 * 16;

pub struct Npu {
    d: Design,
    store: Store,
    /// Bytes of input and output per column.
    size: [usize; 2],
    pub gap: Duration,
}

impl Npu {
    /// Load the design from the first of `dirs` that has it. Takes about 60 ms in a new process, 200 when the NPU was asleep.
    pub fn open(dirs: &[PathBuf]) -> Result<Npu, String> {
        Npu::open_with(dirs, PRIORITY)
    }

    /// [`Npu::open`] with another context priority (an `AMDXDNA_QOS_*_PRIORITY`, 0 for the default).
    pub fn open_with(dirs: &[PathBuf], priority: u32) -> Result<Npu, String> {
        let dir = dirs
            .iter()
            .find(|d| d.join(FILE).is_file())
            .ok_or("not set up (click-to-do setup)")?;
        let raw = std::fs::read(dir.join(FILE)).map_err(|e| e.to_string())?;
        let old = || "made for another version (click-to-do setup)".to_string();
        let raw = raw.strip_prefix(MAGIC).ok_or_else(old)?;
        let (head, params) = raw.split_at_checked(4 * 4 + 16).ok_or_else(old)?;
        let size = [0, 1, 2, 3]
            .map(|i| u32::from_le_bytes(head[i * 4..][..4].try_into().unwrap()) as usize);
        let key = std::str::from_utf8(&head[16..]).map_err(|_| old())?;
        if params.len() > size[cnn::PRM] || size[0] != IN_ROW * NPU.h / 2 {
            return Err(old());
        }
        Npu::load(&dir.join(key).join("design.elf"), size, params, priority)
    }

    fn load(elf: &Path, size: [usize; 4], params: &[u8], priority: u32) -> Result<Npu, String> {
        let names: Vec<String> = (0..=CUTS.len())
            .map(|i| format!("main:{}", sequence(i)))
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut d = Design::full_elf_entries(elf, &names, priority).map_err(|e| e.to_string())?;
        for (i, n) in size.into_iter().enumerate() {
            let n = if i == cnn::PRM { n } else { n * COLUMNS };
            d.add_buffer(n).map_err(|e| e.to_string())?;
        }
        d.buffer_mut(cnn::PRM)[..params.len()].copy_from_slice(params);
        Ok(Npu {
            d,
            store: crate::quant::pixels(),
            size: [size[cnn::IN], size[cnn::OUT]],
            gap: GAP,
        })
    }

    fn run(&mut self) -> Result<(), String> {
        for i in 0..=CUTS.len() {
            let to = if i == 0 {
                1 << cnn::IN | 1 << cnn::PRM
            } else {
                0
            };
            let from = if i == CUTS.len() { 1 << cnn::OUT } else { 0 };
            if i > 0 {
                std::thread::sleep(self.gap);
            }
            self.d.select(i);
            self.d
                .dispatch(to, from, TIMEOUT_MS)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Boxes around the lines of a picture divided by `div`.
    pub fn lines_at(&mut self, p: &Picture, div: f64) -> Result<Vec<Rect>, String> {
        let (w, h) = detect::size(p, div);
        let map = self.map(&detect::input(p, w, h, h, w), w, h)?;
        Ok(detect::boxes(p, map, w, h))
    }

    /// A logit for every pixel of `x` (`w` × `h`), as [`crate::detect::Cnn::map`].
    pub fn map(&mut self, x: &Tensor, w: usize, h: usize) -> Result<Vec<f32>, String> {
        let mut on = vec![f32::NEG_INFINITY; w * h];
        let mut pieces = Vec::new();
        NPU.each(w, h, |at, part| pieces.push((at, part)));
        let scale = crate::quant::CERTAIN / 127.0;
        for some in pieces.chunks(COLUMNS) {
            let store = &self.store;
            self.d.buffer_mut(cnn::IN)[..some.len() * self.size[0]]
                .par_chunks_mut(IN_ROW)
                .enumerate()
                .for_each(|(i, row)| {
                    let ((x0, y0), _) = some[i / (NPU.h / 2)];
                    input_row(x, store, x0, y0 + i % (NPU.h / 2) * 2, row);
                });
            self.run()?;
            let y = self.d.buffer(cnn::OUT);
            for (k, ((x0, y0), (xs, ys))) in some.iter().enumerate() {
                let y = &y[k * self.size[1]..];
                for r in ys.clone() {
                    for xx in xs.clone() {
                        let (c, i, j) = detect::phase(xx - x0, r - y0);
                        let v = y[i * OUT_ROW + (c / 8 * NPU.w / 4 + j) * 8 + c % 8] as i8;
                        on[r * w + xx] = v as f32 * scale;
                    }
                }
            }
        }
        Ok(on)
    }
}

/// Two rows of pixels from (x0, y0) as one row of the network's input: [2 blocks][pixel pairs][8 channels].
fn input_row(x: &Tensor, store: &Store, x0: usize, y0: usize, row: &mut [u8]) {
    row.fill(0);
    let n = NPU.w / 2;
    for c in 0..12 {
        let y = y0 + c / 2 % 2;
        if y >= x.h {
            continue;
        }
        for i in 0..n {
            let xx = x0 + i * 2 + c % 2;
            if xx < x.w {
                row[(c / 8 * n + i) * 8 + c % 8] = store.int(c, x.get(c / 4, y, xx)) as u8;
            }
        }
    }
}

/// Build the design into `dir` with the MLIR-AIE toolchain and check it on the NPU against the reference.
pub fn setup(onnx: &Path, dir: &Path) -> Result<(), String> {
    let cal = Calibration::parse(CALIBRATION).ok_or("bad calibration")?;
    let onnx = std::fs::read(onnx).map_err(|e| format!("{}: {e}", onnx.display()))?;
    let Tiles { w, h, .. } = NPU;
    let q = Quantised::load(&onnx, &cal, h, w)?;
    let p = cnn::plan(&q.shapes, &q.steps, MOST)?.wide(COLUMNS);
    let tc = Toolchain::discover()?;
    let elf = p.build_cut(&CUTS, dir, Some(&tc))?;
    let mut n = Npu::load(&elf, p.sizes, &p.params, PRIORITY)?;

    // Noise in blobs, another one for each column.
    let (c, ih, iw) = q.shapes[0];
    let mut s = 1u32;
    let mut xs = Vec::new();
    for k in 0..COLUMNS {
        let x: Vec<i8> = (0..c * ih * iw)
            .map(|i| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                (((s % 256) as i32 - 128) * ((i / 64 + k) % 5) as i32 / 4) as i8
            })
            .collect();
        let mut v = vec![0; p.sizes[cnn::IN]];
        cnn::to_layout(&x, q.shapes[0], &mut v);
        let to = &mut n.d.buffer_mut(cnn::IN)[k * v.len()..][..v.len()];
        to.iter_mut().zip(&v).for_each(|(a, b)| *a = *b as u8);
        xs.push(x);
    }
    n.run()?;
    let (last, answer) = (*q.shapes.last().unwrap(), n.d.buffer(cnn::OUT));
    let wrong: usize = xs
        .into_par_iter()
        .enumerate()
        .map(|(k, x)| {
            let want = cnn::forward(&q.shapes, &q.steps, x).pop().unwrap();
            let size = p.sizes[cnn::OUT];
            let got: Vec<i8> = answer[k * size..][..size]
                .iter()
                .map(|v| *v as i8)
                .collect();
            let got = cnn::from_layout(&got, last);
            got.iter().zip(&want).filter(|(a, b)| a != b).count()
        })
        .sum();
    if wrong > 0 {
        return Err(format!(
            "{wrong} values from the NPU are not the reference's"
        ));
    }

    let key = elf
        .parent()
        .and_then(|d| d.file_name())
        .and_then(|k| k.to_str())
        .filter(|k| k.len() == 16)
        .ok_or("the design is not where it should be")?;
    let mut out = MAGIC.to_vec();
    for s in p.sizes {
        out.extend((s as u32).to_le_bytes());
    }
    out.extend(key.as_bytes());
    out.extend(&p.params);
    let tmp = dir.join("detector.part");
    std::fs::write(&tmp, out)
        .and_then(|()| std::fs::rename(&tmp, dir.join(FILE)))
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    // Designs of earlier versions.
    for old in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = old.file_name();
        let name = name.to_string_lossy();
        if name.len() == 16 && name != key && name.bytes().all(|b| b.is_ascii_hexdigit()) {
            let _ = std::fs::remove_dir_all(old.path());
        }
    }
    Ok(())
}
