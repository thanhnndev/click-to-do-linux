//! The frozen screen. It lives in memory only and is never written to a file unless the user saves a region.

use crate::geom::{Rect, rect};
use std::os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd};

/// Anonymous shared memory: the compositor writes the capture into it and reads the overlay from it.
pub struct Shm {
    fd: OwnedFd,
    at: *mut u8,
    len: usize,
}
// SAFETY: plain memory; `&mut` is needed to write through it.
unsafe impl Send for Shm {}
unsafe impl Sync for Shm {}

impl Shm {
    pub fn new(len: usize) -> std::io::Result<Shm> {
        let last = std::io::Error::last_os_error;
        // SAFETY: plain system calls; the mapping covers exactly the memory the file was sized to.
        unsafe {
            let fd = libc::memfd_create(c"click-to-do".as_ptr(), libc::MFD_CLOEXEC);
            if fd < 0 {
                return Err(last());
            }
            let fd = OwnedFd::from_raw_fd(fd);
            use std::os::fd::AsRawFd;
            if libc::ftruncate(fd.as_raw_fd(), len as i64) != 0 {
                return Err(last());
            }
            let at = libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            );
            if at == libc::MAP_FAILED {
                return Err(last());
            }
            Ok(Shm {
                fd,
                at: at.cast(),
                len,
            })
        }
    }
    pub fn fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
    pub fn bytes(&self) -> &[u8] {
        // SAFETY: mapped for `len` bytes until drop.
        unsafe { std::slice::from_raw_parts(self.at, self.len) }
    }
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: as above, and `self` is borrowed mutably.
        unsafe { std::slice::from_raw_parts_mut(self.at, self.len) }
    }
}
impl Drop for Shm {
    fn drop(&mut self) {
        // SAFETY: mapped in `new`, not used after this.
        unsafe { libc::munmap(self.at.cast(), self.len) };
    }
}

/// 8-bit pixels in the byte order blue, green, red, unused.
pub struct Picture {
    pub w: i32,
    pub h: i32,
    mem: Shm,
}

impl Picture {
    pub fn new(w: i32, h: i32) -> std::io::Result<Picture> {
        Ok(Picture {
            w,
            h,
            mem: Shm::new(w as usize * h as usize * 4)?,
        })
    }
    pub fn shm(&self) -> &Shm {
        &self.mem
    }
    pub fn all(&self) -> Rect {
        rect(0, 0, self.w, self.h)
    }
    pub fn bytes(&self) -> &[u8] {
        self.mem.bytes()
    }
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        self.mem.bytes_mut()
    }
    /// One row of pixels.
    pub fn row(&self, y: i32) -> &[u8] {
        let n = self.w as usize * 4;
        &self.bytes()[y as usize * n..][..n]
    }
    /// Red, green, blue; the nearest pixel when `x`, `y` is outside.
    pub fn rgb(&self, x: i32, y: i32) -> [u8; 3] {
        let p = &self.row(y.clamp(0, self.h - 1))[x.clamp(0, self.w - 1) as usize * 4..][..3];
        [p[2], p[1], p[0]]
    }
    /// The picture as the user sees it, from the buffer of a turned or mirrored screen. `transform` as in `wl_output`:
    /// quarter turns against the clock, 4 and up mirrored left to right first.
    pub fn upright(&self, transform: u32) -> std::io::Result<Picture> {
        let (w, h) = match transform % 2 {
            0 => (self.w, self.h),
            _ => (self.h, self.w),
        };
        let mut out = Picture::new(w, h)?;
        let from = self.bytes();
        for (y, row) in out.bytes_mut().chunks_exact_mut(w as usize * 4).enumerate() {
            for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (x, y) = (x as i32, y as i32);
                let (bx, by) = match transform {
                    0 => (x, y),
                    1 => (y, self.h - 1 - x),
                    2 => (self.w - 1 - x, self.h - 1 - y),
                    3 => (self.w - 1 - y, x),
                    4 => (self.w - 1 - x, y),
                    5 => (y, x),
                    6 => (x, self.h - 1 - y),
                    _ => (self.w - 1 - y, self.h - 1 - x),
                };
                p.copy_from_slice(&from[(by as usize * self.w as usize + bx as usize) * 4..][..4]);
            }
        }
        Ok(out)
    }
    /// A part of the picture as tight RGB.
    pub fn crop(&self, r: &Rect) -> Image {
        let r = r.intersect(&self.all());
        let mut rgb = Vec::with_capacity((r.w * r.h * 3) as usize);
        for y in r.y..r.bottom() {
            for p in self.row(y)[r.x as usize * 4..][..r.w as usize * 4]
                .as_chunks::<4>()
                .0
            {
                rgb.extend([p[2], p[1], p[0]]);
            }
        }
        Image {
            w: r.w as usize,
            h: r.h as usize,
            rgb,
        }
    }
    /// Brightness (0–255) of a part of the picture.
    pub fn grey(&self, r: &Rect) -> Vec<u8> {
        let r = r.intersect(&self.all());
        let mut out = Vec::with_capacity((r.w * r.h) as usize);
        for y in r.y..r.bottom() {
            let row = &self.row(y)[r.x as usize * 4..][..r.w as usize * 4];
            out.extend(row.as_chunks::<4>().0.iter().map(|p| {
                ((p[2] as u32 * 77 + p[1] as u32 * 150 + p[0] as u32 * 29 + 128) >> 8) as u8
            }));
        }
        out
    }
}

