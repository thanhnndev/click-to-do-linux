//! QR codes, read by the system's zbar library (already on most desktops; optional).

use crate::dl::Lib;
use crate::geom::{Rect, rect};
use crate::picture::Picture;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    pub text: String,
    pub rect: Rect,
}

const QRCODE: c_int = 64;
/// `ZBAR_CFG_BINARY`
const BINARY: c_int = 4;
type Ptr = *mut c_void;

/// UTF-8, or Latin-1 when it is not that (the standard's own default).
fn decode(b: &[u8]) -> String {
    let t = std::str::from_utf8(b)
        .map_or_else(|_| b.iter().map(|&c| c as char).collect(), String::from);
    t.trim_end_matches('\0').to_string()
}

/// Whether zbar is installed.
pub fn available() -> bool {
    Lib::open("libzbar.so.0").is_ok()
}

/// Every QR code in the picture. `step`: look at every `step`-th pixel only (codes on a 2× screen are large).
pub fn find(p: &Picture, step: usize) -> Result<Vec<Code>, String> {
    let l = Lib::open("libzbar.so.0")?;
    let step = step.max(1);
    let (w, h) = (p.w as usize / step, p.h as usize / step);
    let mut grey = Vec::with_capacity(w * h);
    for y in 0..h {
        let row = p.row((y * step) as i32);
        grey.extend(
            row.chunks_exact(4 * step).take(w).map(|p| {
                ((p[2] as u32 * 77 + p[1] as u32 * 150 + p[0] as u32 * 29 + 128) >> 8) as u8
            }),
        );
    }
    let mut out = Vec::new();
    // SAFETY: types from zbar.h 0.23; `grey` outlives the image, which gets no cleanup handler; symbols are only
    // read before their scanner is destroyed.
    unsafe {
        let scanner_create: unsafe extern "C" fn() -> Ptr = l.get(c"zbar_image_scanner_create")?;
        let scanner_destroy: unsafe extern "C" fn(Ptr) = l.get(c"zbar_image_scanner_destroy")?;
        let set_config: unsafe extern "C" fn(Ptr, c_int, c_int, c_int) -> c_int =
            l.get(c"zbar_image_scanner_set_config")?;
        let image_create: unsafe extern "C" fn() -> Ptr = l.get(c"zbar_image_create")?;
        let image_destroy: unsafe extern "C" fn(Ptr) = l.get(c"zbar_image_destroy")?;
        let set_format: unsafe extern "C" fn(Ptr, c_ulong) = l.get(c"zbar_image_set_format")?;
        let set_size: unsafe extern "C" fn(Ptr, c_uint, c_uint) = l.get(c"zbar_image_set_size")?;
        let set_data: unsafe extern "C" fn(
            Ptr,
            *const c_void,
            c_ulong,
            Option<unsafe extern "C" fn(Ptr)>,
        ) = l.get(c"zbar_image_set_data")?;
        let scan: unsafe extern "C" fn(Ptr, Ptr) -> c_int = l.get(c"zbar_scan_image")?;
        let first: unsafe extern "C" fn(Ptr) -> *const c_void =
            l.get(c"zbar_image_first_symbol")?;
        let next: unsafe extern "C" fn(*const c_void) -> *const c_void =
            l.get(c"zbar_symbol_next")?;
        let data: unsafe extern "C" fn(*const c_void) -> *const c_char =
            l.get(c"zbar_symbol_get_data")?;
        let length: unsafe extern "C" fn(*const c_void) -> c_uint =
            l.get(c"zbar_symbol_get_data_length")?;
        let points: unsafe extern "C" fn(*const c_void) -> c_uint =
            l.get(c"zbar_symbol_get_loc_size")?;
        let point_x: unsafe extern "C" fn(*const c_void, c_uint) -> c_int =
            l.get(c"zbar_symbol_get_loc_x")?;
        let point_y: unsafe extern "C" fn(*const c_void, c_uint) -> c_int =
            l.get(c"zbar_symbol_get_loc_y")?;

        let (s, i) = (scanner_create(), image_create());
        // Everything off, then QR codes on.
        set_config(s, 0, 0, 0);
        set_config(s, QRCODE, 0, 1);
        // The bytes as they are: zbar's own guess turns Vietnamese without an encoding mark into Latin-1.
        set_config(s, QRCODE, BINARY, 1);
        set_format(i, u32::from_le_bytes(*b"Y800") as c_ulong);
        set_size(i, w as c_uint, h as c_uint);
        set_data(i, grey.as_ptr().cast(), grey.len() as c_ulong, None);
        scan(s, i);
        let mut sym = first(i);
        while !sym.is_null() {
            let bytes = std::slice::from_raw_parts(data(sym).cast::<u8>(), length(sym) as usize);
            let text = decode(bytes);
            let at: Vec<(i32, i32)> = (0..points(sym))
                .map(|n| (point_x(sym, n), point_y(sym, n)))
                .collect();
            if let (Some(x0), Some(x1), Some(y0), Some(y1)) = (
                at.iter().map(|p| p.0).min(),
                at.iter().map(|p| p.0).max(),
                at.iter().map(|p| p.1).min(),
                at.iter().map(|p| p.1).max(),
            ) && !text.is_empty()
            {
                let k = step as i32;
                out.push(Code {
                    text,
                    rect: rect(x0 * k, y0 * k, (x1 - x0) * k, (y1 - y0) * k).intersect(&p.all()),
                });
            }
            sym = next(sym);
        }
        image_destroy(i);
        scanner_destroy(s);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::{Canvas, Color};

    #[test]
    fn encodings() {
        assert_eq!(decode("phở\0".as_bytes()), "phở");
        assert_eq!(decode(b"caf\xe9"), "café");
    }

    #[test]
    fn a_code_is_read_at_its_place() {
        if !available() {
            eprintln!("zbar is not installed: not tested");
            return;
        }
        let text = "https://example.org/xin-chào?a=1";
        let code = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium).unwrap();
        let mut p = Picture::new(900, 700).unwrap();
        let mut c = Canvas::new(p.bytes_mut(), 900, 700);
        c.fill(&rect(0, 0, 900, 700), Color(40, 60, 90, 1.0));
        let (n, cell, at) = (code.size(), 6, (300, 200));
        let side = (n + 8) * cell;
        let card = rect(at.0, at.1, side, side);
        c.fill(&card, Color(255, 255, 255, 1.0));
        for (x, y) in (0..n * n).map(|i| (i % n, i / n)) {
            if code.get_module(x, y) {
                let r = rect(at.0 + (x + 4) * cell, at.1 + (y + 4) * cell, cell, cell);
                c.fill(&r, Color(0, 0, 0, 1.0));
            }
        }
        for step in [1, 2] {
            let found = find(&p, step).unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].text, text);
            assert_eq!(found[0].rect.intersect(&card), found[0].rect);
            assert!(found[0].rect.w > n * cell * 9 / 10);
        }
    }
}
