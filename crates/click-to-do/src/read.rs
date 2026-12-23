//! Everything on the picture that can be acted on: text lines, links, QR codes. Runs once per capture; models are
//! loaded for it and dropped with it.

use crate::detect::FindLines;
use crate::geom::Rect;
use crate::picture::Picture;
use crate::tesseract::{Crop, Reader, Tuning, languages};
use crate::text::{self, Line};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Readers at work at once. Each holds its own copy of the language data.
pub const READERS: usize = 8;
/// Below this the reader saw no text in the box (an icon, a texture).
const SURE: i32 = 30;

/// Read `boxes` with up to `threads` readers; `each` gets every line as soon as it is read, from any thread.
pub fn lines(
    p: &Picture,
    boxes: &[Rect],
    threads: usize,
    tuning: Tuning,
    each: impl Fn(Line) + Sync,
) -> Result<Vec<Line>, String> {
    let (dir, langs) = languages()?;
    // Longest first, so no reader ends up alone with a long line.
    let mut order: Vec<Rect> = boxes.to_vec();
    order.sort_by_key(|r| -(r.w * 32 / r.h.max(1)));
    let (at, out, failed) = (
        AtomicUsize::new(0),
        Mutex::new(Vec::new()),
        Mutex::new(None),
    );
    std::thread::scope(|s| {
        for _ in 0..threads.min(order.len()) {
            s.spawn(|| {
                let readers: Result<Vec<Reader>, String> =
                    langs.iter().map(|l| Reader::open(&dir, l)).collect();
                let readers = match readers {
                    Ok(r) => r,
                    Err(e) => {
                        *failed.lock().unwrap() = Some(e);
                        return;
                    }
                };
                while let Some(b) = order.get(at.fetch_add(1, Ordering::Relaxed)) {
                    let Some(c) = Crop::new(p, b, tuning) else {
                        continue;
                    };
                    let (text, sure) = readers
                        .iter()
                        .map(|r| r.read(&c))
                        .reduce(text::combine)
                        .unwrap_or_default();
                    if text.is_empty() || sure < SURE || !text.contains(char::is_alphanumeric) {
                        continue;
                    }
                    let l = Line { text, rect: *b };
                    each(l.clone());
                    out.lock().unwrap().push(l);
                }
            });
        }
    });
    if let Some(e) = failed.into_inner().unwrap() {
        return Err(e);
    }
    let mut out = out.into_inner().unwrap();
    text::reading_order(&mut out);
    Ok(out)
}

/// Find and read all lines.
pub fn all(d: &dyn FindLines, p: &Picture, scale: f64) -> Result<Vec<Line>, String> {
    lines(p, &d.lines(p, scale), READERS, Tuning::default(), |_| {})
}
