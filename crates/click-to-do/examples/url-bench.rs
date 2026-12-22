//! Are web addresses read right? url-bench <detector.onnx>
use click_to_do::demo::{Look, text_page};
use click_to_do::detect::Cnn;
use click_to_do::paint::Font;
use click_to_do::{read, text};
fn main() {
    let d = Cnn::open(std::env::args().nth(1).unwrap().as_ref()).unwrap();
    let urls = [
        "https://humanforward.academy/AIBuilderResidency",
        "https://github.com/example/project/issues/128",
        "https://www.google.com/maps/@10.7768556,106.7009083,15z",
        "www.example.com/files/Report_2026-12.pdf",
        "http://localhost:8080/admin/login",
        // Random letters: nothing but the shapes to go by.
        "https://youtu.be/dQw4w9WgXcQ",
        "https://docs.google.com/document/d/1aBcDeFgHiJkLmNoPqRsTuVwXyZ/edit",
        "https://example.vn/tin-tuc/thoi-su?id=Il1O0&ref=home",
    ];
    let mut right = [(0, 0); 8];
    for f in [
        "noto/NotoSans-Regular.ttf",
        "Adwaita/AdwaitaMono-Regular.ttf",
        "liberation/LiberationSans-Regular.ttf",
        "TTF/DejaVuSans.ttf",
    ] {
        let font = Font::first(&[&format!("/usr/share/fonts/{f}")]).unwrap();
        for dark in [false, true] {
            let look = Look {
                w: 2560,
                h: 1600,
                scale: 1.5,
                dark,
                size: 14.0,
            };
            let (p, truth) = text_page(&look, &[&font], 0, &urls);
            let got = read::all(&d, &p, 1.5).unwrap();
            for t in &truth {
                let read = got.iter().find(|l| l.rect.touches(&t.rect));
                let url = read
                    .and_then(|l| text::links(std::slice::from_ref(l)).pop())
                    .map(|l| l.url);
                let n = &mut right[urls.iter().position(|u| *u == t.text).unwrap()];
                n.0 += 1;
                n.1 += usize::from(url.as_deref() == Some(&t.text));
            }
        }
    }
    for (u, (n, ok)) in urls.iter().zip(right) {
        println!("{ok:3} of {n:3}  {u}");
    }
}