/// A region the user copies or saves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<u8>,
}

impl Image {
    pub fn png(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, self.w as u32, self.h as u32);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.set_compression(png::Compression::Fast);
        let mut w = e.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(&self.rgb).map_err(|e| e.to_string())?;
        w.finish().map_err(|e| e.to_string())?;
        Ok(out)
    }

    /// Replace the picture by large squares of one colour each, coarse enough that text cannot be read back: about
    /// eight squares along the shorter side, and never smaller than `least` pixels.
    ///
    /// Averages of text blocks can be matched against guesses, so each square takes its colour from a few of its
    /// pixels only, smeared with its neighbours.
    pub fn pixelate(&self, least: usize) -> Image {
        let side = (self.w.min(self.h) / 8).max(least).max(1);
        let (cols, rows) = (self.w.div_ceil(side), self.h.div_ceil(side));
        let mean = |x0: usize, x1: usize, y0: usize, y1: usize| {
            let (mut s, mut n) = ([0u64; 3], 0);
            for y in y0..y1.min(self.h) {
                for p in self.rgb[(y * self.w + x0) * 3..(y * self.w + x1.min(self.w)) * 3]
                    .as_chunks::<3>()
                    .0
                {
                    for (s, v) in s.iter_mut().zip(p) {
                        *s += *v as u64;
                    }
                    n += 1;
                }
            }
            s.map(|s| (s / n.max(1)) as u8)
        };
        let mut out = self.clone();
        for r in 0..rows {
            for c in 0..cols {
                // Three squares wide and high, so one square never stands for its own pixels alone; 16 steps a colour.
                let v = mean(
                    c.saturating_sub(1) * side,
                    (c + 2) * side,
                    r.saturating_sub(1) * side,
                    (r + 2) * side,
                )
                .map(|v| v / 16 * 17);
                for y in r * side..((r + 1) * side).min(self.h) {
                    for p in out.rgb[(y * self.w + c * side) * 3
                        ..(y * self.w + ((c + 1) * side).min(self.w)) * 3]
                        .as_chunks_mut::<3>()
                        .0
                    {
                        p.copy_from_slice(&v);
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture() -> Picture {
        let mut p = Picture::new(40, 30).unwrap();
        for (i, b) in p.bytes_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            b.copy_from_slice(&[(i % 40) as u8, (i / 40) as u8, 200, 0]);
        }
        p
    }

    #[test]
    fn colours_come_out_in_the_right_order() {
        let p = picture();
        assert_eq!(p.rgb(5, 7), [200, 7, 5]);
        assert_eq!(p.rgb(-3, 99), [200, 29, 0]);
        let c = p.crop(&rect(38, 1, 10, 2));
        assert_eq!((c.w, c.h, &c.rgb[..3]), (2, 2, &[200, 1, 38][..]));
        assert_eq!(p.grey(&rect(0, 0, 3, 2)).len(), 6);
    }

    #[test]
    fn a_saved_region_reads_back() {
        let c = picture().crop(&rect(3, 4, 20, 11));
        let bytes = c.png().unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut buf).unwrap();
        assert_eq!(buf, c.rgb);
    }

    #[test]
    fn redacting_leaves_flat_squares() {
        // Black and white stripes one pixel wide: nothing of them may be left.
        let i = Image {
            w: 100,
            h: 40,
            rgb: (0..100 * 40)
                .flat_map(|i| [if i % 2 == 0 { 0 } else { 255 }; 3])
                .collect(),
        };
        let p = i.pixelate(12);
        let distinct: std::collections::HashSet<_> = p.rgb.iter().collect();
        assert_eq!((p.w, p.h, p.rgb.len()), (100, 40, i.rgb.len()));
        assert!(distinct.len() <= 2, "{distinct:?}");
    }
}
