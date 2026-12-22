//! The detector's steps after loading. graph <det.onnx> [h w]
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n = |i: usize, d| a.get(i).map_or(d, |v| v.parse().unwrap());
    let net = click_to_do::cnn::Net::load(&std::fs::read(&a[0]).unwrap()).unwrap();
    print!("{}", net.describe(n(1, 320), n(2, 320)));
}
