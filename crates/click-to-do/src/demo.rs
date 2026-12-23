//! Made-up screens with known text, for the accuracy bench, tests and the documentation's screenshots. Nothing on
//! them comes from a real desktop.

use crate::geom::{Rect, rect};
use crate::paint::{Canvas, Color, Font};
use crate::picture::Picture;
use crate::text::{Line, align};

/// Lines of ordinary screens: Vietnamese prose with every tone and vowel mark, menus, English, code, addresses.
pub const TEXTS: &[&str] = &[
    "Chào buổi sáng! Hôm nay trời đẹp, chúng ta đi dạo quanh hồ nhé.",
    "Người dùng cần đăng nhập trước khi tải tệp lên máy chủ.",
    "Đường Nguyễn Huệ, phường Bến Nghé, Quận 1, Thành phố Hồ Chí Minh",
    "Vui lòng kiểm tra lại số điện thoại và địa chỉ giao hàng.",
    "Bữa trưa: phở bò, bún chả, nem rán, chè đậu xanh và cà phê sữa đá",
    "Cuộc họp dời sang thứ Năm lúc 14:30, phòng số 7 tầng 12.",
    "Những kỷ niệm thuở nhỏ vẫn còn nguyên vẹn trong ký ức của ngoại.",
    "Tỷ lệ hoàn thành đạt 87,5% so với kế hoạch quý trước.",
    "Lưu ý: dữ liệu đã xoá sẽ không thể khôi phục được.",
    "Cảm ơn quý khách đã ủng hộ cửa hàng chúng tôi suốt mười năm qua!",
    "Ngữ pháp tiếng Việt không quá khó, nhưng dấu thanh thì dễ nhầm.",
    "Tổng cộng: 1.250.000 đồng (đã gồm thuế giá trị gia tăng)",
    "Mẹ tôi thường kể chuyện cổ tích mỗi tối trước giờ đi ngủ.",
    "Hướng dẫn cài đặt và sử dụng phần mềm trên hệ điều hành Linux",
    "Bão số 9 gây mưa lớn ở các tỉnh miền Trung từ Quảng Bình đến Phú Yên.",
    "Khuyến mãi đặc biệt: giảm giá đến 50% cho đơn hàng đầu tiên",
    "Tập tin này quá lớn. Hãy nén lại hoặc chia nhỏ rồi thử lần nữa.",
    "Học sinh lớp ba tập viết những chữ ễ, ử, ặ, ộ, ỵ, ỡ, ẵ, ẩ và ỹ.",
    "Settings",
    "Thư mục",
    "Trợ giúp",
    "Chỉnh sửa",
    "Save changes before closing?",
    "The quick brown fox jumps over the lazy dog, 1234567890 times.",
    "Release notes: faster start, fewer wake-ups, two bugs fixed.",
    "https://example.org/docs/getting-started?lang=vi#install",
    "support@example.com",
    "cargo build --release && ./target/release/demo --port 8080",
    "Error: connection refused (os error 111)",
    "Meeting notes, 22 December 2026",
];

pub struct Look {
    pub w: i32,
    pub h: i32,
    /// Pixels per logical pixel.
    pub scale: f32,
    pub dark: bool,
    /// Logical text size.
    pub size: f32,
}

type Rgb = (u8, u8, u8);
fn solid(c: Rgb) -> Color {
    Color(c.0, c.1, c.2, 1.0)
}

/// Pages of text in windows. Returns the picture and every line with its place.
pub fn text_screen(look: &Look, fonts: &[&Font], first: usize) -> (Picture, Vec<Line>) {
    text_page(look, fonts, first, TEXTS)
}

/// [`text_screen`] with other lines.
pub fn text_page(
    look: &Look,
    fonts: &[&Font],
    first: usize,
    texts: &[&str],
) -> (Picture, Vec<Line>) {
    let mut p = Picture::new(look.w, look.h).expect("memory for a picture");
    let (w, h, k) = (look.w, look.h, look.scale);
    let mut truth = Vec::new();
    let mut c = Canvas::new(p.bytes_mut(), w, h);
    let px = |v: f32| (v * k) as i32;
    // A soft gradient as wallpaper.
    for y in 0..h {
        let t = y as f32 / h as f32;
        let v = |a: f32, b: f32| (a + (b - a) * t) as u8;
        c.fill(
            &rect(0, y, w, 1),
            Color(v(38.0, 70.0), v(52.0, 40.0), v(82.0, 60.0), 1.0),
        );
    }
    let mut n = first;
    let (cols, gap) = (2, px(24.0));
    let win_w = (w - gap * (cols + 1)) / cols;
    for col in 0..cols {
        let win = rect(gap + col * (win_w + gap), gap, win_w, h - 2 * gap);
        // The second window has the other theme.
        let dark = look.dark ^ (col == 1);
        let (ground, bar, inks): (Rgb, Rgb, [Rgb; 3]) = if dark {
            (
                (30, 31, 36),
                (44, 45, 52),
                [(226, 228, 233), (170, 173, 184), (110, 170, 255)],
            )
        } else {
            (
                (250, 250, 251),
                (232, 233, 237),
                [(28, 29, 33), (95, 98, 108), (20, 90, 200)],
            )
        };
        c.fill(&win, solid(ground));
        c.fill(&rect(win.x, win.y, win.w, px(34.0)), solid(bar));
        let mut y = (win.y + px(34.0)) as f32 + 34.0 * k;
        let mut line = 0;
        while y < (win.bottom() - px(12.0)) as f32 {
            let size = look.size * k * [1.0, 1.0, 1.25, 0.9][line % 4];
            let font = fonts[(line / 3 + col as usize) % fonts.len()];
            let s = texts[n % texts.len()];
            let x = (win.x + px(20.0)) as f32;
            if font.width(size, s) < (win.w - px(40.0)) as f32 {
                let end = c.text(font, size, (x, y), solid(inks[line % 3]), s);
                truth.push(Line {
                    text: s.into(),
                    rect: rect(
                        x as i32,
                        (y - size * 0.95) as i32,
                        (end - x) as i32,
                        (size * 1.25) as i32,
                    ),
                });
                line += 1;
                y += size * 2.0;
            }
            n += 1;
        }
    }
    (p, truth)
}

/// Distance in edits between two texts, and for every character of `want` whether it was read right.
pub fn compare(want: &str, got: &str) -> (usize, Vec<bool>) {
    let (at, edits) = align(want, got);
    (
        edits,
        want.chars().zip(at).map(|(c, g)| g == Some(c)).collect(),
    )
}

/// The recognised text over the area of `r`.
pub fn text_over(lines: &[Line], r: &Rect) -> String {
    let mut hit: Vec<&Line> = lines
        .iter()
        .filter(|l| {
            let o = l.rect.intersect(r);
            o.h * 2 > l.rect.h.min(r.h) && o.w * 2 > l.rect.w.min(r.w)
        })
        .collect();
    hit.sort_by_key(|l| l.rect.x);
    hit.iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_and_marks_are_counted() {
        assert_eq!(compare("đường", "đuờng").0, 1);
        assert_eq!(compare("abc", "xabc"), (1, vec![true; 3]));
        assert_eq!(
            compare("tôi đi", "toi di").1,
            [true, false, true, true, false, true]
        );
    }
}
