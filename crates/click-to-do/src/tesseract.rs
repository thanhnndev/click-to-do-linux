//! Reading a line of text with the system's Tesseract library, Vietnamese and English together. The library is
//! loaded when it is first needed; every worker thread has its own reader (a reader is not shared).

use crate::dl::Lib;
use crate::geom::Rect;
use crate::picture::Picture;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::PathBuf;
use std::sync::OnceLock;

type Api = *mut c_void;

struct Fns {
    create: unsafe extern "C" fn() -> Api,
    init: unsafe extern "C" fn(Api, *const c_char, *const c_char) -> c_int,
    set_variable: unsafe extern "C" fn(Api, *const c_char, *const c_char) -> c_int,
    set_mode: unsafe extern "C" fn(Api, c_int),
    set_image: unsafe extern "C" fn(Api, *const u8, c_int, c_int, c_int, c_int),
    set_resolution: unsafe extern "C" fn(Api, c_int),
    text: unsafe extern "C" fn(Api) -> *mut c_char,
    confidence: unsafe extern "C" fn(Api) -> c_int,
    free_text: unsafe extern "C" fn(*const c_char),
    delete: unsafe extern "C" fn(Api),
    /// Threads inside one reader, from the OpenMP library Tesseract uses.
    omp_threads: Option<unsafe extern "C" fn(c_int)>,
}

fn fns() -> Result<&'static Fns, String> {
    static FNS: OnceLock<Result<Fns, String>> = OnceLock::new();
    FNS.get_or_init(|| {
        let l =
            Lib::open("libtesseract.so.5").map_err(|_| "Tesseract is not installed".to_string())?;
        let omp = Lib::open("libgomp.so.1");
        // SAFETY: types from tesseract/capi.h 5.x and the OpenMP runtime.
        unsafe {
            Ok(Fns {
                create: l.get(c"TessBaseAPICreate")?,
                init: l.get(c"TessBaseAPIInit3")?,
                set_variable: l.get(c"TessBaseAPISetVariable")?,
                set_mode: l.get(c"TessBaseAPISetPageSegMode")?,
                set_image: l.get(c"TessBaseAPISetImage")?,
                set_resolution: l.get(c"TessBaseAPISetSourceResolution")?,
                text: l.get(c"TessBaseAPIGetUTF8Text")?,
                confidence: l.get(c"TessBaseAPIMeanTextConf")?,
                free_text: l.get(c"TessDeleteText")?,
                delete: l.get(c"TessBaseAPIDelete")?,
                omp_threads: omp.and_then(|l| l.get(c"omp_set_num_threads")).ok(),
            })
        }
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Language data: `$TESSDATA_PREFIX`, the user's own (`~/.local/share/click-to-do/tessdata`), the one that
/// came with the app, or the system's.
pub fn data_dir() -> Option<PathBuf> {
    let env = |k| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let user = env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share")));
    [
        env("TESSDATA_PREFIX"),
        user.map(|d| d.join("click-to-do/tessdata")),
        Some(PathBuf::from("/usr/share/click-to-do/tessdata")),
        Some(PathBuf::from("/usr/share/tessdata")),
    ]
    .into_iter()
    .flatten()
    .find(|d| d.join("eng.traineddata").is_file() || d.join("vie.traineddata").is_file())
}

/// Languages to read with: Vietnamese and English, whichever are installed.
pub fn languages() -> Result<(PathBuf, Vec<&'static str>), String> {
    fns()?;
    let d = data_dir().ok_or("Tesseract has no Vietnamese or English data")?;
    let l = ["vie", "eng"]
        .into_iter()
        .filter(|l| d.join(format!("{l}.traineddata")).is_file())
        .collect();
    Ok((d, l))
}

/// How a line is handed over.
#[derive(Debug, Clone, Copy)]
pub struct Tuning {
    /// Height a line is scaled up to when it is smaller, in pixels.
    pub height: usize,
    /// Pixels added around the detector's box, and plain background around the crop.
    pub pad: i32,
    pub border: usize,
}
impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            height: 48,
            pad: 1,
            border: 10,
        }
    }
}

/// A line of the picture as the readers want it.
pub struct Crop {
    grey: Vec<u8>,
    w: usize,
    h: usize,
}

impl Crop {
    pub fn new(p: &Picture, r: &Rect, t: Tuning) -> Option<Crop> {
        let r = r.grow(t.pad).intersect(&p.all());
        if r.w < 3 || r.h < 3 {
            return None;
        }
        let (grey, w, h) = prepare(p.grey(&r), r.w as usize, r.h as usize, t);
        Some(Crop { grey, w, h })
    }
}

pub struct Reader {
    f: &'static Fns,
    api: Api,
}

impl Reader {
    /// `langs`: `vie`, `eng` or several with `+`.
    pub fn open(dir: &std::path::Path, langs: &str) -> Result<Reader, String> {
        let f = fns()?;
        let c = |s: &str| CString::new(s).map_err(|e| e.to_string());
        let (d, l) = (c(&dir.to_string_lossy())?, c(langs)?);
        // SAFETY: strings live over the calls; the handle is used by one thread at a time and deleted once.
        unsafe {
            if let Some(omp) = f.omp_threads {
                omp(1);
            }
            let r = Reader {
                f,
                api: (f.create)(),
            };
            (f.set_variable)(r.api, c"debug_file".as_ptr(), c"/dev/null".as_ptr());
            if (f.init)(r.api, d.as_ptr(), l.as_ptr()) != 0 {
                return Err(format!(
                    "Tesseract cannot load {langs} from {}",
                    dir.display()
                ));
            }
            let set = |k: &CStr, v: &CStr| (f.set_variable)(r.api, k.as_ptr(), v.as_ptr());
            // The crop is always dark on light already.
            set(c"invert_threshold", c"0.0");
            (f.set_mode)(r.api, 7);
            Ok(r)
        }
    }

    /// The text and how sure the reader is (0–100).
    pub fn read(&self, c: &Crop) -> (String, i32) {
        // SAFETY: `grey` has w × h bytes and lives until the text is read; the text is copied before it is freed.
        unsafe {
            (self.f.set_image)(
                self.api,
                c.grey.as_ptr(),
                c.w as c_int,
                c.h as c_int,
                1,
                c.w as c_int,
            );
            (self.f.set_resolution)(self.api, 150);
            let t = (self.f.text)(self.api);
            if t.is_null() {
                return (String::new(), 0);
            }
            let s = crate::text::merge_lines(&CStr::from_ptr(t).to_string_lossy());
            (self.f.free_text)(t);
            (s, (self.f.confidence)(self.api))
        }
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        // SAFETY: created in `open`, deleted once.
        unsafe { (self.f.delete)(self.api) }
    }
}

/// Dark text on a light ground, stretched to the full range, at least `height` high, with a plain border.
fn prepare(mut g: Vec<u8>, w: usize, h: usize, t: Tuning) -> (Vec<u8>, usize, usize) {
    // The most common brightness is the background.
    let mut hist = [0u32; 256];
    g.iter().for_each(|v| hist[*v as usize] += 1);
    let ground = (0..256).max_by_key(|&i| hist[i]).unwrap_or(255);
    let (lo, hi) = g
        .iter()
        .fold((255u8, 0u8), |(l, h), &v| (l.min(v), h.max(v)));
    let dark_ground = (ground as i32 - lo as i32) < (hi as i32 - ground as i32);
    let span = (hi - lo).max(1) as u32;
    for v in &mut g {
        let s = ((*v - lo) as u32 * 255 / span) as u8;
        *v = if dark_ground { 255 - s } else { s };
    }
    let ground = {
        let s = ((ground as i32).clamp(lo as i32, hi as i32) - lo as i32) as u32 * 255 / span;
        if dark_ground { 255 - s as u8 } else { s as u8 }
    };
    let (g, w, h) = if h < t.height {
        let nw = (w * t.height).div_ceil(h);
        (cubic(&g, w, h, nw, t.height), nw, t.height)
    } else {
        (g, w, h)
    };
    let b = t.border;
    let (ow, oh) = (w + 2 * b, h + 2 * b);
    let mut out = vec![ground; ow * oh];
    for (y, row) in g.chunks_exact(w).enumerate() {
        out[(y + b) * ow + b..][..w].copy_from_slice(row);
    }
    (out, ow, oh)
}

/// Enlarge with a Catmull–Rom filter.
fn cubic(src: &[u8], w: usize, h: usize, nw: usize, nh: usize) -> Vec<u8> {
    let taps = |n: usize, from: usize| -> Vec<([usize; 4], [f32; 4])> {
        (0..n)
            .map(|i| {
                let x = (i as f32 + 0.5) * from as f32 / n as f32 - 0.5;
                let (b, t) = (x.floor(), x - x.floor());
                let at = |o: i32| (b as i32 + o).clamp(0, from as i32 - 1) as usize;
                let (t2, t3) = (t * t, t * t * t);
                (
                    [at(-1), at(0), at(1), at(2)],
                    [
                        (-t3 + 2.0 * t2 - t) / 2.0,
                        (3.0 * t3 - 5.0 * t2 + 2.0) / 2.0,
                        (-3.0 * t3 + 4.0 * t2 + t) / 2.0,
                        (t3 - t2) / 2.0,
                    ],
                )
            })
            .collect()
    };
    let (xs, ys) = (taps(nw, w), taps(nh, h));
    let mut wide = vec![0f32; nw * h];
    for (row, out) in src.chunks_exact(w).zip(wide.chunks_exact_mut(nw)) {
        for (o, (at, k)) in out.iter_mut().zip(&xs) {
            *o = (0..4).map(|i| row[at[i]] as f32 * k[i]).sum();
        }
    }
    let mut out = Vec::with_capacity(nw * nh);
    for (at, k) in &ys {
        for x in 0..nw {
            let v: f32 = (0..4).map(|i| wide[at[i] * nw + x] * k[i]).sum();
            out.push(v.round().clamp(0.0, 255.0) as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_text_on_dark_is_turned_over() {
        // One light stroke on a dark, tinted ground.
        let g: Vec<u8> = (0..60 * 60)
            .map(|i| if i % 60 == 30 { 220 } else { 40 })
            .collect();
        let (out, w, h) = prepare(g, 60, 60, Tuning::default());
        assert_eq!((w, h), (80, 80));
        assert_eq!((out[0], out[20 * w + 20], out[20 * w + 40]), (255, 255, 0));
    }

    #[test]
    fn small_lines_are_enlarged_without_a_shift() {
        let g: Vec<u8> = (0..40 * 16)
            .map(|i| if i % 40 < 20 { 0 } else { 255 })
            .collect();
        let t = Tuning {
            border: 0,
            ..Tuning::default()
        };
        let (out, w, h) = prepare(g, 40, 16, t);
        assert_eq!((w, h), (120, 48));
        assert!(out[58] < 128 && out[61] > 128);
    }
}
